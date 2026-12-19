export interface GraphNode {
    id: string;
    label: string;
    kind: string;           // module, file, struct, function, trait, impl, enum
    tokens: number;
    path?: string;
    fusion_group?: string;  // binary, trinary, quaternary
    children?: string[];
    deps?: string[];
}

export interface GraphEdge {
    source: string;
    target: string;
    kind: string;           // contains, depends, implements, calls
}

export interface CodeGraph {
    nodes: GraphNode[];
    edges: GraphEdge[];
}

export const MAX_GRAPH_NODES = 50_000;
export const MAX_GRAPH_EDGES = 200_000;
export const MAX_GRAPH_STRING_LEN = 4_096;
export const MAX_NODE_TOKENS = 100_000_000;
export const MAX_NODE_LIST_ITEMS = 10_000;

function assertBoundedString(
    value: unknown,
    fieldName: string,
    allowEmpty: boolean = false
): string {
    if (typeof value !== 'string') {
        throw new Error(`${fieldName} must be a string`);
    }
    if (!allowEmpty && value.trim().length === 0) {
        throw new Error(`${fieldName} must be a non-empty string`);
    }
    if (value.length > MAX_GRAPH_STRING_LEN) {
        throw new Error(`${fieldName} exceeds maximum length (${MAX_GRAPH_STRING_LEN})`);
    }
    if (value.includes('\0')) {
        throw new Error(`${fieldName} must not contain NUL bytes`);
    }
    return value;
}

function assertOptionalStringArray(
    value: unknown,
    fieldName: string
): string[] | undefined {
    if (value === undefined || value === null) {
        return undefined;
    }
    if (!Array.isArray(value)) {
        throw new Error(`${fieldName} must be an array of strings`);
    }
    if (value.length > MAX_NODE_LIST_ITEMS) {
        throw new Error(`${fieldName} exceeds maximum length (${MAX_NODE_LIST_ITEMS})`);
    }
    return value.map((item, idx) => assertBoundedString(item, `${fieldName}[${idx}]`));
}

/**
 * Validate and normalize parsed `codegraph.json` data (`P3`), enforcing array shapes,
 * element object types, string length bounds, and finite non-negative token counts.
 */
export function parseAndValidateCodeGraph(raw: unknown): CodeGraph {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
        throw new Error('codegraph.json root must be a JSON object');
    }
    const candidate = raw as Record<string, unknown>;
    if (!Array.isArray(candidate.nodes) || !Array.isArray(candidate.edges)) {
        throw new Error('codegraph.json must contain "nodes" and "edges" arrays');
    }
    if (candidate.nodes.length > MAX_GRAPH_NODES) {
        throw new Error(`codegraph.json nodes exceed maximum count (${MAX_GRAPH_NODES})`);
    }
    if (candidate.edges.length > MAX_GRAPH_EDGES) {
        throw new Error(`codegraph.json edges exceed maximum count (${MAX_GRAPH_EDGES})`);
    }

    const nodes: GraphNode[] = candidate.nodes.map((rawNode: unknown, idx: number) => {
        if (!rawNode || typeof rawNode !== 'object' || Array.isArray(rawNode)) {
            throw new Error(`nodes[${idx}] must be an object`);
        }
        const n = rawNode as Record<string, unknown>;
        const id = assertBoundedString(n.id, `nodes[${idx}].id`);
        const label = assertBoundedString(n.label, `nodes[${idx}].label`);
        const kind = assertBoundedString(n.kind, `nodes[${idx}].kind`);
        if (
            typeof n.tokens !== 'number' ||
            !Number.isFinite(n.tokens) ||
            n.tokens < 0 ||
            n.tokens > MAX_NODE_TOKENS
        ) {
            throw new Error(
                `nodes[${idx}].tokens must be a finite number between 0 and ${MAX_NODE_TOKENS}`
            );
        }
        const node: GraphNode = {
            id,
            label,
            kind,
            tokens: Math.floor(n.tokens),
        };
        if (n.path !== undefined && n.path !== null) {
            node.path = assertBoundedString(n.path, `nodes[${idx}].path`);
        }
        if (n.fusion_group !== undefined && n.fusion_group !== null) {
            node.fusion_group = assertBoundedString(
                n.fusion_group,
                `nodes[${idx}].fusion_group`
            );
        }
        const children = assertOptionalStringArray(n.children, `nodes[${idx}].children`);
        if (children !== undefined) {
            node.children = children;
        }
        const deps = assertOptionalStringArray(n.deps, `nodes[${idx}].deps`);
        if (deps !== undefined) {
            node.deps = deps;
        }
        return node;
    });

    const edges: GraphEdge[] = candidate.edges.map((rawEdge: unknown, idx: number) => {
        if (!rawEdge || typeof rawEdge !== 'object' || Array.isArray(rawEdge)) {
            throw new Error(`edges[${idx}] must be an object`);
        }
        const e = rawEdge as Record<string, unknown>;
        return {
            source: assertBoundedString(e.source, `edges[${idx}].source`),
            target: assertBoundedString(e.target, `edges[${idx}].target`),
            kind: assertBoundedString(e.kind, `edges[${idx}].kind`),
        };
    });

    return { nodes, edges };
}

export type ActionType =
    | 'inspect'
    | 'read_full'
    | 'read_skeleton'
    | 'alter'
    | 'build_new'
    | 'verify'
    | 'test'
    | 'ship'
    | 'git_diff';

export interface Action {
    type: ActionType;
    label: string;
    tokenCost: number;
    description: string;
}

export class ContextManager {
    private contextNodes: Map<string, GraphNode> = new Map();
    private totalBudget: number;
    private graph: CodeGraph | null = null;
    private onChangeCallbacks: Array<() => void> = [];

    constructor(totalBudget: number = 1_000_000) {
        this.totalBudget = totalBudget;
    }

    setGraph(graph: CodeGraph): void {
        this.graph = graph;
    }

    getGraph(): CodeGraph | null {
        return this.graph;
    }

    findNode(nodeId: string): GraphNode | undefined {
        return this.graph?.nodes.find(n => n.id === nodeId);
    }

    addToContext(nodeId: string): boolean {
        if (this.contextNodes.has(nodeId)) {
            return false;
        }
        const node = this.findNode(nodeId);
        if (!node) {
            return false;
        }
        const used = this.getUsedTokens();
        if (used + node.tokens > this.totalBudget) {
            return false;
        }
        this.contextNodes.set(nodeId, node);
        this.notifyChange();
        return true;
    }

    removeFromContext(nodeId: string): boolean {
        const removed = this.contextNodes.delete(nodeId);
        if (removed) {
            this.notifyChange();
        }
        return removed;
    }

    clearContext(): void {
        this.contextNodes.clear();
        this.notifyChange();
    }

    isInContext(nodeId: string): boolean {
        return this.contextNodes.has(nodeId);
    }

    getUsedTokens(): number {
        let total = 0;
        for (const node of this.contextNodes.values()) {
            total += node.tokens;
        }
        return total;
    }

    getTokenBudget(): { used: number; total: number; percent: number } {
        const used = this.getUsedTokens();
        return {
            used,
            total: this.totalBudget,
            percent: this.totalBudget > 0 ? (used / this.totalBudget) * 100 : 0,
        };
    }

    getContextNodes(): GraphNode[] {
        return Array.from(this.contextNodes.values());
    }

    getContextNodeIds(): string[] {
        return Array.from(this.contextNodes.keys());
    }

    suggestActions(nodeId: string): Action[] {
        const node = this.findNode(nodeId);
        if (!node) {
            return [];
        }

        const t = node.tokens;
        const actions: Action[] = [
            {
                type: 'inspect',
                label: 'Inspect',
                tokenCost: Math.ceil(t * 0.1),
                description: 'View summary: signature, deps, doc comment',
            },
            {
                type: 'read_skeleton',
                label: 'Read Skeleton',
                tokenCost: Math.ceil(t * 0.3),
                description: 'Type signatures and structure without bodies',
            },
            {
                type: 'read_full',
                label: 'Read Full',
                tokenCost: t,
                description: 'Full source code',
            },
            {
                type: 'alter',
                label: 'Alter',
                tokenCost: Math.ceil(t * 1.5),
                description: 'Modify this component (read + write + verify)',
            },
            {
                type: 'build_new',
                label: 'Build New',
                tokenCost: Math.ceil(t * 0.5),
                description: 'Create a new sibling component',
            },
            {
                type: 'verify',
                label: 'Verify',
                tokenCost: Math.ceil(t * 0.2),
                description: 'Run clippy/check on this module',
            },
            {
                type: 'test',
                label: 'Test',
                tokenCost: Math.ceil(t * 0.4),
                description: 'Run tests for this component',
            },
            {
                type: 'ship',
                label: 'Ship',
                tokenCost: Math.ceil(t * 0.1),
                description: 'Stage, commit, push changes',
            },
            {
                type: 'git_diff',
                label: 'Git Diff',
                tokenCost: Math.ceil(t * 0.2),
                description: 'Show uncommitted changes',
            },
        ];

        return actions;
    }

    onChange(callback: () => void): void {
        this.onChangeCallbacks.push(callback);
    }

    private notifyChange(): void {
        for (const cb of this.onChangeCallbacks) {
            cb();
        }
    }
}
