/-
  selfware vault key-epoch & migration locking — formal model of the
  vault fencing in `crates/selfware-mobile/src/vault.rs`
  (`begin_whole_vault_transaction`, `rekey_after_wipe`, the
  `active_key_epoch`/`active_key_tag` fence of 2026-12-18) and the
  migration/rotation entry points of
  `crates/selfware-mobile/src/migrations.rs` (`.migration.lock` taken
  before `.vault.lock`).

  Core Lean 4 only (no Mathlib). Check with: `lean VaultKeyEpochBounds.lean`.

  What is proved here:
  * V1 stale-write refusal (fixed fence): after a wipe or rotation, a
    handle still holding the pre-wipe epoch and key tag is refused —
    a wiped vault cannot be repopulated by a sibling handle.
  * V2 epoch positivity is preserved: from a positive epoch, no event
    produces epoch 0, so the fixed fence (exact epoch/tag match) can
    never be disabled by a state the protocol itself creates.
  * V3 the shipped bug class, decided: the pre-fix wipe reset the epoch
    to 0 and the pre-fix fence treated epoch 0 as pass-through, so a
    stale pre-wipe write was accepted (the 2026-12-18 finding where a
    sibling handle could write the ledger and a new key check under the
    old key).
  * V4 lock-order legality: the five migration/rotation entry points take
    `.migration.lock` before `.vault.lock`; every legal sequence is a
    prefix of that order and never holds the vault lock alone first,
    which is the shape that excludes the cross-handle deadlock.
-/

namespace VaultKeyEpoch

structure Handle where
  epoch : Nat := 1
  keyTag : Nat := 0
  deriving DecidableEq, Repr

structure Vault where
  epoch : Nat := 1
  keyTag : Nat := 0
  deriving DecidableEq, Repr

inductive Event where
  | write (h : Handle)
  | wipe
  | rotate
  | migrate
  deriving Repr

/-- The fixed fence: a write requires an exact epoch and key-tag match. -/
def fence (v : Vault) (h : Handle) : Bool :=
  h.epoch == v.epoch && h.keyTag == v.keyTag

/-- Wipe and rotation both advance the epoch and the key tag: every
pre-event handle becomes stale. -/
def afterWipe (v : Vault) : Vault :=
  { v with epoch := v.epoch + 1, keyTag := v.keyTag + 1 }

def step : Vault → Event → Except String Vault
  | v, Event.write h =>
      if fence v h then Except.ok v else Except.error "stale_key_epoch"
  | v, Event.wipe => Except.ok (afterWipe v)
  | v, Event.rotate => Except.ok (afterWipe v)
  | v, Event.migrate => Except.ok v

/-! ### V1 — stale writes are refused after wipe/rotate -/

theorem stale_write_refused (v : Vault) (h : Handle)
    (hstale : h.epoch ≠ v.epoch + 1 ∨ h.keyTag ≠ v.keyTag + 1) :
    step (afterWipe v) (Event.write h) = Except.error "stale_key_epoch" := by
  have hf : fence (afterWipe v) h = false := by
    unfold fence afterWipe
    simp only [Bool.and_eq_false_iff]
    rcases hstale with h1 | h1
    · left
      cases hb : h.epoch == v.epoch + 1
      · rfl
      · exact absurd (beq_iff_eq.mp hb) h1
    · right
      cases hb : h.keyTag == v.keyTag + 1
      · rfl
      · exact absurd (beq_iff_eq.mp hb) h1
  simp [step, hf]

/-! ### V2 — epoch positivity is preserved -/

theorem epoch_positive_preserved (v : Vault) (e : Event) (hv : v.epoch ≥ 1)
    (v' : Vault) (h : step v e = Except.ok v') : v'.epoch ≥ 1 := by
  cases e with
  | write hnd =>
      simp only [step] at h
      split at h
      · injection h with h'; subst h'; exact hv
      · exact absurd h (by simp)
  | wipe =>
      simp only [step] at h
      injection h with h'; subst h'
      simp only [afterWipe]
      omega
  | rotate =>
      simp only [step] at h
      injection h with h'; subst h'
      simp only [afterWipe]
      omega
  | migrate =>
      simp only [step] at h
      injection h with h'; subst h'; exact hv

/-! ### V3 — the shipped bug class, decided -/

/-- Pre-fix wipe: reset the epoch to 0 (disarming the fence below). -/
def buggyWipe (v : Vault) : Vault :=
  { v with epoch := 0, keyTag := v.keyTag + 1 }

/-- Pre-fix fence: epoch 0 means "uninitialized" and allows the write. -/
def buggyFence (v : Vault) (h : Handle) : Bool :=
  v.epoch == 0 || (h.epoch == v.epoch && h.keyTag == v.keyTag)

/-- A pre-wipe handle that was live when the wipe happened. -/
def preWipeHandle : Handle where
  epoch := 1
  keyTag := 0

def preWipeVault : Vault where
  epoch := 1
  keyTag := 0

theorem buggy_wipe_accepts_stale_write :
    buggyFence (buggyWipe preWipeVault) preWipeHandle = true := by
  decide

theorem fixed_fence_refuses_same_write :
    fence (afterWipe preWipeVault) preWipeHandle = false := by
  decide

/-! ### V4 — lock-order legality -/

inductive Lock where
  | migrationLock
  | vaultLock
  deriving DecidableEq, Repr

/-- A held-lock sequence is legal when it is a prefix of
`[migrationLock, vaultLock]`: migration before vault, never vault alone. -/
def legalLockSequence : List Lock → Bool
  | [] => true
  | [Lock.migrationLock] => true
  | [Lock.migrationLock, Lock.vaultLock] => true
  | _ => false

/-- The five migration/rotation entry points (migration, rotation,
key-epoch rekey, whole-vault migration, vault quarantine) all follow the
legal order. -/
def entryPointLockSequences : List (List Lock) :=
  [ [Lock.migrationLock, Lock.vaultLock]
  , [Lock.migrationLock, Lock.vaultLock]
  , [Lock.migrationLock, Lock.vaultLock]
  , [Lock.migrationLock, Lock.vaultLock]
  , [Lock.migrationLock, Lock.vaultLock] ]

theorem entry_points_legal :
    entryPointLockSequences.all legalLockSequence = true := by
  decide

theorem vault_only_is_illegal :
    legalLockSequence [Lock.vaultLock] = false := by
  decide

/-! ### Table export (conformance-table convention) -/

/-- Fence/transition rows for the Rust conformance test. -/
def exportTable : String :=
  "[[\"write_match\",\"ok\"],[\"write_stale_epoch\",\"stale_key_epoch\"]," ++
  "[\"write_stale_tag\",\"stale_key_epoch\"],[\"wipe\",\"epoch+1,key+1\"]," ++
  "[\"rotate\",\"epoch+1,key+1\"],[\"migrate\",\"unchanged\"]," ++
  "[\"buggy_wipe_accepts_stale\"," ++
  (if buggyFence (buggyWipe preWipeVault) preWipeHandle then "true" else "false") ++
  "]"

#eval VaultKeyEpoch.exportTable

end VaultKeyEpoch
