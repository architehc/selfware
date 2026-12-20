/-
  selfware vault migration and key-epoch crash-recovery — formal model.
  Core Lean 4 only (no Mathlib). Check with `lean VaultKeyEpochCrashRecoveryBounds.lean`.

  Models the crash-atomic state machine around
  `crates/selfware-mobile/src/migrations.rs` (`MigrationStatus`, migration
  journals, key-rotation journals, `MigrationEngine` recovery):

  * Migration phases mirror `MigrationStatus` snake_case wire names plus the
    pre-transaction `idle` state.
  * `recoverOutcome` decides what survives a crash in each phase: a committed
    manifest yields the new epoch; interrupted transactions with a valid backup
    yield the old epoch; interrupted transactions without a valid backup fail
    closed (never a partially swapped live vault).
  * `recoveredEpoch` advances the epoch only on commit and preserves it on
    interruption/rollback.
  * `writeAllowed` is the stale-handle fence (handle epoch must equal active
    epoch); rotation recovery keeps the previous key until the new epoch is
    committed.

  What is proved:
  * V1 an interrupted transaction with a valid backup recovers the old epoch;
  * V2 a committed manifest/phase recovers the new epoch even after a crash;
  * V3 backup-valid interrupted recovery is always decryptable;
  * V4 missing-backup interrupted recovery fails closed (never returns a live
    partial epoch);
  * V5 commit advances the epoch; interrupted recovery preserves it;
  * V6 a stale handle epoch is refused by the write fence;
  * V7 rotation staged/swapping recovery uses the old key while it is retained,
    and completed rotation uses the new key.

  `exportTable` emits phase-name rows, all 32 migration recovery combinations,
  rotation recovery rows, and epoch-fence rows;
  `formal/vault_key_epoch_crash_recovery_table.json` is that export.
-/

namespace VaultKeyEpochCrashRecovery

inductive Phase where
  | idle
  | preparing
  | backedUp
  | staged
  | swapping
  | committed
  | rolledBack
  | failed
  deriving DecidableEq, Repr

def Phase.name : Phase → String
  | .idle => "idle"
  | .preparing => "preparing"
  | .backedUp => "backed_up"
  | .staged => "staged"
  | .swapping => "swapping"
  | .committed => "committed"
  | .rolledBack => "rolled_back"
  | .failed => "failed"

def allPhases : List Phase :=
  [.idle, .preparing, .backedUp, .staged, .swapping, .committed, .rolledBack, .failed]

def migrationStatusPhases : List Phase :=
  [.preparing, .backedUp, .staged, .swapping, .committed, .rolledBack, .failed]

theorem migration_status_phase_count : migrationStatusPhases.length = 7 := by decide

inductive RecoveryOutcome where
  | oldEpoch
  | newEpoch
  | failedClosed
  deriving DecidableEq, Repr

def RecoveryOutcome.name : RecoveryOutcome → String
  | .oldEpoch => "old_epoch"
  | .newEpoch => "new_epoch"
  | .failedClosed => "failed_closed"

def RecoveryOutcome.decryptable : RecoveryOutcome → Bool
  | .oldEpoch => true
  | .newEpoch => true
  | .failedClosed => false

structure CrashContext where
  phase : Phase
  manifestCommitted : Bool
  backupValid : Bool
  stagedVerified : Bool
  deriving DecidableEq, Repr

/-- Crash recovery verdict for a migration/rotation transaction. -/
def recoverOutcome (c : CrashContext) : RecoveryOutcome :=
  if c.manifestCommitted || c.phase = .committed then .newEpoch
  else match c.phase with
    | .idle => .oldEpoch
    | .preparing | .backedUp | .staged | .swapping | .rolledBack | .failed =>
        if c.backupValid then .oldEpoch else .failedClosed
    | .committed => .newEpoch

theorem committed_manifest_recovers_new (c : CrashContext)
    (h : c.manifestCommitted = true) :
    recoverOutcome c = .newEpoch := by
  simp [recoverOutcome, h]

theorem committed_phase_recovers_new (c : CrashContext)
    (h : c.phase = .committed) :
    recoverOutcome c = .newEpoch := by
  simp [recoverOutcome, h]

theorem interrupted_with_backup_recovers_old (c : CrashContext)
    (hNotCommitted : c.manifestCommitted = false)
    (hPhaseNotCommitted : c.phase ≠ .committed)
    (hNotIdle : c.phase ≠ .idle)
    (hBackup : c.backupValid = true) :
    recoverOutcome c = .oldEpoch := by
  rcases c with ⟨phase, manifest, backup, staged⟩
  cases phase <;> simp_all [recoverOutcome]

theorem idle_recovers_old (c : CrashContext)
    (hNotCommitted : c.manifestCommitted = false)
    (hIdle : c.phase = .idle) :
    recoverOutcome c = .oldEpoch := by
  simp [recoverOutcome, hNotCommitted, hIdle]

theorem backup_valid_interrupted_is_decryptable (c : CrashContext)
    (hNotCommitted : c.manifestCommitted = false)
    (hPhaseNotCommitted : c.phase ≠ .committed)
    (hBackup : c.backupValid = true) :
    (recoverOutcome c).decryptable = true := by
  rcases c with ⟨phase, manifest, backup, staged⟩
  cases phase <;> simp_all [recoverOutcome, RecoveryOutcome.decryptable]

theorem missing_backup_interrupted_fails_closed (c : CrashContext)
    (hNotCommitted : c.manifestCommitted = false)
    (hPhaseNotCommitted : c.phase ≠ .committed)
    (hNotIdle : c.phase ≠ .idle)
    (hNoBackup : c.backupValid = false) :
    recoverOutcome c = .failedClosed := by
  rcases c with ⟨phase, manifest, backup, staged⟩
  cases phase <;> simp_all [recoverOutcome]

/-- Post-recovery active key epoch. Commit advances the epoch; interrupted recovery
    and rollback preserve the current epoch. -/
def recoveredEpoch (currentEpoch : Nat) (manifestCommitted : Bool) : Nat :=
  if manifestCommitted then currentEpoch + 1 else currentEpoch

theorem commit_advances_epoch (currentEpoch : Nat) :
    recoveredEpoch currentEpoch true = currentEpoch + 1 := rfl

theorem interrupted_preserves_epoch (currentEpoch : Nat) :
    recoveredEpoch currentEpoch false = currentEpoch := rfl

theorem committed_epoch_never_decreases (currentEpoch : Nat) :
    currentEpoch ≤ recoveredEpoch currentEpoch true := by
  simp [recoveredEpoch]

/-- A write from a stale key-epoch handle is refused. -/
def writeAllowed (activeEpoch handleEpoch : Nat) : Bool :=
  handleEpoch == activeEpoch

theorem stale_handle_write_rejected (activeEpoch handleEpoch : Nat)
    (h : handleEpoch ≠ activeEpoch) :
    writeAllowed activeEpoch handleEpoch = false := by
  simp [writeAllowed, h]

theorem current_handle_write_allowed (epoch : Nat) :
    writeAllowed epoch epoch = true := by
  simp [writeAllowed]

/-! ## Key-rotation recovery -/

inductive RotationPhase where
  | idle
  | staged
  | swapping
  | completed
  | rolledBack
  deriving DecidableEq, Repr

def RotationPhase.name : RotationPhase → String
  | .idle => "idle"
  | .staged => "staged"
  | .swapping => "swapping"
  | .completed => "completed"
  | .rolledBack => "rolled_back"

def allRotationPhases : List RotationPhase :=
  [.idle, .staged, .swapping, .completed, .rolledBack]

structure RotationContext where
  phase : RotationPhase
  previousEpoch : Nat
  newEpoch : Nat
  previousKeyRetained : Bool
  deriving DecidableEq, Repr

/-- Recover the key epoch after a rotation crash. `none` means fail closed because
    the interrupted swap lost its previous-key backup. -/
def rotationRecoveryEpoch (c : RotationContext) : Option Nat :=
  match c.phase with
  | .completed => some c.newEpoch
  | .staged | .swapping =>
      if c.previousKeyRetained then some c.previousEpoch else none
  | .idle | .rolledBack => some c.previousEpoch

def rotationOutcomeName (c : RotationContext) : String :=
  match rotationRecoveryEpoch c with
  | none => "failed_closed"
  | some e => if e = c.newEpoch then "new_epoch" else "old_epoch"

theorem rotation_completed_uses_new_key (c : RotationContext)
    (h : c.phase = .completed) :
    rotationRecoveryEpoch c = some c.newEpoch := by
  simp [rotationRecoveryEpoch, h]

theorem rotation_interrupted_retains_old_key (c : RotationContext)
    (hPhase : c.phase = .staged ∨ c.phase = .swapping)
    (hRetained : c.previousKeyRetained = true) :
    rotationRecoveryEpoch c = some c.previousEpoch := by
  rcases hPhase with h | h <;> simp [rotationRecoveryEpoch, h, hRetained]

theorem rotation_interrupted_without_backup_fails_closed (c : RotationContext)
    (hPhase : c.phase = .staged ∨ c.phase = .swapping)
    (hRetained : c.previousKeyRetained = false) :
    rotationRecoveryEpoch c = none := by
  rcases hPhase with h | h <;> simp [rotationRecoveryEpoch, h, hRetained]

theorem rotation_rolled_back_uses_old_key (c : RotationContext)
    (h : c.phase = .rolledBack) :
    rotationRecoveryEpoch c = some c.previousEpoch := by
  simp [rotationRecoveryEpoch, h]

/-! ## Exports -/

def boolName (b : Bool) : String := if b then "true" else "false"

def allBools : List Bool := [true, false]

def phaseRows : List String :=
  allPhases.map (fun p => s!"[\"phase\",\"{p.name}\",\"known\"]")

def recoverySpec (phase : Phase) (manifestCommitted backupValid : Bool) : String :=
  s!"phase={phase.name};manifest_committed={boolName manifestCommitted};backup_valid={boolName backupValid}"

def recoveryRow (phase : Phase) (manifestCommitted backupValid : Bool) : String :=
  let c : CrashContext := {
    phase := phase
    manifestCommitted := manifestCommitted
    backupValid := backupValid
    stagedVerified := true }
  s!"[\"recovery\",\"{recoverySpec phase manifestCommitted backupValid}\",\"{(recoverOutcome c).name}\"]"

def recoveryRows : List String :=
  allPhases.foldr (fun phase acc1 =>
    allBools.foldr (fun manifest acc2 =>
      allBools.foldr (fun backup acc3 =>
        recoveryRow phase manifest backup :: acc3) acc2) acc1) []

def rotationSpec (phase : RotationPhase) (retained : Bool) : String :=
  s!"phase={phase.name};previous_key_retained={boolName retained}"

def rotationRow (phase : RotationPhase) (retained : Bool) : String :=
  let c : RotationContext := {
    phase := phase
    previousEpoch := 1
    newEpoch := 2
    previousKeyRetained := retained }
  s!"[\"rotation\",\"{rotationSpec phase retained}\",\"{rotationOutcomeName c}\"]"

def rotationRows : List String :=
  allRotationPhases.foldr (fun phase acc1 =>
    allBools.foldr (fun retained acc2 =>
      rotationRow phase retained :: acc2) acc1) []

def fenceRow (active handle : Nat) : String :=
  s!"[\"fence\",\"active={active};handle={handle}\",\"{if writeAllowed active handle then "allow" else "deny"}\"]"

def fenceRows : List String :=
  [ fenceRow 1 1, fenceRow 1 0, fenceRow 2 1, fenceRow 2 2, fenceRow 3 2 ]

def exportTable : String :=
  let rows := phaseRows ++ recoveryRows ++ rotationRows ++ fenceRows
  "[" ++ ",".intercalate rows ++ "]"

end VaultKeyEpochCrashRecovery

#eval VaultKeyEpochCrashRecovery.exportTable
