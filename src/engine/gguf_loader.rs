//! Zero-copy GGUF v2/v3 memory-mapped tensor loader and embedded SentencePiece
//! / GPT-2 byte-level BPE tokenizer for pure-Rust in-process neural inference
//! (`EngineKind::InProcessRust`).
//!
//! Uses `libc::mmap` (`PROT_READ | MAP_PRIVATE`) on Unix hosts and Win32
//! `CreateFileMappingW`/`MapViewOfFile` (`PAGE_READONLY` / `FILE_MAP_READ`) on
//! Windows hosts so gigabyte-scale GGUF weights map with zero heap duplication
//! and zero new Cargo dependencies, with a safe heap-read fallback on other
//! platforms and an in-memory constructor ([`GgufModelFile::from_bytes`]) for
//! hermetic tests.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::fs::File;
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};

use super::gguf_preflight::{GgmlType, GGUF_MAGIC};

/// Default GGUF tensor data alignment in bytes when `general.alignment` is absent.
pub const DEFAULT_GGUF_ALIGNMENT: u64 = 32;

/// Token type IDs defined by `llama.cpp` / GGUF `tokenizer.ggml.token_type`.
pub const TOKEN_TYPE_NORMAL: i32 = 1;
pub const TOKEN_TYPE_UNKNOWN: i32 = 2;
pub const TOKEN_TYPE_CONTROL: i32 = 3;
pub const TOKEN_TYPE_USER_DEFINED: i32 = 4;
pub const TOKEN_TYPE_UNUSED: i32 = 5;
pub const TOKEN_TYPE_BYTE: i32 = 6;

const MAX_KV_COUNT: u64 = 65_536;
const MAX_TENSOR_COUNT: u64 = 65_536;
const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;
const MAX_ARRAY_LEN: usize = 2_097_152;
const MAX_ARRAY_NESTING_DEPTH: usize = 4;
const SPIECE_UNDERLINE: char = '\u{2581}';

// ============================================================================
// Zero-copy read-only backing (Unix mmap + cross-platform Vec<u8> fallback)
// ============================================================================

#[cfg(unix)]
struct UnixMmap {
    ptr: *mut libc::c_void,
    len: usize,
}

#[cfg(unix)]
// SAFETY: `UnixMmap` holds an immutable `PROT_READ | MAP_PRIVATE` mapping whose
// lifetime is strictly bound to `self` and unmapped only in `Drop`.
unsafe impl Send for UnixMmap {}
#[cfg(unix)]
// SAFETY: Shared immutable byte access (`&[u8]`) across threads is safe.
unsafe impl Sync for UnixMmap {}

#[cfg(unix)]
impl UnixMmap {
    fn map_file(file: &File, len: usize) -> Result<Self> {
        use std::os::unix::io::AsRawFd;
        ensure!(len > 0, "cannot mmap zero-length file");
        ensure!(
            len <= isize::MAX as usize,
            "file length {len} exceeds addressable slice size"
        );
        // SAFETY: `file` is a valid open descriptor, `len > 0`, read-only private mapping.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error()).context("mmap failed for GGUF file");
        }
        Ok(Self { ptr, len })
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        // SAFETY: `self.ptr` is a valid read-only mapping of `self.len` bytes
        // created by `libc::mmap` and alive for `&self`.
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
    }
}

#[cfg(unix)]
impl Drop for UnixMmap {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            // SAFETY: `self.ptr` and `self.len` came directly from `libc::mmap`.
            unsafe {
                let _ = libc::munmap(self.ptr, self.len);
            }
        }
    }
}

/// Backing-memory properties of a loaded [`GgufModelFile`] weight slab.
///
/// Crucially separates **file-backed `mmap`** (where `madvise(MADV_DONTNEED)` safely
/// releases clean pages that the kernel can re-fault from disk) from **page-aligned
/// zero-copy slabs** (including anonymous `MAP_PRIVATE | MAP_ANON` slabs such as
/// [`PageAlignedImmutableBytes`], which are safe for Apple Metal `newBufferWithBytesNoCopy`
/// UMA registration, but MUST NEVER be passed to `madvise(MADV_DONTNEED)` on Linux/Android
/// because `MADV_DONTNEED` permanently zeroes anonymous mappings!).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WeightMemoryProperties {
    /// `true` ONLY for file-backed OS `mmap` (`MmapBacking::Mmap`), safe for
    /// `madvise(MADV_DONTNEED)` page reclamation after GPU upload or backgrounding.
    pub file_backed_mmap: bool,
    /// `true` when the base address is OS page-aligned with the full trailing page mapped
    /// and read-only (`Mmap` OR [`PageAlignedImmutableBytes`]), safe for zero-copy GPU UMA
    /// registration (`MTLDevice newBufferWithBytesNoCopy`, `hipHostRegister`).
    pub page_aligned_zero_copy: bool,
}

impl WeightMemoryProperties {
    /// Construct properties from a legacy `is_mmap` boolean where file-backed `mmap`
    /// implies both properties and non-mmap implies neither.
    #[inline]
    pub const fn from_file_mmap(is_mmap: bool) -> Self {
        Self {
            file_backed_mmap: is_mmap,
            page_aligned_zero_copy: is_mmap,
        }
    }
}

/// Page-aligned, OS-immutable anonymous virtual memory slab (`MAP_PRIVATE | MAP_ANON`
/// locked with `mprotect(PROT_READ)` on Unix; safe heap fallback elsewhere).
///
/// Designed for mobile verified GGUF weights:
/// - **Zero disk-TOCTOU exposure**: pages are anonymous (not file-backed), so post-hash
///   writes to the original disk inode can never mutate loaded weights.
/// - **True zero-copy Apple Metal UMA**: `base_ptr` is aligned to the host VM page size
///   (`16 KiB` on Apple Silicon) with the entire trailing page mapped by the OS, allowing
///   `[MTLDevice newBufferWithBytesNoCopy:length:options:deallocator:]` to map the exact
///   same physical pages into the GPU with **zero bytes copied** (cutting iOS Jetsam RAM
///   footprint in half for `FunctionGemma-270M` and `LFM3-1.7B`).
/// - **Single-pass streaming read + SHA-256**: reads from an open verified descriptor in
///   L2-cache-hot `1 MiB` chunks while updating SHA-256 incrementally in one DRAM pass.
pub struct PageAlignedImmutableBytes {
    #[cfg(unix)]
    ptr: *mut libc::c_void,
    #[cfg(unix)]
    len: usize,
    #[cfg(unix)]
    mapped_len: usize,
    #[cfg(not(unix))]
    bytes: std::sync::Arc<[u8]>,
}

#[cfg(unix)]
// SAFETY: `PageAlignedImmutableBytes` owns an immutable `PROT_READ | MAP_PRIVATE | MAP_ANON`
// mapping unmapped only in `Drop`; shared `&[u8]` reads across threads are safe.
unsafe impl Send for PageAlignedImmutableBytes {}
#[cfg(unix)]
// SAFETY: Shared immutable `&[u8]` access across threads is safe.
unsafe impl Sync for PageAlignedImmutableBytes {}

impl PageAlignedImmutableBytes {
    /// Read exactly `expected_len` bytes from `file` (starting at offset 0) into a
    /// page-aligned anonymous read-only mapping while computing its lowercase hex SHA-256
    /// in a single L2-cache-hot streaming pass. Fails closed if fewer or more than
    /// `expected_len` bytes are present.
    pub fn read_from_file_with_sha256(
        file: &mut File,
        expected_len: usize,
    ) -> Result<(Self, String)> {
        use sha2::{Digest, Sha256};
        use std::fmt::Write as _;
        use std::io::{Read, Seek, SeekFrom};

        ensure!(
            expected_len > 0,
            "cannot allocate zero-length PageAlignedImmutableBytes"
        );
        ensure!(
            expected_len <= isize::MAX as usize,
            "weight size {expected_len} exceeds addressable slice size"
        );
        file.seek(SeekFrom::Start(0))
            .context("seeking GGUF fd to offset 0")?;

        #[cfg(unix)]
        {
            // SAFETY: `sysconf(_SC_PAGESIZE)` is a thread-safe POSIX query.
            let raw_ps = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            let page_size = if raw_ps > 0 { raw_ps as usize } else { 4096 };
            let mapped_len = expected_len
                .checked_add(page_size - 1)
                .map(|n| n & !(page_size - 1))
                .ok_or_else(|| anyhow::anyhow!("page-aligned mapping length overflow"))?;

            // SAFETY: Anonymous private RW mapping of `mapped_len` bytes (zero-filled by OS).
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    mapped_len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANON,
                    -1,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error())
                    .context("anonymous mmap failed for immutable GGUF weight slab");
            }
            // Guard ensures `munmap` runs on any early error before ownership transfers to `Self`.
            let slab = Self {
                ptr,
                len: expected_len,
                mapped_len,
            };

            let mut hasher = Sha256::new();
            const CHUNK_BYTES: usize = 1024 * 1024;
            let mut total_read = 0usize;
            {
                // SAFETY: `slab.ptr` is exclusively owned, RW-mapped, and valid for `expected_len` bytes.
                let dst =
                    unsafe { std::slice::from_raw_parts_mut(slab.ptr.cast::<u8>(), expected_len) };
                while total_read < expected_len {
                    let end = (total_read + CHUNK_BYTES).min(expected_len);
                    let n = file
                        .read(&mut dst[total_read..end])
                        .context("streaming GGUF bytes into page-aligned slab")?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&dst[total_read..total_read + n]);
                    total_read += n;
                }
            }
            let mut extra = [0u8; 1];
            let extra_read = file
                .read(&mut extra)
                .context("checking GGUF fd trailing byte")?;
            let _ = file.seek(SeekFrom::Start(0));
            let actual_total = (total_read as u64).saturating_add(extra_read as u64);
            ensure!(
                actual_total == expected_len as u64,
                "GGUF fd byte count mismatch: expected {expected_len} bytes, read {actual_total} bytes"
            );

            // Hardware-enforce immutability at the MMU level (`PROT_READ`).
            // SAFETY: `slab.ptr` and `slab.mapped_len` are page-aligned from `libc::mmap`.
            let rc = unsafe { libc::mprotect(slab.ptr, slab.mapped_len, libc::PROT_READ) };
            if rc != 0 {
                return Err(std::io::Error::last_os_error())
                    .context("mprotect(PROT_READ) failed on immutable GGUF weight slab");
            }

            let digest = hasher.finalize();
            let mut hex_sha = String::with_capacity(64);
            for b in digest {
                let _ = write!(&mut hex_sha, "{b:02x}");
            }
            Ok((slab, hex_sha))
        }

        #[cfg(not(unix))]
        {
            let uninit_arc: std::sync::Arc<[std::mem::MaybeUninit<u8>]> =
                std::sync::Arc::new_zeroed_slice(expected_len);
            // SAFETY: `Arc::new_zeroed_slice` initialized every byte to `0u8`.
            let mut owned_arc: std::sync::Arc<[u8]> = unsafe { uninit_arc.assume_init() };
            let mut hasher = Sha256::new();
            const CHUNK_BYTES: usize = 1024 * 1024;
            let mut total_read = 0usize;
            {
                let dst = std::sync::Arc::get_mut(&mut owned_arc).ok_or_else(|| {
                    anyhow::anyhow!("newly allocated GGUF buffer unexpectedly shared")
                })?;
                while total_read < expected_len {
                    let end = (total_read + CHUNK_BYTES).min(expected_len);
                    let n = file
                        .read(&mut dst[total_read..end])
                        .context("streaming GGUF bytes into immutable buffer")?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&dst[total_read..total_read + n]);
                    total_read += n;
                }
            }
            let mut extra = [0u8; 1];
            let extra_read = file
                .read(&mut extra)
                .context("checking GGUF fd trailing byte")?;
            let _ = file.seek(SeekFrom::Start(0));
            let actual_total = (total_read as u64).saturating_add(extra_read as u64);
            ensure!(
                actual_total == expected_len as u64,
                "GGUF fd byte count mismatch: expected {expected_len} bytes, read {actual_total} bytes"
            );
            let digest = hasher.finalize();
            let mut hex_sha = String::with_capacity(64);
            for b in digest {
                let _ = write!(&mut hex_sha, "{b:02x}");
            }
            Ok((Self { bytes: owned_arc }, hex_sha))
        }
    }

    /// Returns `true` when backed by an OS page-aligned mapping with the full trailing page
    /// mapped and read-only (safe for Apple Metal `newBufferWithBytesNoCopy`).
    #[inline]
    pub fn is_page_aligned_zero_copy(&self) -> bool {
        #[cfg(unix)]
        {
            !self.ptr.is_null() && self.len > 0 && self.mapped_len >= self.len
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// Borrow the immutable byte slice.
    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        #[cfg(unix)]
        {
            // SAFETY: `self.ptr` is a valid `PROT_READ` mapping of at least `self.len` bytes.
            unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
        }
        #[cfg(not(unix))]
        {
            self.bytes.as_ref()
        }
    }

    /// Exact logical byte length of the immutable weight slab.
    #[inline]
    pub fn len(&self) -> usize {
        #[cfg(unix)]
        {
            self.len
        }
        #[cfg(not(unix))]
        {
            self.bytes.len()
        }
    }

    /// Returns `true` if the byte slice is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl AsRef<[u8]> for PageAlignedImmutableBytes {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::ops::Deref for PageAlignedImmutableBytes {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

#[cfg(unix)]
impl Drop for PageAlignedImmutableBytes {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.mapped_len > 0 {
            // SAFETY: `self.ptr` and `self.mapped_len` came directly from `libc::mmap`.
            unsafe {
                let _ = libc::munmap(self.ptr, self.mapped_len);
            }
        }
    }
}

#[cfg(windows)]
mod win_mmap {
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::io::AsRawHandle;

    use anyhow::{ensure, Context, Result};

    const PAGE_READONLY: u32 = 0x02;
    const FILE_MAP_READ: u32 = 0x0004;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileMappingW(
            file_handle: *mut c_void,
            file_mapping_attributes: *const c_void,
            protect: u32,
            max_size_high: u32,
            max_size_low: u32,
            name: *const u16,
        ) -> *mut c_void;

        fn MapViewOfFile(
            file_mapping_object: *mut c_void,
            desired_access: u32,
            file_offset_high: u32,
            file_offset_low: u32,
            number_of_bytes_to_map: usize,
        ) -> *mut c_void;

        fn UnmapViewOfFile(base_address: *const c_void) -> i32;
        fn CloseHandle(object: *mut c_void) -> i32;
    }

    pub(super) struct WindowsMmap {
        ptr: *mut c_void,
        len: usize,
    }

    // SAFETY: `WindowsMmap` holds an immutable `FILE_MAP_READ` view whose
    // lifetime is strictly bound to `self` and unmapped only in `Drop`.
    unsafe impl Send for WindowsMmap {}
    // SAFETY: Shared immutable byte access (`&[u8]`) across threads is safe.
    unsafe impl Sync for WindowsMmap {}

    impl WindowsMmap {
        pub(super) fn map_file(file: &File, len: usize) -> Result<Self> {
            ensure!(len > 0, "cannot mmap zero-length file");
            ensure!(
                len <= isize::MAX as usize,
                "file length {len} exceeds addressable slice size"
            );
            // SAFETY: `file` is a valid open Windows file handle and `len > 0`.
            // Passing 0/0 maps the entire current file size read-only.
            let mapping = unsafe {
                CreateFileMappingW(
                    file.as_raw_handle(),
                    std::ptr::null(),
                    PAGE_READONLY,
                    0,
                    0,
                    std::ptr::null(),
                )
            };
            if mapping.is_null() {
                return Err(std::io::Error::last_os_error())
                    .context("CreateFileMappingW failed for GGUF file");
            }
            // SAFETY: `mapping` is a valid non-null read-only file mapping handle
            // and `len` matches the file metadata size.
            let ptr = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len) };
            let map_err = if ptr.is_null() {
                Some(std::io::Error::last_os_error())
            } else {
                None
            };
            // SAFETY: Win32 guarantees closing the mapping handle does not unmap
            // an active view; the kernel retains its reference until `UnmapViewOfFile`.
            unsafe {
                let _ = CloseHandle(mapping);
            }
            if let Some(err) = map_err {
                return Err(err).context("MapViewOfFile failed for GGUF file");
            }
            Ok(Self { ptr, len })
        }

        #[inline]
        pub(super) fn as_slice(&self) -> &[u8] {
            // SAFETY: `self.ptr` is a valid read-only view of `self.len` bytes
            // created by `MapViewOfFile` and alive for `&self`.
            unsafe { std::slice::from_raw_parts(self.ptr.cast::<u8>(), self.len) }
        }
    }

    impl Drop for WindowsMmap {
        fn drop(&mut self) {
            if !self.ptr.is_null() && self.len > 0 {
                // SAFETY: `self.ptr` came directly from `MapViewOfFile`.
                unsafe {
                    let _ = UnmapViewOfFile(self.ptr);
                }
            }
        }
    }
}

enum MmapBacking {
    #[cfg(unix)]
    Mmap(UnixMmap),
    #[cfg(windows)]
    Mmap(win_mmap::WindowsMmap),
    Heap(Vec<u8>),
    Shared(std::sync::Arc<[u8]>),
    SharedAnon(std::sync::Arc<PageAlignedImmutableBytes>),
}

impl MmapBacking {
    fn open_file(path: &Path) -> Result<Self> {
        let file =
            File::open(path).with_context(|| format!("opening GGUF file {}", path.display()))?;
        let meta = file
            .metadata()
            .with_context(|| format!("stat GGUF file {}", path.display()))?;
        let len = usize::try_from(meta.len()).with_context(|| {
            format!(
                "GGUF file {} exceeds platform address space",
                path.display()
            )
        })?;
        if len == 0 {
            return Ok(Self::Heap(Vec::new()));
        }
        #[cfg(unix)]
        {
            match UnixMmap::map_file(&file, len) {
                Ok(m) => Ok(Self::Mmap(m)),
                Err(_) => {
                    let bytes = std::fs::read(path)
                        .with_context(|| format!("reading GGUF file {}", path.display()))?;
                    Ok(Self::Heap(bytes))
                }
            }
        }
        #[cfg(windows)]
        {
            match win_mmap::WindowsMmap::map_file(&file, len) {
                Ok(m) => Ok(Self::Mmap(m)),
                Err(_) => {
                    let bytes = std::fs::read(path)
                        .with_context(|| format!("reading GGUF file {}", path.display()))?;
                    Ok(Self::Heap(bytes))
                }
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = file;
            let bytes = std::fs::read(path)
                .with_context(|| format!("reading GGUF file {}", path.display()))?;
            Ok(Self::Heap(bytes))
        }
    }

    #[inline]
    fn as_slice(&self) -> &[u8] {
        match self {
            #[cfg(any(unix, windows))]
            Self::Mmap(m) => m.as_slice(),
            Self::Heap(v) => v.as_slice(),
            Self::Shared(arc) => arc.as_ref(),
            Self::SharedAnon(arc) => arc.as_slice(),
        }
    }

    #[inline]
    fn is_mmap(&self) -> bool {
        #[cfg(any(unix, windows))]
        {
            matches!(self, Self::Mmap(_))
        }
        #[cfg(not(any(unix, windows)))]
        {
            false
        }
    }

    #[inline]
    fn is_page_aligned_zero_copy(&self) -> bool {
        match self {
            #[cfg(any(unix, windows))]
            Self::Mmap(_) => true,
            Self::SharedAnon(arc) => arc.is_page_aligned_zero_copy(),
            Self::Heap(_) | Self::Shared(_) => false,
        }
    }
}

// ============================================================================
// GGUF Metadata Values & Tensor Descriptors
// ============================================================================

/// Typed GGUF metadata array storage (compact typed vectors avoid enum bloat
/// across 262k-token vocabularies).
#[derive(Debug, Clone)]
pub enum GgufArray {
    U8(Vec<u8>),
    I8(Vec<i8>),
    U16(Vec<u16>),
    I16(Vec<i16>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    F32(Vec<f32>),
    Bool(Vec<bool>),
    String(Vec<String>),
    U64(Vec<u64>),
    I64(Vec<i64>),
    F64(Vec<f64>),
    Nested(Vec<GgufArray>),
}

/// Typed GGUF metadata KV value.
#[derive(Debug, Clone)]
pub enum GgufValue {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    F32(f32),
    Bool(bool),
    String(String),
    U64(u64),
    I64(i64),
    F64(f64),
    Array(GgufArray),
}

impl GgufValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::U8(v) => Some(u64::from(v)),
            Self::I8(v) => u64::try_from(v).ok(),
            Self::U16(v) => Some(u64::from(v)),
            Self::I16(v) => u64::try_from(v).ok(),
            Self::U32(v) => Some(u64::from(v)),
            Self::I32(v) => u64::try_from(v).ok(),
            Self::U64(v) => Some(v),
            Self::I64(v) => u64::try_from(v).ok(),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        self.as_u64().and_then(|v| u32::try_from(v).ok())
    }

    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Self::F32(v) => Some(v),
            Self::F64(v) => Some(v as f32),
            Self::U32(v) => Some(v as f32),
            Self::I32(v) => Some(v as f32),
            Self::U64(v) => Some(v as f32),
            Self::I64(v) => Some(v as f32),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }
}

/// Descriptor for a single tensor inside a GGUF file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GgufTensorInfo {
    pub name: String,
    /// GGML dimension order: `dims[0]` is innermost contiguous row width (`ne[0]`),
    /// `dims[1]` is number of rows (`ne[1]`), etc.
    pub dims: Vec<u64>,
    pub qtype: GgmlType,
    /// Byte offset relative to `GgufModelFile::data_offset()`.
    pub offset: u64,
    /// Exact payload byte length computed from `dims` and `qtype`.
    pub byte_size: u64,
}

/// Zero-copy memory-mapped GGUF v2/v3 model container.
pub struct GgufModelFile {
    backing: MmapBacking,
    source_path: Option<std::path::PathBuf>,
    cached_sha256: std::sync::OnceLock<String>,
    version: u32,
    alignment: u64,
    data_offset: usize,
    metadata: BTreeMap<String, GgufValue>,
    tensors: HashMap<String, GgufTensorInfo>,
    tensor_names: Vec<String>,
}

impl GgufModelFile {
    /// Open and memory-map a GGUF v2/v3 file from disk, parsing its KV metadata
    /// and validating every tensor slice against the mapped byte length.
    pub fn open(path: &Path) -> Result<Self> {
        let preverified_sha = crate::boot::hf_hub::lookup_cached_file_sha256(path);
        let backing = MmapBacking::open_file(path)?;
        let mut parsed = Self::parse_backing(backing)
            .with_context(|| format!("loading GGUF model {}", path.display()))?;
        parsed.source_path = Some(path.to_path_buf());
        if let Some(sha) = preverified_sha {
            let _ = parsed.cached_sha256.set(sha);
        }
        Ok(parsed)
    }

    /// Parse a GGUF v2/v3 payload directly from an owned byte vector (useful
    /// for synthetic in-memory tests).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::parse_backing(MmapBacking::Heap(bytes))
    }

    /// Parse a GGUF v2/v3 payload directly from a shared immutable byte slice
    /// with zero heap copy (`MmapBacking::Shared`).
    pub fn from_shared_bytes(bytes: std::sync::Arc<[u8]>) -> Result<Self> {
        Self::parse_backing(MmapBacking::Shared(bytes))
    }

    /// Parse a GGUF v2/v3 payload directly from a page-aligned anonymous read-only
    /// VM slab (`MmapBacking::SharedAnon`), enabling true zero-copy Apple Metal UMA
    /// (`newBufferWithBytesNoCopy`) without file-backed disk-TOCTOU exposure.
    pub fn from_shared_anon(
        bytes: std::sync::Arc<PageAlignedImmutableBytes>,
        verified_sha256: Option<String>,
    ) -> Result<Self> {
        let parsed = Self::parse_backing(MmapBacking::SharedAnon(bytes))?;
        if let Some(sha) = verified_sha256 {
            let _ = parsed.cached_sha256.set(sha);
        }
        Ok(parsed)
    }

    /// Return a reference to the backing `Arc<[u8]>` when constructed via
    /// [`Self::from_shared_bytes`], or `None` for `mmap`/owned-vector backings.
    pub fn shared_bytes(&self) -> Option<&std::sync::Arc<[u8]>> {
        match &self.backing {
            MmapBacking::Shared(arc) => Some(arc),
            _ => None,
        }
    }

    /// Compute lowercase hex SHA-256 over the exact loaded GGUF file bytes.
    ///
    /// Used by `/v1/runtime/quant` to cryptographically bind runtime responses
    /// to the exact GGUF artifact loaded in memory.
    pub fn sha256_hex(&self) -> String {
        self.cached_sha256
            .get_or_init(|| {
                use sha2::{Digest, Sha256};
                use std::fmt::Write as _;

                let digest = Sha256::digest(self.backing.as_slice());
                let mut out = String::with_capacity(64);
                for b in digest {
                    let _ = write!(&mut out, "{b:02x}");
                }
                if let Some(ref p) = self.source_path {
                    crate::boot::hf_hub::record_cached_file_sha256(p, &out);
                }
                out
            })
            .clone()
    }

    fn parse_backing(backing: MmapBacking) -> Result<Self> {
        let (version, alignment, data_offset, metadata, tensors, tensor_names) = {
            let bytes = backing.as_slice();
            let mut cur = SliceCursor::new(bytes);

            let magic = cur.read_bytes(4).context("reading GGUF magic")?;
            if magic != GGUF_MAGIC {
                bail!(
                    "invalid GGUF magic: expected {:?}, got {:?}",
                    GGUF_MAGIC,
                    magic
                );
            }
            let version = cur.read_u32()?;
            if !(2..=3).contains(&version) {
                bail!("unsupported GGUF version {version} (expected v2 or v3)");
            }
            let tensor_count = cur.read_u64()?;
            let kv_count = cur.read_u64()?;
            ensure!(
                tensor_count <= MAX_TENSOR_COUNT,
                "GGUF tensor count {tensor_count} exceeds safety cap {MAX_TENSOR_COUNT}"
            );
            ensure!(
                kv_count <= MAX_KV_COUNT,
                "GGUF KV count {kv_count} exceeds safety cap {MAX_KV_COUNT}"
            );

            let mut metadata = BTreeMap::new();
            for _ in 0..kv_count {
                let key = cur.read_string()?;
                let val_type = cur.read_u32()?;
                let val = cur.read_value(val_type, 0)?;
                metadata.insert(key, val);
            }

            let alignment = metadata
                .get("general.alignment")
                .and_then(GgufValue::as_u64)
                .unwrap_or(DEFAULT_GGUF_ALIGNMENT);
            ensure!(
                alignment > 0 && alignment.is_power_of_two(),
                "invalid GGUF general.alignment {alignment} (must be a non-zero power of two)"
            );

            let mut tensors = HashMap::with_capacity(tensor_count as usize);
            let mut tensor_names = Vec::with_capacity(tensor_count as usize);

            for _ in 0..tensor_count {
                let name = cur.read_string()?;
                let n_dims = cur.read_u32()?;
                ensure!(
                    n_dims <= 8,
                    "tensor `{name}` has unsupported rank {n_dims} (> 8)"
                );
                let mut dims = Vec::with_capacity(n_dims as usize);
                let mut elements = if n_dims == 0 { 0u64 } else { 1u64 };
                for _ in 0..n_dims {
                    let d = cur.read_u64()?;
                    dims.push(d);
                    elements = elements
                        .checked_mul(d)
                        .ok_or_else(|| anyhow::anyhow!("tensor `{name}` element count overflow"))?;
                }
                let qtype_id = cur.read_u32()?;
                let qtype = GgmlType::from_id(qtype_id);
                let byte_size = qtype.tensor_bytes(elements).ok_or_else(|| {
                    anyhow::anyhow!(
                        "unsupported or unknown GGUF tensor type id {qtype_id} on `{name}`"
                    )
                })?;
                let offset = cur.read_u64()?;

                tensor_names.push(name.clone());
                let prev = tensors.insert(
                    name.clone(),
                    GgufTensorInfo {
                        name,
                        dims,
                        qtype,
                        offset,
                        byte_size,
                    },
                );
                ensure!(prev.is_none(), "duplicate tensor name in GGUF header");
            }

            let header_end = cur.pos() as u64;
            let data_offset_u64 = align_up(header_end, alignment)
                .ok_or_else(|| anyhow::anyhow!("GGUF data_offset alignment overflow"))?;
            let data_offset = usize::try_from(data_offset_u64)
                .context("GGUF data_offset exceeds platform usize")?;

            // Validate every tensor slice fits within the mapped file before returning.
            for info in tensors.values() {
                let rel_off = usize::try_from(info.offset).with_context(|| {
                    format!(
                        "tensor `{}` offset {} overflows usize",
                        info.name, info.offset
                    )
                })?;
                let len = usize::try_from(info.byte_size).with_context(|| {
                    format!(
                        "tensor `{}` byte_size {} overflows usize",
                        info.name, info.byte_size
                    )
                })?;
                let start = data_offset.checked_add(rel_off).ok_or_else(|| {
                    anyhow::anyhow!("tensor `{}` start offset overflow", info.name)
                })?;
                let end = start
                    .checked_add(len)
                    .ok_or_else(|| anyhow::anyhow!("tensor `{}` end offset overflow", info.name))?;
                ensure!(
                    end <= bytes.len(),
                    "tensor `{}` slice [{}..{}] exceeds mapped GGUF file length {}",
                    info.name,
                    start,
                    end,
                    bytes.len()
                );
            }

            (
                version,
                alignment,
                data_offset,
                metadata,
                tensors,
                tensor_names,
            )
        };

        Ok(Self {
            backing,
            source_path: None,
            cached_sha256: std::sync::OnceLock::new(),
            version,
            alignment,
            data_offset,
            metadata,
            tensors,
            tensor_names,
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn alignment(&self) -> u64 {
        self.alignment
    }

    pub fn data_offset(&self) -> usize {
        self.data_offset
    }

    pub fn file_len(&self) -> usize {
        self.backing.as_slice().len()
    }

    pub fn is_mmap(&self) -> bool {
        self.backing.is_mmap()
    }

    /// Returns `true` when the backing byte buffer is OS page-aligned with the full
    /// trailing page mapped and immutable (`Mmap` file mapping OR anonymous `SharedAnon`
    /// read-only slab), safe for Apple Metal `newBufferWithBytesNoCopy` zero-copy UMA.
    pub fn is_page_aligned_zero_copy(&self) -> bool {
        self.backing.is_page_aligned_zero_copy()
    }

    /// Return the separated backing-memory properties for GPU executor initialization.
    ///
    /// Guarantees that anonymous [`PageAlignedImmutableBytes`] slabs advertise
    /// `page_aligned_zero_copy = true` (for zero-copy Apple Metal / AMD UMA) while keeping
    /// `file_backed_mmap = false` so Vulkan/OpenCL backends never call
    /// `madvise(MADV_DONTNEED)` and zero out anonymous weights on Linux/Android.
    #[inline]
    pub fn weight_memory_properties(&self) -> WeightMemoryProperties {
        WeightMemoryProperties {
            file_backed_mmap: self.is_mmap(),
            page_aligned_zero_copy: self.is_page_aligned_zero_copy(),
        }
    }

    pub fn metadata(&self) -> &BTreeMap<String, GgufValue> {
        &self.metadata
    }

    pub fn tensor_names(&self) -> &[String] {
        &self.tensor_names
    }

    pub fn tensor_count(&self) -> usize {
        self.tensors.len()
    }

    pub fn has_tensor(&self, name: &str) -> bool {
        self.tensors.contains_key(name)
    }

    pub fn tensor_info(&self, name: &str) -> Option<&GgufTensorInfo> {
        self.tensors.get(name)
    }

    /// Return the full read-only mapped byte slice of the GGUF file.
    #[inline]
    pub fn raw_bytes(&self) -> &[u8] {
        self.backing.as_slice()
    }

    /// Return the tensor descriptor and validated byte range inside
    /// [`Self::raw_bytes`] for `name`.
    pub fn tensor_range(&self, name: &str) -> Result<(&GgufTensorInfo, std::ops::Range<usize>)> {
        let info = self
            .tensors
            .get(name)
            .ok_or_else(|| anyhow::anyhow!("missing required GGUF tensor `{name}`"))?;
        let rel_off = usize::try_from(info.offset)
            .with_context(|| format!("tensor `{name}` offset overflow"))?;
        let len = usize::try_from(info.byte_size)
            .with_context(|| format!("tensor `{name}` byte_size overflow"))?;
        let start = self
            .data_offset
            .checked_add(rel_off)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` start offset overflow"))?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` end offset overflow"))?;
        let all = self.backing.as_slice();
        ensure!(
            end <= all.len(),
            "tensor `{name}` slice [{start}..{end}] out of bounds (len={})",
            all.len()
        );
        Ok((info, start..end))
    }

    /// Return the tensor descriptor and zero-copy mapped byte slice for `name`,
    /// bounds-checked against the mapped file length.
    pub fn tensor_bytes(&self, name: &str) -> Result<(&GgufTensorInfo, &[u8])> {
        let (info, range) = self.tensor_range(name)?;
        Ok((info, &self.backing.as_slice()[range]))
    }

    pub fn kv_str(&self, key: &str) -> Option<&str> {
        self.metadata.get(key).and_then(GgufValue::as_str)
    }

    pub fn kv_u32(&self, key: &str) -> Option<u32> {
        self.metadata.get(key).and_then(GgufValue::as_u32)
    }

    pub fn kv_u64(&self, key: &str) -> Option<u64> {
        self.metadata.get(key).and_then(GgufValue::as_u64)
    }

    pub fn kv_f32(&self, key: &str) -> Option<f32> {
        self.metadata.get(key).and_then(GgufValue::as_f32)
    }

    pub fn kv_bool(&self, key: &str) -> Option<bool> {
        self.metadata.get(key).and_then(GgufValue::as_bool)
    }

    pub fn kv_str_array(&self, key: &str) -> Option<&[String]> {
        match self.metadata.get(key)? {
            GgufValue::Array(GgufArray::String(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn kv_f32_array(&self, key: &str) -> Option<&[f32]> {
        match self.metadata.get(key)? {
            GgufValue::Array(GgufArray::F32(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    pub fn kv_i32_array(&self, key: &str) -> Option<&[i32]> {
        match self.metadata.get(key)? {
            GgufValue::Array(GgufArray::I32(v)) => Some(v.as_slice()),
            _ => None,
        }
    }

    /// Construct the embedded [`GgufTokenizer`] from this file's `tokenizer.ggml.*` metadata.
    pub fn load_tokenizer(&self) -> Result<GgufTokenizer> {
        GgufTokenizer::from_gguf(self)
    }
}

#[inline]
pub fn align_up(value: u64, alignment: u64) -> Option<u64> {
    if alignment == 0 || !alignment.is_power_of_two() {
        return None;
    }
    let mask = alignment - 1;
    value.checked_add(mask).map(|v| v & !mask)
}

// ============================================================================
// Bounds-checked slice cursor for GGUF header parsing
// ============================================================================

struct SliceCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> SliceCursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    #[inline]
    fn pos(&self) -> usize {
        self.pos
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| anyhow::anyhow!("GGUF cursor offset overflow"))?;
        ensure!(
            end <= self.data.len(),
            "unexpected EOF in GGUF header at byte {} (needed {len} bytes, total {})",
            self.pos,
            self.data.len()
        );
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_bytes(1)?[0] as i8)
    }

    fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_i16(&mut self) -> Result<i16> {
        let b = self.read_bytes(2)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> Result<u64> {
        let b = self.read_bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_i64(&mut self) -> Result<i64> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_f64(&mut self) -> Result<f64> {
        let b = self.read_bytes(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_string(&mut self) -> Result<String> {
        let raw_len = self.read_u64()?;
        let len = usize::try_from(raw_len)
            .map_err(|_| anyhow::anyhow!("GGUF string length {raw_len} overflows usize"))?;
        ensure!(
            len <= MAX_STRING_BYTES,
            "GGUF string length {len} exceeds safety limit {MAX_STRING_BYTES}"
        );
        let bytes = self.read_bytes(len)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn read_value(&mut self, val_type: u32, depth: usize) -> Result<GgufValue> {
        Ok(match val_type {
            0 => GgufValue::U8(self.read_u8()?),
            1 => GgufValue::I8(self.read_i8()?),
            2 => GgufValue::U16(self.read_u16()?),
            3 => GgufValue::I16(self.read_i16()?),
            4 => GgufValue::U32(self.read_u32()?),
            5 => GgufValue::I32(self.read_i32()?),
            6 => GgufValue::F32(self.read_f32()?),
            7 => GgufValue::Bool(self.read_u8()? != 0),
            8 => GgufValue::String(self.read_string()?),
            9 => GgufValue::Array(self.read_array(depth)?),
            10 => GgufValue::U64(self.read_u64()?),
            11 => GgufValue::I64(self.read_i64()?),
            12 => GgufValue::F64(self.read_f64()?),
            other => bail!("unknown GGUF metadata value type {other}"),
        })
    }

    fn read_array(&mut self, depth: usize) -> Result<GgufArray> {
        ensure!(
            depth < MAX_ARRAY_NESTING_DEPTH,
            "GGUF nested array depth exceeds safety cap {MAX_ARRAY_NESTING_DEPTH}"
        );
        let elem_type = self.read_u32()?;
        let raw_len = self.read_u64()?;
        let len = usize::try_from(raw_len)
            .map_err(|_| anyhow::anyhow!("GGUF array length {raw_len} overflows usize"))?;
        ensure!(
            len <= MAX_ARRAY_LEN,
            "GGUF array length {len} exceeds safety limit {MAX_ARRAY_LEN}"
        );
        Ok(match elem_type {
            0 => {
                let bytes = self.read_bytes(len)?;
                GgufArray::U8(bytes.to_vec())
            }
            1 => {
                let bytes = self.read_bytes(len)?;
                GgufArray::I8(bytes.iter().map(|&b| b as i8).collect())
            }
            2 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_u16()?);
                }
                GgufArray::U16(v)
            }
            3 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_i16()?);
                }
                GgufArray::I16(v)
            }
            4 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_u32()?);
                }
                GgufArray::U32(v)
            }
            5 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_i32()?);
                }
                GgufArray::I32(v)
            }
            6 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_f32()?);
                }
                GgufArray::F32(v)
            }
            7 => {
                let bytes = self.read_bytes(len)?;
                GgufArray::Bool(bytes.iter().map(|&b| b != 0).collect())
            }
            8 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_string()?);
                }
                GgufArray::String(v)
            }
            9 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_array(depth + 1)?);
                }
                GgufArray::Nested(v)
            }
            10 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_u64()?);
                }
                GgufArray::U64(v)
            }
            11 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_i64()?);
                }
                GgufArray::I64(v)
            }
            12 => {
                let mut v = Vec::with_capacity(len);
                for _ in 0..len {
                    v.push(self.read_f64()?);
                }
                GgufArray::F64(v)
            }
            other => bail!("unknown GGUF array element type {other}"),
        })
    }
}

// ============================================================================
// Embedded SentencePiece GGUF Tokenizer (exact special-token split + score BPE)
// ============================================================================

#[derive(Default)]
struct TrieNode {
    children: Vec<(u8, u32)>,
    /// `(token_id, is_control)`
    token: Option<(u32, bool)>,
}

struct SpecialTokenTrie {
    nodes: Vec<TrieNode>,
    start_byte: [bool; 256],
    max_special_bytes: usize,
}

impl SpecialTokenTrie {
    fn new() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
            start_byte: [false; 256],
            max_special_bytes: 0,
        }
    }

    fn insert(&mut self, piece: &str, id: u32, is_control: bool) {
        let bytes = piece.as_bytes();
        if bytes.is_empty() {
            return;
        }
        self.start_byte[bytes[0] as usize] = true;
        self.max_special_bytes = self.max_special_bytes.max(bytes.len());
        let mut cur = 0usize;
        for &b in bytes {
            let next = match self.nodes[cur]
                .children
                .binary_search_by_key(&b, |&(k, _)| k)
            {
                Ok(idx) => self.nodes[cur].children[idx].1 as usize,
                Err(ins_idx) => {
                    let new_id = self.nodes.len() as u32;
                    self.nodes.push(TrieNode::default());
                    self.nodes[cur].children.insert(ins_idx, (b, new_id));
                    new_id as usize
                }
            };
            cur = next;
        }
        if self.nodes[cur].token.is_none() {
            self.nodes[cur].token = Some((id, is_control));
        }
    }

    /// Return the longest matching special/user-defined token at the start of `bytes`.
    #[inline]
    fn longest_match(&self, bytes: &[u8], include_control: bool) -> Option<(usize, u32)> {
        if bytes.is_empty() || !self.start_byte[bytes[0] as usize] {
            return None;
        }
        let mut cur = 0usize;
        let mut best: Option<(usize, u32)> = None;
        for (i, &b) in bytes.iter().enumerate() {
            match self.nodes[cur]
                .children
                .binary_search_by_key(&b, |&(k, _)| k)
            {
                Ok(idx) => {
                    cur = self.nodes[cur].children[idx].1 as usize;
                    if let Some((tok_id, is_control)) = self.nodes[cur].token {
                        if include_control || !is_control {
                            best = Some((i + 1, tok_id));
                        }
                    }
                }
                Err(_) => break,
            }
        }
        best
    }
}

// ============================================================================
// GPT-2 Byte-Level BPE Lookup Tables & Pre-Tokenizer Scanner
// ============================================================================

const fn is_gpt2_direct_byte(b: usize) -> bool {
    (b >= 33 && b <= 126) || (b >= 161 && b <= 172) || (b >= 174 && b <= 255)
}

const fn build_gpt2_bytes_to_unicode() -> [char; 256] {
    let mut table = ['\0'; 256];
    let mut next_extra = 256u32;
    let mut b = 0usize;
    while b < 256 {
        let cp = if is_gpt2_direct_byte(b) {
            b as u32
        } else {
            let v = next_extra;
            next_extra += 1;
            v
        };
        table[b] = match char::from_u32(cp) {
            Some(ch) => ch,
            None => '\0',
        };
        b += 1;
    }
    table
}

const fn build_gpt2_unicode_to_byte() -> [Option<u8>; 324] {
    let fwd = build_gpt2_bytes_to_unicode();
    let mut inv = [None; 324];
    let mut b = 0usize;
    while b < 256 {
        let cp = fwd[b] as usize;
        if cp < inv.len() {
            inv[cp] = Some(b as u8);
        }
        b += 1;
    }
    inv
}

const GPT2_BYTES_TO_UNICODE: [char; 256] = build_gpt2_bytes_to_unicode();
const GPT2_UNICODE_TO_BYTE: [Option<u8>; 324] = build_gpt2_unicode_to_byte();

/// Return the bijective GPT-2 byte-to-Unicode lookup table
/// (`0x20` -> `'Ġ'`, `0x0A` -> `'Ċ'`, printable ASCII unchanged).
#[inline]
pub const fn gpt2_bytes_to_unicode() -> &'static [char; 256] {
    &GPT2_BYTES_TO_UNICODE
}

/// Map a GPT-2 byte-level BPE Unicode character back to its original raw byte.
#[inline]
pub const fn gpt2_unicode_to_byte(ch: char) -> Option<u8> {
    let cp = ch as u32;
    if cp < GPT2_UNICODE_TO_BYTE.len() as u32 {
        GPT2_UNICODE_TO_BYTE[cp as usize]
    } else {
        None
    }
}

#[derive(Clone, Copy)]
struct Gpt2PreConfig {
    /// Maximum consecutive Unicode digits per pre-token chunk (`1` for Qwen2/Qwen3.5,
    /// `3` for Llama3/LFM2/Inkling2, `usize::MAX` for classic GPT-2).
    max_digits: usize,
    /// Whether to split English contractions `(?i:'s|'t|'re|'ve|'m|'ll|'d)`.
    contractions: bool,
    /// Whether only ASCII `' '` can prefix `\p{L}+` (`true` for Inkling2 / classic GPT-2),
    /// versus any non-CR/LF/letter/digit char (`false` for Llama3 / LFM2 / Qwen2 / Qwen3.5).
    space_only_letter_prefix: bool,
}

impl Gpt2PreConfig {
    fn for_pre(pre: &str) -> Self {
        match pre.trim().to_ascii_lowercase().as_str() {
            "qwen2" | "qwen35" | "qwen3" | "deepseek-r1-qwen" => Self {
                max_digits: 1,
                contractions: true,
                space_only_letter_prefix: false,
            },
            "inkling2" | "inkling" => Self {
                max_digits: 3,
                contractions: false,
                space_only_letter_prefix: true,
            },
            "gpt-2" | "gpt2" | "mpt" | "refact" => Self {
                max_digits: usize::MAX,
                contractions: true,
                space_only_letter_prefix: true,
            },
            // Covers "lfm2", "lfm3", "llama3", "llama-bpe", "smollm", "deepseek-v3", "default", etc.
            _ => Self {
                max_digits: 3,
                contractions: true,
                space_only_letter_prefix: false,
            },
        }
    }
}

/// Split plain text (already stripped of special/control tokens) into GPT-2 BPE
/// pre-token chunks respecting `tokenizer.ggml.pre` (`lfm2`, `qwen35`, `inkling2`,
/// `llama3`, `qwen2`, `gpt2`, etc.).
fn pretokenize_gpt2<'a>(text: &'a str, pre: &str) -> Vec<&'a str> {
    if text.is_empty() {
        return Vec::new();
    }
    let cfg = Gpt2PreConfig::for_pre(pre);
    let mut chars: Vec<(usize, char)> = text.char_indices().collect();
    let len = chars.len();
    chars.push((text.len(), '\0'));

    #[inline]
    fn is_letter(c: char) -> bool {
        c.is_alphabetic()
    }
    #[inline]
    fn is_number(c: char) -> bool {
        c.is_numeric()
    }
    #[inline]
    fn is_ws(c: char) -> bool {
        c.is_whitespace()
    }
    #[inline]
    fn is_nl(c: char) -> bool {
        matches!(c, '\r' | '\n')
    }

    let mut chunks: Vec<&'a str> = Vec::with_capacity(len / 4 + 4);
    let mut i = 0usize;

    while i < len {
        let c = chars[i].1;

        // 1. English contractions: (?i:'s|'t|'re|'ve|'m|'ll|'d)
        if cfg.contractions && c == '\'' && i + 1 < len {
            let c1 = chars[i + 1].1.to_ascii_lowercase();
            if i + 2 < len {
                let c2 = chars[i + 2].1.to_ascii_lowercase();
                if matches!((c1, c2), ('r', 'e') | ('v', 'e') | ('l', 'l')) {
                    chunks.push(&text[chars[i].0..chars[i + 3].0]);
                    i += 3;
                    continue;
                }
            }
            if matches!(c1, 's' | 't' | 'm' | 'd') {
                chunks.push(&text[chars[i].0..chars[i + 2].0]);
                i += 2;
                continue;
            }
        }

        // 2. Letters with optional prefix: [^\r\n\p{L}\p{N}]?\p{L}+ or  ?\p{L}+
        if is_letter(c) {
            let mut j = i + 1;
            while j < len && is_letter(chars[j].1) {
                j += 1;
            }
            chunks.push(&text[chars[i].0..chars[j].0]);
            i = j;
            continue;
        }
        if i + 1 < len && is_letter(chars[i + 1].1) {
            let prefix_ok = if cfg.space_only_letter_prefix {
                c == ' '
            } else {
                !is_nl(c) && !is_letter(c) && !is_number(c)
            };
            if prefix_ok {
                let mut j = i + 2;
                while j < len && is_letter(chars[j].1) {
                    j += 1;
                }
                chunks.push(&text[chars[i].0..chars[j].0]);
                i = j;
                continue;
            }
        }

        // 3. Numbers: \p{N}{1,max_digits}
        if is_number(c) {
            let mut j = i + 1;
            while j < len && (j - i) < cfg.max_digits && is_number(chars[j].1) {
                j += 1;
            }
            chunks.push(&text[chars[i].0..chars[j].0]);
            i = j;
            continue;
        }

        // 4. Punctuation/symbols with optional leading space and trailing newlines:
        //     ?[^\s\p{L}\p{N}]+[\r\n]*
        let is_punct = |ch: char| !is_ws(ch) && !is_letter(ch) && !is_number(ch);
        if is_punct(c) || (c == ' ' && i + 1 < len && is_punct(chars[i + 1].1)) {
            let mut j = if c == ' ' { i + 2 } else { i + 1 };
            while j < len && is_punct(chars[j].1) {
                j += 1;
            }
            while j < len && is_nl(chars[j].1) {
                j += 1;
            }
            chunks.push(&text[chars[i].0..chars[j].0]);
            i = j;
            continue;
        }

        // 5-7. Whitespace: \s*[\r\n]+ | \s+(?!\S) | \s+
        if is_ws(c) {
            let mut j = i;
            let mut last_nl: Option<usize> = None;
            while j < len && is_ws(chars[j].1) {
                if is_nl(chars[j].1) {
                    last_nl = Some(j);
                }
                j += 1;
            }
            if let Some(nl_idx) = last_nl {
                chunks.push(&text[chars[i].0..chars[nl_idx + 1].0]);
                i = nl_idx + 1;
                continue;
            }
            if j == len {
                chunks.push(&text[chars[i].0..chars[j].0]);
                i = j;
                continue;
            }
            if j - i > 1 {
                chunks.push(&text[chars[i].0..chars[j - 1].0]);
                i = j - 1;
                continue;
            }
            chunks.push(&text[chars[i].0..chars[i + 1].0]);
            i += 1;
            continue;
        }

        // Unreachable defensive fallback (advances by one character).
        chunks.push(&text[chars[i].0..chars[i + 1].0]);
        i += 1;
    }

    chunks
}

/// Embedded SentencePiece (`"llama"`) and GPT-2 byte-level BPE (`"gpt2"`)
/// tokenizer parsed directly from a GGUF file's `tokenizer.ggml.*` metadata.
pub struct GgufTokenizer {
    pub tokens: Vec<String>,
    pub scores: Vec<f32>,
    pub token_types: Vec<i32>,
    pub bos_id: u32,
    pub eos_id: u32,
    pub eot_id: Option<u32>,
    pub unk_id: u32,
    pub add_bos: bool,
    pub add_space_prefix: bool,
    model_kind: String,
    pre_tokenizer: String,
    token_to_id: HashMap<String, u32>,
    byte_tokens: [Option<u32>; 256],
    gpt2_byte_tokens: [Option<u32>; 256],
    bpe_merges: HashMap<(u32, u32), (u32, u32)>,
    special_trie: SpecialTokenTrie,
    all_eog_ids: Vec<u32>,
}

/// Recorded verified `Segment::Special` split boundary produced while tokenizing
/// a prompt, enabling exact incremental prefix reuse across multi-turn prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TokenBoundary {
    pub byte_start: usize,
    pub byte_end: usize,
    pub token_len: usize,
    pub is_first_text_after: bool,
    pub token_id: u32,
}

/// Cached prompt string and verified special-token boundaries for incremental
/// multi-turn tokenization in native inference engines.
#[derive(Debug, Clone, Default)]
pub(crate) struct IncrementalTokenState {
    pub prompt_text: String,
    pub boundaries: Vec<TokenBoundary>,
}

impl IncrementalTokenState {
    pub(crate) fn clear(&mut self) {
        self.prompt_text.clear();
        self.boundaries.clear();
    }
}

#[inline]
fn longest_common_utf8_prefix_len(a: &str, b: &str) -> usize {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let min_len = ab.len().min(bb.len());
    let mut common = 0usize;
    // Fast 8-byte chunk comparison before byte-level tail scan.
    while common + 8 <= min_len {
        let ca = &ab[common..common + 8];
        let cb = &bb[common..common + 8];
        if ca != cb {
            break;
        }
        common += 8;
    }
    while common < min_len && ab[common] == bb[common] {
        common += 1;
    }
    while common > 0 && (!a.is_char_boundary(common) || !b.is_char_boundary(common)) {
        common -= 1;
    }
    common
}

impl GgufTokenizer {
    /// Load tokenizer tables from a parsed [`GgufModelFile`].
    pub fn from_gguf(gguf: &GgufModelFile) -> Result<Self> {
        let model_kind = gguf
            .kv_str("tokenizer.ggml.model")
            .unwrap_or("llama")
            .to_string();
        let pre_tokenizer = gguf
            .kv_str("tokenizer.ggml.pre")
            .unwrap_or("default")
            .to_string();
        let is_gpt2 = model_kind.eq_ignore_ascii_case("gpt2");

        let tokens = gguf
            .kv_str_array("tokenizer.ggml.tokens")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `tokenizer.ggml.tokens` array"))?
            .to_vec();
        ensure!(!tokens.is_empty(), "GGUF vocabulary is empty");

        let scores = gguf
            .kv_f32_array("tokenizer.ggml.scores")
            .map(|s| s.to_vec())
            .unwrap_or_else(|| vec![0.0f32; tokens.len()]);
        ensure!(
            scores.len() == tokens.len(),
            "tokenizer.ggml.scores length {} != tokens length {}",
            scores.len(),
            tokens.len()
        );

        let token_types = gguf
            .kv_i32_array("tokenizer.ggml.token_type")
            .map(|s| s.to_vec())
            .unwrap_or_else(|| vec![TOKEN_TYPE_NORMAL; tokens.len()]);
        ensure!(
            token_types.len() == tokens.len(),
            "tokenizer.ggml.token_type length {} != tokens length {}",
            token_types.len(),
            tokens.len()
        );

        let merges = gguf
            .kv_str_array("tokenizer.ggml.merges")
            .map(|s| s.to_vec())
            .unwrap_or_default();

        let eos_id = gguf.kv_u32("tokenizer.ggml.eos_token_id").unwrap_or(1);
        let eot_id = gguf.kv_u32("tokenizer.ggml.eot_token_id");
        let bos_id = gguf
            .kv_u32("tokenizer.ggml.bos_token_id")
            .unwrap_or(if is_gpt2 { eos_id } else { 2 });
        let unk_id = gguf
            .kv_u32("tokenizer.ggml.unknown_token_id")
            .unwrap_or(if is_gpt2 { eos_id } else { 3 });
        let add_bos = gguf
            .kv_bool("tokenizer.ggml.add_bos_token")
            .unwrap_or(!is_gpt2);
        let add_space_prefix = gguf
            .kv_bool("tokenizer.ggml.add_space_prefix")
            .unwrap_or(!is_gpt2);

        Self::build(
            model_kind,
            pre_tokenizer,
            tokens,
            scores,
            token_types,
            &merges,
            bos_id,
            eos_id,
            eot_id,
            unk_id,
            add_bos,
            add_space_prefix,
        )
    }

    /// Construct a SentencePiece (`"llama"`) [`GgufTokenizer`] directly from
    /// vocabulary arrays (also used by unit tests).
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        tokens: Vec<String>,
        scores: Vec<f32>,
        token_types: Vec<i32>,
        bos_id: u32,
        eos_id: u32,
        unk_id: u32,
        add_bos: bool,
        add_space_prefix: bool,
    ) -> Result<Self> {
        Self::build(
            "llama".to_string(),
            "default".to_string(),
            tokens,
            scores,
            token_types,
            &[],
            bos_id,
            eos_id,
            None,
            unk_id,
            add_bos,
            add_space_prefix,
        )
    }

    /// Construct a GPT-2 byte-level BPE (`"gpt2"`) [`GgufTokenizer`] directly
    /// from vocabulary arrays and BPE merge pairs (`"tok_a tok_b"`).
    #[allow(clippy::too_many_arguments)]
    pub fn from_gpt2_parts(
        tokens: Vec<String>,
        token_types: Vec<i32>,
        merges: &[String],
        pre_tokenizer: &str,
        bos_id: u32,
        eos_id: u32,
        eot_id: Option<u32>,
        add_bos: bool,
    ) -> Result<Self> {
        let scores = vec![0.0f32; tokens.len()];
        Self::build(
            "gpt2".to_string(),
            pre_tokenizer.to_string(),
            tokens,
            scores,
            token_types,
            merges,
            bos_id,
            eos_id,
            eot_id,
            eos_id,
            add_bos,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        model_kind: String,
        pre_tokenizer: String,
        tokens: Vec<String>,
        scores: Vec<f32>,
        token_types: Vec<i32>,
        merges: &[String],
        bos_id: u32,
        eos_id: u32,
        eot_id: Option<u32>,
        unk_id: u32,
        add_bos: bool,
        add_space_prefix: bool,
    ) -> Result<Self> {
        ensure!(!tokens.is_empty(), "vocabulary must not be empty");
        ensure!(
            scores.len() == tokens.len() && token_types.len() == tokens.len(),
            "tokenizer arrays (tokens={}, scores={}, types={}) must have equal length",
            tokens.len(),
            scores.len(),
            token_types.len()
        );

        let is_gpt2 = model_kind.eq_ignore_ascii_case("gpt2");
        let mut token_to_id = HashMap::with_capacity(tokens.len());
        let mut byte_tokens = [None; 256];
        let mut gpt2_byte_tokens = [None; 256];
        let mut special_trie = SpecialTokenTrie::new();
        let mut all_eog_ids = vec![eos_id];
        if let Some(eot) = eot_id {
            if !all_eog_ids.contains(&eot) {
                all_eog_ids.push(eot);
            }
        }

        for (idx, (tok, &ttype)) in tokens.iter().zip(token_types.iter()).enumerate() {
            let id = idx as u32;
            if ttype == TOKEN_TYPE_NORMAL {
                token_to_id.entry(tok.clone()).or_insert(id);
                if is_gpt2 {
                    let mut it = tok.chars();
                    if let (Some(ch), None) = (it.next(), it.next()) {
                        if let Some(b) = gpt2_unicode_to_byte(ch) {
                            gpt2_byte_tokens[b as usize].get_or_insert(id);
                        }
                    }
                }
            }

            if ttype == TOKEN_TYPE_BYTE || parse_byte_token(tok).is_some() {
                if let Some(b) = parse_byte_token(tok) {
                    if byte_tokens[b as usize].is_none() || ttype == TOKEN_TYPE_BYTE {
                        byte_tokens[b as usize] = Some(id);
                    }
                }
            }

            if ttype == TOKEN_TYPE_CONTROL || ttype == TOKEN_TYPE_USER_DEFINED {
                special_trie.insert(tok, id, ttype == TOKEN_TYPE_CONTROL);
            }

            let is_known_eog = matches!(
                tok.as_str(),
                "<eos>"
                    | "<end_of_turn>"
                    | "<turn|>"
                    | "<|im_end|>"
                    | "<|endoftext|>"
                    | "<|eot_id|>"
                    | "<|end_of_text|>"
            ) || (ttype == TOKEN_TYPE_CONTROL
                && tok.as_str() == "<start_function_response>");
            if is_known_eog
                && (ttype == TOKEN_TYPE_CONTROL || ttype == TOKEN_TYPE_USER_DEFINED)
                && !all_eog_ids.contains(&id)
            {
                all_eog_ids.push(id);
            }
        }

        let is_gemma4_bpe = model_kind.eq_ignore_ascii_case("gemma4");
        let use_bpe_merges = (is_gpt2 || is_gemma4_bpe) && !merges.is_empty();
        let mut bpe_merges = if use_bpe_merges {
            HashMap::with_capacity(merges.len())
        } else {
            HashMap::new()
        };
        if use_bpe_merges {
            let mut merged_buf = String::with_capacity(64);
            for (rank, entry) in merges.iter().enumerate() {
                let Some((left, right)) = entry.split_once(' ') else {
                    continue;
                };
                let (Some(&left_id), Some(&right_id)) =
                    (token_to_id.get(left), token_to_id.get(right))
                else {
                    continue;
                };
                merged_buf.clear();
                merged_buf.push_str(left);
                merged_buf.push_str(right);
                if let Some(&merged_id) = token_to_id.get(merged_buf.as_str()) {
                    bpe_merges
                        .entry((left_id, right_id))
                        .or_insert((rank as u32, merged_id));
                }
            }
        }

        Ok(Self {
            tokens,
            scores,
            token_types,
            bos_id,
            eos_id,
            eot_id,
            unk_id,
            add_bos,
            add_space_prefix,
            model_kind,
            pre_tokenizer,
            token_to_id,
            byte_tokens,
            gpt2_byte_tokens,
            bpe_merges,
            special_trie,
            all_eog_ids,
        })
    }

    pub fn vocab_size(&self) -> usize {
        self.tokens.len()
    }

    /// Return the GGUF tokenizer model identifier (e.g. `"llama"` or `"gpt2"`).
    #[inline]
    pub fn model_kind(&self) -> &str {
        &self.model_kind
    }

    /// Return the GGUF pre-tokenizer preset (e.g. `"default"`, `"lfm2"`, `"qwen35"`, `"inkling2"`).
    #[inline]
    pub fn pre_tokenizer(&self) -> &str {
        &self.pre_tokenizer
    }

    /// True when this tokenizer uses GPT-2 byte-level BPE (`tokenizer.ggml.model == "gpt2"`).
    #[inline]
    pub fn is_gpt2(&self) -> bool {
        self.model_kind.eq_ignore_ascii_case("gpt2")
    }

    /// Return true when `id` is a real tokenizer end-of-generation token (`eos_id`,
    /// `eot_id`, `<eos>`, `<end_of_turn>`, `<|im_end|>`, `<|endoftext|>`, etc.).
    ///
    /// Never matches `NON_FINITE_LOGITS_HALT_ID`: numerical faults must propagate
    /// as typed inference errors via [`is_non_finite_logits_halt`], never as clean
    /// EOG stops (`AGENTS.md` Rule 3).
    #[inline]
    pub fn is_eog(&self, id: u32) -> bool {
        self.all_eog_ids.contains(&id)
    }

    /// Return all recognized end-of-generation token IDs for this vocabulary.
    pub fn eog_ids(&self) -> &[u32] {
        &self.all_eog_ids
    }

    /// Encode `text` into token IDs using `self.add_bos` and special-token parsing.
    ///
    /// If `self.add_bos` is true and `text` already begins with the `<bos>`
    /// control token, `<bos>` is NOT duplicated.
    pub fn encode(&self, text: &str) -> Vec<u32> {
        self.encode_with_options(text, self.add_bos, true)
    }

    /// Encode `text` with explicit control over BOS insertion and special-token splitting.
    pub fn encode_with_options(&self, text: &str, add_bos: bool, parse_special: bool) -> Vec<u32> {
        let mut out = Vec::with_capacity(text.len() / 3 + 4);
        self.encode_with_options_into(text, add_bos, parse_special, true, 0, &mut out, None);
        out
    }

    /// Encode `text` (using `self.add_bos` and `parse_special = true`) and record
    /// every verified `Segment::Special` boundary for future incremental reuse.
    pub(crate) fn encode_with_boundaries(&self, text: &str) -> (Vec<u32>, Vec<TokenBoundary>) {
        let mut out = Vec::with_capacity(text.len() / 3 + 4);
        let mut boundaries = Vec::new();
        self.encode_with_options_into(
            text,
            self.add_bos,
            true,
            true,
            0,
            &mut out,
            Some(&mut boundaries),
        );
        (out, boundaries)
    }

    /// Incrementally encode `prompt` by reusing cached token IDs up to the deepest
    /// verified `Segment::Special` boundary within the common UTF-8 prefix of
    /// `prev`, falling back to full `encode_with_boundaries` whenever no boundary
    /// can be proven 100% equivalent to `self.encode(prompt)`.
    pub(crate) fn encode_incremental(
        &self,
        prompt: &str,
        prev: Option<(&IncrementalTokenState, &[u32])>,
    ) -> (Vec<u32>, IncrementalTokenState, bool) {
        if let Some((prev_state, prev_tokens)) = prev {
            if !prev_state.boundaries.is_empty() && !prev_tokens.is_empty() {
                let common_bytes = longest_common_utf8_prefix_len(&prev_state.prompt_text, prompt);
                let prompt_bytes = prompt.as_bytes();
                let max_special = self.special_trie.max_special_bytes;

                for (idx, b) in prev_state.boundaries.iter().enumerate().rev() {
                    if b.byte_end > common_bytes || b.token_len > prev_tokens.len() {
                        continue;
                    }
                    // Verify the special token at `b.byte_start` still matches the exact
                    // same span `[b.byte_start..b.byte_end]` in the new prompt (e.g. not
                    // extended into a longer special token like `<end_of_turn>_v2`).
                    let expected_len = b.byte_end - b.byte_start;
                    let exact_special_match = self
                        .special_trie
                        .longest_match(&prompt_bytes[b.byte_start..], true)
                        .is_some_and(|(mlen, tid)| mlen == expected_len && tid == b.token_id);
                    if !exact_special_match {
                        continue;
                    }

                    // Verify no special token starting strictly before `b.byte_start`
                    // could extend past `b.byte_end` in the new prompt.
                    let check_start = b.byte_end.saturating_sub(max_special.saturating_sub(1));
                    let mut crossed = false;
                    for j in check_start..b.byte_start {
                        if !prompt.is_char_boundary(j) {
                            continue;
                        }
                        if let Some((mlen, _)) =
                            self.special_trie.longest_match(&prompt_bytes[j..], true)
                        {
                            if j + mlen > b.byte_end {
                                crossed = true;
                                break;
                            }
                        }
                    }
                    if crossed {
                        continue;
                    }

                    let mut out = Vec::with_capacity(
                        b.token_len + (prompt.len().saturating_sub(b.byte_end)) / 3 + 4,
                    );
                    out.extend_from_slice(&prev_tokens[..b.token_len]);
                    let mut boundaries = Vec::with_capacity(idx + 5);
                    boundaries.extend_from_slice(&prev_state.boundaries[..=idx]);
                    self.encode_with_options_into(
                        &prompt[b.byte_end..],
                        false,
                        true,
                        b.is_first_text_after,
                        b.byte_end,
                        &mut out,
                        Some(&mut boundaries),
                    );
                    return (
                        out,
                        IncrementalTokenState {
                            prompt_text: prompt.to_string(),
                            boundaries,
                        },
                        true,
                    );
                }
            }
        }

        let (out, boundaries) = self.encode_with_boundaries(prompt);
        (
            out,
            IncrementalTokenState {
                prompt_text: prompt.to_string(),
                boundaries,
            },
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_with_options_into(
        &self,
        text: &str,
        add_bos: bool,
        parse_special: bool,
        initial_is_first_text: bool,
        base_byte_offset: usize,
        out: &mut Vec<u32>,
        mut boundaries: Option<&mut Vec<TokenBoundary>>,
    ) {
        enum Segment<'a> {
            Special(u32),
            Text(&'a str),
        }

        let mut segments: Vec<(Segment<'_>, usize, usize)> = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0usize;
        let mut seg_start = 0usize;

        while i < bytes.len() {
            if let Some((match_len, tok_id)) =
                self.special_trie.longest_match(&bytes[i..], parse_special)
            {
                if seg_start < i {
                    segments.push((Segment::Text(&text[seg_start..i]), seg_start, i));
                }
                segments.push((Segment::Special(tok_id), i, i + match_len));
                i += match_len;
                seg_start = i;
                continue;
            }
            // Advance by one UTF-8 character boundary.
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
        }
        if seg_start < bytes.len() {
            segments.push((Segment::Text(&text[seg_start..]), seg_start, bytes.len()));
        }

        if add_bos {
            let already_has_bos = matches!(
                segments.first(),
                Some((Segment::Special(id), _, _)) if *id == self.bos_id
            );
            if !already_has_bos {
                out.push(self.bos_id);
            }
        }

        let is_gpt2 = self.is_gpt2();
        let is_gemma4_bpe =
            self.model_kind.eq_ignore_ascii_case("gemma4") && !self.bpe_merges.is_empty();
        let mut is_first_text = initial_is_first_text;
        for (seg, start, end) in segments {
            match seg {
                Segment::Special(id) => {
                    out.push(id);
                    if id != self.bos_id {
                        is_first_text = false;
                    }
                    if let Some(ref mut bvec) = boundaries {
                        bvec.push(TokenBoundary {
                            byte_start: base_byte_offset + start,
                            byte_end: base_byte_offset + end,
                            token_len: out.len(),
                            is_first_text_after: is_first_text,
                            token_id: id,
                        });
                    }
                }
                Segment::Text(fragment) => {
                    if is_gpt2 {
                        self.encode_gpt2_text(fragment, out);
                    } else if is_gemma4_bpe {
                        self.encode_gemma4_bpe_text(fragment, is_first_text, out);
                    } else {
                        self.encode_spm_text(fragment, is_first_text, out);
                    }
                    is_first_text = false;
                }
            }
        }
    }

    fn encode_gpt2_text(&self, fragment: &str, out: &mut Vec<u32>) {
        if fragment.is_empty() {
            return;
        }
        for chunk in pretokenize_gpt2(fragment, &self.pre_tokenizer) {
            self.encode_gpt2_chunk(chunk, out);
        }
    }

    fn encode_gpt2_chunk(&self, chunk: &str, out: &mut Vec<u32>) {
        let raw = chunk.as_bytes();
        if raw.is_empty() {
            return;
        }
        if raw.len() == 1 {
            let b = raw[0] as usize;
            out.push(
                self.gpt2_byte_tokens[b]
                    .or(self.byte_tokens[b])
                    .unwrap_or(self.unk_id),
            );
            return;
        }

        #[derive(Clone, Copy)]
        struct BpeSymbol {
            prev: isize,
            next: isize,
            id: u32,
            alive: bool,
            version: u32,
        }

        #[derive(Clone, Copy, Eq, PartialEq)]
        struct BpeCandidate {
            rank: u32,
            left: usize,
            right: usize,
            left_ver: u32,
            right_ver: u32,
            merged_id: u32,
        }

        impl PartialOrd for BpeCandidate {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl Ord for BpeCandidate {
            fn cmp(&self, other: &Self) -> Ordering {
                // Lower merge rank wins; ties broken by smaller left position.
                other
                    .rank
                    .cmp(&self.rank)
                    .then_with(|| other.left.cmp(&self.left))
            }
        }

        let n = raw.len();
        let mut symbols: Vec<BpeSymbol> = Vec::with_capacity(n);
        for (idx, &b) in raw.iter().enumerate() {
            let id = self.gpt2_byte_tokens[b as usize]
                .or(self.byte_tokens[b as usize])
                .unwrap_or(self.unk_id);
            symbols.push(BpeSymbol {
                prev: idx as isize - 1,
                next: if idx + 1 < n { idx as isize + 1 } else { -1 },
                id,
                alive: true,
                version: 0,
            });
        }

        let mut heap: BinaryHeap<BpeCandidate> = BinaryHeap::with_capacity(n);
        let try_push = |left: usize,
                        right: usize,
                        symbols: &[BpeSymbol],
                        heap: &mut BinaryHeap<BpeCandidate>| {
            let lsym = symbols[left];
            let rsym = symbols[right];
            if !lsym.alive || !rsym.alive {
                return;
            }
            if let Some(&(rank, merged_id)) = self.bpe_merges.get(&(lsym.id, rsym.id)) {
                heap.push(BpeCandidate {
                    rank,
                    left,
                    right,
                    left_ver: lsym.version,
                    right_ver: rsym.version,
                    merged_id,
                });
            }
        };

        for idx in 0..n - 1 {
            try_push(idx, idx + 1, &symbols, &mut heap);
        }

        while let Some(cand) = heap.pop() {
            let lsym = symbols[cand.left];
            let rsym = symbols[cand.right];
            if !lsym.alive
                || !rsym.alive
                || lsym.next != cand.right as isize
                || lsym.version != cand.left_ver
                || rsym.version != cand.right_ver
            {
                continue;
            }

            symbols[cand.left].id = cand.merged_id;
            symbols[cand.left].version = symbols[cand.left].version.wrapping_add(1);
            symbols[cand.right].alive = false;
            let after_right = rsym.next;
            symbols[cand.left].next = after_right;
            if after_right >= 0 {
                symbols[after_right as usize].prev = cand.left as isize;
            }

            let before_left = symbols[cand.left].prev;
            if before_left >= 0 {
                try_push(before_left as usize, cand.left, &symbols, &mut heap);
            }
            if after_right >= 0 {
                try_push(cand.left, after_right as usize, &symbols, &mut heap);
            }
        }

        let mut cur = 0isize;
        while cur >= 0 {
            let sym = symbols[cur as usize];
            if sym.alive {
                out.push(sym.id);
            }
            cur = sym.next;
        }
    }

    fn encode_gemma4_bpe_text(&self, fragment: &str, is_first_text: bool, out: &mut Vec<u32>) {
        if fragment.is_empty() {
            return;
        }
        let mut escaped = String::with_capacity(fragment.len() + 8);
        if self.add_space_prefix && is_first_text && !fragment.starts_with(SPIECE_UNDERLINE) {
            escaped.push(SPIECE_UNDERLINE);
        }
        for ch in fragment.chars() {
            if ch == ' ' {
                escaped.push(SPIECE_UNDERLINE);
            } else {
                escaped.push(ch);
            }
        }
        // Gemma 4 SPM-style BPE pre-tokenizer splits only on newline runs (`[^\n]+|[\n]+`).
        let bytes = escaped.as_bytes();
        let mut start = 0usize;
        while start < bytes.len() {
            let is_nl = bytes[start] == b'\n';
            let mut end = start + 1;
            while end < bytes.len() && (bytes[end] == b'\n') == is_nl {
                end += 1;
            }
            self.encode_gemma4_bpe_chunk(&escaped[start..end], out);
            start = end;
        }
    }

    fn encode_gemma4_bpe_chunk(&self, chunk: &str, out: &mut Vec<u32>) {
        if chunk.is_empty() {
            return;
        }

        #[derive(Clone, Copy)]
        struct BpeSymbol {
            prev: isize,
            next: isize,
            id: u32,
            alive: bool,
            version: u32,
        }

        #[derive(Clone, Copy, Eq, PartialEq)]
        struct BpeCandidate {
            rank: u32,
            left: usize,
            right: usize,
            left_ver: u32,
            right_ver: u32,
            merged_id: u32,
        }

        impl PartialOrd for BpeCandidate {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl Ord for BpeCandidate {
            fn cmp(&self, other: &Self) -> Ordering {
                other
                    .rank
                    .cmp(&self.rank)
                    .then_with(|| other.left.cmp(&self.left))
            }
        }

        let mut symbols: Vec<BpeSymbol> = Vec::with_capacity(chunk.len());
        let mut char_buf = [0u8; 4];
        for ch in chunk.chars() {
            let s = ch.encode_utf8(&mut char_buf);
            if let Some(&id) = self.token_to_id.get(s) {
                let idx = symbols.len() as isize;
                symbols.push(BpeSymbol {
                    prev: idx - 1,
                    next: idx + 1,
                    id,
                    alive: true,
                    version: 0,
                });
            } else {
                for &b in s.as_bytes() {
                    let id = self.byte_tokens[b as usize].unwrap_or(self.unk_id);
                    let idx = symbols.len() as isize;
                    symbols.push(BpeSymbol {
                        prev: idx - 1,
                        next: idx + 1,
                        id,
                        alive: true,
                        version: 0,
                    });
                }
            }
        }
        if symbols.is_empty() {
            return;
        }
        if let Some(last) = symbols.last_mut() {
            last.next = -1;
        }
        if symbols.len() == 1 {
            out.push(symbols[0].id);
            return;
        }

        let mut heap: BinaryHeap<BpeCandidate> = BinaryHeap::new();
        let try_push = |left: usize,
                        right: usize,
                        symbols: &[BpeSymbol],
                        heap: &mut BinaryHeap<BpeCandidate>| {
            let lsym = symbols[left];
            let rsym = symbols[right];
            if !lsym.alive || !rsym.alive {
                return;
            }
            if let Some(&(rank, merged_id)) = self.bpe_merges.get(&(lsym.id, rsym.id)) {
                heap.push(BpeCandidate {
                    rank,
                    left,
                    right,
                    left_ver: lsym.version,
                    right_ver: rsym.version,
                    merged_id,
                });
            }
        };

        for idx in 0..symbols.len() - 1 {
            try_push(idx, idx + 1, &symbols, &mut heap);
        }

        while let Some(cand) = heap.pop() {
            let lsym = symbols[cand.left];
            let rsym = symbols[cand.right];
            if !lsym.alive
                || !rsym.alive
                || lsym.next != cand.right as isize
                || lsym.version != cand.left_ver
                || rsym.version != cand.right_ver
            {
                continue;
            }

            symbols[cand.left].id = cand.merged_id;
            symbols[cand.left].version = symbols[cand.left].version.wrapping_add(1);
            symbols[cand.right].alive = false;
            let after_right = rsym.next;
            symbols[cand.left].next = after_right;
            if after_right >= 0 {
                symbols[after_right as usize].prev = cand.left as isize;
            }

            let before_left = symbols[cand.left].prev;
            if before_left >= 0 {
                try_push(before_left as usize, cand.left, &symbols, &mut heap);
            }
            if after_right >= 0 {
                try_push(cand.left, after_right as usize, &symbols, &mut heap);
            }
        }

        let mut cur = 0isize;
        while cur >= 0 {
            let sym = symbols[cur as usize];
            if sym.alive {
                out.push(sym.id);
            }
            cur = sym.next;
        }
    }

    fn encode_spm_text(&self, fragment: &str, is_first_text: bool, out: &mut Vec<u32>) {
        if fragment.is_empty() {
            return;
        }
        let mut escaped = String::with_capacity(fragment.len() + 8);
        if self.add_space_prefix && is_first_text && !fragment.starts_with(SPIECE_UNDERLINE) {
            escaped.push(SPIECE_UNDERLINE);
        }
        for ch in fragment.chars() {
            if ch == ' ' {
                escaped.push(SPIECE_UNDERLINE);
            } else {
                escaped.push(ch);
            }
        }
        self.encode_spm_escaped(&escaped, out);
    }

    fn encode_spm_escaped(&self, text: &str, out: &mut Vec<u32>) {
        #[derive(Clone, Copy)]
        struct Symbol {
            prev: isize,
            next: isize,
            start: usize,
            len: usize,
        }

        #[derive(Clone, Copy)]
        struct Bigram {
            score: f32,
            left: usize,
            right: usize,
            size: usize,
        }

        impl PartialEq for Bigram {
            fn eq(&self, other: &Self) -> bool {
                self.left == other.left
                    && self.right == other.right
                    && self.size == other.size
                    && self.score.to_bits() == other.score.to_bits()
            }
        }

        impl Eq for Bigram {}

        impl PartialOrd for Bigram {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        impl Ord for Bigram {
            fn cmp(&self, other: &Self) -> Ordering {
                // Higher score wins; ties broken by smaller left position.
                self.score
                    .total_cmp(&other.score)
                    .then_with(|| other.left.cmp(&self.left))
            }
        }

        let mut symbols: Vec<Symbol> = Vec::with_capacity(text.len());
        let mut offset = 0usize;
        for ch in text.chars() {
            let len = ch.len_utf8();
            let idx = symbols.len() as isize;
            symbols.push(Symbol {
                prev: idx - 1,
                next: idx + 1,
                start: offset,
                len,
            });
            offset += len;
        }
        if symbols.is_empty() {
            return;
        }
        if let Some(last) = symbols.last_mut() {
            last.next = -1;
        }

        let mut heap: BinaryHeap<Bigram> = BinaryHeap::new();
        let try_push_bigram =
            |left: usize, right: usize, symbols: &[Symbol], heap: &mut BinaryHeap<Bigram>| {
                let lsym = symbols[left];
                let rsym = symbols[right];
                if lsym.len == 0 || rsym.len == 0 {
                    return;
                }
                let merged_len = lsym.len + rsym.len;
                let candidate = &text[lsym.start..lsym.start + merged_len];
                if let Some(&id) = self.token_to_id.get(candidate) {
                    let score = self.scores[id as usize];
                    heap.push(Bigram {
                        score,
                        left,
                        right,
                        size: merged_len,
                    });
                }
            };

        for idx in 0..symbols.len().saturating_sub(1) {
            try_push_bigram(idx, idx + 1, &symbols, &mut heap);
        }

        while let Some(bigram) = heap.pop() {
            let lsym = symbols[bigram.left];
            let rsym = symbols[bigram.right];
            if lsym.len == 0
                || rsym.len == 0
                || lsym.next != bigram.right as isize
                || lsym.len + rsym.len != bigram.size
            {
                continue;
            }

            symbols[bigram.left].len += rsym.len;
            symbols[bigram.right].len = 0;
            let after_right = rsym.next;
            symbols[bigram.left].next = after_right;
            if after_right >= 0 {
                symbols[after_right as usize].prev = bigram.left as isize;
            }

            let before_left = symbols[bigram.left].prev;
            if before_left >= 0 {
                try_push_bigram(before_left as usize, bigram.left, &symbols, &mut heap);
            }
            if after_right >= 0 {
                try_push_bigram(bigram.left, after_right as usize, &symbols, &mut heap);
            }
        }

        let mut cur = 0isize;
        while cur >= 0 {
            let sym = symbols[cur as usize];
            if sym.len > 0 {
                let piece = &text[sym.start..sym.start + sym.len];
                if let Some(&id) = self.token_to_id.get(piece) {
                    out.push(id);
                } else {
                    for &b in piece.as_bytes() {
                        out.push(self.byte_tokens[b as usize].unwrap_or(self.unk_id));
                    }
                }
            }
            cur = sym.next;
        }
    }

    /// Append the decoded raw UTF-8 bytes of a single token `id` into `bytes`.
    ///
    /// Used by both [`Self::decode`] and incremental streaming generation so
    /// multi-byte UTF-8 characters split across adjacent tokens assemble cleanly.
    pub fn decode_token_bytes(&self, id: u32, include_special: bool, bytes: &mut Vec<u8>) {
        let idx = id as usize;
        if idx >= self.tokens.len() {
            return;
        }
        let ttype = self.token_types[idx];
        let piece = &self.tokens[idx];

        if ttype == TOKEN_TYPE_CONTROL {
            if include_special {
                bytes.extend_from_slice(piece.as_bytes());
            }
            return;
        }

        if self.is_gpt2() {
            if ttype == TOKEN_TYPE_USER_DEFINED {
                bytes.extend_from_slice(piece.as_bytes());
                return;
            }
            for ch in piece.chars() {
                if let Some(b) = gpt2_unicode_to_byte(ch) {
                    bytes.push(b);
                } else {
                    let mut buf = [0u8; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
            return;
        }

        if ttype == TOKEN_TYPE_BYTE {
            if let Some(b) = parse_byte_token(piece) {
                bytes.push(b);
                return;
            }
        }

        if piece.contains(SPIECE_UNDERLINE) {
            for ch in piece.chars() {
                if ch == SPIECE_UNDERLINE {
                    bytes.push(b' ');
                } else {
                    let mut buf = [0u8; 4];
                    bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
        } else {
            bytes.extend_from_slice(piece.as_bytes());
        }
    }

    /// Losslessly decode `ids` back to UTF-8 text:
    /// - SentencePiece mode (`"llama"`): maps `▁` (`\u{2581}`) to `' '` and
    ///   `<0xXX>` byte tokens to raw UTF-8 bytes.
    /// - GPT-2 BPE mode (`"gpt2"`): maps GPT-2 byte-level Unicode characters
    ///   (`'Ġ'` -> `' '`, `'Ċ'` -> `'\n'`, etc.) back to exact raw UTF-8 bytes.
    ///
    /// Control tokens (`token_type == 3`, e.g. `<bos>`, `<eos>`, `<|im_start|>`,
    /// `<|im_end|>`) are preserved when `include_special` is `true` and stripped
    /// when `false`. User-defined tokens (`token_type == 4`) are always emitted.
    pub fn decode(&self, ids: &[u32], include_special: bool) -> String {
        let mut bytes: Vec<u8> = Vec::with_capacity(ids.len() * 4);
        for &id in ids {
            self.decode_token_bytes(id, include_special, &mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Deterministic 64-bit SplitMix64 PRNG (zero external dependencies, bit-identical
/// across platforms).
#[derive(Debug, Clone)]
pub(crate) struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub(crate) fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9e37_79b9_7f4a_7c15),
        }
    }

    #[inline]
    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform float in `[0.0, 1.0)`.
    #[inline]
    pub(crate) fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / ((1u64 << 24) as f32))
    }
}

/// Reusable scratch buffer for allocation-free logit sampling (`top_k` / `top_p` / softmax).
///
/// Uses `u32` token indices (`8` bytes per entry) to halve the one-time footprint
/// (~2.0 MiB for a 262k vocab) and reserves lazily on the first non-greedy call so
/// `temperature <= 0.0` incurs zero heap allocation.
#[derive(Debug, Default)]
pub(crate) struct SamplingScratch {
    pub(crate) candidates: Vec<(u32, f32)>,
}

impl SamplingScratch {
    pub(crate) fn new() -> Self {
        Self {
            candidates: Vec::new(),
        }
    }
}

/// Vectorized exact greedy `argmax` over finite `logits`, preserving strict
/// first-max tie-breaking (`val > best_val`), ignoring non-finite (`NaN` / `±inf`)
/// entries, and returning [`NON_FINITE_LOGITS_HALT_ID`] when no finite logit
/// exists (`ME-4` / `P2-3`).
#[inline]
pub(crate) fn greedy_argmax_f32(logits: &[f32]) -> u32 {
    #[cfg(target_arch = "aarch64")]
    if logits.len() >= 16 && std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON detected above; slice bounds checked inside helper.
        return unsafe { greedy_argmax_f32_neon(logits) };
    }
    let mut best_id: Option<usize> = None;
    let mut best_val = f32::NEG_INFINITY;
    for (idx, &val) in logits.iter().enumerate() {
        if val.is_finite() && val > best_val {
            best_val = val;
            best_id = Some(idx);
        }
    }
    best_id.map_or(NON_FINITE_LOGITS_HALT_ID, |id| id as u32)
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn greedy_argmax_f32_neon(logits: &[f32]) -> u32 {
    use std::arch::aarch64::*;
    let mut best_id: Option<usize> = None;
    let mut best_val = f32::NEG_INFINITY;
    let ptr = logits.as_ptr();
    let len = logits.len();
    let mut i = 0usize;
    // Scan 16 floats per step using `vmaxnmq_f32` (ignores NaNs); only descend
    // into scalar finite first-max update on blocks whose max exceeds `best_val`.
    while i + 16 <= len {
        let v0 = vld1q_f32(ptr.add(i));
        let v1 = vld1q_f32(ptr.add(i + 4));
        let v2 = vld1q_f32(ptr.add(i + 8));
        let v3 = vld1q_f32(ptr.add(i + 12));
        let m01 = vmaxnmq_f32(v0, v1);
        let m23 = vmaxnmq_f32(v2, v3);
        let chunk_max = vmaxnmvq_f32(vmaxnmq_f32(m01, m23));
        if chunk_max > best_val {
            for k in 0..16 {
                let val = *ptr.add(i + k);
                if val.is_finite() && val > best_val {
                    best_val = val;
                    best_id = Some(i + k);
                }
            }
        }
        i += 16;
    }
    while i < len {
        let val = *ptr.add(i);
        if val.is_finite() && val > best_val {
            best_val = val;
            best_id = Some(i);
        }
        i += 1;
    }
    best_id.map_or(NON_FINITE_LOGITS_HALT_ID, |id| id as u32)
}

/// Deterministic out-of-vocabulary numerical-fault halt sentinel returned by
/// [`greedy_argmax_f32`] and [`sample_logits_with_scratch`] when every logit in
/// `logits` is non-finite (`NaN` / `±inf`).
///
/// Reserved strictly for numerical-fault detection via [`is_non_finite_logits_halt`]
/// (never recognized as EOG by [`GgufTokenizer::is_eog`]) so production decode
/// loops fail closed with a typed inference error instead of emitting token ID `0`
/// or returning a misleading successful empty completion (`ME-4` / `P1.1`).
pub(crate) const NON_FINITE_LOGITS_HALT_ID: u32 = u32::MAX;

/// Return `true` when `token_id` is the `NON_FINITE_LOGITS_HALT_ID` numerical-fault
/// sentinel produced by all-non-finite (`NaN` / `±inf`) logits.
#[inline]
pub const fn is_non_finite_logits_halt(token_id: u32) -> bool {
    token_id == NON_FINITE_LOGITS_HALT_ID
}

/// Construct a typed numerical inference fault `anyhow::Error` preserving
/// [`NonFiniteLogitsError`] for structured downcasting across decoders and HTTP/SSE
/// handlers (`AGENTS.md` Rule 3).
#[inline]
pub(crate) fn non_finite_logits_fault(decode_step: usize, vocab_size: usize) -> anyhow::Error {
    anyhow::Error::new(NonFiniteLogitsError { vocab_size }).context(format!(
        "numerical inference fault: non-finite logits (NaN/Inf) encountered at decode step {decode_step}"
    ))
}

/// Typed error returned by [`try_sample_logits_with_scratch`] when every logit
/// passed to the stochastic sampler is non-finite (`NaN` / `-inf` / `+inf`) or
/// empty (`ME-4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("all {vocab_size} logits passed to stochastic sampler are non-finite (NaN / ±inf)")]
pub(crate) struct NonFiniteLogitsError {
    pub vocab_size: usize,
}

/// Fallible stochastic sampler returning [`NonFiniteLogitsError`] instead of
/// silently emitting token ID `0` when all logits are non-finite (`ME-4`).
pub(crate) fn try_sample_logits_with_scratch(
    logits: &[f32],
    temperature: f32,
    top_k: usize,
    top_p: f32,
    rng: &mut SplitMix64,
    scratch: &mut SamplingScratch,
) -> std::result::Result<u32, NonFiniteLogitsError> {
    if !logits.iter().any(|v| v.is_finite()) {
        return Err(NonFiniteLogitsError {
            vocab_size: logits.len(),
        });
    }
    if temperature <= 0.0 || !temperature.is_finite() {
        return Ok(greedy_argmax_f32(logits));
    }

    debug_assert!(logits.len() <= u32::MAX as usize);
    let inv_temp = 1.0 / temperature;
    let candidates = &mut scratch.candidates;
    candidates.clear();
    if candidates.capacity() < logits.len() {
        candidates.reserve_exact(logits.len() - candidates.capacity());
    }

    // Large-vocabulary probability-mass fast path (e.g. Gemma 3's 262,144-token
    // vocab): find the max finite raw logit in one linear scan, then only
    // materialize tokens within 16.6 temperature-scaled nats of the peak
    // (`exp(-16.6) < 6.2e-8`, below f32 probability epsilon). Eliminates ~99.9%
    // of buffer writes and Quickselect work while preserving exact top-k/top-p
    // distribution when enough probability mass survives.
    let mut populated_via_prob_filter = false;
    if logits.len() >= 4096 && top_k > 0 && top_k <= 256 {
        let mut max_raw = f32::NEG_INFINITY;
        for &v in logits {
            if v.is_finite() && v > max_raw {
                max_raw = v;
            }
        }
        if max_raw.is_finite() {
            let raw_floor = max_raw - 16.6 * temperature;
            for (i, &v) in logits.iter().enumerate() {
                if v.is_finite() && v >= raw_floor {
                    candidates.push((i as u32, v * inv_temp));
                }
            }
            if candidates.len() >= top_k || (top_p < 0.999_999 && !candidates.is_empty()) {
                populated_via_prob_filter = true;
            } else {
                candidates.clear();
            }
        }
    }
    if !populated_via_prob_filter {
        for (i, &v) in logits.iter().enumerate() {
            if v.is_finite() {
                candidates.push((i as u32, v * inv_temp));
            }
        }
    }
    if candidates.is_empty() {
        return Err(NonFiniteLogitsError {
            vocab_size: logits.len(),
        });
    }

    let k = if top_k > 0 && top_k < candidates.len() {
        top_k
    } else {
        candidates.len()
    };
    if k < candidates.len() {
        candidates.select_nth_unstable_by(k - 1, |a, b| b.1.total_cmp(&a.1));
        candidates.truncate(k);
    }
    candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));

    let max_l = candidates[0].1;
    let mut prob_sum = 0.0f32;
    for (_, score) in candidates.iter_mut() {
        let p = (*score - max_l).exp();
        *score = p;
        prob_sum += p;
    }
    if prob_sum <= 0.0 || !prob_sum.is_finite() {
        return Ok(candidates[0].0);
    }

    let inv_sum = 1.0 / prob_sum;
    for (_, p) in candidates.iter_mut() {
        *p *= inv_sum;
    }

    let clamped_p = top_p.clamp(1e-6, 1.0);
    if clamped_p < 1.0 {
        let mut cum = 0.0f32;
        let mut keep = 1usize;
        for (idx, &(_, p)) in candidates.iter().enumerate() {
            cum += p;
            keep = idx + 1;
            if cum >= clamped_p {
                break;
            }
        }
        candidates.truncate(keep);
        let renorm: f32 = candidates.iter().map(|&(_, p)| p).sum();
        if renorm > 0.0 {
            let inv_r = 1.0 / renorm;
            for (_, p) in candidates.iter_mut() {
                *p *= inv_r;
            }
        }
    }

    let u = rng.next_f32();
    let mut cdf = 0.0f32;
    for &(id, p) in candidates.iter() {
        cdf += p;
        if u < cdf {
            return Ok(id);
        }
    }
    Ok(candidates
        .last()
        .map_or(NON_FINITE_LOGITS_HALT_ID, |&(id, _)| id))
}

/// Sample a token ID from `logits` using `scratch` without per-token heap allocations,
/// preserving exact parity with `select_nth_unstable_by` + `sort_unstable_by` + softmax
/// + nucleus `top_p` + [`SplitMix64::next_f32`].
///
/// When every logit is non-finite (`NaN` / `-inf` / `+inf`), logs a warning and
/// returns [`NON_FINITE_LOGITS_HALT_ID`] (detected via [`is_non_finite_logits_halt`]
/// and surfaced as [`non_finite_logits_fault`] by every production decoder) rather
/// than silently emitting token ID `0` (`ME-4` / `P1.1`).
pub(crate) fn sample_logits_with_scratch(
    logits: &[f32],
    temperature: f32,
    top_k: usize,
    top_p: f32,
    rng: &mut SplitMix64,
    scratch: &mut SamplingScratch,
) -> u32 {
    if !logits.iter().any(|v| v.is_finite()) {
        tracing::warn!(
            vocab_size = logits.len(),
            temperature,
            "sampler received all-non-finite logits; returning numerical-fault halt sentinel instead of token 0"
        );
        return NON_FINITE_LOGITS_HALT_ID;
    }
    if temperature <= 0.0 || !temperature.is_finite() {
        return greedy_argmax_f32(logits);
    }
    match try_sample_logits_with_scratch(logits, temperature, top_k, top_p, rng, scratch) {
        Ok(tok) => tok,
        Err(err) => {
            tracing::warn!(
                vocab_size = err.vocab_size,
                "stochastic sampler received all-non-finite logits; returning numerical-fault halt sentinel instead of token 0"
            );
            NON_FINITE_LOGITS_HALT_ID
        }
    }
}

/// Default maximum sequence position cached in [`RopeTableCache`] (~65K positions).
pub(crate) const DEFAULT_ROPE_CACHE_MAX_POS: usize = 65_536;

/// Lazy, bounded CPU RoPE `(cos, sin)` lookup cache avoiding redundant per-token
/// and per-layer `f64::sin_cos()` calls while falling back cleanly for `pos >= cap`.
#[derive(Debug, Clone)]
pub(crate) struct RopeTableCache {
    half_rope: usize,
    max_cached_positions: usize,
    slot_count: usize,
    cos: Vec<f32>,
    sin: Vec<f32>,
    populated: Vec<u64>,
}

impl RopeTableCache {
    pub(crate) fn new(half_rope: usize, max_cached_positions: usize) -> Self {
        Self {
            half_rope,
            max_cached_positions,
            slot_count: 0,
            cos: Vec::new(),
            sin: Vec::new(),
            populated: Vec::new(),
        }
    }

    /// Ensure `pos` is cached using custom `(pos, cos_out, sin_out)` filler, returning
    /// `false` if `pos >= max_cached_positions` or `half_rope == 0` (caller falls back).
    #[inline]
    pub(crate) fn ensure_pos_with<F>(&mut self, pos: usize, mut fill: F) -> bool
    where
        F: FnMut(usize, &mut [f32], &mut [f32]),
    {
        if self.half_rope == 0 || pos >= self.max_cached_positions {
            return false;
        }
        if pos >= self.slot_count {
            let new_slots = (pos + 1).next_power_of_two().min(self.max_cached_positions);
            self.cos.resize(new_slots * self.half_rope, 0.0);
            self.sin.resize(new_slots * self.half_rope, 0.0);
            self.populated.resize(new_slots.div_ceil(64), 0);
            self.slot_count = new_slots;
        }
        let word = pos >> 6;
        let bit = 1u64 << (pos & 63);
        if (self.populated[word] & bit) == 0 {
            let off = pos * self.half_rope;
            fill(
                pos,
                &mut self.cos[off..off + self.half_rope],
                &mut self.sin[off..off + self.half_rope],
            );
            self.populated[word] |= bit;
        }
        true
    }

    /// Ensure `pos` is cached using standard `((pos as f64) * inv_freq[i]).sin_cos()`.
    #[inline]
    pub(crate) fn ensure_pos_standard(&mut self, pos: usize, inv_freq: &[f64]) -> bool {
        debug_assert_eq!(inv_freq.len(), self.half_rope);
        self.ensure_pos_with(pos, |p, cos_out, sin_out| {
            let pos_f = p as f64;
            for (i, &inv_f) in inv_freq.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                cos_out[i] = c as f32;
                sin_out[i] = s as f32;
            }
        })
    }

    /// Fetch cached `(cos, sin)` slices for `pos` if already populated.
    #[inline]
    pub(crate) fn get(&self, pos: usize) -> Option<(&[f32], &[f32])> {
        if self.half_rope == 0 || pos >= self.slot_count {
            return None;
        }
        if (self.populated[pos >> 6] & (1u64 << (pos & 63))) == 0 {
            return None;
        }
        let off = pos * self.half_rope;
        Some((
            &self.cos[off..off + self.half_rope],
            &self.sin[off..off + self.half_rope],
        ))
    }
}

/// Parse a SentencePiece byte-fallback token string of the exact form `<0xXX>`.
#[inline]
pub fn parse_byte_token(piece: &str) -> Option<u8> {
    let b = piece.as_bytes();
    if b.len() != 6 || &b[0..3] != b"<0x" || b[5] != b'>' {
        return None;
    }
    let hi = hex_nibble(b[3])?;
    let lo = hex_nibble(b[4])?;
    Some((hi << 4) | lo)
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_synthetic_gpt2_tokenizer(pre: &str) -> GgufTokenizer {
        let table = gpt2_bytes_to_unicode();
        let mut tokens: Vec<String> = Vec::new();
        let mut token_types: Vec<i32> = Vec::new();

        // 0..256: all 256 byte-level GPT-2 Unicode tokens.
        for &ch in table.iter() {
            tokens.push(ch.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }

        // Merged vocabulary tokens (256..).
        let merged_vocab = [
            "us",
            "er",
            "user",
            "Wh",
            "at",
            "What",
            "Ġi",
            "Ġis",
            "as",
            "si",
            "st",
            "an",
            "assi",
            "stan",
            "stant",
            "assistant",
            "Ġ*",
            "12",
            "123",
            "45",
            "456",
            "Ġw",
            "or",
            "ld",
            "Ġwor",
            "Ġworld",
            "'t",
            "Do",
            "Don",
            // UTF-8 multi-byte sequence for 🚀 (0xF0, 0x9F, 0x9A, 0x80) split in two merges:
            // 0xF0='ð', 0x9F='Ł', 0x9A='ļ', 0x80='Ģ'
            "\u{00F0}\u{0141}",
            "\u{013C}\u{0122}",
            "\u{00F0}\u{0141}\u{013C}\u{0122}",
        ];
        for tok in merged_vocab {
            tokens.push(tok.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }

        // Control and user-defined special tokens.
        let specials = [
            ("<|startoftext|>", TOKEN_TYPE_CONTROL),
            ("<|endoftext|>", TOKEN_TYPE_CONTROL),
            ("<|im_start|>", TOKEN_TYPE_CONTROL),
            ("<|im_end|>", TOKEN_TYPE_CONTROL),
            ("<|message_model|>", TOKEN_TYPE_CONTROL),
            ("<|content_invoke_tool_json|>", TOKEN_TYPE_CONTROL),
            ("<think>", TOKEN_TYPE_USER_DEFINED),
            ("</think>", TOKEN_TYPE_USER_DEFINED),
        ];
        let special_base = tokens.len() as u32;
        for (tok, ttype) in specials {
            tokens.push(tok.to_string());
            token_types.push(ttype);
        }

        let merges: Vec<String> = [
            "u s",
            "e r",
            "us er",
            "W h",
            "a t",
            "Wh at",
            "Ġ i",
            "Ġi s",
            "a s",
            "s i",
            "s t",
            "a n",
            "as si",
            "st an",
            "stan t",
            "assi stant",
            "Ġ *",
            "1 2",
            "12 3",
            "4 5",
            "45 6",
            "Ġ w",
            "o r",
            "l d",
            "Ġw or",
            "Ġwor ld",
            "' t",
            "D o",
            "Do n",
            "\u{00F0} \u{0141}",
            "\u{013C} \u{0122}",
            "\u{00F0}\u{0141} \u{013C}\u{0122}",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let bos_id = special_base; // <|startoftext|>
        let eos_id = special_base + 3; // <|im_end|>
        let eot_id = Some(special_base + 1); // <|endoftext|>

        GgufTokenizer::from_gpt2_parts(
            tokens,
            token_types,
            &merges,
            pre,
            bos_id,
            eos_id,
            eot_id,
            false,
        )
        .expect("construct synthetic GPT-2 BPE tokenizer")
    }

    #[test]
    fn gpt2_byte_unicode_table_is_exact_bijection() {
        let fwd = gpt2_bytes_to_unicode();
        assert_eq!(fwd[b' ' as usize], 'Ġ');
        assert_eq!(fwd[b'\n' as usize], 'Ċ');
        assert_eq!(fwd[b'\t' as usize], 'ĉ');
        assert_eq!(fwd[b'\r' as usize], 'č');
        assert_eq!(fwd[b'!' as usize], '!');
        assert_eq!(fwd[b'~' as usize], '~');
        assert_eq!(fwd[0x00], '\u{0100}');
        assert_eq!(fwd[0xAD], '\u{0143}');

        let mut seen = [false; 256];
        for (b, &ch) in fwd.iter().enumerate() {
            let back = gpt2_unicode_to_byte(ch).expect("every mapped char must invert");
            assert_eq!(back as usize, b, "round-trip failed for byte {b:#04x}");
            assert!(!seen[back as usize], "duplicate inverse mapping for {b}");
            seen[back as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
        assert_eq!(gpt2_unicode_to_byte('🚀'), None);
    }

    #[test]
    fn gpt2_bpe_roundtrip_special_tokens_and_eog_detection() {
        let tok = build_synthetic_gpt2_tokenizer("lfm2");
        assert_eq!(tok.model_kind(), "gpt2");
        assert_eq!(tok.pre_tokenizer(), "lfm2");
        assert!(tok.is_gpt2());

        let im_start_id = tok.tokens.iter().position(|t| t == "<|im_start|>").unwrap() as u32;
        let im_end_id = tok.tokens.iter().position(|t| t == "<|im_end|>").unwrap() as u32;
        let eot_id = tok
            .tokens
            .iter()
            .position(|t| t == "<|endoftext|>")
            .unwrap() as u32;
        let msg_model_id = tok
            .tokens
            .iter()
            .position(|t| t == "<|message_model|>")
            .unwrap() as u32;
        let invoke_tool_id = tok
            .tokens
            .iter()
            .position(|t| t == "<|content_invoke_tool_json|>")
            .unwrap() as u32;
        let think_id = tok.tokens.iter().position(|t| t == "<think>").unwrap() as u32;

        // EOG detection includes eos_id, eot_id, <|im_end|>, and <|endoftext|>.
        assert!(tok.is_eog(im_end_id));
        assert!(tok.is_eog(eot_id));
        assert!(!tok.is_eog(im_start_id));
        assert!(!tok.is_eog(msg_model_id));

        // Multi-turn ChatML + emoji + contraction + numbers + Inkling control tokens.
        let prompt = "<|im_start|>user\nWhat is 6 * 7? Don't 123456 🚀<|im_end|>\n<|im_start|>assistant\n<think>world</think><|message_model|><|content_invoke_tool_json|>";
        let ids = tok.encode(prompt);

        assert_eq!(ids[0], im_start_id, "<|im_start|> must tokenize atomically");
        assert!(
            ids.contains(&im_end_id),
            "<|im_end|> must tokenize atomically"
        );
        assert!(
            ids.contains(&msg_model_id),
            "<|message_model|> must tokenize atomically"
        );
        assert!(
            ids.contains(&invoke_tool_id),
            "<|content_invoke_tool_json|> must tokenize atomically"
        );
        assert!(ids.contains(&think_id), "<think> must tokenize atomically");

        // Verify exact BPE merges fired ("What", "Ġis", "Ġ*", "assistant", "Don", "'t", "123", "456", "🚀").
        let decoded_pieces: Vec<&str> = ids
            .iter()
            .map(|&id| tok.tokens[id as usize].as_str())
            .collect();
        assert!(decoded_pieces.contains(&"What"));
        assert!(decoded_pieces.contains(&"Ġis"));
        assert!(decoded_pieces.contains(&"Ġ*"));
        assert!(decoded_pieces.contains(&"assistant"));
        assert!(decoded_pieces.contains(&"Don"));
        assert!(decoded_pieces.contains(&"'t"));
        assert!(decoded_pieces.contains(&"123"));
        assert!(decoded_pieces.contains(&"456"));
        assert!(decoded_pieces.contains(&"\u{00F0}\u{0141}\u{013C}\u{0122}"));

        // Lossless decode with special tokens preserved vs control tokens stripped.
        assert_eq!(tok.decode(&ids, true), prompt);
        assert_eq!(
            tok.decode(&ids, false),
            "user\nWhat is 6 * 7? Don't 123456 🚀\nassistant\n<think>world</think>"
        );

        // Qwen3.5 preset splits digits individually (1, 2, 3, 4, 5, 6), never merging "123".
        let qwen_tok = build_synthetic_gpt2_tokenizer("qwen35");
        let qwen_ids = qwen_tok.encode("123456");
        assert_eq!(qwen_ids.len(), 6);
        assert_eq!(qwen_tok.decode(&qwen_ids, false), "123456");
    }

    #[test]
    fn gpt2_bpe_rank_order_and_tie_breaking() {
        let table = gpt2_bytes_to_unicode();
        let mut tokens: Vec<String> = table.iter().map(|c| c.to_string()).collect();
        let mut token_types = vec![TOKEN_TYPE_NORMAL; tokens.len()];
        tokens.push("aa".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
        tokens.push("aaa".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
        tokens.push("aaaa".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);

        // Lower rank ("a a" = 0) merges leftmost pairs first -> "aaaa" -> ("aa", "aa") -> "aaaa" (rank 1),
        // even though ("aa", "a") exists at worse rank 2.
        let merges = vec!["a a".to_string(), "aa aa".to_string(), "aa a".to_string()];
        let tok =
            GgufTokenizer::from_gpt2_parts(tokens, token_types, &merges, "lfm2", 0, 0, None, false)
                .unwrap();

        let ids4 = tok.encode("aaaa");
        assert_eq!(ids4.len(), 1);
        assert_eq!(tok.tokens[ids4[0] as usize], "aaaa");

        let ids3 = tok.encode("aaa");
        assert_eq!(ids3.len(), 1);
        assert_eq!(tok.tokens[ids3[0] as usize], "aaa");
        assert_eq!(tok.decode(&ids3, false), "aaa");
    }

    fn build_minimal_gguf_bytes(tensor_name: &str, f32_values: &[f32]) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&GGUF_MAGIC);
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&1u64.to_le_bytes()); // tensor_count = 1
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count = 1

        // KV: general.architecture = "gemma3"
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING
        let val = b"gemma3";
        buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
        buf.extend_from_slice(val);

        // Tensor header: 1D F32 tensor at offset 0.
        buf.extend_from_slice(&(tensor_name.len() as u64).to_le_bytes());
        buf.extend_from_slice(tensor_name.as_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes()); // n_dims = 1
        buf.extend_from_slice(&(f32_values.len() as u64).to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // GGML_TYPE_F32
        buf.extend_from_slice(&0u64.to_le_bytes()); // offset = 0

        // Align to 32 bytes.
        let rem = buf.len() % 32;
        if rem != 0 {
            buf.resize(buf.len() + (32 - rem), 0);
        }
        for &v in f32_values {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf
    }

    #[test]
    fn open_file_uses_zero_copy_mmap_on_unix_and_windows() {
        let values = [1.25f32, -2.5, 3.75, 42.0];
        let bytes = build_minimal_gguf_bytes("test.weight", &values);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("minimal.gguf");
        std::fs::write(&path, &bytes).unwrap();

        let model = GgufModelFile::open(&path).unwrap();
        #[cfg(any(unix, windows))]
        assert!(
            model.is_mmap(),
            "expected zero-copy OS memory mapping on Unix and Windows"
        );
        assert_eq!(model.version(), 3);
        assert_eq!(model.kv_str("general.architecture"), Some("gemma3"));
        let (info, raw) = model.tensor_bytes("test.weight").unwrap();
        assert_eq!(info.dims, vec![values.len() as u64]);
        let decoded: Vec<f32> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect();
        assert_eq!(decoded, values);
    }

    #[test]
    fn corrupted_and_truncated_gguf_inputs_fail_cleanly_without_panic() {
        // Empty, bad magic, truncated header, absurd counts, truncated tensor payload.
        assert!(GgufModelFile::from_bytes(Vec::new()).is_err());
        assert!(GgufModelFile::from_bytes(b"NOPE1234567890123456".to_vec()).is_err());

        let valid = build_minimal_gguf_bytes("w", &[1.0, 2.0, 3.0, 4.0]);
        for cut in [4usize, 12, 24, valid.len() - 4] {
            assert!(
                GgufModelFile::from_bytes(valid[..cut].to_vec()).is_err(),
                "truncated GGUF at byte {cut} should error cleanly"
            );
        }

        // Absurd KV count must be rejected by MAX_KV_COUNT guard.
        let mut bad_kv = Vec::new();
        bad_kv.extend_from_slice(&GGUF_MAGIC);
        bad_kv.extend_from_slice(&3u32.to_le_bytes());
        bad_kv.extend_from_slice(&0u64.to_le_bytes());
        bad_kv.extend_from_slice(&u64::MAX.to_le_bytes());
        assert!(GgufModelFile::from_bytes(bad_kv).is_err());
    }

    fn reference_sample_logits(
        logits: &[f32],
        temperature: f32,
        top_k: usize,
        top_p: f32,
        rng: &mut SplitMix64,
    ) -> u32 {
        if !logits.iter().any(|v| v.is_finite()) {
            return NON_FINITE_LOGITS_HALT_ID;
        }
        if temperature <= 0.0 || !temperature.is_finite() {
            let mut best_id: Option<usize> = None;
            let mut best_val = f32::NEG_INFINITY;
            for (idx, &val) in logits.iter().enumerate() {
                if val.is_finite() && val > best_val {
                    best_val = val;
                    best_id = Some(idx);
                }
            }
            return best_id.map_or(NON_FINITE_LOGITS_HALT_ID, |id| id as u32);
        }
        let inv_temp = 1.0 / temperature;
        let mut candidates: Vec<(usize, f32)> = logits
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| {
                if v.is_finite() {
                    Some((i, v * inv_temp))
                } else {
                    None
                }
            })
            .collect();
        if candidates.is_empty() {
            return 0;
        }
        let k = if top_k > 0 && top_k < candidates.len() {
            top_k
        } else {
            candidates.len()
        };
        if k < candidates.len() {
            candidates.select_nth_unstable_by(k - 1, |a, b| b.1.total_cmp(&a.1));
            candidates.truncate(k);
        }
        candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let max_l = candidates[0].1;
        let mut prob_sum = 0.0f32;
        for (_, score) in &mut candidates {
            let p = (*score - max_l).exp();
            *score = p;
            prob_sum += p;
        }
        if prob_sum <= 0.0 || !prob_sum.is_finite() {
            return candidates[0].0 as u32;
        }
        let inv_sum = 1.0 / prob_sum;
        for (_, p) in &mut candidates {
            *p *= inv_sum;
        }
        let clamped_p = top_p.clamp(1e-6, 1.0);
        if clamped_p < 1.0 {
            let mut cum = 0.0f32;
            let mut keep = 1usize;
            for (idx, &(_, p)) in candidates.iter().enumerate() {
                cum += p;
                keep = idx + 1;
                if cum >= clamped_p {
                    break;
                }
            }
            candidates.truncate(keep);
            let renorm: f32 = candidates.iter().map(|&(_, p)| p).sum();
            if renorm > 0.0 {
                let inv_r = 1.0 / renorm;
                for (_, p) in &mut candidates {
                    *p *= inv_r;
                }
            }
        }
        let u = rng.next_f32();
        let mut cdf = 0.0f32;
        for &(id, p) in &candidates {
            cdf += p;
            if u < cdf {
                return id as u32;
            }
        }
        candidates[candidates.len() - 1].0 as u32
    }

    #[test]
    fn sample_logits_with_scratch_matches_reference_and_never_reallocates() {
        // Test tied logits at top_k boundary, NaN/Inf entries, and multiple seeds/params.
        let mut logits = vec![-1.5f32; 512];
        logits[10] = 2.0;
        logits[20] = 2.0;
        logits[30] = 2.0;
        logits[40] = 2.0;
        logits[50] = 2.0;
        logits[60] = f32::NAN;
        logits[70] = f32::INFINITY;
        logits[80] = f32::NEG_INFINITY;
        logits[100] = 3.25;
        logits[250] = 1.75;

        let mut scratch = SamplingScratch::new();
        for &(temp, top_k, top_p) in &[
            (0.0, 40, 0.95),
            (0.7, 3, 0.95),
            (0.7, 40, 0.5),
            (1.3, 0, 1.0),
            (0.1, 1, 0.9),
        ] {
            for seed in [0u64, 1, 42, 1337, 999_999] {
                let mut r_ref = SplitMix64::new(seed);
                let mut r_scr = SplitMix64::new(seed);
                for _ in 0..20 {
                    let expected = reference_sample_logits(&logits, temp, top_k, top_p, &mut r_ref);
                    let actual = sample_logits_with_scratch(
                        &logits,
                        temp,
                        top_k,
                        top_p,
                        &mut r_scr,
                        &mut scratch,
                    );
                    assert_eq!(
                        actual, expected,
                        "seed={seed} temp={temp} top_k={top_k} top_p={top_p}"
                    );
                }
            }
        }

        // Greedy-only scratch stays at capacity 0 (+INFINITY at 70 is ignored as non-finite,
        // selecting highest finite logit 3.25 at index 100, matching stochastic filtering).
        let mut greedy_scratch = SamplingScratch::new();
        let mut g_rng = SplitMix64::new(42);
        let g_tok =
            sample_logits_with_scratch(&logits, 0.0, 40, 0.95, &mut g_rng, &mut greedy_scratch);
        assert_eq!(g_tok, 100);
        assert_eq!(greedy_scratch.candidates.capacity(), 0);

        // Non-greedy scratch allocates once and retains exact pointer/capacity across 100 steps.
        let mut reuse_scratch = SamplingScratch::new();
        let mut rng = SplitMix64::new(42);
        let _ = sample_logits_with_scratch(&logits, 0.7, 40, 0.95, &mut rng, &mut reuse_scratch);
        let cap_after_first = reuse_scratch.candidates.capacity();
        let ptr_after_first = reuse_scratch.candidates.as_ptr();
        assert!(cap_after_first >= logits.len());
        for _ in 0..100 {
            let _ =
                sample_logits_with_scratch(&logits, 0.7, 40, 0.95, &mut rng, &mut reuse_scratch);
            assert_eq!(reuse_scratch.candidates.capacity(), cap_after_first);
            assert_eq!(reuse_scratch.candidates.as_ptr(), ptr_after_first);
        }

        // Large-vocabulary (16,384-token) probability-pruned fast path must match exact reference!
        let mut big_logits = vec![-12.0f32; 16_384];
        for &(idx, val) in &[
            (17usize, 5.2f32),
            (1024, 4.9),
            (4099, 4.6),
            (9999, 4.1),
            (12345, 3.8),
            (16000, f32::NAN),
        ] {
            big_logits[idx] = val;
        }
        let mut big_scratch = SamplingScratch::new();
        for &(temp, top_k, top_p) in &[(0.15f32, 40usize, 0.92f32), (0.7, 40, 0.95)] {
            let mut r_ref = SplitMix64::new(777);
            let mut r_scr = SplitMix64::new(777);
            for _ in 0..32 {
                let expected = reference_sample_logits(&big_logits, temp, top_k, top_p, &mut r_ref);
                let actual = sample_logits_with_scratch(
                    &big_logits,
                    temp,
                    top_k,
                    top_p,
                    &mut r_scr,
                    &mut big_scratch,
                );
                assert_eq!(
                    actual, expected,
                    "large-vocab prob filter mismatch temp={temp} top_k={top_k} top_p={top_p}"
                );
            }
        }
    }

    fn build_synthetic_spm_tokenizer(add_bos: bool, add_space_prefix: bool) -> GgufTokenizer {
        let mut tokens = vec![
            "<unk>".to_string(),
            "<bos>".to_string(),
            "<eos>".to_string(),
            "<start_of_turn>".to_string(),
            "<end_of_turn>".to_string(),
            "<end_of_turn>_v2".to_string(),
            "<|foo|>".to_string(),
            "<|foo|>bar".to_string(),
            "▁hello".to_string(),
            "▁world".to_string(),
            "▁".to_string(),
            "h".to_string(),
            "e".to_string(),
            "l".to_string(),
            "o".to_string(),
            "w".to_string(),
            "r".to_string(),
            "d".to_string(),
            "a".to_string(),
            "b".to_string(),
            "\n".to_string(),
        ];
        let mut token_types = vec![TOKEN_TYPE_NORMAL; tokens.len()];
        token_types[1] = TOKEN_TYPE_CONTROL; // <bos>
        token_types[2] = TOKEN_TYPE_CONTROL; // <eos>
        token_types[3] = TOKEN_TYPE_CONTROL; // <start_of_turn>
        token_types[4] = TOKEN_TYPE_CONTROL; // <end_of_turn>
        token_types[5] = TOKEN_TYPE_CONTROL; // <end_of_turn>_v2
        token_types[6] = TOKEN_TYPE_CONTROL; // <|foo|>
        token_types[7] = TOKEN_TYPE_CONTROL; // <|foo|>bar

        for byte in 0u8..=255 {
            tokens.push(format!("<0x{byte:02X}>"));
            token_types.push(TOKEN_TYPE_BYTE);
        }
        let scores = vec![-1.0f32; tokens.len()];
        let mut scores = scores;
        scores[8] = 10.0; // ▁hello
        scores[9] = 10.0; // ▁world

        let token_to_id: HashMap<String, u32> = tokens
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i as u32))
            .collect();
        let mut special_trie = SpecialTokenTrie::new();
        for (i, (piece, &ttype)) in tokens.iter().zip(token_types.iter()).enumerate() {
            if ttype == TOKEN_TYPE_CONTROL || ttype == TOKEN_TYPE_USER_DEFINED {
                special_trie.insert(piece, i as u32, ttype == TOKEN_TYPE_CONTROL);
            }
        }
        let mut byte_tokens = [None; 256];
        for (i, piece) in tokens.iter().enumerate() {
            if let Some(b) = parse_byte_token(piece) {
                byte_tokens[b as usize] = Some(i as u32);
            }
        }
        GgufTokenizer {
            model_kind: "llama".to_string(),
            pre_tokenizer: String::new(),
            tokens,
            scores,
            token_types,
            token_to_id,
            bpe_merges: HashMap::new(),
            gpt2_byte_tokens: [None; 256],
            special_trie,
            byte_tokens,
            bos_id: 1,
            eos_id: 2,
            eot_id: Some(4),
            all_eog_ids: vec![2, 4],
            unk_id: 0,
            add_bos,
            add_space_prefix,
        }
    }

    #[test]
    fn encode_incremental_matches_full_encode_on_adversarial_spm_and_gpt2_traps() {
        // SentencePiece traps: add_bos & add_space_prefix combinations, overlapping special tokens,
        // trailing space/newline, straddling special token suffixes, shrinking prompts.
        for (add_bos, add_space_prefix) in [(true, true), (true, false), (false, true)] {
            let spm = build_synthetic_spm_tokenizer(add_bos, add_space_prefix);
            let pairs = [
                (
                    "<bos><start_of_turn>hello world<end_of_turn>\n",
                    "<bos><start_of_turn>hello world<end_of_turn>\n<start_of_turn>world",
                ),
                (
                    "<bos><start_of_turn>hello <end_of_turn>",
                    "<bos><start_of_turn>hello <end_of_turn>_v2 world",
                ),
                ("<bos>hello<|foo|>ab", "<bos>hello<|foo|>bar world"),
                ("hello<end_of_turn> ", "hello<end_of_turn> world"),
                ("<bos>hello<end_of_turn>\n", "<bos>hello"),
                ("<bos>hello", "<bos>hello world"),
                ("plain no specials", "plain no specials extended"),
                (
                    "<bos><start_of_turn>hello🚀<end_of_turn>\n",
                    "<bos><start_of_turn>hello🚀<end_of_turn>\nworld🚀",
                ),
            ];
            for (p1, p2) in pairs {
                let (t1, b1) = spm.encode_with_boundaries(p1);
                assert_eq!(
                    t1,
                    spm.encode(p1),
                    "cold boundary encode mismatch on {p1:?}"
                );
                let st1 = IncrementalTokenState {
                    prompt_text: p1.to_string(),
                    boundaries: b1,
                };
                let (t2_inc, st2, _reused) = spm.encode_incremental(p2, Some((&st1, &t1)));
                assert_eq!(
                    t2_inc,
                    spm.encode(p2),
                    "SPM incremental mismatch (bos={add_bos}, sp={add_space_prefix}) p1={p1:?} p2={p2:?}"
                );
                let p3 = format!("{p2}<end_of_turn>\nhello");
                let (t3_inc, _, _) = spm.encode_incremental(&p3, Some((&st2, &t2_inc)));
                assert_eq!(t3_inc, spm.encode(&p3));
            }
        }

        // GPT-2 BPE traps: digit runs, contractions, trailing spaces, straddling <|im_end|>
        for pre in ["lfm2", "qwen35", "inkling2"] {
            let gpt2 = build_synthetic_gpt2_tokenizer(pre);
            let pairs = [
                (
                    "<|im_start|>user\nWhat is 123<|im_end|>\n<|im_start|>assistant\n",
                    "<|im_start|>user\nWhat is 123<|im_end|>\n<|im_start|>assistant\nWhat is 456?",
                ),
                (
                    "<|im_start|>user\nDon't 123<|im_end|>\n",
                    "<|im_start|>user\nDon't 123<|im_end|>\n<|im_start|>assistant\nDon't 456",
                ),
                ("<|im_start|>user\nWhat ", "<|im_start|>user\nWhat is world"),
                ("<|im_start|>user\n123", "<|im_start|>user\n123456"),
                (
                    "<|im_start|>user\nWhat<|im_end|>\n",
                    "<|im_start|>user\nWhat",
                ),
            ];
            for (p1, p2) in pairs {
                let (t1, b1) = gpt2.encode_with_boundaries(p1);
                assert_eq!(t1, gpt2.encode(p1));
                let st1 = IncrementalTokenState {
                    prompt_text: p1.to_string(),
                    boundaries: b1,
                };
                let (t2_inc, _, _) = gpt2.encode_incremental(p2, Some((&st1, &t1)));
                assert_eq!(
                    t2_inc,
                    gpt2.encode(p2),
                    "GPT-2 incremental mismatch (pre={pre}) p1={p1:?} p2={p2:?}"
                );
            }
        }
    }

    #[test]
    fn rope_table_cache_matches_inline_sin_cos_bits_including_uncached_fallback() {
        let inv_freq: Vec<f64> = (0..16)
            .map(|i| 1_000_000.0f64.powf(-(2.0 * i as f64) / 32.0))
            .collect();
        let mut cache = RopeTableCache::new(inv_freq.len(), 64);

        for pos in [0usize, 1, 7, 31, 32, 63, 64, 128] {
            let cached = cache.ensure_pos_standard(pos, &inv_freq);
            if pos < 64 {
                assert!(cached, "pos {pos} should cache within cap 64");
                let (cos, sin) = cache.get(pos).expect("cached slice present");
                for (i, &inv_f) in inv_freq.iter().enumerate() {
                    let (s, c) = ((pos as f64) * inv_f).sin_cos();
                    assert_eq!(cos[i].to_bits(), (c as f32).to_bits());
                    assert_eq!(sin[i].to_bits(), (s as f32).to_bits());
                }
            } else {
                assert!(!cached, "pos {pos} >= cap 64 must fall back");
                assert!(cache.get(pos).is_none());
            }
        }
    }

    #[test]
    fn stochastic_sampler_rejects_all_non_finite_logits_instead_of_emitting_token_zero() {
        let mut scratch = SamplingScratch::new();
        let mut rng = SplitMix64::new(123);
        let tok = build_synthetic_spm_tokenizer(false, false);

        for bad_logits in [
            vec![f32::NAN; 16],
            vec![f32::NEG_INFINITY; 16],
            vec![f32::INFINITY; 16],
            vec![f32::NAN, f32::NEG_INFINITY, f32::INFINITY, f32::NAN],
        ] {
            let err =
                try_sample_logits_with_scratch(&bad_logits, 0.8, 40, 0.95, &mut rng, &mut scratch)
                    .expect_err("all-non-finite logits must return typed NonFiniteLogitsError");
            assert_eq!(err.vocab_size, bad_logits.len());

            let sentinel =
                sample_logits_with_scratch(&bad_logits, 0.8, 40, 0.95, &mut rng, &mut scratch);
            assert_ne!(
                sentinel, 0,
                "stochastic sampler must never silently emit token ID 0 on all-non-finite logits"
            );
            assert_eq!(sentinel, NON_FINITE_LOGITS_HALT_ID);
            assert!(
                is_non_finite_logits_halt(sentinel),
                "halt sentinel must match explicit non-finite logits predicate"
            );
            assert!(
                !tok.is_eog(sentinel),
                "numerical-fault sentinel must never masquerade as a tokenizer EOG completion"
            );
            let fault = non_finite_logits_fault(0, bad_logits.len());
            assert!(fault.to_string().contains("numerical inference fault"));
            assert_eq!(
                fault
                    .downcast_ref::<NonFiniteLogitsError>()
                    .map(|e| e.vocab_size),
                Some(bad_logits.len())
            );
        }
    }

    #[test]
    fn p2_3_greedy_sampler_halts_on_all_non_finite_logits_and_ignores_partial_nan() {
        let mut scratch = SamplingScratch::new();
        let mut rng = SplitMix64::new(77);
        let tok = build_synthetic_spm_tokenizer(false, false);

        for bad_logits in [
            [f32::NAN; 16].to_vec(),
            [f32::NEG_INFINITY; 16].to_vec(),
            [f32::INFINITY; 16].to_vec(),
            vec![f32::NAN, f32::NEG_INFINITY, f32::INFINITY],
        ] {
            assert_eq!(
                greedy_argmax_f32(&bad_logits),
                NON_FINITE_LOGITS_HALT_ID,
                "greedy_argmax_f32 must return NON_FINITE_LOGITS_HALT_ID on all-non-finite slice"
            );
            let err =
                try_sample_logits_with_scratch(&bad_logits, 0.0, 40, 0.95, &mut rng, &mut scratch)
                    .expect_err(
                        "temperature=0.0 must return NonFiniteLogitsError on all-non-finite logits",
                    );
            assert_eq!(err.vocab_size, bad_logits.len());

            let halt =
                sample_logits_with_scratch(&bad_logits, 0.0, 40, 0.95, &mut rng, &mut scratch);
            assert_eq!(halt, NON_FINITE_LOGITS_HALT_ID);
            assert_ne!(halt, 0);
            assert!(is_non_finite_logits_halt(halt));
            assert!(!tok.is_eog(halt));
            let fault = non_finite_logits_fault(3, bad_logits.len());
            assert!(fault.to_string().contains("decode step 3"));
            assert_eq!(
                fault
                    .downcast_ref::<NonFiniteLogitsError>()
                    .map(|e| e.vocab_size),
                Some(bad_logits.len())
            );
        }

        // Partial NaN / ±inf entries are ignored in greedy selection (both <16 scalar and >=16 SIMD).
        let mut partial = vec![f32::NAN; 32];
        partial[0] = f32::INFINITY;
        partial[5] = -2.0;
        partial[19] = 1.25;
        partial[27] = f32::NEG_INFINITY;
        assert_eq!(greedy_argmax_f32(&partial), 19);
        assert_eq!(
            sample_logits_with_scratch(&partial, 0.0, 40, 0.95, &mut rng, &mut scratch),
            19
        );
    }

    #[test]
    fn from_shared_bytes_retains_zero_copy_arc_backing() {
        let mut raw = Vec::with_capacity(64);
        raw.extend_from_slice(&GGUF_MAGIC);
        raw.extend_from_slice(&3u32.to_le_bytes()); // GGUF v3
        raw.extend_from_slice(&0u64.to_le_bytes()); // tensor_count = 0
        raw.extend_from_slice(&0u64.to_le_bytes()); // kv_count = 0
        raw.resize(64, 0u8);

        let arc: std::sync::Arc<[u8]> = std::sync::Arc::from(raw);
        let base_ptr = arc.as_ptr();
        let gguf = GgufModelFile::from_shared_bytes(std::sync::Arc::clone(&arc))
            .expect("from_shared_bytes must parse valid empty GGUF v3 header");

        assert!(!gguf.is_mmap());
        assert_eq!(gguf.raw_bytes().as_ptr(), base_ptr);
        assert_eq!(gguf.file_len(), arc.len());
        let shared = gguf
            .shared_bytes()
            .expect("shared_bytes() must return Some(&Arc<[u8]>) for Shared backing");
        assert!(std::sync::Arc::ptr_eq(shared, &arc));
        assert_eq!(
            gguf.weight_memory_properties(),
            WeightMemoryProperties {
                file_backed_mmap: false,
                page_aligned_zero_copy: false,
            }
        );
    }

    #[test]
    fn shared_anon_weight_memory_properties_forbid_madv_dontneed() {
        let mut raw = Vec::with_capacity(64);
        raw.extend_from_slice(&GGUF_MAGIC);
        raw.extend_from_slice(&3u32.to_le_bytes()); // GGUF v3
        raw.extend_from_slice(&0u64.to_le_bytes()); // tensor_count = 0
        raw.extend_from_slice(&0u64.to_le_bytes()); // kv_count = 0
        raw.resize(64, 0xA5);

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("anon_props.gguf");
        std::fs::write(&path, &raw).expect("write gguf");
        let mut f = File::open(&path).expect("open gguf");
        let (slab, sha) = PageAlignedImmutableBytes::read_from_file_with_sha256(&mut f, raw.len())
            .expect("read_from_file_with_sha256");
        let gguf = GgufModelFile::from_shared_anon(std::sync::Arc::new(slab), Some(sha))
            .expect("from_shared_anon");

        let props = gguf.weight_memory_properties();
        assert!(
            !props.file_backed_mmap,
            "anonymous PageAlignedImmutableBytes MUST NOT advertise file_backed_mmap (Linux/Android MADV_DONTNEED zeroes anon pages)"
        );
        #[cfg(unix)]
        assert!(
            props.page_aligned_zero_copy,
            "Unix PageAlignedImmutableBytes must advertise page_aligned_zero_copy for Metal UMA"
        );
        assert_eq!(gguf.raw_bytes(), raw.as_slice());

        // File-backed mmap advertises both properties.
        let file_gguf = GgufModelFile::open(&path).expect("open file-backed gguf");
        #[cfg(any(unix, windows))]
        assert_eq!(
            file_gguf.weight_memory_properties(),
            WeightMemoryProperties {
                file_backed_mmap: true,
                page_aligned_zero_copy: true,
            }
        );
    }
}
