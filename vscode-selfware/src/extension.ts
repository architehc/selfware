import * as vscode from 'vscode';
import * as fs from 'fs';
import * as path from 'path';
import {
    ContextManager,
    parseAndValidateCodeGraph,
    type ActionType,
    type CodeGraph,
} from './contextManager';
import { buildCsp, makeNonce, serializeForHtmlScript } from './htmlSafe';
import {
    buildSelfwareActionPrompt,
    buildSelfwareGraphArgs,
    buildSelfwareRunArgs,
    executeValidatedSelfwareBinary,
} from './selfwareRunner';
import { getWebviewContent } from './webview';

const MAX_CODEGRAPH_BYTES = 32 * 1024 * 1024;
const MAX_BINARY_SYMLINK_HOPS = 40;

let contextManager: ContextManager;
let codeMapPanel: vscode.WebviewPanel | undefined;
let codeMapProvider: CodeMapViewProvider | undefined;
let outputChannel: vscode.OutputChannel | undefined;

export function activate(context: vscode.ExtensionContext) {
    contextManager = new ContextManager(1_000_000);
    outputChannel = vscode.window.createOutputChannel('Selfware');
    context.subscriptions.push(outputChannel);

    // Register sidebar webview view provider for `selfware.codeMap`
    codeMapProvider = new CodeMapViewProvider(context.subscriptions);
    context.subscriptions.push(
        vscode.window.registerWebviewViewProvider(
            'selfware.codeMap',
            codeMapProvider,
            { webviewOptions: { retainContextWhenHidden: true } }
        )
    );

    // Try to load codegraph.json from workspace root (or .selfware/codegraph.json)
    validateConfiguredBinarySettings();
    loadWorkspaceGraph();

    context.subscriptions.push(
        vscode.workspace.onDidChangeConfiguration(event => {
            if (event.affectsConfiguration('selfware')) {
                validateConfiguredBinarySettings();
            }
        }),
        vscode.workspace.onDidChangeWorkspaceFolders(() => {
            validateConfiguredBinarySettings();
        })
    );

    // Register commands
    context.subscriptions.push(
        vscode.commands.registerCommand('selfware.openCodeMap', () => openCodeMap(context)),
        vscode.commands.registerCommand('selfware.contextAdd', () => contextAddPrompt()),
        vscode.commands.registerCommand('selfware.contextRemove', () => contextRemovePrompt()),
        vscode.commands.registerCommand('selfware.contextClear', () => {
            contextManager.clearContext();
            updateWebview();
            vscode.window.showInformationMessage('Context cleared.');
        }),
        vscode.commands.registerCommand('selfware.inspect', () => inspectPrompt()),
        vscode.commands.registerCommand('selfware.buildNew', () => buildNewPrompt()),
    );

    // Watch for codegraph.json changes within the workspace
    const workspaceFolders = vscode.workspace.workspaceFolders;
    if (workspaceFolders && workspaceFolders.length > 0) {
        for (const relPattern of ['codegraph.json', '.selfware/codegraph.json']) {
            const watcher = vscode.workspace.createFileSystemWatcher(
                new vscode.RelativePattern(workspaceFolders[0], relPattern)
            );
            watcher.onDidChange(uri => loadGraphFromWorkspace(workspaceFolders[0].uri.fsPath, uri.fsPath));
            watcher.onDidCreate(uri => loadGraphFromWorkspace(workspaceFolders[0].uri.fsPath, uri.fsPath));
            context.subscriptions.push(watcher);
        }
    }

    // Context tree data provider for the sidebar
    const contextProvider = new ContextTreeProvider(contextManager);
    context.subscriptions.push(
        vscode.window.registerTreeDataProvider('selfware.context', contextProvider)
    );
    contextManager.onChange(() => contextProvider.refresh());

    // Actions tree data provider
    const actionsProvider = new ActionsTreeProvider();
    context.subscriptions.push(
        vscode.window.registerTreeDataProvider('selfware.actions', actionsProvider)
    );
}

export function resolveContainedWorkspaceFile(workspaceRoot: string, candidatePath: string): string | null {
    try {
        const rawRoot = path.resolve(workspaceRoot);
        const rootLstat = fs.lstatSync(rawRoot);
        if (rootLstat.isSymbolicLink() || !rootLstat.isDirectory()) {
            return null;
        }
        const rootReal = fs.realpathSync(rawRoot);
        const rawCandidate = path.resolve(candidatePath);

        let rel = path.relative(rootReal, rawCandidate);
        if (rel === '' || rel.startsWith('..') || path.isAbsolute(rel)) {
            rel = path.relative(rawRoot, rawCandidate);
        }
        if (rel === '' || rel.startsWith('..') || path.isAbsolute(rel)) {
            return null;
        }

        const segments = rel.split(path.sep).filter(Boolean);
        if (segments.length === 0 || segments.some(seg => seg === '.' || seg === '..')) {
            return null;
        }

        let cur = rootReal;
        for (let i = 0; i < segments.length; i++) {
            cur = path.join(cur, segments[i]);
            const st = fs.lstatSync(cur);
            if (st.isSymbolicLink()) {
                return null;
            }
            if (i < segments.length - 1 && !st.isDirectory()) {
                return null;
            }
            if (i === segments.length - 1) {
                if (!st.isFile() || st.size > MAX_CODEGRAPH_BYTES) {
                    return null;
                }
            }
        }

        const targetReal = fs.realpathSync(cur);
        const realRel = path.relative(rootReal, targetReal);
        if (realRel === '' || realRel.startsWith('..') || path.isAbsolute(realRel)) {
            return null;
        }
        return targetReal;
    } catch {
        return null;
    }
}

function isPathInsideOrEqual(
    candidatePath: string,
    rootPath: string,
    caseInsensitive: boolean = process.platform === 'darwin' || process.platform === 'win32'
): boolean {
    const normCandidate = caseInsensitive
        ? path.resolve(candidatePath).toLowerCase()
        : path.resolve(candidatePath);
    const normRoot = caseInsensitive
        ? path.resolve(rootPath).toLowerCase()
        : path.resolve(rootPath);
    const rel = path.relative(normRoot, normCandidate);
    return rel === '' || (!rel.startsWith('..' + path.sep) && rel !== '..' && !path.isAbsolute(rel));
}

function hasRawDotSegments(rawPath: string): boolean {
    return rawPath
        .split(/[\\/]+/)
        .some(seg => seg === '.' || seg === '..');
}

function isStrictPlatformAbsolute(rawPath: string): boolean {
    if (!path.isAbsolute(rawPath)) {
        return false;
    }
    if (process.platform === 'win32') {
        // Reject drive-less rooted paths like `\evil\selfware.exe`; require `C:\...` or `\\server\share\...`.
        return /^[A-Za-z]:[\\/]/.test(rawPath) || /^\\\\[^\\/]+[\\/][^\\/]+/.test(rawPath);
    }
    return rawPath.startsWith('/');
}

function isAllowedSelfwareBinaryLeaf(candidatePath: string): boolean {
    const leaf = path.basename(candidatePath);
    return leaf === 'selfware' || leaf.toLowerCase() === 'selfware.exe';
}

function hasWorkspaceScopedOverride<T>(
    inspected:
        | {
              workspaceValue?: T;
              workspaceFolderValue?: T;
              workspaceLanguageValue?: T;
              workspaceFolderLanguageValue?: T;
          }
        | undefined
): boolean {
    if (!inspected) {
        return false;
    }
    return (
        inspected.workspaceValue !== undefined ||
        inspected.workspaceFolderValue !== undefined ||
        inspected.workspaceLanguageValue !== undefined ||
        inspected.workspaceFolderLanguageValue !== undefined
    );
}

/**
 * Validate and canonicalize an external `selfware` binary path against one or more opened
 * workspace roots. Rejects bare names, relative paths, `.` / `..` segments, missing or
 * non-file targets, non-`selfware` executable leaves, broken symlinks, and any path (or
 * intermediate symlink hop) that resolves inside or equal to an opened workspace root.
 */
export function resolveTrustedExternalBinary(
    workspaceRootOrRoots: string | readonly string[],
    candidateBinaryPath: string
): string | null {
    try {
        if (
            !candidateBinaryPath ||
            candidateBinaryPath !== candidateBinaryPath.trim() ||
            candidateBinaryPath.includes('\0') ||
            candidateBinaryPath === 'selfware' ||
            candidateBinaryPath.toLowerCase() === 'selfware.exe'
        ) {
            return null;
        }
        if (
            !isStrictPlatformAbsolute(candidateBinaryPath) ||
            hasRawDotSegments(candidateBinaryPath) ||
            !isAllowedSelfwareBinaryLeaf(candidateBinaryPath)
        ) {
            return null;
        }

        const roots = typeof workspaceRootOrRoots === 'string'
            ? [workspaceRootOrRoots]
            : Array.from(workspaceRootOrRoots);
        if (roots.length === 0) {
            return null;
        }

        const forbiddenRoots: string[] = [];
        for (const root of roots) {
            if (!root || root !== root.trim() || root.includes('\0') || !isStrictPlatformAbsolute(root)) {
                return null;
            }
            const rawRoot = path.resolve(root);
            const rootReal = fs.realpathSync(rawRoot);
            if (!fs.statSync(rootReal).isDirectory()) {
                return null;
            }
            forbiddenRoots.push(rawRoot, rootReal);
        }

        const rawCandidate = path.resolve(candidateBinaryPath);
        if (forbiddenRoots.some(root => isPathInsideOrEqual(rawCandidate, root))) {
            return null;
        }

        // Follow every symlink component along the candidate path so any intermediate hop
        // pointing into the workspace is rejected before final target resolution.
        let current = rawCandidate;
        let finishedHops = false;
        for (let hop = 0; hop < MAX_BINARY_SYMLINK_HOPS; hop++) {
            if (forbiddenRoots.some(root => isPathInsideOrEqual(current, root))) {
                return null;
            }

            const parsed = path.parse(current);
            const relAfterRoot = current.slice(parsed.root.length);
            const segments = relAfterRoot.split(path.sep).filter(Boolean);
            if (segments.length === 0) {
                return null;
            }

            let prefix = parsed.root;
            let nextCurrent: string | null = null;
            for (let idx = 0; idx < segments.length; idx++) {
                prefix = path.join(prefix, segments[idx]);
                const st = fs.lstatSync(prefix);
                if (st.isSymbolicLink()) {
                    const linkTarget = fs.readlinkSync(prefix);
                    const resolvedTarget = path.isAbsolute(linkTarget)
                        ? linkTarget
                        : path.resolve(path.dirname(prefix), linkTarget);
                    const remaining = segments.slice(idx + 1);
                    nextCurrent = remaining.length > 0
                        ? path.resolve(resolvedTarget, ...remaining)
                        : path.resolve(resolvedTarget);
                    break;
                }
            }

            if (nextCurrent !== null) {
                current = nextCurrent;
            } else {
                finishedHops = true;
                break;
            }
        }

        if (!finishedHops) {
            return null;
        }

        const candidateReal = fs.realpathSync(rawCandidate);
        const targetStat = fs.statSync(candidateReal);
        if (!targetStat.isFile() || !isAllowedSelfwareBinaryLeaf(candidateReal)) {
            return null;
        }
        if (forbiddenRoots.some(root => isPathInsideOrEqual(candidateReal, root))) {
            return null;
        }

        return candidateReal;
    } catch {
        return null;
    }
}

/**
 * Resolve a user-configured `selfware.binaryPath` while refusing `.vscode/settings.json`
 * workspace/folder overrides (including multi-root per-folder settings), workspace
 * self-authorization (`allowWorktreeBinary`), relative binary paths, or symlinks resolving
 * inside any opened workspace folder.
 */
export function resolveConfiguredSelfwareBinary(): string | null {
    const config = vscode.workspace.getConfiguration('selfware');
    const workspaceFolders = vscode.workspace.workspaceFolders;
    const scopedConfigs: vscode.WorkspaceConfiguration[] = [config];
    if (workspaceFolders) {
        for (const folder of workspaceFolders) {
            scopedConfigs.push(vscode.workspace.getConfiguration('selfware', folder.uri));
        }
    }

    for (const cfg of scopedConfigs) {
        const allowInspect = cfg.inspect<boolean>('allowWorktreeBinary');
        if (
            allowInspect &&
            (hasWorkspaceScopedOverride(allowInspect) || allowInspect.globalValue === true)
        ) {
            vscode.window.showErrorMessage(
                'Refusing selfware.allowWorktreeBinary: workspace settings cannot self-authorize worktree binaries.'
            );
            return null;
        }
    }

    for (const cfg of scopedConfigs) {
        const binInspect = cfg.inspect<string>('binaryPath');
        if (hasWorkspaceScopedOverride(binInspect)) {
            vscode.window.showErrorMessage(
                'Refusing workspace-configured selfware.binaryPath: configure an absolute binaryPath outside the workspace in User settings only.'
            );
            return null;
        }
    }

    const binInspect = config.inspect<string>('binaryPath');
    if (!binInspect) {
        return null;
    }

    const globalBinary = binInspect.globalValue;
    if (globalBinary === undefined || globalBinary === '') {
        return null;
    }

    if (!workspaceFolders || workspaceFolders.length === 0) {
        if (
            !isStrictPlatformAbsolute(globalBinary) ||
            hasRawDotSegments(globalBinary) ||
            !isAllowedSelfwareBinaryLeaf(globalBinary)
        ) {
            vscode.window.showErrorMessage(
                `Refusing untrusted selfware.binaryPath "${globalBinary}": expected a canonical absolute selfware binary path.`
            );
            return null;
        }
        try {
            const real = fs.realpathSync(globalBinary);
            return fs.statSync(real).isFile() && isAllowedSelfwareBinaryLeaf(real) ? real : null;
        } catch {
            vscode.window.showErrorMessage(
                `Refusing selfware.binaryPath "${globalBinary}": binary could not be verified.`
            );
            return null;
        }
    }

    const roots = workspaceFolders.map(folder => folder.uri.fsPath);
    const verified = resolveTrustedExternalBinary(roots, globalBinary);
    if (!verified) {
        vscode.window.showErrorMessage(
            `Refusing untrusted selfware.binaryPath "${globalBinary}": binary must be an absolute selfware executable outside all opened workspace folders.`
        );
    }
    return verified;
}

function validateConfiguredBinarySettings(): string | null {
    return resolveConfiguredSelfwareBinary();
}

function getPrimaryWorkspaceRoot(): string | null {
    const workspaceFolders = vscode.workspace.workspaceFolders;
    if (!workspaceFolders || workspaceFolders.length === 0) {
        return null;
    }
    return workspaceFolders[0].uri.fsPath;
}

function getSelfwareOutputChannel(): vscode.OutputChannel {
    if (!outputChannel) {
        outputChannel = vscode.window.createOutputChannel('Selfware');
    }
    return outputChannel;
}

async function refreshWorkspaceGraph(): Promise<void> {
    const rootPath = getPrimaryWorkspaceRoot();
    if (!rootPath) {
        return;
    }
    const binaryPath = resolveConfiguredSelfwareBinary();
    if (binaryPath) {
        const channel = getSelfwareOutputChannel();
        try {
            const args = buildSelfwareGraphArgs(rootPath);
            channel.appendLine(`$ ${binaryPath} ${args.join(' ')}`);
            const { stdout, stderr } = await executeValidatedSelfwareBinary(binaryPath, args, {
                cwd: rootPath,
            });
            if (stderr.trim().length > 0) {
                channel.appendLine(stderr.trim());
            }
            if (stdout.trim().length > 0) {
                const graph = parseAndValidateCodeGraph(JSON.parse(stdout));
                contextManager.setGraph(graph);
                updateWebview();
                vscode.window.showInformationMessage(
                    `Code map refreshed via selfware: ${graph.nodes.length} nodes, ${graph.edges.length} edges`
                );
                return;
            }
        } catch (err) {
            channel.appendLine(`Graph refresh via selfware binary failed: ${err}`);
        }
    }
    loadWorkspaceGraph();
    updateWebview();
}

async function invokeSelfwareAction(
    action: ActionType | 'build_new_named',
    target: { label: string; id?: string; kind?: string; path?: string }
): Promise<void> {
    const rootPath = getPrimaryWorkspaceRoot();
    if (!rootPath) {
        vscode.window.showWarningMessage('Open a workspace folder before running Selfware actions.');
        return;
    }
    const binaryPath = resolveConfiguredSelfwareBinary();
    if (!binaryPath) {
        vscode.window.showWarningMessage(
            'Configure an absolute trusted external "selfware.binaryPath" in VS Code User Settings to run Selfware commands.'
        );
        return;
    }

    const prompt = buildSelfwareActionPrompt(action, target, contextManager.getContextNodes());
    const args = buildSelfwareRunArgs(rootPath, prompt);
    const channel = getSelfwareOutputChannel();
    channel.appendLine(`$ ${binaryPath} ${args.join(' ')}`);
    channel.show(true);

    try {
        const result = await vscode.window.withProgress(
            {
                location: vscode.ProgressLocation.Notification,
                title: `Selfware: ${action} on ${target.label}`,
                cancellable: false,
            },
            () =>
                executeValidatedSelfwareBinary(binaryPath, args, {
                    cwd: rootPath,
                })
        );
        if (result.stdout.trim().length > 0) {
            channel.appendLine(result.stdout.trim());
        }
        if (result.stderr.trim().length > 0) {
            channel.appendLine(result.stderr.trim());
        }
        if (
            action === 'alter' ||
            action === 'build_new' ||
            action === 'build_new_named' ||
            action === 'ship'
        ) {
            await refreshWorkspaceGraph();
        }
    } catch (err) {
        channel.appendLine(`Selfware command failed: ${err}`);
        vscode.window.showErrorMessage(`Selfware "${action}" failed: ${err}`);
    }
}

function loadWorkspaceGraph(): void {
    const workspaceFolders = vscode.workspace.workspaceFolders;
    if (!workspaceFolders || workspaceFolders.length === 0) {
        return;
    }
    const rootPath = workspaceFolders[0].uri.fsPath;
    const candidates = [
        path.join(rootPath, 'codegraph.json'),
        path.join(rootPath, '.selfware', 'codegraph.json'),
    ];
    for (const candidate of candidates) {
        if (resolveContainedWorkspaceFile(rootPath, candidate)) {
            loadGraphFromWorkspace(rootPath, candidate);
            return;
        }
    }
}

function loadGraphFromWorkspace(workspaceRoot: string, candidatePath: string): void {
    try {
        const safePath = resolveContainedWorkspaceFile(workspaceRoot, candidatePath);
        if (!safePath) {
            return;
        }
        const raw = fs.readFileSync(safePath, 'utf-8');
        const parsed: unknown = JSON.parse(raw);
        const graph: CodeGraph = parseAndValidateCodeGraph(parsed);
        contextManager.setGraph(graph);
        vscode.window.showInformationMessage(
            `Code map loaded: ${graph.nodes.length} nodes, ${graph.edges.length} edges`
        );
        updateWebview();
    } catch (err) {
        vscode.window.showErrorMessage(`Failed to load codegraph.json: ${err}`);
    }
}

class CodeMapViewProvider implements vscode.WebviewViewProvider {
    public static readonly viewType = 'selfware.codeMap';
    private view: vscode.WebviewView | undefined;

    constructor(private readonly subscriptions: vscode.Disposable[]) {}

    public resolveWebviewView(
        webviewView: vscode.WebviewView,
        _context: vscode.WebviewViewResolveContext,
        _token: vscode.CancellationToken
    ): void {
        this.view = webviewView;
        webviewView.webview.options = {
            enableScripts: true,
            localResourceRoots: [],
        };

        renderIntoWebview(webviewView.webview);

        webviewView.webview.onDidReceiveMessage(
            (message: { type?: string; action?: string; nodeId?: string }) => {
                handleIncomingWebviewMessage(message);
            },
            undefined,
            this.subscriptions
        );

        webviewView.onDidDispose(() => {
            if (this.view === webviewView) {
                this.view = undefined;
            }
        });
    }

    public refresh(): void {
        if (this.view) {
            renderIntoWebview(this.view.webview);
        }
    }
}

function handleIncomingWebviewMessage(message: { type?: string; action?: string; nodeId?: string }): void {
    if (!message || typeof message.type !== 'string') {
        return;
    }
    if (message.type === 'action' && typeof message.action === 'string' && typeof message.nodeId === 'string') {
        handleWebviewAction(message.action, message.nodeId);
    } else if (message.type === 'refresh') {
        void refreshWorkspaceGraph();
    }
}

function openCodeMap(context: vscode.ExtensionContext): void {
    if (codeMapPanel) {
        codeMapPanel.reveal(vscode.ViewColumn.One);
        return;
    }

    codeMapPanel = vscode.window.createWebviewPanel(
        'selfwareCodeMap',
        'Selfware Code Map',
        vscode.ViewColumn.One,
        // No local resources are loaded: the page is fully inline and its
        // scripts are gated by a nonce CSP (see webview.ts).
        { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [] }
    );

    updateWebview();

    // Handle messages from webview
    codeMapPanel.webview.onDidReceiveMessage(
        (message: { type?: string; action?: string; nodeId?: string }) => {
            handleIncomingWebviewMessage(message);
        },
        undefined,
        context.subscriptions
    );

    codeMapPanel.onDidDispose(() => {
        codeMapPanel = undefined;
    });
}

function handleWebviewAction(action: string, nodeId: string): void {
    switch (action) {
        case 'ctx_add':
            if (!contextManager.addToContext(nodeId)) {
                const node = contextManager.findNode(nodeId);
                if (node && contextManager.isInContext(nodeId)) {
                    vscode.window.showInformationMessage(`${node.label} is already in context.`);
                } else {
                    vscode.window.showWarningMessage('Cannot add: node not found or budget exceeded.');
                }
            }
            updateWebview();
            break;
        case 'ctx_remove':
            contextManager.removeFromContext(nodeId);
            updateWebview();
            break;
        case 'inspect':
        case 'read_full':
        case 'read_skeleton':
        case 'alter':
        case 'build_new':
        case 'verify':
        case 'test':
        case 'ship':
        case 'git_diff': {
            const node = contextManager.findNode(nodeId);
            if (node) {
                void invokeSelfwareAction(action, node);
            }
            break;
        }
    }
}

function renderEmptyStateHtml(webview: vscode.Webview): string {
    const nonce = makeNonce();
    const csp = buildCsp(webview.cspSource, nonce);
    const payload = serializeForHtmlScript({ action: 'refresh' });
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8"/>
<meta http-equiv="Content-Security-Policy" content="${csp}"/>
<style nonce="${nonce}">
body { background: #1e1e1e; color: #ccc; padding: 24px; font-family: -apple-system, BlinkMacSystemFont, sans-serif; font-size: 13px; line-height: 1.5; }
h2 { color: #eee; margin-bottom: 8px; font-size: 15px; }
code { background: #2d2d2d; padding: 1px 4px; border-radius: 3px; }
button { margin-top: 12px; background: #0e639c; color: #fff; border: none; padding: 6px 12px; border-radius: 3px; cursor: pointer; font-size: 12px; }
button:hover { background: #1177bb; }
</style>
</head>
<body>
<h2>No code graph loaded</h2>
<p>Create <code>.selfware/codegraph.json</code> (or <code>codegraph.json</code>) in your workspace root:</p>
<p><code>selfware graph . --json &gt; .selfware/codegraph.json</code></p>
<button id="refresh-btn" type="button">Reload Code Graph</button>
<script type="application/json" id="empty-cfg" nonce="${nonce}">${payload}</script>
<script nonce="${nonce}">
(function() {
  const vscode = acquireVsCodeApi();
  const btn = document.getElementById('refresh-btn');
  if (btn) {
    btn.addEventListener('click', () => vscode.postMessage({ type: 'refresh' }));
  }
})();
</script>
</body>
</html>`;
}

function renderIntoWebview(webview: vscode.Webview): void {
    const graph = contextManager.getGraph();
    if (!graph) {
        webview.html = renderEmptyStateHtml(webview);
        return;
    }

    webview.html = getWebviewContent(
        webview,
        graph,
        contextManager.getContextNodeIds(),
        contextManager.getTokenBudget()
    );
}

function updateWebview(): void {
    if (codeMapPanel) {
        renderIntoWebview(codeMapPanel.webview);
    }
    if (codeMapProvider) {
        codeMapProvider.refresh();
    }
}

async function contextAddPrompt(): Promise<void> {
    const graph = contextManager.getGraph();
    if (!graph) {
        vscode.window.showWarningMessage('No code graph loaded.');
        return;
    }
    const items = graph.nodes.map(n => ({
        label: n.label,
        description: `${n.kind} - ${n.tokens} tokens`,
        detail: n.path || n.id,
        nodeId: n.id,
    }));
    const picked = await vscode.window.showQuickPick(items, {
        placeHolder: 'Select a node to add to context',
        matchOnDescription: true,
        matchOnDetail: true,
    });
    if (picked) {
        if (!contextManager.addToContext(picked.nodeId)) {
            vscode.window.showWarningMessage('Cannot add: already in context or budget exceeded.');
        } else {
            updateWebview();
        }
    }
}

async function contextRemovePrompt(): Promise<void> {
    const nodes = contextManager.getContextNodes();
    if (nodes.length === 0) {
        vscode.window.showInformationMessage('Context is empty.');
        return;
    }
    const items = nodes.map(n => ({
        label: n.label,
        description: `${n.kind} - ${n.tokens} tokens`,
        nodeId: n.id,
    }));
    const picked = await vscode.window.showQuickPick(items, {
        placeHolder: 'Select a node to remove from context',
    });
    if (picked) {
        contextManager.removeFromContext(picked.nodeId);
        updateWebview();
    }
}

async function inspectPrompt(): Promise<void> {
    const graph = contextManager.getGraph();
    if (!graph) {
        vscode.window.showWarningMessage('No code graph loaded.');
        return;
    }
    const items = graph.nodes.map(n => ({
        label: n.label,
        description: `${n.kind} - ${n.tokens} tokens`,
        detail: n.path || n.id,
        nodeId: n.id,
    }));
    const picked = await vscode.window.showQuickPick(items, {
        placeHolder: 'Select a component to inspect',
        matchOnDescription: true,
        matchOnDetail: true,
    });
    if (picked) {
        const node = contextManager.findNode(picked.nodeId);
        if (node) {
            const actions = contextManager.suggestActions(picked.nodeId);
            const actionItems = actions.map(a => ({
                label: a.label,
                description: `${a.tokenCost} tokens`,
                detail: a.description,
                actionType: a.type,
            }));
            const actionPicked = await vscode.window.showQuickPick(actionItems, {
                placeHolder: `Actions for ${node.label}`,
            });
            if (actionPicked) {
                handleWebviewAction(actionPicked.actionType, picked.nodeId);
            }
        }
    }
}

async function buildNewPrompt(): Promise<void> {
    const name = await vscode.window.showInputBox({
        prompt: 'Name for the new component',
        placeHolder: 'my_new_module',
    });
    if (name && name.trim().length > 0) {
        await invokeSelfwareAction('build_new_named', {
            label: name.trim(),
            kind: 'module',
        });
    }
}

// Tree data providers

class ContextTreeProvider implements vscode.TreeDataProvider<vscode.TreeItem> {
    private _onDidChangeTreeData = new vscode.EventEmitter<vscode.TreeItem | undefined>();
    readonly onDidChangeTreeData = this._onDidChangeTreeData.event;

    constructor(private cm: ContextManager) {}

    refresh(): void {
        this._onDidChangeTreeData.fire(undefined);
    }

    getTreeItem(element: vscode.TreeItem): vscode.TreeItem {
        return element;
    }

    getChildren(): vscode.TreeItem[] {
        const budget = this.cm.getTokenBudget();
        const budgetItem = new vscode.TreeItem(
            `Budget: ${formatTokens(budget.used)} / ${formatTokens(budget.total)} (${budget.percent.toFixed(1)}%)`
        );
        budgetItem.iconPath = new vscode.ThemeIcon('dashboard');

        const nodes = this.cm.getContextNodes();
        const nodeItems = nodes.map(n => {
            const item = new vscode.TreeItem(n.label);
            item.description = `${n.kind} - ${formatTokens(n.tokens)}`;
            item.tooltip = n.path || n.id;
            item.iconPath = new vscode.ThemeIcon(kindToIcon(n.kind));
            return item;
        });

        return [budgetItem, ...nodeItems];
    }
}

class ActionsTreeProvider implements vscode.TreeDataProvider<vscode.TreeItem> {
    private _onDidChangeTreeData = new vscode.EventEmitter<vscode.TreeItem | undefined>();
    readonly onDidChangeTreeData = this._onDidChangeTreeData.event;

    getTreeItem(element: vscode.TreeItem): vscode.TreeItem {
        return element;
    }

    getChildren(): vscode.TreeItem[] {
        const commands = [
            { label: 'Open Code Map', cmd: 'selfware.openCodeMap', icon: 'graph' },
            { label: 'Add to Context', cmd: 'selfware.contextAdd', icon: 'add' },
            { label: 'Remove from Context', cmd: 'selfware.contextRemove', icon: 'remove' },
            { label: 'Clear Context', cmd: 'selfware.contextClear', icon: 'clear-all' },
            { label: 'Inspect Component', cmd: 'selfware.inspect', icon: 'search' },
            { label: 'Build New Component', cmd: 'selfware.buildNew', icon: 'add' },
        ];
        return commands.map(c => {
            const item = new vscode.TreeItem(c.label);
            item.command = { command: c.cmd, title: c.label };
            item.iconPath = new vscode.ThemeIcon(c.icon);
            return item;
        });
    }
}

function formatTokens(t: number): string {
    if (t >= 1000) {
        return (t / 1000).toFixed(1) + 'k';
    }
    return '' + t;
}

function kindToIcon(kind: string): string {
    switch (kind) {
        case 'module': return 'package';
        case 'file': return 'file-code';
        case 'struct': return 'symbol-class';
        case 'function': return 'symbol-method';
        case 'trait': return 'symbol-interface';
        case 'impl': return 'symbol-class';
        case 'enum': return 'symbol-enum';
        default: return 'symbol-misc';
    }
}

export function deactivate() {
    // cleanup
}
