import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Observable ViewModel driving encrypted virtual workspace FS & lightweight vault SCM
/// operations (`sw_mobile_workspace_*`) with `0 B` cloud egress.
@MainActor
public final class WorkspaceScmViewModel: ObservableObject {
    @Published public var workspaces: [WorkspaceSummary] = []
    @Published public var activeWorkspaceId: String?
    @Published public var selectedWorkspaceId: String = "default"
    @Published public var files: [WorkspaceFileEntry] = []
    @Published public var commits: [WorkspaceCommitEntry] = []

    @Published public var newWorkspaceId: String = ""
    @Published public var newWorkspaceDescription: String = ""
    @Published public var newBranchName: String = ""
    @Published public var filePathInput: String = "notes.md"
    @Published public var fileContentInput: String = ""
    @Published public var commitMessageInput: String = "checkpoint"

    @Published public var statusBanner: String?
    @Published public var errorMessage: String?
    @Published public var cloudEgressBytes: UInt64 = 0
    @Published public var pqChainVerification: WorkspacePqChainVerificationModel? = nil
    @Published public var pqVerificationError: String? = nil
    @Published public var isVerifyingPqChain: Bool = false
    @Published public var cachedMicroApps: [MicroAppBundle] = []
    @Published public var lastObservedOpGeneration: UInt64 = 1
    @Published public var preservedDraftPath: String? = nil
    @Published public var preservedDraftContent: String? = nil
    @Published public var hasUnsavedDraft: Bool = false
    @Published public var recoveryGuidance: SubstrateRecoveryGuidance? = nil
    @Published public var lastAttemptedRollbackTarget: String? = nil

    public var onMicroAppsRefreshed: (([MicroAppBundle]) -> Void)?
    private let client: SelfwareCoreClient?

    /// Snapshots any unsaved editor draft so failed writes, rollbacks, or recovery retries never discard user input (`P1-5`).
    public func captureUnsavedDraftSnapshot() {
        let trimmedPath = filePathInput.trimmingCharacters(in: .whitespacesAndNewlines)
        if !fileContentInput.isEmpty || !trimmedPath.isEmpty {
            preservedDraftPath = filePathInput
            preservedDraftContent = fileContentInput
            hasUnsavedDraft = !fileContentInput.isEmpty
        }
    }

    /// Restores the last preserved editor draft back into the active editor fields.
    public func restorePreservedDraft() {
        if let savedPath = preservedDraftPath {
            filePathInput = savedPath
        }
        if let savedContent = preservedDraftContent {
            fileContentInput = savedContent
            hasUnsavedDraft = !savedContent.isEmpty
        }
    }

    public init(
        client: SelfwareCoreClient?,
        onMicroAppsRefreshed: (([MicroAppBundle]) -> Void)? = nil
    ) {
        self.client = client
        self.onMicroAppsRefreshed = onMicroAppsRefreshed
        self.lastObservedOpGeneration = client?.currentOpGeneration ?? 1
    }

    public var currentWorkspace: WorkspaceSummary? {
        workspaces.first(where: { $0.workspaceId == selectedWorkspaceId })
            ?? workspaces.first(where: { $0.isActive })
            ?? workspaces.first
    }

    public func refreshAll() {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let list = try client.listWorkspaces()
            workspaces = list.workspaces
            activeWorkspaceId = list.activeWorkspaceId
            cloudEgressBytes = max(cloudEgressBytes, list.cloudEgressBytes)

            if let active = list.activeWorkspaceId,
               workspaces.contains(where: { $0.workspaceId == active })
            {
                selectedWorkspaceId = active
            } else if let first = workspaces.first {
                selectedWorkspaceId = first.workspaceId
            }

            if let target = currentWorkspace?.workspaceId {
                try refreshFilesAndLog(workspaceId: target, client: client)
            } else {
                files = []
                commits = []
            }
            refreshMicroAppCacheFromClient(client)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func createWorkspace() {
        let trimmed = newWorkspaceId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            errorMessage = "Enter a workspace identifier first."
            return
        }
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let desc = newWorkspaceDescription.trimmingCharacters(in: .whitespacesAndNewlines)
            let res = try client.createWorkspace(id: trimmed, description: desc.isEmpty ? nil : desc)
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            newWorkspaceId = ""
            newWorkspaceDescription = ""
            selectedWorkspaceId = res.workspace.workspaceId
            statusBanner = "Created encrypted workspace '\(res.workspace.workspaceId)'."
            refreshAll()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func switchWorkspace(_ workspaceId: String) {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let res = try client.switchWorkspace(id: workspaceId)
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            selectedWorkspaceId = res.workspace.workspaceId
            statusBanner = "Switched active workspace to '\(res.workspace.workspaceId)'."
            refreshAll()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func writeFile() {
        captureUnsavedDraftSnapshot()
        let path = filePathInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !path.isEmpty else {
            errorMessage = "Enter a relative file path inside the workspace."
            return
        }
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        let draftPathBefore = filePathInput
        let draftContentBefore = fileContentInput
        errorMessage = nil
        do {
            let wsId = try ensureSelectedWorkspaceExists(client: client)
            let res = try client.writeWorkspaceFile(
                workspaceId: wsId,
                relPath: path,
                contentUtf8: fileContentInput
            )
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            lastObservedOpGeneration = client.currentOpGeneration
            hasUnsavedDraft = false
            preservedDraftPath = nil
            preservedDraftContent = nil
            recoveryGuidance = nil
            statusBanner = "Encrypted '\(res.file.relPath)' (\(res.file.sizeBytes) B, sha256 \(res.file.sha256.prefix(12))...)."
            refreshAll()
        } catch {
            // Strictly preserve unsaved editor draft on any failure (e.g., pending rollback recovery fence).
            filePathInput = draftPathBefore
            fileContentInput = draftContentBefore
            preservedDraftPath = draftPathBefore
            preservedDraftContent = draftContentBefore
            hasUnsavedDraft = !draftContentBefore.isEmpty
            lastObservedOpGeneration = client.currentOpGeneration
            errorMessage = error.localizedDescription
            recoveryGuidance = SubstrateRecoveryGuidance(
                whatHappened: "Unable to save '\(path)': \(error.localizedDescription). Your unsaved draft remains intact in the editor.",
                protectedStateChanged: client.isRollbackRecoveryPending,
                availableActions: client.isRollbackRecoveryPending
                    ? [.restorePrevious, .retry, .inspectDiagnostics]
                    : [.retry, .inspectDiagnostics],
                draftsPreserved: true,
                diagnosticsSummary: "op=writeWorkspaceFile workspace=\(selectedWorkspaceId) recovery_pending=\(client.isRollbackRecoveryPending) opGen=\(client.currentOpGeneration) error=\(error.localizedDescription)",
                opGeneration: client.currentOpGeneration,
                severityBadgeLabel: client.isRollbackRecoveryPending ? "ROLLBACK RECOVERY PENDING" : "WRITE BLOCKED",
                severityIconName: client.isRollbackRecoveryPending ? "arrow.uturn.backward.circle.fill" : "exclamationmark.shield.fill"
            )
        }
    }

    public func readFile(relPath: String) {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let res = try client.readWorkspaceFile(workspaceId: selectedWorkspaceId, relPath: relPath)
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            filePathInput = res.relPath
            fileContentInput = res.contentUtf8
            statusBanner = "Decrypted '\(res.relPath)' (\(res.sizeBytes) B, 0 B cloud)."
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func commitChanges() {
        let msg = commitMessageInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !msg.isEmpty else {
            errorMessage = "Enter a commit checkpoint message."
            return
        }
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let wsId = try ensureSelectedWorkspaceExists(client: client)
            let res = try client.commitWorkspace(workspaceId: wsId, message: msg)
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            statusBanner = "Committed \(res.commitHash.prefix(10)) on '\(res.branch)' (\(res.fileCount) file(s))."
            refreshAll()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func createBranch() {
        let branch = newBranchName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !branch.isEmpty else {
            errorMessage = "Enter a branch name."
            return
        }
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let wsId = try ensureSelectedWorkspaceExists(client: client)
            let res = try client.createWorkspaceBranch(workspaceId: wsId, branchName: branch)
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            newBranchName = ""
            statusBanner = "Created branch '\(branch)' in '\(wsId)'."
            refreshAll()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func switchBranch(_ branchName: String) {
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let res = try client.switchWorkspaceBranch(workspaceId: selectedWorkspaceId, branchName: branchName)
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            statusBanner = "Switched to branch '\(res.branch)' (\(res.fileCount) file(s))."
            refreshAll()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func rollback(to targetCommitOrBranch: String) {
        captureUnsavedDraftSnapshot()
        let draftPathBefore = filePathInput
        let draftContentBefore = fileContentInput
        lastAttemptedRollbackTarget = targetCommitOrBranch
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let res = try client.rollbackWorkspace(
                workspaceId: selectedWorkspaceId,
                targetCommitOrBranch: targetCommitOrBranch
            )
            if let opGen = res.opGeneration, opGen > 0 {
                client.observeOpGeneration(opGen)
            }
            lastObservedOpGeneration = client.currentOpGeneration
            cloudEgressBytes = max(cloudEgressBytes, res.cloudEgressBytes)
            // Keep unsaved editor draft intact across rollback so user edits are never silently wiped.
            filePathInput = draftPathBefore
            fileContentInput = draftContentBefore
            if !draftContentBefore.isEmpty {
                preservedDraftPath = draftPathBefore
                preservedDraftContent = draftContentBefore
                hasUnsavedDraft = true
            }
            recoveryGuidance = nil
            statusBanner = "Rolled back '\(res.workspaceId)' to \(targetCommitOrBranch.prefix(12)) (\(res.fileCount) file(s), opGen \(client.currentOpGeneration))."
            refreshAll()
        } catch {
            filePathInput = draftPathBefore
            fileContentInput = draftContentBefore
            preservedDraftPath = draftPathBefore
            preservedDraftContent = draftContentBefore
            hasUnsavedDraft = !draftContentBefore.isEmpty
            lastObservedOpGeneration = client.currentOpGeneration
            errorMessage = error.localizedDescription
            recoveryGuidance = SubstrateRecoveryGuidance(
                whatHappened: "Workspace rollback to '\(targetCommitOrBranch.prefix(12))' did not complete cleanly. Your unsaved editor draft was preserved; run Restore Previous to reconcile the pre-rollback journal.",
                protectedStateChanged: client.isRollbackRecoveryPending,
                availableActions: [.restorePrevious, .retry, .inspectDiagnostics],
                draftsPreserved: true,
                diagnosticsSummary: "op=rollbackWorkspace target=\(targetCommitOrBranch) workspace=\(selectedWorkspaceId) recovery_pending=\(client.isRollbackRecoveryPending) opGen=\(client.currentOpGeneration) error=\(error.localizedDescription)",
                opGeneration: client.currentOpGeneration,
                severityBadgeLabel: "ROLLBACK RECOVERY REQUIRED",
                severityIconName: "arrow.uturn.backward.circle.fill"
            )
        }
    }

    /// Reconciles any pending pre-rollback WAL (`sw_mobile_workspace_recover_pending_rollbacks`)
    /// while strictly preserving unsaved editor drafts across success or failure (`P1-5`).
    public func recoverPendingRollback() {
        let draftPathBefore = filePathInput
        let draftContentBefore = fileContentInput
        guard let client else {
            errorMessage = "Native Rust substrate client unavailable."
            return
        }
        errorMessage = nil
        do {
            let recovered = try client.recoverPendingRollbacks()
            lastObservedOpGeneration = client.currentOpGeneration
            filePathInput = draftPathBefore
            fileContentInput = draftContentBefore
            if !draftContentBefore.isEmpty {
                preservedDraftPath = draftPathBefore
                preservedDraftContent = draftContentBefore
                hasUnsavedDraft = true
            }
            if recovered.recoveryPending {
                recoveryGuidance = SubstrateRecoveryGuidance(
                    whatHappened: "Pre-rollback recovery journal is still pending reconciliation. Unsaved drafts remain preserved.",
                    protectedStateChanged: true,
                    availableActions: [.restorePrevious, .retry, .inspectDiagnostics],
                    draftsPreserved: true,
                    diagnosticsSummary: "op=recoverPendingRollbacks pending=true opGen=\(client.currentOpGeneration)",
                    opGeneration: client.currentOpGeneration,
                    severityBadgeLabel: "RECOVERY STILL PENDING",
                    severityIconName: "exclamationmark.shield.fill"
                )
            } else {
                recoveryGuidance = nil
                statusBanner = "Recovered workspace rollback journal cleanly (opGen \(client.currentOpGeneration)); unsaved drafts preserved."
                refreshAll()
            }
        } catch {
            filePathInput = draftPathBefore
            fileContentInput = draftContentBefore
            preservedDraftPath = draftPathBefore
            preservedDraftContent = draftContentBefore
            hasUnsavedDraft = !draftContentBefore.isEmpty
            lastObservedOpGeneration = client.currentOpGeneration
            errorMessage = error.localizedDescription
            recoveryGuidance = SubstrateRecoveryGuidance(
                whatHappened: "Unable to complete rollback journal recovery yet: \(error.localizedDescription). Unsaved editor drafts remain preserved.",
                protectedStateChanged: client.isRollbackRecoveryPending,
                availableActions: [.restorePrevious, .retry, .inspectDiagnostics],
                draftsPreserved: true,
                diagnosticsSummary: "op=recoverPendingRollbacks recovery_pending=\(client.isRollbackRecoveryPending) opGen=\(client.currentOpGeneration) error=\(error.localizedDescription)",
                opGeneration: client.currentOpGeneration,
                severityBadgeLabel: "RECOVERY FAILED",
                severityIconName: "exclamationmark.shield.fill"
            )
        }
    }

    /// Idempotent retry handler from the recovery card preserving unsaved editor drafts (`P1-5`).
    public func retryLastWorkspaceOperation() {
        let draftPathBefore = filePathInput
        let draftContentBefore = fileContentInput
        if client?.isRollbackRecoveryPending == true {
            recoverPendingRollback()
        } else if let target = lastAttemptedRollbackTarget {
            rollback(to: target)
        } else {
            refreshAll()
            filePathInput = draftPathBefore
            fileContentInput = draftContentBefore
        }
    }

    /// Cryptographically verifies the active workspace's SHA-256 + NIST FIPS 204 `ML-DSA-65`
    /// commit chain (`sw_mobile_workspace_verify_pq_chain_json`, `0 B` cloud egress).
    public func verifyPqChain() {
        guard let client else {
            pqChainVerification = nil
            pqVerificationError = "Native Rust substrate client unavailable."
            errorMessage = pqVerificationError
            return
        }
        let wsId = currentWorkspace?.workspaceId ?? selectedWorkspaceId
        isVerifyingPqChain = true
        errorMessage = nil
        pqVerificationError = nil
        do {
            let verification = try client.verifyWorkspacePqChain(workspaceId: wsId)
            cloudEgressBytes = max(cloudEgressBytes, verification.cloudEgressBytes)
            pqChainVerification = verification
            if verification.valid {
                pqVerificationError = nil
                statusBanner = "Verified \(verification.pqSignedCommits)/\(verification.commitsChecked) ML-DSA-65 signed commit(s) on '\(verification.branch)' (0 B cloud)."
            } else {
                let err = verification.error ?? "Post-quantum commit chain verification failed."
                pqVerificationError = err
                errorMessage = err
            }
        } catch {
            pqChainVerification = nil
            pqVerificationError = error.localizedDescription
            errorMessage = error.localizedDescription
        }
        isVerifyingPqChain = false
    }

    private func ensureSelectedWorkspaceExists(client: SelfwareCoreClient) throws -> String {
        if workspaces.contains(where: { $0.workspaceId == selectedWorkspaceId }) {
            return selectedWorkspaceId
        }
        let target = selectedWorkspaceId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "default"
            : selectedWorkspaceId
        let created = try client.createWorkspace(id: target, description: "Default sovereign workspace")
        selectedWorkspaceId = created.workspace.workspaceId
        return selectedWorkspaceId
    }

    private func refreshFilesAndLog(workspaceId: String, client: SelfwareCoreClient) throws {
        // Reset cryptographic verification state whenever reloading commits (AGENTS.md Rule 3:
        // never display green ML-DSA-65 VERIFIED until the current commit chain is freshly checked).
        pqChainVerification = nil
        pqVerificationError = nil

        let fileList = try client.listWorkspaceFiles(workspaceId: workspaceId)
        files = fileList.files
        cloudEgressBytes = max(cloudEgressBytes, fileList.cloudEgressBytes)

        let logRes = try client.workspaceLog(workspaceId: workspaceId)
        commits = logRes.commits
        cloudEgressBytes = max(cloudEgressBytes, logRes.cloudEgressBytes)
    }

    private func refreshMicroAppCacheFromClient(_ client: SelfwareCoreClient) {
        lastObservedOpGeneration = client.currentOpGeneration
        let refreshedApps = (try? client.listMicroApps()) ?? []
        cachedMicroApps = refreshedApps
        onMicroAppsRefreshed?(refreshedApps)
    }
}

/// Encrypted Virtual Workspace Filesystem & Lightweight Vault SCM sheet view (zero NavigationStack/TabView).
public struct WorkspaceScmView: View {
    @StateObject private var viewModel: WorkspaceScmViewModel
    public let onClose: (() -> Void)?

    public init(
        client: SelfwareCoreClient?,
        onMicroAppsRefreshed: (([MicroAppBundle]) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self._viewModel = StateObject(
            wrappedValue: WorkspaceScmViewModel(
                client: client,
                onMicroAppsRefreshed: onMicroAppsRefreshed
            )
        )
        self.onClose = onClose
    }

    public var body: some View {
        VStack(spacing: 0) {
            headerBar
            Divider().background(SelfwarePalette.hairline)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let guidance = viewModel.recoveryGuidance {
                        SubstrateRecoveryGuidanceCard(
                            guidance: guidance,
                            onAction: { action in
                                switch action {
                                case .restorePrevious, .resume:
                                    viewModel.recoverPendingRollback()
                                case .retry:
                                    viewModel.retryLastWorkspaceOperation()
                                case .inspectDiagnostics, .resetAfterConfirmation:
                                    break
                                }
                            }
                        )
                    }

                    workspaceSelectorCard
                    branchAndCommitCard
                    fileExplorerAndEditorCard
                    commitHistoryCard

                    if let status = viewModel.statusBanner {
                        bannerText(status, isError: false)
                    }
                    if let error = viewModel.errorMessage {
                        bannerText(error, isError: true)
                    }
                }
                .padding(16)
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .onAppear {
            viewModel.refreshAll()
        }
    }

    private var headerBar: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Encrypted Workspace & Vault SCM")
                    .font(.headline.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .lineLimit(2)
                Text("AES-256-GCM Virtual FS · Pure-Rust Checkpoints")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            Spacer()
            HonestStatusBadge("\(viewModel.cloudEgressBytes) B CLOUD", level: .verified)
            Button {
                viewModel.refreshAll()
            } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.caption.weight(.semibold))
            }
            .buttonStyle(.bordered)
            .tint(SelfwarePalette.chromeAccentInk)
            .accessibilityLabel("Refresh Workspace SCM")

            if let onClose {
                Button("Done", action: onClose)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .accessibilityLabel("Close Workspace SCM")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(SelfwarePalette.panel)
    }

    private var workspaceSelectorCard: some View {
        cardContainer {
            HStack {
                Text("ISOLATED VAULT WORKSPACES")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge("\(viewModel.workspaces.count) WORKSPACE(S)", level: .info)
            }

            if !viewModel.workspaces.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(viewModel.workspaces) { ws in
                            let selected = (ws.workspaceId == viewModel.selectedWorkspaceId)
                            Button {
                                viewModel.switchWorkspace(ws.workspaceId)
                            } label: {
                                HStack(spacing: 5) {
                                    Text(ws.workspaceId)
                                        .font(.caption.monospaced().weight(selected ? .bold : .medium))
                                    Text("(\(ws.activeBranch))")
                                        .font(.caption2.monospaced())
                                }
                                .foregroundStyle(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textSecondary)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 6)
                                .background(selected ? SelfwarePalette.chromeAccent.opacity(0.16) : SelfwarePalette.panelAlt)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 8)
                                        .strokeBorder(
                                            selected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                                            lineWidth: selected ? 1.25 : 1
                                        )
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 8))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            HStack(spacing: 8) {
                TextField("new_workspace_id", text: $viewModel.newWorkspaceId)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption.monospaced())
                    .accessibilityLabel("New workspace identifier")
                Button("Create") {
                    viewModel.createWorkspace()
                }
                .font(.caption.weight(.semibold))
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.chromeAccentInk)
            }
        }
    }

    private var branchAndCommitCard: some View {
        cardContainer {
            HStack {
                Text("BRANCHES & CHECKPOINT COMMIT")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                if let ws = viewModel.currentWorkspace {
                    HonestStatusBadge(ws.dirty ? "DIRTY" : "CLEAN", level: ws.dirty ? .partial : .verified)
                }
            }

            if let ws = viewModel.currentWorkspace {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(ws.branches, id: \.self) { branch in
                            let active = (branch == ws.activeBranch)
                            Button {
                                viewModel.switchBranch(branch)
                            } label: {
                                Text(branch)
                                    .font(.caption.monospaced().weight(active ? .bold : .regular))
                                    .foregroundStyle(active ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.textSecondary)
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 5)
                                    .background(active ? SelfwarePalette.statusVerified.opacity(0.14) : SelfwarePalette.panelAlt)
                                    .clipShape(RoundedRectangle(cornerRadius: 8))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            HStack(spacing: 8) {
                TextField("new-branch-name", text: $viewModel.newBranchName)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption.monospaced())
                Button("Branch") {
                    viewModel.createBranch()
                }
                .font(.caption.weight(.semibold))
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.chromeAccentInk)
            }

            HStack(spacing: 8) {
                TextField("Commit checkpoint message", text: $viewModel.commitMessageInput)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption)
                Button("Commit") {
                    viewModel.commitChanges()
                }
                .font(.caption.weight(.semibold))
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.chromeAccentInk)
            }
        }
    }

    private var fileExplorerAndEditorCard: some View {
        cardContainer {
            HStack {
                Text("ENCRYPTED WORKSPACE FILES (\(viewModel.files.count))")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                if viewModel.hasUnsavedDraft {
                    Label("DRAFT PRESERVED", systemImage: "doc.text.fill")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .accessibilityIdentifier("workspace_draft_preserved_badge")
                        .accessibilityLabel("Unsaved draft preserved in editor")
                }
                HonestStatusBadge("AES-256-GCM", level: .verified)
            }

            if viewModel.files.isEmpty {
                Text("No files in this workspace yet. Write an encrypted file below.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            } else {
                ForEach(viewModel.files) { entry in
                    Button {
                        viewModel.readFile(relPath: entry.relPath)
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(entry.relPath)
                                    .font(.caption.monospaced().weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text("sha256: \(entry.sha256.prefix(16))... · \(entry.sizeBytes) B")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                            Spacer()
                            Text("Read")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        }
                        .padding(8)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.plain)
                }
            }

            TextField("Relative path (e.g. lab_notes/visit.md)", text: $viewModel.filePathInput)
                .textFieldStyle(.roundedBorder)
                .font(.caption.monospaced())

            TextEditor(text: $viewModel.fileContentInput)
                .font(.caption.monospaced())
                .frame(minHeight: 84)
                .padding(6)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 8))

            Button("Encrypt & Write File") {
                viewModel.writeFile()
            }
            .font(.caption.weight(.semibold))
            .frame(maxWidth: .infinity)
            .buttonStyle(.borderedProminent)
            .tint(SelfwarePalette.chromeAccentInk)
        }
    }

    private var commitHistoryCard: some View {
        cardContainer {
            HStack(spacing: 8) {
                Text("VAULT SCM COMMIT LOG & ROLLBACK")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer(minLength: 4)
                HonestStatusBadge("\(viewModel.commits.count) COMMIT(S)", level: .info)
            }

            Text("Checkpoint rollback restores workspace meta.enc and linked Micro-App bundle.enc/data.enc under an advisory vault flock and pre-rollback WAL recovery journal (separate encrypted files, not a single multi-file kernel rename).")
                .font(.caption2)
                .foregroundStyle(SelfwarePalette.textMuted)
                .accessibilityIdentifier("workspace_rollback_honesty_note")

            HStack(spacing: 8) {
                Button {
                    viewModel.verifyPqChain()
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "checkmark.shield.fill")
                            .font(.caption.weight(.semibold))
                        Text(viewModel.isVerifyingPqChain ? "Verifying ML-DSA-65..." : "Verify PQ Chain")
                            .font(.caption.weight(.semibold))
                    }
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(SelfwarePalette.chromeAccent.opacity(0.12))
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(viewModel.commits.isEmpty || viewModel.isVerifyingPqChain)
                .accessibilityIdentifier("workspace_verify_pq_chain_btn")
                .accessibilityLabel("Verify ML-DSA-65 post-quantum commit chain")

                Spacer(minLength: 4)

                if viewModel.pqVerificationError != nil || viewModel.pqChainVerification?.valid == false {
                    HonestStatusBadge("CHAIN TAMPER DETECTED", level: .blocked)
                        .accessibilityIdentifier("workspace_pq_chain_summary_badge")
                } else if let verified = viewModel.pqChainVerification, verified.valid {
                    HonestStatusBadge(
                        "VERIFIED (\(verified.pqSignedCommits)/\(verified.commitsChecked) ML-DSA-65)",
                        level: .verified
                    )
                    .accessibilityIdentifier("workspace_pq_chain_summary_badge")
                } else {
                    HonestStatusBadge("UNVERIFIED", level: .partial)
                        .accessibilityIdentifier("workspace_pq_chain_summary_badge")
                }
            }

            if viewModel.commits.isEmpty {
                Text("No commits recorded on this branch yet.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            } else {
                ForEach(viewModel.commits) { commit in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(alignment: .center, spacing: 8) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("\(commit.commitId.prefix(10)) · \(commit.message)")
                                    .font(.caption.monospaced().weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text("branch=\(commit.branch) · files=\(commit.fileCount)")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                            Spacer()
                            Button("Rollback") {
                                viewModel.rollback(to: commit.commitId)
                            }
                            .font(.caption2.weight(.semibold))
                            .buttonStyle(.bordered)
                            .tint(SelfwarePalette.statusPartialInk)
                        }

                        HStack(spacing: 6) {
                            WorkspaceCommitPqBadgeView(
                                commitIdPrefix: String(commit.commitId.prefix(8)),
                                pqSigned: commit.pqSigned,
                                verification: viewModel.pqChainVerification,
                                verificationError: viewModel.pqVerificationError
                            )
                            if let fp = commit.pqSignerFingerprintHex, !fp.isEmpty {
                                Text("fp:\(fp.prefix(10))")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                        }
                    }
                    .padding(8)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                }
            }
        }
    }

    private func cardContainer<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            content()
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private func bannerText(_ text: String, isError: Bool) -> some View {
        Text(text)
            .font(.caption.monospaced())
            .foregroundStyle(isError ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusVerifiedInk)
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background((isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.10))
            .clipShape(RoundedRectangle(cornerRadius: 8))
    }
}
