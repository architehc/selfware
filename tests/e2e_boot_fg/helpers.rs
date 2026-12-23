#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use assert_cmd::Command;
use tempfile::TempDir;

use selfware::boot::{
    build_boot_chat_environment_from_parts, BootChatEnvironment, BootMemorySnapshot,
    InstalledLocalRuntimes,
};
use selfware::engine::gguf_loader::{
    align_up, TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL, TOKEN_TYPE_USER_DEFINED,
};
use selfware::engine::gguf_preflight::GgmlType;
use selfware::engine::k_quants::{BYTES_Q6_K, QK_Q6_K};
use selfware::engine::quant_kernels::{f32_to_f16, quantize_q8_0_block, CpuIsa};
use selfware::engine::HardwareProfile;

/// Hermetically isolated `HOME`, `XDG_*`, `SELFWARE_BOOT_DIR`, `TMPDIR`, and
/// strict minimal system environment allowlist (`env_clear()`) for CLI subprocess tests.
pub struct IsolatedSelfwareEnv {
    _root: TempDir,
    pub home: PathBuf,
    pub xdg_config: PathBuf,
    pub xdg_data: PathBuf,
    pub xdg_cache: PathBuf,
    pub xdg_state: PathBuf,
    pub boot_dir: PathBuf,
    pub work_dir: PathBuf,
    pub tmp_dir: PathBuf,
}

/// Minimal cross-platform OS variables forwarded from the test runner after `env_clear()`.
const MINIMAL_SUBPROCESS_SYSTEM_ENV_ALLOWLIST: &[&str] =
    &["PATH", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT"];

impl IsolatedSelfwareEnv {
    pub fn new() -> Self {
        let root = tempfile::tempdir().expect("create isolated tempdir");
        let home = root.path().join("home");
        let xdg_config = root.path().join("xdg_config");
        let xdg_data = root.path().join("xdg_data");
        let xdg_cache = home.join(".cache");
        let xdg_state = home.join(".local").join("state");
        let boot_dir = root.path().join("boot_dir");
        let work_dir = root.path().join("work");
        let tmp_dir = root.path().join("tmp");
        for dir in [
            &home,
            &xdg_config,
            &xdg_data,
            &xdg_cache,
            &xdg_state,
            &boot_dir,
            &work_dir,
            &tmp_dir,
        ] {
            std::fs::create_dir_all(dir).expect("create isolated subdirectory");
        }
        Self {
            _root: root,
            home,
            xdg_config,
            xdg_data,
            xdg_cache,
            xdg_state,
            boot_dir,
            work_dir,
            tmp_dir,
        }
    }

    #[allow(deprecated)]
    pub fn std_cmd(&self) -> std::process::Command {
        let bin = assert_cmd::cargo::cargo_bin("selfware");
        let mut cmd = std::process::Command::new(bin);
        cmd.env_clear();
        for &key in MINIMAL_SUBPROCESS_SYSTEM_ENV_ALLOWLIST {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        cmd.current_dir(&self.work_dir)
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg_config)
            .env("XDG_DATA_HOME", &self.xdg_data)
            .env("XDG_CACHE_HOME", &self.xdg_cache)
            .env("XDG_STATE_HOME", &self.xdg_state)
            .env("APPDATA", &self.xdg_config)
            .env("LOCALAPPDATA", &self.xdg_data)
            .env("SELFWARE_BOOT_DIR", &self.boot_dir)
            .env("TMPDIR", &self.tmp_dir)
            .env("TMP", &self.tmp_dir)
            .env("TEMP", &self.tmp_dir);
        cmd
    }

    pub fn cmd(&self) -> Command {
        let mut cmd = Command::from_std(self.std_cmd());
        cmd.timeout(Duration::from_secs(60));
        cmd
    }

    pub fn run_json(&self, args: &[&str]) -> serde_json::Value {
        let output = self
            .cmd()
            .args(args)
            .output()
            .expect("execute selfware CLI");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "command `selfware {}` failed (status={:?})\nstdout:\n{stdout}\nstderr:\n{stderr}",
            args.join(" "),
            output.status.code()
        );
        serde_json::from_str(&stdout).unwrap_or_else(|e| {
            panic!(
                "invalid JSON from `selfware {}` ({e}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
                args.join(" ")
            )
        })
    }

    pub fn write_config(&self, filename: &str, content: &str) -> PathBuf {
        let path = self.work_dir.join(filename);
        std::fs::write(&path, content).expect("write config file");
        path
    }

    pub fn run_eval_sim(&self, rows: &[serde_json::Value]) -> Vec<serde_json::Value> {
        let mut stdin_jsonl = String::new();
        for row in rows {
            stdin_jsonl.push_str(&row.to_string());
            stdin_jsonl.push('\n');
        }
        let out = self
            .cmd()
            .args(["boot", "--eval-sim"])
            .write_stdin(stdin_jsonl)
            .output()
            .expect("run selfware boot --eval-sim");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "`selfware boot --eval-sim` failed (status={:?})\nstdout:\n{stdout}\nstderr:\n{stderr}",
            out.status.code()
        );
        let parsed: Vec<serde_json::Value> = stdout
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                serde_json::from_str(l).unwrap_or_else(|e| {
                    panic!("invalid JSONL line from `boot --eval-sim` ({e}):\n{l}")
                })
            })
            .collect();
        assert_eq!(
            parsed.len(),
            rows.len(),
            "expected {} JSONL output rows from `boot --eval-sim`, got {}",
            rows.len(),
            parsed.len()
        );
        parsed
    }

    pub fn make_boot_env(
        &self,
        ram_total_mb: u64,
        ram_available_mb: u64,
        ram_measured: bool,
        disk_available_mb: u64,
        disk_measured: bool,
    ) -> BootChatEnvironment {
        let hw = HardwareProfile {
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            cpu_brand: "Synthetic Test CPU".to_string(),
            cpu_cores: 8,
            cpu_isa: CpuIsa::X86Avx2Fma,
            ram_total_mb,
            ram_available_mb,
            ram_available_measured: ram_measured,
            gpus: Vec::new(),
            cuda_driver_version: None,
            vulkan_available: false,
            metal_tensor_disable_quirk: false,
            metal_working_set_mb: None,
            disk_available_mb: if disk_measured {
                Some(disk_available_mb)
            } else {
                None
            },
            simulated: true,
            probed_in_process: false,
        };
        let memory = BootMemorySnapshot {
            selfware_rss_mb: 64,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 64,
            system_available_mb: ram_available_mb,
            system_total_mb: ram_total_mb,
            measured: ram_measured,
        };
        build_boot_chat_environment_from_parts(
            hw,
            memory,
            disk_available_mb,
            disk_measured,
            &self.boot_dir,
            InstalledLocalRuntimes::default(),
        )
    }
}

/// Spawn a lightweight local HTTP/1.1 mock server for `diagnose_endpoint_live`
/// (`GET /v1/models`, `GET /models`, `GET /health`) returning the requested
/// status line, `Content-Type`, and body.
pub async fn spawn_mock_http_response(
    status_line: &str,
    content_type: &str,
    body: &str,
) -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock http listener");
    let addr = listener.local_addr().expect("local addr");
    let status_owned = status_line.to_string();
    let ct_owned = content_type.to_string();
    let body_owned = body.to_string();
    let handle = tokio::spawn(async move {
        for _ in 0..8 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status_owned}\r\nContent-Type: {ct_owned}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_owned}",
                body_owned.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    (format!("http://{addr}"), handle)
}

/// Write a tiny placeholder `.gguf` file with valid GGUF magic bytes for disk-cache
/// management tests (`guide --disk` / `guide --clean`).
pub fn write_dummy_gguf(dir: &Path, file_name: &str, total_bytes: usize) -> PathBuf {
    let path = dir.join(file_name);
    let mut data = vec![0u8; total_bytes.max(16)];
    data[..4].copy_from_slice(b"GGUF");
    data[4..8].copy_from_slice(&3u32.to_le_bytes());
    std::fs::write(&path, data).expect("write dummy gguf");
    path
}

/// Write a minimal GGUF v3 header file specifying only `general.architecture`
/// (used to verify `--model-path` architecture validation in `boot --bench`).
pub fn write_minimal_gguf_header(dir: &Path, file_name: &str, arch: &str) -> PathBuf {
    let path = dir.join(file_name);
    let mut buf = Vec::new();
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes());
    buf.extend_from_slice(&1u64.to_le_bytes());
    let key = b"general.architecture";
    buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
    buf.extend_from_slice(key);
    buf.extend_from_slice(&8u32.to_le_bytes());
    buf.extend_from_slice(&(arch.len() as u64).to_le_bytes());
    buf.extend_from_slice(arch.as_bytes());
    std::fs::write(&path, buf).expect("write minimal gguf header");
    path
}

/// Canonical `12gb_rtx_3060_7gb_ram` simulated hardware profile JSON string.
pub fn discrete_rtx3060_low_host_ram_json() -> &'static str {
    r#"{
        "os": "linux",
        "arch": "x86_64",
        "cpu_brand": "AMD Ryzen 5 5600X",
        "cpu_cores": 12,
        "cpu_isa": "X86Avx2Fma",
        "ram_total_mb": 16384,
        "ram_available_mb": 7168,
        "ram_available_measured": true,
        "disk_available_mb": 102400,
        "gpus": [
            {
                "vendor": "Nvidia",
                "name": "NVIDIA GeForce RTX 3060",
                "vram_total_mb": 12288,
                "vram_free_mb": 11400,
                "vram_free_measured": true,
                "unified_memory": false,
                "arch_tag": "sm_86"
            }
        ],
        "vulkan_available": true,
        "metal_tensor_disable_quirk": false
    }"#
}

/// Build a valid, self-contained synthetic micro Gemma 3 GGUF v3 file in memory
/// (6 layers with 5:1 sliding-window + global attention, 32-token SentencePiece
/// vocabulary, baked `+1.0` RMSNorm weights, Q8_0 + Q6_K quantized matrices)
/// suitable for testing `NativeGemma3Engine` and `selfware engine preflight/run`.
pub fn build_synthetic_micro_gemma3_gguf() -> Vec<u8> {
    build_synthetic_micro_gemma3_gguf_with_ctx(64)
}

/// Same synthetic micro Gemma 3 GGUF v3 builder with configurable `gemma3.context_length`.
pub fn build_synthetic_micro_gemma3_gguf_with_ctx(context_length: u32) -> Vec<u8> {
    let n_layers: usize = 6;
    let n_embd: usize = 64;
    let n_ff: usize = 256;
    let n_head: usize = 4;
    let n_head_kv: usize = 1;
    let head_dim: usize = 64;
    let sliding_window: usize = 4;
    let vocab_size: usize = 32;

    let mut vocab: Vec<String> = vec![
        "<pad>".into(),
        "<eos>".into(),
        "<bos>".into(),
        "<unk>".into(),
        "<start_of_turn>".into(),
        "<end_of_turn>".into(),
        "\n".into(),
        "\u{2581}".into(),
    ];
    let mut scores = vec![-1000.0f32; 7];
    scores.push(-20.0);
    let mut ttypes = vec![
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_CONTROL,
        TOKEN_TYPE_USER_DEFINED,
        TOKEN_TYPE_NORMAL,
    ];
    for ch in 'a'..='x' {
        vocab.push(ch.to_string());
        scores.push(-10.0);
        ttypes.push(TOKEN_TYPE_NORMAL);
    }
    assert_eq!(vocab.len(), vocab_size);

    fn write_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    }
    fn write_kv_str(buf: &mut Vec<u8>, k: &str, v: &str) {
        write_str(buf, k);
        buf.extend_from_slice(&8u32.to_le_bytes());
        write_str(buf, v);
    }
    fn write_kv_u32(buf: &mut Vec<u8>, k: &str, v: u32) {
        write_str(buf, k);
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn write_kv_f32(buf: &mut Vec<u8>, k: &str, v: f32) {
        write_str(buf, k);
        buf.extend_from_slice(&6u32.to_le_bytes());
        buf.extend_from_slice(&v.to_le_bytes());
    }
    fn write_kv_bool(buf: &mut Vec<u8>, k: &str, v: bool) {
        write_str(buf, k);
        buf.extend_from_slice(&7u32.to_le_bytes());
        buf.push(u8::from(v));
    }

    let mut kv_buf = Vec::new();
    let mut kv_count = 0u64;
    let mut push_kv = |f: &dyn Fn(&mut Vec<u8>)| {
        f(&mut kv_buf);
        kv_count += 1;
    };

    push_kv(&|b| write_kv_str(b, "general.architecture", "gemma3"));
    push_kv(&|b| write_kv_str(b, "general.name", "micro-gemma3-e2e-test"));
    push_kv(&|b| write_kv_u32(b, "general.alignment", 32));
    push_kv(&|b| write_kv_u32(b, "gemma3.block_count", n_layers as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.context_length", context_length));
    push_kv(&|b| write_kv_u32(b, "gemma3.embedding_length", n_embd as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.feed_forward_length", n_ff as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.head_count", n_head as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.head_count_kv", n_head_kv as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.key_length", head_dim as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.value_length", head_dim as u32));
    push_kv(&|b| write_kv_u32(b, "gemma3.attention.sliding_window", sliding_window as u32));
    push_kv(&|b| write_kv_f32(b, "gemma3.rope.freq_base", 1_000_000.0));
    push_kv(&|b| write_kv_f32(b, "gemma3.attention.layer_norm_rms_epsilon", 1e-6));
    push_kv(&|b| write_kv_u32(b, "tokenizer.ggml.bos_token_id", 2));
    push_kv(&|b| write_kv_u32(b, "tokenizer.ggml.eos_token_id", 5));
    push_kv(&|b| write_kv_u32(b, "tokenizer.ggml.unknown_token_id", 3));
    push_kv(&|b| write_kv_bool(b, "tokenizer.ggml.add_bos_token", true));
    push_kv(&|b| write_kv_bool(b, "tokenizer.ggml.add_space_prefix", false));

    write_str(&mut kv_buf, "tokenizer.ggml.tokens");
    kv_buf.extend_from_slice(&9u32.to_le_bytes());
    kv_buf.extend_from_slice(&8u32.to_le_bytes());
    kv_buf.extend_from_slice(&(vocab.len() as u64).to_le_bytes());
    for s in &vocab {
        write_str(&mut kv_buf, s);
    }
    kv_count += 1;

    write_str(&mut kv_buf, "tokenizer.ggml.scores");
    kv_buf.extend_from_slice(&9u32.to_le_bytes());
    kv_buf.extend_from_slice(&6u32.to_le_bytes());
    kv_buf.extend_from_slice(&(scores.len() as u64).to_le_bytes());
    for s in &scores {
        kv_buf.extend_from_slice(&s.to_le_bytes());
    }
    kv_count += 1;

    write_str(&mut kv_buf, "tokenizer.ggml.token_type");
    kv_buf.extend_from_slice(&9u32.to_le_bytes());
    kv_buf.extend_from_slice(&5u32.to_le_bytes());
    kv_buf.extend_from_slice(&(ttypes.len() as u64).to_le_bytes());
    for t in &ttypes {
        kv_buf.extend_from_slice(&t.to_le_bytes());
    }
    kv_count += 1;

    let make_f32_ones =
        |n: usize| -> Vec<u8> { (0..n).flat_map(|_| 1.0f32.to_le_bytes()).collect() };
    let make_q8_matrix = |in_cols: usize, out_rows: usize, seed: usize| -> Vec<u8> {
        let mut out = Vec::new();
        for r in 0..out_rows {
            let mut row = vec![0.0f32; in_cols];
            for (c, v) in row.iter_mut().enumerate() {
                let h = ((r * 31 + c * 17 + seed * 13) % 19) as f32 - 9.0;
                *v = h * 0.015;
            }
            for block in row.as_chunks::<32>().0 {
                out.extend_from_slice(&quantize_q8_0_block(block));
            }
        }
        out
    };
    let make_q6k_matrix = |in_cols: usize, out_rows: usize, seed: usize| -> Vec<u8> {
        assert_eq!(in_cols % QK_Q6_K, 0);
        let blocks_per_row = in_cols / QK_Q6_K;
        let mut out = Vec::with_capacity(out_rows * blocks_per_row * BYTES_Q6_K);
        for r in 0..out_rows {
            for b in 0..blocks_per_row {
                let mut blk = [0u8; BYTES_Q6_K];
                for (i, slot) in blk[0..128].iter_mut().enumerate() {
                    *slot = (((r + b + i + seed) % 15) as u8) | ((((r * 3 + i) % 15) as u8) << 4);
                }
                for (i, slot) in blk[128..192].iter_mut().enumerate() {
                    *slot = ((r + i + seed) % 256) as u8;
                }
                for (i, slot) in blk[192..208].iter_mut().enumerate() {
                    *slot = (((r + i) % 5) as i8 - 2) as u8;
                }
                let d_bits = f32_to_f16(0.005).to_le_bytes();
                blk[208] = d_bits[0];
                blk[209] = d_bits[1];
                out.extend_from_slice(&blk);
            }
        }
        out
    };

    let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = vec![
        (
            "output_norm.weight".into(),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ),
        (
            "token_embd.weight".into(),
            vec![n_embd as u64, vocab_size as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, vocab_size, 1),
        ),
    ];

    let q_out = n_head * head_dim;
    let kv_out = n_head_kv * head_dim;
    for l in 0..n_layers {
        let s = l * 10 + 7;
        tensors.push((
            format!("blk.{l}.attn_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
        tensors.push((
            format!("blk.{l}.attn_q.weight"),
            vec![n_embd as u64, q_out as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, q_out, s + 1),
        ));
        tensors.push((
            format!("blk.{l}.attn_k.weight"),
            vec![n_embd as u64, kv_out as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, kv_out, s + 2),
        ));
        tensors.push((
            format!("blk.{l}.attn_v.weight"),
            vec![n_embd as u64, kv_out as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, kv_out, s + 3),
        ));
        tensors.push((
            format!("blk.{l}.attn_q_norm.weight"),
            vec![head_dim as u64],
            GgmlType::F32,
            make_f32_ones(head_dim),
        ));
        tensors.push((
            format!("blk.{l}.attn_k_norm.weight"),
            vec![head_dim as u64],
            GgmlType::F32,
            make_f32_ones(head_dim),
        ));
        tensors.push((
            format!("blk.{l}.attn_output.weight"),
            vec![q_out as u64, n_embd as u64],
            GgmlType::Q6K,
            make_q6k_matrix(q_out, n_embd, s + 4),
        ));
        tensors.push((
            format!("blk.{l}.post_attention_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
        tensors.push((
            format!("blk.{l}.ffn_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
        tensors.push((
            format!("blk.{l}.ffn_gate.weight"),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, n_ff, s + 5),
        ));
        tensors.push((
            format!("blk.{l}.ffn_up.weight"),
            vec![n_embd as u64, n_ff as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_embd, n_ff, s + 6),
        ));
        tensors.push((
            format!("blk.{l}.ffn_down.weight"),
            vec![n_ff as u64, n_embd as u64],
            GgmlType::Q8_0,
            make_q8_matrix(n_ff, n_embd, s + 7),
        ));
        tensors.push((
            format!("blk.{l}.post_ffw_norm.weight"),
            vec![n_embd as u64],
            GgmlType::F32,
            make_f32_ones(n_embd),
        ));
    }

    let mut payload = Vec::new();
    let mut tensor_table = Vec::new();
    for (name, dims, qtype, data) in &tensors {
        let aligned_off = align_up(payload.len() as u64, 32).expect("align_up") as usize;
        payload.resize(aligned_off, 0);
        write_str(&mut tensor_table, name);
        tensor_table.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for &d in dims {
            tensor_table.extend_from_slice(&d.to_le_bytes());
        }
        tensor_table.extend_from_slice(&qtype.id().to_le_bytes());
        tensor_table.extend_from_slice(&(aligned_off as u64).to_le_bytes());
        payload.extend_from_slice(data);
    }

    let mut file = Vec::new();
    file.extend_from_slice(b"GGUF");
    file.extend_from_slice(&3u32.to_le_bytes());
    file.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
    file.extend_from_slice(&kv_count.to_le_bytes());
    file.extend_from_slice(&kv_buf);
    file.extend_from_slice(&tensor_table);
    let data_offset = align_up(file.len() as u64, 32).expect("align_up header") as usize;
    file.resize(data_offset, 0);
    file.extend_from_slice(&payload);
    file
}
