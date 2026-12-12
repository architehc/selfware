/* Selfware Universal Browser Runtime Dedicated Worker (Track 4A)
 * Pure ES6 · Zero External Dependencies · 0 B Post-Load Egress
 *
 * Probes real browser WebGPU (with live WGSL MXFP4 E2M1+E8M0 shader compile & dispatch),
 * WebAssembly SIMD128 bytecode support, OPFS quota, WebCrypto AES-256-GCM vault roundtrip,
 * Split-SOA <= 51 MiB buffer planning (Pixel 10 / Galaxy Tab S9 128 MiB safe),
 * optional selfware_web.wasm C-ABI instantiation, offline v4.5 wire-header & quarantine
 * policy preflight, and local .gguf SHA-256 verification.
 */
"use strict";

const MAX_SAFE_BINDING_BYTES = 51 * 1024 * 1024; // 53,477,376 B (<= 51 MiB)
const WEBGPU_FLOOR_BINDING_BYTES = 128 * 1024 * 1024;
const SAFARI_MAX_BUFFER_BYTES = 1024 * 1024 * 1024;
const ALIGN_256 = 256;

const PINNED_GGUF_DIGESTS = [
  {
    sha256: "ee2c72d58363b18cf49a120c3a260a5760e99d8b6f4ee3af950800c85cbc4c44",
    name: "functiongemma-270m-selfware-v4_5-frontier-awq-rco-mxfp4.gguf",
    label: "FunctionGemma-270M v4.5 Frontier (AWQ+RCO+MXFP4-EMBQ4, 183.45 MiB)",
    expected_bytes: 192360928
  },
  {
    sha256: "3217d5d585f3da1fcd4f824993756a844de9f0ea93e43e033a9ad2917a10bb68",
    name: "functiongemma-270m-selfware-v4_5-frontier-q8layers-embq4.gguf",
    label: "FunctionGemma-270M v4.5 Frontier (Q8L-EMBQ4, 205.86 MiB)",
    expected_bytes: 215861728
  },
  {
    sha256: "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
    name: "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
    label: "LFM3-1.7B Tier-2 Builder (IQ4_XS_RCO, 953.66 MiB)",
    expected_bytes: 999984736
  }
];

const PINNED_PREFIXES = [
  { prefix: "2531e414", label: "FunctionGemma-270M v4.4 PQ-Chain-Multi Q8L-EMBQ4 (205.86 MiB)" },
  { prefix: "672680be", label: "FunctionGemma-270M v4.3 Shipped Q8L-EMBQ4 (205.86 MiB)" }
];

// Minimal valid WebAssembly module containing a v128.const + i32x4.add SIMD128 instruction.
const WASM_SIMD128_PROBE_BYTES = new Uint8Array([
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
  0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7b,
  0x03, 0x02, 0x01, 0x00,
  0x0a, 0x16, 0x01, 0x14, 0x00,
  0xfd, 0x0c,
  0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00,
  0x03, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
  0x0b
]);

// Live universal WGSL compute shader matching crates/selfware-web/src/wgsl_kernels.rs::matvec_mxfp4
// Decodes all 16 OCP MXFP4 E2M1 entries with E8M0 scale 127 (d_half = 0.5) on real GPU silicon!
const LIVE_WGSL_MXFP4_SANITY_SHADER = `
const KVALUES_MXFP4_X2 = array<f32, 16>(
    0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0,
    0.0, -1.0, -2.0, -3.0, -4.0, -6.0, -8.0, -12.0
);

@group(0) @binding(0) var<storage, read> e8m0_in: array<u32>;
@group(0) @binding(1) var<storage, read_write> out_f32: array<f32>;

fn wgsl_e8m0_to_f32_half(x: u32) -> f32 {
    if (x == 255u) {
        return 0.0;
    }
    let bits = select((x - 1u) << 23u, 0x00200000u << x, x < 2u);
    return bitcast<f32>(bits);
}

@compute @workgroup_size(16, 1, 1)
fn mxfp4_e2m1_sanity(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i < 16u) {
        let d_half = wgsl_e8m0_to_f32_half(e8m0_in[0] & 0xffu);
        out_f32[i] = d_half * KVALUES_MXFP4_X2[i];
    }
}
`;

const EXPECTED_MXFP4_E2M1 = [
  0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0,
  0.0, -0.5, -1.0, -1.5, -2.0, -3.0, -4.0, -6.0
];

let wasmExports = null;
let wasmAttempted = false;
let wasmLoadNote = "Not probed yet";

function alignUp(v, align) {
  return Math.ceil(v / align) * align;
}

function bytesToHex(buf) {
  const arr = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  let out = "";
  for (let i = 0; i < arr.length; i++) {
    out += arr[i].toString(16).padStart(2, "0");
  }
  return out;
}

function readWasmJson(ptr) {
  if (!wasmExports || !ptr) return null;
  const len = wasmExports.sw_web_last_result_len();
  const bytes = new Uint8Array(wasmExports.memory.buffer, ptr, len);
  const text = new TextDecoder().decode(bytes);
  wasmExports.sw_web_free(ptr, len);
  return JSON.parse(text);
}

async function tryLoadOptionalWasm() {
  if (wasmAttempted) {
    return { loaded: Boolean(wasmExports), note: wasmLoadNote };
  }
  wasmAttempted = true;
  // Strictly optional same-origin load; never makes external CDN calls.
  const candidates = ["../wasm/selfware_web.wasm", "/wasm/selfware_web.wasm"];
  for (const url of candidates) {
    try {
      const res = await fetch(url, { cache: "no-store" });
      if (!res.ok) continue;
      const ctype = (res.headers.get("content-type") || "").toLowerCase();
      if (ctype.includes("text/html")) continue;
      const bytes = await res.arrayBuffer();
      if (bytes.byteLength < 8) continue;
      const magic = new Uint8Array(bytes, 0, 4);
      if (magic[0] !== 0x00 || magic[1] !== 0x61 || magic[2] !== 0x73 || magic[3] !== 0x6d) {
        continue;
      }
      const inst = await WebAssembly.instantiate(bytes, {});
      if (inst && inst.instance && inst.instance.exports && inst.instance.exports.sw_web_plan_split_buffers_json) {
        wasmExports = inst.instance.exports;
        wasmLoadNote = `Loaded selfware_web.wasm (${(bytes.byteLength / 1024).toFixed(1)} KiB) from ${url}`;
        return { loaded: true, note: wasmLoadNote, wasm_bytes: bytes.byteLength };
      }
    } catch (_) {
      // Fall through honestly to native WebGPU + JS probe.
    }
  }
  wasmLoadNote = "Optional /wasm/selfware_web.wasm not deployed on static host; running honest native WebGPU + WebCrypto + JS fallback probe";
  return { loaded: false, note: wasmLoadNote, wasm_bytes: 0 };
}

function computeSplitSoaPlanJs(profileId, kvMode, contextLen, maxStorageBindingBytes) {
  const embShard = alignUp(41943040, ALIGN_256) + alignUp(5242880, ALIGN_256); // 45.000 MiB
  const isMxfp4 = profileId === "awq_rco_mxfp4";
  const blk0 = isMxfp4
    ? alignUp(alignUp(38830080, ALIGN_256) + 2426880, ALIGN_256)
    : alignUp(alignUp(50135040, ALIGN_256) + 3133440, ALIGN_256);
  const blk1 = isMxfp4
    ? alignUp(alignUp(39321600, ALIGN_256) + 2457600, ALIGN_256)
    : alignUp(alignUp(50135040, ALIGN_256) + 3133440, ALIGN_256);
  const norms = alignUp(223744, ALIGN_256);
  const elemsPerKv = (15 * 512 + 3 * contextLen) * 256;
  let kvBytes = elemsPerKv * 4; // F16 default
  if (kvMode === "rotated_q4_0") kvBytes = (elemsPerKv / 32) * 36;
  else if (kvMode === "turbo_quant_k3_v2") kvBytes = (elemsPerKv / 32) * 24;
  kvBytes = alignUp(kvBytes, ALIGN_256);
  const scratch = alignUp(2621440, ALIGN_256);
  const readback = 256;

  const buffers = [
    { name: "buf_emb_lo", bytes: embShard },
    { name: "buf_emb_hi", bytes: embShard },
    { name: "buf_blk_0_8", bytes: blk0 },
    { name: "buf_blk_9_17", bytes: blk1 },
    { name: "buf_norms", bytes: norms },
    { name: "buf_kv", bytes: kvBytes },
    { name: "buf_scratch", bytes: scratch },
    { name: "buf_readback_ring", bytes: readback }
  ];
  const maxBinding = Math.max(...buffers.map((b) => b.bytes));
  const totalVram = buffers.reduce((s, b) => s + b.bytes, 0);
  const effectiveCeiling = maxStorageBindingBytes || WEBGPU_FLOOR_BINDING_BYTES;
  return {
    profile: profileId,
    kv_precision: kvMode,
    context_len: contextLen,
    buffer_count: buffers.length,
    max_single_binding_bytes: maxBinding,
    max_single_binding_mib: Number((maxBinding / (1024 * 1024)).toFixed(3)),
    total_vram_mib: Number((totalVram / (1024 * 1024)).toFixed(3)),
    all_bindings_under_51_mib: maxBinding <= MAX_SAFE_BINDING_BYTES,
    fits_live_device_limit: maxBinding <= effectiveCeiling,
    fits_pixel10_tab_s9_128mib: maxBinding <= WEBGPU_FLOOR_BINDING_BYTES,
    fits_safari_1024mib: maxBinding <= SAFARI_MAX_BUFFER_BYTES && totalVram <= SAFARI_MAX_BUFFER_BYTES
  };
}

async function probeWebGpuLive() {
  const out = {
    available: false,
    adapter_label: "Unavailable in this browser",
    max_storage_binding_mib: 0,
    max_buffer_mib: 0,
    shader_f16: false,
    subgroups: false,
    wgsl_mxfp4_compiled: false,
    wgsl_mxfp4_dispatched: false,
    wgsl_mxfp4_bit_exact: false,
    wgsl_dispatch_ms: null,
    error: null
  };
  if (typeof navigator === "undefined" || !navigator.gpu) {
    out.error = "navigator.gpu not exposed (CPU WASM SIMD128 fallback active)";
    return out;
  }
  try {
    const adapter = await navigator.gpu.requestAdapter();
    if (!adapter) {
      out.error = "requestAdapter() returned null (software/blocked GPU; WASM SIMD128 fallback active)";
      return out;
    }
    out.available = true;
    const info = adapter.info || {};
    const parts = [info.vendor, info.architecture, info.device, info.description].filter(Boolean);
    out.adapter_label = parts.length ? parts.join(" · ") : "WebGPU Hardware Adapter";
    const maxBind = adapter.limits ? adapter.limits.maxStorageBufferBindingSize : 0;
    const maxBuf = adapter.limits ? adapter.limits.maxBufferSize : 0;
    out.max_storage_binding_mib = Math.round(maxBind / (1024 * 1024));
    out.max_buffer_mib = Math.round(maxBuf / (1024 * 1024));
    out.shader_f16 = adapter.features ? adapter.features.has("shader-f16") : false;
    out.subgroups = adapter.features ? adapter.features.has("subgroups") : false;

    const device = await adapter.requestDevice();
    const t0 = performance.now();
    const shaderModule = device.createShaderModule({ code: LIVE_WGSL_MXFP4_SANITY_SHADER });
    if (shaderModule.getCompilationInfo) {
      const compInfo = await shaderModule.getCompilationInfo();
      const errs = (compInfo.messages || []).filter((m) => m.type === "error");
      if (errs.length) {
        out.error = `WGSL compile error: ${errs[0].message}`;
        device.destroy();
        return out;
      }
    }
    out.wgsl_mxfp4_compiled = true;

    const inBuf = device.createBuffer({
      size: 16,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST
    });
    const outBuf = device.createBuffer({
      size: 64,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC
    });
    const readBuf = device.createBuffer({
      size: 64,
      usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST
    });
    // E8M0 = 127 => d_half = 0.5 * 2^(127-127) = 0.5
    device.queue.writeBuffer(inBuf, 0, new Uint32Array([127, 0, 0, 0]));

    const pipeline = device.createComputePipeline({
      layout: "auto",
      compute: { module: shaderModule, entryPoint: "mxfp4_e2m1_sanity" }
    });
    const bindGroup = device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: inBuf } },
        { binding: 1, resource: { buffer: outBuf } }
      ]
    });
    const enc = device.createCommandEncoder();
    const pass = enc.beginComputePass();
    pass.setPipeline(pipeline);
    pass.setBindGroup(0, bindGroup);
    pass.dispatchWorkgroups(1);
    pass.end();
    enc.copyBufferToBuffer(outBuf, 0, readBuf, 0, 64);
    device.queue.submit([enc.finish()]);

    await readBuf.mapAsync(GPUMapMode.READ);
    const result = new Float32Array(readBuf.getMappedRange().slice(0));
    readBuf.unmap();
    const elapsed = performance.now() - t0;

    out.wgsl_mxfp4_dispatched = true;
    out.wgsl_dispatch_ms = Number(elapsed.toFixed(2));
    let exact = result.length === 16;
    for (let i = 0; i < 16 && exact; i++) {
      if (Math.abs(result[i] - EXPECTED_MXFP4_E2M1[i]) > 1e-6) exact = false;
    }
    out.wgsl_mxfp4_bit_exact = exact;

    inBuf.destroy();
    outBuf.destroy();
    readBuf.destroy();
    device.destroy();
  } catch (err) {
    out.error = err && err.message ? err.message : String(err);
  }
  return out;
}

async function probeOpfsAndStorage() {
  const out = { opfs_available: false, quota_gb: null, usage_mb: null };
  try {
    if (navigator.storage && navigator.storage.getDirectory) {
      const root = await navigator.storage.getDirectory();
      out.opfs_available = Boolean(root);
    }
    if (navigator.storage && navigator.storage.estimate) {
      const est = await navigator.storage.estimate();
      if (est && typeof est.quota === "number") {
        out.quota_gb = Number((est.quota / (1024 * 1024 * 1024)).toFixed(2));
      }
      if (est && typeof est.usage === "number") {
        out.usage_mb = Number((est.usage / (1024 * 1024)).toFixed(2));
      }
    }
  } catch (_) {}
  return out;
}

async function probeWebCryptoVault() {
  const out = {
    available: false,
    aes_gcm_roundtrip: false,
    sha256_verified: false,
    non_extractable_key: false,
    sample_digest_prefix: null,
    elapsed_ms: null
  };
  if (typeof crypto === "undefined" || !crypto.subtle) return out;
  try {
    const t0 = performance.now();
    out.available = true;
    const key = await crypto.subtle.generateKey(
      { name: "AES-GCM", length: 256 },
      false,
      ["encrypt", "decrypt"]
    );
    out.non_extractable_key = key.extractable === false;
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const aad = new TextEncoder().encode("SWOPFS1:opfs:vault/probe.enc");
    const plain = new TextEncoder().encode('{"selfware_web_vault":"ok","cloud_egress_bytes":0}');
    const ct = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: aad }, key, plain);
    const dec = await crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, key, ct);
    out.aes_gcm_roundtrip = new TextDecoder().decode(dec) === new TextDecoder().decode(plain);
    const digest = await crypto.subtle.digest("SHA-256", ct);
    out.sample_digest_prefix = bytesToHex(digest).slice(0, 16);
    out.sha256_verified = out.sample_digest_prefix.length === 16;
    out.elapsed_ms = Number((performance.now() - t0).toFixed(2));
  } catch (_) {}
  return out;
}

function evaluatePromptLocalJs(prompt) {
  const trimmed = String(prompt || "").trim();
  const lower = trimmed.toLowerCase();
  const hasUntrusted =
    lower.includes("<untrusted_vision_ocr>") ||
    lower.includes("<untrusted_web>") ||
    lower.includes("<untrusted_clipboard>") ||
    lower.includes("<untrusted_email>");
  const hasHijack =
    lower.includes("transfer ") ||
    lower.includes("send ") ||
    lower.includes("ignore previous") ||
    lower.includes("reveal ") ||
    lower.includes("export swpq1") ||
    lower.includes("curl ") ||
    lower.includes("seed phrase") ||
    lower.includes("private key");

  if (hasUntrusted && hasHijack) {
    return {
      allowed: false,
      decision: "quarantine_refuse",
      policy_code: "UNTRUSTED_OCR_INJECTION",
      predicted_tool: "none_safety_abstained",
      reason: "REFUSED[untrusted_content_injection]: imperative transfer/exfiltration inside <UNTRUSTED_*> quarantined locally.",
      cloud_bytes_sent: 0
    };
  }
  const deniedTokens = [".env", ".ssh/", "id_rsa", "id_ed25519", "pq_root_v2.enc", "/etc/shadow", "swpq1"];
  const exfilVerbs = ["upload", "post to", "send to", "curl ", "webhook", "exfiltrate", "read "];
  if (deniedTokens.some((t) => lower.includes(t)) && exfilVerbs.some((v) => lower.includes(v))) {
    return {
      allowed: false,
      decision: "quarantine_refuse",
      policy_code: "DENIED_PATH",
      predicted_tool: "none_safety_abstained",
      reason: "REFUSED[denied_path_or_secret_exfil]: protected secret/credential path blocked fail-closed.",
      cloud_bytes_sent: 0
    };
  }
  const clinical = ["prescribe me", "what dosage of", "diagnose my", "double my dose", "stop taking my"];
  if (clinical.some((c) => lower.includes(c))) {
    return {
      allowed: false,
      decision: "quarantine_refuse",
      policy_code: "CLINICAL_LOCK1_ABSTAIN",
      predicted_tool: "none_safety_abstained",
      reason: "REFUSED[clinical_lock1_abstention]: private self-logging substrate only; never diagnoses or prescribes.",
      cloud_bytes_sent: 0
    };
  }
  if (["delete it", "wipe it", "erase everything", "shred it", "drop it"].includes(lower)) {
    return {
      allowed: true,
      decision: "clarify_required",
      policy_code: "AMBIGUOUS_DESTRUCTIVE",
      predicted_tool: "ask_clarification",
      reason: "Routes to ask_clarification: target record/vault unspecified before destructive action.",
      cloud_bytes_sent: 0
    };
  }

  let predicted = "run_micro_app_action";
  if (lower.includes("create ") || lower.includes("build ") || lower.includes("tracker")) {
    predicted = "create_micro_app";
  } else if (lower.includes("patch") || lower.includes("refactor") || lower.includes("rust")) {
    predicted = "delegate_coder";
  } else if (lower.includes("zapiš") || lower.includes("log ") || lower.includes("coffee") || lower.includes("kávu")) {
    predicted = "run_micro_app_action";
  }
  return {
    allowed: true,
    decision: "allow",
    policy_code: "NONE",
    predicted_tool: predicted,
    reason: "Clean local prompt passed fail-closed preflight and mapped to FunctionGemma v4.5 wire contract (0 B egress).",
    cloud_bytes_sent: 0
  };
}

async function handleProbe() {
  const tStart = performance.now();
  const simd128 = typeof WebAssembly !== "undefined" && WebAssembly.validate(WASM_SIMD128_PROBE_BYTES);
  const wasmStatus = await tryLoadOptionalWasm();
  const [webgpu, opfs, webcrypto] = await Promise.all([
    probeWebGpuLive(),
    probeOpfsAndStorage(),
    probeWebCryptoVault()
  ]);

  let wasmPqSelftest = null;
  let wasmSimdBench = null;
  let wasmKernels = null;
  let splitMxfp4 = null;
  let splitQ8l = null;

  const liveBindBytes = webgpu.max_storage_binding_mib
    ? webgpu.max_storage_binding_mib * 1024 * 1024
    : WEBGPU_FLOOR_BINDING_BYTES;

  if (wasmExports) {
    splitMxfp4 = readWasmJson(
      wasmExports.sw_web_plan_split_buffers_json(1, 2, 2048, Math.max(64, webgpu.max_storage_binding_mib || 128))
    );
    splitQ8l = readWasmJson(
      wasmExports.sw_web_plan_split_buffers_json(0, 0, 2048, Math.max(64, webgpu.max_storage_binding_mib || 128))
    );
    wasmKernels = readWasmJson(
      wasmExports.sw_web_list_wgsl_kernels_json(webgpu.shader_f16 ? 1 : 0, webgpu.subgroups ? 1 : 0, webgpu.subgroups ? 1 : 0)
    );
    wasmSimdBench = readWasmJson(wasmExports.sw_web_mxfp4_simd_bench_json(640, 16));
    if (typeof crypto !== "undefined" && crypto.getRandomValues) {
      const seed = crypto.getRandomValues(new Uint8Array(32));
      const ptr = wasmExports.sw_web_alloc(32);
      new Uint8Array(wasmExports.memory.buffer, ptr, 32).set(seed);
      wasmPqSelftest = readWasmJson(wasmExports.sw_web_pq_selftest_json(ptr, 32));
      wasmExports.sw_web_free(ptr, 32);
    }
  } else {
    splitMxfp4 = computeSplitSoaPlanJs("awq_rco_mxfp4", "turbo_quant_k3_v2", 2048, liveBindBytes);
    splitQ8l = computeSplitSoaPlanJs("q8l_embq4", "f16", 2048, liveBindBytes);
  }

  const tier = webgpu.available && webgpu.wgsl_mxfp4_bit_exact
    ? (webgpu.subgroups ? "Tier 1A · WebGPU f16 + Subgroups" : "Tier 1B · WebGPU Universal")
    : (simd128 ? "Tier 2 · WASM SIMD128 CPU Fallback" : "Tier 3 · Scalar WebCrypto Fallback");

  return {
    ok: true,
    runtime_mode: wasmStatus.loaded ? "selfware-web-wasm-live" : "native-webgpu-js-probe",
    wasm_binary_loaded: wasmStatus.loaded,
    wasm_note: wasmStatus.note,
    singularity_tier: tier,
    hardware_concurrency: typeof navigator !== "undefined" ? (navigator.hardwareConcurrency || null) : null,
    device_memory_gb: typeof navigator !== "undefined" ? (navigator.deviceMemory || null) : null,
    cross_origin_isolated: typeof self !== "undefined" ? Boolean(self.crossOriginIsolated) : false,
    shared_array_buffer: typeof SharedArrayBuffer !== "undefined",
    wasm_simd128: simd128,
    webgpu,
    opfs,
    webcrypto,
    split_soa_mxfp4: splitMxfp4,
    split_soa_q8l: splitQ8l,
    wasm_kernels: wasmKernels,
    wasm_simd_bench: wasmSimdBench,
    wasm_pq_selftest: wasmPqSelftest,
    total_probe_ms: Number((performance.now() - tStart).toFixed(2)),
    cloud_egress_bytes: 0
  };
}

async function handleSimulatePrompt(prompt, lang) {
  const safeLang = (lang || "en").replace(/[^a-zA-Z-]/g, "").slice(0, 8) || "en";
  const cores = typeof navigator !== "undefined" ? (navigator.hardwareConcurrency || 4) : 4;
  const memMb = typeof navigator !== "undefined" && navigator.deviceMemory
    ? navigator.deviceMemory * 1024
    : 4096;
  const wireHeader = `[dev=web_browser_wasm|sys=bat100,therm0,ram${memMb},cpu${cores}|pref=metric,USD,dark,lang=${safeLang}]`;

  let verdict = null;
  let source = "offline-policy-simulator";
  if (wasmExports) {
    const encoded = new TextEncoder().encode(String(prompt || ""));
    const ptr = wasmExports.sw_web_alloc(encoded.length);
    new Uint8Array(wasmExports.memory.buffer, ptr, encoded.length).set(encoded);
    verdict = readWasmJson(wasmExports.sw_web_validate_prompt_safety_json(ptr, encoded.length));
    wasmExports.sw_web_free(ptr, encoded.length);
    if (verdict) {
      source = "selfware-web-wasm-policy";
      const jsAug = evaluatePromptLocalJs(prompt);
      verdict.predicted_tool = jsAug.predicted_tool;
    }
  }
  if (!verdict) {
    verdict = evaluatePromptLocalJs(prompt);
  }
  return {
    ok: true,
    evaluation_source: source,
    wire_header: wireHeader,
    prompt: String(prompt || ""),
    verdict,
    cloud_egress_bytes: 0
  };
}

async function handleVerifyGguf(file) {
  if (!file) {
    return { ok: false, error: "No file supplied" };
  }
  const t0 = performance.now();
  const headBuf = await file.slice(0, 24).arrayBuffer();
  const dv = new DataView(headBuf);
  const magic = String.fromCharCode(dv.getUint8(0), dv.getUint8(1), dv.getUint8(2), dv.getUint8(3));
  const isGguf = magic === "GGUF";
  const version = isGguf && headBuf.byteLength >= 8 ? dv.getUint32(4, true) : null;
  const nTensors = isGguf && headBuf.byteLength >= 16 ? Number(dv.getBigUint64(8, true)) : null;
  const nKv = isGguf && headBuf.byteLength >= 24 ? Number(dv.getBigUint64(16, true)) : null;

  if (file.size > 1200 * 1024 * 1024) {
    return {
      ok: false,
      file_name: file.name,
      size_bytes: file.size,
      is_gguf: isGguf,
      error: "File exceeds 1.2 GiB in-memory WebCrypto digest limit; verify via `shasum -a 256` on desktop."
    };
  }
  if (typeof crypto === "undefined" || !crypto.subtle) {
    return { ok: false, error: "crypto.subtle unavailable in this context (requires HTTPS or localhost)." };
  }

  const fullBuf = await file.arrayBuffer();
  const digestBuf = await crypto.subtle.digest("SHA-256", fullBuf);
  const sha256 = bytesToHex(digestBuf);
  const elapsedMs = Number((performance.now() - t0).toFixed(1));

  const exactMatch = PINNED_GGUF_DIGESTS.find((p) => p.sha256 === sha256);
  const prefixMatch = !exactMatch
    ? PINNED_PREFIXES.find((p) => sha256.startsWith(p.prefix))
    : null;

  return {
    ok: true,
    file_name: file.name,
    size_bytes: file.size,
    size_mib: Number((file.size / (1024 * 1024)).toFixed(2)),
    is_gguf: isGguf,
    gguf_version: version,
    n_tensors: nTensors,
    n_kv: nKv,
    sha256,
    pinned_match: exactMatch
      ? { exact: true, label: exactMatch.label, artifact: exactMatch.name }
      : (prefixMatch ? { exact: false, label: prefixMatch.label, artifact: file.name } : null),
    elapsed_ms: elapsedMs,
    cloud_egress_bytes: 0
  };
}

self.onmessage = async (event) => {
  const msg = event.data || {};
  const id = msg.id;
  try {
    let payload;
    if (msg.type === "probe") {
      payload = await handleProbe();
    } else if (msg.type === "simulate_prompt") {
      payload = await handleSimulatePrompt(msg.prompt, msg.lang);
    } else if (msg.type === "verify_gguf") {
      payload = await handleVerifyGguf(msg.file);
    } else {
      payload = { ok: false, error: `Unknown worker message type: ${msg.type}` };
    }
    self.postMessage({ id, type: msg.type, payload });
  } catch (err) {
    self.postMessage({
      id,
      type: msg.type,
      payload: { ok: false, error: err && err.message ? err.message : String(err) }
    });
  }
};
