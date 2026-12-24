package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.WorkspaceCommitEntry
import design.selfware.substrate.bridge.WorkspaceFileEntry
import design.selfware.substrate.bridge.WorkspaceInfo
import design.selfware.substrate.bridge.WorkspacePqChainVerificationModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Interactive Encrypted Virtual Workspace FS & Lightweight SCM sheet backed by Rust
 * `workspace_scm.rs` (`AES-256-GCM` per-workspace/path AAD, zero `git2`, `0 B` cloud egress).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun WorkspaceScmSheet(
    client: SelfwareSubstrateClient?,
    onVaultStateChanged: () -> Unit = {},
    onActiveWorkspaceChanged: ((String?) -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val scope = rememberCoroutineScope()

    var workspaces by remember { mutableStateOf<List<WorkspaceInfo>>(emptyList()) }
    var activeWorkspaceId by remember { mutableStateOf<String?>(null) }
    var files by remember { mutableStateOf<List<WorkspaceFileEntry>>(emptyList()) }
    var commits by remember { mutableStateOf<List<WorkspaceCommitEntry>>(emptyList()) }
    var pqChainVerification by remember { mutableStateOf<WorkspacePqChainVerificationModel?>(null) }
    var pqVerificationError by remember { mutableStateOf<String?>(null) }

    var newWorkspaceId by remember { mutableStateOf("") }
    var newWorkspaceDesc by remember { mutableStateOf("") }
    var filePath by remember { mutableStateOf("notes.md") }
    var fileContent by remember { mutableStateOf("") }
    var commitMessage by remember { mutableStateOf("") }
    var branchName by remember { mutableStateOf("") }

    var isBusy by remember { mutableStateOf(false) }
    var recoveryPending by remember { mutableStateOf(client?.isRollbackRecoveryPending == true) }
    var statusText by remember { mutableStateOf<String?>(null) }
    var errorText by remember { mutableStateOf<String?>(null) }

    suspend fun reloadWorkspaceState(activeClient: SelfwareSubstrateClient, targetWsId: String? = null) {
        val listRes = withContext(Dispatchers.IO) { activeClient.listWorkspaces() }
        val resolvedId = targetWsId
            ?: listRes.activeWorkspaceId
            ?: listRes.workspaces.firstOrNull { it.isActive }?.workspaceId
            ?: listRes.workspaces.firstOrNull()?.workspaceId
        val filesRes = if (resolvedId != null) {
            withContext(Dispatchers.IO) { runCatching { activeClient.listWorkspaceFiles(resolvedId) }.getOrNull() }
        } else {
            null
        }
        val logRes = if (resolvedId != null) {
            withContext(Dispatchers.IO) { runCatching { activeClient.workspaceLog(resolvedId) }.getOrNull() }
        } else {
            null
        }
        workspaces = listRes.workspaces
        activeWorkspaceId = resolvedId
        onActiveWorkspaceChanged?.invoke(resolvedId)
        files = filesRes?.files.orEmpty()
        commits = logRes?.commits.orEmpty()
        recoveryPending = activeClient.isRollbackRecoveryPending
        // Honest Rule 3: any reload/commit/switch/rollback invalidates prior PQ chain verification
        // until cryptographic ML-DSA-65 chain verification is explicitly run again.
        pqChainVerification = null
        pqVerificationError = null
        if (!listRes.ok && listRes.error != null) {
            errorText = listRes.error
        }
    }

    LaunchedEffect(client) {
        if (client != null) {
            runCatching { reloadWorkspaceState(client) }
                .onFailure { errorText = it.message }
        }
    }

    val activeWorkspace = workspaces.firstOrNull { it.workspaceId == activeWorkspaceId }

    Column(
        modifier = modifier
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(16.dp)
            .testTag("workspace_scm_sheet_content"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Header Badge Card
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "ENCRYPTED WORKSPACES & SCM",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(
                        label = "AES-256-GCM VAULT · 0 B CLOUD",
                        level = HonestStatusLevel.VERIFIED,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .testTag("workspace_vault_badge")
                    )
                }
                Text(
                    text = if (activeWorkspace != null) {
                        "Active: ${activeWorkspace.workspaceId} · branch ${activeWorkspace.activeBranch} · ${activeWorkspace.fileCount} files" +
                            if (activeWorkspace.dirty) " (dirty)" else " (clean)"
                    } else {
                        "Create or select an isolated AES-256-GCM workspace to store Micro-App files, branches, and commits."
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            }
        }

        if (isBusy) {
            LinearProgressIndicator(
                modifier = Modifier.fillMaxWidth(),
                color = SelfwareColors.Accent
            )
        }

        if (recoveryPending || client?.isRollbackRecoveryPending == true) {
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, HonestStatusLevel.BLOCKED.textColor()),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("workspace_rollback_recovery_banner")
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            text = "PENDING ROLLBACK RECOVERY",
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.Bold,
                            fontSize = 11.sp,
                            color = HonestStatusLevel.BLOCKED.textColor()
                        )
                        Text(
                            text = "Mutations are fenced until the interrupted rollback WAL finishes verified recovery.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                    Button(
                        onClick = {
                            val activeClient = client ?: return@Button
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val recRes = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.recoverPendingRollbacks() }
                                }
                                recRes.onSuccess { rec ->
                                    recoveryPending = rec.recoveryPending || activeClient.isRollbackRecoveryPending
                                    if (rec.ok && !rec.recoveryPending) {
                                        reloadWorkspaceState(activeClient, activeWorkspaceId)
                                        statusText = "Recovered ${rec.recoveredWorkspaces} rollback journal(s) (gen ${rec.opGeneration})."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = rec.error ?: "Rollback recovery remains pending (gen ${rec.opGeneration})."
                                    }
                                }.onFailure { err ->
                                    recoveryPending = activeClient.isRollbackRecoveryPending
                                    errorText = err.message
                                }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = SelfwareColors.Accent,
                            contentColor = contrastContentColor(SelfwareColors.Accent)
                        ),
                        modifier = Modifier.testTag("workspace_retry_rollback_recovery")
                    ) {
                        Text("Retry Recovery", fontSize = 11.sp)
                    }
                }
            }
        }

        errorText?.let { err ->
            Text(
                text = err,
                style = MaterialTheme.typography.bodySmall,
                color = HonestStatusLevel.BLOCKED.textColor(),
                modifier = Modifier.testTag("workspace_error_text")
            )
        }
        statusText?.let { msg ->
            Text(
                text = msg,
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = HonestStatusLevel.VERIFIED.textColor(),
                modifier = Modifier.testTag("workspace_status_text")
            )
        }

        // 1. Workspace Switcher & Creator
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = "1. WORKSPACES",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .testTag("workspace_selector_row"),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    if (workspaces.isEmpty()) {
                        Text(
                            text = "No workspaces created yet.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextMuted
                        )
                    } else {
                        workspaces.forEach { ws ->
                            FilterChip(
                                selected = ws.workspaceId == activeWorkspaceId,
                                onClick = {
                                    val activeClient = client ?: return@FilterChip
                                    errorText = null
                                    statusText = null
                                    isBusy = true
                                    scope.launch {
                                        val res = withContext(Dispatchers.IO) {
                                            runCatching { activeClient.switchWorkspace(ws.workspaceId) }
                                        }
                                        res.onSuccess { mut ->
                                            if (mut.ok) {
                                                reloadWorkspaceState(activeClient, ws.workspaceId)
                                                statusText = "Switched to workspace '${ws.workspaceId}'."
                                                onVaultStateChanged()
                                            } else {
                                                errorText = mut.error ?: "Workspace switch failed."
                                            }
                                        }.onFailure { errorText = it.message }
                                        isBusy = false
                                    }
                                },
                                label = {
                                    Text(
                                        text = "${ws.workspaceId} (${ws.activeBranch})",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp
                                    )
                                },
                                modifier = Modifier.testTag("workspace_chip_${ws.workspaceId}")
                            )
                        }
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = newWorkspaceId,
                        onValueChange = { newWorkspaceId = it },
                        label = { Text("New workspace ID") },
                        placeholder = { Text("clinical_notes") },
                        singleLine = true,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_create_id_input")
                    )
                    Button(
                        onClick = {
                            val activeClient = client ?: return@Button
                            val id = newWorkspaceId.trim()
                            if (id.isEmpty()) return@Button
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching {
                                        activeClient.createWorkspace(
                                            workspaceId = id,
                                            description = newWorkspaceDesc.trim().ifBlank { null }
                                        )
                                    }
                                }
                                res.onSuccess { mut ->
                                    if (mut.ok) {
                                        newWorkspaceId = ""
                                        newWorkspaceDesc = ""
                                        reloadWorkspaceState(activeClient, id)
                                        statusText = "Created encrypted workspace '$id'."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = mut.error ?: "Create workspace failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && newWorkspaceId.isNotBlank(),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = SelfwareColors.Accent,
                            contentColor = contrastContentColor(SelfwareColors.Accent)
                        ),
                        modifier = Modifier.testTag("workspace_create_button")
                    ) {
                        Text("Create")
                    }
                }
            }
        }

        // 2. Encrypted File Editor & File List
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = "2. ENCRYPTED FILES",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
                OutlinedTextField(
                    value = filePath,
                    onValueChange = { filePath = it },
                    label = { Text("Relative file path") },
                    singleLine = true,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("workspace_file_path_input")
                )
                OutlinedTextField(
                    value = fileContent,
                    onValueChange = { fileContent = it },
                    label = { Text("Encrypted file content (UTF-8)") },
                    minLines = 2,
                    maxLines = 5,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("workspace_file_content_input")
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Button(
                        onClick = {
                            val activeClient = client ?: return@Button
                            val wsId = activeWorkspaceId ?: return@Button
                            val rel = filePath.trim()
                            if (rel.isEmpty()) return@Button
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.writeWorkspaceFile(wsId, rel, fileContent) }
                                }
                                res.onSuccess { wr ->
                                    if (wr.ok) {
                                        reloadWorkspaceState(activeClient, wsId)
                                        statusText = "Encrypted & wrote '$rel' (${wr.file?.sizeBytes ?: 0} B)."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = wr.error ?: "Write failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && filePath.isNotBlank(),
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_write_file_button")
                    ) {
                        Text("Encrypt & Write File")
                    }
                    OutlinedButton(
                        onClick = {
                            val activeClient = client ?: return@OutlinedButton
                            val wsId = activeWorkspaceId ?: return@OutlinedButton
                            val rel = filePath.trim()
                            if (rel.isEmpty()) return@OutlinedButton
                            errorText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.readWorkspaceFile(wsId, rel) }
                                }
                                res.onSuccess { rd ->
                                    if (rd.ok) {
                                        fileContent = rd.contentUtf8
                                        statusText = "Decrypted '$rel' (${rd.sizeBytes} B)."
                                    } else {
                                        errorText = rd.error ?: "Read failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && filePath.isNotBlank(),
                        modifier = Modifier.testTag("workspace_read_file_button")
                    ) {
                        Text("Read")
                    }
                }

                if (files.isNotEmpty()) {
                    HorizontalDivider(color = SelfwareColors.Hairline)
                    files.forEach { f ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                .clickable {
                                    val activeClient = client ?: return@clickable
                                    val wsId = activeWorkspaceId ?: return@clickable
                                    filePath = f.relPath
                                    scope.launch {
                                        val rd = withContext(Dispatchers.IO) {
                                            runCatching { activeClient.readWorkspaceFile(wsId, f.relPath) }.getOrNull()
                                        }
                                        if (rd != null && rd.ok) {
                                            fileContent = rd.contentUtf8
                                            statusText = "Loaded '${f.relPath}'."
                                        }
                                    }
                                }
                                .padding(horizontal = 10.dp, vertical = 8.dp)
                                .testTag("workspace_file_row_${f.relPath}"),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                text = f.relPath,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "${f.sizeBytes} B · ${f.sha256.take(8)}",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = SelfwareColors.TextMuted
                            )
                        }
                    }
                }
            }
        }

        // 3. Lightweight SCM (Commits, Branches & Rollback)
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = "3. VAULT SCM (COMMITS, BRANCHES & ROLLBACK)",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = commitMessage,
                        onValueChange = { commitMessage = it },
                        label = { Text("Commit checkpoint message") },
                        singleLine = true,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_commit_message_input")
                    )
                    Button(
                        onClick = {
                            val activeClient = client ?: return@Button
                            val wsId = activeWorkspaceId ?: return@Button
                            val msg = commitMessage.trim()
                            if (msg.isEmpty()) return@Button
                            errorText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.commitWorkspace(wsId, msg) }
                                }
                                res.onSuccess { cm ->
                                    if (cm.ok) {
                                        commitMessage = ""
                                        reloadWorkspaceState(activeClient, wsId)
                                        statusText = "Committed ${cm.commitHash.take(7)} on '${cm.branch}'."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = cm.error ?: "Commit failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && commitMessage.isNotBlank(),
                        modifier = Modifier.testTag("workspace_commit_button")
                    ) {
                        Text("Commit")
                    }
                }

                // Branch Create & Switch
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = branchName,
                        onValueChange = { branchName = it },
                        label = { Text("Branch name") },
                        singleLine = true,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_branch_name_input")
                    )
                    OutlinedButton(
                        onClick = {
                            val activeClient = client ?: return@OutlinedButton
                            val wsId = activeWorkspaceId ?: return@OutlinedButton
                            val br = branchName.trim()
                            if (br.isEmpty()) return@OutlinedButton
                            errorText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.createWorkspaceBranch(wsId, br) }
                                }
                                res.onSuccess { bRes ->
                                    if (bRes.ok) {
                                        branchName = ""
                                        reloadWorkspaceState(activeClient, wsId)
                                        statusText = "Created branch '${bRes.branch}'."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = bRes.error ?: "Branch create failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && branchName.isNotBlank(),
                        modifier = Modifier.testTag("workspace_branch_create_button")
                    ) {
                        Text("Branch")
                    }
                }

                if (activeWorkspace != null && activeWorkspace.branches.isNotEmpty()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        activeWorkspace.branches.forEach { br ->
                            FilterChip(
                                selected = br == activeWorkspace.activeBranch,
                                onClick = {
                                    val activeClient = client ?: return@FilterChip
                                    val wsId = activeWorkspaceId ?: return@FilterChip
                                    if (br == activeWorkspace.activeBranch) return@FilterChip
                                    errorText = null
                                    isBusy = true
                                    scope.launch {
                                        val res = withContext(Dispatchers.IO) {
                                            runCatching { activeClient.switchWorkspaceBranch(wsId, br) }
                                        }
                                        res.onSuccess { bRes ->
                                            if (bRes.ok) {
                                                reloadWorkspaceState(activeClient, wsId)
                                                statusText = "Switched branch to '${bRes.branch}'."
                                                onVaultStateChanged()
                                            } else {
                                                errorText = bRes.error ?: "Branch switch failed."
                                            }
                                        }.onFailure { errorText = it.message }
                                        isBusy = false
                                    }
                                },
                                label = {
                                    Text(
                                        text = "branch:$br",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp
                                    )
                                },
                                modifier = Modifier.testTag("workspace_branch_switch_$br")
                            )
                        }
                    }
                }

                // Post-Quantum ML-DSA-65 Commit Chain Verification Header
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    OutlinedButton(
                        onClick = {
                            val activeClient = client ?: return@OutlinedButton
                            val wsId = activeWorkspaceId ?: return@OutlinedButton
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.verifyWorkspacePqChain(wsId) }
                                }
                                res.onSuccess { report ->
                                    pqChainVerification = report
                                    if (report.valid) {
                                        pqVerificationError = null
                                        statusText = "Verified PQ commit chain (${report.pqSignedCommits}/${report.commitsChecked} ML-DSA-65 commits, ${report.cloudEgressBytes} B cloud)."
                                    } else {
                                        val err = report.error ?: "PQ commit chain verification failed."
                                        pqVerificationError = err
                                        errorText = err
                                    }
                                }.onFailure { err ->
                                    pqChainVerification = null
                                    val msg = err.message ?: "PQ chain verification failed."
                                    pqVerificationError = msg
                                    errorText = msg
                                }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && commits.isNotEmpty(),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("workspace_verify_pq_chain_button")
                    ) {
                        Text("Verify PQ Chain", fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                    }

                    val chainReport = pqChainVerification
                    val chainErr = pqVerificationError
                    if (chainErr != null || chainReport?.valid == false) {
                        HonestStatusBadge(
                            label = "CHAIN TAMPER DETECTED",
                            level = HonestStatusLevel.BLOCKED,
                            modifier = Modifier
                                .align(Alignment.CenterVertically)
                                .testTag("workspace_pq_chain_status_badge")
                        )
                    } else if (chainReport?.valid == true) {
                        HonestStatusBadge(
                            label = "VERIFIED (${chainReport.pqSignedCommits}/${chainReport.commitsChecked} ML-DSA-65)",
                            level = HonestStatusLevel.VERIFIED,
                            modifier = Modifier
                                .align(Alignment.CenterVertically)
                                .testTag("workspace_pq_chain_status_badge")
                        )
                    }
                }

                // Commit Log + Honest ML-DSA-65 Attestation Badges + 1-Tap Rollback
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("workspace_commit_log_list"),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    if (commits.isEmpty()) {
                        Text(
                            text = "No commits yet on active branch.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextMuted
                        )
                    } else {
                        commits.forEach { cm ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                    .padding(10.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(
                                        text = "${cm.shortHash} · ${cm.message}",
                                        style = MaterialTheme.typography.bodySmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = SelfwareColors.TextPrimary
                                    )
                                    Text(
                                        text = "${cm.branch} · ${cm.fileCount} files" +
                                            (cm.pqSignerFingerprintHex?.take(8)?.let { " · fp:$it" }.orEmpty()),
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        color = SelfwareColors.TextMuted
                                    )
                                    WorkspaceCommitPqBadge(
                                        shortHash = cm.shortHash,
                                        pqSigned = cm.pqSigned,
                                        chainVerification = pqChainVerification,
                                        verificationError = pqVerificationError
                                    )
                                }
                                OutlinedButton(
                                    onClick = {
                                        val activeClient = client ?: return@OutlinedButton
                                        val wsId = activeWorkspaceId ?: return@OutlinedButton
                                        errorText = null
                                        isBusy = true
                                        scope.launch {
                                            val res = withContext(Dispatchers.IO) {
                                                runCatching { activeClient.rollbackWorkspace(wsId, cm.commitId) }
                                            }
                                            res.onSuccess { rb ->
                                                recoveryPending = rb.recoveryPending || activeClient.isRollbackRecoveryPending
                                                if (rb.ok && !rb.recoveryPending) {
                                                    reloadWorkspaceState(activeClient, wsId)
                                                    statusText = "Rolled back to ${rb.headCommit?.take(7) ?: cm.shortHash}."
                                                    onVaultStateChanged()
                                                } else {
                                                    errorText = rb.error ?: "Rollback failed."
                                                }
                                            }.onFailure { err ->
                                                recoveryPending = activeClient.isRollbackRecoveryPending
                                                errorText = err.message
                                            }
                                            isBusy = false
                                        }
                                    },
                                    enabled = !isBusy,
                                    modifier = Modifier.testTag("workspace_rollback_${cm.shortHash}")
                                ) {
                                    Text("Rollback", fontSize = 11.sp)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
