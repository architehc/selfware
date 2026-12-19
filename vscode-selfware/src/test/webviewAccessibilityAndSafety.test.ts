import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import * as vm from 'vm';

import {
    MAX_GRAPH_STRING_LEN,
    MAX_NODE_TOKENS,
    parseAndValidateCodeGraph,
    type CodeGraph,
} from '../contextManager';
import {
    buildSelfwareActionPrompt,
    buildSelfwareGraphArgs,
    buildSelfwareRunArgs,
    executeValidatedSelfwareBinary,
    isValidatedSelfwareBinaryPath,
} from '../selfwareRunner';
import { renderWebviewHtml } from '../webview';

interface HarnessResult {
    elements: Map<string, MockElement>;
    canvasOps: string[];
    postedMessages: Array<Record<string, unknown>>;
    rafCallbacks: Map<number, () => void>;
    rafCount: () => number;
    cancelRafCount: () => number;
    triggerReducedMotionChange: (matches: boolean) => void;
    dispatchWindowMessage: (data: unknown) => void;
}

class MockElement {
    public id: string;
    public tagName: string;
    public textContent: string = '';
    public value: string = '';
    public width: number = 800;
    public height: number = 600;
    public clientWidth: number = 800;
    public clientHeight: number = 600;
    public parentElement: MockElement | null = null;
    public style: Record<string, string> = { display: 'none' };
    public focused: boolean = false;
    private attrs: Map<string, string> = new Map();
    private listeners: Map<string, Array<(ev: Record<string, unknown>) => void>> = new Map();
    private _innerHTML: string = '';
    private children: MockElement[] = [];
    public onGetContext?: () => unknown;

    constructor(tagName: string, id: string = '') {
        this.tagName = tagName.toUpperCase();
        this.id = id;
    }

    get innerHTML(): string {
        if (this._innerHTML) {
            return this._innerHTML;
        }
        return this.textContent
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;');
    }

    set innerHTML(html: string) {
        this._innerHTML = html;
        this.children = [];
        const btnRegex = /<button\b([^>]*)>([\s\S]*?)<\/button>/g;
        let match: RegExpExecArray | null;
        while ((match = btnRegex.exec(html)) !== null) {
            const attrsRaw = match[1];
            const innerText = match[2].replace(/<[^>]+>/g, '');
            const child = new MockElement('button');
            child.textContent = innerText;
            const attrRe = /([a-zA-Z0-9_-]+)="([^"]*)"/g;
            let am: RegExpExecArray | null;
            while ((am = attrRe.exec(attrsRaw)) !== null) {
                child.setAttribute(am[1], am[2]);
            }
            this.children.push(child);
        }
    }

    setAttribute(name: string, val: string): void {
        this.attrs.set(name, val);
    }

    getAttribute(name: string): string | null {
        return this.attrs.get(name) ?? null;
    }

    addEventListener(type: string, cb: (ev: Record<string, unknown>) => void): void {
        const list = this.listeners.get(type) ?? [];
        list.push(cb);
        this.listeners.set(type, list);
    }

    dispatchEvent(type: string, extra: Record<string, unknown> = {}): boolean {
        let defaultPrevented = false;
        const ev: Record<string, unknown> = {
            type,
            target: this,
            preventDefault() {
                defaultPrevented = true;
            },
            ...extra,
        };
        for (const cb of this.listeners.get(type) ?? []) {
            cb(ev);
        }
        return !defaultPrevented;
    }

    focus(): void {
        this.focused = true;
        this.dispatchEvent('focus');
    }

    blur(): void {
        this.focused = false;
        this.dispatchEvent('blur');
    }

    click(): void {
        this.dispatchEvent('click');
    }

    querySelectorAll(selector: string): MockElement[] {
        if (selector === '.action-btn') {
            return this.children.filter(c =>
                (c.getAttribute('class') ?? '').split(/\s+/).includes('action-btn')
            );
        }
        if (selector === 'button') {
            return this.children.filter(c => c.tagName === 'BUTTON');
        }
        return [];
    }

    querySelector(selector: string): MockElement | null {
        return this.querySelectorAll(selector)[0] ?? null;
    }

    getContext(kind: string): unknown {
        if (kind === '2d' && this.onGetContext) {
            return this.onGetContext();
        }
        return null;
    }
}

function bootWebviewScript(html: string, initialReducedMotion: boolean): HarnessResult {
    const dataMatch = html.match(
        /<script type="application\/json" id="selfware-data"[^>]*>([\s\S]*?)<\/script>/
    );
    assert.ok(dataMatch, 'selfware-data JSON block must exist');

    const scriptRegex = /<script nonce="[^"]+">([\s\S]*?)<\/script>/g;
    const appMatch = scriptRegex.exec(html);
    assert.ok(appMatch, 'nonce inline app script must exist');
    const scriptSource = appMatch[1];

    const canvasOps: string[] = [];
    const ctx2d = {
        strokeStyle: '',
        fillStyle: '',
        shadowColor: '',
        shadowBlur: 0,
        lineWidth: 1,
        globalAlpha: 1,
        font: '',
        textAlign: '',
        textBaseline: '',
        setTransform() {},
        clearRect() {
            canvasOps.push('clearRect');
        },
        beginPath() {},
        moveTo() {},
        lineTo() {},
        stroke() {
            canvasOps.push('stroke');
        },
        arc(_x: number, _y: number, r: number) {
            assert.ok(Number.isFinite(r) && r >= 0, `arc radius must be finite, got ${r}`);
            canvasOps.push('arc');
        },
        fill() {
            canvasOps.push('fill');
        },
        fillText(txt: string) {
            canvasOps.push(`text:${txt}`);
        },
        save() {},
        restore() {},
        setLineDash(dash: number[]) {
            canvasOps.push(`dash:${dash.join(',')}`);
        },
    };

    const elements = new Map<string, MockElement>();
    const wrap = new MockElement('div', 'canvas-wrap');
    wrap.clientWidth = 800;
    wrap.clientHeight = 600;
    const canvas = new MockElement('canvas', 'graph');
    canvas.parentElement = wrap;
    canvas.onGetContext = () => ctx2d;

    const dataEl = new MockElement('script', 'selfware-data');
    dataEl.textContent = dataMatch[1];

    for (const el of [
        wrap,
        canvas,
        dataEl,
        new MockElement('div', 'budget-fill'),
        new MockElement('span', 'budget-text'),
        new MockElement('input', 'search'),
        new MockElement('div', 'a11y-status'),
        new MockElement('div', 'detail'),
        new MockElement('div', 'ctx-menu'),
    ]) {
        elements.set(el.id, el);
    }

    const postedMessages: Array<Record<string, unknown>> = [];
    let nextRafId = 1;
    let totalRafCalls = 0;
    let totalCancelCalls = 0;
    const rafCallbacks = new Map<number, () => void>();
    const motionListeners: Array<(ev: { matches: boolean }) => void> = [];
    const mediaQueryList = {
        matches: initialReducedMotion,
        addEventListener(type: string, cb: (ev: { matches: boolean }) => void) {
            if (type === 'change') {
                motionListeners.push(cb);
            }
        },
    };

    const windowListeners = new Map<string, Array<(ev: Record<string, unknown>) => void>>();
    const docListeners = new Map<string, Array<(ev: Record<string, unknown>) => void>>();

    const sandboxWindow = {
        devicePixelRatio: 1,
        matchMedia(query: string) {
            if (query === '(prefers-reduced-motion: reduce)') {
                return mediaQueryList;
            }
            return { matches: false, addEventListener() {} };
        },
        addEventListener(type: string, cb: (ev: Record<string, unknown>) => void) {
            const list = windowListeners.get(type) ?? [];
            list.push(cb);
            windowListeners.set(type, list);
        },
    };

    const sandbox = {
        window: sandboxWindow,
        document: {
            getElementById(id: string) {
                return elements.get(id) ?? null;
            },
            createElement(tag: string) {
                return new MockElement(tag);
            },
            addEventListener(type: string, cb: (ev: Record<string, unknown>) => void) {
                const list = docListeners.get(type) ?? [];
                list.push(cb);
                docListeners.set(type, list);
            },
        },
        acquireVsCodeApi() {
            return {
                postMessage(msg: Record<string, unknown>) {
                    postedMessages.push(msg);
                },
            };
        },
        requestAnimationFrame(cb: () => void) {
            totalRafCalls += 1;
            const id = nextRafId++;
            rafCallbacks.set(id, cb);
            return id;
        },
        cancelAnimationFrame(id: number) {
            totalCancelCalls += 1;
            rafCallbacks.delete(id);
        },
        Set,
        Map,
        Math,
        Number,
        JSON,
        Array,
        Boolean,
        String,
        Infinity,
    };

    vm.runInNewContext(scriptSource, sandbox);

    return {
        elements,
        canvasOps,
        postedMessages,
        rafCallbacks,
        rafCount: () => totalRafCalls,
        cancelRafCount: () => totalCancelCalls,
        triggerReducedMotionChange(matches: boolean) {
            mediaQueryList.matches = matches;
            for (const cb of motionListeners) {
                cb({ matches });
            }
        },
        dispatchWindowMessage(data: unknown) {
            for (const cb of windowListeners.get('message') ?? []) {
                cb({ data });
            }
        },
    };
}

const SAMPLE_GRAPH: CodeGraph = {
    nodes: [
        { id: 'mod_a', label: 'AgentCore', kind: 'module', tokens: 1200, path: 'src/agent/mod.rs' },
        { id: 'mod_b', label: 'TuiView', kind: 'file', tokens: 800, path: 'src/ui/tui/mod.rs' },
        { id: 'mod_c', label: 'SafetyGate', kind: 'struct', tokens: 450, path: 'src/safety/mod.rs' },
    ],
    edges: [
        { source: 'mod_a', target: 'mod_b', kind: 'depends' },
        { source: 'mod_a', target: 'mod_c', kind: 'calls' },
    ],
};

test('webview renders keyboard accessibility attributes, focus ring styles, and reduced-motion CSS', () => {
    const html = renderWebviewHtml('vscode-resource:', 'NONCE_A11Y', SAMPLE_GRAPH, ['mod_a'], {
        used: 1200,
        total: 10000,
        percent: 12,
    });

    assert.match(html, /<canvas id="graph"[^>]*tabindex="0"/);
    assert.match(html, /<canvas id="graph"[^>]*role="application"/);
    assert.match(html, /<canvas id="graph"[^>]*aria-label="/);
    assert.match(html, /id="a11y-status"[^>]*role="status"[^>]*aria-live="polite"/);
    assert.match(html, /canvas:focus,\s*canvas:focus-visible\s*\{[^}]*outline:\s*2px solid #4fc1ff/);
    assert.match(
        html,
        /#detail \.action-btn:focus,\s*#detail \.action-btn:focus-visible\s*\{[^}]*outline:\s*2px solid #4fc1ff/
    );
    assert.match(html, /@media \(prefers-reduced-motion: reduce\)/);
});

test('webview keyboard navigation traverses nodes, selects/inspects, zooms, and clears without mouse', () => {
    const html = renderWebviewHtml('vscode-resource:', 'NONCE_KBD', SAMPLE_GRAPH, [], {
        used: 0,
        total: 10000,
        percent: 0,
    });
    const harness = bootWebviewScript(html, true);
    const canvas = harness.elements.get('graph')!;
    const status = harness.elements.get('a11y-status')!;
    const detail = harness.elements.get('detail')!;

    // Focus canvas: draws dashed keyboard focus ring and announces focused node
    canvas.focus();
    assert.ok(
        status.textContent.includes('Focused AgentCore'),
        `expected initial focus announcement, got: ${status.textContent}`
    );
    assert.ok(
        harness.canvasOps.includes('dash:4,3'),
        'focused canvas node must draw dashed keyboard focus ring'
    );

    // Arrow navigation moves across graph nodes without mouse
    const prevAnnouncement = status.textContent;
    for (const arrow of ['ArrowRight', 'ArrowDown', 'ArrowLeft', 'ArrowUp']) {
        canvas.dispatchEvent('keydown', { key: arrow });
    }
    canvas.dispatchEvent('keydown', { key: 'ArrowRight' });
    assert.notEqual(
        status.textContent,
        prevAnnouncement,
        'Arrow keys must traverse to another graph node'
    );

    // Space / Enter selects focused node and populates semantic <button class="action-btn"> controls
    canvas.dispatchEvent('keydown', { key: ' ' });
    assert.equal(detail.style.display, 'block');
    const buttons = detail.querySelectorAll('.action-btn');
    assert.ok(buttons.length >= 9, `expected action buttons in detail panel, got ${buttons.length}`);

    // Pressing Enter again focuses the first action button; activating inspect posts action message
    canvas.dispatchEvent('keydown', { key: 'Enter' });
    const refreshedButtons = detail.querySelectorAll('.action-btn');
    assert.equal(
        refreshedButtons[0].focused,
        true,
        'second Enter must move focus to first action button'
    );
    const inspectBtn = refreshedButtons.find(b => b.getAttribute('data-act') === 'inspect');
    assert.ok(inspectBtn, 'inspect button must exist');
    inspectBtn!.click();
    assert.equal(harness.postedMessages.length, 1);
    assert.equal(harness.postedMessages[0].type, 'action');
    assert.equal(harness.postedMessages[0].action, 'inspect');

    // Zoom controls (+, -, 0) work from keyboard
    canvas.dispatchEvent('keydown', { key: '+' });
    assert.equal(status.textContent, 'Zoom 115%');
    canvas.dispatchEvent('keydown', { key: '-' });
    assert.equal(status.textContent, 'Zoom 100%');
    canvas.dispatchEvent('keydown', { key: '+' });
    canvas.dispatchEvent('keydown', { key: '0' });
    assert.equal(status.textContent, 'Reset zoom to 100%');

    // Escape clears selection and closes detail panel
    canvas.dispatchEvent('keydown', { key: 'Escape' });
    assert.equal(detail.style.display, 'none');
    assert.equal(status.textContent, 'Cleared selection');
});

test('webview honors prefers-reduced-motion static layout with zero RAF loop and live media listener', () => {
    const html = renderWebviewHtml('vscode-resource:', 'NONCE_RM', SAMPLE_GRAPH, ['mod_a'], {
        used: 1200,
        total: 10000,
        percent: 12,
    });

    // 1. Reduced motion initially true: static settled layout drawn immediately, ZERO requestAnimationFrame calls
    const staticHarness = bootWebviewScript(html, true);
    assert.equal(
        staticHarness.rafCount(),
        0,
        'prefers-reduced-motion: reduce must never start requestAnimationFrame physics loop'
    );
    assert.ok(
        staticHarness.canvasOps.some(op => op.startsWith('text:AgentCore')),
        'static reduced-motion layout must render all graph nodes cleanly'
    );

    // 2. Reduced motion initially false -> RAF scheduled; toggling media query live cancels RAF immediately
    const liveHarness = bootWebviewScript(html, false);
    assert.equal(liveHarness.rafCount(), 1, 'normal motion schedules RAF physics tick');
    assert.equal(liveHarness.rafCallbacks.size, 1);
    liveHarness.triggerReducedMotionChange(true);
    assert.equal(liveHarness.cancelRafCount(), 1, 'live reduced-motion toggle must cancel active RAF');
    assert.equal(liveHarness.rafCallbacks.size, 0);
});

test('parseAndValidateCodeGraph and webview runtime reject or sanitize malformed untrusted graph JSON', () => {
    const valid = parseAndValidateCodeGraph(SAMPLE_GRAPH);
    assert.equal(valid.nodes.length, 3);
    assert.equal(valid.edges.length, 2);

    const invalidPayloads: unknown[] = [
        null,
        [],
        'not-an-object',
        { nodes: 'bad', edges: [] },
        { nodes: [], edges: {} },
        { nodes: [null], edges: [] },
        { nodes: [{ id: '', label: 'A', kind: 'file', tokens: 10 }], edges: [] },
        { nodes: [{ id: 'a\0b', label: 'A', kind: 'file', tokens: 10 }], edges: [] },
        {
            nodes: [
                {
                    id: 'x'.repeat(MAX_GRAPH_STRING_LEN + 1),
                    label: 'A',
                    kind: 'file',
                    tokens: 10,
                },
            ],
            edges: [],
        },
        { nodes: [{ id: 'n1', label: 'A', kind: 'file', tokens: Number.NaN }], edges: [] },
        { nodes: [{ id: 'n1', label: 'A', kind: 'file', tokens: -1 }], edges: [] },
        { nodes: [{ id: 'n1', label: 'A', kind: 'file', tokens: MAX_NODE_TOKENS + 1 }], edges: [] },
        { nodes: [{ id: 'n1', label: 'A', kind: 'file', tokens: 10, path: 42 }], edges: [] },
        { nodes: [{ id: 'n1', label: 'A', kind: 'file', tokens: 10, deps: [123] }], edges: [] },
        { nodes: [], edges: [{ source: 'a', target: '', kind: 'calls' }] },
    ];

    for (const bad of invalidPayloads) {
        assert.throws(
            () => parseAndValidateCodeGraph(bad),
            /codegraph\.json|nodes|edges/,
            `expected malformed graph payload to throw: ${JSON.stringify(bad)}`
        );
    }

    // Defense-in-depth inside webview.ts: even if corrupted JSON reaches the webview script,
    // rendering and search filtering fail gracefully without uncaught runtime exceptions or NaN radii.
    const hostileGraph = {
        nodes: [
            null,
            42,
            { id: 999, label: null, kind: 'file', tokens: 'not-a-number' },
            { id: 'ok_1', label: 'SafeNode', kind: 'module', tokens: -500, path: 12345 },
        ],
        edges: [null, { source: 12, target: 'ok_1', kind: 'calls' }],
    } as unknown as CodeGraph;
    const html = renderWebviewHtml(
        'vscode-resource:',
        'NONCE_SAFE',
        hostileGraph,
        [null as unknown as string, 'ok_1'],
        { used: Number.NaN, total: -10, percent: Number.POSITIVE_INFINITY }
    );
    const harness = bootWebviewScript(html, true);
    const search = harness.elements.get('search')!;
    search.value = 'safe';
    search.dispatchEvent('input');
    harness.dispatchWindowMessage({ type: 'updateContext', contextNodeIds: 'malformed', budget: null });
    assert.ok(harness.canvasOps.some(op => op.startsWith('text:SafeNode')));
});

test('selfwareRunner validates binaryPath strictly, guards prompt args with --, and executes trusted binary', async () => {
    for (const badPath of [
        null,
        undefined,
        '',
        'selfware',
        'selfware.exe',
        './selfware',
        '../bin/selfware',
        '/usr/local/bin/not-selfware',
        '/usr/local/bin/../bin/selfware',
        '/tmp/selfware\0evil',
    ]) {
        assert.equal(
            isValidatedSelfwareBinaryPath(badPath as string | null | undefined),
            false,
            `must reject untrusted binary path: ${String(badPath)}`
        );
    }
    await assert.rejects(
        () => executeValidatedSelfwareBinary(null, ['--version']),
        /Refusing to execute unvalidated selfware binary path/
    );
    await assert.rejects(
        () => executeValidatedSelfwareBinary('selfware', ['--version']),
        /Refusing to execute unvalidated selfware binary path/
    );

    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'sw-vscode-runner-'));
    try {
        const wsDir = path.join(tmpRoot, 'workspace');
        const binDir = path.join(tmpRoot, 'bin');
        fs.mkdirSync(wsDir, { recursive: true });
        fs.mkdirSync(binDir, { recursive: true });

        // Hostile label starting with `-y` cannot inject a CLI flag because `buildSelfwareRunArgs` precedes prompt with `--`
        const prompt = buildSelfwareActionPrompt('inspect', {
            label: '-y --yolo café.rs',
            kind: 'file',
            path: 'src/café.rs',
        });
        const runArgs = buildSelfwareRunArgs(wsDir, prompt);
        assert.deepEqual(runArgs.slice(0, 4), ['-C', wsDir, 'run', '--']);
        assert.ok(runArgs[4].includes('café.rs'));

        const graphArgs = buildSelfwareGraphArgs(wsDir);
        assert.deepEqual(graphArgs, ['-C', wsDir, '--json', 'graph', '.']);

        if (process.platform !== 'win32') {
            const fakeSelfware = path.join(binDir, 'selfware');
            fs.writeFileSync(
                fakeSelfware,
                '#!/bin/sh\nprintf "%s\\n" "$@"\n',
                { mode: 0o755 }
            );
            assert.equal(isValidatedSelfwareBinaryPath(fakeSelfware), true);
            const res = await executeValidatedSelfwareBinary(fakeSelfware, runArgs, {
                cwd: wsDir,
                timeoutMs: 5_000,
            });
            const lines = res.stdout.trim().split('\n');
            assert.deepEqual(lines, runArgs);
        }
    } finally {
        fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
});

test('extension wires validated selfware.binaryPath into commands and rejects malformed workspace codegraph.json', async t => {
    try {
        await import('vscode');
    } catch {
        t.skip('vscode module not available in standalone runner');
        return;
    }
    const mockState = (globalThis as Record<string, unknown>).__VSCODE_TEST_STATE as
        | {
              globalBinaryPath: string;
              workspaceBinaryPath: string | undefined;
              allowWorktreeBinary: boolean | undefined;
              workspaceFolders: Array<{ uri: { fsPath: string } }>;
              commands: Map<string, () => Promise<void>>;
              errors: string[];
              warnings: string[];
              outputLines: string[];
              inputBoxQueue: string[];
          }
        | undefined;
    if (!mockState || process.platform === 'win32') {
        t.skip('vscode mock harness not active');
        return;
    }

    const ext = await import('../extension');
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'sw-ext-test-'));
    try {
        const wsDir = path.join(tmpRoot, 'ws');
        const extBinDir = path.join(tmpRoot, 'ext-bin');
        const logFile = path.join(tmpRoot, 'invocations.log');
        fs.mkdirSync(wsDir, { recursive: true });
        fs.mkdirSync(extBinDir, { recursive: true });

        const trustedBin = path.join(extBinDir, 'selfware');
        fs.writeFileSync(
            trustedBin,
            `#!/bin/sh\nprintf "%s\\n" "$*" >> "${logFile}"\n`,
            { mode: 0o755 }
        );

        // Write malformed codegraph.json -> activate() must catch & surface validation error instead of accepting bad types
        fs.writeFileSync(
            path.join(wsDir, 'codegraph.json'),
            JSON.stringify({ nodes: [{ id: 'n1', label: 'Bad', kind: 'file', tokens: -99 }], edges: [] })
        );

        mockState.workspaceFolders = [{ uri: { fsPath: wsDir } }];
        mockState.globalBinaryPath = trustedBin;
        mockState.workspaceBinaryPath = undefined;
        mockState.errors.length = 0;
        mockState.warnings.length = 0;
        mockState.outputLines.length = 0;

        ext.activate({ subscriptions: [] } as never);
        assert.ok(
            mockState.errors.some(e => e.includes('Failed to load codegraph.json')),
            `malformed codegraph.json must be rejected on load, got errors: ${JSON.stringify(mockState.errors)}`
        );

        // Resolve trusted external binary and wire it into `selfware.buildNew`
        const resolved = ext.resolveConfiguredSelfwareBinary();
        assert.equal(resolved, fs.realpathSync(trustedBin));

        mockState.inputBoxQueue.push('café_module');
        const buildNewCmd = mockState.commands.get('selfware.buildNew');
        assert.ok(buildNewCmd, 'selfware.buildNew command must be registered');
        await buildNewCmd!();

        const logged = fs.readFileSync(logFile, 'utf-8');
        assert.ok(
            logged.includes(`-C ${wsDir} run --`) && logged.includes('café_module'),
            `validated selfware.binaryPath must be invoked for selfware.buildNew, got: ${logged}`
        );

        // Workspace-scoped binaryPath override must be refused and fail closed without spawning!
        const beforeLines = fs.readFileSync(logFile, 'utf-8');
        mockState.workspaceBinaryPath = path.join(wsDir, 'selfware');
        mockState.inputBoxQueue.push('should_not_run');
        await buildNewCmd!();
        assert.equal(
            fs.readFileSync(logFile, 'utf-8'),
            beforeLines,
            'refused workspace binary override must never execute any process'
        );
        assert.ok(
            mockState.warnings.some(w => w.includes('selfware.binaryPath')),
            'must warn user when binaryPath fails validation'
        );
    } finally {
        fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
});
