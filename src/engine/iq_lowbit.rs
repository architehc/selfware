//! Bit-exact pure-Rust dequantizers and runtime-dispatched SIMD dot products
//! for the 6 low-bit GGML IQ quantization formats (`IQ2_XXS`, `IQ2_XS`,
//! `IQ2_S`, `IQ3_XXS`, `IQ1_S`, `IQ1_M`).
//!
//! Together with `k_quants` (`IQ4_NL`, `IQ4_XS`, `IQ3_S`, `Q2_K`–`Q6_K`) and
//! `quant_kernels` (`Q2_0`, `Q4_0`, `Q8_0`, `PTQ1_0`), this completes 100%
//! pure-Rust weight support for Tier 4 `Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf`
//! with zero external binaries.
//!
//! All 6 formats operate on 256-element superblocks (`QK_K = 256`) and match
//! `ggml-org/llama.cpp` (`b12859`, `ggml-quants.c` / `ggml-common.h`)
//! bit-for-bit (`max_abs_diff = 0.0`, `nonzero_bit_diffs = 0` against
//! `libggml-base.dylib`):
//! - `IQ2_XXS` (`ggml_type = 16`): 66 bytes / 256 weights (`2B d + 64B qs`)
//! - `IQ2_XS` (`ggml_type = 17`): 74 bytes / 256 weights (`2B d + 64B qs + 8B scales`)
//! - `IQ3_XXS` (`ggml_type = 18`): 98 bytes / 256 weights (`2B d + 96B qs`)
//! - `IQ1_S` (`ggml_type = 19`): 50 bytes / 256 weights (`2B d + 32B qs + 16B qh`)
//! - `IQ2_S` (`ggml_type = 22`): 82 bytes / 256 weights (`2B d + 64B qs + 8B qh + 8B scales`)
//! - `IQ1_M` (`ggml_type = 29`): 56 bytes / 256 weights (`32B qs + 16B qh + 8B scales`)
//!
//! Each lattice codebook (`IQ2XXS_GRID`, `IQ2XS_GRID`, `IQ2S_GRID`,
//! `IQ3XXS_GRID`, `IQ1S_GRID`) is stored in source as an exact lexicographic
//! base-3 / base-8 membership bitset and expanded at compile time via `const fn`
//! into a single static `.rodata` table (zero runtime initialization overhead).

use anyhow::{bail, ensure, Result};

use super::gguf_preflight::GgmlType;
use super::quant_kernels::{f16_to_f32, CpuIsa};
#[cfg(target_arch = "x86_64")]
use super::quant_kernels::{f16_to_f32_avx512, host_has_avx512_vnni};

// ============================================================================
// Block geometry constants & compile-time unpacked GGML codebooks
// ============================================================================

/// Standard superblock width shared by all 6 low-bit IQ formats (`QK_K`).
pub const QK_IQ_LOWBIT: usize = 256;

/// `IQ2_XXS` (`ggml_type = 16`): 256 weights in 66 bytes (`2B d + 32×u16 qs`).
pub const QK_IQ2_XXS: usize = QK_IQ_LOWBIT;
pub const BYTES_IQ2_XXS: usize = 66;

/// `IQ2_XS` (`ggml_type = 17`): 256 weights in 74 bytes (`2B d + 32×u16 qs + 8B scales`).
pub const QK_IQ2_XS: usize = QK_IQ_LOWBIT;
pub const BYTES_IQ2_XS: usize = 74;

/// `IQ3_XXS` (`ggml_type = 18`): 256 weights in 98 bytes (`2B d + 96B qs`).
pub const QK_IQ3_XXS: usize = QK_IQ_LOWBIT;
pub const BYTES_IQ3_XXS: usize = 98;

/// `IQ1_S` (`ggml_type = 19`): 256 weights in 50 bytes (`2B d + 32B qs + 8×u16 qh`).
pub const QK_IQ1_S: usize = QK_IQ_LOWBIT;
pub const BYTES_IQ1_S: usize = 50;

/// `IQ2_S` (`ggml_type = 22`): 256 weights in 82 bytes (`2B d + 64B qs + 8B qh + 8B scales`).
pub const QK_IQ2_S: usize = QK_IQ_LOWBIT;
pub const BYTES_IQ2_S: usize = 82;

/// `IQ1_M` (`ggml_type = 29`): 256 weights in 56 bytes (`32B qs + 16B qh + 8B scales`).
pub const QK_IQ1_M: usize = QK_IQ_LOWBIT;
pub const BYTES_IQ1_M: usize = 56;

/// Additive grid shift magnitude used by `IQ1_S` (`IQ1S_DELTA` in `ggml-common.h`).
pub const IQ1S_DELTA: f32 = 0.125;

/// Additive grid shift magnitude used by `IQ1_M` (`IQ1M_DELTA` in `ggml-common.h`).
pub const IQ1M_DELTA: f32 = 0.125;

/// Lane sign bitmasks (`kmask_iq2xs` in `ggml-common.h`).
pub const KMASK_IQ2XS: [u8; 8] = [1, 2, 4, 8, 16, 32, 64, 128];

const fn build_ksigns_iq2xs() -> [u8; 128] {
    let mut table = [0u8; 128];
    let mut i = 0usize;
    while i < 128 {
        let b = i as u8;
        table[i] = b | (((b.count_ones() as u8) & 1) << 7);
        i += 1;
    }
    table
}

/// 128-entry even-parity sign table (`ksigns_iq2xs` in `ggml-common.h`) shared
/// by `IQ2_XXS`, `IQ2_XS`, and `IQ3_XXS`.
pub const KSIGNS_IQ2XS: [u8; 128] = build_ksigns_iq2xs();

/// Expand a lexicographically ordered base-3 membership bitset over `0..3^8`
/// (`6561` codes = `103` `u64` words) into an exact `[u64; N]` codebook where
/// each `u64` packs 8 lane bytes in little-endian order using `alphabet`.
const fn unpack_base3_grid<const N: usize>(bitset: &[u64; 103], alphabet: [u8; 3]) -> [u64; N] {
    let mut grid = [0u64; N];
    let mut out_idx = 0usize;
    let mut word_idx = 0usize;
    while word_idx < 103 {
        let mut word = bitset[word_idx];
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let mut code = word_idx * 64 + bit;
            let mut entry = 0u64;
            let mut lane = 0usize;
            while lane < 8 {
                let digit = code % 3;
                code /= 3;
                entry |= (alphabet[digit] as u64) << (lane * 8);
                lane += 1;
            }
            grid[out_idx] = entry;
            out_idx += 1;
            word &= word - 1;
        }
        word_idx += 1;
    }
    assert!(out_idx == N);
    grid
}

/// Expand the lexicographically ordered base-8 membership bitset over `0..8^4`
/// (`4096` codes = `64` `u64` words) into the exact 256-entry `IQ3_XXS`
/// codebook (`{4, 12, 20, 28, 36, 44, 52, 62}` packed 4 bytes per `u32`).
const fn unpack_iq3xxs_grid(bitset: &[u64; 64]) -> [u32; 256] {
    const ALPHABET: [u8; 8] = [4, 12, 20, 28, 36, 44, 52, 62];
    let mut grid = [0u32; 256];
    let mut out_idx = 0usize;
    let mut word_idx = 0usize;
    while word_idx < 64 {
        let mut word = bitset[word_idx];
        while word != 0 {
            let bit = word.trailing_zeros() as usize;
            let code = word_idx * 64 + bit;
            let b0 = ALPHABET[code & 7] as u32;
            let b1 = ALPHABET[(code >> 3) & 7] as u32;
            let b2 = ALPHABET[(code >> 6) & 7] as u32;
            let b3 = ALPHABET[(code >> 9) & 7] as u32;
            grid[out_idx] = b0 | (b1 << 8) | (b2 << 16) | (b3 << 24);
            out_idx += 1;
            word &= word - 1;
        }
        word_idx += 1;
    }
    assert!(out_idx == 256);
    grid
}

// Compact bitset encodings of the 5 exact GGML lattice codebooks (100% lossless
// round-trip verified against `ggml-common.h` and `libggml-base.dylib` b12859).

#[rustfmt::skip]
const IQ2XXS_BITSET: [u64; 103] = [
    0x4141441055141555, 0x0000100044140400, 0x0040001400400400, 0x1050000004000000,
    0x4004140100114140, 0x0500001000400450, 0x0001000050000010, 0x4004144100004000,
    0x0400000400001414, 0x0000000000040000, 0x0000000000100400, 0x0010100414000000,
    0x1001040011040040, 0x0000000100404000, 0x0000000004010000, 0x0000400440041000,
    0x0000100000000004, 0x1000400000001000, 0x0000000000000000, 0x0040000004000105,
    0x0000000000110000, 0x0000000001000000, 0x0414000000000040, 0x0000050100010000,
    0x0000001010000000, 0x0000000000500000, 0x0000414000000000, 0x0040000000004001,
    0x0000004000040000, 0x0000000000000000, 0x0000040040000040, 0x0000000004000000,
    0x0000000000000000, 0x0000000001000000, 0x0110104144105000, 0x0000400010000414,
    0x0040400000440400, 0x4000000100404000, 0x0010000000010010, 0x0000001004000010,
    0x0000000100000000, 0x0414000000000000, 0x0000000000011000, 0x0401100000000004,
    0x0004000000000000, 0x0050441000040000, 0x0100000104000000, 0x0000000000040000,
    0x0000000000000001, 0x0000000000000040, 0x0001000001400000, 0x0400000000000000,
    0x0000000100000000, 0x0400000004100400, 0x0040000000000000, 0x0004000000000000,
    0x0000000000000000, 0x0001000001000041, 0x0040000000004000, 0x0000400000000000,
    0x0011000000001000, 0x0000000000000000, 0x0400000000001400, 0x0000000000000000,
    0x0000000000000000, 0x0000000000000001, 0x0000000000000000, 0x0000000000000000,
    0x0004000041400000, 0x0040040000004000, 0x0000000000000004, 0x0000000000000004,
    0x0040001000441400, 0x0400000004000000, 0x0004000010000000, 0x4000000001000040,
    0x0000000000000000, 0x0000000000010000, 0x0000010000000000, 0x0104000000000000,
    0x0100000000000410, 0x0040000000004000, 0x0001000000000000, 0x0040000400000000,
    0x0000000000000001, 0x0000000001000000, 0x0000000000000000, 0x0000000000000000,
    0x0100000000001000, 0x0000000000000000, 0x0000000000000000, 0x0000100000000400,
    0x0000000100000004, 0x0000040000000000, 0x0000000000000000, 0x0000000000000400,
    0x0000000000000000, 0x0000000000000000, 0x0000000000000000, 0x0000000000040000,
    0x0000000000000004, 0x0000000000000000, 0x0000000000000000,
];

#[rustfmt::skip]
const IQ2XS_BITSET: [u64; 103] = [
    0x1541455551555555, 0x4145505555540145, 0x4010515400010510, 0x5550000101000441,
    0x0004140115154145, 0x0404010500414550, 0x0005100041400000, 0x1105554000004000,
    0x0540400010010414, 0x0010400000040001, 0x0000000104000100, 0x4550515554011000,
    0x1051540001054041, 0x5000500100004140, 0x0000010000400011, 0x1001450041455000,
    0x0100004140000004, 0x0400400000000000, 0x0000000000010000, 0x0400004004000505,
    0x0000000000110000, 0x0000000000000004, 0x5555000000000040, 0x0400010000414010,
    0x0010001040001050, 0x0000010000100000, 0x4000414400000400, 0x0040000000000001,
    0x1000000010040000, 0x0000000001000100, 0x0000040141100000, 0x0000000400100001,
    0x0000010010000000, 0x0144000000001001, 0x1105554145555000, 0x0500414550000414,
    0x0141404000440001, 0x4000000000000140, 0x0010000414014515, 0x0000041001050001,
    0x4000010100400000, 0x0414000000000010, 0x0000000101011000, 0x0040004100001004,
    0x0000000000400000, 0x1041455000000000, 0x4140000004000105, 0x0000000000050004,
    0x0000001000000040, 0x0004040105400000, 0x0000410100004010, 0x0000001040000000,
    0x0000100000001000, 0x0000404000400404, 0x0140100000010000, 0x0000000000000000,
    0x4000004000000000, 0x0100101001000041, 0x0000000000005000, 0x0010000000000000,
    0x4001000100000004, 0x0000000000000000, 0x0000000110000400, 0x0000000000001000,
    0x0000001000000000, 0x0000000001000000, 0x0000000000000400, 0x0010100000000400,
    0x0415010515400000, 0x0001155000005000, 0x0100000000041004, 0x0001400000000400,
    0x0040001000541441, 0x0100000004000040, 0x0400004000000000, 0x1000000100000000,
    0x0014010000040004, 0x0000000000040400, 0x0004000000000000, 0x0105100404100000,
    0x0000010001000400, 0x0001000000100001, 0x0400000000000000, 0x0000004400004000,
    0x0000000000001041, 0x0014000000001000, 0x0000000100000000, 0x0400000000000000,
    0x0000000400000000, 0x0000000000000100, 0x0000001000000010, 0x0000000404014500,
    0x4000000000010000, 0x0001144000000010, 0x0004000100000010, 0x4000000000400000,
    0x0000000000000000, 0x0000000000000000, 0x0040000400004000, 0x1040000000000045,
    0x0500000000000004, 0x0000050000000000, 0x0000000100010000,
];

#[rustfmt::skip]
const IQ2S_BITSET: [u64; 103] = [
    0x1555455551555555, 0x5545505155551105, 0x5010515414150514, 0x5550101111000455,
    0x5145541555555545, 0x5414555514555550, 0x1451000455401051, 0x1155154000105004,
    0x0540010110515555, 0x0040401051440455, 0x0000100510140100, 0x4551515554004000,
    0x5555541451151555, 0x5000145505155545, 0x0414000504414114, 0x1455551455455000,
    0x5505155540105154, 0x0514400010500414, 0x4000001000041401, 0x0140105154045155,
    0x0010500414550000, 0x1000041004000010, 0x5154000000000400, 0x0011010405415115,
    0x1401050540415054, 0x0104510010100004, 0x0514554400050000, 0x1440001050041455,
    0x0000110004140105, 0x0004000400010500, 0x1050001411000000, 0x0004150000400000,
    0x0000100000000000, 0x0140040000004004, 0x1555554555555000, 0x5505554550514414,
    0x1541401051541455, 0x4000005004145104, 0x4550515554555555, 0x1051541455550041,
    0x5004145500004150, 0x5514100000400010, 0x0001040041455051, 0x0100004140105154,
    0x0000400010500040, 0x1555455000000000, 0x5540005154145555, 0x0010500414550515,
    0x1400041401051440, 0x5154145555000000, 0x0414550000414010, 0x1400000040001050,
    0x0000000000110004, 0x0040414010515400, 0x0040001050000001, 0x1000100000000000,
    0x4400004000000000, 0x1040041451051545, 0x0004140105154000, 0x0400010400100010,
    0x1451010000000100, 0x0000004000105004, 0x0010001010000414, 0x0000000000040004,
    0x0000105000100000, 0x0010010000100000, 0x0000000000004000, 0x0000000400000000,
    0x5414114515404000, 0x1455450001411011, 0x1140004140005154, 0x0000000010500015,
    0x0041455011555400, 0x4140105154000105, 0x0010500001010000, 0x1000000000000050,
    0x0000000105000141, 0x4000010000014040, 0x0004000000000000, 0x5545010000400500,
    0x0000414010515410, 0x0000101050001411, 0x0000100004140000, 0x4010515440000000,
    0x1050004001000041, 0x1100000000004000, 0x0010001000000010, 0x0001100041400000,
    0x0000005000000000, 0x0000000000001100, 0x0040000000000000, 0x0000105410111100,
    0x0010000001040000, 0x4004100000000400, 0x5100014400000014, 0x0100000000400010,
    0x0000000010001040, 0x0000000000000000, 0x0040000000000004, 0x0100000000000040,
    0x0400004000000000, 0x0000011401400000, 0x0000000100001000,
];

#[rustfmt::skip]
const IQ3XXS_BITSET: [u64; 64] = [
    0x2800000402058a15, 0x010010020522050a, 0x200082008a050215, 0x0100000000200582,
    0x2800801080000800, 0x0000040004000082, 0x0010000020000000, 0x0002000800005100,
    0x00000180150a050a, 0x0000000000050205, 0x040000000102050a, 0x0040004002010005,
    0x0000010000000022, 0x0200004000110000, 0x0000000000000020, 0x0000000100040000,
    0x0000000402450a05, 0x018800000102052a, 0x0000200180058205, 0x1100000000001102,
    0x0000080020000000, 0x1000000200800008, 0x0000000000000000, 0x000000200000400a,
    0x04200100000a0502, 0x0000005002010005, 0x040004000020010a, 0x0000000008000200,
    0x0400008001000000, 0x0000200000040041, 0x0008000040001000, 0x0001000008000000,
    0x00008800a0008010, 0x1000000000000000, 0x0041000180010000, 0x0000002000000080,
    0x0010020000000010, 0x0100000800200000, 0x0000000000000000, 0x0000000001000520,
    0x0100000200000400, 0x0000200000400041, 0x0400000004001000, 0x0000080000000004,
    0x0400000000880100, 0x0000000002000004, 0x0000010000000000, 0x0000000400100000,
    0x0010005000100000, 0x0002000000020000, 0x0010000000008000, 0x0000000041000000,
    0x0000001000000000, 0x0000040000000020, 0x0000000008000000, 0x0000000000020008,
    0x00000400040001a8, 0x0000000100400000, 0x0000042000000400, 0x0001000008002001,
    0x0000000200020000, 0x0000000000100005, 0x0000000001000000, 0x0000000000000000,
];

#[rustfmt::skip]
const IQ1S_BITSET: [u64; 103] = [
    0x514202a085142555, 0xa28a2086a8314508, 0x14508514202a081a, 0xa005152545442082,
    0x8208001888208202, 0x0aaabb88a02a03a0, 0xaa0a0022000baa90, 0x4508514008a0828c,
    0x0851421450808821, 0x2a8008a09808308a, 0x4248208514214508, 0x20a0c22c01450855,
    0xa2aaa8242a00268a, 0x0028280808afe208, 0xa82028aa284202a0, 0xa8bab9089b0a2080,
    0x3aaaaea289aeca20, 0xb80e82bbbaeaeb7c, 0x2202920ed3caba22, 0x820aba8aa8202200,
    0x3ba2e04a2a000802, 0x81408100a22b2022, 0x8514012208288aaa, 0x5421450920821550,
    0x203aa8230208a085, 0xa208514254208284, 0x082a021450950820, 0x200248a08082a8b8,
    0xab2802a268a28208, 0x083082082085082a, 0xa085142145004045, 0x8229014500514200,
    0x1430a1082a828a00, 0x2145082882145005, 0x2aaa200202208514, 0xa828ae8ab1122000,
    0x0a820070a8aaa1ba, 0x8200840222280208, 0xaa2ab0eaa0804800, 0xa7daea22ba8b20c2,
    0xaa2ab092a86e8b8b, 0x48202a0c448a8b72, 0x20aa082a8a284084, 0xa09aafa222a2ccc8,
    0xa82a00020002a8e8, 0xa2a28ba080200088, 0xba0a328280a0ba28, 0x2ba0a2ebfebab8be,
    0x00a2ea280a8a08a2, 0xdeeaa4fa0c0232a1, 0xeb7ebe8d2ea82bef, 0xdeba7de6bf7ff7fa,
    0x12fa26bfff27fb69, 0x0ebeaa10228ae1e9, 0xae820ba8b208aa84, 0x62048083e924baff,
    0x002ba40aa8f2682c, 0x0012aae208082a02, 0x82c920a60a2a8202, 0x8c00a20028829089,
    0x6c00080882001380, 0x8abea602bbaaaa8a, 0xd02e976b8002caa0, 0xdeaa2e108210e9b2,
    0x820a0004a5d11528, 0x20a1010820828a00, 0xa0843222ba39aa82, 0x0262a28a00188009,
    0xac21450051441481, 0x20aa085142145082, 0x45082a120a87aa28, 0x08514208a0051421,
    0x22a240a002200145, 0x8a6a08a208008800, 0x0a200080aaaab86e, 0x5044082122c8e282,
    0x8515208a09514214, 0x2a2aaa080a861450, 0x21450851420a0080, 0xe2085142145000a8,
    0x082a82180a828820, 0x0a028bb08aaaa2aa, 0x0aaa80822820aa2a, 0x220288a900280828,
    0xba8a08b8280bbea0, 0xaef8a4baffaeb24b, 0x30a0b668285220aa, 0x6a220828020a80e6,
    0x2baaaa020a208062, 0x0808a2a0a9a2eaaa, 0x0e8200228aa02010, 0x400aa08514214500,
    0x4a0006a921450851, 0x440d1000a50802aa, 0x0514214508288214, 0x0020f2ac82820800,
    0x20ba0a280aaa0000, 0x280948820002a2ea, 0x0051454b110014e9, 0x5142145002a80145,
    0x400a288808248808, 0x02a0051401450008, 0x0000000145085140,
];

/// Exact 256-entry `IQ2_XXS` codebook (`iq2xxs_grid` in `ggml-common.h`).
/// Each `u64` packs 8 unsigned lane magnitudes from `{8, 25, 43}` (LE).
pub static IQ2XXS_GRID: [u64; 256] = unpack_base3_grid(&IQ2XXS_BITSET, [8, 25, 43]);

/// Exact 512-entry `IQ2_XS` codebook (`iq2xs_grid` in `ggml-common.h`).
/// Each `u64` packs 8 unsigned lane magnitudes from `{8, 25, 43}` (LE).
pub static IQ2XS_GRID: [u64; 512] = unpack_base3_grid(&IQ2XS_BITSET, [8, 25, 43]);

/// Exact 1024-entry `IQ2_S` codebook (`iq2s_grid` in `ggml-common.h`).
/// Each `u64` packs 8 unsigned lane magnitudes from `{8, 25, 43}` (LE).
pub static IQ2S_GRID: [u64; 1024] = unpack_base3_grid(&IQ2S_BITSET, [8, 25, 43]);

/// Exact 256-entry `IQ3_XXS` codebook (`iq3xxs_grid` in `ggml-common.h`).
/// Each `u32` packs 4 unsigned lane magnitudes from `{4, 12, 20, 28, 36, 44, 52, 62}` (LE).
pub static IQ3XXS_GRID: [u32; 256] = unpack_iq3xxs_grid(&IQ3XXS_BITSET);

/// Exact 2048-entry `IQ1_S` / `IQ1_M` codebook (`iq1s_grid` in `ggml-common.h`).
/// Each `u64` packs 8 signed `i8` trits from `{-1, 0, +1}` (LE).
pub static IQ1S_GRID: [u64; 2048] = unpack_base3_grid(&IQ1S_BITSET, [0xff, 0x00, 0x01]);

// ============================================================================
// Low-level SIMD 8-element inner accumulators (ARM64 NEON, x86_64 AVX2+FMA)
// ============================================================================

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
const SIGN_MASK_F32: [[u32; 4]; 16] = {
    let mut table = [[0u32; 4]; 16];
    let mut m = 0usize;
    while m < 16 {
        let mut j = 0usize;
        while j < 4 {
            table[m][j] = if (m & (1 << j)) != 0 { 0x8000_0000 } else { 0 };
            j += 1;
        }
        m += 1;
    }
    table
};

/// Accumulate 8 unsigned codebook bytes with per-lane sign bits into two NEON
/// `float32x4_t` accumulators (`w[j] * x[j]`, scale applied by the caller).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn acc8_u8_signed_neon(
    acc0: std::arch::aarch64::float32x4_t,
    acc1: std::arch::aarch64::float32x4_t,
    grid_u64: u64,
    signs: u8,
    x_ptr: *const f32,
) -> (
    std::arch::aarch64::float32x4_t,
    std::arch::aarch64::float32x4_t,
) {
    use std::arch::aarch64::*;
    let bytes = grid_u64.to_le_bytes();
    let raw_u8 = vld1_u8(bytes.as_ptr());
    let raw_u16 = vmovl_u8(raw_u8);
    let lo_f32 = vcvtq_f32_u32(vmovl_u16(vget_low_u16(raw_u16)));
    let hi_f32 = vcvtq_f32_u32(vmovl_u16(vget_high_u16(raw_u16)));
    let s_lo = vld1q_u32(SIGN_MASK_F32[usize::from(signs & 0x0f)].as_ptr());
    let s_hi = vld1q_u32(SIGN_MASK_F32[usize::from(signs >> 4)].as_ptr());
    let w_lo = vreinterpretq_f32_u32(veorq_u32(vreinterpretq_u32_f32(lo_f32), s_lo));
    let w_hi = vreinterpretq_f32_u32(veorq_u32(vreinterpretq_u32_f32(hi_f32), s_hi));
    (
        vfmaq_f32(acc0, w_lo, vld1q_f32(x_ptr)),
        vfmaq_f32(acc1, w_hi, vld1q_f32(x_ptr.add(4))),
    )
}

/// Accumulate 8 signed `i8` trits plus `vdelta` into two NEON `float32x4_t`
/// accumulators (`(grid[j] + delta) * x[j]`, scale applied by the caller).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn acc8_i8_delta_neon(
    acc0: std::arch::aarch64::float32x4_t,
    acc1: std::arch::aarch64::float32x4_t,
    grid_u64: u64,
    vdelta: std::arch::aarch64::float32x4_t,
    x_ptr: *const f32,
) -> (
    std::arch::aarch64::float32x4_t,
    std::arch::aarch64::float32x4_t,
) {
    use std::arch::aarch64::*;
    let bytes = grid_u64.to_le_bytes();
    let raw_s8 = vreinterpret_s8_u8(vld1_u8(bytes.as_ptr()));
    let raw_s16 = vmovl_s8(raw_s8);
    let lo_f32 = vaddq_f32(vcvtq_f32_s32(vmovl_s16(vget_low_s16(raw_s16))), vdelta);
    let hi_f32 = vaddq_f32(vcvtq_f32_s32(vmovl_s16(vget_high_s16(raw_s16))), vdelta);
    (
        vfmaq_f32(acc0, lo_f32, vld1q_f32(x_ptr)),
        vfmaq_f32(acc1, hi_f32, vld1q_f32(x_ptr.add(4))),
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn avx2_hsum_f32(v: std::arch::x86_64::__m256) -> f32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extractf128_ps::<1>(v);
    let lo = _mm256_castps256_ps128(v);
    let sum4 = _mm_add_ps(lo, hi);
    let shuf = _mm_movehl_ps(sum4, sum4);
    let sum2 = _mm_add_ps(sum4, shuf);
    let shuf2 = _mm_shuffle_ps::<0x55>(sum2, sum2);
    _mm_cvtss_f32(_mm_add_ss(sum2, shuf2))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn acc8_u8_signed_avx2(
    acc: std::arch::x86_64::__m256,
    grid_u64: u64,
    signs: u8,
    x_ptr: *const f32,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let v64 = _mm_cvtsi64_si128(grid_u64.to_le() as i64);
    let vf = _mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(v64));
    let s_lo = _mm_loadu_si128(SIGN_MASK_F32[usize::from(signs & 0x0f)].as_ptr() as *const __m128i);
    let s_hi = _mm_loadu_si128(SIGN_MASK_F32[usize::from(signs >> 4)].as_ptr() as *const __m128i);
    let smask = _mm256_set_m128i(s_hi, s_lo);
    let vw = _mm256_xor_ps(vf, _mm256_castsi256_ps(smask));
    _mm256_fmadd_ps(vw, _mm256_loadu_ps(x_ptr), acc)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn acc8_i8_delta_avx2(
    acc: std::arch::x86_64::__m256,
    grid_u64: u64,
    vdelta: std::arch::x86_64::__m256,
    x_ptr: *const f32,
) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    let v64 = _mm_cvtsi64_si128(grid_u64.to_le() as i64);
    let vw = _mm256_add_ps(_mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(v64)), vdelta);
    _mm256_fmadd_ps(vw, _mm256_loadu_ps(x_ptr), acc)
}

/// Multiply 16 unsigned codebook bytes (two 8-byte grid entries) with per-lane
/// sign bits by 16 contiguous `f32` activations in one 512-bit ZMM using
/// zero-table opmask `vpxord` sign flipping.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn mul16_u8_signed_avx512(
    grid_lo: u64,
    grid_hi: u64,
    signs_lo: u8,
    signs_hi: u8,
    x_ptr: *const f32,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let g128 = _mm_set_epi64x(grid_hi.to_le() as i64, grid_lo.to_le() as i64);
    let vf = _mm512_cvtepi32_ps(_mm512_cvtepu8_epi32(g128));
    let mask16: __mmask16 = u16::from(signs_lo) | (u16::from(signs_hi) << 8);
    let vi = _mm512_castps_si512(vf);
    let vw = _mm512_castsi512_ps(_mm512_mask_xor_epi32(
        vi,
        mask16,
        vi,
        _mm512_set1_epi32(i32::MIN),
    ));
    _mm512_mul_ps(vw, _mm512_loadu_ps(x_ptr))
}

/// FMA-accumulate 16 unsigned codebook bytes with per-lane sign bits into `acc`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn acc16_u8_signed_avx512(
    acc: std::arch::x86_64::__m512,
    grid_lo: u64,
    grid_hi: u64,
    signs_lo: u8,
    signs_hi: u8,
    x_ptr: *const f32,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let g128 = _mm_set_epi64x(grid_hi.to_le() as i64, grid_lo.to_le() as i64);
    let vf = _mm512_cvtepi32_ps(_mm512_cvtepu8_epi32(g128));
    let mask16: __mmask16 = u16::from(signs_lo) | (u16::from(signs_hi) << 8);
    let vi = _mm512_castps_si512(vf);
    let vw = _mm512_castsi512_ps(_mm512_mask_xor_epi32(
        vi,
        mask16,
        vi,
        _mm512_set1_epi32(i32::MIN),
    ));
    _mm512_fmadd_ps(vw, _mm512_loadu_ps(x_ptr), acc)
}

/// Multiply 16 signed `i8` trits plus `vdelta` by 16 contiguous `f32`
/// activations in one 512-bit ZMM.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn mul16_i8_delta_avx512(
    grid_lo: u64,
    grid_hi: u64,
    vdelta: std::arch::x86_64::__m512,
    x_ptr: *const f32,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let g128 = _mm_set_epi64x(grid_hi.to_le() as i64, grid_lo.to_le() as i64);
    let vw = _mm512_add_ps(_mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(g128)), vdelta);
    _mm512_mul_ps(vw, _mm512_loadu_ps(x_ptr))
}

/// FMA-accumulate 16 signed `i8` trits plus `vdelta` into `acc`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn acc16_i8_delta_avx512(
    acc: std::arch::x86_64::__m512,
    grid_lo: u64,
    grid_hi: u64,
    vdelta: std::arch::x86_64::__m512,
    x_ptr: *const f32,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;
    let g128 = _mm_set_epi64x(grid_hi.to_le() as i64, grid_lo.to_le() as i64);
    let vw = _mm512_add_ps(_mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(g128)), vdelta);
    _mm512_fmadd_ps(vw, _mm512_loadu_ps(x_ptr), acc)
}

#[inline]
fn dot8_u8_signed_scalar(grid_u64: u64, signs: u8, x: &[f32]) -> f32 {
    let g = grid_u64.to_le_bytes();
    let mut sum = 0.0f32;
    for j in 0..8 {
        let w = if (signs & KMASK_IQ2XS[j]) != 0 {
            -f32::from(g[j])
        } else {
            f32::from(g[j])
        };
        sum += w * x[j];
    }
    sum
}

#[inline]
fn dot8_i8_delta_scalar(grid_u64: u64, delta: f32, x: &[f32]) -> f32 {
    let g = grid_u64.to_le_bytes();
    let mut sum = 0.0f32;
    for j in 0..8 {
        sum += (f32::from(g[j] as i8) + delta) * x[j];
    }
    sum
}

// ============================================================================
// 1. IQ2_XXS (ggml_type = 16, 66 bytes / 256 elements)
// ============================================================================

/// Dequantize a single 66-byte `IQ2_XXS` block (`ggml_type = 16`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq2_xxs` bit-for-bit.
pub fn dequantize_iq2_xxs_block(block: &[u8; BYTES_IQ2_XXS], out: &mut [f32; QK_IQ2_XXS]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let qs = &block[2..66];

    let mut y_off = 0usize;
    for ib32 in 0..8 {
        let q = &qs[ib32 * 8..ib32 * 8 + 8];
        let aux32_1 = u32::from_le_bytes([q[4], q[5], q[6], q[7]]);
        let db = d * (0.5f32 + ((aux32_1 >> 28) as f32)) * 0.25f32;
        for (l, &q_idx) in q[..4].iter().enumerate() {
            let grid = IQ2XXS_GRID[usize::from(q_idx)].to_le_bytes();
            let signs = KSIGNS_IQ2XS[((aux32_1 >> (7 * l)) & 127) as usize];
            for j in 0..8 {
                let sign = if (signs & KMASK_IQ2XS[j]) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                out[y_off + j] = db * f32::from(grid[j]) * sign;
            }
            y_off += 8;
        }
    }
}

/// Dot product between a packed `IQ2_XXS` weight row and an `f32` activation
/// vector using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_iq2_xxs_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ2_XXS),
        "IQ2_XXS weight buffer length {} is not a multiple of {BYTES_IQ2_XXS}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ2_XXS;
    ensure!(
        x.len() == n_blocks * QK_IQ2_XXS,
        "activation length {} does not match {} IQ2_XXS blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ2_XXS
    );

    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_xxs_f32_avx512(w_raw, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_xxs_f32_avx2(w_raw, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_xxs_f32_neon(w_raw, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq2_xxs_f32_scalar(w_raw, x, n_blocks))
}

fn vec_dot_iq2_xxs_f32_scalar(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ2_XXS..(b + 1) * BYTES_IQ2_XXS];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let xb = &x[b * QK_IQ2_XXS..(b + 1) * QK_IQ2_XXS];

        for ib32 in 0..8 {
            let q = &qs[ib32 * 8..ib32 * 8 + 8];
            let aux32_1 = u32::from_le_bytes([q[4], q[5], q[6], q[7]]);
            let db = d * (0.5f32 + ((aux32_1 >> 28) as f32)) * 0.25f32;
            let mut sum32 = 0.0f32;
            for (l, &q_idx) in q[..4].iter().enumerate() {
                let grid = IQ2XXS_GRID[usize::from(q_idx)];
                let signs = KSIGNS_IQ2XS[((aux32_1 >> (7 * l)) & 127) as usize];
                let x_off = ib32 * 32 + l * 8;
                sum32 += dot8_u8_signed_scalar(grid, signs, &xb[x_off..x_off + 8]);
            }
            total += db * sum32;
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq2_xxs_f32_neon(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_XXS..(b + 1) * BYTES_IQ2_XXS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let x_base = x.as_ptr().add(b * QK_IQ2_XXS);

        for ib32 in 0..8 {
            let q = &qs[ib32 * 8..ib32 * 8 + 8];
            let aux32_1 = u32::from_le_bytes([q[4], q[5], q[6], q[7]]);
            let db = d * (0.5f32 + ((aux32_1 >> 28) as f32)) * 0.25f32;
            let mut acc0 = vdupq_n_f32(0.0);
            let mut acc1 = vdupq_n_f32(0.0);
            for (l, &q_idx) in q[..4].iter().enumerate() {
                let grid = *IQ2XXS_GRID.get_unchecked(usize::from(q_idx));
                let signs = *KSIGNS_IQ2XS.get_unchecked(((aux32_1 >> (7 * l)) & 127) as usize);
                (acc0, acc1) =
                    acc8_u8_signed_neon(acc0, acc1, grid, signs, x_base.add(ib32 * 32 + l * 8));
            }
            total += db * vaddvq_f32(vaddq_f32(acc0, acc1));
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn vec_dot_iq2_xxs_f32_avx512(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_IQ2_XXS) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x.as_ptr().add((b + 2) * QK_IQ2_XXS) as *const i8);
        }
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_XXS..(b + 1) * BYTES_IQ2_XXS);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let x_base = x.as_ptr().add(b * QK_IQ2_XXS);

        for ib32 in 0..8 {
            let q = &qs[ib32 * 8..ib32 * 8 + 8];
            let aux32_1 = u32::from_le_bytes([q[4], q[5], q[6], q[7]]);
            let db = d * (0.5f32 + ((aux32_1 >> 28) as f32)) * 0.25f32;
            let g0 = *IQ2XXS_GRID.get_unchecked(usize::from(q[0]));
            let g1 = *IQ2XXS_GRID.get_unchecked(usize::from(q[1]));
            let g2 = *IQ2XXS_GRID.get_unchecked(usize::from(q[2]));
            let g3 = *IQ2XXS_GRID.get_unchecked(usize::from(q[3]));
            let s0 = *KSIGNS_IQ2XS.get_unchecked((aux32_1 & 127) as usize);
            let s1 = *KSIGNS_IQ2XS.get_unchecked(((aux32_1 >> 7) & 127) as usize);
            let s2 = *KSIGNS_IQ2XS.get_unchecked(((aux32_1 >> 14) & 127) as usize);
            let s3 = *KSIGNS_IQ2XS.get_unchecked(((aux32_1 >> 21) & 127) as usize);
            let xp = x_base.add(ib32 * 32);
            let acc = mul16_u8_signed_avx512(g0, g1, s0, s1, xp);
            let acc = acc16_u8_signed_avx512(acc, g2, g3, s2, s3, xp.add(16));
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(db), acc, vtotal);
        }
    }
    _mm512_reduce_add_ps(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_iq2_xxs_f32_avx2(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_XXS..(b + 1) * BYTES_IQ2_XXS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let x_base = x.as_ptr().add(b * QK_IQ2_XXS);

        for ib32 in 0..8 {
            let q = &qs[ib32 * 8..ib32 * 8 + 8];
            let aux32_1 = u32::from_le_bytes([q[4], q[5], q[6], q[7]]);
            let db = d * (0.5f32 + ((aux32_1 >> 28) as f32)) * 0.25f32;
            let mut acc = _mm256_setzero_ps();
            for (l, &q_idx) in q[..4].iter().enumerate() {
                let grid = *IQ2XXS_GRID.get_unchecked(usize::from(q_idx));
                let signs = *KSIGNS_IQ2XS.get_unchecked(((aux32_1 >> (7 * l)) & 127) as usize);
                acc = acc8_u8_signed_avx2(acc, grid, signs, x_base.add(ib32 * 32 + l * 8));
            }
            total += db * avx2_hsum_f32(acc);
        }
    }
    total
}

// ============================================================================
// 2. IQ2_XS (ggml_type = 17, 74 bytes / 256 elements)
// ============================================================================

/// Dequantize a single 74-byte `IQ2_XS` block (`ggml_type = 17`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq2_xs` bit-for-bit.
pub fn dequantize_iq2_xs_block(block: &[u8; BYTES_IQ2_XS], out: &mut [f32; QK_IQ2_XS]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let qs = &block[2..66];
    let scales = &block[66..74];

    let mut y_off = 0usize;
    for (ib32, &sc) in scales.iter().enumerate() {
        let db = [
            d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32,
            d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32,
        ];
        for l in 0..4 {
            let q_off = 2 * (4 * ib32 + l);
            let q16 = u16::from_le_bytes([qs[q_off], qs[q_off + 1]]);
            let grid = IQ2XS_GRID[usize::from(q16 & 511)].to_le_bytes();
            let signs = KSIGNS_IQ2XS[usize::from(q16 >> 9)];
            let dl = db[l / 2];
            for j in 0..8 {
                let sign = if (signs & KMASK_IQ2XS[j]) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                out[y_off + j] = dl * f32::from(grid[j]) * sign;
            }
            y_off += 8;
        }
    }
}

/// Dot product between a packed `IQ2_XS` weight row and an `f32` activation
/// vector using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_iq2_xs_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ2_XS),
        "IQ2_XS weight buffer length {} is not a multiple of {BYTES_IQ2_XS}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ2_XS;
    ensure!(
        x.len() == n_blocks * QK_IQ2_XS,
        "activation length {} does not match {} IQ2_XS blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ2_XS
    );

    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_xs_f32_avx512(w_raw, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_xs_f32_avx2(w_raw, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_xs_f32_neon(w_raw, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq2_xs_f32_scalar(w_raw, x, n_blocks))
}

fn vec_dot_iq2_xs_f32_scalar(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ2_XS..(b + 1) * BYTES_IQ2_XS];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let scales = &blk[66..74];
        let xb = &x[b * QK_IQ2_XS..(b + 1) * QK_IQ2_XS];

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;
            let mut sum0 = 0.0f32;
            for l in 0..2 {
                let q_off = 2 * (4 * ib32 + l);
                let q16 = u16::from_le_bytes([qs[q_off], qs[q_off + 1]]);
                let grid = IQ2XS_GRID[usize::from(q16 & 511)];
                let signs = KSIGNS_IQ2XS[usize::from(q16 >> 9)];
                let x_off = ib32 * 32 + l * 8;
                sum0 += dot8_u8_signed_scalar(grid, signs, &xb[x_off..x_off + 8]);
            }
            let mut sum1 = 0.0f32;
            for l in 2..4 {
                let q_off = 2 * (4 * ib32 + l);
                let q16 = u16::from_le_bytes([qs[q_off], qs[q_off + 1]]);
                let grid = IQ2XS_GRID[usize::from(q16 & 511)];
                let signs = KSIGNS_IQ2XS[usize::from(q16 >> 9)];
                let x_off = ib32 * 32 + l * 8;
                sum1 += dot8_u8_signed_scalar(grid, signs, &xb[x_off..x_off + 8]);
            }
            total += db0 * sum0 + db1 * sum1;
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq2_xs_f32_neon(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_XS..(b + 1) * BYTES_IQ2_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let scales = &blk[66..74];
        let x_base = x.as_ptr().add(b * QK_IQ2_XS);

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;

            let mut acc0 = vdupq_n_f32(0.0);
            let mut acc1 = vdupq_n_f32(0.0);
            for l in 0..2 {
                let q_off = 2 * (4 * ib32 + l);
                let q16 = u16::from_le_bytes([qs[q_off], qs[q_off + 1]]);
                let grid = *IQ2XS_GRID.get_unchecked(usize::from(q16 & 511));
                let signs = *KSIGNS_IQ2XS.get_unchecked(usize::from(q16 >> 9));
                (acc0, acc1) =
                    acc8_u8_signed_neon(acc0, acc1, grid, signs, x_base.add(ib32 * 32 + l * 8));
            }
            let sum0 = vaddvq_f32(vaddq_f32(acc0, acc1));

            let mut acc2 = vdupq_n_f32(0.0);
            let mut acc3 = vdupq_n_f32(0.0);
            for l in 2..4 {
                let q_off = 2 * (4 * ib32 + l);
                let q16 = u16::from_le_bytes([qs[q_off], qs[q_off + 1]]);
                let grid = *IQ2XS_GRID.get_unchecked(usize::from(q16 & 511));
                let signs = *KSIGNS_IQ2XS.get_unchecked(usize::from(q16 >> 9));
                (acc2, acc3) =
                    acc8_u8_signed_neon(acc2, acc3, grid, signs, x_base.add(ib32 * 32 + l * 8));
            }
            let sum1 = vaddvq_f32(vaddq_f32(acc2, acc3));
            total += db0 * sum0 + db1 * sum1;
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn vec_dot_iq2_xs_f32_avx512(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_IQ2_XS) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x.as_ptr().add((b + 2) * QK_IQ2_XS) as *const i8);
        }
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_XS..(b + 1) * BYTES_IQ2_XS);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let scales = &blk[66..74];
        let x_base = x.as_ptr().add(b * QK_IQ2_XS);

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;
            let qbase = 8 * ib32;
            let q0 = u16::from_le_bytes([qs[qbase], qs[qbase + 1]]);
            let q1 = u16::from_le_bytes([qs[qbase + 2], qs[qbase + 3]]);
            let q2 = u16::from_le_bytes([qs[qbase + 4], qs[qbase + 5]]);
            let q3 = u16::from_le_bytes([qs[qbase + 6], qs[qbase + 7]]);
            let xp = x_base.add(ib32 * 32);

            let p0 = mul16_u8_signed_avx512(
                *IQ2XS_GRID.get_unchecked(usize::from(q0 & 511)),
                *IQ2XS_GRID.get_unchecked(usize::from(q1 & 511)),
                *KSIGNS_IQ2XS.get_unchecked(usize::from(q0 >> 9)),
                *KSIGNS_IQ2XS.get_unchecked(usize::from(q1 >> 9)),
                xp,
            );
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(db0), p0, vtotal);

            let p1 = mul16_u8_signed_avx512(
                *IQ2XS_GRID.get_unchecked(usize::from(q2 & 511)),
                *IQ2XS_GRID.get_unchecked(usize::from(q3 & 511)),
                *KSIGNS_IQ2XS.get_unchecked(usize::from(q2 >> 9)),
                *KSIGNS_IQ2XS.get_unchecked(usize::from(q3 >> 9)),
                xp.add(16),
            );
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(db1), p1, vtotal);
        }
    }
    _mm512_reduce_add_ps(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_iq2_xs_f32_avx2(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_XS..(b + 1) * BYTES_IQ2_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let scales = &blk[66..74];
        let x_base = x.as_ptr().add(b * QK_IQ2_XS);

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;

            let mut acc0 = _mm256_setzero_ps();
            for l in 0..2 {
                let q_off = 2 * (4 * ib32 + l);
                let q16 = u16::from_le_bytes([qs[q_off], qs[q_off + 1]]);
                let grid = *IQ2XS_GRID.get_unchecked(usize::from(q16 & 511));
                let signs = *KSIGNS_IQ2XS.get_unchecked(usize::from(q16 >> 9));
                acc0 = acc8_u8_signed_avx2(acc0, grid, signs, x_base.add(ib32 * 32 + l * 8));
            }
            let mut acc1 = _mm256_setzero_ps();
            for l in 2..4 {
                let q_off = 2 * (4 * ib32 + l);
                let q16 = u16::from_le_bytes([qs[q_off], qs[q_off + 1]]);
                let grid = *IQ2XS_GRID.get_unchecked(usize::from(q16 & 511));
                let signs = *KSIGNS_IQ2XS.get_unchecked(usize::from(q16 >> 9));
                acc1 = acc8_u8_signed_avx2(acc1, grid, signs, x_base.add(ib32 * 32 + l * 8));
            }
            total += db0 * avx2_hsum_f32(acc0) + db1 * avx2_hsum_f32(acc1);
        }
    }
    total
}

// ============================================================================
// 3. IQ2_S (ggml_type = 22, 82 bytes / 256 elements)
// ============================================================================

/// Dequantize a single 82-byte `IQ2_S` block (`ggml_type = 22`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq2_s` bit-for-bit.
pub fn dequantize_iq2_s_block(block: &[u8; BYTES_IQ2_S], out: &mut [f32; QK_IQ2_S]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let qs_all = &block[2..34];
    let signs_all = &block[34..66];
    let qh = &block[66..74];
    let scales = &block[74..82];

    let mut y_off = 0usize;
    for (ib32, &sc) in scales.iter().enumerate() {
        let db = [
            d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32,
            d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32,
        ];
        let qs = &qs_all[ib32 * 4..ib32 * 4 + 4];
        let signs = &signs_all[ib32 * 4..ib32 * 4 + 4];
        let h = usize::from(qh[ib32]);
        for l in 0..4 {
            let dl = db[l / 2];
            let idx = usize::from(qs[l]) | ((h << (8 - 2 * l)) & 0x300);
            let grid = IQ2S_GRID[idx].to_le_bytes();
            let sig = signs[l];
            for j in 0..8 {
                let sign = if (sig & KMASK_IQ2XS[j]) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                out[y_off + j] = dl * f32::from(grid[j]) * sign;
            }
            y_off += 8;
        }
    }
}

/// Dot product between a packed `IQ2_S` weight row and an `f32` activation
/// vector using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_iq2_s_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ2_S),
        "IQ2_S weight buffer length {} is not a multiple of {BYTES_IQ2_S}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ2_S;
    ensure!(
        x.len() == n_blocks * QK_IQ2_S,
        "activation length {} does not match {} IQ2_S blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ2_S
    );

    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_s_f32_avx512(w_raw, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_s_f32_avx2(w_raw, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq2_s_f32_neon(w_raw, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq2_s_f32_scalar(w_raw, x, n_blocks))
}

fn vec_dot_iq2_s_f32_scalar(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ2_S..(b + 1) * BYTES_IQ2_S];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let signs_all = &blk[34..66];
        let qh = &blk[66..74];
        let scales = &blk[74..82];
        let xb = &x[b * QK_IQ2_S..(b + 1) * QK_IQ2_S];

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;
            let qs = &qs_all[ib32 * 4..ib32 * 4 + 4];
            let signs = &signs_all[ib32 * 4..ib32 * 4 + 4];
            let h = usize::from(qh[ib32]);

            let mut sum0 = 0.0f32;
            for l in 0..2 {
                let idx = usize::from(qs[l]) | ((h << (8 - 2 * l)) & 0x300);
                let x_off = ib32 * 32 + l * 8;
                sum0 += dot8_u8_signed_scalar(IQ2S_GRID[idx], signs[l], &xb[x_off..x_off + 8]);
            }
            let mut sum1 = 0.0f32;
            for l in 2..4 {
                let idx = usize::from(qs[l]) | ((h << (8 - 2 * l)) & 0x300);
                let x_off = ib32 * 32 + l * 8;
                sum1 += dot8_u8_signed_scalar(IQ2S_GRID[idx], signs[l], &xb[x_off..x_off + 8]);
            }
            total += db0 * sum0 + db1 * sum1;
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq2_s_f32_neon(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_S..(b + 1) * BYTES_IQ2_S);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let signs_all = &blk[34..66];
        let qh = &blk[66..74];
        let scales = &blk[74..82];
        let x_base = x.as_ptr().add(b * QK_IQ2_S);

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;
            let qs = &qs_all[ib32 * 4..ib32 * 4 + 4];
            let signs = &signs_all[ib32 * 4..ib32 * 4 + 4];
            let h = usize::from(qh[ib32]);

            let mut acc0 = vdupq_n_f32(0.0);
            let mut acc1 = vdupq_n_f32(0.0);
            for l in 0..2 {
                let idx = usize::from(qs[l]) | ((h << (8 - 2 * l)) & 0x300);
                let grid = *IQ2S_GRID.get_unchecked(idx);
                (acc0, acc1) =
                    acc8_u8_signed_neon(acc0, acc1, grid, signs[l], x_base.add(ib32 * 32 + l * 8));
            }
            let sum0 = vaddvq_f32(vaddq_f32(acc0, acc1));

            let mut acc2 = vdupq_n_f32(0.0);
            let mut acc3 = vdupq_n_f32(0.0);
            for l in 2..4 {
                let idx = usize::from(qs[l]) | ((h << (8 - 2 * l)) & 0x300);
                let grid = *IQ2S_GRID.get_unchecked(idx);
                (acc2, acc3) =
                    acc8_u8_signed_neon(acc2, acc3, grid, signs[l], x_base.add(ib32 * 32 + l * 8));
            }
            let sum1 = vaddvq_f32(vaddq_f32(acc2, acc3));
            total += db0 * sum0 + db1 * sum1;
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn vec_dot_iq2_s_f32_avx512(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_IQ2_S) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x.as_ptr().add((b + 2) * QK_IQ2_S) as *const i8);
        }
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_S..(b + 1) * BYTES_IQ2_S);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let signs_all = &blk[34..66];
        let qh = &blk[66..74];
        let scales = &blk[74..82];
        let x_base = x.as_ptr().add(b * QK_IQ2_S);

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;
            let qs = &qs_all[ib32 * 4..ib32 * 4 + 4];
            let signs = &signs_all[ib32 * 4..ib32 * 4 + 4];
            let h = usize::from(qh[ib32]);
            let xp = x_base.add(ib32 * 32);

            let idx0 = usize::from(qs[0]) | ((h << 8) & 0x300);
            let idx1 = usize::from(qs[1]) | ((h << 6) & 0x300);
            let idx2 = usize::from(qs[2]) | ((h << 4) & 0x300);
            let idx3 = usize::from(qs[3]) | ((h << 2) & 0x300);

            let p0 = mul16_u8_signed_avx512(
                *IQ2S_GRID.get_unchecked(idx0),
                *IQ2S_GRID.get_unchecked(idx1),
                signs[0],
                signs[1],
                xp,
            );
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(db0), p0, vtotal);

            let p1 = mul16_u8_signed_avx512(
                *IQ2S_GRID.get_unchecked(idx2),
                *IQ2S_GRID.get_unchecked(idx3),
                signs[2],
                signs[3],
                xp.add(16),
            );
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(db1), p1, vtotal);
        }
    }
    _mm512_reduce_add_ps(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_iq2_s_f32_avx2(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ2_S..(b + 1) * BYTES_IQ2_S);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let signs_all = &blk[34..66];
        let qh = &blk[66..74];
        let scales = &blk[74..82];
        let x_base = x.as_ptr().add(b * QK_IQ2_S);

        for (ib32, &sc) in scales.iter().enumerate() {
            let db0 = d * (0.5f32 + f32::from(sc & 0x0f)) * 0.25f32;
            let db1 = d * (0.5f32 + f32::from(sc >> 4)) * 0.25f32;
            let qs = &qs_all[ib32 * 4..ib32 * 4 + 4];
            let signs = &signs_all[ib32 * 4..ib32 * 4 + 4];
            let h = usize::from(qh[ib32]);

            let mut acc0 = _mm256_setzero_ps();
            for l in 0..2 {
                let idx = usize::from(qs[l]) | ((h << (8 - 2 * l)) & 0x300);
                let grid = *IQ2S_GRID.get_unchecked(idx);
                acc0 = acc8_u8_signed_avx2(acc0, grid, signs[l], x_base.add(ib32 * 32 + l * 8));
            }
            let mut acc1 = _mm256_setzero_ps();
            for l in 2..4 {
                let idx = usize::from(qs[l]) | ((h << (8 - 2 * l)) & 0x300);
                let grid = *IQ2S_GRID.get_unchecked(idx);
                acc1 = acc8_u8_signed_avx2(acc1, grid, signs[l], x_base.add(ib32 * 32 + l * 8));
            }
            total += db0 * avx2_hsum_f32(acc0) + db1 * avx2_hsum_f32(acc1);
        }
    }
    total
}

// ============================================================================
// 4. IQ3_XXS (ggml_type = 18, 98 bytes / 256 elements)
// ============================================================================

/// Dequantize a single 98-byte `IQ3_XXS` block (`ggml_type = 18`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq3_xxs` bit-for-bit.
pub fn dequantize_iq3_xxs_block(block: &[u8; BYTES_IQ3_XXS], out: &mut [f32; QK_IQ3_XXS]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let qs_all = &block[2..66];
    let scales_and_signs = &block[66..98];

    let mut y_off = 0usize;
    for ib32 in 0..8 {
        let aux32 = u32::from_le_bytes([
            scales_and_signs[4 * ib32],
            scales_and_signs[4 * ib32 + 1],
            scales_and_signs[4 * ib32 + 2],
            scales_and_signs[4 * ib32 + 3],
        ]);
        let db = d * (0.5f32 + ((aux32 >> 28) as f32)) * 0.5f32;
        let qs = &qs_all[ib32 * 8..ib32 * 8 + 8];
        for l in 0..4 {
            let signs = KSIGNS_IQ2XS[((aux32 >> (7 * l)) & 127) as usize];
            let grid1 = IQ3XXS_GRID[usize::from(qs[2 * l])].to_le_bytes();
            let grid2 = IQ3XXS_GRID[usize::from(qs[2 * l + 1])].to_le_bytes();
            for j in 0..4 {
                let s1 = if (signs & KMASK_IQ2XS[j]) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                let s2 = if (signs & KMASK_IQ2XS[j + 4]) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                out[y_off + j] = db * f32::from(grid1[j]) * s1;
                out[y_off + j + 4] = db * f32::from(grid2[j]) * s2;
            }
            y_off += 8;
        }
    }
}

/// Dot product between a packed `IQ3_XXS` weight row and an `f32` activation
/// vector using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_iq3_xxs_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ3_XXS),
        "IQ3_XXS weight buffer length {} is not a multiple of {BYTES_IQ3_XXS}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ3_XXS;
    ensure!(
        x.len() == n_blocks * QK_IQ3_XXS,
        "activation length {} does not match {} IQ3_XXS blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ3_XXS
    );

    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq3_xxs_f32_avx512(w_raw, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq3_xxs_f32_avx2(w_raw, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq3_xxs_f32_neon(w_raw, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq3_xxs_f32_scalar(w_raw, x, n_blocks))
}

fn vec_dot_iq3_xxs_f32_scalar(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ3_XXS..(b + 1) * BYTES_IQ3_XXS];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..66];
        let scales_and_signs = &blk[66..98];
        let xb = &x[b * QK_IQ3_XXS..(b + 1) * QK_IQ3_XXS];

        for ib32 in 0..8 {
            let aux32 = u32::from_le_bytes([
                scales_and_signs[4 * ib32],
                scales_and_signs[4 * ib32 + 1],
                scales_and_signs[4 * ib32 + 2],
                scales_and_signs[4 * ib32 + 3],
            ]);
            let db = d * (0.5f32 + ((aux32 >> 28) as f32)) * 0.5f32;
            let qs = &qs_all[ib32 * 8..ib32 * 8 + 8];
            let mut sum32 = 0.0f32;
            for l in 0..4 {
                let signs = KSIGNS_IQ2XS[((aux32 >> (7 * l)) & 127) as usize];
                let g1 = u64::from(IQ3XXS_GRID[usize::from(qs[2 * l])]);
                let g2 = u64::from(IQ3XXS_GRID[usize::from(qs[2 * l + 1])]);
                let grid8 = g1 | (g2 << 32);
                let x_off = ib32 * 32 + l * 8;
                sum32 += dot8_u8_signed_scalar(grid8, signs, &xb[x_off..x_off + 8]);
            }
            total += db * sum32;
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq3_xxs_f32_neon(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ3_XXS..(b + 1) * BYTES_IQ3_XXS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..66];
        let scales_and_signs = &blk[66..98];
        let x_base = x.as_ptr().add(b * QK_IQ3_XXS);

        for ib32 in 0..8 {
            let aux32 = u32::from_le_bytes([
                scales_and_signs[4 * ib32],
                scales_and_signs[4 * ib32 + 1],
                scales_and_signs[4 * ib32 + 2],
                scales_and_signs[4 * ib32 + 3],
            ]);
            let db = d * (0.5f32 + ((aux32 >> 28) as f32)) * 0.5f32;
            let qs = &qs_all[ib32 * 8..ib32 * 8 + 8];
            let mut acc0 = vdupq_n_f32(0.0);
            let mut acc1 = vdupq_n_f32(0.0);
            for l in 0..4 {
                let signs = *KSIGNS_IQ2XS.get_unchecked(((aux32 >> (7 * l)) & 127) as usize);
                let g1 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[2 * l])));
                let g2 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[2 * l + 1])));
                let grid8 = g1 | (g2 << 32);
                (acc0, acc1) =
                    acc8_u8_signed_neon(acc0, acc1, grid8, signs, x_base.add(ib32 * 32 + l * 8));
            }
            total += db * vaddvq_f32(vaddq_f32(acc0, acc1));
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn vec_dot_iq3_xxs_f32_avx512(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_IQ3_XXS) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x.as_ptr().add((b + 2) * QK_IQ3_XXS) as *const i8);
        }
        let blk = w_raw.get_unchecked(b * BYTES_IQ3_XXS..(b + 1) * BYTES_IQ3_XXS);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..66];
        let scales_and_signs = &blk[66..98];
        let x_base = x.as_ptr().add(b * QK_IQ3_XXS);

        for ib32 in 0..8 {
            let aux32 = u32::from_le_bytes([
                scales_and_signs[4 * ib32],
                scales_and_signs[4 * ib32 + 1],
                scales_and_signs[4 * ib32 + 2],
                scales_and_signs[4 * ib32 + 3],
            ]);
            let db = d * (0.5f32 + ((aux32 >> 28) as f32)) * 0.5f32;
            let qs = &qs_all[ib32 * 8..ib32 * 8 + 8];
            let g0 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[0])))
                | (u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[1]))) << 32);
            let g1 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[2])))
                | (u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[3]))) << 32);
            let g2 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[4])))
                | (u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[5]))) << 32);
            let g3 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[6])))
                | (u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[7]))) << 32);
            let s0 = *KSIGNS_IQ2XS.get_unchecked((aux32 & 127) as usize);
            let s1 = *KSIGNS_IQ2XS.get_unchecked(((aux32 >> 7) & 127) as usize);
            let s2 = *KSIGNS_IQ2XS.get_unchecked(((aux32 >> 14) & 127) as usize);
            let s3 = *KSIGNS_IQ2XS.get_unchecked(((aux32 >> 21) & 127) as usize);
            let xp = x_base.add(ib32 * 32);
            let acc = mul16_u8_signed_avx512(g0, g1, s0, s1, xp);
            let acc = acc16_u8_signed_avx512(acc, g2, g3, s2, s3, xp.add(16));
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(db), acc, vtotal);
        }
    }
    _mm512_reduce_add_ps(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_iq3_xxs_f32_avx2(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ3_XXS..(b + 1) * BYTES_IQ3_XXS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..66];
        let scales_and_signs = &blk[66..98];
        let x_base = x.as_ptr().add(b * QK_IQ3_XXS);

        for ib32 in 0..8 {
            let aux32 = u32::from_le_bytes([
                scales_and_signs[4 * ib32],
                scales_and_signs[4 * ib32 + 1],
                scales_and_signs[4 * ib32 + 2],
                scales_and_signs[4 * ib32 + 3],
            ]);
            let db = d * (0.5f32 + ((aux32 >> 28) as f32)) * 0.5f32;
            let qs = &qs_all[ib32 * 8..ib32 * 8 + 8];
            let mut acc = _mm256_setzero_ps();
            for l in 0..4 {
                let signs = *KSIGNS_IQ2XS.get_unchecked(((aux32 >> (7 * l)) & 127) as usize);
                let g1 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[2 * l])));
                let g2 = u64::from(*IQ3XXS_GRID.get_unchecked(usize::from(qs[2 * l + 1])));
                let grid8 = g1 | (g2 << 32);
                acc = acc8_u8_signed_avx2(acc, grid8, signs, x_base.add(ib32 * 32 + l * 8));
            }
            total += db * avx2_hsum_f32(acc);
        }
    }
    total
}

// ============================================================================
// 5. IQ1_S (ggml_type = 19, 50 bytes / 256 elements)
// ============================================================================

/// Dequantize a single 50-byte `IQ1_S` block (`ggml_type = 19`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq1_s` bit-for-bit.
pub fn dequantize_iq1_s_block(block: &[u8; BYTES_IQ1_S], out: &mut [f32; QK_IQ1_S]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let qs_all = &block[2..34];
    let qh_bytes = &block[34..50];

    let mut y_off = 0usize;
    for ib in 0..8 {
        let qh = u16::from_le_bytes([qh_bytes[2 * ib], qh_bytes[2 * ib + 1]]);
        let dl = d * f32::from(2 * ((qh >> 12) & 7) + 1);
        let delta = if (qh & 0x8000) != 0 {
            -IQ1S_DELTA
        } else {
            IQ1S_DELTA
        };
        let qs = &qs_all[ib * 4..ib * 4 + 4];
        for (l, &q_lo) in qs.iter().enumerate() {
            let idx = usize::from(q_lo) | ((usize::from((qh >> (3 * l)) & 7)) << 8);
            let grid = IQ1S_GRID[idx].to_le_bytes();
            for j in 0..8 {
                out[y_off + j] = dl * (f32::from(grid[j] as i8) + delta);
            }
            y_off += 8;
        }
    }
}

/// Dot product between a packed `IQ1_S` weight row and an `f32` activation
/// vector using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_iq1_s_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ1_S),
        "IQ1_S weight buffer length {} is not a multiple of {BYTES_IQ1_S}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ1_S;
    ensure!(
        x.len() == n_blocks * QK_IQ1_S,
        "activation length {} does not match {} IQ1_S blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ1_S
    );

    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq1_s_f32_avx512(w_raw, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq1_s_f32_avx2(w_raw, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq1_s_f32_neon(w_raw, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq1_s_f32_scalar(w_raw, x, n_blocks))
}

fn vec_dot_iq1_s_f32_scalar(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ1_S..(b + 1) * BYTES_IQ1_S];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let qh_bytes = &blk[34..50];
        let xb = &x[b * QK_IQ1_S..(b + 1) * QK_IQ1_S];

        for ib in 0..8 {
            let qh = u16::from_le_bytes([qh_bytes[2 * ib], qh_bytes[2 * ib + 1]]);
            let dl = d * f32::from(2 * ((qh >> 12) & 7) + 1);
            let delta = if (qh & 0x8000) != 0 {
                -IQ1S_DELTA
            } else {
                IQ1S_DELTA
            };
            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let mut sum32 = 0.0f32;
            for (l, &q_lo) in qs.iter().enumerate() {
                let idx = usize::from(q_lo) | ((usize::from((qh >> (3 * l)) & 7)) << 8);
                let x_off = ib * 32 + l * 8;
                sum32 += dot8_i8_delta_scalar(IQ1S_GRID[idx], delta, &xb[x_off..x_off + 8]);
            }
            total += dl * sum32;
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq1_s_f32_neon(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ1_S..(b + 1) * BYTES_IQ1_S);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let qh_bytes = &blk[34..50];
        let x_base = x.as_ptr().add(b * QK_IQ1_S);

        for ib in 0..8 {
            let qh = u16::from_le_bytes([qh_bytes[2 * ib], qh_bytes[2 * ib + 1]]);
            let dl = d * f32::from(2 * ((qh >> 12) & 7) + 1);
            let delta = if (qh & 0x8000) != 0 {
                -IQ1S_DELTA
            } else {
                IQ1S_DELTA
            };
            let vdelta = vdupq_n_f32(delta);
            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let mut acc0 = vdupq_n_f32(0.0);
            let mut acc1 = vdupq_n_f32(0.0);
            for (l, &q_lo) in qs.iter().enumerate() {
                let idx = usize::from(q_lo) | ((usize::from((qh >> (3 * l)) & 7)) << 8);
                let grid = *IQ1S_GRID.get_unchecked(idx);
                (acc0, acc1) =
                    acc8_i8_delta_neon(acc0, acc1, grid, vdelta, x_base.add(ib * 32 + l * 8));
            }
            total += dl * vaddvq_f32(vaddq_f32(acc0, acc1));
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn vec_dot_iq1_s_f32_avx512(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    let vpos = _mm512_set1_ps(IQ1S_DELTA);
    let vneg = _mm512_set1_ps(-IQ1S_DELTA);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_IQ1_S) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x.as_ptr().add((b + 2) * QK_IQ1_S) as *const i8);
        }
        let blk = w_raw.get_unchecked(b * BYTES_IQ1_S..(b + 1) * BYTES_IQ1_S);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let qh_bytes = &blk[34..50];
        let x_base = x.as_ptr().add(b * QK_IQ1_S);

        for ib in 0..8 {
            let qh = u16::from_le_bytes([qh_bytes[2 * ib], qh_bytes[2 * ib + 1]]);
            let dl = d * f32::from(2 * ((qh >> 12) & 7) + 1);
            let vdelta = if (qh & 0x8000) != 0 { vneg } else { vpos };
            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let idx0 = usize::from(qs[0]) | (usize::from(qh & 7) << 8);
            let idx1 = usize::from(qs[1]) | (usize::from((qh >> 3) & 7) << 8);
            let idx2 = usize::from(qs[2]) | (usize::from((qh >> 6) & 7) << 8);
            let idx3 = usize::from(qs[3]) | (usize::from((qh >> 9) & 7) << 8);
            let xp = x_base.add(ib * 32);

            let acc = mul16_i8_delta_avx512(
                *IQ1S_GRID.get_unchecked(idx0),
                *IQ1S_GRID.get_unchecked(idx1),
                vdelta,
                xp,
            );
            let acc = acc16_i8_delta_avx512(
                acc,
                *IQ1S_GRID.get_unchecked(idx2),
                *IQ1S_GRID.get_unchecked(idx3),
                vdelta,
                xp.add(16),
            );
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(dl), acc, vtotal);
        }
    }
    _mm512_reduce_add_ps(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_iq1_s_f32_avx2(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ1_S..(b + 1) * BYTES_IQ1_S);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs_all = &blk[2..34];
        let qh_bytes = &blk[34..50];
        let x_base = x.as_ptr().add(b * QK_IQ1_S);

        for ib in 0..8 {
            let qh = u16::from_le_bytes([qh_bytes[2 * ib], qh_bytes[2 * ib + 1]]);
            let dl = d * f32::from(2 * ((qh >> 12) & 7) + 1);
            let delta = if (qh & 0x8000) != 0 {
                -IQ1S_DELTA
            } else {
                IQ1S_DELTA
            };
            let vdelta = _mm256_set1_ps(delta);
            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let mut acc = _mm256_setzero_ps();
            for (l, &q_lo) in qs.iter().enumerate() {
                let idx = usize::from(q_lo) | ((usize::from((qh >> (3 * l)) & 7)) << 8);
                let grid = *IQ1S_GRID.get_unchecked(idx);
                acc = acc8_i8_delta_avx2(acc, grid, vdelta, x_base.add(ib * 32 + l * 8));
            }
            total += dl * avx2_hsum_f32(acc);
        }
    }
    total
}

// ============================================================================
// 6. IQ1_M (ggml_type = 29, 56 bytes / 256 elements)
// ============================================================================

/// Unpack the four little-endian `u16` scale words and the embedded FP16
/// superblock scale `d` from the 8-byte `scales` trailer of an `IQ1_M` block.
#[inline]
fn decode_iq1_m_scales(scales: &[u8]) -> ([u16; 4], f32) {
    let sc = [
        u16::from_le_bytes([scales[0], scales[1]]),
        u16::from_le_bytes([scales[2], scales[3]]),
        u16::from_le_bytes([scales[4], scales[5]]),
        u16::from_le_bytes([scales[6], scales[7]]),
    ];
    let d_bits =
        (sc[0] >> 12) | ((sc[1] >> 8) & 0x00f0) | ((sc[2] >> 4) & 0x0f00) | (sc[3] & 0xf000);
    (sc, f16_to_f32(d_bits))
}

/// Dequantize a single 56-byte `IQ1_M` block (`ggml_type = 29`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq1_m` bit-for-bit.
pub fn dequantize_iq1_m_block(block: &[u8; BYTES_IQ1_M], out: &mut [f32; QK_IQ1_M]) {
    let qs_all = &block[0..32];
    let qh_all = &block[32..48];
    let (sc, d) = decode_iq1_m_scales(&block[48..56]);

    let mut y_off = 0usize;
    for ib in 0..8 {
        let s_word = sc[ib / 2];
        let shift = 6 * (ib % 2);
        let dl1 = d * f32::from(2 * ((s_word >> shift) & 0x7) + 1);
        let dl2 = d * f32::from(2 * ((s_word >> (shift + 3)) & 0x7) + 1);

        let qs = &qs_all[ib * 4..ib * 4 + 4];
        let h0 = qh_all[ib * 2];
        let h1 = qh_all[ib * 2 + 1];

        let idx = [
            usize::from(qs[0]) | ((usize::from(h0) << 8) & 0x700),
            usize::from(qs[1]) | ((usize::from(h0) << 4) & 0x700),
            usize::from(qs[2]) | ((usize::from(h1) << 8) & 0x700),
            usize::from(qs[3]) | ((usize::from(h1) << 4) & 0x700),
        ];
        let delta = [
            if (h0 & 0x08) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            },
            if (h0 & 0x80) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            },
            if (h1 & 0x08) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            },
            if (h1 & 0x80) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            },
        ];

        for l in 0..2 {
            let grid = IQ1S_GRID[idx[l]].to_le_bytes();
            let dl_delta = delta[l];
            for j in 0..8 {
                out[y_off + j] = dl1 * (f32::from(grid[j] as i8) + dl_delta);
            }
            y_off += 8;
        }
        for l in 2..4 {
            let grid = IQ1S_GRID[idx[l]].to_le_bytes();
            let dl_delta = delta[l];
            for j in 0..8 {
                out[y_off + j] = dl2 * (f32::from(grid[j] as i8) + dl_delta);
            }
            y_off += 8;
        }
    }
}

/// Dot product between a packed `IQ1_M` weight row and an `f32` activation
/// vector using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_iq1_m_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ1_M),
        "IQ1_M weight buffer length {} is not a multiple of {BYTES_IQ1_M}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ1_M;
    ensure!(
        x.len() == n_blocks * QK_IQ1_M,
        "activation length {} does not match {} IQ1_M blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ1_M
    );

    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq1_m_f32_avx512(w_raw, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq1_m_f32_avx2(w_raw, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified above; buffer lengths validated above.
            return Ok(unsafe { vec_dot_iq1_m_f32_neon(w_raw, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq1_m_f32_scalar(w_raw, x, n_blocks))
}

fn vec_dot_iq1_m_f32_scalar(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ1_M..(b + 1) * BYTES_IQ1_M];
        let qs_all = &blk[0..32];
        let qh_all = &blk[32..48];
        let (sc, d) = decode_iq1_m_scales(&blk[48..56]);
        let xb = &x[b * QK_IQ1_M..(b + 1) * QK_IQ1_M];

        for ib in 0..8 {
            let s_word = sc[ib / 2];
            let shift = 6 * (ib % 2);
            let dl1 = d * f32::from(2 * ((s_word >> shift) & 0x7) + 1);
            let dl2 = d * f32::from(2 * ((s_word >> (shift + 3)) & 0x7) + 1);

            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let h0 = qh_all[ib * 2];
            let h1 = qh_all[ib * 2 + 1];

            let idx0 = usize::from(qs[0]) | ((usize::from(h0) << 8) & 0x700);
            let idx1 = usize::from(qs[1]) | ((usize::from(h0) << 4) & 0x700);
            let idx2 = usize::from(qs[2]) | ((usize::from(h1) << 8) & 0x700);
            let idx3 = usize::from(qs[3]) | ((usize::from(h1) << 4) & 0x700);

            let d0 = if (h0 & 0x08) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            };
            let d1 = if (h0 & 0x80) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            };
            let d2 = if (h1 & 0x08) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            };
            let d3 = if (h1 & 0x80) != 0 {
                -IQ1M_DELTA
            } else {
                IQ1M_DELTA
            };

            let x_off = ib * 32;
            let sum1 = dot8_i8_delta_scalar(IQ1S_GRID[idx0], d0, &xb[x_off..x_off + 8])
                + dot8_i8_delta_scalar(IQ1S_GRID[idx1], d1, &xb[x_off + 8..x_off + 16]);
            let sum2 = dot8_i8_delta_scalar(IQ1S_GRID[idx2], d2, &xb[x_off + 16..x_off + 24])
                + dot8_i8_delta_scalar(IQ1S_GRID[idx3], d3, &xb[x_off + 24..x_off + 32]);
            total += dl1 * sum1 + dl2 * sum2;
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq1_m_f32_neon(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let vpos = vdupq_n_f32(IQ1M_DELTA);
    let vneg = vdupq_n_f32(-IQ1M_DELTA);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ1_M..(b + 1) * BYTES_IQ1_M);
        let qs_all = &blk[0..32];
        let qh_all = &blk[32..48];
        let (sc, d) = decode_iq1_m_scales(&blk[48..56]);
        let x_base = x.as_ptr().add(b * QK_IQ1_M);

        for ib in 0..8 {
            let s_word = sc[ib / 2];
            let shift = 6 * (ib % 2);
            let dl1 = d * f32::from(2 * ((s_word >> shift) & 0x7) + 1);
            let dl2 = d * f32::from(2 * ((s_word >> (shift + 3)) & 0x7) + 1);

            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let h0 = qh_all[ib * 2];
            let h1 = qh_all[ib * 2 + 1];

            let idx0 = usize::from(qs[0]) | ((usize::from(h0) << 8) & 0x700);
            let idx1 = usize::from(qs[1]) | ((usize::from(h0) << 4) & 0x700);
            let idx2 = usize::from(qs[2]) | ((usize::from(h1) << 8) & 0x700);
            let idx3 = usize::from(qs[3]) | ((usize::from(h1) << 4) & 0x700);

            let x_ib = x_base.add(ib * 32);
            let (acc0, acc1) = acc8_i8_delta_neon(
                vdupq_n_f32(0.0),
                vdupq_n_f32(0.0),
                *IQ1S_GRID.get_unchecked(idx0),
                if (h0 & 0x08) != 0 { vneg } else { vpos },
                x_ib,
            );
            let (acc0, acc1) = acc8_i8_delta_neon(
                acc0,
                acc1,
                *IQ1S_GRID.get_unchecked(idx1),
                if (h0 & 0x80) != 0 { vneg } else { vpos },
                x_ib.add(8),
            );
            let sum1 = vaddvq_f32(vaddq_f32(acc0, acc1));

            let (acc2, acc3) = acc8_i8_delta_neon(
                vdupq_n_f32(0.0),
                vdupq_n_f32(0.0),
                *IQ1S_GRID.get_unchecked(idx2),
                if (h1 & 0x08) != 0 { vneg } else { vpos },
                x_ib.add(16),
            );
            let (acc2, acc3) = acc8_i8_delta_neon(
                acc2,
                acc3,
                *IQ1S_GRID.get_unchecked(idx3),
                if (h1 & 0x80) != 0 { vneg } else { vpos },
                x_ib.add(24),
            );
            let sum2 = vaddvq_f32(vaddq_f32(acc2, acc3));
            total += dl1 * sum1 + dl2 * sum2;
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn vec_dot_iq1_m_f32_avx512(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    let vpos = _mm512_set1_ps(IQ1M_DELTA);
    let vneg = _mm512_set1_ps(-IQ1M_DELTA);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_IQ1_M) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x.as_ptr().add((b + 2) * QK_IQ1_M) as *const i8);
        }
        let blk = w_raw.get_unchecked(b * BYTES_IQ1_M..(b + 1) * BYTES_IQ1_M);
        let qs_all = &blk[0..32];
        let qh_all = &blk[32..48];
        let sc = [
            u16::from_le_bytes([blk[48], blk[49]]),
            u16::from_le_bytes([blk[50], blk[51]]),
            u16::from_le_bytes([blk[52], blk[53]]),
            u16::from_le_bytes([blk[54], blk[55]]),
        ];
        let d_bits =
            (sc[0] >> 12) | ((sc[1] >> 8) & 0x00f0) | ((sc[2] >> 4) & 0x0f00) | (sc[3] & 0xf000);
        let d = f16_to_f32_avx512(d_bits);
        let x_base = x.as_ptr().add(b * QK_IQ1_M);

        for ib in 0..8 {
            let s_word = sc[ib / 2];
            let shift = 6 * (ib % 2);
            let dl1 = d * f32::from(2 * ((s_word >> shift) & 0x7) + 1);
            let dl2 = d * f32::from(2 * ((s_word >> (shift + 3)) & 0x7) + 1);

            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let h0 = qh_all[ib * 2];
            let h1 = qh_all[ib * 2 + 1];

            let idx0 = usize::from(qs[0]) | ((usize::from(h0) << 8) & 0x700);
            let idx1 = usize::from(qs[1]) | ((usize::from(h0) << 4) & 0x700);
            let idx2 = usize::from(qs[2]) | ((usize::from(h1) << 8) & 0x700);
            let idx3 = usize::from(qs[3]) | ((usize::from(h1) << 4) & 0x700);

            let m01: __mmask16 = (if (h0 & 0x08) != 0 { 0x00ff } else { 0 })
                | (if (h0 & 0x80) != 0 { 0xff00 } else { 0 });
            let m23: __mmask16 = (if (h1 & 0x08) != 0 { 0x00ff } else { 0 })
                | (if (h1 & 0x80) != 0 { 0xff00 } else { 0 });

            let x_ib = x_base.add(ib * 32);
            let p1 = mul16_i8_delta_avx512(
                *IQ1S_GRID.get_unchecked(idx0),
                *IQ1S_GRID.get_unchecked(idx1),
                _mm512_mask_blend_ps(m01, vpos, vneg),
                x_ib,
            );
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(dl1), p1, vtotal);

            let p2 = mul16_i8_delta_avx512(
                *IQ1S_GRID.get_unchecked(idx2),
                *IQ1S_GRID.get_unchecked(idx3),
                _mm512_mask_blend_ps(m23, vpos, vneg),
                x_ib.add(16),
            );
            vtotal = _mm512_fmadd_ps(_mm512_set1_ps(dl2), p2, vtotal);
        }
    }
    _mm512_reduce_add_ps(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_iq1_m_f32_avx2(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let vpos = _mm256_set1_ps(IQ1M_DELTA);
    let vneg = _mm256_set1_ps(-IQ1M_DELTA);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ1_M..(b + 1) * BYTES_IQ1_M);
        let qs_all = &blk[0..32];
        let qh_all = &blk[32..48];
        let (sc, d) = decode_iq1_m_scales(&blk[48..56]);
        let x_base = x.as_ptr().add(b * QK_IQ1_M);

        for ib in 0..8 {
            let s_word = sc[ib / 2];
            let shift = 6 * (ib % 2);
            let dl1 = d * f32::from(2 * ((s_word >> shift) & 0x7) + 1);
            let dl2 = d * f32::from(2 * ((s_word >> (shift + 3)) & 0x7) + 1);

            let qs = &qs_all[ib * 4..ib * 4 + 4];
            let h0 = qh_all[ib * 2];
            let h1 = qh_all[ib * 2 + 1];

            let idx0 = usize::from(qs[0]) | ((usize::from(h0) << 8) & 0x700);
            let idx1 = usize::from(qs[1]) | ((usize::from(h0) << 4) & 0x700);
            let idx2 = usize::from(qs[2]) | ((usize::from(h1) << 8) & 0x700);
            let idx3 = usize::from(qs[3]) | ((usize::from(h1) << 4) & 0x700);

            let x_ib = x_base.add(ib * 32);
            let acc1 = acc8_i8_delta_avx2(
                _mm256_setzero_ps(),
                *IQ1S_GRID.get_unchecked(idx0),
                if (h0 & 0x08) != 0 { vneg } else { vpos },
                x_ib,
            );
            let acc1 = acc8_i8_delta_avx2(
                acc1,
                *IQ1S_GRID.get_unchecked(idx1),
                if (h0 & 0x80) != 0 { vneg } else { vpos },
                x_ib.add(8),
            );
            let acc2 = acc8_i8_delta_avx2(
                _mm256_setzero_ps(),
                *IQ1S_GRID.get_unchecked(idx2),
                if (h1 & 0x08) != 0 { vneg } else { vpos },
                x_ib.add(16),
            );
            let acc2 = acc8_i8_delta_avx2(
                acc2,
                *IQ1S_GRID.get_unchecked(idx3),
                if (h1 & 0x80) != 0 { vneg } else { vpos },
                x_ib.add(24),
            );
            total += dl1 * avx2_hsum_f32(acc1) + dl2 * avx2_hsum_f32(acc2);
        }
    }
    total
}

// ============================================================================
// 7. Unified Row Dispatchers
// ============================================================================

/// Returns `true` if `qtype` is one of the 6 low-bit GGML IQ formats
/// implemented by this module (`IQ2_XXS`, `IQ2_XS`, `IQ2_S`, `IQ3_XXS`,
/// `IQ1_S`, `IQ1_M`).
#[inline]
pub fn is_iq_lowbit(qtype: GgmlType) -> bool {
    matches!(
        qtype,
        GgmlType::Iq2Xxs
            | GgmlType::Iq2Xs
            | GgmlType::Iq2S
            | GgmlType::Iq3Xxs
            | GgmlType::Iq1S
            | GgmlType::Iq1M
    )
}

/// Compute the exact byte length of a single contiguous weight row of `cols`
/// elements stored in a low-bit IQ format (`IQ2_XXS`, `IQ2_XS`, `IQ2_S`,
/// `IQ3_XXS`, `IQ1_S`, `IQ1_M`).
pub fn iq_lowbit_row_byte_size(qtype: GgmlType, cols: usize) -> Result<usize> {
    let bsz = match qtype {
        GgmlType::Iq2Xxs => BYTES_IQ2_XXS,
        GgmlType::Iq2Xs => BYTES_IQ2_XS,
        GgmlType::Iq2S => BYTES_IQ2_S,
        GgmlType::Iq3Xxs => BYTES_IQ3_XXS,
        GgmlType::Iq1S => BYTES_IQ1_S,
        GgmlType::Iq1M => BYTES_IQ1_M,
        other => bail!(
            "unsupported quantization type {} (id {}) in iq_lowbit",
            other.name(),
            other.id()
        ),
    };
    ensure!(
        cols.is_multiple_of(QK_IQ_LOWBIT),
        "{} row width {cols} is not a multiple of block width {QK_IQ_LOWBIT}",
        qtype.name()
    );
    (cols / QK_IQ_LOWBIT)
        .checked_mul(bsz)
        .ok_or_else(|| anyhow::anyhow!("{} row byte size overflow for cols={cols}", qtype.name()))
}

/// Dequantize a single contiguous weight row of `dst.len()` elements stored in
/// any of the 6 low-bit IQ formats (`IQ2_XXS`, `IQ2_XS`, `IQ2_S`, `IQ3_XXS`,
/// `IQ1_S`, `IQ1_M`) into `dst`.
pub fn dequantize_iq_lowbit_row(qtype: GgmlType, raw: &[u8], dst: &mut [f32]) -> Result<()> {
    let n = dst.len();
    let expected_bytes = iq_lowbit_row_byte_size(qtype, n)?;
    ensure!(
        raw.len() == expected_bytes,
        "{} row byte length {} != expected {} for {} elements",
        qtype.name(),
        raw.len(),
        expected_bytes,
        n
    );

    match qtype {
        GgmlType::Iq2Xxs => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ2_XXS>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ2_XXS>().0)
            {
                dequantize_iq2_xxs_block(blk, out);
            }
        }
        GgmlType::Iq2Xs => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ2_XS>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ2_XS>().0)
            {
                dequantize_iq2_xs_block(blk, out);
            }
        }
        GgmlType::Iq2S => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ2_S>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ2_S>().0)
            {
                dequantize_iq2_s_block(blk, out);
            }
        }
        GgmlType::Iq3Xxs => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ3_XXS>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ3_XXS>().0)
            {
                dequantize_iq3_xxs_block(blk, out);
            }
        }
        GgmlType::Iq1S => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ1_S>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ1_S>().0)
            {
                dequantize_iq1_s_block(blk, out);
            }
        }
        GgmlType::Iq1M => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ1_M>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ1_M>().0)
            {
                dequantize_iq1_m_block(blk, out);
            }
        }
        _ => unreachable!("iq_lowbit_row_byte_size already rejected unsupported GgmlType"),
    }
    Ok(())
}

/// Compute the dot product between a single contiguous low-bit IQ weight row
/// (`IQ2_XXS`, `IQ2_XS`, `IQ2_S`, `IQ3_XXS`, `IQ1_S`, or `IQ1_M`) and an `f32`
/// activation vector `x` using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_iq_lowbit_row_f32(
    qtype: GgmlType,
    raw: &[u8],
    x: &[f32],
    isa: CpuIsa,
) -> Result<f32> {
    match qtype {
        GgmlType::Iq2Xxs => vec_dot_iq2_xxs_f32(raw, x, isa),
        GgmlType::Iq2Xs => vec_dot_iq2_xs_f32(raw, x, isa),
        GgmlType::Iq2S => vec_dot_iq2_s_f32(raw, x, isa),
        GgmlType::Iq3Xxs => vec_dot_iq3_xxs_f32(raw, x, isa),
        GgmlType::Iq1S => vec_dot_iq1_s_f32(raw, x, isa),
        GgmlType::Iq1M => vec_dot_iq1_m_f32(raw, x, isa),
        other => bail!(
            "unsupported quantization type {} (id {}) for vec_dot_iq_lowbit_row_f32",
            other.name(),
            other.id()
        ),
    }
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::super::quant_kernels::{detect_cpu_isa, f32_to_f16};
    use super::*;

    /// Deterministic xorshift64 PRNG so tests never depend on external RNG crates.
    struct Rng(u64);
    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.max(1))
        }
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn next_u8(&mut self) -> u8 {
            (self.next_u64() >> 24) as u8
        }
        fn next_f32(&mut self, lo: f32, hi: f32) -> f32 {
            let u = ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32);
            lo + (hi - lo) * u
        }
    }

    fn ref_dot_f32(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b.iter()).map(|(&x, &y)| x * y).sum()
    }

    fn fnv1a_64_u64s(vals: &[u64]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for &v in vals {
            for b in v.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }

    fn fnv1a_64_u32s(vals: &[u32]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for &v in vals {
            for b in v.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }

    fn active_test_isas() -> Vec<CpuIsa> {
        let host = detect_cpu_isa();
        let mut isas = vec![CpuIsa::Scalar];
        #[cfg(target_arch = "aarch64")]
        {
            if std::arch::is_aarch64_feature_detected!("neon") {
                isas.push(CpuIsa::Arm64Neon);
            }
            if std::arch::is_aarch64_feature_detected!("dotprod") {
                isas.push(CpuIsa::Arm64NeonDotProd);
            }
        }
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma")
            {
                isas.push(CpuIsa::X86Avx2Fma);
            }
            if host_has_avx512_vnni() {
                isas.push(CpuIsa::X86Avx512Vnni);
            }
        }
        if !isas.contains(&host) {
            isas.push(host);
        }
        isas
    }

    fn make_random_iq_block(rng: &mut Rng, qtype: GgmlType) -> Vec<u8> {
        let bsz = iq_lowbit_row_byte_size(qtype, QK_IQ_LOWBIT).unwrap();
        let mut blk = vec![0u8; bsz];
        for byte in &mut blk {
            *byte = rng.next_u8();
        }
        let scale_bits = f32_to_f16(rng.next_f32(-0.5, 0.5));
        if qtype == GgmlType::Iq1M {
            // Embed finite f16 `d` across the top 4 bits of each of the 4 u16 scale words.
            for w in 0..4 {
                let lo12 = u16::from_le_bytes([blk[48 + 2 * w], blk[48 + 2 * w + 1]]) & 0x0fff;
                let nib = (scale_bits >> (4 * w)) & 0x000f;
                let word = lo12 | (nib << 12);
                let bytes = word.to_le_bytes();
                blk[48 + 2 * w] = bytes[0];
                blk[48 + 2 * w + 1] = bytes[1];
            }
        } else {
            let bytes = scale_bits.to_le_bytes();
            blk[0] = bytes[0];
            blk[1] = bytes[1];
        }
        blk
    }

    #[test]
    fn grid_and_sign_table_invariants() {
        assert_eq!(KMASK_IQ2XS, [1, 2, 4, 8, 16, 32, 64, 128]);
        assert_eq!(KSIGNS_IQ2XS.len(), 128);
        for (i, &s) in KSIGNS_IQ2XS.iter().enumerate() {
            assert_eq!(s & 0x7f, i as u8);
            assert_eq!(s.count_ones() % 2, 0, "KSIGNS_IQ2XS[{i}] parity mismatch");
        }

        // Exact FNV-1a checksums verified against ggml-common.h & libggml-base.dylib b12859.
        assert_eq!(IQ2XXS_GRID.len(), 256);
        assert_eq!(IQ2XXS_GRID[0], 0x0808_0808_0808_0808);
        assert_eq!(IQ2XXS_GRID[255], 0x2b2b_2b19_0808_1908);
        assert_eq!(fnv1a_64_u64s(&IQ2XXS_GRID), 0xbb4e_e025_b5ac_6e8e);

        assert_eq!(IQ2XS_GRID.len(), 512);
        assert_eq!(IQ2XS_GRID[0], 0x0808_0808_0808_0808);
        assert_eq!(IQ2XS_GRID[511], 0x2b2b_2b2b_2b2b_2b2b);
        assert_eq!(fnv1a_64_u64s(&IQ2XS_GRID), 0xc9b1_ee61_e799_09bd);

        assert_eq!(IQ2S_GRID.len(), 1024);
        assert_eq!(IQ2S_GRID[0], 0x0808_0808_0808_0808);
        assert_eq!(IQ2S_GRID[1023], 0x2b2b_2b2b_2b2b_2b2b);
        assert_eq!(fnv1a_64_u64s(&IQ2S_GRID), 0x123e_dd38_a3b6_2b90);

        assert_eq!(IQ3XXS_GRID.len(), 256);
        assert_eq!(IQ3XXS_GRID[0], 0x0404_0404);
        assert_eq!(IQ3XXS_GRID[255], 0x3e34_1c04);
        assert_eq!(fnv1a_64_u32s(&IQ3XXS_GRID), 0xdfa5_dc83_d6a1_55d5);

        assert_eq!(IQ1S_GRID.len(), 2048);
        assert_eq!(IQ1S_GRID[0], 0xffff_ffff_ffff_ffff);
        assert_eq!(IQ1S_GRID[2047], 0x0101_0101_0101_0101);
        assert_eq!(fnv1a_64_u64s(&IQ1S_GRID), 0x6703_ed86_3501_ae2e);

        for &entry in IQ2XXS_GRID
            .iter()
            .chain(IQ2XS_GRID.iter())
            .chain(IQ2S_GRID.iter())
        {
            for b in entry.to_le_bytes() {
                assert!(matches!(b, 8 | 25 | 43), "invalid IQ2 byte {b}");
            }
        }
        for &entry in &IQ3XXS_GRID {
            for b in entry.to_le_bytes() {
                assert!(
                    matches!(b, 4 | 12 | 20 | 28 | 36 | 44 | 52 | 62),
                    "invalid IQ3_XXS byte {b}"
                );
            }
        }
        for &entry in &IQ1S_GRID {
            for b in entry.to_le_bytes() {
                assert!(matches!(b as i8, -1..=1), "invalid IQ1_S trit {b}");
            }
        }
    }

    #[test]
    fn dispatcher_classification_and_error_validation() {
        let supported = [
            (GgmlType::Iq2Xxs, BYTES_IQ2_XXS),
            (GgmlType::Iq2Xs, BYTES_IQ2_XS),
            (GgmlType::Iq2S, BYTES_IQ2_S),
            (GgmlType::Iq3Xxs, BYTES_IQ3_XXS),
            (GgmlType::Iq1S, BYTES_IQ1_S),
            (GgmlType::Iq1M, BYTES_IQ1_M),
        ];
        for (qt, bsz) in supported {
            assert!(is_iq_lowbit(qt));
            assert_eq!(iq_lowbit_row_byte_size(qt, 0).unwrap(), 0);
            assert_eq!(iq_lowbit_row_byte_size(qt, 256).unwrap(), bsz);
            assert_eq!(iq_lowbit_row_byte_size(qt, 768).unwrap(), bsz * 3);
            assert!(iq_lowbit_row_byte_size(qt, 128).is_err());

            // Empty row succeeds cleanly.
            dequantize_iq_lowbit_row(qt, &[], &mut []).unwrap();
            assert_eq!(
                vec_dot_iq_lowbit_row_f32(qt, &[], &[], CpuIsa::Scalar).unwrap(),
                0.0
            );

            // Truncated buffer / mismatched activation length fail cleanly.
            let mut dst = [0.0f32; 256];
            assert!(dequantize_iq_lowbit_row(qt, &vec![0u8; bsz - 1], &mut dst).is_err());
            assert!(
                vec_dot_iq_lowbit_row_f32(qt, &vec![0u8; bsz], &[0.0f32; 128], CpuIsa::Scalar)
                    .is_err()
            );
            assert!(vec_dot_iq_lowbit_row_f32(
                qt,
                &vec![0u8; bsz - 1],
                &[0.0f32; 256],
                CpuIsa::Scalar
            )
            .is_err());
        }

        for other in [
            GgmlType::F32,
            GgmlType::F16,
            GgmlType::Q2K,
            GgmlType::Q4K,
            GgmlType::Iq3S,
            GgmlType::Iq4Nl,
            GgmlType::Iq4Xs,
            GgmlType::Ptq1_0,
            GgmlType::Unknown(999),
        ] {
            assert!(!is_iq_lowbit(other));
            assert!(iq_lowbit_row_byte_size(other, 256).is_err());
            assert!(dequantize_iq_lowbit_row(other, &[], &mut []).is_err());
            assert!(vec_dot_iq_lowbit_row_f32(other, &[], &[], CpuIsa::Scalar).is_err());
        }
    }

    #[test]
    fn known_vector_exact_dequantization() {
        // 1. IQ2_XXS: d=8.0 (0x4800), scale=0 => db=1.0; group 0 idx=1 => [43,8,8,8,8,8,8,8], signs_idx=1 => parity byte 0x81 (negates lanes 0 and 7).
        let mut b_xxs = [0u8; BYTES_IQ2_XXS];
        b_xxs[0..2].copy_from_slice(&0x4800u16.to_le_bytes());
        b_xxs[2] = 1;
        b_xxs[6..10].copy_from_slice(&1u32.to_le_bytes());
        let mut out = [0.0f32; 256];
        dequantize_iq2_xxs_block(&b_xxs, &mut out);
        assert_eq!(&out[0..8], &[-43.0, 8.0, 8.0, 8.0, 8.0, 8.0, 8.0, -8.0]);

        // 2. IQ2_XS: d=8.0, scale byte 0 = 0x20 (lo=0 => db0=1.0, hi=2 => db1=5.0), q0=511 (grid[511]=all 43, signs=0), q2=(1<<9)|0 (grid[0]=all 8, signs=0x81).
        let mut b_xs = [0u8; BYTES_IQ2_XS];
        b_xs[0..2].copy_from_slice(&0x4800u16.to_le_bytes());
        b_xs[2..4].copy_from_slice(&511u16.to_le_bytes());
        b_xs[6..8].copy_from_slice(&(1u16 << 9).to_le_bytes());
        b_xs[66] = 0x20;
        dequantize_iq2_xs_block(&b_xs, &mut out);
        assert_eq!(&out[0..8], &[43.0; 8]);
        assert_eq!(
            &out[16..24],
            &[-40.0, 40.0, 40.0, 40.0, 40.0, 40.0, 40.0, -40.0]
        );

        // 3. IQ2_S: d=8.0, q0_lo=0xff, qh[0]=0x03 => idx0=1023 (all 43), signs[0]=0x05 (lanes 0,2 neg), scale=0 => db0=1.0.
        let mut b_s = [0u8; BYTES_IQ2_S];
        b_s[0..2].copy_from_slice(&0x4800u16.to_le_bytes());
        b_s[2] = 0xff;
        b_s[34] = 0x05;
        b_s[66] = 0x03;
        dequantize_iq2_s_block(&b_s, &mut out);
        assert_eq!(
            &out[0..8],
            &[-43.0, 43.0, -43.0, 43.0, 43.0, 43.0, 43.0, 43.0]
        );

        // 4. IQ3_XXS: d=4.0 (0x4400), scale=0 => db=1.0, qs[0]=0 ([4,4,4,4]), qs[1]=255 ([4,28,52,62]), signs_idx=1 => 0x81 (negates 0 and 7).
        let mut b_3xxs = [0u8; BYTES_IQ3_XXS];
        b_3xxs[0..2].copy_from_slice(&0x4400u16.to_le_bytes());
        b_3xxs[2] = 0;
        b_3xxs[3] = 255;
        b_3xxs[66..70].copy_from_slice(&1u32.to_le_bytes());
        dequantize_iq3_xxs_block(&b_3xxs, &mut out);
        assert_eq!(&out[0..8], &[-4.0, 4.0, 4.0, 4.0, 4.0, 28.0, 52.0, -62.0]);

        // 5. IQ1_S: d=2.0 (0x4000), qh[0]=0x9007 (sign bit 15 => delta=-0.125, scale bits 12..14=1 => dl=2*(2*1+1)=6.0, group0 hi=7, qs[0]=0xff => idx=2047=[1;8]).
        let mut b_1s = [0u8; BYTES_IQ1_S];
        b_1s[0..2].copy_from_slice(&0x4000u16.to_le_bytes());
        b_1s[2] = 0xff;
        b_1s[34..36].copy_from_slice(&0x9007u16.to_le_bytes());
        dequantize_iq1_s_block(&b_1s, &mut out);
        assert_eq!(&out[0..8], &[6.0 * (1.0 - 0.125); 8]);

        // 6. IQ1_M: pack d=1.0 (0x3c00) across top nibbles of sc[0..4]:
        //    nib0=0x0, nib1=0x0, nib2=0xc, nib3=0x3; set ib=0 dl1 scale=2 (2*2+1=5.0), dl2 scale=0 (1.0).
        //    qs[0]=0xff, h0=0x0f => idx0=2047 ([+1;8]), delta0=-0.125 => 5.0 * 0.875 = 4.375.
        //    qs[1]=0x00, h0 hi nibble=0x0 => idx1=0 ([-1;8]), delta1=+0.125 => 5.0 * -0.875 = -4.375.
        let mut b_1m = [0u8; BYTES_IQ1_M];
        b_1m[0] = 0xff;
        b_1m[32] = 0x0f;
        let sc0 = 0x0002u16; // nib0=0, ib=0 dl1=2 (factor 5), dl2=0 (factor 1)
        let sc1 = 0x0000u16; // nib1=0
        let sc2 = 0xc000u16; // nib2=0xc
        let sc3 = 0x3000u16; // nib3=0x3 => f16 0x3c00 = 1.0
        b_1m[48..50].copy_from_slice(&sc0.to_le_bytes());
        b_1m[50..52].copy_from_slice(&sc1.to_le_bytes());
        b_1m[52..54].copy_from_slice(&sc2.to_le_bytes());
        b_1m[54..56].copy_from_slice(&sc3.to_le_bytes());
        dequantize_iq1_m_block(&b_1m, &mut out);
        assert_eq!(&out[0..8], &[4.375; 8]);
        assert_eq!(&out[8..16], &[-4.375; 8]);
    }

    #[test]
    fn all_six_formats_dequant_and_simd_dot_parity() {
        let mut rng = Rng::new(0x1029_3847_56ab_cdef);
        let n_blocks = 4usize;
        let cols = n_blocks * QK_IQ_LOWBIT;
        let x: Vec<f32> = (0..cols).map(|_| rng.next_f32(-1.5, 1.5)).collect();
        let isas = active_test_isas();

        let qtypes = [
            GgmlType::Iq2Xxs,
            GgmlType::Iq2Xs,
            GgmlType::Iq2S,
            GgmlType::Iq3Xxs,
            GgmlType::Iq1S,
            GgmlType::Iq1M,
        ];

        for qtype in qtypes {
            let mut raw = Vec::new();
            for _ in 0..n_blocks {
                raw.extend_from_slice(&make_random_iq_block(&mut rng, qtype));
            }
            let mut deq = vec![0.0f32; cols];
            dequantize_iq_lowbit_row(qtype, &raw, &mut deq).unwrap();
            assert!(
                deq.iter().all(|v| v.is_finite()),
                "{} produced non-finite dequant output",
                qtype.name()
            );

            let ref_val = ref_dot_f32(&deq, &x);
            let scalar_val = vec_dot_iq_lowbit_row_f32(qtype, &raw, &x, CpuIsa::Scalar).unwrap();
            let tol = ref_val.abs() * 1e-4 + 1e-3;
            assert!(
                (scalar_val - ref_val).abs() <= tol,
                "{} scalar dot mismatch: got={scalar_val} ref={ref_val}",
                qtype.name()
            );

            for &isa in &isas {
                let got = vec_dot_iq_lowbit_row_f32(qtype, &raw, &x, isa).unwrap();
                assert!(
                    (got - ref_val).abs() <= tol,
                    "{} {isa:?} dot mismatch vs ref: got={got} ref={ref_val}",
                    qtype.name()
                );
                assert!(
                    (got - scalar_val).abs() <= tol,
                    "{} {isa:?} dot mismatch vs scalar: got={got} scalar={scalar_val}",
                    qtype.name()
                );
            }
        }
    }

    #[test]
    fn real_inkling2_gguf_all_six_iq_lowbit_tensors_when_present() {
        use std::fs::File;
        use std::io::{Read, Seek, SeekFrom};
        use std::path::PathBuf;

        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let path = PathBuf::from(home)
            .join("Library/Application Support/selfware/boot/Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf");
        if !path.exists() {
            return;
        }

        fn read_u32(f: &mut File) -> u32 {
            let mut b = [0u8; 4];
            f.read_exact(&mut b).unwrap();
            u32::from_le_bytes(b)
        }
        fn read_u64(f: &mut File) -> u64 {
            let mut b = [0u8; 8];
            f.read_exact(&mut b).unwrap();
            u64::from_le_bytes(b)
        }
        fn skip_gguf_val(f: &mut File, vtype: u32) {
            match vtype {
                0 | 1 | 7 => {
                    f.seek(SeekFrom::Current(1)).unwrap();
                }
                2 | 3 => {
                    f.seek(SeekFrom::Current(2)).unwrap();
                }
                4..=6 => {
                    f.seek(SeekFrom::Current(4)).unwrap();
                }
                10..=12 => {
                    f.seek(SeekFrom::Current(8)).unwrap();
                }
                8 => {
                    let n = read_u64(f);
                    f.seek(SeekFrom::Current(n as i64)).unwrap();
                }
                9 => {
                    let et = read_u32(f);
                    let n = read_u64(f);
                    let fixed = match et {
                        0 | 1 | 7 => Some(1u64),
                        2 | 3 => Some(2),
                        4..=6 => Some(4),
                        10..=12 => Some(8),
                        _ => None,
                    };
                    if let Some(sz) = fixed {
                        f.seek(SeekFrom::Current((n * sz) as i64)).unwrap();
                    } else {
                        for _ in 0..n {
                            skip_gguf_val(f, et);
                        }
                    }
                }
                other => panic!("unexpected GGUF value type {other}"),
            }
        }

        let mut f = File::open(&path).unwrap();
        let mut magic = [0u8; 4];
        f.read_exact(&mut magic).unwrap();
        assert_eq!(&magic, b"GGUF");
        let _ver = read_u32(&mut f);
        let n_tensors = read_u64(&mut f);
        let n_kv = read_u64(&mut f);
        let mut alignment = 32u64;

        for _ in 0..n_kv {
            let klen = read_u64(&mut f) as usize;
            let mut kbuf = vec![0u8; klen];
            f.read_exact(&mut kbuf).unwrap();
            let vtype = read_u32(&mut f);
            if kbuf == b"general.alignment" && vtype == 4 {
                alignment = u64::from(read_u32(&mut f));
            } else {
                skip_gguf_val(&mut f, vtype);
            }
        }

        let mut targets: Vec<(String, GgmlType, usize, u64)> = Vec::new();
        let mut seen = Vec::new();
        for _ in 0..n_tensors {
            let nlen = read_u64(&mut f) as usize;
            let mut nbuf = vec![0u8; nlen];
            f.read_exact(&mut nbuf).unwrap();
            let name = String::from_utf8_lossy(&nbuf).into_owned();
            let ndims = read_u32(&mut f);
            let mut dims = Vec::with_capacity(ndims as usize);
            for _ in 0..ndims {
                dims.push(read_u64(&mut f));
            }
            let qtype = GgmlType::from_id(read_u32(&mut f));
            let offset = read_u64(&mut f);
            if is_iq_lowbit(qtype) && !seen.contains(&qtype) {
                seen.push(qtype);
                targets.push((name, qtype, dims[0] as usize, offset));
            }
        }
        let header_end = f.stream_position().unwrap();
        let data_start = header_end.div_ceil(alignment) * alignment;

        for expected in [
            GgmlType::Iq2Xxs,
            GgmlType::Iq2Xs,
            GgmlType::Iq2S,
            GgmlType::Iq3Xxs,
            GgmlType::Iq1S,
            GgmlType::Iq1M,
        ] {
            assert!(
                seen.contains(&expected),
                "expected {} tensor in Inkling-2-Mini GGUF, saw {seen:?}",
                expected.name()
            );
        }

        let mut rng = Rng::new(0x496e_6b6c_696e_6732);
        let isas = active_test_isas();
        for (name, qtype, row_width, rel_off) in targets {
            let row_bytes = iq_lowbit_row_byte_size(qtype, row_width).unwrap();
            let mut raw = vec![0u8; row_bytes];
            f.seek(SeekFrom::Start(data_start + rel_off)).unwrap();
            f.read_exact(&mut raw).unwrap();

            let mut deq = vec![0.0f32; row_width];
            dequantize_iq_lowbit_row(qtype, &raw, &mut deq).unwrap();
            assert!(
                deq.iter().all(|v| v.is_finite()),
                "non-finite value in Inkling-2-Mini tensor {name} ({})",
                qtype.name()
            );
            let max_abs = deq.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            let rms = (deq.iter().map(|&v| v * v).sum::<f32>() / (row_width as f32)).sqrt();
            assert!(
                max_abs > 0.0 && max_abs < 50.0 && rms > 1e-5 && rms < 10.0,
                "suspicious distribution in {name} ({}): max_abs={max_abs}, rms={rms}",
                qtype.name()
            );

            let probe_x: Vec<f32> = (0..row_width).map(|_| rng.next_f32(-1.0, 1.0)).collect();
            let ref_val = ref_dot_f32(&deq, &probe_x);
            for &isa in &isas {
                let got = vec_dot_iq_lowbit_row_f32(qtype, &raw, &probe_x, isa).unwrap();
                let tol = ref_val.abs() * 1e-4 + 1e-3;
                assert!(
                    (got - ref_val).abs() <= tol,
                    "Inkling-2-Mini {name} ({}) {isa:?} dot mismatch: got={got} ref={ref_val}",
                    qtype.name()
                );
            }
        }
    }
}
