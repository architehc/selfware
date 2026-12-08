# Selfware Mobile — Sacred-Space Privacy & Safety Disclaimer (F6)

**Canonical Constant**: `selfware_mobile::privacy::SACRED_SPACE_DISCLAIMER`

---

## Verbatim Disclaimer Text

> **Selfware Mobile — Sacred-Space Privacy & Safety Disclaimer**
>
> 1. **0 B Post-Download Cloud Egress**: After explicit user download and SHA-256 verification of pinned GGUF models, all inference, speech-to-text, text-to-speech, and Micro-App vault storage run locally in `SovereignDeviceOnly` mode with `0 B` cloud egress. Telemetry, analytics, cloud speech fallback, and remote Micro-App fetching are permanently disabled (optional private LAN pairing requires explicit user opt-in).
> 2. **Making Sure Space Stays Sacred (Anti-Singularity Ethos)**: Selfware is committed to making sure space stays sacred — Phi is a calm, human-governed local instrument, never an autonomous background agent. Covert microphone, camera, or GNSS capture, silent destructive edits, and unrequested background network connections are unconditionally blocked.
> 3. **Sandbox vs. Real-World & Solana Seeker Seed Vault Boundaries**: Creative exploration runs inside an AES-256-GCM encrypted declarative Micro-App sandbox (`SwlAction` + `UiNode` only, zero arbitrary shell/JS). Real-world deletions, unencrypted exports, private LAN pairing, hardware peripheral grants, and Solana Seeker Seed Vault / TEEPIN signing actions remain deny-by-default and require explicit user confirmation; private key/seed extraction is never permitted.
> 4. **Non-Advisory Boundary**: Personal health, symptom, fitness, and finance Micro-Apps built on-device are private user-managed tools and do not constitute medical, legal, or financial advice.

---

## Verification Scope

- Tested automatically in `crates/selfware-mobile/src/privacy.rs` unit tests and `crates/selfware-mobile/tests/prompt_policy_rubric.rs` (`f6_disclaimer_and_permission_guides_cover_seeker_iphone_and_simulator`).
- Paired at runtime with `PrivacyLedger::is_airgapped()` (`cloud_bytes_sent == 0`, `on_device_voice_only == true`).
