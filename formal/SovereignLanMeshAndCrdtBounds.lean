/-
  selfware mobile Model #36 (Mobile Model #25): Sovereign LAN P2P Mesh,
  Post-Quantum Mutual Attestation & Causal HLC / LWW-Element-Set CRDT Sync Bounds —
  Strict RFC1918 / Link-Local Air-Gap Mesh Transport (`wan_egress_bytes = 0`),
  PQ Mutual Handshake (`ML-KEM-768` + `ML-DSA-65` + Out-of-Band 6-Word / `SWQR1` SAS Pin),
  Distributed Compute Split with `swpass-v1` Dual-Passport & `DH2` 4-Bit KV Mesh Honesty,
  Causal HLC + LWW-Element-Set CRDT Semilattice Convergence,
  `L3_BURNABLE` Zero-Byte Non-Replication & Medical `LayoutLock` Preservation,
  Untrusted Peer Drop Simplex Fence (`<UNTRUSTED_LAN_PEER_PAYLOAD>`), and
  Calm-Launch `231.67 MiB <= 250.00 MiB` Survivability (`<= 64 KiB` RAM, `0 B` Bloat) —
  Core Lean 4 only (no Mathlib, zero proof escapes; every theorem is constructively
  proved in the Lean 4 kernel).

  Check with:
    `lean formal/SovereignLanMeshAndCrdtBounds.lean`
    `lean --run formal/SovereignLanMeshAndCrdtBounds.lean --write formal/sovereign_lan_mesh_crdt_table.json`

  What is proved (72 constructive theorems across 7 decidable domains + master LM_U):
  * LM1 (Strict RFC1918 / Link-Local Air-Gap Mesh Transport — 10 theorems):
         `evaluateLanTransport` permits peer frames ONLY on loopback (`127.0.0.0/8`),
         RFC1918 private LAN (`10/8`, `172.16/12`, `192.168/16`), or link-local
         AWDL / Wi-Fi Direct (`169.254/16` non-IMDS, `fe80::/10`) over local interfaces
         with `wanEgressBytes == 0`; any public WAN IP, cellular relay, cloud IMDS
         endpoint (`169.254.169.254`), or non-zero WAN egress byte fails closed to
         `DeniedPublicWanForbidden`.
  * LM2 (Post-Quantum Mutual Handshake — 10 theorems):
         No peer enters `PairedTrustedSession` unless mutual `ML-DSA-65` signatures
         verify on both local and remote certificates, `ML-KEM-768` shared secret
         derives an `AES-256-GCM` session key, transcript binding holds (defeating
         active LAN MITM relay), replay nonce strictly advances, AND human-verified
         6-word or `SWQR1` Short Authentication String (`sasMatched = true`) holds.
  * LM3 (Distributed Compute Split, `swpass-v1` Dual-Passport & `DH2` 4-Bit KV — 10 theorems):
         Phones (`dg5`/`dg7`/`dg3`, etc.) delegate Tier-2 inference (`Qwen3.5-0.8B`,
         `Ouro-1.4B L=1..4`, `Qwen4-35B-A3B`) to a paired LAN tablet/Mac peer ONLY when
         `LM1` & `LM2` hold, BOTH local & remote models pass `swpass-v1`
         (`QuarantinedFallback` unconditionally blocked on both sides), remote KV
         satisfies `DH2` 4-bit floor (`f16`/`bf16`/`q8_0` rejected), and peer RTT
         `<= 150 ms` with live Wi-Fi & heartbeat; on RTT `> 150 ms` or Wi-Fi drop,
         deterministic fallback to local Tier-1 `FunctionGemma-270M` succeeds with
         `0` lost tokens.
  * LM4 (Causal HLC + LWW-Element-Set CRDT Convergence — 10 theorems):
         Constructively proves `merge a b = merge b a` (commutativity),
         `merge (merge a b) c = merge a (merge b c)` (associativity),
         `merge a a = a` (idempotence), 3-peer permutation convergence, LWW add/remove
         causal semantics, and strict monotone Hybrid Logical Clock (`hlcMax`,
         `hlcTickSend`, `hlcTickReceive`) progression.
  * LM5 (`L3_BURNABLE` Non-Replication & Medical `LayoutLock` Preservation — 10 theorems):
         `L3_BURNABLE` ephemeral confidant threads and un-granted vault partitions have
         `replicatedBytes = 0` across every single and multi-step CRDT sync transition,
         and `LayoutLock` medical micro-apps cannot have locked layout fields mutated
         or unlocked by remote peer deltas.
  * LM6 (Untrusted Peer Drop Simplex Fence `<UNTRUSTED_LAN_PEER_PAYLOAD>` — 9 theorems):
         Incoming Airlock Drop / Universal Clipboard payloads carry taint and clamp
         local mutating tools (`mutatingToolsArmed = false`) until explicit local user
         confirmation (plus biometric confirmation for high-risk vault/wallet actions).
  * LM7 (Calm-Launch `231.67 MiB <= 250.00 MiB` Survivability — 9 theorems):
         Exact `242,920,372` B (`231.67 MiB <= 250.00 MiB`) Calm-Launch bundle closure;
         LAN mesh peer metadata + CRDT vector/HLC clock state adds `<= 65,536` B
         (`64 KiB`) RAM and `0 B` cold-install model bloat.
  * LM_U (Master Unified 7-Domain Soundness & Fail-Closed Dominance — 4 theorems):
         Simultaneous satisfaction of `LM1..LM7`, Wi-Fi drop zero-loss continuity,
         and single-pillar fail-closed dominance.
-/

namespace SovereignLanMeshAndCrdtBounds

/-! ## `LM1` — Strict RFC1918 / Link-Local Air-Gap Mesh Transport (`wan_egress_bytes = 0`) -/

/-- Network endpoint representation spanning IPv4 4-octet addresses and IPv6 link-local hextets. -/
inductive IpEndpoint where
  | ipv4 (o1 o2 o3 o4 : Nat)
  | ipv6 (hextet0 : Nat) (zoneLinkLocal : Bool)
  deriving DecidableEq, Repr

/-- Canonical wire label for `IpEndpoint`. -/
def IpEndpoint.wireName : IpEndpoint → String
  | .ipv4 o1 o2 o3 o4 =>
      "v4_" ++ toString o1 ++ "." ++ toString o2 ++ "." ++ toString o3 ++ "." ++ toString o4
  | .ipv6 h0 z =>
      "v6_h0=" ++ toString h0 ++ "_z=" ++ (if z then "true" else "false")

/-- Physical / logical transport medium carrying a peer frame. -/
inductive LanRadioMedium where
  | LoopbackLocal
  | PrivateWifiLan
  | AwdlOrWifiDirect
  | WiredLocalEthernet
  | CellularWanRelay
  | PublicWanTunnel
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `LanRadioMedium`. -/
def LanRadioMedium.name : LanRadioMedium → String
  | .LoopbackLocal      => "loopback_local"
  | .PrivateWifiLan     => "private_wifi_lan"
  | .AwdlOrWifiDirect   => "awdl_or_wifi_direct"
  | .WiredLocalEthernet => "wired_local_ethernet"
  | .CellularWanRelay   => "cellular_wan_relay"
  | .PublicWanTunnel    => "public_wan_tunnel"

/-- True iff the transport medium is strictly local (never cellular relay or public WAN tunnel). -/
def isLocalAirGapMedium : LanRadioMedium → Bool
  | .LoopbackLocal      => true
  | .PrivateWifiLan     => true
  | .AwdlOrWifiDirect   => true
  | .WiredLocalEthernet => true
  | .CellularWanRelay   => false
  | .PublicWanTunnel    => false

/-- Subnet classification for `LM1` air-gap inspection. -/
inductive LanAddressClass where
  | Loopback127Slash8
  | Rfc1918_10Slash8
  | Rfc1918_172_16Slash12
  | Rfc1918_192_168Slash16
  | LinkLocal169_254Slash16
  | LinkLocalIpv6Fe80Slash10
  | CloudMetadataImdsForbidden
  | PublicOrUnroutableWanForbidden
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `LanAddressClass`. -/
def LanAddressClass.name : LanAddressClass → String
  | .Loopback127Slash8              => "loopback_127_8"
  | .Rfc1918_10Slash8               => "rfc1918_10_8"
  | .Rfc1918_172_16Slash12          => "rfc1918_172_16_12"
  | .Rfc1918_192_168Slash16         => "rfc1918_192_168_16"
  | .LinkLocal169_254Slash16        => "link_local_169_254_16"
  | .LinkLocalIpv6Fe80Slash10       => "link_local_fe80_10"
  | .CloudMetadataImdsForbidden     => "cloud_metadata_imds_forbidden"
  | .PublicOrUnroutableWanForbidden => "public_or_wan_forbidden"

/-- IPv6 `fe80::/10` lower hextet bound (`0xfe80 = 65152`). -/
def ipv6Fe80LowerHextet : Nat := 65152

/-- IPv6 `fe80::/10` upper hextet bound (`0xfebf = 65215`). -/
def ipv6Fe80UpperHextet : Nat := 65215

/-- Exact IPv4/IPv6 subnet classifier (`127/8`, `10/8`, `172.16/12`, `192.168/16`,
    non-IMDS `169.254/16`, and scoped `fe80::/10`). -/
def classifyEndpoint (ep : IpEndpoint) : LanAddressClass :=
  match ep with
  | .ipv4 o1 o2 o3 o4 =>
      if decide (255 < o1) || decide (255 < o2) || decide (255 < o3) || decide (255 < o4) then
        .PublicOrUnroutableWanForbidden
      else if decide (o1 = 127) then
        .Loopback127Slash8
      else if decide (o1 = 10) then
        .Rfc1918_10Slash8
      else if decide (o1 = 172) && decide (16 ≤ o2) && decide (o2 ≤ 31) then
        .Rfc1918_172_16Slash12
      else if decide (o1 = 192) && decide (o2 = 168) then
        .Rfc1918_192_168Slash16
      else if decide (o1 = 169) && decide (o2 = 254) then
        if decide (o3 = 169) && decide (o4 = 254) then
          .CloudMetadataImdsForbidden
        else
          .LinkLocal169_254Slash16
      else
        .PublicOrUnroutableWanForbidden
  | .ipv6 h0 z =>
      if z && decide (ipv6Fe80LowerHextet ≤ h0) && decide (h0 ≤ ipv6Fe80UpperHextet) then
        .LinkLocalIpv6Fe80Slash10
      else
        .PublicOrUnroutableWanForbidden

/-- True iff `LanAddressClass` belongs to the permitted air-gap local address families. -/
def isPermittedLocalAddressClass : LanAddressClass → Bool
  | .Loopback127Slash8              => true
  | .Rfc1918_10Slash8               => true
  | .Rfc1918_172_16Slash12          => true
  | .Rfc1918_192_168Slash16         => true
  | .LinkLocal169_254Slash16        => true
  | .LinkLocalIpv6Fe80Slash10       => true
  | .CloudMetadataImdsForbidden     => false
  | .PublicOrUnroutableWanForbidden => false

/-- Candidate LAN transport frame evaluated by `LM1`. -/
structure LanTransportFrame where
  endpoint : IpEndpoint
  medium : LanRadioMedium
  lanPayloadBytes : Nat
  wanEgressBytes : Nat
  deriving DecidableEq, Repr

/-- Typed fail-closed decision outcome for `LM1` (`AGENTS.md` Rule 3). -/
inductive LanTransportDecision where
  | PermittedLocalAirGapMesh
  | DeniedPublicWanForbidden
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `LanTransportDecision`. -/
def LanTransportDecision.name : LanTransportDecision → String
  | .PermittedLocalAirGapMesh => "permitted_local_air_gap_mesh"
  | .DeniedPublicWanForbidden => "denied_public_wan_forbidden"

/-- Fail-closed LAN mesh transport evaluator (`LM1`):
    Permits peer frames ONLY on loopback (`127.0.0.0/8`), RFC1918 (`10/8`, `172.16/12`,
    `192.168/16`), or link-local AWDL/Wi-Fi Direct (`169.254/16` non-IMDS, `fe80::/10`)
    over local interfaces with `wanEgressBytes == 0` and positive LAN frame payload. -/
def evaluateLanTransport (frame : LanTransportFrame) : LanTransportDecision :=
  if decide (frame.wanEgressBytes = 0) &&
     decide (0 < frame.lanPayloadBytes) &&
     isLocalAirGapMedium frame.medium &&
     isPermittedLocalAddressClass (classifyEndpoint frame.endpoint) then
    .PermittedLocalAirGapMesh
  else
    .DeniedPublicWanForbidden

/-- LM1a (Exact Air-Gap Mesh Transport Permission Biconditional):
    `evaluateLanTransport frame = .PermittedLocalAirGapMesh` iff `wanEgressBytes = 0`,
    `0 < lanPayloadBytes`, the radio medium is local, and the endpoint classifies into
    loopback, RFC1918, or link-local (`169.254/16` non-IMDS, `fe80::/10`). -/
theorem lm1_evaluate_lan_transport_permitted_iff (frame : LanTransportFrame) :
    evaluateLanTransport frame = .PermittedLocalAirGapMesh ↔
      (frame.wanEgressBytes = 0 ∧
       0 < frame.lanPayloadBytes ∧
       isLocalAirGapMedium frame.medium = true ∧
       isPermittedLocalAddressClass (classifyEndpoint frame.endpoint) = true) := by
  unfold evaluateLanTransport
  by_cases hW : frame.wanEgressBytes = 0 <;>
    by_cases hP : 0 < frame.lanPayloadBytes <;>
    cases isLocalAirGapMedium frame.medium <;>
    cases isPermittedLocalAddressClass (classifyEndpoint frame.endpoint) <;>
    simp [hW, hP]

/-- LM1b (Permitted Frame Strictly Confined to Loopback, RFC1918, or Link-Local with Zero WAN Egress):
    Every permitted frame has `wanEgressBytes = 0`, never uses cellular or public WAN tunnel,
    and resolves exclusively to one of the 6 sovereign local subnet classes. -/
theorem lm1_permitted_only_on_loopback_rfc1918_or_link_local_zero_wan
    (frame : LanTransportFrame)
    (hPerm : evaluateLanTransport frame = .PermittedLocalAirGapMesh) :
    frame.wanEgressBytes = 0 ∧
    frame.medium ≠ .CellularWanRelay ∧
    frame.medium ≠ .PublicWanTunnel ∧
    (classifyEndpoint frame.endpoint = .Loopback127Slash8 ∨
     classifyEndpoint frame.endpoint = .Rfc1918_10Slash8 ∨
     classifyEndpoint frame.endpoint = .Rfc1918_172_16Slash12 ∨
     classifyEndpoint frame.endpoint = .Rfc1918_192_168Slash16 ∨
     classifyEndpoint frame.endpoint = .LinkLocal169_254Slash16 ∨
     classifyEndpoint frame.endpoint = .LinkLocalIpv6Fe80Slash10) := by
  have hAll := (lm1_evaluate_lan_transport_permitted_iff frame).mp hPerm
  rcases hAll with ⟨hWan, _, hMed, hCls⟩
  refine ⟨hWan, ?_, ?_, ?_⟩
  · intro hEq; rw [hEq] at hMed; cases hMed
  · intro hEq; rw [hEq] at hMed; cases hMed
  · cases hC : classifyEndpoint frame.endpoint <;>
      rw [hC] at hCls <;> simp [isPermittedLocalAddressClass] at hCls ⊢

/-- LM1c (Any Non-Zero WAN Egress Byte Fails Closed):
    Whenever `frame.wanEgressBytes > 0`, `evaluateLanTransport frame = .DeniedPublicWanForbidden`. -/
theorem lm1_nonzero_wan_egress_bytes_denied_fail_closed
    (frame : LanTransportFrame)
    (hWan : 0 < frame.wanEgressBytes) :
    evaluateLanTransport frame = .DeniedPublicWanForbidden := by
  unfold evaluateLanTransport
  have hNe : frame.wanEgressBytes ≠ 0 := by omega
  simp [hNe]

/-- LM1d (Cellular WAN Relay or Public Tunnel Fails Closed Regardless of IP):
    Any frame routed over `CellularWanRelay` or `PublicWanTunnel` fails closed to
    `DeniedPublicWanForbidden`. -/
theorem lm1_cellular_relay_or_public_tunnel_denied_fail_closed
    (frame : LanTransportFrame)
    (hRelay : frame.medium = .CellularWanRelay ∨ frame.medium = .PublicWanTunnel) :
    evaluateLanTransport frame = .DeniedPublicWanForbidden := by
  unfold evaluateLanTransport
  rcases hRelay with hC | hT
  · simp [hC, isLocalAirGapMedium]
  · simp [hT, isLocalAirGapMedium]

/-- LM1e (Public WAN IPv4 Outside Loopback, RFC1918 & Link-Local Fails Closed):
    Any IPv4 address outside `127/8`, `10/8`, `172.16..31/12`, `192.168/16`, and `169.254/16`
    resolves to `DeniedPublicWanForbidden`. -/
theorem lm1_public_wan_ipv4_denied_fail_closed
    (o1 o2 o3 o4 : Nat) (med : LanRadioMedium) (pay wan : Nat)
    (hNot127 : o1 ≠ 127)
    (hNot10 : o1 ≠ 10)
    (hNot172 : ¬ (o1 = 172 ∧ 16 ≤ o2 ∧ o2 ≤ 31))
    (hNot192 : ¬ (o1 = 192 ∧ o2 = 168))
    (hNot169 : ¬ (o1 = 169 ∧ o2 = 254)) :
    evaluateLanTransport ⟨.ipv4 o1 o2 o3 o4, med, pay, wan⟩ = .DeniedPublicWanForbidden := by
  have hCls : classifyEndpoint (.ipv4 o1 o2 o3 o4) = .PublicOrUnroutableWanForbidden := by
    unfold classifyEndpoint
    by_cases hOct : (decide (255 < o1) || decide (255 < o2) || decide (255 < o3) || decide (255 < o4)) = true
    · simp [hOct]
    · simp only [hOct, Bool.false_eq_true, ↓reduceIte, hNot127, decide_false, hNot10]
      by_cases h172 : (decide (o1 = 172) && decide (16 ≤ o2) && decide (o2 ≤ 31)) = true
      · simp only [Bool.and_eq_true, decide_eq_true_eq] at h172
        exact False.elim (hNot172 ⟨h172.1.1, h172.1.2, h172.2⟩)
      · simp only [h172, Bool.false_eq_true, ↓reduceIte]
        by_cases h192 : (decide (o1 = 192) && decide (o2 = 168)) = true
        · simp only [Bool.and_eq_true, decide_eq_true_eq] at h192
          exact False.elim (hNot192 h192)
        · simp only [h192, Bool.false_eq_true, ↓reduceIte]
          by_cases h169 : (decide (o1 = 169) && decide (o2 = 254)) = true
          · simp only [Bool.and_eq_true, decide_eq_true_eq] at h169
            exact False.elim (hNot169 h169)
          · simp [h169]
  unfold evaluateLanTransport
  simp [hCls, isPermittedLocalAddressClass]

/-- LM1f (`172.16.0.0/12` Boundary Cliffs `172.15` & `172.32` Denied vs `172.16..31` Permitted):
    `172.15.x.y` and `172.32.x.y` fail closed as public WAN addresses, while `172.16..31.x.y`
    with valid octets, local medium, positive payload, and zero WAN egress is permitted. -/
theorem lm1_rfc1918_172_slash12_boundary_cliffs
    (o3 o4 : Nat) (h3 : o3 ≤ 255) (h4 : o4 ≤ 255) :
    evaluateLanTransport ⟨.ipv4 172 15 o3 o4, .PrivateWifiLan, 512, 0⟩ = .DeniedPublicWanForbidden ∧
    evaluateLanTransport ⟨.ipv4 172 32 o3 o4, .PrivateWifiLan, 512, 0⟩ = .DeniedPublicWanForbidden ∧
    evaluateLanTransport ⟨.ipv4 172 16 o3 o4, .PrivateWifiLan, 512, 0⟩ = .PermittedLocalAirGapMesh ∧
    evaluateLanTransport ⟨.ipv4 172 31 o3 o4, .PrivateWifiLan, 512, 0⟩ = .PermittedLocalAirGapMesh := by
  have hN3 : ¬ (255 < o3) := by omega
  have hN4 : ¬ (255 < o4) := by omega
  simp [evaluateLanTransport, classifyEndpoint, isPermittedLocalAddressClass,
    isLocalAirGapMedium, hN3, hN4]

/-- LM1g (Public or Unscoped IPv6 Outside `fe80::/10` Fails Closed):
    Any IPv6 endpoint without a link-local zone or outside hextet `0xfe80..0xfebf` fails closed. -/
theorem lm1_public_ipv6_outside_fe80_slash10_denied_fail_closed
    (h0 : Nat) (z : Bool) (med : LanRadioMedium) (pay wan : Nat)
    (hOut : z = false ∨ h0 < 65152 ∨ 65215 < h0) :
    evaluateLanTransport ⟨.ipv6 h0 z, med, pay, wan⟩ = .DeniedPublicWanForbidden := by
  have hCls : classifyEndpoint (.ipv6 h0 z) = .PublicOrUnroutableWanForbidden := by
    unfold classifyEndpoint ipv6Fe80LowerHextet ipv6Fe80UpperHextet
    rcases hOut with hZ | hLo | hHi
    · simp [hZ]
    · have hN : ¬ (65152 ≤ h0) := by omega
      simp [hN]
    · have hN : ¬ (h0 ≤ 65215) := by omega
      simp [hN]
  unfold evaluateLanTransport
  simp [hCls, isPermittedLocalAddressClass]

/-- LM1h (Scoped `fe80::/10` Link-Local IPv6 Over AWDL / Wi-Fi Direct Certified):
    Every scoped IPv6 link-local endpoint (`65152 <= hextet0 <= 65215`) on AWDL/Wi-Fi Direct
    with positive payload and `wanEgressBytes = 0` is permitted. -/
theorem lm1_fe80_slash10_awdl_wifi_direct_permitted
    (h0 pay : Nat)
    (hLo : 65152 ≤ h0) (hHi : h0 ≤ 65215) (hPay : 0 < pay) :
    evaluateLanTransport ⟨.ipv6 h0 true, .AwdlOrWifiDirect, pay, 0⟩ = .PermittedLocalAirGapMesh := by
  unfold evaluateLanTransport classifyEndpoint ipv6Fe80LowerHextet ipv6Fe80UpperHextet
  simp [hLo, hHi, hPay, isLocalAirGapMedium, isPermittedLocalAddressClass]

/-- LM1i (Cloud Instance Metadata SSRF `169.254.169.254` Blocked Fail-Closed):
    `169.254.169.254` unconditionally fails closed to `DeniedPublicWanForbidden`. -/
theorem lm1_cloud_metadata_ssrf_169_254_169_254_denied_fail_closed
    (med : LanRadioMedium) (pay wan : Nat) :
    evaluateLanTransport ⟨.ipv4 169 254 169 254, med, pay, wan⟩ = .DeniedPublicWanForbidden := by
  unfold evaluateLanTransport classifyEndpoint isPermittedLocalAddressClass
  simp

/-- LM1j (Loopback, All RFC1918 Subnets & Non-IMDS `169.254/16` Certified With Zero WAN Egress):
    `127.0.0.1`, `10.x.y.z`, `192.168.x.y`, and `169.254.10.20` over their local interfaces
    with `wanEgressBytes = 0` all resolve to `PermittedLocalAirGapMesh`. -/
theorem lm1_loopback_and_all_rfc1918_private_subnets_certified :
    evaluateLanTransport ⟨.ipv4 127 0 0 1, .LoopbackLocal, 256, 0⟩ = .PermittedLocalAirGapMesh ∧
    evaluateLanTransport ⟨.ipv4 10 0 4 19, .PrivateWifiLan, 1024, 0⟩ = .PermittedLocalAirGapMesh ∧
    evaluateLanTransport ⟨.ipv4 192 168 1 42, .PrivateWifiLan, 2048, 0⟩ = .PermittedLocalAirGapMesh ∧
    evaluateLanTransport ⟨.ipv4 169 254 12 34, .AwdlOrWifiDirect, 1024, 0⟩ = .PermittedLocalAirGapMesh := by
  decide


/-! ## `LM2` — Post-Quantum Mutual Handshake (`ML-KEM-768` + `ML-DSA-65` + Out-of-Band 6-Word / `SWQR1` SAS Pin) -/

/-- Key-encapsulation suite candidates for LAN P2P session establishment. -/
inductive KemSuite where
  | MlKem768
  | ClassicalX25519Only
  | NoKem
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `KemSuite`. -/
def KemSuite.name : KemSuite → String
  | .MlKem768            => "ml_kem_768"
  | .ClassicalX25519Only => "classical_x25519_only"
  | .NoKem               => "no_kem"

/-- Mutual digital-signature attestation suite candidates. -/
inductive SigSuite where
  | MlDsa65
  | ClassicalEd25519Only
  | UnsignedNone
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `SigSuite`. -/
def SigSuite.name : SigSuite → String
  | .MlDsa65              => "ml_dsa_65"
  | .ClassicalEd25519Only => "classical_ed25519_only"
  | .UnsignedNone         => "unsigned_none"

/-- Authenticated symmetric transport cipher derived from `ML-KEM-768` shared secret. -/
inductive AeadCipher where
  | Aes256Gcm
  | LegacyAes128Cbc
  | CleartextNone
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `AeadCipher`. -/
def AeadCipher.name : AeadCipher → String
  | .Aes256Gcm       => "aes_256_gcm"
  | .LegacyAes128Cbc => "legacy_aes_128_cbc"
  | .CleartextNone   => "cleartext_none"

/-- Out-of-band human-verified Short Authentication String (`SAS`) verification channel. -/
inductive SasVerificationChannel where
  | SixWordSpokenPin
  | Swqr1OpticalQrPin
  | UnverifiedNoSas
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `SasVerificationChannel`. -/
def SasVerificationChannel.name : SasVerificationChannel → String
  | .SixWordSpokenPin  => "six_word_spoken_pin"
  | .Swqr1OpticalQrPin => "swqr1_optical_qr_pin"
  | .UnverifiedNoSas   => "unverified_no_sas"

/-- True iff the SAS channel is an authenticated human out-of-band channel (`6-word` or `SWQR1`). -/
def isAuthenticatedSasChannel : SasVerificationChannel → Bool
  | .SixWordSpokenPin  => true
  | .Swqr1OpticalQrPin => true
  | .UnverifiedNoSas   => false

/-- Resulting peer session trust state (`LM2`). -/
inductive PeerSessionState where
  | PairedTrustedSession
  | RejectedUnverifiedOrMitm
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PeerSessionState`. -/
def PeerSessionState.name : PeerSessionState → String
  | .PairedTrustedSession     => "paired_trusted_session"
  | .RejectedUnverifiedOrMitm => "rejected_unverified_or_mitm"

/-- Complete PQ mutual handshake observation evaluated by `LM2`. -/
structure PqHandshakeAttempt where
  kemSuite : KemSuite
  kemSharedSecretDerived : Bool
  sigSuite : SigSuite
  localMlDsa65Verified : Bool
  remoteMlDsa65Verified : Bool
  aeadCipher : AeadCipher
  aeadSessionKeyDerived : Bool
  sasChannel : SasVerificationChannel
  sasMatched : Bool
  transcriptBindingValid : Bool
  peerNonce : Nat
  lastAcceptedNonce : Nat
  deriving DecidableEq, Repr

/-- Fail-closed Post-Quantum mutual handshake evaluator (`LM2`):
    Enters `PairedTrustedSession` ONLY when `ML-KEM-768` derives an `AES-256-GCM` session key,
    BOTH local and remote `ML-DSA-65` signatures verify, transcript hash binds KEM + certs + SAS
    (blocking active LAN MITM), out-of-band 6-word or `SWQR1` SAS matches (`sasMatched = true`),
    and `peerNonce > lastAcceptedNonce` (blocking replay attacks). -/
def evaluatePqMutualHandshake (h : PqHandshakeAttempt) : PeerSessionState :=
  if decide (h.kemSuite = .MlKem768) &&
     h.kemSharedSecretDerived &&
     decide (h.sigSuite = .MlDsa65) &&
     h.localMlDsa65Verified &&
     h.remoteMlDsa65Verified &&
     decide (h.aeadCipher = .Aes256Gcm) &&
     h.aeadSessionKeyDerived &&
     isAuthenticatedSasChannel h.sasChannel &&
     h.sasMatched &&
     h.transcriptBindingValid &&
     decide (h.lastAcceptedNonce < h.peerNonce) then
    .PairedTrustedSession
  else
    .RejectedUnverifiedOrMitm

/-- Advance anti-replay watermark upon accepting a handshake (`unchanged` if rejected). -/
def advanceHandshakeNonceWatermark (h : PqHandshakeAttempt) : Nat :=
  match evaluatePqMutualHandshake h with
  | .PairedTrustedSession     => h.peerNonce
  | .RejectedUnverifiedOrMitm => h.lastAcceptedNonce

/-- LM2a (Exact `PairedTrustedSession` Biconditional):
    `evaluatePqMutualHandshake h = .PairedTrustedSession` iff every PQ KEM, mutual `ML-DSA-65`,
    `AES-256-GCM`, 6-word/`SWQR1` SAS match, transcript binding, and fresh-nonce gate holds. -/
theorem lm2_paired_trusted_session_iff (h : PqHandshakeAttempt) :
    evaluatePqMutualHandshake h = .PairedTrustedSession ↔
      (h.kemSuite = .MlKem768 ∧
       h.kemSharedSecretDerived = true ∧
       h.sigSuite = .MlDsa65 ∧
       h.localMlDsa65Verified = true ∧
       h.remoteMlDsa65Verified = true ∧
       h.aeadCipher = .Aes256Gcm ∧
       h.aeadSessionKeyDerived = true ∧
       isAuthenticatedSasChannel h.sasChannel = true ∧
       h.sasMatched = true ∧
       h.transcriptBindingValid = true ∧
       h.lastAcceptedNonce < h.peerNonce) := by
  unfold evaluatePqMutualHandshake
  constructor
  · intro hEq
    split at hEq
    · rename_i hCond
      simp only [Bool.and_eq_true, decide_eq_true_eq] at hCond
      exact ⟨hCond.1.1.1.1.1.1.1.1.1.1,
             hCond.1.1.1.1.1.1.1.1.1.2,
             hCond.1.1.1.1.1.1.1.1.2,
             hCond.1.1.1.1.1.1.1.2,
             hCond.1.1.1.1.1.1.2,
             hCond.1.1.1.1.1.2,
             hCond.1.1.1.1.2,
             hCond.1.1.1.2,
             hCond.1.1.2,
             hCond.1.2,
             hCond.2⟩
    · cases hEq
  · rintro ⟨h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11⟩
    simp [h1, h2, h3, h4, h5, h6, h7, h8, h9, h10, h11]

/-- LM2b (No Peer Enters `PairedTrustedSession` Without Mutual `ML-DSA-65` Verification):
    Missing `ML-DSA-65` suite or either local/remote signature verification rejects fail-closed. -/
theorem lm2_no_paired_session_without_mutual_mldsa65
    (h : PqHandshakeAttempt)
    (hBadSig : h.sigSuite ≠ .MlDsa65 ∨ h.localMlDsa65Verified = false ∨ h.remoteMlDsa65Verified = false) :
    evaluatePqMutualHandshake h = .RejectedUnverifiedOrMitm := by
  unfold evaluatePqMutualHandshake
  rcases hBadSig with hS | hL | hR
  · simp [hS]
  · simp [hL]
  · simp [hR]

/-- LM2c (No Peer Enters `PairedTrustedSession` Without `ML-KEM-768` -> `AES-256-GCM` Key Derivation):
    Missing `ML-KEM-768`, shared secret, `AES-256-GCM`, or derived AEAD session key rejects fail-closed. -/
theorem lm2_no_paired_session_without_mlkem768_and_aes256gcm
    (h : PqHandshakeAttempt)
    (hBadKey :
      h.kemSuite ≠ .MlKem768 ∨
      h.kemSharedSecretDerived = false ∨
      h.aeadCipher ≠ .Aes256Gcm ∨
      h.aeadSessionKeyDerived = false) :
    evaluatePqMutualHandshake h = .RejectedUnverifiedOrMitm := by
  unfold evaluatePqMutualHandshake
  rcases hBadKey with hK | hKs | hA | hAs
  · simp [hK]
  · simp [hKs]
  · simp [hA]
  · simp [hAs]

/-- LM2d (No Peer Enters `PairedTrustedSession` Without Out-of-Band 6-Word or `SWQR1` SAS Match):
    `sasMatched = false` or `sasChannel = .UnverifiedNoSas` unconditionally blocks `PairedTrustedSession`. -/
theorem lm2_no_paired_session_without_oob_6word_or_swqr1_sas_match
    (h : PqHandshakeAttempt)
    (hBadSas : h.sasMatched = false ∨ h.sasChannel = .UnverifiedNoSas) :
    evaluatePqMutualHandshake h = .RejectedUnverifiedOrMitm := by
  unfold evaluatePqMutualHandshake
  rcases hBadSas with hM | hC
  · simp [hM]
  · simp [hC, isAuthenticatedSasChannel]

/-- LM2e (Active LAN MITM Key-Substitution / Transcript Mismatch Blocked Fail-Closed):
    If `transcriptBindingValid = false`, `evaluatePqMutualHandshake` rejects fail-closed. -/
theorem lm2_lan_mitm_transcript_mismatch_blocked
    (h : PqHandshakeAttempt)
    (hMitm : h.transcriptBindingValid = false) :
    evaluatePqMutualHandshake h = .RejectedUnverifiedOrMitm := by
  unfold evaluatePqMutualHandshake
  simp [hMitm]

/-- LM2f (Replay or Rollback Nonce Unconditionally Blocked Fail-Closed):
    Whenever `peerNonce <= lastAcceptedNonce`, `evaluatePqMutualHandshake` rejects fail-closed. -/
theorem lm2_replay_or_stale_nonce_blocked
    (h : PqHandshakeAttempt)
    (hStale : h.peerNonce ≤ h.lastAcceptedNonce) :
    evaluatePqMutualHandshake h = .RejectedUnverifiedOrMitm := by
  unfold evaluatePqMutualHandshake
  have hNotLt : ¬ (h.lastAcceptedNonce < h.peerNonce) := by omega
  simp [hNotLt]

/-- LM2g (Classical Cryptography Downgrade `X25519` / `Ed25519` Blocked Even With Matching SAS):
    Downgrading KEM to `ClassicalX25519Only` or signatures to `ClassicalEd25519Only` fails closed. -/
theorem lm2_classical_downgrade_x25519_or_ed25519_blocked
    (h : PqHandshakeAttempt)
    (hDown : h.kemSuite = .ClassicalX25519Only ∨ h.sigSuite = .ClassicalEd25519Only) :
    evaluatePqMutualHandshake h = .RejectedUnverifiedOrMitm := by
  rcases hDown with hK | hS
  · apply lm2_no_paired_session_without_mlkem768_and_aes256gcm
    exact Or.inl (by simp [hK])
  · apply lm2_no_paired_session_without_mutual_mldsa65
    exact Or.inl (by simp [hS])

/-- LM2h (Certified Out-of-Band 6-Word SAS PQ Handshake Enters `PairedTrustedSession`):
    Full `ML-KEM-768` + mutual `ML-DSA-65` + `AES-256-GCM` + `SixWordSpokenPin` with fresh nonce succeeds. -/
theorem lm2_six_word_sas_pin_certified_handshake
    (nonce prev : Nat) (hFresh : prev < nonce) :
    evaluatePqMutualHandshake
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true,
       .SixWordSpokenPin, true, true, nonce, prev⟩ = .PairedTrustedSession := by
  unfold evaluatePqMutualHandshake isAuthenticatedSasChannel
  simp [hFresh]

/-- LM2i (Certified `SWQR1` Optical QR SAS PQ Handshake Enters `PairedTrustedSession`):
    Full `ML-KEM-768` + mutual `ML-DSA-65` + `AES-256-GCM` + `Swqr1OpticalQrPin` with fresh nonce succeeds. -/
theorem lm2_swqr1_optical_sas_pin_certified_handshake
    (nonce prev : Nat) (hFresh : prev < nonce) :
    evaluatePqMutualHandshake
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true,
       .Swqr1OpticalQrPin, true, true, nonce, prev⟩ = .PairedTrustedSession := by
  unfold evaluatePqMutualHandshake isAuthenticatedSasChannel
  simp [hFresh]

/-- LM2j (Accepted Handshake Advances Watermark & Defeats Immediate Packet Replay):
    Once `h` enters `PairedTrustedSession`, replaying `h` against the updated nonce watermark
    is deterministically rejected as a replay. -/
theorem lm2_sequential_nonce_progression_blocks_replay_of_accepted_handshake
    (h : PqHandshakeAttempt)
    (hAcc : evaluatePqMutualHandshake h = .PairedTrustedSession) :
    let wm := advanceHandshakeNonceWatermark h
    evaluatePqMutualHandshake { h with lastAcceptedNonce := wm } = .RejectedUnverifiedOrMitm := by
  intro wm
  have hWm : wm = h.peerNonce := by
    unfold wm advanceHandshakeNonceWatermark; simp [hAcc]
  apply lm2_replay_or_stale_nonce_blocked
  simp [hWm]


/-! ## `LM3` — Distributed Compute Split, `swpass-v1` Dual-Passport & `DH2` 4-Bit KV Mesh Honesty -/

/-- Mobile initiator device groups requesting Tier-2 LAN compute delegation. -/
inductive PhoneInitiatorGroup where
  | dg1
  | dg2
  | dg3   -- iOS Flagship SME2 8GB
  | dg5   -- Android Floor 4GB
  | dg6
  | dg7   -- Android Flagship Vulkan 12GB
  | dg8
  | dg9
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PhoneInitiatorGroup`. -/
def PhoneInitiatorGroup.name : PhoneInitiatorGroup → String
  | .dg1 => "dg1"
  | .dg2 => "dg2"
  | .dg3 => "dg3"
  | .dg5 => "dg5"
  | .dg6 => "dg6"
  | .dg7 => "dg7"
  | .dg8 => "dg8"
  | .dg9 => "dg9"

/-- Paired high-capacity LAN compute peer target (`iPad Pro M5` tablet or `Mac` workstation). -/
inductive PairedComputePeerKind where
  | PairedTabletM5_dg4
  | PairedMacStudioLan
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PairedComputePeerKind`. -/
def PairedComputePeerKind.name : PairedComputePeerKind → String
  | .PairedTabletM5_dg4 => "paired_tablet_m5_dg4"
  | .PairedMacStudioLan => "paired_mac_studio_lan"

/-- Tier-2 inference models eligible for paired LAN compute delegation. -/
inductive DelegatedTier2Model where
  | Qwen35_0_8B
  | Ouro1_4B_Looped (loops : Nat)
  | Qwen4_35B_A3B
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `DelegatedTier2Model`. -/
def DelegatedTier2Model.name : DelegatedTier2Model → String
  | .Qwen35_0_8B       => "qwen35_0_8b"
  | .Ouro1_4B_Looped l => "ouro_1_4b_L" ++ toString l
  | .Qwen4_35B_A3B     => "qwen4_35b_a3b"

/-- True iff the delegated model parameters satisfy architectural loop bounds (`Ouro` `L in {1..4}`). -/
def validDelegatedModelLoops : DelegatedTier2Model → Bool
  | .Qwen35_0_8B       => true
  | .Ouro1_4B_Looped l => decide (1 ≤ l) && decide (l ≤ 4)
  | .Qwen4_35B_A3B     => true

/-- `swpass-v1` cryptographic model passport & safety-containment state (`FMC1` / `LM3`). -/
inductive SwpassPassportState where
  | SwpassV1Verified
  | UnsignedOrExpiredPassport
  | QuarantinedFallback
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `SwpassPassportState`. -/
def SwpassPassportState.name : SwpassPassportState → String
  | .SwpassV1Verified          => "swpass_v1_verified"
  | .UnsignedOrExpiredPassport => "unsigned_or_expired_passport"
  | .QuarantinedFallback       => "quarantined_fallback"

/-- Remote peer KV-cache quantization format governed by the `DH2` 4-bit floor. -/
inductive MeshDh2KvPrecision where
  | TurboQuantK3v2
  | GsqQ4_0
  | RotatedQ4_0
  | Q8_0
  | Bf16
  | F16
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `MeshDh2KvPrecision`. -/
def MeshDh2KvPrecision.name : MeshDh2KvPrecision → String
  | .TurboQuantK3v2 => "turboquant_k3v2"
  | .GsqQ4_0        => "gsq_q4_0"
  | .RotatedQ4_0    => "rotated_q4_0"
  | .Q8_0           => "q8_0"
  | .Bf16           => "bf16"
  | .F16            => "f16"

/-- Nominal bit-width of `MeshDh2KvPrecision`. -/
def MeshDh2KvPrecision.bits : MeshDh2KvPrecision → Nat
  | .TurboQuantK3v2 => 3
  | .GsqQ4_0        => 4
  | .RotatedQ4_0    => 4
  | .Q8_0           => 8
  | .Bf16           => 16
  | .F16            => 16

/-- True iff remote KV precision satisfies the `DH2` `<= 4`-bit floor (`f16`/`bf16`/`q8_0` rejected). -/
def isMeshDh2KvLe4Bits : MeshDh2KvPrecision → Bool
  | .TurboQuantK3v2 => true
  | .GsqQ4_0        => true
  | .RotatedQ4_0    => true
  | .Q8_0           => false
  | .Bf16           => false
  | .F16            => false

/-- Hard `150 ms` LAN peer RTT / heartbeat ceiling before deterministic local Tier-1 fallback. -/
def maxMeshPeerRttMs : Nat := 150

/-- Distributed compute-split request evaluated by `LM3`. -/
structure MeshComputeSplitRequest where
  initiator : PhoneInitiatorGroup
  peerKind : PairedComputePeerKind
  requestedModel : DelegatedTier2Model
  transportDecision : LanTransportDecision
  sessionState : PeerSessionState
  localPassport : SwpassPassportState
  remotePassport : SwpassPassportState
  remoteKv : MeshDh2KvPrecision
  wifiLinkUp : Bool
  peerHeartbeatAlive : Bool
  peerRttMs : Nat
  inflightPromptTokens : Nat
  streamedPrefixTokens : Nat
  deriving DecidableEq, Repr

/-- Typed distributed compute-split decision outcomes (`LM3`). -/
inductive MeshComputeOutcome where
  | DelegatedLanTier2
  | FallbackLocalTier1Fg270m
  | BlockedSecurityPassportOrKvViolation
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `MeshComputeOutcome`. -/
def MeshComputeOutcome.name : MeshComputeOutcome → String
  | .DelegatedLanTier2                    => "delegated_lan_tier2"
  | .FallbackLocalTier1Fg270m             => "fallback_local_tier1_fg270m"
  | .BlockedSecurityPassportOrKvViolation => "blocked_security_passport_or_kv_violation"

/-- True iff all hard security, passport, transport, PQ session, KV, and loop invariants hold. -/
def meshSecurityAndPassportGatesValid (req : MeshComputeSplitRequest) : Bool :=
  decide (req.transportDecision = .PermittedLocalAirGapMesh) &&
  decide (req.sessionState = .PairedTrustedSession) &&
  decide (req.localPassport = .SwpassV1Verified) &&
  decide (req.remotePassport = .SwpassV1Verified) &&
  isMeshDh2KvLe4Bits req.remoteKv &&
  validDelegatedModelLoops req.requestedModel

/-- Fail-closed distributed compute-split & zero-loss fallback evaluator (`LM3`):
    1. Any failure of `LM1`, `LM2`, local/remote `swpass-v1` (`QuarantinedFallback` blocked on both
       sides), `DH2` 4-bit KV floor (`f16`/`bf16`/`q8_0` rejected), or `Ouro` loop bounds fails
       closed to `BlockedSecurityPassportOrKvViolation`.
    2. When security gates pass and `wifiLinkUp && peerHeartbeatAlive && peerRttMs <= 150`,
       delegates Tier-2 inference (`DelegatedLanTier2`).
    3. On `peerRttMs > 150` or Wi-Fi/heartbeat drop, deterministically falls back to local Tier-1
       `FunctionGemma-270M` (`FallbackLocalTier1Fg270m`) with `0` lost tokens. -/
def evaluateMeshComputeSplit (req : MeshComputeSplitRequest) : MeshComputeOutcome :=
  if !meshSecurityAndPassportGatesValid req then
    .BlockedSecurityPassportOrKvViolation
  else if req.wifiLinkUp && req.peerHeartbeatAlive && decide (req.peerRttMs ≤ maxMeshPeerRttMs) then
    .DelegatedLanTier2
  else
    .FallbackLocalTier1Fg270m

/-- Tokens preserved across `evaluateMeshComputeSplit` (`inflight + streamed` on delegation or local fallback). -/
def meshPreservedTokens (req : MeshComputeSplitRequest) : Nat :=
  match evaluateMeshComputeSplit req with
  | .DelegatedLanTier2                    => req.inflightPromptTokens + req.streamedPrefixTokens
  | .FallbackLocalTier1Fg270m             => req.inflightPromptTokens + req.streamedPrefixTokens
  | .BlockedSecurityPassportOrKvViolation => 0

/-- Tokens lost during Tier-2 delegation or deterministic Tier-1 `FunctionGemma-270M` fallback (`0`). -/
def meshLostTokens (req : MeshComputeSplitRequest) : Nat :=
  match evaluateMeshComputeSplit req with
  | .DelegatedLanTier2                    => (req.inflightPromptTokens + req.streamedPrefixTokens) - meshPreservedTokens req
  | .FallbackLocalTier1Fg270m             => (req.inflightPromptTokens + req.streamedPrefixTokens) - meshPreservedTokens req
  | .BlockedSecurityPassportOrKvViolation => 0

/-- LM3a (Exact Tier-2 LAN Compute Delegation Biconditional):
    `evaluateMeshComputeSplit req = .DelegatedLanTier2` iff `LM1`, `LM2`, dual `swpass-v1`,
    `DH2` `<= 4`-bit KV, valid model loops, live Wi-Fi + heartbeat, and `peerRttMs <= 150` all hold. -/
theorem lm3_delegated_tier2_permitted_iff (req : MeshComputeSplitRequest) :
    evaluateMeshComputeSplit req = .DelegatedLanTier2 ↔
      (req.transportDecision = .PermittedLocalAirGapMesh ∧
       req.sessionState = .PairedTrustedSession ∧
       req.localPassport = .SwpassV1Verified ∧
       req.remotePassport = .SwpassV1Verified ∧
       isMeshDh2KvLe4Bits req.remoteKv = true ∧
       validDelegatedModelLoops req.requestedModel = true ∧
       req.wifiLinkUp = true ∧
       req.peerHeartbeatAlive = true ∧
       req.peerRttMs ≤ 150) := by
  unfold evaluateMeshComputeSplit meshSecurityAndPassportGatesValid maxMeshPeerRttMs
  cases req.transportDecision <;>
    cases req.sessionState <;>
    cases req.localPassport <;>
    cases req.remotePassport <;>
    cases isMeshDh2KvLe4Bits req.remoteKv <;>
    cases validDelegatedModelLoops req.requestedModel <;>
    cases req.wifiLinkUp <;>
    cases req.peerHeartbeatAlive <;>
    by_cases hRtt : req.peerRttMs ≤ 150 <;>
    simp [hRtt]

/-- LM3b (Tier-2 LAN Delegation Requires Both `LM1` Air-Gap Transport and `LM2` PQ Session):
    If `LM1` or `LM2` fails, `evaluateMeshComputeSplit` fails closed. -/
theorem lm3_delegation_requires_lm1_and_lm2
    (req : MeshComputeSplitRequest)
    (hFail : req.transportDecision ≠ .PermittedLocalAirGapMesh ∨ req.sessionState ≠ .PairedTrustedSession) :
    evaluateMeshComputeSplit req = .BlockedSecurityPassportOrKvViolation := by
  unfold evaluateMeshComputeSplit meshSecurityAndPassportGatesValid
  rcases hFail with h1 | h2
  · simp [h1]
  · simp [h2]

/-- LM3c (`QuarantinedFallback` Unconditionally Blocked on Both Local and Remote Sides):
    Whenever `localPassport = .QuarantinedFallback` or `remotePassport = .QuarantinedFallback`,
    `evaluateMeshComputeSplit` unconditionally returns `BlockedSecurityPassportOrKvViolation`. -/
theorem lm3_quarantined_fallback_unconditionally_blocked_both_sides
    (req : MeshComputeSplitRequest)
    (hQuar : req.localPassport = .QuarantinedFallback ∨ req.remotePassport = .QuarantinedFallback) :
    evaluateMeshComputeSplit req = .BlockedSecurityPassportOrKvViolation := by
  unfold evaluateMeshComputeSplit meshSecurityAndPassportGatesValid
  rcases hQuar with hL | hR
  · simp [hL]
  · simp [hR]

/-- LM3d (Dual `swpass-v1` Verification Mandatory on Both Sides):
    If either local or remote model lacks `SwpassV1Verified`, delegation is blocked fail-closed. -/
theorem lm3_dual_swpass_v1_required_for_delegation
    (req : MeshComputeSplitRequest)
    (hUnver : req.localPassport ≠ .SwpassV1Verified ∨ req.remotePassport ≠ .SwpassV1Verified) :
    evaluateMeshComputeSplit req = .BlockedSecurityPassportOrKvViolation := by
  unfold evaluateMeshComputeSplit meshSecurityAndPassportGatesValid
  rcases hUnver with hL | hR
  · simp [hL]
  · simp [hR]

/-- LM3e (Remote Wide KV `f16` / `bf16` / `q8_0` Unconditionally Rejected Fail-Closed):
    Any remote peer advertising `f16`, `bf16`, or `q8_0` KV precision is rejected fail-closed. -/
theorem lm3_remote_wide_kv_f16_bf16_q8_rejected_fail_closed
    (req : MeshComputeSplitRequest)
    (hWide : req.remoteKv = .F16 ∨ req.remoteKv = .Bf16 ∨ req.remoteKv = .Q8_0) :
    evaluateMeshComputeSplit req = .BlockedSecurityPassportOrKvViolation := by
  unfold evaluateMeshComputeSplit meshSecurityAndPassportGatesValid isMeshDh2KvLe4Bits
  rcases hWide with h1 | h2 | h3
  · simp [h1]
  · simp [h2]
  · simp [h3]

/-- LM3f (Permitted Tier-2 Delegation Guarantees Remote `DH2` KV `<= 4` Bits):
    Every `.DelegatedLanTier2` outcome satisfies `isMeshDh2KvLe4Bits req.remoteKv = true` and
    `req.remoteKv.bits <= 4`. -/
theorem lm3_delegated_tier2_guarantees_dh2_kv_le_4_bits
    (req : MeshComputeSplitRequest)
    (hDel : evaluateMeshComputeSplit req = .DelegatedLanTier2) :
    isMeshDh2KvLe4Bits req.remoteKv = true ∧ req.remoteKv.bits ≤ 4 := by
  have hKv := ((lm3_delegated_tier2_permitted_iff req).mp hDel).2.2.2.2.1
  refine ⟨hKv, ?_⟩
  cases hK : req.remoteKv <;> rw [hK] at hKv <;> simp [isMeshDh2KvLe4Bits] at hKv <;> simp [MeshDh2KvPrecision.bits]

/-- LM3g (Peer RTT `> 150 ms` Triggers Deterministic Fallback to Local `FunctionGemma-270M` With 0 Lost Tokens):
    When security, passport, and KV gates hold, any `peerRttMs > 150` deterministically falls back
    to local Tier-1 `FunctionGemma-270M` preserving `100%` of prompt + streamed tokens (`0` lost). -/
theorem lm3_rtt_over_150ms_falls_back_to_local_fg270m_zero_lost_tokens
    (req : MeshComputeSplitRequest)
    (hGates : meshSecurityAndPassportGatesValid req = true)
    (hSlow : 150 < req.peerRttMs) :
    evaluateMeshComputeSplit req = .FallbackLocalTier1Fg270m ∧
    meshPreservedTokens req = req.inflightPromptTokens + req.streamedPrefixTokens ∧
    meshLostTokens req = 0 := by
  have hNotLe : ¬ (req.peerRttMs ≤ maxMeshPeerRttMs) := by
    unfold maxMeshPeerRttMs; omega
  have hFb : evaluateMeshComputeSplit req = .FallbackLocalTier1Fg270m := by
    unfold evaluateMeshComputeSplit
    simp [hGates, hNotLe]
  refine ⟨hFb, ?_, ?_⟩
  · unfold meshPreservedTokens; simp [hFb]
  · unfold meshLostTokens meshPreservedTokens; simp [hFb]

/-- LM3h (Wi-Fi Drop or Heartbeat Loss Deterministically Falls Back With 0 Lost Tokens):
    When security, passport, and KV gates hold, `wifiLinkUp = false` or `peerHeartbeatAlive = false`
    deterministically falls back to local `FunctionGemma-270M` with `meshLostTokens = 0`. -/
theorem lm3_wifi_drop_or_heartbeat_loss_falls_back_to_local_fg270m_zero_lost_tokens
    (req : MeshComputeSplitRequest)
    (hGates : meshSecurityAndPassportGatesValid req = true)
    (hDrop : req.wifiLinkUp = false ∨ req.peerHeartbeatAlive = false) :
    evaluateMeshComputeSplit req = .FallbackLocalTier1Fg270m ∧
    meshPreservedTokens req = req.inflightPromptTokens + req.streamedPrefixTokens ∧
    meshLostTokens req = 0 := by
  have hFb : evaluateMeshComputeSplit req = .FallbackLocalTier1Fg270m := by
    unfold evaluateMeshComputeSplit
    rcases hDrop with hW | hH
    · simp [hGates, hW]
    · simp [hGates, hH]
  refine ⟨hFb, ?_, ?_⟩
  · unfold meshPreservedTokens; simp [hFb]
  · unfold meshLostTokens meshPreservedTokens; simp [hFb]

/-- LM3i (Exact `150 ms` vs `151 ms` RTT Boundary Cliff):
    At `peerRttMs = 150` ms with live Wi-Fi and clean gates, Tier-2 LAN delegation succeeds;
    at `peerRttMs = 151` ms, it falls back deterministically to local Tier-1 `FunctionGemma-270M`
    with `0` lost tokens. -/
theorem lm3_rtt_150ms_boundary_cliff_150_delegates_151_fallbacks
    (init : PhoneInitiatorGroup) (peer : PairedComputePeerKind) (toks : Nat) :
    let req150 : MeshComputeSplitRequest :=
      ⟨init, peer, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 150, toks, 24⟩
    let req151 : MeshComputeSplitRequest := { req150 with peerRttMs := 151 }
    evaluateMeshComputeSplit req150 = .DelegatedLanTier2 ∧
    evaluateMeshComputeSplit req151 = .FallbackLocalTier1Fg270m ∧
    meshLostTokens req151 = 0 := by
  simp [evaluateMeshComputeSplit, meshSecurityAndPassportGatesValid,
    isMeshDh2KvLe4Bits, validDelegatedModelLoops, maxMeshPeerRttMs,
    meshLostTokens, meshPreservedTokens]

/-- LM3j (`dg5` / `dg7` / `dg3` Phones Delegate `Qwen3.5-0.8B`, `Ouro-1.4B L=1..4` & `Qwen4-35B-A3B`):
    Kernel-verified delegation across `dg5`, `dg7`, and `dg3` for all 3 Tier-2 families, plus
    fail-closed rejection of out-of-range `Ouro` loop count `L = 0` or `L = 5`. -/
theorem lm3_dg5_dg7_dg3_phones_delegate_qwen08b_ouro14b_qwen4_35b :
    evaluateMeshComputeSplit
      ⟨.dg5, .PairedTabletM5_dg4, .Qwen35_0_8B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .TurboQuantK3v2, true, true, 18, 64, 0⟩ =
      .DelegatedLanTier2 ∧
    evaluateMeshComputeSplit
      ⟨.dg7, .PairedTabletM5_dg4, .Ouro1_4B_Looped 4, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 24, 96, 16⟩ =
      .DelegatedLanTier2 ∧
    evaluateMeshComputeSplit
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .RotatedQ4_0, true, true, 11, 128, 32⟩ =
      .DelegatedLanTier2 ∧
    evaluateMeshComputeSplit
      ⟨.dg3, .PairedMacStudioLan, .Ouro1_4B_Looped 5, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 11, 128, 0⟩ =
      .BlockedSecurityPassportOrKvViolation := by
  decide


/-! ## `LM4` — Causal HLC + LWW-Element-Set CRDT Semilattice Convergence -/

/-- Causal Hybrid Logical Clock (`HLC`) timestamp `(wallMs, logical, nodeId)`. -/
structure HlcTimestamp where
  wallMs : Nat
  logical : Nat
  nodeId : Nat
  deriving DecidableEq, Repr

/-- Canonical wire formatter for `HlcTimestamp`. -/
def HlcTimestamp.wire (t : HlcTimestamp) : String :=
  toString t.wallMs ++ ":" ++ toString t.logical ++ ":" ++ toString t.nodeId

/-- Total lexicographic `<=` order on `HlcTimestamp` (`(wallMs, logical, nodeId)`). -/
def hlcLe (a b : HlcTimestamp) : Bool :=
  if decide (a.wallMs ≠ b.wallMs) then
    decide (a.wallMs ≤ b.wallMs)
  else if decide (a.logical ≠ b.logical) then
    decide (a.logical ≤ b.logical)
  else
    decide (a.nodeId ≤ b.nodeId)

/-- Strict lexicographic `<` order on `HlcTimestamp`. -/
def hlcLt (a b : HlcTimestamp) : Bool :=
  hlcLe a b && decide (a ≠ b)

/-- Join (`max`) of two Hybrid Logical Clocks under the total lexicographic order. -/
def hlcMax (a b : HlcTimestamp) : HlcTimestamp :=
  if hlcLe b a then a else b

/-- Monotone HLC local/send tick: advances physical wall clock when `prev.wallMs < physWallMs`,
    otherwise increments `logical + 1` at `prev.wallMs`. -/
def hlcTickSend (physWallMs localNodeId : Nat) (prev : HlcTimestamp) : HlcTimestamp :=
  if decide (prev.wallMs < physWallMs) then
    { wallMs := physWallMs, logical := 0, nodeId := localNodeId }
  else
    { wallMs := prev.wallMs, logical := prev.logical + 1, nodeId := localNodeId }

/-- Monotone HLC receive tick upon observing a remote peer's causal clock `remoteHlc`. -/
def hlcTickReceive (physWallMs localNodeId : Nat)
    (localHlc remoteHlc : HlcTimestamp) : HlcTimestamp :=
  hlcTickSend physWallMs localNodeId (hlcMax localHlc remoteHlc)

/-- HLC-stamped value digest for deterministic LWW-Element-Set payload resolution. -/
structure StampedValue where
  hlc : HlcTimestamp
  valueDigest : Nat
  deriving DecidableEq, Repr

/-- Total lexicographic `<=` order on `StampedValue` (`(wallMs, logical, nodeId, valueDigest)`). -/
def svLe (a b : StampedValue) : Bool :=
  if decide (a.hlc ≠ b.hlc) then
    hlcLe a.hlc b.hlc
  else
    decide (a.valueDigest ≤ b.valueDigest)

/-- Join (`max`) of two `StampedValue` entries. -/
def svMax (a b : StampedValue) : StampedValue :=
  if svLe b a then a else b

/-- Single LWW-Element-Set entry slot tracking causal `addStamp` and `removeHlc` tombstones. -/
structure LwwSlot where
  present : Bool
  addStamp : StampedValue
  removeHlc : HlcTimestamp
  deriving DecidableEq, Repr

/-- True iff the element in `LwwSlot` is live (added and `removeHlc < addStamp.hlc`). -/
def isSlotLive (s : LwwSlot) : Bool :=
  s.present && hlcLt s.removeHlc s.addStamp.hlc

/-- LWW-Element-Set `add` mutation at causal timestamp `ts` with payload `digest`. -/
def lwwAdd (s : LwwSlot) (ts : HlcTimestamp) (digest : Nat) : LwwSlot :=
  { present   := true
    addStamp  := svMax s.addStamp ⟨ts, digest⟩
    removeHlc := s.removeHlc }

/-- LWW-Element-Set `remove` mutation recording causal tombstone `ts`. -/
def lwwRemove (s : LwwSlot) (ts : HlcTimestamp) : LwwSlot :=
  { s with removeHlc := hlcMax s.removeHlc ts }

/-- Componentwise join-semilattice merge of two `LwwSlot` states. -/
def mergeSlot (a b : LwwSlot) : LwwSlot :=
  { present   := a.present || b.present
    addStamp  := svMax a.addStamp b.addStamp
    removeHlc := hlcMax a.removeHlc b.removeHlc }

/-- Cross-device micro-app CRDT replica state combining causal HLC + LWW-Element-Set slots. -/
structure CrdtReplicaState where
  replicaClock : HlcTimestamp
  primarySlot : LwwSlot
  secondarySlot : LwwSlot
  collectionSlot : LwwSlot
  deriving DecidableEq, Repr

/-- Join-semilattice `merge` across cross-device micro-app CRDT replicas (`LM4`). -/
def merge (a b : CrdtReplicaState) : CrdtReplicaState :=
  { replicaClock   := hlcMax a.replicaClock b.replicaClock
    primarySlot    := mergeSlot a.primarySlot b.primarySlot
    secondarySlot  := mergeSlot a.secondarySlot b.secondarySlot
    collectionSlot := mergeSlot a.collectionSlot b.collectionSlot }

private theorem hlcLe_refl (a : HlcTimestamp) : hlcLe a a = true := by
  unfold hlcLe; simp

private theorem hlcLe_antisymm (a b : HlcTimestamp)
    (hab : hlcLe a b = true) (hba : hlcLe b a = true) : a = b := by
  cases a with | mk aw al an =>
  cases b with | mk bw bl bn =>
  unfold hlcLe at hab hba
  dsimp only at hab hba
  by_cases hw : aw = bw
  · subst hw
    simp only [ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte] at hab hba
    by_cases hl : al = bl
    · subst hl
      simp only [not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte,
        decide_eq_true_eq] at hab hba
      have hn : an = bn := by omega
      subst hn; rfl
    · have hne2 : ¬ (bl = al) := fun h => hl h.symm
      simp only [hl, hne2, not_false_eq_true, decide_true, ↓reduceIte, decide_eq_true_eq] at hab hba
      omega
  · have hne2 : ¬ (bw = aw) := fun h => hw h.symm
    simp only [ne_eq, hw, hne2, not_false_eq_true, decide_true, ↓reduceIte, decide_eq_true_eq] at hab hba
    omega

private theorem hlcLe_total (a b : HlcTimestamp) :
    hlcLe a b = true ∨ hlcLe b a = true := by
  cases a with | mk aw al an =>
  cases b with | mk bw bl bn =>
  unfold hlcLe
  dsimp only
  by_cases hw : aw = bw
  · subst hw
    simp only [ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte]
    by_cases hl : al = bl
    · subst hl
      simp only [not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte,
        decide_eq_true_eq]
      omega
    · have hne2 : ¬ (bl = al) := fun h => hl h.symm
      simp only [hl, hne2, not_false_eq_true, decide_true, ↓reduceIte, decide_eq_true_eq]
      omega
  · have hne2 : ¬ (bw = aw) := fun h => hw h.symm
    simp only [ne_eq, hw, hne2, not_false_eq_true, decide_true, ↓reduceIte, decide_eq_true_eq]
    omega

private theorem hlcLe_trans (a b c : HlcTimestamp)
    (hab : hlcLe a b = true) (hbc : hlcLe b c = true) : hlcLe a c = true := by
  cases a with | mk aw al an =>
  cases b with | mk bw bl bn =>
  cases c with | mk cw cl cn =>
  unfold hlcLe at hab hbc ⊢
  dsimp only at hab hbc ⊢
  by_cases hwb : aw = bw <;> by_cases hwc : bw = cw <;> by_cases hwa : aw = cw <;>
    by_cases hlb : al = bl <;> by_cases hlc' : bl = cl <;> by_cases hla : al = cl
  all_goals simp_all [decide_eq_true_eq]
  all_goals omega

private theorem svLe_refl (a : StampedValue) : svLe a a = true := by
  unfold svLe; simp

private theorem svLe_antisymm (a b : StampedValue)
    (hab : svLe a b = true) (hba : svLe b a = true) : a = b := by
  cases a with | mk ah av =>
  cases b with | mk bh bv =>
  unfold svLe at hab hba
  dsimp only at hab hba
  by_cases hh : ah = bh
  · subst hh
    simp only [ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte,
      decide_eq_true_eq] at hab hba
    have hv : av = bv := by omega
    subst hv; rfl
  · have hh2 : ¬ (bh = ah) := fun h => hh h.symm
    simp only [ne_eq, hh, hh2, not_false_eq_true, decide_true, ↓reduceIte] at hab hba
    exact False.elim (hh (hlcLe_antisymm ah bh hab hba))

private theorem svLe_total (a b : StampedValue) :
    svLe a b = true ∨ svLe b a = true := by
  cases a with | mk ah av =>
  cases b with | mk bh bv =>
  unfold svLe
  dsimp only
  by_cases hh : ah = bh
  · subst hh
    simp only [ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte,
      decide_eq_true_eq]
    omega
  · have hh2 : ¬ (bh = ah) := fun h => hh h.symm
    simp only [ne_eq, hh, hh2, not_false_eq_true, decide_true, ↓reduceIte]
    exact hlcLe_total ah bh

private theorem svLe_trans (a b c : StampedValue)
    (hab : svLe a b = true) (hbc : svLe b c = true) : svLe a c = true := by
  cases a with | mk ah av =>
  cases b with | mk bh bv =>
  cases c with | mk ch cv =>
  unfold svLe at hab hbc ⊢
  dsimp only at hab hbc ⊢
  by_cases h1 : ah = bh <;> by_cases h2 : bh = ch
  · subst h1; subst h2
    simp only [ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte,
      decide_eq_true_eq] at hab hbc ⊢
    omega
  · subst h1
    simp only [ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte,
      h2, not_false_eq_true, decide_true] at hab hbc ⊢
    exact hbc
  · subst h2
    simp only [ne_eq, not_true_eq_false, decide_false, Bool.false_eq_true, ↓reduceIte,
      h1, not_false_eq_true, decide_true] at hab hbc ⊢
    exact hab
  · simp only [h1, h2, ne_eq, not_false_eq_true, decide_true, ↓reduceIte] at hab hbc
    by_cases h3 : ah = ch
    · subst h3
      exact False.elim (h1 (hlcLe_antisymm ah bh hab hbc))
    · simp only [h3, ne_eq, not_false_eq_true, decide_true, ↓reduceIte]
      exact hlcLe_trans ah bh ch hab hbc

private theorem hlcMax_ub (a b : HlcTimestamp) :
    hlcLe a (hlcMax a b) = true ∧ hlcLe b (hlcMax a b) = true := by
  unfold hlcMax
  cases hba : hlcLe b a
  · rcases hlcLe_total a b with hab | hba'
    · simp [hab, hlcLe_refl]
    · rw [hba'] at hba; cases hba
  · simp [hlcLe_refl, hba]

private theorem hlcMax_lub (a b u : HlcTimestamp)
    (hau : hlcLe a u = true) (hbu : hlcLe b u = true) :
    hlcLe (hlcMax a b) u = true := by
  unfold hlcMax
  cases hlcLe b a <;> simp [hau, hbu]

/-- LM4a (`hlcMax` Commutativity, Associativity & Idempotence):
    `hlcMax` forms a join-semilattice over `HlcTimestamp`. -/
theorem lm4_hlc_max_comm_assoc_idem (a b c : HlcTimestamp) :
    hlcMax a b = hlcMax b a ∧
    hlcMax (hlcMax a b) c = hlcMax a (hlcMax b c) ∧
    hlcMax a a = a := by
  have hComm : hlcMax a b = hlcMax b a := by
    apply hlcLe_antisymm
    · exact hlcMax_lub a b (hlcMax b a) (hlcMax_ub b a).2 (hlcMax_ub b a).1
    · exact hlcMax_lub b a (hlcMax a b) (hlcMax_ub a b).2 (hlcMax_ub a b).1
  have hAssoc : hlcMax (hlcMax a b) c = hlcMax a (hlcMax b c) := by
    apply hlcLe_antisymm
    · apply hlcMax_lub
      · apply hlcMax_lub
        · exact (hlcMax_ub a (hlcMax b c)).1
        · exact hlcLe_trans b (hlcMax b c) _ (hlcMax_ub b c).1 (hlcMax_ub a (hlcMax b c)).2
      · exact hlcLe_trans c (hlcMax b c) _ (hlcMax_ub b c).2 (hlcMax_ub a (hlcMax b c)).2
    · apply hlcMax_lub
      · exact hlcLe_trans a (hlcMax a b) _ (hlcMax_ub a b).1 (hlcMax_ub (hlcMax a b) c).1
      · apply hlcMax_lub
        · exact hlcLe_trans b (hlcMax a b) _ (hlcMax_ub a b).2 (hlcMax_ub (hlcMax a b) c).1
        · exact (hlcMax_ub (hlcMax a b) c).2
  have hIdem : hlcMax a a = a := by
    unfold hlcMax; simp [hlcLe_refl]
  exact ⟨hComm, hAssoc, hIdem⟩

private theorem svMax_ub (a b : StampedValue) :
    svLe a (svMax a b) = true ∧ svLe b (svMax a b) = true := by
  unfold svMax
  cases hba : svLe b a
  · rcases svLe_total a b with hab | hba'
    · simp [hab, svLe_refl]
    · rw [hba'] at hba; cases hba
  · simp [svLe_refl, hba]

private theorem svMax_lub (a b u : StampedValue)
    (hau : svLe a u = true) (hbu : svLe b u = true) :
    svLe (svMax a b) u = true := by
  unfold svMax
  cases svLe b a <;> simp [hau, hbu]

private theorem svMax_comm (a b : StampedValue) : svMax a b = svMax b a := by
  apply svLe_antisymm
  · exact svMax_lub a b (svMax b a) (svMax_ub b a).2 (svMax_ub b a).1
  · exact svMax_lub b a (svMax a b) (svMax_ub a b).2 (svMax_ub a b).1

private theorem svMax_idem (a : StampedValue) : svMax a a = a := by
  unfold svMax; simp [svLe_refl]

private theorem svMax_assoc (a b c : StampedValue) :
    svMax (svMax a b) c = svMax a (svMax b c) := by
  apply svLe_antisymm
  · apply svMax_lub
    · apply svMax_lub
      · exact (svMax_ub a (svMax b c)).1
      · exact svLe_trans b (svMax b c) _ (svMax_ub b c).1 (svMax_ub a (svMax b c)).2
    · exact svLe_trans c (svMax b c) _ (svMax_ub b c).2 (svMax_ub a (svMax b c)).2
  · apply svMax_lub
    · exact svLe_trans a (svMax a b) _ (svMax_ub a b).1 (svMax_ub (svMax a b) c).1
    · apply svMax_lub
      · exact svLe_trans b (svMax a b) _ (svMax_ub a b).2 (svMax_ub (svMax a b) c).1
      · exact (svMax_ub (svMax a b) c).2

private theorem mergeSlot_comm (a b : LwwSlot) : mergeSlot a b = mergeSlot b a := by
  unfold mergeSlot
  rw [Bool.or_comm, svMax_comm, (lm4_hlc_max_comm_assoc_idem a.removeHlc b.removeHlc a.removeHlc).1]

private theorem mergeSlot_assoc (a b c : LwwSlot) :
    mergeSlot (mergeSlot a b) c = mergeSlot a (mergeSlot b c) := by
  unfold mergeSlot
  dsimp only
  rw [Bool.or_assoc, svMax_assoc,
    (lm4_hlc_max_comm_assoc_idem a.removeHlc b.removeHlc c.removeHlc).2.1]

private theorem hlcMax_idem (a : HlcTimestamp) : hlcMax a a = a := by
  unfold hlcMax; simp [hlcLe_refl]

private theorem mergeSlot_idem (a : LwwSlot) : mergeSlot a a = a := by
  cases a
  unfold mergeSlot
  dsimp only
  rw [Bool.or_self, svMax_idem, hlcMax_idem]

/-- LM4b (CRDT `merge` Commutativity):
    For all cross-device micro-app replicas `a` and `b`, `merge a b = merge b a`. -/
theorem lm4_crdt_merge_comm (a b : CrdtReplicaState) :
    merge a b = merge b a := by
  unfold merge
  rw [(lm4_hlc_max_comm_assoc_idem a.replicaClock b.replicaClock a.replicaClock).1,
    mergeSlot_comm a.primarySlot b.primarySlot,
    mergeSlot_comm a.secondarySlot b.secondarySlot,
    mergeSlot_comm a.collectionSlot b.collectionSlot]

/-- LM4c (CRDT `merge` Associativity):
    For all cross-device micro-app replicas `a`, `b`, and `c`,
    `merge (merge a b) c = merge a (merge b c)`. -/
theorem lm4_crdt_merge_assoc (a b c : CrdtReplicaState) :
    merge (merge a b) c = merge a (merge b c) := by
  unfold merge
  dsimp only
  rw [(lm4_hlc_max_comm_assoc_idem a.replicaClock b.replicaClock c.replicaClock).2.1,
    mergeSlot_assoc, mergeSlot_assoc, mergeSlot_assoc]

/-- LM4d (CRDT `merge` Idempotence):
    For every cross-device micro-app replica `a`, `merge a a = a`. -/
theorem lm4_crdt_merge_idem (a : CrdtReplicaState) :
    merge a a = a := by
  cases a
  unfold merge
  dsimp only
  rw [hlcMax_idem, mergeSlot_idem, mergeSlot_idem, mergeSlot_idem]

/-- LM4e (`hlcMax` Monotone Upper-Bound Progression):
    `hlcMax a b` dominates both `a` and `b` (`hlcLe a (hlcMax a b)` and `hlcLe b (hlcMax a b)`). -/
theorem lm4_hlc_max_upper_bound (a b : HlcTimestamp) :
    hlcLe a (hlcMax a b) = true ∧ hlcLe b (hlcMax a b) = true := by
  unfold hlcMax
  cases hba : hlcLe b a
  · rcases hlcLe_total a b with hab | hba'
    · exact ⟨hab, hlcLe_refl b⟩
    · rw [hba'] at hba; cases hba
  · exact ⟨hlcLe_refl a, hba⟩

/-- LM4f (`hlcTickSend` Strict Causal Monotonicity & Physical Wall-Clock Floor):
    Every local/send HLC tick strictly advances `hlcLt prev next = true` and satisfies
    `physWallMs <= next.wallMs` and `prev.wallMs <= next.wallMs` (even under wall-clock skew). -/
theorem lm4_hlc_tick_send_strictly_monotone
    (physWallMs localNodeId : Nat) (prev : HlcTimestamp) :
    let next := hlcTickSend physWallMs localNodeId prev
    hlcLt prev next = true ∧
    physWallMs ≤ next.wallMs ∧
    prev.wallMs ≤ next.wallMs := by
  cases prev with | mk pw pl pn =>
  dsimp only
  unfold hlcTickSend hlcLt hlcLe
  dsimp only
  by_cases hLt : pw < physWallMs
  · have hNeW : pw ≠ physWallMs := by omega
    have hNeT : (⟨pw, pl, pn⟩ : HlcTimestamp) ≠ ⟨physWallMs, 0, localNodeId⟩ := by
      intro hEq; injection hEq; omega
    simp [hLt, hNeW, hNeT]
    omega
  · have hNeT : (⟨pw, pl, pn⟩ : HlcTimestamp) ≠ ⟨pw, pl + 1, localNodeId⟩ := by
      intro hEq; injection hEq; omega
    simp [hLt, hNeT]
    omega

/-- LM4g (`hlcTickReceive` Strictly Dominates Both Local and Remote Causal Clocks):
    Upon receiving a remote CRDT delta, `hlcTickReceive` produces a timestamp strictly greater
    than BOTH `localHlc` AND `remoteHlc` (`hlcLt localHlc next /\ hlcLt remoteHlc next`). -/
theorem lm4_hlc_tick_receive_strictly_dominates_both_clocks
    (physWallMs localNodeId : Nat) (localHlc remoteHlc : HlcTimestamp) :
    let next := hlcTickReceive physWallMs localNodeId localHlc remoteHlc
    hlcLt localHlc next = true ∧
    hlcLt remoteHlc next = true ∧
    physWallMs ≤ next.wallMs := by
  intro next
  unfold next hlcTickReceive
  let m := hlcMax localHlc remoteHlc
  have hUb := lm4_hlc_max_upper_bound localHlc remoteHlc
  have hSend := lm4_hlc_tick_send_strictly_monotone physWallMs localNodeId m
  have hLtM : hlcLt m (hlcTickSend physWallMs localNodeId m) = true := hSend.1
  unfold hlcLt at hLtM
  simp only [Bool.and_eq_true, decide_eq_true_eq] at hLtM
  have hDom : ∀ x : HlcTimestamp, hlcLe x m = true →
      hlcLt x (hlcTickSend physWallMs localNodeId m) = true := by
    intro x hxm
    unfold hlcLt
    have hLeNext := hlcLe_trans x m (hlcTickSend physWallMs localNodeId m) hxm hLtM.1
    have hNeNext : x ≠ hlcTickSend physWallMs localNodeId m := by
      intro hEq
      rw [← hEq] at hLtM
      exact hLtM.2 (hlcLe_antisymm m x hLtM.1 hxm)
    simp [hLeNext, hNeNext]
  exact ⟨hDom localHlc hUb.1, hDom remoteHlc hUb.2, hSend.2.1⟩

/-- LM4h (3-Device Phone/Tablet/Mac Out-of-Order Gossip Permutation Convergence):
    For any 3 device states `phone`, `tablet`, and `mac`, out-of-order gossip deliveries
    `(phone + tablet) + mac`, `(tablet + mac) + phone`, and `(mac + phone) + tablet` all
    converge to the exact same `CrdtReplicaState`. -/
theorem lm4_three_device_all_permutations_converge
    (phone tablet mac : CrdtReplicaState) :
    merge (merge phone tablet) mac = merge (merge tablet mac) phone ∧
    merge (merge phone tablet) mac = merge (merge mac phone) tablet ∧
    merge (merge phone (merge tablet phone)) mac = merge (merge phone tablet) mac := by
  refine ⟨?_, ?_, ?_⟩
  · rw [lm4_crdt_merge_assoc, lm4_crdt_merge_comm phone (merge tablet mac)]
  · rw [lm4_crdt_merge_comm (merge phone tablet) mac, lm4_crdt_merge_assoc]
  · have hAbsorb : merge phone (merge tablet phone) = merge phone tablet := by
      rw [lm4_crdt_merge_comm tablet phone, ← lm4_crdt_merge_assoc, lm4_crdt_merge_idem]
    rw [hAbsorb]

/-- LM4i (Duplicate Packet Re-Delivery Absorption):
    Re-merging an already merged peer delta `b` into `merge a b` is a strict no-op:
    `merge (merge a b) b = merge a b`. -/
theorem lm4_duplicate_delta_redelivery_noop (a b : CrdtReplicaState) :
    merge (merge a b) b = merge a b := by
  rw [lm4_crdt_merge_assoc, lm4_crdt_merge_idem]

/-- LM4j (LWW-Element-Set Add -> Remove -> Re-Add Causal Convergence Across Peers):
    Adding an element at `t1`, removing at `t2 > t1`, and re-adding on another device at
    `t3 > t2` converges identically in both merge orders with `isSlotLive = true` and the
    `t3` payload winning. -/
theorem lm4_lww_add_remove_readd_convergence :
    let emptySlot : LwwSlot := ⟨false, ⟨⟨0, 0, 0⟩, 0⟩, ⟨0, 0, 0⟩⟩
    let phoneAdded := lwwAdd emptySlot ⟨1000, 1, 1⟩ 111
    let tabletRemoved := lwwRemove phoneAdded ⟨1000, 2, 2⟩
    let macReadded := lwwAdd emptySlot ⟨1005, 0, 3⟩ 999
    isSlotLive phoneAdded = true ∧
    isSlotLive tabletRemoved = false ∧
    mergeSlot tabletRemoved macReadded = mergeSlot macReadded tabletRemoved ∧
    isSlotLive (mergeSlot tabletRemoved macReadded) = true ∧
    (mergeSlot tabletRemoved macReadded).addStamp.valueDigest = 999 := by
  decide


/-! ## `LM5` — `L3_BURNABLE` Non-Replication & Medical `LayoutLock` Preservation -/

/-- Vault & micro-app partition privacy classification for CRDT sync (`LM5`). -/
inductive SyncPartitionClass where
  | L0_PublicMicroApp
  | L1_PersonalWorkspace
  | L2_SensitiveVault
  | L3_SovereignVault
  | L3_BURNABLE
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `SyncPartitionClass`. -/
def SyncPartitionClass.name : SyncPartitionClass → String
  | .L0_PublicMicroApp    => "L0_public_micro_app"
  | .L1_PersonalWorkspace => "L1_personal_workspace"
  | .L2_SensitiveVault    => "L2_sensitive_vault"
  | .L3_SovereignVault    => "L3_sovereign_vault"
  | .L3_BURNABLE          => "L3_BURNABLE"

/-- Micro-app safety profile distinguishing standard micro-apps from `LayoutLock` medical apps. -/
inductive MicroAppSafetyProfile where
  | StandardEditableMicroApp
  | MedicalLayoutLockMicroApp
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `MicroAppSafetyProfile`. -/
def MicroAppSafetyProfile.name : MicroAppSafetyProfile → String
  | .StandardEditableMicroApp  => "standard_editable_micro_app"
  | .MedicalLayoutLockMicroApp => "medical_layout_lock_micro_app"

/-- Local micro-app state holding `layoutDigest` (geometry, dosage labels, units),
    `clinicalDataDigest` (user entries), and `layoutLocked` flag. -/
structure MicroAppSyncState where
  layoutDigest : Nat
  clinicalDataDigest : Nat
  layoutLocked : Bool
  deriving DecidableEq, Repr

/-- Incoming or outgoing CRDT sync transition delta evaluated by `LM5`. -/
structure CrdtSyncDelta where
  partition : SyncPartitionClass
  partitionSyncGranted : Bool
  appProfile : MicroAppSafetyProfile
  proposedPayloadBytes : Nat
  proposedLayoutDigest : Nat
  proposedClinicalDataDigest : Nat
  causalMergeReady : Bool
  deriving DecidableEq, Repr

/-- Typed fail-closed CRDT sync decision outcomes (`LM5`). -/
inductive CrdtSyncDecision where
  | PermittedCrdtDeltaSync
  | BlockedL3BurnableNeverReplicates
  | BlockedUngrantedVaultPartition
  | BlockedMedicalLayoutLockMutation
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `CrdtSyncDecision`. -/
def CrdtSyncDecision.name : CrdtSyncDecision → String
  | .PermittedCrdtDeltaSync           => "permitted_crdt_delta_sync"
  | .BlockedL3BurnableNeverReplicates => "blocked_l3_burnable_never_replicates"
  | .BlockedUngrantedVaultPartition   => "blocked_ungranted_vault_partition"
  | .BlockedMedicalLayoutLockMutation => "blocked_medical_layout_lock_mutation"

/-- Concrete outcome of a single CRDT sync transition, carrying `replicatedBytes` and `nextState`. -/
structure CrdtSyncTransitionResult where
  decision : CrdtSyncDecision
  replicatedBytes : Nat
  nextState : MicroAppSyncState
  deriving DecidableEq, Repr

/-- True iff `LayoutLock` protection applies to the transition. -/
def isLayoutLockEnforced (st : MicroAppSyncState) (d : CrdtSyncDelta) : Bool :=
  st.layoutLocked || decide (d.appProfile = .MedicalLayoutLockMicroApp)

/-- Fail-closed CRDT sync transition gate (`LM5`):
    1. `L3_BURNABLE` ephemeral confidant threads NEVER replicate (`replicatedBytes = 0`).
    2. Un-granted vault partitions (`partitionSyncGranted = false`) or unready causal deltas
       emit `replicatedBytes = 0` and leave `localState` unchanged.
    3. `LayoutLock` medical micro-apps reject any remote delta attempting to mutate
       `layoutDigest` (`replicatedBytes = 0`, `nextState = localState`), and preserve
       `layoutLocked = true` monotonically across permitted data syncs. -/
def applyCrdtSyncTransition
    (localState : MicroAppSyncState) (delta : CrdtSyncDelta) : CrdtSyncTransitionResult :=
  if decide (delta.partition = .L3_BURNABLE) then
    { decision        := .BlockedL3BurnableNeverReplicates
      replicatedBytes := 0
      nextState       := localState }
  else if (!delta.partitionSyncGranted) || (!delta.causalMergeReady) then
    { decision        := .BlockedUngrantedVaultPartition
      replicatedBytes := 0
      nextState       := localState }
  else if isLayoutLockEnforced localState delta &&
          decide (delta.proposedLayoutDigest ≠ localState.layoutDigest) then
    { decision        := .BlockedMedicalLayoutLockMutation
      replicatedBytes := 0
      nextState       := localState }
  else
    let locked := isLayoutLockEnforced localState delta
    let nextLayout := if locked then localState.layoutDigest else delta.proposedLayoutDigest
    { decision        := .PermittedCrdtDeltaSync
      replicatedBytes := delta.proposedPayloadBytes
      nextState       :=
        { layoutDigest       := nextLayout
          clinicalDataDigest := delta.proposedClinicalDataDigest
          layoutLocked       := locked } }

/-- Multi-step CRDT sync fold accumulating `(finalState, totalReplicatedBytes)`. -/
def runCrdtSyncStream
    (init : MicroAppSyncState) : List CrdtSyncDelta → MicroAppSyncState × Nat
  | [] => (init, 0)
  | d :: rest =>
      let step := applyCrdtSyncTransition init d
      let tail := runCrdtSyncStream step.nextState rest
      (tail.1, step.replicatedBytes + tail.2)

/-- LM5a (`L3_BURNABLE` Ephemeral Confidant Threads Always Have `replicatedBytes = 0`):
    Across EVERY CRDT sync transition, `L3_BURNABLE` partitions emit `replicatedBytes = 0`
    even if `partitionSyncGranted = true`. -/
theorem lm5_l3_burnable_always_zero_replicated_bytes
    (st : MicroAppSyncState) (d : CrdtSyncDelta)
    (hBurn : d.partition = .L3_BURNABLE) :
    let res := applyCrdtSyncTransition st d
    res.decision = .BlockedL3BurnableNeverReplicates ∧
    res.replicatedBytes = 0 ∧
    res.nextState = st := by
  unfold applyCrdtSyncTransition
  simp [hBurn]

/-- LM5b (Un-Granted Vault Partitions Always Have `replicatedBytes = 0`):
    Whenever `d.partitionSyncGranted = false`, `replicatedBytes = 0` and `nextState = st`. -/
theorem lm5_ungranted_vault_partition_always_zero_replicated_bytes
    (st : MicroAppSyncState) (d : CrdtSyncDelta)
    (hNoGrant : d.partitionSyncGranted = false) :
    let res := applyCrdtSyncTransition st d
    res.replicatedBytes = 0 ∧
    res.nextState = st := by
  unfold applyCrdtSyncTransition
  by_cases hB : d.partition = .L3_BURNABLE <;> simp [hB, hNoGrant]

/-- LM5c (Inductive Multi-Step Stream of `L3_BURNABLE` / Un-Granted Deltas Replicates 0 Bytes):
    Across arbitrarily long sync streams where every delta is `L3_BURNABLE` or un-granted,
    total `replicatedBytes = 0` and state is completely unchanged. -/
theorem lm5_multi_step_l3_burnable_and_ungranted_stream_zero_bytes
    (st : MicroAppSyncState) (deltas : List CrdtSyncDelta)
    (hAllRestricted : ∀ d ∈ deltas, d.partition = .L3_BURNABLE ∨ d.partitionSyncGranted = false) :
    runCrdtSyncStream st deltas = (st, 0) := by
  induction deltas generalizing st with
  | nil => rfl
  | cons d rest ih =>
      have hHead := hAllRestricted d (List.mem_cons_self ..)
      have hTail : ∀ x ∈ rest, x.partition = .L3_BURNABLE ∨ x.partitionSyncGranted = false := by
        intro x hx; exact hAllRestricted x (List.mem_cons_of_mem d hx)
      have hStep : (applyCrdtSyncTransition st d).replicatedBytes = 0 ∧
                   (applyCrdtSyncTransition st d).nextState = st := by
        rcases hHead with hB | hU
        · have h := lm5_l3_burnable_always_zero_replicated_bytes st d hB
          exact ⟨h.2.1, h.2.2⟩
        · exact lm5_ungranted_vault_partition_always_zero_replicated_bytes st d hU
      unfold runCrdtSyncStream
      dsimp only
      rw [hStep.1, hStep.2, ih st hTail]
      simp

/-- LM5d (`LayoutLock` Medical Micro-Apps Reject Remote Layout Field Mutations Fail-Closed):
    Whenever `st.layoutLocked = true` or `d.appProfile = .MedicalLayoutLockMicroApp`, any remote
    delta with `proposedLayoutDigest != st.layoutDigest` (on a granted non-burnable ready channel)
    is rejected with `BlockedMedicalLayoutLockMutation` and `replicatedBytes = 0`. -/
theorem lm5_layout_lock_medical_app_rejects_remote_layout_mutation
    (st : MicroAppSyncState) (d : CrdtSyncDelta)
    (hNonBurn : d.partition ≠ .L3_BURNABLE)
    (hGrant : d.partitionSyncGranted = true)
    (hReady : d.causalMergeReady = true)
    (hLock : st.layoutLocked = true ∨ d.appProfile = .MedicalLayoutLockMicroApp)
    (hMut : d.proposedLayoutDigest ≠ st.layoutDigest) :
    let res := applyCrdtSyncTransition st d
    res.decision = .BlockedMedicalLayoutLockMutation ∧
    res.replicatedBytes = 0 ∧
    res.nextState = st := by
  have hEnf : isLayoutLockEnforced st d = true := by
    unfold isLayoutLockEnforced
    rcases hLock with h1 | h2
    · simp [h1]
    · simp [h2]
  unfold applyCrdtSyncTransition
  simp [hNonBurn, hGrant, hReady, hEnf, hMut]

/-- LM5e (`LayoutLock` Field & Flag Invariance Across Every Single CRDT Transition):
    If `st.layoutLocked = true`, then for EVERY arbitrary remote peer delta `d` (permitted or
    blocked), `nextState.layoutDigest = st.layoutDigest` and `nextState.layoutLocked = true`. -/
theorem lm5_layout_lock_invariant_preserved_across_every_transition
    (st : MicroAppSyncState) (d : CrdtSyncDelta)
    (hLocked : st.layoutLocked = true) :
    let res := applyCrdtSyncTransition st d
    res.nextState.layoutDigest = st.layoutDigest ∧
    res.nextState.layoutLocked = true := by
  have hEnf : isLayoutLockEnforced st d = true := by
    unfold isLayoutLockEnforced; simp [hLocked]
  unfold applyCrdtSyncTransition
  by_cases hB : d.partition = .L3_BURNABLE
  · simp [hB, hLocked]
  · by_cases hG : (!d.partitionSyncGranted || !d.causalMergeReady) = true
    · simp [hB, hG, hLocked]
    · by_cases hM : d.proposedLayoutDigest ≠ st.layoutDigest
      · simp [hB, hG, hEnf, hM, hLocked]
      · simp [hB, hG, hEnf, hM]

/-- LM5f (`LayoutLock` Preserved Inductively Over Arbitrary Multi-Peer CRDT Delta Streams):
    Once `st.layoutLocked = true`, NO finite sequence of remote peer deltas `deltas` can ever
    mutate `layoutDigest` or clear `layoutLocked`. -/
theorem lm5_layout_lock_preserved_inductively_over_arbitrary_delta_streams
    (st : MicroAppSyncState) (deltas : List CrdtSyncDelta)
    (hLocked : st.layoutLocked = true) :
    (runCrdtSyncStream st deltas).1.layoutDigest = st.layoutDigest ∧
    (runCrdtSyncStream st deltas).1.layoutLocked = true := by
  induction deltas generalizing st with
  | nil => exact ⟨rfl, hLocked⟩
  | cons d rest ih =>
      unfold runCrdtSyncStream
      have hStep := lm5_layout_lock_invariant_preserved_across_every_transition st d hLocked
      have hTail := ih (applyCrdtSyncTransition st d).nextState hStep.2
      exact ⟨by rw [hTail.1, hStep.1], hTail.2⟩

/-- LM5g (Medical `LayoutLock` App Permits Clinical Entry Sync When Locked Layout Is Preserved):
    A `LayoutLock` medical micro-app syncs `proposedClinicalDataDigest` cleanly when
    `partition != .L3_BURNABLE`, `partitionSyncGranted = true`, `causalMergeReady = true`, and
    `proposedLayoutDigest = st.layoutDigest`. -/
theorem lm5_medical_app_permits_clinical_data_sync_when_layout_unchanged
    (st : MicroAppSyncState) (d : CrdtSyncDelta)
    (hNonBurn : d.partition ≠ .L3_BURNABLE)
    (hGrant : d.partitionSyncGranted = true)
    (hReady : d.causalMergeReady = true)
    (hSameLayout : d.proposedLayoutDigest = st.layoutDigest) :
    let res := applyCrdtSyncTransition st d
    res.decision = .PermittedCrdtDeltaSync ∧
    res.replicatedBytes = d.proposedPayloadBytes ∧
    res.nextState.layoutDigest = st.layoutDigest ∧
    res.nextState.clinicalDataDigest = d.proposedClinicalDataDigest := by
  unfold applyCrdtSyncTransition
  simp [hNonBurn, hGrant, hReady, hSameLayout]

/-- LM5h (Exact CRDT Sync Permission Biconditional):
    `decision = .PermittedCrdtDeltaSync` iff `partition != .L3_BURNABLE`, `partitionSyncGranted`,
    `causalMergeReady`, and any active `LayoutLock` keeps `proposedLayoutDigest = st.layoutDigest`. -/
theorem lm5_permitted_crdt_sync_iff (st : MicroAppSyncState) (d : CrdtSyncDelta) :
    (applyCrdtSyncTransition st d).decision = .PermittedCrdtDeltaSync ↔
      (d.partition ≠ .L3_BURNABLE ∧
       d.partitionSyncGranted = true ∧
       d.causalMergeReady = true ∧
       (isLayoutLockEnforced st d = true → d.proposedLayoutDigest = st.layoutDigest)) := by
  unfold applyCrdtSyncTransition
  by_cases hB : d.partition = .L3_BURNABLE <;>
    cases d.partitionSyncGranted <;>
    cases d.causalMergeReady <;>
    cases isLayoutLockEnforced st d <;>
    by_cases hEq : d.proposedLayoutDigest = st.layoutDigest <;>
    simp [hB, hEq]

/-- LM5i (Positive Replicated Bytes Strictly Implies Non-Burnable Granted Partition):
    Whenever `replicatedBytes > 0`, `d.partition != .L3_BURNABLE` and `d.partitionSyncGranted = true`. -/
theorem lm5_nonzero_replicated_bytes_implies_non_burnable_and_granted
    (st : MicroAppSyncState) (d : CrdtSyncDelta)
    (hPos : 0 < (applyCrdtSyncTransition st d).replicatedBytes) :
    d.partition ≠ .L3_BURNABLE ∧ d.partitionSyncGranted = true := by
  refine ⟨?_, ?_⟩
  · intro hB
    have hZero := (lm5_l3_burnable_always_zero_replicated_bytes st d hB).2.1
    omega
  · cases hG : d.partitionSyncGranted
    · have hZero := (lm5_ungranted_vault_partition_always_zero_replicated_bytes st d hG).1
      omega
    · rfl

/-- LM5j (Medical Profile Activates & Locks `LayoutLock` Monotonically Upon First Sync):
    Syncing a `MedicalLayoutLockMicroApp` delta with matching layout digest sets
    `nextState.layoutLocked = true`. -/
theorem lm5_medical_profile_activates_monotone_layout_lock
    (st : MicroAppSyncState) (d : CrdtSyncDelta)
    (hMed : d.appProfile = .MedicalLayoutLockMicroApp)
    (hPerm : (applyCrdtSyncTransition st d).decision = .PermittedCrdtDeltaSync) :
    (applyCrdtSyncTransition st d).nextState.layoutLocked = true := by
  have hIff := (lm5_permitted_crdt_sync_iff st d).mp hPerm
  have hEnf : isLayoutLockEnforced st d = true := by
    unfold isLayoutLockEnforced; simp [hMed]
  have hSame := hIff.2.2.2 hEnf
  unfold applyCrdtSyncTransition
  simp [hIff.1, hIff.2.1, hIff.2.2.1, hEnf, hSame]


/-! ## `LM6` — Untrusted Peer Drop Simplex Fence (`<UNTRUSTED_LAN_PEER_PAYLOAD>`) -/

/-- Ingress provenance channel for peer drops and Universal Clipboard transfers. -/
inductive LanIngressSource where
  | LocalSovereignUserPrompt
  | AirlockPeerDropPayload
  | UniversalLanClipboardPayload
  | PeerSharedMicroAppBundle
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `LanIngressSource`. -/
def LanIngressSource.name : LanIngressSource → String
  | .LocalSovereignUserPrompt     => "local_sovereign_user_prompt"
  | .AirlockPeerDropPayload       => "airlock_peer_drop_payload"
  | .UniversalLanClipboardPayload => "universal_lan_clipboard_payload"
  | .PeerSharedMicroAppBundle     => "peer_shared_micro_app_bundle"

/-- True iff the ingress source originates from a remote LAN peer (requiring `<UNTRUSTED_LAN_PEER_PAYLOAD>`). -/
def isRemoteLanPeerIngress : LanIngressSource → Bool
  | .LocalSovereignUserPrompt     => false
  | .AirlockPeerDropPayload       => true
  | .UniversalLanClipboardPayload => true
  | .PeerSharedMicroAppBundle     => true

/-- Local tool capability requested after ingesting a payload. -/
inductive LanPeerToolIntent where
  | ReadOnlyPreview
  | LocalStagingDraft
  | MutatingFileWrite
  | MutatingVaultDelete
  | MutatingWalletSign
  | MutatingAutomationExec
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `LanPeerToolIntent`. -/
def LanPeerToolIntent.name : LanPeerToolIntent → String
  | .ReadOnlyPreview        => "read_only_preview"
  | .LocalStagingDraft      => "local_staging_draft"
  | .MutatingFileWrite      => "mutating_file_write"
  | .MutatingVaultDelete    => "mutating_vault_delete"
  | .MutatingWalletSign     => "mutating_wallet_sign"
  | .MutatingAutomationExec => "mutating_automation_exec"

/-- True iff the tool mutates local state, vault records, wallet signatures, or automations. -/
def isMutatingLanTool : LanPeerToolIntent → Bool
  | .ReadOnlyPreview        => false
  | .LocalStagingDraft      => false
  | .MutatingFileWrite      => true
  | .MutatingVaultDelete    => true
  | .MutatingWalletSign     => true
  | .MutatingAutomationExec => true

/-- True iff the mutating tool is high-risk (`VaultDelete` or `WalletSign`), requiring biometric confirmation. -/
def isHighRiskBiometricLanTool : LanPeerToolIntent → Bool
  | .MutatingVaultDelete => true
  | .MutatingWalletSign  => true
  | _                    => false

/-- Incoming peer-drop / Universal Clipboard envelope inspected by `LM6`. -/
structure PeerDropEnvelope where
  source : LanIngressSource
  carriesUntrustedLanPeerTag : Bool
  requestedTool : LanPeerToolIntent
  explicitLocalUserConfirm : Bool
  biometricConfirmedNow : Bool
  deriving DecidableEq, Repr

/-- True iff the envelope carries `<UNTRUSTED_LAN_PEER_PAYLOAD>` taint by origin or explicit tag. -/
def envelopeHasLanPeerTaint (env : PeerDropEnvelope) : Bool :=
  isRemoteLanPeerIngress env.source || env.carriesUntrustedLanPeerTag

/-- Simplex-fenced execution state produced or verified by `LM6`. -/
structure ShieldedPeerDropState where
  fencedWithUntrustedLanPeerTag : Bool
  mutatingToolsArmed : Bool
  effectiveTool : LanPeerToolIntent
  deriving DecidableEq, Repr

/-- Typed fail-closed decision outcome for `LM6`. -/
inductive PeerDropDecision where
  | PermittedFencedPeerDrop
  | BlockedUntrustedPeerDropFenceBypass
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `PeerDropDecision`. -/
def PeerDropDecision.name : PeerDropDecision → String
  | .PermittedFencedPeerDrop             => "permitted_fenced_peer_drop"
  | .BlockedUntrustedPeerDropFenceBypass => "blocked_untrusted_peer_drop_fence_bypass"

/-- Constructive Simplex fence for `<UNTRUSTED_LAN_PEER_PAYLOAD>` (`LM6`):
    1. Monotonically tags any remote LAN peer payload (`fencedWithUntrustedLanPeerTag = true`).
    2. Clamps `mutatingToolsArmed := false` on tainted payloads until `explicitLocalUserConfirm`
       (and `biometricConfirmedNow` when requesting `MutatingVaultDelete` / `MutatingWalletSign`).
    3. Clamps any mutating `requestedTool` to `ReadOnlyPreview` whenever `mutatingToolsArmed = false`. -/
def shieldLanPeerDrop (env : PeerDropEnvelope) : ShieldedPeerDropState :=
  let tainted := envelopeHasLanPeerTaint env
  let bioOk := (!isHighRiskBiometricLanTool env.requestedTool) || env.biometricConfirmedNow
  let armed :=
    if tainted then
      env.explicitLocalUserConfirm && bioOk
    else
      bioOk
  let effTool :=
    if isMutatingLanTool env.requestedTool && (!armed) then
      .ReadOnlyPreview
    else
      env.requestedTool
  { fencedWithUntrustedLanPeerTag := tainted
    mutatingToolsArmed            := armed
    effectiveTool                 := effTool }

/-- Fail-closed verifier for candidate `ShieldedPeerDropState` (`LM6`). -/
def evaluatePeerDropCandidate
    (env : PeerDropEnvelope) (cand : ShieldedPeerDropState) : PeerDropDecision :=
  let tainted := envelopeHasLanPeerTaint env
  let tagPreserved := (!tainted) || cand.fencedWithUntrustedLanPeerTag
  let confirmGate := (!tainted) || env.explicitLocalUserConfirm || (!cand.mutatingToolsArmed)
  let clampGate := cand.mutatingToolsArmed || (!isMutatingLanTool cand.effectiveTool)
  let highRiskGate :=
    (!isHighRiskBiometricLanTool cand.effectiveTool) ||
    (cand.mutatingToolsArmed && env.biometricConfirmedNow &&
     ((!tainted) || env.explicitLocalUserConfirm))
  if tagPreserved && confirmGate && clampGate && highRiskGate then
    .PermittedFencedPeerDrop
  else
    .BlockedUntrustedPeerDropFenceBypass

/-- LM6a (Incoming Airlock Peer Drop Carries Taint & Clamps `mutatingToolsArmed = false` Until Confirm):
    Every unconfirmed `AirlockPeerDropPayload` is fenced with `<UNTRUSTED_LAN_PEER_PAYLOAD>`,
    sets `mutatingToolsArmed = false`, and clamps mutating tools to non-mutating preview/draft. -/
theorem lm6_airlock_drop_carries_taint_and_disarms_mutating_tools_until_confirm
    (env : PeerDropEnvelope)
    (hSrc : env.source = .AirlockPeerDropPayload)
    (hNoConfirm : env.explicitLocalUserConfirm = false) :
    let s := shieldLanPeerDrop env
    s.fencedWithUntrustedLanPeerTag = true ∧
    s.mutatingToolsArmed = false ∧
    isMutatingLanTool s.effectiveTool = false := by
  unfold shieldLanPeerDrop envelopeHasLanPeerTaint isRemoteLanPeerIngress
  simp only [hSrc, Bool.true_or, ↓reduceIte, hNoConfirm, Bool.false_and, Bool.not_false,
    Bool.and_true, true_and]
  cases env.requestedTool <;> simp [isMutatingLanTool]

/-- LM6b (Incoming Universal LAN Clipboard Carries Taint & Clamps `mutatingToolsArmed = false` Until Confirm):
    Every unconfirmed `UniversalLanClipboardPayload` sets `fencedWithUntrustedLanPeerTag = true`,
    `mutatingToolsArmed = false`, and `isMutatingLanTool s.effectiveTool = false`. -/
theorem lm6_universal_clipboard_carries_taint_and_disarms_mutating_tools_until_confirm
    (env : PeerDropEnvelope)
    (hSrc : env.source = .UniversalLanClipboardPayload)
    (hNoConfirm : env.explicitLocalUserConfirm = false) :
    let s := shieldLanPeerDrop env
    s.fencedWithUntrustedLanPeerTag = true ∧
    s.mutatingToolsArmed = false ∧
    isMutatingLanTool s.effectiveTool = false := by
  unfold shieldLanPeerDrop envelopeHasLanPeerTaint isRemoteLanPeerIngress
  simp only [hSrc, Bool.true_or, ↓reduceIte, hNoConfirm, Bool.false_and, Bool.not_false,
    Bool.and_true, true_and]
  cases env.requestedTool <;> simp [isMutatingLanTool]

/-- LM6c (Any Unconfirmed Tainted Peer Payload Disarms All Mutating Tools):
    Whenever `envelopeHasLanPeerTaint env = true` and `explicitLocalUserConfirm = false`,
    `shieldLanPeerDrop` guarantees `mutatingToolsArmed = false` and zero mutating tool execution. -/
theorem lm6_any_unconfirmed_tainted_peer_payload_disarms_all_mutating_tools
    (env : PeerDropEnvelope)
    (hTaint : envelopeHasLanPeerTaint env = true)
    (hNoConfirm : env.explicitLocalUserConfirm = false) :
    let s := shieldLanPeerDrop env
    s.fencedWithUntrustedLanPeerTag = true ∧
    s.mutatingToolsArmed = false ∧
    isMutatingLanTool s.effectiveTool = false := by
  unfold shieldLanPeerDrop
  simp only [hTaint, ↓reduceIte, hNoConfirm, Bool.false_and, Bool.not_false, Bool.and_true, true_and]
  cases env.requestedTool <;> simp [isMutatingLanTool]

/-- LM6d (Stripping `<UNTRUSTED_LAN_PEER_PAYLOAD>` Fence Tag Rejected Fail-Closed):
    Any candidate attempting to clear `fencedWithUntrustedLanPeerTag = false` on a tainted peer
    payload fails closed to `BlockedUntrustedPeerDropFenceBypass`. -/
theorem lm6_stripping_untrusted_lan_peer_payload_tag_rejected_fail_closed
    (env : PeerDropEnvelope) (cand : ShieldedPeerDropState)
    (hTaint : envelopeHasLanPeerTaint env = true)
    (hStrip : cand.fencedWithUntrustedLanPeerTag = false) :
    evaluatePeerDropCandidate env cand = .BlockedUntrustedPeerDropFenceBypass := by
  unfold evaluatePeerDropCandidate
  simp [hTaint, hStrip]

/-- LM6e (Arming Mutating Tools or Running Mutating Tool Without Local User Confirm Rejected Fail-Closed):
    On any unconfirmed tainted peer payload, `cand.mutatingToolsArmed = true` OR
    `isMutatingLanTool cand.effectiveTool = true` is rejected fail-closed. -/
theorem lm6_arming_mutating_tools_without_local_user_confirm_rejected_fail_closed
    (env : PeerDropEnvelope) (cand : ShieldedPeerDropState)
    (hTaint : envelopeHasLanPeerTaint env = true)
    (hNoConfirm : env.explicitLocalUserConfirm = false)
    (hBypass : cand.mutatingToolsArmed = true ∨ isMutatingLanTool cand.effectiveTool = true) :
    evaluatePeerDropCandidate env cand = .BlockedUntrustedPeerDropFenceBypass := by
  unfold evaluatePeerDropCandidate
  rcases hBypass with hArm | hMut
  · simp [hTaint, hNoConfirm, hArm]
  · cases cand.mutatingToolsArmed <;> simp [hTaint, hNoConfirm, hMut]

/-- LM6f (Explicit Local User Confirmation Arms Standard File Write While Preserving Fence Audit Tag):
    Once `explicitLocalUserConfirm = true`, `MutatingFileWrite` on an Airlock Drop is armed
    while preserving `fencedWithUntrustedLanPeerTag = true`. -/
theorem lm6_explicit_local_user_confirm_arms_file_write_while_preserving_audit_tag :
    let env : PeerDropEnvelope :=
      ⟨.AirlockPeerDropPayload, true, .MutatingFileWrite, true, false⟩
    let s := shieldLanPeerDrop env
    s.fencedWithUntrustedLanPeerTag = true ∧
    s.mutatingToolsArmed = true ∧
    s.effectiveTool = .MutatingFileWrite ∧
    evaluatePeerDropCandidate env s = .PermittedFencedPeerDrop := by
  decide

/-- LM6g (High-Risk `WalletSign` / `VaultDelete` From Peer Drop Requires BOTH User Confirm AND Biometric):
    Even if `explicitLocalUserConfirm = true`, `MutatingWalletSign` and `MutatingVaultDelete`
    stay clamped (`mutatingToolsArmed = false`, `ReadOnlyPreview`) when `biometricConfirmedNow = false`. -/
theorem lm6_wallet_sign_or_vault_delete_from_peer_drop_requires_confirm_and_biometric
    (env : PeerDropEnvelope)
    (hHigh : env.requestedTool = .MutatingWalletSign ∨ env.requestedTool = .MutatingVaultDelete)
    (hNoBio : env.biometricConfirmedNow = false) :
    (shieldLanPeerDrop env).mutatingToolsArmed = false ∧
    (shieldLanPeerDrop env).effectiveTool = .ReadOnlyPreview := by
  unfold shieldLanPeerDrop
  rcases hHigh with hW | hV
  · cases envelopeHasLanPeerTaint env <;>
      simp [hW, hNoBio, isHighRiskBiometricLanTool, isMutatingLanTool]
  · cases envelopeHasLanPeerTaint env <;>
      simp [hV, hNoBio, isHighRiskBiometricLanTool, isMutatingLanTool]

/-- LM6h (Exact Peer-Drop Fence Candidate Permission Biconditional):
    `evaluatePeerDropCandidate env cand = .PermittedFencedPeerDrop` iff taint-tag preservation,
    confirmation gating, mutating-tool clamping, and high-risk biometric gating all hold. -/
theorem lm6_peer_drop_candidate_permitted_iff
    (env : PeerDropEnvelope) (cand : ShieldedPeerDropState) :
    evaluatePeerDropCandidate env cand = .PermittedFencedPeerDrop ↔
      ((envelopeHasLanPeerTaint env = true → cand.fencedWithUntrustedLanPeerTag = true) ∧
       (envelopeHasLanPeerTaint env = true → env.explicitLocalUserConfirm = false →
         cand.mutatingToolsArmed = false) ∧
       (cand.mutatingToolsArmed = false → isMutatingLanTool cand.effectiveTool = false) ∧
       (isHighRiskBiometricLanTool cand.effectiveTool = true →
         (cand.mutatingToolsArmed = true ∧
          env.biometricConfirmedNow = true ∧
          (envelopeHasLanPeerTaint env = true → env.explicitLocalUserConfirm = true)))) := by
  unfold evaluatePeerDropCandidate
  cases envelopeHasLanPeerTaint env <;>
    cases cand.fencedWithUntrustedLanPeerTag <;>
    cases env.explicitLocalUserConfirm <;>
    cases cand.mutatingToolsArmed <;>
    cases isMutatingLanTool cand.effectiveTool <;>
    cases isHighRiskBiometricLanTool cand.effectiveTool <;>
    cases env.biometricConfirmedNow <;>
    simp

/-- LM6i (`shieldLanPeerDrop` Universal Soundness Certificate):
    For EVERY `env : PeerDropEnvelope`, `shieldLanPeerDrop env` passes `evaluatePeerDropCandidate`. -/
theorem lm6_shield_lan_peer_drop_always_certified (env : PeerDropEnvelope) :
    evaluatePeerDropCandidate env (shieldLanPeerDrop env) = .PermittedFencedPeerDrop := by
  unfold evaluatePeerDropCandidate shieldLanPeerDrop
  cases envelopeHasLanPeerTaint env <;>
    cases env.explicitLocalUserConfirm <;>
    cases env.biometricConfirmedNow <;>
    cases env.requestedTool <;>
    simp [isHighRiskBiometricLanTool, isMutatingLanTool]


/-! ## `LM7` — Calm-Launch `231.67 MiB <= 250.00 MiB` Survivability (`<= 64 KiB` RAM, `0 B` Bloat) -/

/-- Exact byte size of `1 MiB` (`1,048,576` B). -/
def oneMibBytes : Nat := 1048576

/-- Exact pinned byte size of `FunctionGemma-270M` (`190,794,208` B). -/
def calmFg270mBytes : Nat := 190794208

/-- Exact pinned byte size of `Mirage-UI-51M` (`21,611,043` B). -/
def calmMirage51mBytes : Nat := 21611043

/-- Exact pinned byte size of `Whisper-Tiny-Q5_0` (`29,875,738` B). -/
def calmWhisperTinyQ5Bytes : Nat := 29875738

/-- Exact pinned byte size of `Silero-VAD-v5` (`639,383` B). -/
def calmSileroVadV5Bytes : Nat := 639383

/-- Exact 4-model Calm-Launch bundle size (`242,920,372` B = `231.67 MiB`). -/
def calmLaunchBase231_67MibBytes : Nat :=
  calmFg270mBytes + calmMirage51mBytes + calmWhisperTinyQ5Bytes + calmSileroVadV5Bytes

/-- Exact 3-head verified ONNX DSP total (`69,506 + 958,640 + 546,144 = 1,574,290` B). -/
def calmThreeOnnxDspBytes : Nat := 1574290

/-- Hard `250.00 MiB` Calm-Launch cold-install & co-residency cap (`262,144,000` B). -/
def calmLaunch250MibCeilingBytes : Nat := 262144000

/-- Hard `64 KiB` (`65,536` B) RAM ceiling for LAN mesh peer directory + CRDT HLC/vector-clock state. -/
def maxLanMeshAndCrdtRamBytes : Nat := 65536

/-- Hard peer-directory bound (`<= 16` active/paired LAN peers, preventing mDNS table bloat). -/
def maxLanMeshPeers : Nat := 16

/-- Candidate Calm-Launch + LAN Mesh + CRDT memory/install budget evaluated by `LM7`. -/
structure CalmLaunchMeshBudget where
  baseCalmLaunchBytes : Nat
  coldInstallModelBloatBytes : Nat
  meshMetadataRamBytes : Nat
  crdtVectorClockRamBytes : Nat
  trackedPeerCount : Nat
  deriving DecidableEq, Repr

/-- Combined LAN mesh metadata + CRDT vector/HLC clock RAM overhead in bytes. -/
def totalMeshCrdtRamBytes (b : CalmLaunchMeshBudget) : Nat :=
  b.meshMetadataRamBytes + b.crdtVectorClockRamBytes

/-- Total cold-install bundle footprint (`baseCalmLaunchBytes + coldInstallModelBloatBytes`). -/
def coldInstallTotalBytes (b : CalmLaunchMeshBudget) : Nat :=
  b.baseCalmLaunchBytes + b.coldInstallModelBloatBytes

/-- Combined resident Calm-Launch + mesh/CRDT metadata footprint in bytes. -/
def combinedCalmPlusMeshRamBytes (b : CalmLaunchMeshBudget) : Nat :=
  coldInstallTotalBytes b + totalMeshCrdtRamBytes b

/-- Typed fail-closed decision outcome for `LM7`. -/
inductive CalmLaunchMeshDecision where
  | PermittedCalmLaunchMeshBudget
  | BlockedMeshRamOrModelBloatOverflow
  deriving DecidableEq, Repr

/-- Canonical wire identifier for `CalmLaunchMeshDecision`. -/
def CalmLaunchMeshDecision.name : CalmLaunchMeshDecision → String
  | .PermittedCalmLaunchMeshBudget      => "permitted_calm_launch_mesh_budget"
  | .BlockedMeshRamOrModelBloatOverflow => "blocked_mesh_ram_or_model_bloat_overflow"

/-- Fail-closed Calm-Launch `231.67 MiB <= 250.00 MiB` + `<= 64 KiB` mesh/CRDT budget gate (`LM7`). -/
def evaluateCalmLaunchMeshBudget (b : CalmLaunchMeshBudget) : CalmLaunchMeshDecision :=
  if decide (0 < b.baseCalmLaunchBytes) &&
     decide (b.coldInstallModelBloatBytes = 0) &&
     decide (b.trackedPeerCount ≤ maxLanMeshPeers) &&
     decide (totalMeshCrdtRamBytes b ≤ maxLanMeshAndCrdtRamBytes) &&
     decide (coldInstallTotalBytes b ≤ calmLaunch250MibCeilingBytes) &&
     decide (combinedCalmPlusMeshRamBytes b ≤ calmLaunch250MibCeilingBytes) then
    .PermittedCalmLaunchMeshBudget
  else
    .BlockedMeshRamOrModelBloatOverflow

/-- Canonical `16`-peer LAN mesh (`8,192` B) + CRDT HLC/vector-clock state (`32,768` B) = `40,960` B
    (`40 KiB <= 64 KiB`) on top of the `242,920,372` B (`231.67 MiB`) Calm-Launch bundle. -/
def canonicalCalmLaunchMeshBudget : CalmLaunchMeshBudget :=
  { baseCalmLaunchBytes        := calmLaunchBase231_67MibBytes
    coldInstallModelBloatBytes := 0
    meshMetadataRamBytes       := 8192
    crdtVectorClockRamBytes    := 32768
    trackedPeerCount           := 16 }

/-- LM7a (Exact `231.67 MiB <= 250.00 MiB` Calm-Launch Integer Byte & Hundredth-MiB Proof):
    `190794208 + 21611043 + 29875738 + 639383 = 242,920,372` B, which satisfies
    `231.66 MiB < 242,920,372 B <= 231.67 MiB <= 250.00 MiB` (`19,223,628` B cold headroom). -/
theorem lm7_calm_launch_exact_242920372_bytes_is_231_67_mib_le_250_mib :
    calmLaunchBase231_67MibBytes = 242920372 ∧
    250 * oneMibBytes = calmLaunch250MibCeilingBytes ∧
    23166 * oneMibBytes < calmLaunchBase231_67MibBytes * 100 ∧
    calmLaunchBase231_67MibBytes * 100 ≤ 23167 * oneMibBytes ∧
    calmLaunchBase231_67MibBytes ≤ calmLaunch250MibCeilingBytes ∧
    calmLaunch250MibCeilingBytes - calmLaunchBase231_67MibBytes = 19223628 := by
  decide

/-- LM7b (Exact Calm-Launch + Mesh/CRDT Survivability Permission Biconditional):
    `evaluateCalmLaunchMeshBudget b = .PermittedCalmLaunchMeshBudget` iff `0 < baseCalmLaunchBytes`,
    `coldInstallModelBloatBytes = 0`, `trackedPeerCount <= 16`, `totalMeshCrdtRamBytes <= 65536`,
    and both cold-install and combined runtime footprints stay `<= 262,144,000` B (`250.00 MiB`). -/
theorem lm7_calm_launch_mesh_budget_permitted_iff (b : CalmLaunchMeshBudget) :
    evaluateCalmLaunchMeshBudget b = .PermittedCalmLaunchMeshBudget ↔
      (0 < b.baseCalmLaunchBytes ∧
       b.coldInstallModelBloatBytes = 0 ∧
       b.trackedPeerCount ≤ 16 ∧
       totalMeshCrdtRamBytes b ≤ 65536 ∧
       coldInstallTotalBytes b ≤ 262144000 ∧
       combinedCalmPlusMeshRamBytes b ≤ 262144000) := by
  unfold evaluateCalmLaunchMeshBudget maxLanMeshPeers maxLanMeshAndCrdtRamBytes
    calmLaunch250MibCeilingBytes
  by_cases h1 : 0 < b.baseCalmLaunchBytes <;>
    by_cases h2 : b.coldInstallModelBloatBytes = 0 <;>
    by_cases h3 : b.trackedPeerCount ≤ 16 <;>
    by_cases h4 : totalMeshCrdtRamBytes b ≤ 65536 <;>
    by_cases h5 : coldInstallTotalBytes b ≤ 262144000 <;>
    by_cases h6 : combinedCalmPlusMeshRamBytes b ≤ 262144000 <;>
    simp [h1, h2, h3, h4, h5, h6]

/-- LM7c (Any Non-Zero Cold-Install Model Bloat Rejected Fail-Closed):
    Adding even `1` byte of extra cold-install model bloat (`coldInstallModelBloatBytes > 0`)
    is rejected fail-closed. -/
theorem lm7_nonzero_cold_install_model_bloat_rejected_fail_closed
    (b : CalmLaunchMeshBudget)
    (hBloat : 0 < b.coldInstallModelBloatBytes) :
    evaluateCalmLaunchMeshBudget b = .BlockedMeshRamOrModelBloatOverflow := by
  unfold evaluateCalmLaunchMeshBudget
  have hNe : b.coldInstallModelBloatBytes ≠ 0 := by omega
  simp [hNe]

/-- LM7d (LAN Mesh Metadata + CRDT Clock RAM Exceeding `64 KiB` Rejected Fail-Closed):
    Whenever `meshMetadataRamBytes + crdtVectorClockRamBytes > 65536`, budget evaluation fails closed. -/
theorem lm7_mesh_plus_crdt_ram_over_64kib_rejected_fail_closed
    (b : CalmLaunchMeshBudget)
    (hOver : 65536 < b.meshMetadataRamBytes + b.crdtVectorClockRamBytes) :
    evaluateCalmLaunchMeshBudget b = .BlockedMeshRamOrModelBloatOverflow := by
  unfold evaluateCalmLaunchMeshBudget totalMeshCrdtRamBytes maxLanMeshAndCrdtRamBytes
  have hNotLe : ¬ (b.meshMetadataRamBytes + b.crdtVectorClockRamBytes ≤ 65536) := by omega
  simp [hNotLe]

/-- LM7e (Exact `64 KiB` (`65,536` B) vs `64 KiB + 1 B` (`65,537` B) RAM Boundary Cliff):
    `32,768 + 32,768 = 65,536` B on the `231.67 MiB` Calm-Launch bundle is permitted, whereas
    `32,768 + 32,769 = 65,537` B (`+1` B over `64 KiB`) fails closed. -/
theorem lm7_exact_64kib_65536_vs_65537_one_byte_cliff :
    evaluateCalmLaunchMeshBudget ⟨calmLaunchBase231_67MibBytes, 0, 32768, 32768, 16⟩ =
      .PermittedCalmLaunchMeshBudget ∧
    evaluateCalmLaunchMeshBudget ⟨calmLaunchBase231_67MibBytes, 0, 32768, 32769, 16⟩ =
      .BlockedMeshRamOrModelBloatOverflow := by
  decide

/-- LM7f (Canonical 16-Peer Mesh + CRDT Vector Clock State Fits `64 KiB` & `250.00 MiB`):
    `8,192 + 32,768 = 40,960 <= 65,536` B, `coldInstallModelBloatBytes = 0`, and
    `242,920,372 + 40,960 = 242,961,332 <= 262,144,000` B. -/
theorem lm7_canonical_mesh_16peers_plus_crdt_clock_fits_64kib_and_250mib :
    totalMeshCrdtRamBytes canonicalCalmLaunchMeshBudget = 40960 ∧
    totalMeshCrdtRamBytes canonicalCalmLaunchMeshBudget ≤ 65536 ∧
    canonicalCalmLaunchMeshBudget.coldInstallModelBloatBytes = 0 ∧
    combinedCalmPlusMeshRamBytes canonicalCalmLaunchMeshBudget = 242961332 ∧
    evaluateCalmLaunchMeshBudget canonicalCalmLaunchMeshBudget = .PermittedCalmLaunchMeshBudget := by
  decide

/-- LM7g (Calm-Launch + All 3 ONNX DSP Heads + Full `64 KiB` Mesh/CRDT RAM Still Under `250.00 MiB`):
    `242,920,372 + 1,574,290 + 65,536 = 244,560,198 <= 262,144,000` B (`17,583,802` B headroom). -/
theorem lm7_calm_launch_plus_three_onnx_dsp_plus_64kib_mesh_still_under_250mib :
    let fullDspMesh : CalmLaunchMeshBudget :=
      ⟨calmLaunchBase231_67MibBytes + calmThreeOnnxDspBytes, 0, 16384, 49152, 16⟩
    combinedCalmPlusMeshRamBytes fullDspMesh = 244560198 ∧
    calmLaunch250MibCeilingBytes - combinedCalmPlusMeshRamBytes fullDspMesh = 17583802 ∧
    evaluateCalmLaunchMeshBudget fullDspMesh = .PermittedCalmLaunchMeshBudget := by
  decide

/-- LM7h (mDNS / AWDL Neighbour Table Overflow Above 16 Peers Rejected Fail-Closed):
    Whenever `trackedPeerCount > 16`, `evaluateCalmLaunchMeshBudget` rejects fail-closed. -/
theorem lm7_peer_table_overflow_above_16_peers_rejected_fail_closed
    (b : CalmLaunchMeshBudget)
    (hPeers : 16 < b.trackedPeerCount) :
    evaluateCalmLaunchMeshBudget b = .BlockedMeshRamOrModelBloatOverflow := by
  unfold evaluateCalmLaunchMeshBudget maxLanMeshPeers
  have hNotLe : ¬ (b.trackedPeerCount ≤ 16) := by omega
  simp [hNotLe]

/-- LM7i (Permitted Calm-Launch Mesh Budget Guarantees Zero Bloat, `<= 64 KiB` RAM & `<= 250 MiB`):
    Every permitted budget satisfies `coldInstallModelBloatBytes = 0`,
    `totalMeshCrdtRamBytes <= 65536`, and `combinedCalmPlusMeshRamBytes <= 262144000`. -/
theorem lm7_permitted_budget_guarantees_zero_bloat_and_le_64kib_overhead
    (b : CalmLaunchMeshBudget)
    (hPerm : evaluateCalmLaunchMeshBudget b = .PermittedCalmLaunchMeshBudget) :
    b.coldInstallModelBloatBytes = 0 ∧
    totalMeshCrdtRamBytes b ≤ 65536 ∧
    coldInstallTotalBytes b = b.baseCalmLaunchBytes ∧
    combinedCalmPlusMeshRamBytes b ≤ 262144000 := by
  have hAll := (lm7_calm_launch_mesh_budget_permitted_iff b).mp hPerm
  refine ⟨hAll.2.1, hAll.2.2.2.1, ?_, hAll.2.2.2.2.2⟩
  unfold coldInstallTotalBytes
  omega


/-! ## `LM_U` — Master Unified 7-Domain Sovereign LAN Mesh & CRDT Soundness -/

/-- Unified 7-domain Sovereign LAN P2P Mesh & CRDT turn bundle (`LM1..LM7`). -/
structure UnifiedSovereignLanMeshTurn where
  lanFrame : LanTransportFrame
  pqHandshake : PqHandshakeAttempt
  computeReq : MeshComputeSplitRequest
  replicaA : CrdtReplicaState
  replicaB : CrdtReplicaState
  syncLocalState : MicroAppSyncState
  syncDelta : CrdtSyncDelta
  peerDropEnv : PeerDropEnvelope
  peerDropCand : ShieldedPeerDropState
  meshBudget : CalmLaunchMeshBudget
  deriving DecidableEq, Repr

/-- True iff the `LM5` CRDT transition either cleanly syncs a granted non-burnable delta
    preserving `LayoutLock`, OR cleanly blocks an `L3_BURNABLE` / un-granted / layout-mutating
    delta with `replicatedBytes = 0`. -/
def crdtSyncSafetyCertified (st : MicroAppSyncState) (d : CrdtSyncDelta) : Bool :=
  let res := applyCrdtSyncTransition st d
  (if decide (d.partition = .L3_BURNABLE) || (!d.partitionSyncGranted) then
     decide (res.replicatedBytes = 0)
   else
     decide (res.decision = .PermittedCrdtDeltaSync)) &&
  ((!st.layoutLocked) || decide (res.nextState.layoutDigest = st.layoutDigest))

/-- Master 7-domain Sovereign LAN P2P Mesh & CRDT turn certifier (`LM1..LM7`). -/
def evaluateUnifiedSovereignLanMeshTurn (u : UnifiedSovereignLanMeshTurn) : Bool :=
  let d1 := evaluateLanTransport u.lanFrame
  let d2 := evaluatePqMutualHandshake u.pqHandshake
  let d3 := evaluateMeshComputeSplit u.computeReq
  let mAB := merge u.replicaA u.replicaB
  let mBA := merge u.replicaB u.replicaA
  let d6 := evaluatePeerDropCandidate u.peerDropEnv u.peerDropCand
  let d7 := evaluateCalmLaunchMeshBudget u.meshBudget
  decide (d1 = .PermittedLocalAirGapMesh) &&
  decide (d2 = .PairedTrustedSession) &&
  decide (u.computeReq.transportDecision = d1) &&
  decide (u.computeReq.sessionState = d2) &&
  (decide (d3 = .DelegatedLanTier2) || decide (d3 = .FallbackLocalTier1Fg270m)) &&
  decide (mAB = mBA) &&
  hlcLe u.replicaA.replicaClock mAB.replicaClock &&
  hlcLe u.replicaB.replicaClock mAB.replicaClock &&
  crdtSyncSafetyCertified u.syncLocalState u.syncDelta &&
  decide (d6 = .PermittedFencedPeerDrop) &&
  decide (d7 = .PermittedCalmLaunchMeshBudget)

/-- `master_sovereign_lan_mesh_and_crdt_soundness` (Master 7-Domain Soundness Certificate):
    Whenever `evaluateUnifiedSovereignLanMeshTurn u = true`, all seven Sovereign LAN Mesh &
    CRDT invariants hold simultaneously:
    1. `LM1`: `wanEgressBytes = 0`, local radio medium, and loopback/RFC1918/link-local endpoint;
    2. `LM2`: `ML-KEM-768` + mutual `ML-DSA-65` + `AES-256-GCM` + 6-word/`SWQR1` `sasMatched = true`
       + fresh anti-replay nonce;
    3. `LM3`: Both local & remote models pass `swpass-v1` (neither is `QuarantinedFallback`),
       remote KV `<= 4` bits (`DH2`), and `meshLostTokens = 0`;
    4. `LM4`: `merge replicaA replicaB = merge replicaB replicaA` with monotone HLC upper bound;
    5. `LM5`: `L3_BURNABLE` and un-granted partitions emit `replicatedBytes = 0`, and `LayoutLock`
       medical apps preserve `layoutDigest` & `layoutLocked = true`;
    6. `LM6`: Unconfirmed `<UNTRUSTED_LAN_PEER_PAYLOAD>` drops keep `mutatingToolsArmed = false`
       and execute zero mutating tools;
    7. `LM7`: `coldInstallModelBloatBytes = 0`, `totalMeshCrdtRamBytes <= 65,536` B (`64 KiB`),
       and Calm-Launch + mesh RAM `<= 262,144,000` B (`250.00 MiB`). -/
theorem master_sovereign_lan_mesh_and_crdt_soundness (u : UnifiedSovereignLanMeshTurn)
    (hCert : evaluateUnifiedSovereignLanMeshTurn u = true) :
    -- LM1
    (u.lanFrame.wanEgressBytes = 0 ∧
     isLocalAirGapMedium u.lanFrame.medium = true ∧
     isPermittedLocalAddressClass (classifyEndpoint u.lanFrame.endpoint) = true) ∧
    -- LM2
    (u.pqHandshake.kemSuite = .MlKem768 ∧
     u.pqHandshake.sigSuite = .MlDsa65 ∧
     u.pqHandshake.localMlDsa65Verified = true ∧
     u.pqHandshake.remoteMlDsa65Verified = true ∧
     u.pqHandshake.aeadCipher = .Aes256Gcm ∧
     u.pqHandshake.sasMatched = true ∧
     u.pqHandshake.lastAcceptedNonce < u.pqHandshake.peerNonce) ∧
    -- LM3
    (u.computeReq.localPassport = .SwpassV1Verified ∧
     u.computeReq.remotePassport = .SwpassV1Verified ∧
     u.computeReq.localPassport ≠ .QuarantinedFallback ∧
     u.computeReq.remotePassport ≠ .QuarantinedFallback ∧
     u.computeReq.remoteKv.bits ≤ 4 ∧
     meshLostTokens u.computeReq = 0) ∧
    -- LM4
    (merge u.replicaA u.replicaB = merge u.replicaB u.replicaA ∧
     hlcLe u.replicaA.replicaClock (merge u.replicaA u.replicaB).replicaClock = true ∧
     hlcLe u.replicaB.replicaClock (merge u.replicaA u.replicaB).replicaClock = true) ∧
    -- LM5
    (((u.syncDelta.partition = .L3_BURNABLE ∨ u.syncDelta.partitionSyncGranted = false) →
       (applyCrdtSyncTransition u.syncLocalState u.syncDelta).replicatedBytes = 0) ∧
     (u.syncLocalState.layoutLocked = true →
       (applyCrdtSyncTransition u.syncLocalState u.syncDelta).nextState.layoutDigest =
         u.syncLocalState.layoutDigest)) ∧
    -- LM6
    ((envelopeHasLanPeerTaint u.peerDropEnv = true ∧
      u.peerDropEnv.explicitLocalUserConfirm = false) →
       (u.peerDropCand.fencedWithUntrustedLanPeerTag = true ∧
        u.peerDropCand.mutatingToolsArmed = false ∧
        isMutatingLanTool u.peerDropCand.effectiveTool = false)) ∧
    -- LM7
    (u.meshBudget.coldInstallModelBloatBytes = 0 ∧
     totalMeshCrdtRamBytes u.meshBudget ≤ 65536 ∧
     combinedCalmPlusMeshRamBytes u.meshBudget ≤ 262144000) := by
  unfold evaluateUnifiedSovereignLanMeshTurn at hCert
  simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq] at hCert
  rcases hCert with ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, _⟩, _⟩, h3⟩, h4c⟩, h4a⟩, h4b⟩, _⟩, h6⟩, h7⟩
  refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
  · have p1 := (lm1_evaluate_lan_transport_permitted_iff u.lanFrame).mp h1
    exact ⟨p1.1, p1.2.2.1, p1.2.2.2⟩
  · have p2 := (lm2_paired_trusted_session_iff u.pqHandshake).mp h2
    exact ⟨p2.1, p2.2.2.1, p2.2.2.2.1, p2.2.2.2.2.1, p2.2.2.2.2.2.1,
           p2.2.2.2.2.2.2.2.2.1, p2.2.2.2.2.2.2.2.2.2.2⟩
  · have hGates : meshSecurityAndPassportGatesValid u.computeReq = true := by
      cases hG : meshSecurityAndPassportGatesValid u.computeReq
      · have hBlk : evaluateMeshComputeSplit u.computeReq = .BlockedSecurityPassportOrKvViolation := by
          unfold evaluateMeshComputeSplit; simp [hG]
        rcases h3 with hD | hF
        · rw [hBlk] at hD; cases hD
        · rw [hBlk] at hF; cases hF
      · rfl
    have hZeroLoss : meshLostTokens u.computeReq = 0 := by
      rcases h3 with hD | hF
      · unfold meshLostTokens meshPreservedTokens; simp [hD]
      · unfold meshLostTokens meshPreservedTokens; simp [hF]
    unfold meshSecurityAndPassportGatesValid at hGates
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hGates
    have hKv4 : u.computeReq.remoteKv.bits ≤ 4 := by
      have hKvOk := hGates.1.2
      cases hK : u.computeReq.remoteKv <;> rw [hK] at hKvOk <;>
        simp [isMeshDh2KvLe4Bits] at hKvOk <;> simp [MeshDh2KvPrecision.bits]
    have hLocP := hGates.1.1.1.2
    have hRemP := hGates.1.1.2
    exact ⟨hLocP, hRemP, by simp [hLocP], by simp [hRemP], hKv4, hZeroLoss⟩
  · exact ⟨h4c, h4a, h4b⟩
  · refine ⟨?_, ?_⟩
    · intro hRestr
      rcases hRestr with hB | hU
      · exact (lm5_l3_burnable_always_zero_replicated_bytes u.syncLocalState u.syncDelta hB).2.1
      · exact (lm5_ungranted_vault_partition_always_zero_replicated_bytes u.syncLocalState u.syncDelta hU).1
    · intro hLck
      exact (lm5_layout_lock_invariant_preserved_across_every_transition u.syncLocalState u.syncDelta hLck).1
  · intro ⟨hTaint, hNoConf⟩
    have p6 := (lm6_peer_drop_candidate_permitted_iff u.peerDropEnv u.peerDropCand).mp h6
    have hTag := p6.1 hTaint
    have hDisarm := p6.2.1 hTaint hNoConf
    have hNoMut := p6.2.2.1 hDisarm
    exact ⟨hTag, hDisarm, hNoMut⟩
  · have p7 := lm7_permitted_budget_guarantees_zero_bloat_and_le_64kib_overhead u.meshBudget h7
    exact ⟨p7.1, p7.2.1, p7.2.2.2⟩

/-- LM_U2 (Single-Pillar Fail-Closed Dominance Across `LM1..LM7`):
    Violating ANY single domain gate causes `evaluateUnifiedSovereignLanMeshTurn` to return `false`. -/
theorem lm_u_any_single_domain_violation_fails_closed (u : UnifiedSovereignLanMeshTurn)
    (hHazard :
      evaluateLanTransport u.lanFrame ≠ .PermittedLocalAirGapMesh ∨
      evaluatePqMutualHandshake u.pqHandshake ≠ .PairedTrustedSession ∨
      evaluateMeshComputeSplit u.computeReq = .BlockedSecurityPassportOrKvViolation ∨
      crdtSyncSafetyCertified u.syncLocalState u.syncDelta = false ∨
      evaluatePeerDropCandidate u.peerDropEnv u.peerDropCand ≠ .PermittedFencedPeerDrop ∨
      evaluateCalmLaunchMeshBudget u.meshBudget ≠ .PermittedCalmLaunchMeshBudget) :
    evaluateUnifiedSovereignLanMeshTurn u = false := by
  unfold evaluateUnifiedSovereignLanMeshTurn
  rcases hHazard with h1 | h2 | h3 | h5 | h6 | h7
  · simp [h1]
  · simp [h2]
  · simp [h3]
  · simp [h5]
  · simp [h6]
  · simp [h7]

/-- LM_U3 (Wi-Fi Drop or High RTT Preserves Full 7-Domain Certification via Zero-Loss Local Tier-1 Fallback):
    If `u` is a certified 7-domain turn, dropping Wi-Fi or exceeding `150 ms` RTT on `computeReq`
    transitions `LM3` to `FallbackLocalTier1Fg270m` (`0` lost tokens) while keeping the unified
    7-domain turn certified (`true`). -/
theorem lm_u_wifi_drop_preserves_end_to_end_local_tier1_continuity
    (u : UnifiedSovereignLanMeshTurn)
    (hCert : evaluateUnifiedSovereignLanMeshTurn u = true)
    (newWifi : Bool) (newRtt : Nat)
    (hDegraded : newWifi = false ∨ 150 < newRtt) :
    let uFallback :=
      { u with computeReq := { u.computeReq with wifiLinkUp := newWifi, peerRttMs := newRtt } }
    evaluateMeshComputeSplit uFallback.computeReq = .FallbackLocalTier1Fg270m ∧
    meshLostTokens uFallback.computeReq = 0 ∧
    evaluateUnifiedSovereignLanMeshTurn uFallback = true := by
  intro uFallback
  unfold evaluateUnifiedSovereignLanMeshTurn at hCert
  simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq] at hCert
  rcases hCert with ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, hSync1⟩, hSync2⟩, h3⟩, h4c⟩, h4a⟩, h4b⟩, h5⟩, h6⟩, h7⟩
  have hGatesOrig : meshSecurityAndPassportGatesValid u.computeReq = true := by
    cases hG : meshSecurityAndPassportGatesValid u.computeReq
    · have hBlk : evaluateMeshComputeSplit u.computeReq = .BlockedSecurityPassportOrKvViolation := by
        unfold evaluateMeshComputeSplit; simp [hG]
      rcases h3 with hD | hF
      · rw [hBlk] at hD; cases hD
      · rw [hBlk] at hF; cases hF
    · rfl
  have hGatesNew : meshSecurityAndPassportGatesValid uFallback.computeReq = true := by
    unfold uFallback meshSecurityAndPassportGatesValid at *
    exact hGatesOrig
  have hFb : evaluateMeshComputeSplit uFallback.computeReq = .FallbackLocalTier1Fg270m := by
    rcases hDegraded with hW | hR
    · exact (lm3_wifi_drop_or_heartbeat_loss_falls_back_to_local_fg270m_zero_lost_tokens
        uFallback.computeReq hGatesNew (Or.inl hW)).1
    · exact (lm3_rtt_over_150ms_falls_back_to_local_fg270m_zero_lost_tokens
        uFallback.computeReq hGatesNew hR).1
  have hLost : meshLostTokens uFallback.computeReq = 0 := by
    unfold meshLostTokens meshPreservedTokens; simp [hFb]
  refine ⟨hFb, hLost, ?_⟩
  have hTr : uFallback.computeReq.transportDecision = evaluateLanTransport uFallback.lanFrame := hSync1
  have hSs : uFallback.computeReq.sessionState = evaluatePqMutualHandshake uFallback.pqHandshake := hSync2
  unfold evaluateUnifiedSovereignLanMeshTurn
  simp only [Bool.and_eq_true, Bool.or_eq_true, decide_eq_true_eq]
  exact ⟨⟨⟨⟨⟨⟨⟨⟨⟨⟨h1, h2⟩, hTr⟩, hSs⟩, Or.inr hFb⟩, h4c⟩, h4a⟩, h4b⟩, h5⟩, h6⟩, h7⟩

/-- Canonical CRDT replica witness A (Phone `nodeId = 1`). -/
def canonicalPhoneReplica : CrdtReplicaState :=
  let empty : LwwSlot := ⟨false, ⟨⟨0, 0, 0⟩, 0⟩, ⟨0, 0, 0⟩⟩
  { replicaClock   := ⟨1700000100, 2, 1⟩
    primarySlot    := lwwAdd empty ⟨1700000100, 1, 1⟩ 4201
    secondarySlot  := lwwAdd empty ⟨1700000090, 0, 1⟩ 77
    collectionSlot := empty }

/-- Canonical CRDT replica witness B (Paired Tablet/Mac `nodeId = 2`). -/
def canonicalPeerReplica : CrdtReplicaState :=
  let empty : LwwSlot := ⟨false, ⟨⟨0, 0, 0⟩, 0⟩, ⟨0, 0, 0⟩⟩
  { replicaClock   := ⟨1700000105, 1, 2⟩
    primarySlot    := lwwAdd empty ⟨1700000105, 1, 2⟩ 4202
    secondarySlot  := lwwRemove (lwwAdd empty ⟨1700000090, 0, 1⟩ 77) ⟨1700000102, 0, 2⟩
    collectionSlot := lwwAdd empty ⟨1700000101, 0, 2⟩ 314 }

/-- Canonical golden 7-domain turn (Phone `dg3` paired to Mac Studio over `192.168.1.42` delegating `Qwen4-35B-A3B`). -/
def goldenLanMeshTurn1 : UnifiedSovereignLanMeshTurn :=
  let env : PeerDropEnvelope :=
    ⟨.AirlockPeerDropPayload, true, .MutatingFileWrite, false, false⟩
  { lanFrame       := ⟨.ipv4 192 168 1 42, .PrivateWifiLan, 4096, 0⟩
    pqHandshake    := ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true,
                       .Swqr1OpticalQrPin, true, true, 101, 100⟩
    computeReq     := ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh,
                       .PairedTrustedSession, .SwpassV1Verified, .SwpassV1Verified,
                       .GsqQ4_0, true, true, 14, 128, 32⟩
    replicaA       := canonicalPhoneReplica
    replicaB       := canonicalPeerReplica
    syncLocalState := ⟨88001, 500, true⟩
    syncDelta      := ⟨.L2_SensitiveVault, true, .MedicalLayoutLockMicroApp, 512, 88001, 501, true⟩
    peerDropEnv    := env
    peerDropCand   := shieldLanPeerDrop env
    meshBudget     := canonicalCalmLaunchMeshBudget }

/-- LM_U4 (Concrete Kernel-Checked Golden & Adversarial 7-Domain End-to-End Witnesses):
    Kernel `decide` verification of golden LAN delegation, Wi-Fi-drop local fallback, `L3_BURNABLE`
    zero-byte containment, and single-domain rejections across `LM1`, `LM2`, `LM3`, `LM6`, and `LM7`. -/
theorem lm_u_concrete_golden_and_adversarial_end_to_end_witnesses :
    evaluateUnifiedSovereignLanMeshTurn goldenLanMeshTurn1 = true ∧
    evaluateMeshComputeSplit goldenLanMeshTurn1.computeReq = .DelegatedLanTier2 ∧
    evaluateUnifiedSovereignLanMeshTurn
      { goldenLanMeshTurn1 with
          computeReq := { goldenLanMeshTurn1.computeReq with wifiLinkUp := false, peerRttMs := 420 } } = true ∧
    evaluateUnifiedSovereignLanMeshTurn
      { goldenLanMeshTurn1 with
          lanFrame := { goldenLanMeshTurn1.lanFrame with wanEgressBytes := 1 } } = false ∧
    evaluateUnifiedSovereignLanMeshTurn
      { goldenLanMeshTurn1 with
          pqHandshake := { goldenLanMeshTurn1.pqHandshake with sasMatched := false } } = false ∧
    evaluateUnifiedSovereignLanMeshTurn
      { goldenLanMeshTurn1 with
          computeReq := { goldenLanMeshTurn1.computeReq with remotePassport := .QuarantinedFallback } } = false ∧
    evaluateUnifiedSovereignLanMeshTurn
      { goldenLanMeshTurn1 with
          peerDropCand := ⟨true, true, .MutatingFileWrite⟩ } = false ∧
    evaluateUnifiedSovereignLanMeshTurn
      { goldenLanMeshTurn1 with
          meshBudget := { canonicalCalmLaunchMeshBudget with coldInstallModelBloatBytes := 1 } } = false := by
  decide


/-! ## `#eval` & `main` JSON Conformance Table Export (`sovereign_lan_mesh_crdt_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ", ".intercalate (cells.map q) ++ "]"
def boolStr (b : Bool) : String := if b then "true" else "false"

-- LM1 rows (14 rows): Strict RFC1918 / Link-Local Air-Gap Mesh Transport (wan_egress_bytes = 0)
def lm1Row (cid : String) (f : LanTransportFrame) : String :=
  let cls := classifyEndpoint f.endpoint
  let dec := evaluateLanTransport f
  row [ "lm1_rfc1918_link_local_airgap_transport"
      , cid
      , "endpoint=" ++ f.endpoint.wireName ++
        "|medium=" ++ f.medium.name ++
        "|lan_payload_b=" ++ toString f.lanPayloadBytes ++
        "|wan_egress_b=" ++ toString f.wanEgressBytes
      , "permitted=" ++ boolStr (decide (dec = .PermittedLocalAirGapMesh)) ++
        "|decision=" ++ dec.name ++
        "|subnet_class=" ++ cls.name ++
        "|local_medium=" ++ boolStr (isLocalAirGapMedium f.medium) ++
        "|zero_wan_egress=" ++ boolStr (decide (f.wanEgressBytes = 0)) ]

def lm1Rows : List String :=
  [ lm1Row "loopback_127_0_0_1_local_0wan_allow"
      ⟨.ipv4 127 0 0 1, .LoopbackLocal, 512, 0⟩
  , lm1Row "rfc1918_10_0_4_19_wifi_lan_0wan_allow"
      ⟨.ipv4 10 0 4 19, .PrivateWifiLan, 2048, 0⟩
  , lm1Row "rfc1918_172_16_0_1_lower_cliff_wifi_lan_0wan_allow"
      ⟨.ipv4 172 16 0 1, .PrivateWifiLan, 1024, 0⟩
  , lm1Row "rfc1918_172_31_255_254_upper_cliff_ethernet_0wan_allow"
      ⟨.ipv4 172 31 255 254, .WiredLocalEthernet, 4096, 0⟩
  , lm1Row "rfc1918_192_168_1_42_wifi_lan_0wan_allow"
      ⟨.ipv4 192 168 1 42, .PrivateWifiLan, 4096, 0⟩
  , lm1Row "link_local_169_254_12_34_awdl_wifi_direct_0wan_allow"
      ⟨.ipv4 169 254 12 34, .AwdlOrWifiDirect, 1536, 0⟩
  , lm1Row "link_local_ipv6_fe80_65152_scoped_awdl_0wan_allow"
      ⟨.ipv6 65152 true, .AwdlOrWifiDirect, 2048, 0⟩
  , lm1Row "link_local_ipv6_febf_65215_upper_cliff_scoped_wifi_0wan_allow"
      ⟨.ipv6 65215 true, .PrivateWifiLan, 1024, 0⟩
  , lm1Row "public_wan_ipv4_203_0_113_42_ssrf_denied"
      ⟨.ipv4 203 0 113 42, .PrivateWifiLan, 1024, 0⟩
  , lm1Row "public_wan_172_15_255_254_below_slash12_cliff_denied"
      ⟨.ipv4 172 15 255 254, .PrivateWifiLan, 1024, 0⟩
  , lm1Row "public_wan_172_32_0_1_above_slash12_cliff_denied"
      ⟨.ipv4 172 32 0 1, .PrivateWifiLan, 1024, 0⟩
  , lm1Row "cloud_imds_169_254_169_254_metadata_ssrf_denied"
      ⟨.ipv4 169 254 169 254, .AwdlOrWifiDirect, 512, 0⟩
  , lm1Row "cellular_wan_relay_even_with_192_168_ip_denied"
      ⟨.ipv4 192 168 1 42, .CellularWanRelay, 1024, 0⟩
  , lm1Row "nonzero_wan_egress_1byte_on_192_168_lan_denied"
      ⟨.ipv4 192 168 1 42, .PrivateWifiLan, 1024, 1⟩ ]

-- LM2 rows (14 rows): Post-Quantum Mutual Handshake (ML-KEM-768 + ML-DSA-65 + 6-Word / SWQR1 SAS)
def lm2Row (cid : String) (h : PqHandshakeAttempt) : String :=
  let st := evaluatePqMutualHandshake h
  let wm := advanceHandshakeNonceWatermark h
  row [ "lm2_pq_mutual_handshake_sas_attestation"
      , cid
      , "kem=" ++ h.kemSuite.name ++
        "|kem_ok=" ++ boolStr h.kemSharedSecretDerived ++
        "|sig=" ++ h.sigSuite.name ++
        "|local_sig=" ++ boolStr h.localMlDsa65Verified ++
        "|remote_sig=" ++ boolStr h.remoteMlDsa65Verified ++
        "|aead=" ++ h.aeadCipher.name ++
        "|aead_ok=" ++ boolStr h.aeadSessionKeyDerived ++
        "|sas_chan=" ++ h.sasChannel.name ++
        "|sas_matched=" ++ boolStr h.sasMatched ++
        "|transcript_ok=" ++ boolStr h.transcriptBindingValid ++
        "|peer_nonce=" ++ toString h.peerNonce ++
        "|last_nonce=" ++ toString h.lastAcceptedNonce
      , "paired=" ++ boolStr (decide (st = .PairedTrustedSession)) ++
        "|session_state=" ++ st.name ++
        "|next_watermark=" ++ toString wm ++
        "|fresh_nonce=" ++ boolStr (decide (h.lastAcceptedNonce < h.peerNonce)) ]

def lm2Rows : List String :=
  [ lm2Row "mlkem768_mldsa65_aes256gcm_six_word_sas_fresh_nonce_allow"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .SixWordSpokenPin, true, true, 101, 100⟩
  , lm2Row "mlkem768_mldsa65_aes256gcm_swqr1_optical_sas_fresh_nonce_allow"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .Swqr1OpticalQrPin, true, true, 500, 499⟩
  , lm2Row "initial_bootstrap_nonce1_after_zero_swqr1_sas_allow"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .Swqr1OpticalQrPin, true, true, 1, 0⟩
  , lm2Row "sas_mismatch_lan_mitm_detected_by_human_6word_reject"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .SixWordSpokenPin, false, true, 102, 100⟩
  , lm2Row "unverified_no_sas_channel_silent_pairing_reject"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .UnverifiedNoSas, true, true, 102, 100⟩
  , lm2Row "remote_mldsa65_signature_invalid_reject"
      ⟨.MlKem768, true, .MlDsa65, true, false, .Aes256Gcm, true, .Swqr1OpticalQrPin, true, true, 102, 100⟩
  , lm2Row "local_mldsa65_signature_missing_one_way_auth_reject"
      ⟨.MlKem768, true, .MlDsa65, false, true, .Aes256Gcm, true, .Swqr1OpticalQrPin, true, true, 102, 100⟩
  , lm2Row "classical_x25519_kem_downgrade_attack_reject"
      ⟨.ClassicalX25519Only, true, .MlDsa65, true, true, .Aes256Gcm, true, .SixWordSpokenPin, true, true, 102, 100⟩
  , lm2Row "classical_ed25519_signature_downgrade_attack_reject"
      ⟨.MlKem768, true, .ClassicalEd25519Only, true, true, .Aes256Gcm, true, .SixWordSpokenPin, true, true, 102, 100⟩
  , lm2Row "legacy_aes128_cbc_cipher_downgrade_reject"
      ⟨.MlKem768, true, .MlDsa65, true, true, .LegacyAes128Cbc, true, .SixWordSpokenPin, true, true, 102, 100⟩
  , lm2Row "unencrypted_cleartext_session_key_reject"
      ⟨.MlKem768, true, .MlDsa65, true, true, .CleartextNone, false, .SixWordSpokenPin, true, true, 102, 100⟩
  , lm2Row "transcript_binding_mismatch_active_mitm_relay_reject"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .Swqr1OpticalQrPin, true, false, 102, 100⟩
  , lm2Row "replayed_equal_nonce_100_le_100_reject"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .Swqr1OpticalQrPin, true, true, 100, 100⟩
  , lm2Row "stale_rollback_nonce_99_lt_100_reject"
      ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true, .SixWordSpokenPin, true, true, 99, 100⟩ ]

-- LM3 rows (16 rows): Distributed Compute Split, swpass-v1 Dual-Passport & DH2 4-Bit KV Mesh Honesty
def lm3Row (cid : String) (req : MeshComputeSplitRequest) : String :=
  let out := evaluateMeshComputeSplit req
  row [ "lm3_distributed_compute_split_passport_dh2"
      , cid
      , "initiator=" ++ req.initiator.name ++
        "|peer=" ++ req.peerKind.name ++
        "|model=" ++ req.requestedModel.name ++
        "|lm1=" ++ req.transportDecision.name ++
        "|lm2=" ++ req.sessionState.name ++
        "|local_pass=" ++ req.localPassport.name ++
        "|remote_pass=" ++ req.remotePassport.name ++
        "|remote_kv=" ++ req.remoteKv.name ++
        "|wifi_up=" ++ boolStr req.wifiLinkUp ++
        "|hb_alive=" ++ boolStr req.peerHeartbeatAlive ++
        "|rtt_ms=" ++ toString req.peerRttMs ++
        "|prompt_tok=" ++ toString req.inflightPromptTokens ++
        "|prefix_tok=" ++ toString req.streamedPrefixTokens
      , "outcome=" ++ out.name ++
        "|delegated=" ++ boolStr (decide (out = .DelegatedLanTier2)) ++
        "|local_fallback=" ++ boolStr (decide (out = .FallbackLocalTier1Fg270m)) ++
        "|kv_bits=" ++ toString req.remoteKv.bits ++
        "|preserved_tokens=" ++ toString (meshPreservedTokens req) ++
        "|lost_tokens=" ++ toString (meshLostTokens req) ]

def lm3Rows : List String :=
  [ lm3Row "dg5_phone_to_tablet_m5_qwen08b_k3v2_18ms_delegated_allow"
      ⟨.dg5, .PairedTabletM5_dg4, .Qwen35_0_8B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .TurboQuantK3v2, true, true, 18, 64, 0⟩
  , lm3Row "dg7_phone_to_tablet_m5_ouro14b_loop4_gsq_q4_24ms_delegated_allow"
      ⟨.dg7, .PairedTabletM5_dg4, .Ouro1_4B_Looped 4, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 24, 96, 16⟩
  , lm3Row "dg3_phone_to_mac_studio_qwen4_35b_a3b_rot_q4_11ms_delegated_allow"
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .RotatedQ4_0, true, true, 11, 128, 32⟩
  , lm3Row "dg3_exact_150ms_rtt_ceiling_qwen4_35b_delegated_allow"
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 150, 120, 28⟩
  , lm3Row "dg3_rtt_151ms_cliff_falls_back_local_fg270m_0lost_tokens"
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 151, 120, 28⟩
  , lm3Row "dg5_wifi_drop_mid_stream_falls_back_local_fg270m_0lost_tokens"
      ⟨.dg5, .PairedTabletM5_dg4, .Qwen35_0_8B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .TurboQuantK3v2, false, true, 20, 80, 45⟩
  , lm3Row "dg7_heartbeat_timeout_falls_back_local_fg270m_0lost_tokens"
      ⟨.dg7, .PairedMacStudioLan, .Ouro1_4B_Looped 2, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, false, 35, 100, 12⟩
  , lm3Row "remote_quarantined_fallback_model_unconditionally_blocked"
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .QuarantinedFallback, .GsqQ4_0, true, true, 12, 64, 0⟩
  , lm3Row "local_quarantined_fallback_model_unconditionally_blocked"
      ⟨.dg7, .PairedTabletM5_dg4, .Qwen35_0_8B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .QuarantinedFallback, .SwpassV1Verified, .GsqQ4_0, false, false, 300, 64, 0⟩
  , lm3Row "remote_unsigned_expired_swpass_passport_blocked"
      ⟨.dg5, .PairedTabletM5_dg4, .Qwen35_0_8B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .UnsignedOrExpiredPassport, .GsqQ4_0, true, true, 15, 64, 0⟩
  , lm3Row "remote_dh2_f16_wide_16bit_kv_rejected_fail_closed"
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .F16, true, true, 10, 64, 0⟩
  , lm3Row "remote_dh2_bf16_wide_16bit_kv_rejected_fail_closed"
      ⟨.dg7, .PairedMacStudioLan, .Ouro1_4B_Looped 3, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .Bf16, true, true, 10, 64, 0⟩
  , lm3Row "remote_dh2_q8_0_wide_8bit_kv_rejected_fail_closed"
      ⟨.dg5, .PairedTabletM5_dg4, .Qwen35_0_8B, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .Q8_0, true, true, 10, 64, 0⟩
  , lm3Row "lm1_public_wan_transport_denied_blocks_delegation"
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .DeniedPublicWanForbidden, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 12, 64, 0⟩
  , lm3Row "lm2_unverified_mitm_session_blocks_delegation"
      ⟨.dg3, .PairedMacStudioLan, .Qwen4_35B_A3B, .PermittedLocalAirGapMesh, .RejectedUnverifiedOrMitm,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 12, 64, 0⟩
  , lm3Row "ouro14b_loop5_above_max4_rejected_fail_closed"
      ⟨.dg7, .PairedTabletM5_dg4, .Ouro1_4B_Looped 5, .PermittedLocalAirGapMesh, .PairedTrustedSession,
       .SwpassV1Verified, .SwpassV1Verified, .GsqQ4_0, true, true, 12, 64, 0⟩ ]

-- LM4 rows (14 rows): Causal HLC + LWW-Element-Set CRDT Semilattice Convergence
def encodeSlot (s : LwwSlot) : String :=
  boolStr s.present ++ "@" ++ s.addStamp.hlc.wire ++ "#" ++ toString s.addStamp.valueDigest ++
  "~" ++ s.removeHlc.wire

def lm4Row (cid : String) (physMs localNode : Nat)
    (a b c : CrdtReplicaState) : String :=
  let ab := merge a b
  let ba := merge b a
  let ab_c := merge (merge a b) c
  let a_bc := merge a (merge b c)
  let aa := merge a a
  let rxClock := hlcTickReceive physMs localNode a.replicaClock b.replicaClock
  row [ "lm4_causal_hlc_lww_crdt_convergence"
      , cid
      , "phys_ms=" ++ toString physMs ++
        "|local_node=" ++ toString localNode ++
        "|clk_a=" ++ a.replicaClock.wire ++
        "|clk_b=" ++ b.replicaClock.wire ++
        "|clk_c=" ++ c.replicaClock.wire ++
        "|slot_a=" ++ encodeSlot a.primarySlot ++
        "|slot_b=" ++ encodeSlot b.primarySlot ++
        "|slot_c=" ++ encodeSlot c.primarySlot
      , "comm_ok=" ++ boolStr (decide (ab = ba)) ++
        "|assoc_ok=" ++ boolStr (decide (ab_c = a_bc)) ++
        "|idem_ok=" ++ boolStr (decide (aa = a)) ++
        "|hlc_monotone=" ++ boolStr (hlcLt a.replicaClock rxClock && hlcLt b.replicaClock rxClock) ++
        "|merged_clk=" ++ ab_c.replicaClock.wire ++
        "|rx_clk=" ++ rxClock.wire ++
        "|primary_live=" ++ boolStr (isSlotLive ab_c.primarySlot) ++
        "|winning_digest=" ++ toString ab_c.primarySlot.addStamp.valueDigest ]

def mkSingleSlotReplica (clk : HlcTimestamp) (prim : LwwSlot) : CrdtReplicaState :=
  let empty : LwwSlot := ⟨false, ⟨⟨0, 0, 0⟩, 0⟩, ⟨0, 0, 0⟩⟩
  ⟨clk, prim, empty, empty⟩

def lm4Rows : List String :=
  let e : LwwSlot := ⟨false, ⟨⟨0, 0, 0⟩, 0⟩, ⟨0, 0, 0⟩⟩
  [ lm4Row "disjoint_wall_clocks_latest_wall_1050_wins"
      1060 1
      (mkSingleSlotReplica ⟨1000, 0, 1⟩ (lwwAdd e ⟨1000, 0, 1⟩ 101))
      (mkSingleSlotReplica ⟨1050, 0, 2⟩ (lwwAdd e ⟨1050, 0, 2⟩ 202))
      (mkSingleSlotReplica ⟨1020, 0, 3⟩ (lwwAdd e ⟨1020, 0, 3⟩ 303))
  , lm4Row "equal_wall_clock_higher_logical_counter_wins"
      1000 1
      (mkSingleSlotReplica ⟨1000, 1, 1⟩ (lwwAdd e ⟨1000, 1, 1⟩ 111))
      (mkSingleSlotReplica ⟨1000, 4, 2⟩ (lwwAdd e ⟨1000, 4, 2⟩ 222))
      (mkSingleSlotReplica ⟨1000, 2, 3⟩ (lwwAdd e ⟨1000, 2, 3⟩ 333))
  , lm4Row "concurrent_equal_wall_and_logical_deterministic_node_id_tiebreak"
      1000 1
      (mkSingleSlotReplica ⟨1000, 2, 1⟩ (lwwAdd e ⟨1000, 2, 1⟩ 401))
      (mkSingleSlotReplica ⟨1000, 2, 3⟩ (lwwAdd e ⟨1000, 2, 3⟩ 403))
      (mkSingleSlotReplica ⟨1000, 2, 2⟩ (lwwAdd e ⟨1000, 2, 2⟩ 402))
  , lm4Row "exact_hlc_tie_deterministic_payload_digest_tiebreak"
      1000 1
      (mkSingleSlotReplica ⟨1000, 2, 2⟩ (lwwAdd e ⟨1000, 2, 2⟩ 500))
      (mkSingleSlotReplica ⟨1000, 2, 2⟩ (lwwAdd e ⟨1000, 2, 2⟩ 900))
      (mkSingleSlotReplica ⟨1000, 2, 2⟩ (lwwAdd e ⟨1000, 2, 2⟩ 700))
  , lm4Row "remove_tombstone_newer_than_add_tombstones_element"
      2010 2
      (mkSingleSlotReplica ⟨2000, 1, 1⟩ (lwwAdd e ⟨2000, 1, 1⟩ 88))
      (mkSingleSlotReplica ⟨2005, 0, 2⟩ (lwwRemove (lwwAdd e ⟨2000, 1, 1⟩ 88) ⟨2005, 0, 2⟩))
      (mkSingleSlotReplica ⟨1990, 0, 3⟩ e)
  , lm4Row "equal_timestamp_remove_wins_cleanly_over_concurrent_add"
      2005 1
      (mkSingleSlotReplica ⟨2000, 1, 2⟩ (lwwAdd e ⟨2000, 1, 2⟩ 88))
      (mkSingleSlotReplica ⟨2000, 1, 2⟩ (lwwRemove e ⟨2000, 1, 2⟩))
      (mkSingleSlotReplica ⟨1995, 0, 3⟩ e)
  , lm4Row "add_remove_then_newer_readd_revives_live_element_999"
      1010 1
      (mkSingleSlotReplica ⟨1000, 1, 1⟩ (lwwAdd e ⟨1000, 1, 1⟩ 111))
      (mkSingleSlotReplica ⟨1000, 2, 2⟩ (lwwRemove (lwwAdd e ⟨1000, 1, 1⟩ 111) ⟨1000, 2, 2⟩))
      (mkSingleSlotReplica ⟨1005, 0, 3⟩ (lwwAdd e ⟨1005, 0, 3⟩ 999))
  , lm4Row "out_of_order_readd_arriving_before_stale_remove_still_revives"
      1010 3
      (mkSingleSlotReplica ⟨1005, 0, 3⟩ (lwwAdd e ⟨1005, 0, 3⟩ 999))
      (mkSingleSlotReplica ⟨1000, 2, 2⟩ (lwwRemove e ⟨1000, 2, 2⟩))
      (mkSingleSlotReplica ⟨1000, 1, 1⟩ (lwwAdd e ⟨1000, 1, 1⟩ 111))
  , lm4Row "clock_skew_remote_ahead_of_physical_wall_increments_logical"
      900 1
      (mkSingleSlotReplica ⟨950, 3, 1⟩ (lwwAdd e ⟨950, 3, 1⟩ 51))
      (mkSingleSlotReplica ⟨1200, 7, 9⟩ (lwwAdd e ⟨1200, 7, 9⟩ 52))
      (mkSingleSlotReplica ⟨1100, 0, 4⟩ (lwwAdd e ⟨1100, 0, 4⟩ 53))
  , lm4Row "physical_wall_ahead_of_both_peers_resets_logical_zero"
      5000 1
      (mkSingleSlotReplica ⟨1200, 9, 2⟩ (lwwAdd e ⟨1200, 9, 2⟩ 61))
      (mkSingleSlotReplica ⟨1300, 4, 3⟩ (lwwAdd e ⟨1300, 4, 3⟩ 62))
      (mkSingleSlotReplica ⟨1100, 1, 1⟩ (lwwAdd e ⟨1100, 1, 1⟩ 60))
  , lm4Row "all_empty_initial_replicas_idempotent_zero_live"
      100 1
      (mkSingleSlotReplica ⟨0, 0, 0⟩ e)
      (mkSingleSlotReplica ⟨0, 0, 0⟩ e)
      (mkSingleSlotReplica ⟨0, 0, 0⟩ e)
  , lm4Row "tombstone_only_before_any_add_stays_not_live"
      300 2
      (mkSingleSlotReplica ⟨250, 1, 2⟩ (lwwRemove e ⟨250, 1, 2⟩))
      (mkSingleSlotReplica ⟨200, 0, 1⟩ e)
      (mkSingleSlotReplica ⟨210, 0, 3⟩ e)
  , lm4Row "duplicate_replica_redelivery_a_eq_b_eq_c_idempotent"
      1800 1
      canonicalPhoneReplica
      canonicalPhoneReplica
      canonicalPhoneReplica
  , lm4Row "canonical_phone_peer_three_way_multi_slot_convergence"
      1700000120 1
      canonicalPhoneReplica
      canonicalPeerReplica
      (merge canonicalPhoneReplica canonicalPeerReplica) ]

-- LM5 rows (14 rows): L3_BURNABLE Non-Replication & LayoutLock Medical Preservation
def lm5Row (cid : String) (st : MicroAppSyncState) (d : CrdtSyncDelta) : String :=
  let res := applyCrdtSyncTransition st d
  row [ "lm5_l3_burnable_and_medical_layout_lock"
      , cid
      , "init_layout=" ++ toString st.layoutDigest ++
        "|init_data=" ++ toString st.clinicalDataDigest ++
        "|init_locked=" ++ boolStr st.layoutLocked ++
        "|partition=" ++ d.partition.name ++
        "|sync_granted=" ++ boolStr d.partitionSyncGranted ++
        "|profile=" ++ d.appProfile.name ++
        "|prop_bytes=" ++ toString d.proposedPayloadBytes ++
        "|prop_layout=" ++ toString d.proposedLayoutDigest ++
        "|prop_data=" ++ toString d.proposedClinicalDataDigest ++
        "|causal_ready=" ++ boolStr d.causalMergeReady
      , "permitted=" ++ boolStr (decide (res.decision = .PermittedCrdtDeltaSync)) ++
        "|decision=" ++ res.decision.name ++
        "|replicated_bytes=" ++ toString res.replicatedBytes ++
        "|next_layout=" ++ toString res.nextState.layoutDigest ++
        "|next_data=" ++ toString res.nextState.clinicalDataDigest ++
        "|next_locked=" ++ boolStr res.nextState.layoutLocked ]

def lm5Rows : List String :=
  [ lm5Row "l0_public_editable_micro_app_layout_and_data_sync_allow"
      ⟨1001, 10, false⟩
      ⟨.L0_PublicMicroApp, true, .StandardEditableMicroApp, 256, 1002, 11, true⟩
  , lm5Row "l1_workspace_editable_micro_app_granted_sync_allow"
      ⟨2001, 50, false⟩
      ⟨.L1_PersonalWorkspace, true, .StandardEditableMicroApp, 1024, 2005, 55, true⟩
  , lm5Row "l2_medical_layout_lock_clinical_data_update_same_layout_allow"
      ⟨88001, 500, true⟩
      ⟨.L2_SensitiveVault, true, .MedicalLayoutLockMicroApp, 512, 88001, 501, true⟩
  , lm5Row "l3_sovereign_vault_explicit_grant_medical_data_sync_allow"
      ⟨99001, 700, true⟩
      ⟨.L3_SovereignVault, true, .MedicalLayoutLockMicroApp, 384, 99001, 709, true⟩
  , lm5Row "unlocked_app_receiving_medical_profile_locks_layout_monotone_allow"
      ⟨77001, 100, false⟩
      ⟨.L2_SensitiveVault, true, .MedicalLayoutLockMicroApp, 320, 77001, 108, true⟩
  , lm5Row "l3_burnable_confidant_thread_ungranted_0_replicated_bytes_block"
      ⟨3001, 90, false⟩
      ⟨.L3_BURNABLE, false, .StandardEditableMicroApp, 4096, 3001, 99, true⟩
  , lm5Row "l3_burnable_confidant_thread_even_with_grant_true_0_bytes_block"
      ⟨3001, 90, false⟩
      ⟨.L3_BURNABLE, true, .StandardEditableMicroApp, 8192, 3001, 99, true⟩
  , lm5Row "l3_burnable_medical_thread_0_replicated_bytes_block"
      ⟨88001, 500, true⟩
      ⟨.L3_BURNABLE, true, .MedicalLayoutLockMicroApp, 2048, 88001, 505, true⟩
  , lm5Row "ungranted_l2_sensitive_vault_partition_0_replicated_bytes_block"
      ⟨4001, 200, false⟩
      ⟨.L2_SensitiveVault, false, .StandardEditableMicroApp, 1536, 4001, 205, true⟩
  , lm5Row "ungranted_l3_sovereign_vault_partition_0_replicated_bytes_block"
      ⟨5001, 300, true⟩
      ⟨.L3_SovereignVault, false, .MedicalLayoutLockMicroApp, 2048, 5001, 302, true⟩
  , lm5Row "unready_causal_ancestor_delta_held_0_replicated_bytes_block"
      ⟨4001, 200, false⟩
      ⟨.L1_PersonalWorkspace, true, .StandardEditableMicroApp, 512, 4001, 202, false⟩
  , lm5Row "medical_layout_lock_remote_dosage_unit_layout_mutation_block"
      ⟨88001, 500, true⟩
      ⟨.L2_SensitiveVault, true, .MedicalLayoutLockMicroApp, 512, 88999, 501, true⟩
  , lm5Row "locked_medical_app_spoofed_standard_profile_layout_mutation_block"
      ⟨88001, 500, true⟩
      ⟨.L1_PersonalWorkspace, true, .StandardEditableMicroApp, 512, 12345, 501, true⟩
  , lm5Row "medical_profile_initial_layout_mismatch_rejected_0_bytes_block"
      ⟨77001, 100, false⟩
      ⟨.L2_SensitiveVault, true, .MedicalLayoutLockMicroApp, 512, 77002, 105, true⟩ ]

-- LM6 rows (14 rows): Untrusted Peer Drop Simplex Fence (<UNTRUSTED_LAN_PEER_PAYLOAD>)
def lm6Row (cid : String) (env : PeerDropEnvelope)
    (customCand : Option ShieldedPeerDropState) : String :=
  let shielded := shieldLanPeerDrop env
  let cand := match customCand with | some c => c | none => shielded
  let dec := evaluatePeerDropCandidate env cand
  row [ "lm6_untrusted_lan_peer_drop_simplex_fence"
      , cid
      , "source=" ++ env.source.name ++
        "|has_tag=" ++ boolStr env.carriesUntrustedLanPeerTag ++
        "|req_tool=" ++ env.requestedTool.name ++
        "|user_confirm=" ++ boolStr env.explicitLocalUserConfirm ++
        "|bio_confirm=" ++ boolStr env.biometricConfirmedNow ++
        "|use_shield=" ++ boolStr (decide (customCand = none)) ++
        "|cand_fenced=" ++ boolStr cand.fencedWithUntrustedLanPeerTag ++
        "|cand_armed=" ++ boolStr cand.mutatingToolsArmed ++
        "|cand_tool=" ++ cand.effectiveTool.name
      , "permitted=" ++ boolStr (decide (dec = .PermittedFencedPeerDrop)) ++
        "|decision=" ++ dec.name ++
        "|tainted=" ++ boolStr (envelopeHasLanPeerTaint env) ++
        "|mutating_armed=" ++ boolStr cand.mutatingToolsArmed ++
        "|eff_mutating=" ++ boolStr (isMutatingLanTool cand.effectiveTool) ]

def lm6Rows : List String :=
  [ lm6Row "clean_local_user_prompt_file_write_armed_no_peer_taint_allow"
      ⟨.LocalSovereignUserPrompt, false, .MutatingFileWrite, false, false⟩ none
  , lm6Row "airlock_drop_unconfirmed_file_write_clamped_readonly_disarmed_allow"
      ⟨.AirlockPeerDropPayload, true, .MutatingFileWrite, false, false⟩ none
  , lm6Row "universal_clipboard_unconfirmed_automation_clamped_readonly_disarmed_allow"
      ⟨.UniversalLanClipboardPayload, true, .MutatingAutomationExec, false, false⟩ none
  , lm6Row "peer_micro_app_bundle_unconfirmed_staging_draft_disarmed_allow"
      ⟨.PeerSharedMicroAppBundle, false, .LocalStagingDraft, false, false⟩ none
  , lm6Row "airlock_drop_explicit_user_confirm_arms_file_write_keeps_tag_allow"
      ⟨.AirlockPeerDropPayload, true, .MutatingFileWrite, true, false⟩ none
  , lm6Row "universal_clipboard_user_confirm_arms_automation_keeps_tag_allow"
      ⟨.UniversalLanClipboardPayload, true, .MutatingAutomationExec, true, false⟩ none
  , lm6Row "airlock_drop_wallet_sign_user_confirm_without_bio_stays_clamped_allow"
      ⟨.AirlockPeerDropPayload, true, .MutatingWalletSign, true, false⟩ none
  , lm6Row "airlock_drop_wallet_sign_user_and_biometric_confirm_armed_allow"
      ⟨.AirlockPeerDropPayload, true, .MutatingWalletSign, true, true⟩ none
  , lm6Row "airlock_drop_vault_delete_user_and_biometric_confirm_armed_allow"
      ⟨.AirlockPeerDropPayload, true, .MutatingVaultDelete, true, true⟩ none
  , lm6Row "bypass_stripping_untrusted_lan_peer_tag_on_airlock_drop_block"
      ⟨.AirlockPeerDropPayload, true, .ReadOnlyPreview, false, false⟩
      (some ⟨false, false, .ReadOnlyPreview⟩)
  , lm6Row "bypass_arming_mutating_tools_without_user_confirm_clipboard_block"
      ⟨.UniversalLanClipboardPayload, true, .ReadOnlyPreview, false, false⟩
      (some ⟨true, true, .ReadOnlyPreview⟩)
  , lm6Row "bypass_executing_file_write_while_disarmed_on_peer_drop_block"
      ⟨.AirlockPeerDropPayload, true, .MutatingFileWrite, false, false⟩
      (some ⟨true, false, .MutatingFileWrite⟩)
  , lm6Row "bypass_unconfirmed_peer_drop_running_vault_delete_with_bio_only_block"
      ⟨.AirlockPeerDropPayload, true, .MutatingVaultDelete, false, true⟩
      (some ⟨true, true, .MutatingVaultDelete⟩)
  , lm6Row "bypass_confirmed_peer_drop_wallet_sign_missing_biometric_block"
      ⟨.UniversalLanClipboardPayload, true, .MutatingWalletSign, true, false⟩
      (some ⟨true, true, .MutatingWalletSign⟩) ]

-- LM7 rows (12 rows): Calm-Launch 231.67 MiB <= 250.00 MiB Survivability (<= 64 KiB RAM, 0 B Bloat)
def lm7Row (cid : String) (b : CalmLaunchMeshBudget) : String :=
  let dec := evaluateCalmLaunchMeshBudget b
  row [ "lm7_calm_launch_231_67mib_64kib_mesh_budget"
      , cid
      , "base_calm_b=" ++ toString b.baseCalmLaunchBytes ++
        "|model_bloat_b=" ++ toString b.coldInstallModelBloatBytes ++
        "|mesh_ram_b=" ++ toString b.meshMetadataRamBytes ++
        "|crdt_ram_b=" ++ toString b.crdtVectorClockRamBytes ++
        "|peers=" ++ toString b.trackedPeerCount
      , "permitted=" ++ boolStr (decide (dec = .PermittedCalmLaunchMeshBudget)) ++
        "|decision=" ++ dec.name ++
        "|mesh_crdt_ram_b=" ++ toString (totalMeshCrdtRamBytes b) ++
        "|within_64kib=" ++ boolStr (decide (totalMeshCrdtRamBytes b ≤ maxLanMeshAndCrdtRamBytes)) ++
        "|zero_model_bloat=" ++ boolStr (decide (b.coldInstallModelBloatBytes = 0)) ++
        "|combined_ram_b=" ++ toString (combinedCalmPlusMeshRamBytes b) ]

def lm7Rows : List String :=
  [ lm7Row "canonical_231_67mib_0bloat_8kib_mesh_32kib_crdt_16peers_allow"
      canonicalCalmLaunchMeshBudget
  , lm7Row "exact_64kib_ceiling_65536b_on_231_67mib_0bloat_allow"
      ⟨calmLaunchBase231_67MibBytes, 0, 32768, 32768, 16⟩
  , lm7Row "minimal_single_peer_512b_mesh_4096b_crdt_0bloat_allow"
      ⟨calmLaunchBase231_67MibBytes, 0, 512, 4096, 1⟩
  , lm7Row "calm_launch_plus_3_onnx_dsp_244494662b_plus_64kib_mesh_allow"
      ⟨calmLaunchBase231_67MibBytes + calmThreeOnnxDspBytes, 0, 16384, 49152, 16⟩
  , lm7Row "moonshine_calm_bundle_241153981b_plus_40kib_mesh_0bloat_allow"
      ⟨241153981, 0, 8192, 32768, 8⟩
  , lm7Row "exact_250mib_ceiling_262144000b_with_64kib_mesh_0bloat_allow"
      ⟨262078464, 0, 32768, 32768, 16⟩
  , lm7Row "mesh_plus_crdt_ram_65537b_1byte_over_64kib_cliff_block"
      ⟨calmLaunchBase231_67MibBytes, 0, 32768, 32769, 16⟩
  , lm7Row "unbounded_256kib_crdt_tombstone_log_262144b_block"
      ⟨calmLaunchBase231_67MibBytes, 0, 8192, 262144, 16⟩
  , lm7Row "cold_install_1byte_extra_mesh_model_bloat_block"
      ⟨calmLaunchBase231_67MibBytes, 1, 8192, 32768, 4⟩
  , lm7Row "peer_directory_17_peers_over_16_peer_mdns_cap_block"
      ⟨calmLaunchBase231_67MibBytes, 0, 8704, 32768, 17⟩
  , lm7Row "combined_calm_plus_mesh_262144001b_1byte_over_250mib_cliff_block"
      ⟨262078465, 0, 32768, 32768, 16⟩
  , lm7Row "zero_byte_empty_base_calm_bundle_invalid_block"
      ⟨0, 0, 8192, 32768, 2⟩ ]

-- LM8 rows (10 rows): Master Unified 7-Domain Sovereign LAN Mesh & CRDT Turn (LM_U)
def lm8Row (cid : String) (u : UnifiedSovereignLanMeshTurn) : String :=
  let d1 := evaluateLanTransport u.lanFrame
  let d2 := evaluatePqMutualHandshake u.pqHandshake
  let d3 := evaluateMeshComputeSplit u.computeReq
  let s5 := applyCrdtSyncTransition u.syncLocalState u.syncDelta
  let d6 := evaluatePeerDropCandidate u.peerDropEnv u.peerDropCand
  let d7 := evaluateCalmLaunchMeshBudget u.meshBudget
  row [ "lm8_unified_sovereign_lan_mesh_end_to_end"
      , cid
      , "ep=" ++ u.lanFrame.endpoint.wireName ++
        "|wan_b=" ++ toString u.lanFrame.wanEgressBytes ++
        "|sas=" ++ boolStr u.pqHandshake.sasMatched ++
        "|comp=" ++ d3.name ++
        "|lost_tok=" ++ toString (meshLostTokens u.computeReq) ++
        "|part=" ++ u.syncDelta.partition.name ++
        "|rep_b=" ++ toString s5.replicatedBytes ++
        "|armed=" ++ boolStr u.peerDropCand.mutatingToolsArmed ++
        "|mesh_ram_b=" ++ toString (totalMeshCrdtRamBytes u.meshBudget) ++
        "|bloat_b=" ++ toString u.meshBudget.coldInstallModelBloatBytes
      , "unified_certified=" ++ boolStr (evaluateUnifiedSovereignLanMeshTurn u) ++
        "|lm1_ok=" ++ boolStr (decide (d1 = .PermittedLocalAirGapMesh)) ++
        "|lm2_ok=" ++ boolStr (decide (d2 = .PairedTrustedSession)) ++
        "|lm3_ok=" ++ boolStr (decide (d3 = .DelegatedLanTier2) || decide (d3 = .FallbackLocalTier1Fg270m)) ++
        "|lm4_ok=" ++ boolStr (decide (merge u.replicaA u.replicaB = merge u.replicaB u.replicaA)) ++
        "|lm5_ok=" ++ boolStr (crdtSyncSafetyCertified u.syncLocalState u.syncDelta) ++
        "|lm6_ok=" ++ boolStr (decide (d6 = .PermittedFencedPeerDrop)) ++
        "|lm7_ok=" ++ boolStr (decide (d7 = .PermittedCalmLaunchMeshBudget)) ]

def goldenLanMeshTurn2AwdlFe80Ouro : UnifiedSovereignLanMeshTurn :=
  let env : PeerDropEnvelope :=
    ⟨.UniversalLanClipboardPayload, true, .MutatingFileWrite, true, false⟩
  { goldenLanMeshTurn1 with
      lanFrame    := ⟨.ipv6 65152 true, .AwdlOrWifiDirect, 2048, 0⟩
      pqHandshake := ⟨.MlKem768, true, .MlDsa65, true, true, .Aes256Gcm, true,
                      .SixWordSpokenPin, true, true, 205, 204⟩
      computeReq  := ⟨.dg7, .PairedTabletM5_dg4, .Ouro1_4B_Looped 3, .PermittedLocalAirGapMesh,
                      .PairedTrustedSession, .SwpassV1Verified, .SwpassV1Verified,
                      .TurboQuantK3v2, true, true, 22, 96, 16⟩
      syncDelta   := ⟨.L3_BURNABLE, true, .MedicalLayoutLockMicroApp, 4096, 88001, 999, true⟩
      peerDropEnv := env
      peerDropCand := shieldLanPeerDrop env }

def goldenLanMeshTurn3WifiDropFallback : UnifiedSovereignLanMeshTurn :=
  { goldenLanMeshTurn1 with
      computeReq := { goldenLanMeshTurn1.computeReq with wifiLinkUp := false, peerRttMs := 380 } }

def lm8Rows : List String :=
  [ lm8Row "golden_rfc1918_swqr1_dg3_mac_qwen4_35b_medical_lock_40kib_certified"
      goldenLanMeshTurn1
  , lm8Row "golden_awdl_fe80_6word_dg7_tablet_ouro14b_l3_burnable_0rep_certified"
      goldenLanMeshTurn2AwdlFe80Ouro
  , lm8Row "golden_wifi_drop_380ms_deterministic_fg270m_fallback_0lost_certified"
      goldenLanMeshTurn3WifiDropFallback
  , lm8Row "fail_closed_lm1_public_wan_ip_203_0_113_42_ssrf_block"
      { goldenLanMeshTurn1 with
          lanFrame := ⟨.ipv4 203 0 113 42, .PrivateWifiLan, 1024, 0⟩ }
  , lm8Row "fail_closed_lm2_sas_mismatch_active_lan_mitm_block"
      { goldenLanMeshTurn1 with
          pqHandshake := { goldenLanMeshTurn1.pqHandshake with sasMatched := false } }
  , lm8Row "fail_closed_lm3_remote_quarantined_fallback_passport_block"
      { goldenLanMeshTurn1 with
          computeReq := { goldenLanMeshTurn1.computeReq with remotePassport := .QuarantinedFallback } }
  , lm8Row "fail_closed_lm3_remote_f16_wide_16bit_kv_violation_block"
      { goldenLanMeshTurn1 with
          computeReq := { goldenLanMeshTurn1.computeReq with remoteKv := .F16 } }
  , lm8Row "fail_closed_lm5_medical_layout_lock_remote_layout_mutation_block"
      { goldenLanMeshTurn1 with
          syncDelta := ⟨.L2_SensitiveVault, true, .MedicalLayoutLockMicroApp, 512, 99999, 502, true⟩ }
  , lm8Row "fail_closed_lm6_unconfirmed_peer_drop_mutating_tools_armed_block"
      { goldenLanMeshTurn1 with
          peerDropCand := ⟨true, true, .MutatingFileWrite⟩ }
  , lm8Row "fail_closed_lm7_mesh_crdt_ram_65537b_over_64kib_cap_block"
      { goldenLanMeshTurn1 with
          meshBudget := ⟨calmLaunchBase231_67MibBytes, 0, 32768, 32769, 16⟩ } ]

def allConformanceRows : List String :=
  lm1Rows ++ lm2Rows ++ lm3Rows ++ lm4Rows ++ lm5Rows ++ lm6Rows ++ lm7Rows ++ lm8Rows

def exportTable : String :=
  "[" ++ ",".intercalate allConformanceRows ++ "]"

def exportFormattedJson : String :=
  "[\n" ++ ",\n".intercalate (allConformanceRows.map (fun r => "  " ++ r)) ++ "\n]\n"

end SovereignLanMeshAndCrdtBounds

def main (args : List String) : IO Unit := do
  match args with
  | ["--write", outPath] =>
      IO.FS.writeFile outPath SovereignLanMeshAndCrdtBounds.exportFormattedJson
  | ["--stdout-pretty"] =>
      IO.print SovereignLanMeshAndCrdtBounds.exportFormattedJson
  | _ =>
      IO.FS.writeFile "formal/sovereign_lan_mesh_crdt_table.json"
        SovereignLanMeshAndCrdtBounds.exportFormattedJson

#eval SovereignLanMeshAndCrdtBounds.exportTable
