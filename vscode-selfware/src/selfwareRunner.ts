import { execFile } from 'child_process';
import * as path from 'path';
import type { ActionType, GraphNode } from './contextManager';

const DEFAULT_TIMEOUT_MS = 120_000;
const DEFAULT_MAX_BUFFER_BYTES = 32 * 1024 * 1024;
const MAX_PROMPT_FIELD_LEN = 512;

export interface SelfwareExecOptions {
    cwd?: string;
    timeoutMs?: number;
    maxBufferBytes?: number;
}

export interface SelfwareExecResult {
    stdout: string;
    stderr: string;
}

function isStrictAbsoluteBinaryPath(candidate: string): boolean {
    if (!path.isAbsolute(candidate)) {
        return false;
    }
    if (process.platform === 'win32') {
        return /^[A-Za-z]:[\\/]/.test(candidate) || /^\\\\[^\\/]+[\\/][^\\/]+/.test(candidate);
    }
    return candidate.startsWith('/');
}

/**
 * Defense-in-depth check ensuring a binary path passed into process execution is a
 * canonical-form absolute `selfware` / `selfware.exe` path (never empty, relative, or bare).
 */
export function isValidatedSelfwareBinaryPath(
    binaryPath: string | null | undefined
): binaryPath is string {
    if (typeof binaryPath !== 'string' || binaryPath.length === 0) {
        return false;
    }
    if (
        binaryPath !== binaryPath.trim() ||
        binaryPath.includes('\0') ||
        !isStrictAbsoluteBinaryPath(binaryPath)
    ) {
        return false;
    }
    const segments = binaryPath.split(/[\\/]+/);
    if (segments.some(seg => seg === '.' || seg === '..')) {
        return false;
    }
    const leaf = path.basename(binaryPath);
    return leaf === 'selfware' || leaf.toLowerCase() === 'selfware.exe';
}

function sanitizePromptToken(raw: string | undefined, fallback: string): string {
    if (!raw || typeof raw !== 'string') {
        return fallback;
    }
    return raw.replace(/[\0\r\n]+/g, ' ').trim().slice(0, MAX_PROMPT_FIELD_LEN) || fallback;
}

/**
 * Build CLI arguments to export workspace `codegraph.json` via `selfware -C <root> --json graph .`.
 */
export function buildSelfwareGraphArgs(workspaceRoot: string): string[] {
    if (
        typeof workspaceRoot !== 'string' ||
        workspaceRoot.trim().length === 0 ||
        workspaceRoot.includes('\0') ||
        !path.isAbsolute(workspaceRoot)
    ) {
        throw new Error('workspaceRoot must be a valid absolute path');
    }
    return ['-C', workspaceRoot, '--json', 'graph', '.'];
}

/**
 * Build a bounded task prompt for a Code Map component action or `selfware.buildNew` command.
 */
export function buildSelfwareActionPrompt(
    action: ActionType | 'build_new_named',
    target: { label: string; id?: string; kind?: string; path?: string },
    contextNodes: readonly GraphNode[] = []
): string {
    const label = sanitizePromptToken(target.label, 'component');
    const kind = sanitizePromptToken(target.kind, 'component');
    const loc = target.path ? ` (${sanitizePromptToken(target.path, '')})` : '';
    const ctxSummary =
        contextNodes.length > 0
            ? ` Context components: ${contextNodes
                  .slice(0, 20)
                  .map(n => sanitizePromptToken(n.path || n.label, n.id))
                  .join(', ')}.`
            : '';

    switch (action) {
        case 'inspect':
            return `Inspect ${kind} "${label}"${loc}: summarize public API, responsibilities, and dependencies.${ctxSummary}`;
        case 'read_skeleton':
            return `Read skeleton of ${kind} "${label}"${loc}: list type signatures and module structure without bodies.${ctxSummary}`;
        case 'read_full':
            return `Read and explain full implementation of ${kind} "${label}"${loc}.${ctxSummary}`;
        case 'alter':
            return `Analyze and prepare safe alterations for ${kind} "${label}"${loc}, verifying compilation and tests.${ctxSummary}`;
        case 'build_new':
            return `Design and scaffold a cohesive sibling component alongside ${kind} "${label}"${loc}.${ctxSummary}`;
        case 'build_new_named':
            return `Design and scaffold a new component named "${label}" following workspace conventions.${ctxSummary}`;
        case 'verify':
            return `Run static verification and lint checks covering ${kind} "${label}"${loc}.${ctxSummary}`;
        case 'test':
            return `Run and report unit/integration tests covering ${kind} "${label}"${loc}.${ctxSummary}`;
        case 'ship':
            return `Review git status and verify readiness to ship changes affecting ${kind} "${label}"${loc}.${ctxSummary}`;
        case 'git_diff':
            return `Summarize current git diff affecting ${kind} "${label}"${loc}.${ctxSummary}`;
    }
}

/**
 * Build CLI arguments for `selfware -C <root> run -- <prompt>`.
 * Always includes `--` before `<prompt>` so untrusted labels starting with `-`
 * cannot inject CLI flags.
 */
export function buildSelfwareRunArgs(workspaceRoot: string, prompt: string): string[] {
    if (
        typeof workspaceRoot !== 'string' ||
        workspaceRoot.trim().length === 0 ||
        workspaceRoot.includes('\0') ||
        !path.isAbsolute(workspaceRoot)
    ) {
        throw new Error('workspaceRoot must be a valid absolute path');
    }
    const cleanPrompt = prompt.replace(/\0/g, '').trim();
    if (!cleanPrompt) {
        throw new Error('prompt must be non-empty');
    }
    return ['-C', workspaceRoot, 'run', '--', cleanPrompt];
}

/**
 * Execute the validated external `selfware` binary via `execFile` (`shell: false`),
 * failing closed if `binaryPath` is missing or fails strict path checks.
 */
export function executeValidatedSelfwareBinary(
    binaryPath: string | null | undefined,
    args: readonly string[],
    options: SelfwareExecOptions = {}
): Promise<SelfwareExecResult> {
    return new Promise((resolve, reject) => {
        if (!isValidatedSelfwareBinaryPath(binaryPath)) {
            reject(
                new Error(
                    'Refusing to execute unvalidated selfware binary path; configure an absolute selfware.binaryPath in User Settings.'
                )
            );
            return;
        }
        if (args.some(arg => typeof arg !== 'string' || arg.includes('\0'))) {
            reject(new Error('Refusing to pass NUL-containing arguments to selfware binary.'));
            return;
        }

        execFile(
            binaryPath,
            [...args],
            {
                cwd: options.cwd,
                shell: false,
                windowsHide: true,
                timeout: options.timeoutMs ?? DEFAULT_TIMEOUT_MS,
                maxBuffer: options.maxBufferBytes ?? DEFAULT_MAX_BUFFER_BYTES,
                encoding: 'utf-8',
            },
            (error, stdout, stderr) => {
                if (error) {
                    const detail = (stderr || stdout || error.message || '').toString().trim();
                    reject(
                        new Error(
                            detail
                                ? `selfware exited with error: ${detail}`
                                : `selfware execution failed: ${error.message}`
                        )
                    );
                    return;
                }
                resolve({
                    stdout: stdout ?? '',
                    stderr: stderr ?? '',
                });
            }
        );
    });
}
