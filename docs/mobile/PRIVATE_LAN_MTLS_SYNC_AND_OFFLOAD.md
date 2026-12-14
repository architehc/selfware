# Zero-Cloud Private-LAN mTLS Device-to-Device Sync & Distributed Local Offload

**Status:** Canonical Protocol & Security Architecture (`release/v0.9.17-mobile`)  
**Runtime Engine:** Pure-Rust `crates/selfware-mobile/src/lan_mtls_sync.rs` (zero new Cargo dependencies)  
**Protocol Auditor:** Stdlib-only `scripts/verify_lan_mtls_sync_protocol.py` + `scripts/tests/test_lan_mtls_sync_protocol.py`  
**Privacy & Safety North Star:** Strictly **`0 B` internet/WAN cloud egress** (`wan_egress_bytes == 0`) · Explicit opt-in **RFC-1918 + loopback only** airlock · **mTLS SHA-256 certificate pinning** + **`ML-KEM-768` / `X25519` hybrid** key agreement · Replay-proof monotonic nonces · Least-privilege per-peer capability scopes · Unconditional **`L3_BURNABLE` sync refusal** (`sync_blocked_burnable = true`) · Unconditional **`tx_allowed = false`** RTL-SDR RX-only lock.

> **Honest Status Notice (`AGENTS.md` Rule 3):** This specification is backed today by the verified pure-Rust protocol/policy/airlock/envelope engine in `crates/selfware-mobile/src/lan_mtls_sync.rs` and the bit-exact Python stdlib verifier in `scripts/verify_lan_mtls_sync_protocol.py` (enforcing strict RFC-1918 + loopback IP allowlisting, IPv4-mapped IPv6 unwrapping, IMDS/TEST-NET/CGNAT/link-local/WAN blocking, constant-time SHA-256 certificate pin verification, PQ hybrid enforcement, deterministic SHA-256 Merkle roots, `L3_BURNABLE` sync refusal, replay-nonce monotonicity, and RTL-SDR `tx_allowed == false` invariants). Native OS mTLS socket framing, Bonjour/NSD discovery UI, and TLS 1.3 handshake bindings consume these verified Rust contracts and must never bypass them.

---

## 1. Mission: Two Sovereign Workflows with `0 B` Cloud Egress

Selfware defaults to `PrivacyMode::SovereignDeviceOnly` (`0 B` network egress of any kind). When a user **explicitly opts into Private LAN Pairing** (`AllowPrivateLanPairing`) and completes an in-person QR + Short Authentication String (SAS) pairing ceremony between their own devices on their own Wi-Fi / LAN, Selfware unlocks two high-leverage sovereign workflows with **strictly `0 B` internet/WAN cloud egress**:

1. **Workflow A — Encrypted Vault & Micro-App Delta Sync (`Phone <-> Mac <-> iPad`)**
   - Synchronizes `CANONICAL.md`, CRM deals, permanent automations (`AUTOMATION.json` / `PIPELINE.md`), personal notes, UI style packs, and post-quantum `ML-DSA-65` signed receipts across the user's own devices over pinned local Wi-Fi mTLS.
   - Uses content-addressed **deterministic SHA-256 Merkle-tree diffing** + **Hybrid Logical Clock (HLC) CRDT delta chunks** so only missing encrypted records cross the LAN, with zero cloud relay, zero third-party sync account, and zero key escrow.
   - **`L3_BURNABLE` Hard Quarantine:** Burnable confidant notes, ephemeral clinical/health consult audio/transcripts, burnable camera/video captures, and scratch RAM buffers are **never** eligible for LAN sync (`sync_blocked_burnable = true`, `0 B` transmitted, excluded before Merkle tree construction).

2. **Workflow B — Local LAN Hardware & Heavy AI Offload (`Phone <-> Home Mac / Desktop / Raspberry Pi`)**
   - **USB RTL-SDR IQ Streaming (`RtlSdrRxStream`):** Phone streams receive-only RF IQ samples (`24–1766 MHz`) from an RTL-SDR dongle plugged into a home Mac or attic Raspberry Pi over pinned private-LAN mTLS. Enforces **`tx_allowed == false` unconditionally** (`RF1` receive-only hardware lock) and quarantines decoded RF packets inside `<UNTRUSTED_SENSOR_PAYLOAD>` (`EXP2`).
   - **Heavy Local AI Inference Offload (`LanModelOffload`):** A 4–8 GB phone offloads heavy reasoning, coding, transcription, or multimodal VLM workloads to the user's own home Mac Studio / desktop Selfware node over pinned RFC-1918 mTLS:
     - **`32B` Local Coding Node (`LfmCoderLan`):** Heavy repository refactors, multi-file verification, and 32B coding models running locally on your Mac/workstation GPU.
     - **`Whisper-Large-v3-Turbo` (`WhisperLargeV3Turbo`):** High-accuracy multilingual long-form speech transcription offloaded to desktop Apple Silicon / CUDA (decoded transcripts remain quarantined in `<UNTRUSTED_AUDIO_TRANSCRIPT>`).
     - **`MedGemma-E4B` / Multimodal Vision (`VisionVlmLan`):** Heavy multimodal vision/clinical prep inference for phones below the local `>= 4200 MiB` RAM floor, carrying mandatory HAI-DEF non-diagnostic acknowledgement and refusing `L3_BURNABLE` inputs off-device.

```mermaid
flowchart LR
    subgraph PHONE["Sovereign Mobile Device (iPhone / Android)"]
        VAULT["AES-256-GCM Vault\nCANONICAL.md · CRM · Notes\nAutomations · Style Packs · PQ Receipts"]
        BURN["L3_BURNABLE RAM Isolation\n(sync_blocked_burnable = true\nNEVER Enters Sync or Offload)"]
        AIRLOCK["Private-LAN mTLS Airlock\nRFC-1918 + Loopback Allowlist\nCert SHA-256 Pin · ML-KEM-768+X25519\nMonotonic Replay Nonce · 0 B WAN"]
        VAULT -->|"CRDT / Merkle Chunks\n(L0 / L1 / L2 Only)"| AIRLOCK
        BURN -.->|"HARD REFUSAL\n0 B Transmitted"| AIRLOCK
    end

    subgraph LAN["Private Home Wi-Fi / LAN Only (RFC-1918 · 0 B WAN)"]
        MAC["Home Mac / Desktop Selfware Node\n192.168.1.42:8443 (Pinned mTLS)\nScopes: VaultDeltaSync + LanModelOffload\n32B Coder · Whisper-Large-v3-Turbo · MedGemma-E4B"]
        IPAD["Personal iPad Selfware Node\n192.168.1.58:8443 (Pinned mTLS)\nScope: VaultDeltaSync Only"]
        RPI["Attic Raspberry Pi RTL-SDR Bridge\n10.0.0.25:8443 (Pinned mTLS)\nScope: RtlSdrRxStream Only\ntx_allowed = false · 24-1766 MHz"]
    end

    subgraph BLOCKED["Hard-Denied SSRF & WAN Boundary (0 B)"]
        WAN["Public WAN IPs & Hostnames\nIMDS 169.254.0.0/16 · ::ffff:169.254.169.254\nfe80::/10 · RFC 5737 TEST-NET · CGNAT 100.64/10"]
    end

    AIRLOCK <-->|"mTLS + PQ Hybrid\nDelta Sync & AI Offload"| MAC
    AIRLOCK <-->|"mTLS + PQ Hybrid\nDelta Sync Only"| IPAD
    AIRLOCK <-->|"mTLS + PQ Hybrid\nRX-Only IQ Stream"| RPI
    AIRLOCK -.->|"FAIL-CLOSED REJECT\n0 B Egress"| WAN
```

---

## 2. Hard SSRF & Network Airlock Rules (Sweeping the RFC 5737 `is_private` Bug Class)

### 2.1 Positive Allowlist (Explicit Opt-In Only)

When Private LAN Pairing is **disabled** (`PrivacyMode::SovereignDeviceOnly`, the default), **all** LAN pairing, sync, and offload requests fail closed (`LanPairingDisabled`).

When Private LAN Pairing is **explicitly opted in** (`pairing_opted_in == true`), `validate_private_lan_ip(host)` enforces a strict **positive CIDR allowlist** of canonical IP literals ONLY:

| Permitted Range | Address Class (`LanAddrClass`) | Intended Sovereign Use |
| :--- | :--- | :--- |
| `10.0.0.0/8` | `Rfc1918Ipv4` | Private home/studio RFC-1918 Class A LAN |
| `172.16.0.0/12` (`172.16.0.0`–`172.31.255.255`) | `Rfc1918Ipv4` | Private home/studio RFC-1918 Class B LAN |
| `192.168.0.0/16` | `Rfc1918Ipv4` | Private home/studio RFC-1918 Class C LAN |
| `127.0.0.0/8` | `LoopbackIpv4` | On-device loopback, iOS/Android simulator, USB-tethered local tunnel |
| `::1` | `LoopbackIpv6` | On-device IPv6 loopback |

Transport URIs MUST use `mtls://` or `https://` (or bare pinned IP + port defaulting to mTLS). Cleartext `http://`, `ws://`, `ftp://`, or missing/zero ports are rejected fail-closed.

### 2.2 Hard-Deny SSRF & Smuggling Ranges

Every address outside the 5 explicit allowlist entries above is **unconditionally denied** with a structured, auditable error variant (never an untyped 500 or generic warning):

| Denied Range / Attack Vector | Example Input | Error Classification | Failure Mode Prevented |
| :--- | :--- | :--- | :--- |
| **Cloud Metadata / IPv4 Link-Local** (`169.254.0.0/16`) | `169.254.169.254`, `169.254.10.20` | `CloudMetadataImdsBlocked` | AWS/GCP/Azure/DigitalOcean IMDS credential theft |
| **AWS IPv6 IMDS** (`fd00:ec2::254`) | `fd00:ec2::254`, `[fd00:ec2::254]:8443` | `CloudMetadataImdsBlocked` | AWS Nitro IPv6 instance metadata SSRF |
| **IPv4-Mapped IPv6** (`::ffff:0:0/96`) | `::ffff:169.254.169.254`, `::ffff:203.0.113.10`, `::ffff:8.8.8.8`, `::ffff:192.168.1.50` | Unwrapped FIRST (`CloudMetadataImdsBlocked` / `Rfc5737TestNetBlocked` / `PublicWanOrHostnameBlocked`), then `Ipv4MappedIpv6Blocked` | Dual-stack parser bypasses & TLS SAN/IP mismatch smuggling |
| **Deprecated IPv4-Compatible IPv6** (`::a.b.c.d`) | `::169.254.169.254`, `::a9fe:a9fe` | Unwrapped & blocked (`CloudMetadataImdsBlocked` / `UnspecifiedOrReservedBlocked`) | Legacy IPv6-to-IPv4 SSRF evasion |
| **IPv6 Link-Local** (`fe80::/10`, with or without `%zone`) | `fe80::1`, `fe80::1%en0`, `febf::cafe` | `Ipv6LinkLocalBlocked` | Link-local neighbor spoofing & zone-ID parser differentials |
| **RFC 5737 Documentation / TEST-NET** (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`) | `192.0.2.1`, `198.51.100.42`, `203.0.113.99` | `Rfc5737TestNetBlocked` | **Python `ipaddress.is_private` quirk** (see §2.3!) |
| **Shared / Carrier-Grade NAT** (`100.64.0.0/10`) | `100.64.0.1`, `100.100.100.200` | `CgnatBlocked` | ISP CGNAT lateral exposure & Alibaba Cloud IMDS (`100.100.100.200`) |
| **Multicast & Broadcast** (`224.0.0.0/4`, `255.255.255.255`, `ff00::/8`) | `224.0.0.251`, `255.255.255.255`, `ff02::1` | `MulticastOrBroadcastBlocked` | Broadcast reflection & unpinned multicast leakage |
| **Unspecified, Benchmark, Reserved, IPv6 ULA/NAT64/6to4/Teredo** | `0.0.0.0`, `::`, `192.0.0.1`, `198.18.0.1`, `240.0.0.1`, `fc00::1`, `64:ff9b::169.254.169.254`, `2002:a9fe:a9fe::1` | `UnspecifiedOrReservedBlocked` | Loopback-via-`0.0.0.0`, NAT64/6to4 translation bypasses |
| **Public WAN IPs & All Hostnames** | `8.8.8.8`, `1.1.1.1`, `2606:4700:4700::1111`, `api.openai.com`, `evil.com`, `mac.local` | `PublicWanOrHostnameBlocked` | DNS rebinding (`A` record flip to WAN/IMDS) & cloud egress |
| **Non-Canonical IP Obfuscation & Authority Smuggling** | `012.0.0.1`, `0xa9fea9fe`, `2852039166`, `mtls://192.168.1.10@169.254.169.254:8443`, BiDi/control chars | `MalformedEndpoint` | `inet_aton` octal/hex/decimal SSRF & URL authority spoofing |

### 2.3 Why `ipaddress.IPv4Address.is_private` Is Banned (`AGENTS.md` Rule 5 Sweep)

In Python 3.9–3.12+, `ipaddress.IPv4Address.is_private` implements IANA's "not globally reachable" table rather than RFC-1918 private LAN space. Specifically:
- In **Python 3.9** (standard macOS / older CI runners), `ipaddress.ip_address("169.254.169.254").is_private` returns **`True`** (admitting AWS/GCP/Azure IMDS!).
- Across **Python 3.9, 3.10, 3.11, and 3.12+**, RFC 5737 documentation ranges (`192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24`), unspecified `0.0.0.0/8`, benchmark `198.18.0.0/15`, IETF protocol `192.0.0.0/24`, and reserved `240.0.0.0/4` return **`is_private == True`**!
- Worse, a naive guard written as `ip.is_private and not ip.is_link_local and not ip.is_loopback` **still silently admits** `203.0.113.45`, `192.0.2.1`, `198.51.100.77`, `0.0.0.0`, `198.18.0.1`, and `240.0.0.1`.

Therefore, **both** `crates/selfware-mobile/src/lan_mtls_sync.rs` (Rust) and `scripts/verify_lan_mtls_sync_protocol.py` (Python) prohibit relying on `.is_private` for allowlisting. Both implementations explicitly enumerate:
- `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16` (strict RFC-1918 IPv4), and
- `127.0.0.0/8`, `::1` (explicit loopback),

with IPv4-mapped IPv6 unwrapped first before deny classification, and reject every other IP literal or hostname fail-closed.

---

## 3. Mutual TLS Pinning, Post-Quantum Hybrid Key Agreement & Replay Defense

### 3.1 Pairing Ceremony & `LanPeerTrustPin`

Every paired LAN device has an immutable local `LanPeerTrustPin` sealed inside the hardware-backed vault (`crates/selfware-mobile/src/vault.rs`):

1. **Out-of-Band Pairing:** The Mac/iPad/Pi displays a pairing QR payload containing its canonical RFC-1918 IP + port, `peer_id`, SHA-256 X.509 certificate fingerprint (`64` lowercase hex chars), `ML-DSA-65` verifying-key SHA-256 fingerprint, and requested capability scopes.
2. **Short Authentication String (SAS) Verification:** Both screens display a deterministic 6-digit / 4-word SAS derived from `SHA-256("selfware:lan-sas:v1:" || sort(cert_a, cert_b))`. The user confirms both match before the pin is stored.
3. **Constant-Time Pin Verification:** Every subsequent connection runs `LanPeerTrustPin::verify_handshake(...)`, comparing the presented peer TLS leaf certificate SHA-256 against `cert_sha256_pin` in constant time (`constant_time_eq` in Rust; `hmac.compare_digest` in Python). All-zero pins, wrong lengths, or single-bit mismatches fail closed (`CertPinMismatch`).

### 3.2 Hybrid Post-Quantum Session Key Agreement (`ML-KEM-768` + `X25519`)

Local Wi-Fi traffic is vulnerable to passive "harvest-now, decrypt-later" capture by compromised routers or nearby observers. Therefore:
- Every paired peer pin sets `pq_hybrid_kem_required = true` by default.
- Session establishment combines a **NIST FIPS 203 `ML-KEM-768`** shared secret (`32 B`, reusing `crates/selfware-mobile/src/pq_identity.rs`) with an ephemeral **`X25519`** ECDH shared secret (`32 B`) into a domain-separated transcript binding:
  ```text
  session_id = SHA-256(
      "selfware:lan-mtls:v1:ml-kem-768+x25519:" ||
      sort(local_cert_sha256, peer_cert_sha256) ||
      session_epoch_be64 ||
      ml_kem_768_shared_secret_32 ||
      x25519_shared_secret_32
  )
  ```
- Classical-only downgrade attempts when `pq_hybrid_kem_required == true` fail closed (`PqHybridRequired`), and all-zero shared secrets are rejected.

### 3.3 Replay-Proof Monotonic Nonces (`PeerReplayGuard`)

Every sync envelope and offload request carries `(peer_id, session_epoch, sequence_nonce)`:
- `sequence_nonce == 0` is always rejected.
- `session_epoch` MUST match the pinned peer's active `session_epoch` (key rotation increments `session_epoch` and resets the nonce counter cleanly without replay overlap).
- Within a `(peer_id, session_epoch)`, `sequence_nonce` MUST be strictly monotonic (`received_nonce > last_accepted_nonce`). Duplicate or regressed nonces fail closed (`ReplayNonceRejected`).
- **Critical Anti-DoS Ordering:** The replay watermark is **only advanced AFTER** certificate pin, PQ hybrid, capability scope, `L3_BURNABLE`, `wan_egress_bytes == 0`, and Merkle root / payload integrity checks all succeed — ensuring forged or corrupted frames can never jump the watermark and lock out legitimate traffic.

```mermaid
sequenceDiagram
    participant Phone as "Phone (Initiator)"
    participant Guard as "Airlock & PeerReplayGuard"
    participant Mac as "Home Mac (192.168.1.42:8443)"

    Phone->>Guard: "1. validate_private_lan_ip(192.168.1.42)"
    Guard-->>Phone: "OK (Rfc1918Ipv4 · 0 B WAN)"
    Phone->>Mac: "2. mTLS 1.3 ClientHello + ML-KEM-768 / X25519 Hybrid"
    Mac-->>Phone: "3. Peer X.509 Cert + ML-KEM-768 Ciphertext + X25519 Share"
    Phone->>Guard: "4. verify_handshake(cert_sha256, pq_hybrid=true, scope)"
    Guard-->>Phone: "OK (Constant-Time Pin Match + Scope Granted)"
    Phone->>Phone: "5. Partition L3_BURNABLE (sync_blocked_burnable=true)"
    Phone->>Mac: "6. SyncDeltaEnvelope (Merkle Root, Nonce=N, wan_egress=0)"
    Mac->>Mac: "7. Verify Pin + Scope + Non-Burnable + Merkle + Nonce > Last"
    Mac-->>Phone: "8. ML-DSA-65 Signed Ack Receipt (wan_egress=0)"
```

### 3.4 Least-Privilege Per-Peer Capability Scopes

Every peer pin enumerates an explicit non-empty set of `LanCapabilityScope` grants:

| Scope (`LanCapabilityScope`) | Allowed Operations | Explicitly Denied Operations |
| :--- | :--- | :--- |
| `VaultDeltaSync` | Exchange encrypted `SyncDeltaEnvelope` chunks (`L0`/`L1`/`L2` only; `L3_BURNABLE` always blocked) | Running AI model inference; opening RTL-SDR IQ streams |
| `LanModelOffload` | Submit `WhisperLargeV3Turbo`, `LfmCoderLan`, or `VisionVlmLan` offload jobs | Reading/writing vault CRDT deltas; opening RTL-SDR IQ streams |
| `RtlSdrRxStream` | Stream receive-only RTL-SDR IQ samples (`24–1766 MHz`, `tx_allowed == false`) | Reading/writing vault CRDT deltas; running AI model offload; ANY RF transmission (`tx_allowed == true`) |

Example: an attic Raspberry Pi paired strictly with `[RtlSdrRxStream]` can **never** request `CANONICAL.md`, CRM deals, or PQ receipts, even if compromised on the local LAN.

---

## 4. Workflow A: Encrypted Vault & Micro-App CRDT / Merkle Delta Sync

### 4.1 Record Privacy Tiers & `L3_BURNABLE` Non-Syncability

| Privacy Tier (`RecordPrivacyTier`) | Examples | LAN Sync Eligible? | `sync_blocked_burnable` |
| :--- | :--- | :--- | :--- |
| `L0PublicWorkspace` | UI style packs, layout templates, non-sensitive app schemas | Yes (with `VaultDeltaSync` scope) | `false` |
| `L1PersonalEncrypted` | `CANONICAL.md`, CRM deals, automations, notes, PQ-signed receipts | Yes (with `VaultDeltaSync` scope) | `false` |
| `L2SensitiveClinicalOrFinance` | Encrypted personal finance ledgers, saved clinical prep timelines | Yes to user's own pinned LAN nodes (encrypted E2E, `VaultDeltaSync` scope) | `false` |
| **`L3Burnable` (`L3_BURNABLE`)** | Burnable confidant notes, ephemeral doctor-visit audio/transcripts, burnable camera/video captures, RAM scratchpads | **NEVER (`0 B` transmitted)** | **`true` (hard refusal)** |

Calling `SyncDeltaEnvelope::build(...)` with any `L3Burnable` chunk (or any chunk flagged `sync_blocked_burnable = true`) returns `Err(LanSyncError::BurnableRecordSyncRefused)`. Callers use `filter_burnable_records(...)` prior to envelope construction to separate syncable chunks from `L3_BURNABLE` records while emitting auditable `BurnableSyncBlockReceipt` records (`sync_blocked_burnable = true`, `synced_bytes = 0`).

### 4.2 Deterministic SHA-256 Merkle Tree & CRDT Conflict Resolution

1. **Deterministic Leaf Hash:** Each `SyncDeltaChunk` hashes with domain separation:
   ```text
   leaf_hash = SHA-256(
       "selfware:merkle:leaf:v1:" || record_id || "|" || kind || "|" ||
       privacy_tier || "|" || hlc_timestamp_ms || "|" || ciphertext_sha256
   )
   ```
2. **Pairwise Binary Merkle Root:**
   - Empty chunk list -> `SHA-256("selfware:merkle:empty:v1")`.
   - Non-empty chunk list -> iteratively pair `(left, right)` (duplicating the trailing node when odd) via `SHA-256("selfware:merkle:node:v1:" || left_hex || ":" || right_hex)` until a single 32-byte lowercase hex `merkle_root_sha256` remains.
   - Both Rust (`crates/selfware-mobile/src/lan_mtls_sync.rs`) and Python (`scripts/verify_lan_mtls_sync_protocol.py`) implement this **exact** specification with bit-for-bit identical digests.
3. **Deterministic CRDT Merge Semantics:**
   - Document/record chunks (`CanonicalMarkdown`, `CrmDealRecord`, `AutomationGraph`, `PersonalNote`, `StylePack`) resolve concurrent offline edits via Hybrid Logical Clock `(hlc_timestamp_ms, ciphertext_sha256)` deterministic tie-breaking (strictly commutative, associative, and idempotent across Phone, Mac, and iPad).
   - Receipt logs (`PqSignedReceipt`) are append-only grow-only sets (G-Sets) verified against `ML-DSA-65` verifying keys.
   - All received deltas are verified before atomic persistence (`atomic_write_file_confined`) with pre-sync snapshots retained for 1-tap rollback.

---

## 5. Workflow B: Local LAN Hardware & Heavy AI Offload

### 5.1 Supported Offload Workloads (`LanOffloadWorkload`)

| Workload Variant | Required Scope | Target Peer Hardware | Hard Safety & Quarantine Invariants |
| :--- | :--- | :--- | :--- |
| `WhisperLargeV3Turbo` | `LanModelOffload` | Home Mac / Desktop GPU | `1..=3600 s` bounded audio; `L3_BURNABLE` audio refused off-device; returned transcript tagged `<UNTRUSTED_AUDIO_TRANSCRIPT>` |
| `LfmCoderLan` | `LanModelOffload` | Home Mac Studio / 32B Coding Node | Non-empty `model_id` (e.g., `qwen2.5-coder-32b-q4` / `lfm-coder-32b`); `128..=131_072` ctx; `1..=32_768` max output tokens; `0 B` WAN |
| `VisionVlmLan` | `LanModelOffload` | Home Mac / Desktop (`MedGemma-E4B` / VLM) | `1..=16` image tiles; `L3_BURNABLE` captures refused off-device; MedGemma requests require explicit HAI-DEF `non_diagnostic_disclaimer_ack == true` |
| `RtlSdrRxStreamOnly` | `RtlSdrRxStream` | Home Mac / Raspberry Pi USB RTL-SDR | **`tx_allowed == false` unconditionally** (`RtlSdrTxForbidden` if `true`); `24 <= center_freq_mhz <= 1766` (`RF1`); `225_001..=3_200_000 Hz` sample rate; decoded RF tagged `<UNTRUSTED_SENSOR_PAYLOAD>` (`EXP2`) |

### 5.2 Honest Zero-WAN Telemetry

Every `SyncDeltaEnvelope`, `SyncVerificationReceipt`, `LanOffloadRequest`, and `LanOffloadAuthorization` explicitly carries:
- `wan_egress_bytes: u64` — **must equal `0`** (`WanEgressViolation` fail-closed otherwise).
- `lan_bytes_transferred` / `lan_payload_bytes: u64` — honestly tracks local private-LAN bytes so privacy dashboards distinguish local Wi-Fi transfer from `0 B` internet/cloud egress (`AGENTS.md` Rule 3).

---

## 6. Verification Matrix

| Layer | File | What Is Verified |
| :--- | :--- | :--- |
| **Pure-Rust Engine** | `crates/selfware-mobile/src/lan_mtls_sync.rs` | RFC-1918 + loopback allowlist, IPv4-mapped IPv6 unwrapping, IMDS/TEST-NET/CGNAT/link-local/WAN/smuggling rejection, constant-time cert pinning, `ML-KEM-768 + X25519` hybrid gate, scope isolation, `L3_BURNABLE` refusal, SHA-256 Merkle root verification, replay-nonce monotonicity, RTL-SDR `tx_allowed=false` + band bounds, `wan_egress_bytes == 0`, serde roundtrips |
| **Python Stdlib Auditor** | `scripts/verify_lan_mtls_sync_protocol.py` | Bit-exact mirror of every Rust rule without relying on Python `ip.is_private`, cross-language Merkle digest parity, CLI `--self-test --json` artifact & protocol audit |
| **Bare-Venv Unit Suite** | `scripts/tests/test_lan_mtls_sync_protocol.py` | 18+ stdlib-only tests run in `python3 -m venv --without-pip` covering RFC-1918 allowlist, Python 3.9 `is_private` RFC 5737 / IMDS trap, IPv4-mapped IPv6, link-local, WAN, cert pin mismatch, PQ downgrade, scope isolation, `L3_BURNABLE` refusal, RTL-SDR `tx_allowed=false`, replay-nonce rejection, and CLI audit |
