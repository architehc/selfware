//! Offline Solana Seeker MWA 2.0 Transaction Preflight Inspector.
//!
//! Decodes structured instructions and raw Solana legacy/v0 wire payloads offline
//! before Seed Vault (`com.solanamobile.seedvaultimpl`) signing to detect:
//! - Bundled `SetAuthority` / `SetCloseAuthority` (SPL Token / Token-2022) and
//!   `Assign` / `AssignWithSeed` (System Program) ownership hijacks;
//! - Unlimited or excessive SPL Token `Approve` / `ApproveChecked` drainers;
//! - Address-poisoning lookalikes sharing `>= 4` prefix and `>= 4` suffix Base58
//!   characters with a trusted recipient/address;
//! - Malformed or truncated wire transactions (fail-closed `Block`).
//!
//! Whenever `risk_level` is `Warn` or `Block`, emits a `warning_double`
//! [`HapticTriggerSpec`] matching the 12-interface Peripheral HAL spec.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// System Program base58 public key (`[0u8; 32]`).
pub const SYSTEM_PROGRAM_ID: &str = "11111111111111111111111111111111";

/// Legacy SPL Token Program base58 public key.
pub const SPL_TOKEN_PROGRAM_ID: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

/// SPL Token-2022 Program base58 public key.
pub const SPL_TOKEN_2022_PROGRAM_ID: &str = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

/// Associated Token Account Program base58 public key.
pub const ASSOCIATED_TOKEN_PROGRAM_ID: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";

/// Compute Budget Program base58 public key.
pub const COMPUTE_BUDGET_PROGRAM_ID: &str = "ComputeBudget111111111111111111111111111111";

/// SPL Memo v2 Program base58 public key.
pub const MEMO_PROGRAM_ID: &str = "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr";

/// Legacy SPL Memo v1 Program base58 public key.
pub const MEMO_V1_PROGRAM_ID: &str = "Memo1UhkJRfHyvLMcVucJwxXeuD728EqVDDwQDxFMNo";

/// Default maximum safe allowance (`1_000_000_000_000` base units) before emitting a warning.
pub const DEFAULT_MAX_SAFE_ALLOWANCE: u64 = 1_000_000_000_000;

const BASE58_ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// Closed offline allowlist of audited Solana executable program IDs (`P1 #7`).
///
/// Any instruction targeting a program outside this allowlist fails closed with
/// [`PreflightFindingCode::UnknownProgramRejected`].
pub const AUDITED_EXECUTABLE_PROGRAM_IDS: &[&str] = &[
    SYSTEM_PROGRAM_ID,
    SPL_TOKEN_PROGRAM_ID,
    SPL_TOKEN_2022_PROGRAM_ID,
    ASSOCIATED_TOKEN_PROGRAM_ID,
    COMPUTE_BUDGET_PROGRAM_ID,
    MEMO_PROGRAM_ID,
    MEMO_V1_PROGRAM_ID,
];

const WELL_KNOWN_PROGRAM_IDS: &[&str] = &[
    SYSTEM_PROGRAM_ID,
    SPL_TOKEN_PROGRAM_ID,
    SPL_TOKEN_2022_PROGRAM_ID,
    ASSOCIATED_TOKEN_PROGRAM_ID,
    COMPUTE_BUDGET_PROGRAM_ID,
    MEMO_PROGRAM_ID,
    MEMO_V1_PROGRAM_ID,
    "SysvarRent111111111111111111111111111111111",
    "SysvarC1ock11111111111111111111111111111111",
];

/// Aggregate risk verdict returned by [`seeker_tx_preflight`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightRiskLevel {
    /// No hijack, unlimited approval, lookalike poisoning, or wire error detected.
    Safe,
    /// Elevated allowance or unresolved offline lookup table; user should inspect carefully.
    Warn,
    /// Critical hijack, unlimited approval, address poisoning, or malformed payload; block signing.
    Block,
}

/// Machine-readable finding codes emitted by [`seeker_tx_preflight`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightFindingCode {
    /// Bundled SPL Token / Token-2022 `SetAuthority` or `SetCloseAuthority` ownership change.
    BundledSetAuthority,
    /// Bundled System Program `Assign` or `AssignWithSeed` account owner hijack.
    BundledSystemAssign,
    /// Unlimited (`u64::MAX` or `>= u64::MAX / 2`) token delegate `Approve` / `ApproveChecked`.
    UnlimitedTokenApprove,
    /// Token `Approve` / `ApproveChecked` exceeds configured `max_safe_allowance`.
    ExcessiveTokenAllowance,
    /// Candidate address differs from a trusted address while sharing `>= 4` prefix and suffix chars.
    AddressPoisoningLookalike,
    /// Raw transaction bytes could not be decoded cleanly or no payload was supplied.
    MalformedTransaction,
    /// Version 0 Address Lookup Table index could not be resolved offline.
    UnresolvedLookupTable,
    /// Instruction targets an unverified or unknown program ID outside the offline allowlist.
    UnknownProgramRejected,
    /// Instruction opcode or binary payload is unrecognized or undecodable offline.
    UnrecognizedInstructionData,
}

/// Tactile haptic trigger payload aligned with `PERIPHERAL_COMMANDS_SPEC` (`trigger_haptic`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HapticTriggerSpec {
    /// Peripheral command discriminant (`"trigger_haptic"`).
    pub cmd: String,
    /// Haptic waveform identifier (`"warning_double"`).
    pub pattern: String,
    /// Normalized intensity in `0.0..=1.0`.
    pub intensity: f64,
    /// Duration in milliseconds (`1..=5000`).
    pub duration_ms: u32,
}

impl HapticTriggerSpec {
    /// Construct the canonical double-warning haptic trigger for `Warn` / `Block` verdicts.
    pub fn warning_double() -> Self {
        Self {
            cmd: "trigger_haptic".to_string(),
            pattern: "warning_double".to_string(),
            intensity: 1.0,
            duration_ms: 180,
        }
    }
}

/// Structured instruction input accepted by [`SeekerTxPreflightRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SolanaInstructionInput {
    /// Base58 program ID (e.g. System Program or SPL Token Program).
    pub program_id: String,
    /// Optional symbolic instruction name (e.g. `"Transfer"`, `"SetAuthority"`, `"Assign"`, `"Approve"`).
    #[serde(default)]
    pub instruction_kind: Option<String>,
    /// Base58 account keys referenced by the instruction.
    #[serde(default)]
    pub accounts: Vec<String>,
    /// Optional raw instruction data encoded as Base64.
    #[serde(default)]
    pub data_base64: Option<String>,
    /// Optional raw instruction data encoded as hex.
    #[serde(default)]
    pub data_hex: Option<String>,
    /// Optional decoded token/lamport amount.
    #[serde(default)]
    pub amount: Option<u64>,
    /// Optional target authority key for `SetAuthority`.
    #[serde(default)]
    pub new_authority: Option<String>,
    /// Optional target owner key for `Assign` / `AssignWithSeed`.
    #[serde(default)]
    pub new_owner: Option<String>,
    /// Optional delegate key for `Approve` / `ApproveChecked`.
    #[serde(default)]
    pub delegate: Option<String>,
    /// Optional destination key for `Transfer`.
    #[serde(default)]
    pub destination: Option<String>,
}

/// Request payload inspected offline by [`seeker_tx_preflight`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SeekerTxPreflightRequest {
    /// Structured instructions parsed by an MWA 2.0 caller or wallet intent.
    #[serde(default)]
    pub instructions: Vec<SolanaInstructionInput>,
    /// Optional raw serialized Solana wire transaction (or message) encoded as Base64.
    #[serde(default)]
    pub raw_tx_base64: Option<String>,
    /// Optional raw serialized Solana wire transaction (or message) encoded as hex.
    #[serde(default)]
    pub raw_tx_hex: Option<String>,
    /// Known-good user addresses used to detect lookalike address-poisoning attacks.
    #[serde(default)]
    pub trusted_addresses: Vec<String>,
    /// Expected recipient address for the current transfer/swap.
    #[serde(default)]
    pub expected_recipient: Option<String>,
    /// Optional custom safe token allowance ceiling (defaults to [`DEFAULT_MAX_SAFE_ALLOWANCE`]).
    #[serde(default)]
    pub max_safe_allowance: Option<u64>,
}

/// Individual risk finding produced during preflight inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightFinding {
    /// Machine-readable finding code.
    pub code: PreflightFindingCode,
    /// Finding severity (`Safe`, `Warn`, or `Block`).
    pub severity: PreflightRiskLevel,
    /// Zero-based index of the offending instruction, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_index: Option<usize>,
    /// Base58 program ID associated with the finding, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program_id: Option<String>,
    /// Concise summary of the detected risk.
    pub summary: String,
    /// Optional technical detail (e.g. opcode, allowance, or lookalike pair).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Complete offline preflight inspection report returned by [`seeker_tx_preflight`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeekerTxPreflightReport {
    /// Highest severity across all findings (`Safe`, `Warn`, or `Block`).
    pub risk_level: PreflightRiskLevel,
    /// Canonical lowercase verdict string (`"safe"`, `"warn"`, or `"block"`).
    pub verdict: String,
    /// `true` when `risk_level == PreflightRiskLevel::Block` and Seed Vault signing must halt.
    pub requires_explicit_block: bool,
    /// Ordered list of all detected findings.
    pub findings: Vec<PreflightFinding>,
    /// Human-readable preflight summary for wallet confirmation UI / TTS.
    pub explanation: String,
    /// `warning_double` haptic payload whenever `risk_level` is `Warn` or `Block`; `None` if `Safe`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haptic_trigger: Option<HapticTriggerSpec>,
    /// Total number of structured + wire-decoded instructions inspected.
    pub decoded_instruction_count: usize,
}

#[derive(Debug, Clone)]
struct DecodedInstruction {
    program_id: Option<String>,
    unresolved_program_index: Option<u8>,
    unresolved_account_indices: Vec<u8>,
    has_v0_lookup_table_entries: bool,
    instruction_kind: Option<String>,
    accounts: Vec<String>,
    raw_data: Vec<u8>,
    amount: Option<u64>,
    extra_addresses: Vec<String>,
}

/// Inspect an MWA 2.0 transaction offline before Seed Vault signing.
pub fn seeker_tx_preflight(req: &SeekerTxPreflightRequest) -> SeekerTxPreflightReport {
    let mut findings: Vec<PreflightFinding> = Vec::new();
    let mut decoded: Vec<DecodedInstruction> = Vec::new();

    // 1. Collect structured instructions.
    for (idx, ix) in req.instructions.iter().enumerate() {
        let mut raw_data = Vec::new();
        if let Some(b64) = ix
            .data_base64
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match decode_base64(b64) {
                Ok(bytes) => raw_data = bytes,
                Err(err) => findings.push(PreflightFinding {
                    code: PreflightFindingCode::MalformedTransaction,
                    severity: PreflightRiskLevel::Block,
                    instruction_index: Some(idx),
                    program_id: Some(ix.program_id.clone()),
                    summary: "Malformed instruction data_base64 payload".to_string(),
                    detail: Some(err),
                }),
            }
        } else if let Some(hx) = ix
            .data_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            match decode_hex_bytes(hx) {
                Ok(bytes) => raw_data = bytes,
                Err(err) => findings.push(PreflightFinding {
                    code: PreflightFindingCode::MalformedTransaction,
                    severity: PreflightRiskLevel::Block,
                    instruction_index: Some(idx),
                    program_id: Some(ix.program_id.clone()),
                    summary: "Malformed instruction data_hex payload".to_string(),
                    detail: Some(err),
                }),
            }
        }

        let mut extra_addresses = Vec::new();
        for addr in [
            ix.destination.as_deref(),
            ix.delegate.as_deref(),
            ix.new_authority.as_deref(),
            ix.new_owner.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let trimmed = addr.trim();
            if !trimmed.is_empty() {
                extra_addresses.push(trimmed.to_string());
            }
        }

        decoded.push(DecodedInstruction {
            program_id: Some(ix.program_id.trim().to_string()),
            unresolved_program_index: None,
            unresolved_account_indices: Vec::new(),
            has_v0_lookup_table_entries: false,
            instruction_kind: ix.instruction_kind.clone(),
            accounts: ix.accounts.clone(),
            raw_data,
            amount: ix.amount,
            extra_addresses,
        });
    }

    // 2. Decode raw Solana wire transaction payloads (Base64 and/or hex).
    if let Some(b64) = req
        .raw_tx_base64
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match decode_base64(b64).and_then(|bytes| parse_solana_wire_tx(&bytes)) {
            Ok(mut wire_ixs) => decoded.append(&mut wire_ixs),
            Err(err) => findings.push(PreflightFinding {
                code: PreflightFindingCode::MalformedTransaction,
                severity: PreflightRiskLevel::Block,
                instruction_index: None,
                program_id: None,
                summary: "Malformed raw_tx_base64 Solana transaction payload".to_string(),
                detail: Some(err),
            }),
        }
    }

    if let Some(hx) = req
        .raw_tx_hex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match decode_hex_bytes(hx).and_then(|bytes| parse_solana_wire_tx(&bytes)) {
            Ok(mut wire_ixs) => decoded.append(&mut wire_ixs),
            Err(err) => findings.push(PreflightFinding {
                code: PreflightFindingCode::MalformedTransaction,
                severity: PreflightRiskLevel::Block,
                instruction_index: None,
                program_id: None,
                summary: "Malformed raw_tx_hex Solana transaction payload".to_string(),
                detail: Some(err),
            }),
        }
    }

    let has_raw = req
        .raw_tx_base64
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || req
            .raw_tx_hex
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
    if req.instructions.is_empty() && !has_raw && findings.is_empty() {
        findings.push(PreflightFinding {
            code: PreflightFindingCode::MalformedTransaction,
            severity: PreflightRiskLevel::Block,
            instruction_index: None,
            program_id: None,
            summary: "No transaction instructions or raw wire payload provided for preflight"
                .to_string(),
            detail: None,
        });
    }

    // Build trusted address set for lookalike address-poisoning checks (fail-closed on malformed pubkeys).
    let mut trusted: Vec<String> = Vec::new();
    if let Some(exp) = req
        .expected_recipient
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if is_valid_base58_pubkey(exp) {
            trusted.push(exp.to_string());
        } else {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::MalformedTransaction,
                severity: PreflightRiskLevel::Block,
                instruction_index: None,
                program_id: None,
                summary:
                    "expected_recipient is not a valid 32-byte Base58 Solana public key (fail-closed)"
                        .to_string(),
                detail: Some(exp.to_string()),
            });
        }
    }
    for addr in &req.trusted_addresses {
        let t = addr.trim();
        if t.is_empty() {
            continue;
        }
        if is_valid_base58_pubkey(t) {
            if !trusted.iter().any(|existing| existing == t) {
                trusted.push(t.to_string());
            }
        } else {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::MalformedTransaction,
                severity: PreflightRiskLevel::Block,
                instruction_index: None,
                program_id: None,
                summary:
                    "trusted_addresses entry is not a valid 32-byte Base58 Solana public key (fail-closed)"
                        .to_string(),
                detail: Some(t.to_string()),
            });
        }
    }

    let safe_ceiling = req.max_safe_allowance.unwrap_or(DEFAULT_MAX_SAFE_ALLOWANCE);
    let mut seen_lookalikes: HashSet<(String, String)> = HashSet::new();

    // 3. Analyze every decoded instruction (fail-closed on unknown programs or unrecognized opcodes).
    for (idx, ix) in decoded.iter().enumerate() {
        let Some(program_id) = ix.program_id.as_deref() else {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::UnresolvedLookupTable,
                severity: PreflightRiskLevel::Block,
                instruction_index: Some(idx),
                program_id: None,
                summary:
                    "v0 Address Lookup Table program index cannot be verified offline (fail-closed)"
                        .to_string(),
                detail: ix
                    .unresolved_program_index
                    .map(|p| format!("program_id_index={p}")),
            });
            continue;
        };

        if !is_valid_base58_pubkey(program_id) {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::MalformedTransaction,
                severity: PreflightRiskLevel::Block,
                instruction_index: Some(idx),
                program_id: Some(program_id.to_string()),
                summary: "Instruction program_id is not a valid 32-byte Base58 Solana public key"
                    .to_string(),
                detail: None,
            });
            continue;
        }

        if !AUDITED_EXECUTABLE_PROGRAM_IDS.contains(&program_id) {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::UnknownProgramRejected,
                severity: PreflightRiskLevel::Block,
                instruction_index: Some(idx),
                program_id: Some(program_id.to_string()),
                summary: format!(
                    "Unverified program '{program_id}' rejected by offline Seed Vault preflight"
                ),
                detail: Some("program_id is outside offline audited program allowlist".to_string()),
            });
            continue;
        }

        let norm_kind = ix
            .instruction_kind
            .as_deref()
            .map(normalize_instruction_kind)
            .unwrap_or_default();

        let is_token_prog =
            program_id == SPL_TOKEN_PROGRAM_ID || program_id == SPL_TOKEN_2022_PROGRAM_ID;
        let is_system_prog = program_id == SYSTEM_PROGRAM_ID;

        if !ix.unresolved_account_indices.is_empty() || ix.has_v0_lookup_table_entries {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::UnresolvedLookupTable,
                severity: PreflightRiskLevel::Block,
                instruction_index: Some(idx),
                program_id: Some(program_id.to_string()),
                summary:
                    "v0 Address Lookup Table account indices cannot be verified offline (fail-closed)"
                        .to_string(),
                detail: Some(format!(
                    "unresolved_account_indices={:?}",
                    ix.unresolved_account_indices
                )),
            });
        }

        for cand_acct in ix
            .accounts
            .iter()
            .chain(ix.extra_addresses.iter())
            .map(|s| s.trim())
        {
            if cand_acct.is_empty() || !is_valid_base58_pubkey(cand_acct) {
                findings.push(PreflightFinding {
                    code: PreflightFindingCode::MalformedTransaction,
                    severity: PreflightRiskLevel::Block,
                    instruction_index: Some(idx),
                    program_id: Some(program_id.to_string()),
                    summary:
                        "Instruction account or destination address is not a valid 32-byte Base58 Solana public key"
                            .to_string(),
                    detail: Some(cand_acct.to_string()),
                });
            }
        }

        // Validate opcode / instruction_kind recognition for every allowlisted program so
        // opaque or unrecognized opcodes fail closed as `Block` (never `Safe`).
        if let Some(unrec_detail) = check_known_program_instruction_recognized(
            program_id,
            &norm_kind,
            &ix.raw_data,
            ix.accounts.len(),
        ) {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::UnrecognizedInstructionData,
                severity: PreflightRiskLevel::Block,
                instruction_index: Some(idx),
                program_id: Some(program_id.to_string()),
                summary: "Unrecognized or undecodable instruction opcode/payload blocked offline"
                    .to_string(),
                detail: Some(unrec_detail),
            });
        }

        // 3a. Bundled SPL Token / Token-2022 SetAuthority / SetCloseAuthority -> Block.
        let raw_is_set_authority = is_token_prog && ix.raw_data.first() == Some(&6);
        let kind_is_set_authority =
            matches!(norm_kind.as_str(), "setauthority" | "setcloseauthority");
        if raw_is_set_authority || kind_is_set_authority {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::BundledSetAuthority,
                severity: PreflightRiskLevel::Block,
                instruction_index: Some(idx),
                program_id: Some(program_id.to_string()),
                summary: "Bundled SPL Token SetAuthority instruction can hijack account ownership"
                    .to_string(),
                detail: Some(if raw_is_set_authority {
                    "opcode=6 (SetAuthority)".to_string()
                } else {
                    format!(
                        "instruction_kind={}",
                        ix.instruction_kind.as_deref().unwrap_or("")
                    )
                }),
            });
        }

        // 3b. Bundled System Program Assign / AssignWithSeed -> Block.
        let sys_opcode = if is_system_prog && ix.raw_data.len() >= 4 {
            Some(u32::from_le_bytes([
                ix.raw_data[0],
                ix.raw_data[1],
                ix.raw_data[2],
                ix.raw_data[3],
            ]))
        } else {
            None
        };
        let raw_is_assign = matches!(sys_opcode, Some(1) | Some(10));
        let kind_is_assign = matches!(norm_kind.as_str(), "assign" | "assignwithseed");
        if raw_is_assign || kind_is_assign {
            findings.push(PreflightFinding {
                code: PreflightFindingCode::BundledSystemAssign,
                severity: PreflightRiskLevel::Block,
                instruction_index: Some(idx),
                program_id: Some(program_id.to_string()),
                summary: "Bundled System Program Assign instruction reassigns account ownership"
                    .to_string(),
                detail: Some(if let Some(op) = sys_opcode {
                    format!("system_opcode={op}")
                } else {
                    format!(
                        "instruction_kind={}",
                        ix.instruction_kind.as_deref().unwrap_or("")
                    )
                }),
            });
        }

        // 3c. Token Approve / ApproveChecked drainer detection.
        let raw_is_approve = is_token_prog && matches!(ix.raw_data.first(), Some(4) | Some(13));
        let kind_is_approve = matches!(norm_kind.as_str(), "approve" | "approvechecked");
        if raw_is_approve || kind_is_approve {
            let amount = ix.amount.or_else(|| {
                if ix.raw_data.len() >= 9 {
                    Some(u64::from_le_bytes([
                        ix.raw_data[1],
                        ix.raw_data[2],
                        ix.raw_data[3],
                        ix.raw_data[4],
                        ix.raw_data[5],
                        ix.raw_data[6],
                        ix.raw_data[7],
                        ix.raw_data[8],
                    ]))
                } else {
                    None
                }
            });
            match amount {
                Some(amt) if amt >= u64::MAX / 2 => {
                    findings.push(PreflightFinding {
                        code: PreflightFindingCode::UnlimitedTokenApprove,
                        severity: PreflightRiskLevel::Block,
                        instruction_index: Some(idx),
                        program_id: Some(program_id.to_string()),
                        summary: "Unlimited SPL Token Approve delegate allowance detected"
                            .to_string(),
                        detail: Some(format!("amount={amt}")),
                    });
                }
                Some(amt) if amt > safe_ceiling => {
                    findings.push(PreflightFinding {
                        code: PreflightFindingCode::ExcessiveTokenAllowance,
                        severity: PreflightRiskLevel::Warn,
                        instruction_index: Some(idx),
                        program_id: Some(program_id.to_string()),
                        summary: format!(
                            "Token Approve allowance ({amt}) exceeds max_safe_allowance ({safe_ceiling})"
                        ),
                        detail: Some(format!("amount={amt}, max_safe_allowance={safe_ceiling}")),
                    });
                }
                None => {
                    findings.push(PreflightFinding {
                        code: PreflightFindingCode::UnrecognizedInstructionData,
                        severity: PreflightRiskLevel::Block,
                        instruction_index: Some(idx),
                        program_id: Some(program_id.to_string()),
                        summary: "Token Approve instruction has undecodable allowance amount (blocked fail-closed)"
                            .to_string(),
                        detail: None,
                    });
                }
                Some(_) => {}
            }
        }

        // 3d. Lookalike address poisoning check against expected_recipient & trusted_addresses.
        if !trusted.is_empty() {
            for cand in ix
                .extra_addresses
                .iter()
                .chain(ix.accounts.iter())
                .map(|s| s.trim())
            {
                if WELL_KNOWN_PROGRAM_IDS.contains(&cand) || !is_valid_base58_pubkey(cand) {
                    continue;
                }
                for good in &trusted {
                    if cand == good {
                        continue;
                    }
                    let prefix_len = common_prefix_len(cand, good);
                    let suffix_len = common_suffix_len(cand, good);
                    if prefix_len >= 4 && suffix_len >= 4 {
                        let pair = (cand.to_string(), good.clone());
                        if seen_lookalikes.insert(pair) {
                            findings.push(PreflightFinding {
                                code: PreflightFindingCode::AddressPoisoningLookalike,
                                severity: PreflightRiskLevel::Block,
                                instruction_index: Some(idx),
                                program_id: Some(program_id.to_string()),
                                summary: "Address-poisoning lookalike detected (matching prefix & suffix with differing middle bytes)"
                                    .to_string(),
                                detail: Some(format!(
                                    "candidate={cand}, trusted={good}, prefix_match={prefix_len}, suffix_match={suffix_len}"
                                )),
                            });
                        }
                    }
                }
            }
        }
    }

    let risk_level = findings
        .iter()
        .map(|f| f.severity)
        .max()
        .unwrap_or(PreflightRiskLevel::Safe);

    let (verdict, requires_explicit_block, haptic_trigger) = match risk_level {
        PreflightRiskLevel::Safe => ("safe".to_string(), false, None),
        PreflightRiskLevel::Warn => (
            "warn".to_string(),
            false,
            Some(HapticTriggerSpec::warning_double()),
        ),
        PreflightRiskLevel::Block => (
            "block".to_string(),
            true,
            Some(HapticTriggerSpec::warning_double()),
        ),
    };

    let explanation = if findings.is_empty() {
        format!(
            "Preflight verified {} instruction(s): no authority hijacks, drainer approvals, or lookalike addresses detected.",
            decoded.len()
        )
    } else {
        let summaries: Vec<&str> = findings.iter().map(|f| f.summary.as_str()).collect();
        format!(
            "Preflight verdict={verdict} across {} instruction(s): {}",
            decoded.len(),
            summaries.join("; ")
        )
    };

    SeekerTxPreflightReport {
        risk_level,
        verdict,
        requires_explicit_block,
        findings,
        explanation,
        haptic_trigger,
        decoded_instruction_count: decoded.len(),
    }
}

/// Return the OpenAI / FunctionGemma tool JSON schema for `seeker_tx_preflight`.
pub fn seeker_tx_preflight_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "seeker_tx_preflight",
            "description": "Offline Solana MWA 2.0 transaction preflight inspector. Decodes structured instructions or raw Base64/hex Solana transactions before Seed Vault signing to block SetAuthority/Assign ownership hijacks, unlimited Approve drainers, and lookalike address poisoning, emitting a warning_double haptic on Warn/Block.",
            "parameters": {
                "type": "object",
                "properties": {
                    "instructions": {
                        "type": "array",
                        "description": "Optional structured instruction objects (program_id, instruction_kind, accounts, amount, data_base64/data_hex, destination, delegate, new_authority, new_owner).",
                        "items": {
                            "type": "object",
                            "properties": {
                                "program_id": { "type": "string" },
                                "instruction_kind": { "type": "string" },
                                "accounts": { "type": "array", "items": { "type": "string" } },
                                "data_base64": { "type": "string" },
                                "data_hex": { "type": "string" },
                                "amount": { "type": "integer", "minimum": 0 },
                                "new_authority": { "type": "string" },
                                "new_owner": { "type": "string" },
                                "delegate": { "type": "string" },
                                "destination": { "type": "string" }
                            },
                            "required": ["program_id"]
                        }
                    },
                    "raw_tx_base64": {
                        "type": "string",
                        "description": "Optional Base64-encoded Solana legacy or v0 wire transaction (or serialized message)."
                    },
                    "raw_tx_hex": {
                        "type": "string",
                        "description": "Optional hex-encoded Solana legacy or v0 wire transaction (or serialized message)."
                    },
                    "expected_recipient": {
                        "type": "string",
                        "description": "Expected Base58 recipient address checked for lookalike address poisoning."
                    },
                    "trusted_addresses": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Additional trusted Base58 addresses checked against instruction accounts."
                    },
                    "max_safe_allowance": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "Optional allowance threshold above which token Approve instructions emit Warn."
                    }
                },
                "required": []
            }
        }
    })
}

/// Encode raw bytes as Base58 (Bitcoin/Solana alphabet).
pub fn encode_base58(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let zeros = bytes.iter().take_while(|&&b| b == 0).count();
    let mut digits: Vec<u8> = Vec::with_capacity(bytes.len() * 138 / 100 + 1);
    for &byte in bytes {
        let mut carry = byte as u32;
        for d in &mut digits {
            carry += (*d as u32) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut out = String::with_capacity(zeros + digits.len());
    for _ in 0..zeros {
        out.push('1');
    }
    for &d in digits.iter().rev() {
        out.push(BASE58_ALPHABET[d as usize] as char);
    }
    out
}

/// Decode a Base58 string (Bitcoin/Solana alphabet) into raw bytes.
pub fn decode_base58(input: &str) -> Result<Vec<u8>, String> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let zeros = input.bytes().take_while(|&b| b == b'1').count();
    let mut bytes: Vec<u8> = Vec::with_capacity(input.len() * 733 / 1000 + 1);
    for ch in input.bytes() {
        let val = BASE58_ALPHABET
            .iter()
            .position(|&c| c == ch)
            .ok_or_else(|| format!("invalid Base58 character '{}'", ch as char))?
            as u32;
        let mut carry = val;
        for b in &mut bytes {
            carry += (*b as u32) * 58;
            *b = (carry & 0xff) as u8;
            carry >>= 8;
        }
        while carry > 0 {
            bytes.push((carry & 0xff) as u8);
            carry >>= 8;
        }
    }
    let mut out = vec![0u8; zeros];
    out.extend(bytes.iter().rev().copied());
    Ok(out)
}

/// Return `true` when `s` is a valid 32-byte Base58-encoded Solana public key (`32..=44` chars).
pub fn is_valid_base58_pubkey(s: &str) -> bool {
    (32..=44).contains(&s.len()) && decode_base58(s).is_ok_and(|bytes| bytes.len() == 32)
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

fn common_suffix_len(a: &str, b: &str) -> usize {
    a.bytes()
        .rev()
        .zip(b.bytes().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

fn normalize_instruction_kind(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn check_known_program_instruction_recognized(
    program_id: &str,
    norm_kind: &str,
    raw_data: &[u8],
    account_count: usize,
) -> Option<String> {
    if program_id == SYSTEM_PROGRAM_ID {
        let kind_ok = matches!(
            norm_kind,
            "createaccount"
                | "assign"
                | "transfer"
                | "soltransfer"
                | "systemtransfer"
                | "transferwithseed"
                | "allocate"
                | "assignwithseed"
        );
        if !norm_kind.is_empty() && !kind_ok {
            return Some(format!(
                "unrecognized System Program instruction_kind '{norm_kind}'"
            ));
        }
        if !raw_data.is_empty() {
            if raw_data.len() < 4 {
                return Some(format!(
                    "truncated System Program instruction data ({} < 4 bytes)",
                    raw_data.len()
                ));
            }
            let op = u32::from_le_bytes([raw_data[0], raw_data[1], raw_data[2], raw_data[3]]);
            let raw_ok = match op {
                0 => {
                    // CreateAccount: 4B opcode + 8B lamports + 8B space + 32B owner_pubkey
                    if raw_data.len() == 52 {
                        let owner_b58 = encode_base58(&raw_data[20..52]);
                        AUDITED_EXECUTABLE_PROGRAM_IDS.contains(&owner_b58.as_str())
                    } else {
                        false
                    }
                }
                1 | 10 => true, // Assign / AssignWithSeed (flagged as BundledSystemAssign Block)
                2 | 8 => raw_data.len() == 12, // Transfer / Allocate
                7 => raw_data.len() >= 44, // TransferWithSeed
                _ => false,
            };
            if !raw_ok {
                return Some(format!(
                    "unrecognized or unsafe System Program opcode={op} (len={})",
                    raw_data.len()
                ));
            }
            return None;
        }
        if kind_ok {
            return None;
        }
        return Some(
            "System Program instruction missing both instruction_kind and raw data".to_string(),
        );
    }

    if program_id == SPL_TOKEN_PROGRAM_ID || program_id == SPL_TOKEN_2022_PROGRAM_ID {
        let kind_ok = matches!(
            norm_kind,
            "initializeaccount"
                | "initializeaccount2"
                | "initializeaccount3"
                | "transfer"
                | "transferchecked"
                | "approve"
                | "approvechecked"
                | "revoke"
                | "revokedelegate"
                | "setauthority"
                | "setcloseauthority"
                | "mintto"
                | "minttochecked"
                | "burn"
                | "burnchecked"
                | "closeaccount"
                | "syncnative"
        );
        if !norm_kind.is_empty() && !kind_ok {
            return Some(format!(
                "unrecognized SPL Token instruction_kind '{norm_kind}'"
            ));
        }
        if !raw_data.is_empty() {
            let op = raw_data[0];
            let raw_ok = match op {
                1 | 5 | 9 | 17 => raw_data.len() == 1,
                3 | 4 | 7 | 8 => raw_data.len() == 9,
                6 => raw_data.len() >= 3, // SetAuthority (flagged as BundledSetAuthority Block)
                12..=15 => raw_data.len() == 10,
                16 | 18 => raw_data.len() == 33,
                _ => false,
            };
            if !raw_ok {
                return Some(format!(
                    "unrecognized SPL Token opcode={op} (len={})",
                    raw_data.len()
                ));
            }
            return None;
        }
        if kind_ok {
            return None;
        }
        return Some(
            "SPL Token instruction missing both instruction_kind and raw data".to_string(),
        );
    }

    if program_id == ASSOCIATED_TOKEN_PROGRAM_ID {
        let kind_ok = matches!(
            norm_kind,
            "create"
                | "createassociatedtokenaccount"
                | "createidempotent"
                | "createassociatedtokenaccountidempotent"
        );
        if !norm_kind.is_empty() && !kind_ok {
            return Some(format!("unrecognized ATA instruction_kind '{norm_kind}'"));
        }
        if !raw_data.is_empty() && !matches!(raw_data, [0] | [1]) {
            return Some(format!(
                "unrecognized ATA opcode bytes (len={})",
                raw_data.len()
            ));
        }
        if norm_kind.is_empty() && raw_data.is_empty() && account_count < 6 {
            return Some(
                "Associated Token instruction missing instruction_kind, raw data, and required 6+ ATA accounts"
                    .to_string(),
            );
        }
        return None;
    }

    if program_id == COMPUTE_BUDGET_PROGRAM_ID {
        let kind_ok = matches!(
            norm_kind,
            "requestunits"
                | "requestheapframe"
                | "setcomputeunitlimit"
                | "setcomputeunitprice"
                | "setloadedaccountsdatasizelimit"
        );
        if !norm_kind.is_empty() && !kind_ok {
            return Some(format!(
                "unrecognized ComputeBudget instruction_kind '{norm_kind}'"
            ));
        }
        if !raw_data.is_empty() {
            let raw_ok = matches!(
                (raw_data[0], raw_data.len()),
                (0, 9) | (1, 5) | (2, 5) | (3, 9) | (4, 5)
            );
            if !raw_ok {
                return Some(format!(
                    "unrecognized ComputeBudget opcode={} (len={})",
                    raw_data[0],
                    raw_data.len()
                ));
            }
            return None;
        }
        if kind_ok {
            return None;
        }
        return Some(
            "ComputeBudget instruction missing both instruction_kind and raw data".to_string(),
        );
    }

    if program_id == MEMO_PROGRAM_ID || program_id == MEMO_V1_PROGRAM_ID {
        if !norm_kind.is_empty() && norm_kind != "memo" {
            return Some(format!("unrecognized Memo instruction_kind '{norm_kind}'"));
        }
        if !raw_data.is_empty() {
            if std::str::from_utf8(raw_data).is_err() {
                return Some("Memo instruction payload is not valid UTF-8".to_string());
            }
            return None;
        }
        if norm_kind == "memo" {
            return None;
        }
        return Some("empty Memo instruction without instruction_kind or UTF-8 text".to_string());
    }

    Some(format!("unhandled program '{program_id}'"))
}

fn decode_hex_bytes(raw: &str) -> Result<Vec<u8>, String> {
    let trimmed = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .unwrap_or(raw);
    let compact: String = trimmed
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    hex::decode(&compact).map_err(|e| format!("hex decode failed: {e}"))
}

fn decode_base64(raw: &str) -> Result<Vec<u8>, String> {
    let compact: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if compact.is_empty() {
        return Err("empty Base64 payload".to_string());
    }
    if compact.len() % 4 == 1 {
        return Err("invalid Base64 length".to_string());
    }
    let mut out = Vec::with_capacity((compact.len() * 3) / 4);
    let bytes = compact.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rem = bytes.len() - i;
        let b0 = b64_val(bytes[i])?;
        let b1 = if i + 1 < bytes.len() {
            b64_val(bytes[i + 1])?
        } else {
            return Err("truncated Base64 quantum".to_string());
        };
        let c2 = if i + 2 < bytes.len() {
            bytes[i + 2]
        } else {
            b'='
        };
        let c3 = if i + 3 < bytes.len() {
            bytes[i + 3]
        } else {
            b'='
        };

        if c2 == b'=' && c3 != b'=' {
            return Err("invalid Base64 padding".to_string());
        }
        if (c2 == b'=' || c3 == b'=') && i + 4 < bytes.len() {
            return Err("unexpected Base64 data after padding".to_string());
        }

        out.push((b0 << 2) | (b1 >> 4));
        if c2 != b'=' {
            let b2 = b64_val(c2)?;
            out.push(((b1 & 0x0f) << 4) | (b2 >> 2));
            if c3 != b'=' {
                let b3 = b64_val(c3)?;
                out.push(((b2 & 0x03) << 6) | b3);
            }
        }
        if rem < 4 {
            break;
        }
        i += 4;
    }
    Ok(out)
}

fn b64_val(b: u8) -> Result<u8, String> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' | b'-' => Ok(62),
        b'/' | b'_' => Ok(63),
        _ => Err(format!("invalid Base64 byte 0x{b:02x}")),
    }
}

fn parse_solana_wire_tx(bytes: &[u8]) -> Result<Vec<DecodedInstruction>, String> {
    if bytes.is_empty() {
        return Err("empty transaction payload".to_string());
    }
    // Try full VersionedTransaction / Transaction ([compact_u16 sig_count][64B * sig_count][Message]) first.
    if let Ok(ixs) = parse_signed_wire_tx(bytes) {
        return Ok(ixs);
    }
    // Fallback: allow raw serialized Solana Message bytes (without signature header) when strictly valid.
    parse_solana_message(bytes, None)
}

fn parse_signed_wire_tx(bytes: &[u8]) -> Result<Vec<DecodedInstruction>, String> {
    let mut pos = 0usize;
    let sig_count = read_compact_u16(bytes, &mut pos)? as usize;
    if sig_count == 0 || sig_count > 32 {
        return Err(format!("invalid signature count {sig_count}"));
    }
    let sig_bytes = sig_count
        .checked_mul(64)
        .ok_or_else(|| "signature byte overflow".to_string())?;
    if pos + sig_bytes > bytes.len() {
        return Err("truncated transaction signatures".to_string());
    }
    pos += sig_bytes;
    parse_solana_message(&bytes[pos..], Some(sig_count))
}

fn parse_solana_message(
    msg: &[u8],
    expected_req_sigs: Option<usize>,
) -> Result<Vec<DecodedInstruction>, String> {
    if msg.len() < 3 {
        return Err("truncated Solana message header".to_string());
    }
    let mut pos = 0usize;
    let is_v0 = (msg[pos] & 0x80) != 0;
    if is_v0 {
        let version = msg[pos] & 0x7f;
        if version != 0 {
            return Err(format!("unsupported Solana message version v{version}"));
        }
        pos += 1;
    }
    if pos + 3 > msg.len() {
        return Err("truncated Solana message header".to_string());
    }
    let num_req_sigs = msg[pos] as usize;
    let num_ro_signed = msg[pos + 1] as usize;
    let _num_ro_unsigned = msg[pos + 2] as usize;
    pos += 3;

    if let Some(sig_count) = expected_req_sigs {
        if num_req_sigs != sig_count {
            return Err(format!(
                "message header num_required_signatures ({num_req_sigs}) != wire signature count ({sig_count})"
            ));
        }
    }
    if num_ro_signed > num_req_sigs {
        return Err("num_readonly_signed_accounts exceeds num_required_signatures".to_string());
    }

    let num_keys = read_compact_u16(msg, &mut pos)? as usize;
    if num_keys == 0 || num_keys < num_req_sigs {
        return Err("invalid static account key count".to_string());
    }
    let keys_bytes = num_keys
        .checked_mul(32)
        .ok_or_else(|| "account key byte overflow".to_string())?;
    if pos + keys_bytes + 32 > msg.len() {
        return Err("truncated static account keys or recent blockhash".to_string());
    }

    let mut account_keys = Vec::with_capacity(num_keys);
    for _ in 0..num_keys {
        account_keys.push(encode_base58(&msg[pos..pos + 32]));
        pos += 32;
    }

    // Skip 32-byte recent_blockhash.
    pos += 32;

    let num_ixs = read_compact_u16(msg, &mut pos)? as usize;
    if num_ixs == 0 || num_ixs > 128 {
        return Err(format!("invalid instruction count {num_ixs}"));
    }

    let mut out = Vec::with_capacity(num_ixs);
    for _ in 0..num_ixs {
        if pos >= msg.len() {
            return Err("truncated compiled instruction".to_string());
        }
        let program_id_index = msg[pos];
        pos += 1;

        let num_acct_idxs = read_compact_u16(msg, &mut pos)? as usize;
        if pos + num_acct_idxs > msg.len() {
            return Err("truncated instruction account indices".to_string());
        }
        let acct_idxs = &msg[pos..pos + num_acct_idxs];
        pos += num_acct_idxs;

        let data_len = read_compact_u16(msg, &mut pos)? as usize;
        if pos + data_len > msg.len() {
            return Err("truncated instruction data".to_string());
        }
        let raw_data = msg[pos..pos + data_len].to_vec();
        pos += data_len;

        let program_id = account_keys.get(program_id_index as usize).cloned();
        let unresolved_program_index = if program_id.is_none() {
            if is_v0 {
                Some(program_id_index)
            } else {
                return Err(format!(
                    "legacy instruction program_id_index {program_id_index} out of bounds ({num_keys} keys)"
                ));
            }
        } else {
            None
        };

        let mut accounts = Vec::with_capacity(acct_idxs.len());
        let mut unresolved_account_indices = Vec::new();
        for &a_idx in acct_idxs {
            if let Some(key) = account_keys.get(a_idx as usize) {
                accounts.push(key.clone());
            } else if is_v0 {
                unresolved_account_indices.push(a_idx);
            } else {
                return Err(format!(
                    "legacy instruction account index {a_idx} out of bounds ({num_keys} keys)"
                ));
            }
        }

        out.push(DecodedInstruction {
            program_id,
            unresolved_program_index,
            unresolved_account_indices,
            has_v0_lookup_table_entries: false,
            instruction_kind: None,
            accounts,
            raw_data,
            amount: None,
            extra_addresses: Vec::new(),
        });
    }

    if is_v0 {
        let num_lookups = read_compact_u16(msg, &mut pos)? as usize;
        let mut total_lookup_slots = 0usize;
        for _ in 0..num_lookups {
            if pos + 32 > msg.len() {
                return Err("truncated v0 address table lookup key".to_string());
            }
            pos += 32;
            let w_len = read_compact_u16(msg, &mut pos)? as usize;
            if pos + w_len > msg.len() {
                return Err("truncated v0 writable lookup indices".to_string());
            }
            pos += w_len;
            let r_len = read_compact_u16(msg, &mut pos)? as usize;
            if pos + r_len > msg.len() {
                return Err("truncated v0 readonly lookup indices".to_string());
            }
            pos += r_len;
            total_lookup_slots = total_lookup_slots
                .saturating_add(w_len)
                .saturating_add(r_len);
        }
        if num_lookups > 0 || total_lookup_slots > 0 {
            if let Some(first_ix) = out.first_mut() {
                first_ix.has_v0_lookup_table_entries = true;
            }
        }
    }

    if pos != msg.len() {
        return Err(format!(
            "trailing unparsed bytes ({} remaining) in Solana message",
            msg.len() - pos
        ));
    }

    Ok(out)
}

fn read_compact_u16(bytes: &[u8], pos: &mut usize) -> Result<u16, String> {
    let mut val = 0u32;
    let mut shift = 0u32;
    for byte_idx in 0..3 {
        let b = *bytes
            .get(*pos)
            .ok_or_else(|| "unexpected EOF in compact-u16".to_string())?;
        *pos += 1;
        val |= ((b & 0x7f) as u32) << shift;
        if (b & 0x80) == 0 {
            if byte_idx > 0 && b == 0 {
                return Err("non-canonical compact-u16 encoding".to_string());
            }
            return u16::try_from(val).map_err(|_| "compact-u16 overflow".to_string());
        }
        shift += 7;
    }
    Err("overlong compact-u16".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_programs_and_unrecognized_opcodes_fail_closed() {
        let unknown_prog = encode_base58(&[0x77u8; 32]);
        let alice = encode_base58(&[0x21u8; 32]);

        // 1. Unknown third-party program MUST be Blocked (`UnknownProgramRejected`), NEVER Safe!
        let unknown_rep = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: unknown_prog,
                instruction_kind: Some("Swap".to_string()),
                accounts: vec![alice.clone()],
                data_hex: Some("01020304".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(unknown_rep.risk_level, PreflightRiskLevel::Block);
        assert_eq!(unknown_rep.verdict, "block");
        assert!(unknown_rep.requires_explicit_block);
        assert!(unknown_rep
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::UnknownProgramRejected));

        // 2. Known program with unrecognized opcode / opaque data MUST be Blocked (`UnrecognizedInstructionData`).
        let opaque_token_rep = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: SPL_TOKEN_2022_PROGRAM_ID.to_string(),
                accounts: vec![alice.clone()],
                data_hex: Some("ff010203".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(opaque_token_rep.risk_level, PreflightRiskLevel::Block);
        assert!(opaque_token_rep
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::UnrecognizedInstructionData));

        // 3. System AuthorizeNonceAccount (opcode 11) MUST be Blocked.
        let nonce_hijack_rep = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: SYSTEM_PROGRAM_ID.to_string(),
                accounts: vec![alice],
                data_hex: Some("0b000000".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(nonce_hijack_rep.risk_level, PreflightRiskLevel::Block);
        assert!(nonce_hijack_rep
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::UnrecognizedInstructionData));
    }

    #[test]
    fn p1_8_v0_unresolved_lookup_table_empty_ata_and_invalid_base58_fail_closed() {
        let payer_bytes = [0x21u8; 32];
        let payer_b58 = encode_base58(&payer_bytes);

        // 1. Version 0 (`0x80`) wire transaction referencing an unresolved Address Lookup Table
        //    account index (`2`, outside the 2 static keys) MUST fail closed (`Block`), never `Safe` or `Warn`.
        let mut raw_v0_tx = Vec::new();
        raw_v0_tx.push(1u8); // compact-u16: 1 signature
        raw_v0_tx.extend_from_slice(&[0u8; 64]); // 64-byte placeholder signature
        raw_v0_tx.push(0x80u8); // v0 message prefix
        raw_v0_tx.extend_from_slice(&[1u8, 0u8, 1u8]); // 1 req sig, 0 ro signed, 1 ro unsigned
        raw_v0_tx.push(2u8); // 2 static account keys: [payer, SystemProgram]
        raw_v0_tx.extend_from_slice(&payer_bytes);
        raw_v0_tx.extend_from_slice(&[0u8; 32]); // System Program = 32 zero bytes (`1111...1111`)
        raw_v0_tx.extend_from_slice(&[0x55u8; 32]); // recent blockhash
        raw_v0_tx.push(1u8); // 1 compiled instruction
        raw_v0_tx.push(1u8); // program_id_index = 1 (System Program)
        raw_v0_tx.push(2u8); // 2 accounts: [0 (payer), 2 (unresolved ALT writable index!)]
        raw_v0_tx.extend_from_slice(&[0u8, 2u8]);
        let mut sys_transfer_data = Vec::with_capacity(12);
        sys_transfer_data.extend_from_slice(&2u32.to_le_bytes());
        sys_transfer_data.extend_from_slice(&1_000u64.to_le_bytes());
        raw_v0_tx.push(sys_transfer_data.len() as u8);
        raw_v0_tx.extend_from_slice(&sys_transfer_data);
        raw_v0_tx.push(1u8); // 1 address table lookup entry
        raw_v0_tx.extend_from_slice(&[0x33u8; 32]); // lookup table pubkey
        raw_v0_tx.push(1u8); // 1 writable index
        raw_v0_tx.push(0u8);
        raw_v0_tx.push(0u8); // 0 readonly indices

        let v0_rep = seeker_tx_preflight(&SeekerTxPreflightRequest {
            raw_tx_hex: Some(hex::encode(&raw_v0_tx)),
            ..Default::default()
        });
        assert_eq!(v0_rep.risk_level, PreflightRiskLevel::Block);
        assert_eq!(v0_rep.verdict, "block");
        assert!(v0_rep.requires_explicit_block);
        assert!(v0_rep
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::UnresolvedLookupTable));

        // 2. Empty-data Associated Token Account instruction with fewer than 6 accounts MUST fail closed.
        let short_ata_rep = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: ASSOCIATED_TOKEN_PROGRAM_ID.to_string(),
                accounts: vec![payer_b58.clone(), payer_b58.clone()],
                data_hex: Some(String::new()),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(short_ata_rep.risk_level, PreflightRiskLevel::Block);
        assert!(short_ata_rep
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::UnrecognizedInstructionData));

        // 3. Invalid Base58 characters (`0`, `O`, `I`, `l`, `_`) in `expected_recipient` or
        //    instruction `accounts` MUST fail closed with `MalformedTransaction`.
        let bad_recip_rep = seeker_tx_preflight(&SeekerTxPreflightRequest {
            expected_recipient: Some("0OIl_invalid_base58_recipient".to_string()),
            instructions: vec![SolanaInstructionInput {
                program_id: SYSTEM_PROGRAM_ID.to_string(),
                instruction_kind: Some("Transfer".to_string()),
                accounts: vec![payer_b58.clone(), payer_b58],
                amount: Some(500),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(bad_recip_rep.risk_level, PreflightRiskLevel::Block);
        assert!(bad_recip_rep
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::MalformedTransaction));

        let bad_acct_rep = seeker_tx_preflight(&SeekerTxPreflightRequest {
            instructions: vec![SolanaInstructionInput {
                program_id: SYSTEM_PROGRAM_ID.to_string(),
                instruction_kind: Some("Transfer".to_string()),
                accounts: vec!["0OIl_bad_account_key".to_string()],
                amount: Some(500),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert_eq!(bad_acct_rep.risk_level, PreflightRiskLevel::Block);
        assert!(bad_acct_rep
            .findings
            .iter()
            .any(|f| f.code == PreflightFindingCode::MalformedTransaction));
    }
}
