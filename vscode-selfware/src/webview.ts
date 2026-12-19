import type * as vscode from 'vscode';
import type { CodeGraph } from './contextManager';
import { buildCsp, makeNonce, serializeForHtmlScript } from './htmlSafe';

export function getWebviewContent(
    webview: vscode.Webview,
    graph: CodeGraph,
    contextNodeIds: string[],
    budget: { used: number; total: number; percent: number }
): string {
    return renderWebviewHtml(webview.cspSource, makeNonce(), graph, contextNodeIds, budget);
}

/**
 * Build the Code Map HTML. The graph comes from a workspace `codegraph.json`
 * (untrusted), so it is never interpolated as script source: it is embedded
 * as an escaped `application/json` data block and read with `JSON.parse`,
 * validated for structural shape/bounds, and protected by a strict nonce CSP.
 */
export function renderWebviewHtml(
    cspSource: string,
    nonce: string,
    graph: CodeGraph,
    contextNodeIds: string[],
    budget: { used: number; total: number; percent: number }
): string {
    const dataJson = serializeForHtmlScript({ graph, contextNodeIds, budget });
    const csp = buildCsp(cspSource, nonce);

    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8"/>
<meta http-equiv="Content-Security-Policy" content="${csp}"/>
<meta name="viewport" content="width=device-width, initial-scale=1.0"/>
<style nonce="${nonce}">
* { margin: 0; padding: 0; box-sizing: border-box; }
body { background: #1e1e1e; color: #ccc; font-family: -apple-system, BlinkMacSystemFont, sans-serif; overflow: hidden; }
.sr-only { position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; overflow: hidden; clip: rect(0, 0, 0, 0); white-space: nowrap; border: 0; }
#budget-bar { height: 28px; background: #252526; display: flex; align-items: center; padding: 0 12px; font-size: 12px; gap: 8px; }
#budget-fill { height: 6px; border-radius: 3px; transition: width 0.3s; }
#budget-track { flex: 1; height: 6px; background: #3c3c3c; border-radius: 3px; position: relative; }
#budget-text { white-space: nowrap; min-width: 120px; text-align: right; }
#search-bar { height: 32px; background: #252526; display: flex; align-items: center; padding: 0 12px; gap: 8px; border-bottom: 1px solid #3c3c3c; }
#search-bar input { background: #3c3c3c; border: 1px solid #555; color: #eee; padding: 2px 8px; border-radius: 3px; font-size: 12px; width: 240px; outline: none; }
#search-bar input:focus, #search-bar input:focus-visible { border-color: #4fc1ff; outline: 2px solid #4fc1ff; outline-offset: 1px; }
#kbd-hint { font-size: 11px; color: #999; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
#canvas-wrap { position: relative; width: 100%; height: calc(100vh - 60px); }
canvas { display: block; width: 100%; height: 100%; outline: none; }
canvas:focus, canvas:focus-visible { outline: 2px solid #4fc1ff; outline-offset: -2px; box-shadow: inset 0 0 0 2px #4fc1ff; }
#detail { position: absolute; top: 8px; right: 8px; width: 260px; background: #252526; border: 1px solid #3c3c3c; border-radius: 6px; padding: 12px; font-size: 12px; display: none; max-height: calc(100vh - 80px); overflow-y: auto; }
#detail h3 { color: #eee; margin-bottom: 6px; font-size: 14px; }
#detail .kind { color: #888; margin-bottom: 8px; }
#detail .tokens { color: #4ec9b0; margin-bottom: 10px; }
#detail .actions { display: flex; flex-direction: column; gap: 4px; }
#detail .action-btn { width: 100%; background: #333; border: 1px solid #555; color: #ccc; padding: 4px 8px; border-radius: 3px; cursor: pointer; text-align: left; font-size: 11px; font-family: inherit; }
#detail .action-btn:hover { background: #007acc; color: #fff; border-color: #007acc; }
#detail .action-btn:focus, #detail .action-btn:focus-visible { outline: 2px solid #4fc1ff; outline-offset: 1px; border-color: #4fc1ff; background: #094771; color: #fff; }
#detail .action-cost { color: #aaa; float: right; }
#ctx-menu { position: absolute; background: #252526; border: 1px solid #3c3c3c; border-radius: 4px; padding: 4px 0; display: none; z-index: 10; min-width: 160px; }
#ctx-menu button { display: block; width: 100%; background: transparent; border: none; color: #ccc; text-align: left; padding: 4px 16px; font-size: 12px; font-family: inherit; cursor: pointer; }
#ctx-menu button:hover, #ctx-menu button:focus, #ctx-menu button:focus-visible { background: #007acc; color: #fff; outline: 2px solid #4fc1ff; outline-offset: -2px; }
@media (prefers-reduced-motion: reduce) {
  *, *::before, *::after { transition: none !important; animation: none !important; }
}
</style>
</head>
<body>
<div id="budget-bar" role="region" aria-label="Context token budget">
  <span>Context:</span>
  <div id="budget-track"><div id="budget-fill"></div></div>
  <span id="budget-text"></span>
</div>
<div id="search-bar">
  <input id="search" type="text" aria-label="Filter code graph nodes" placeholder="Search nodes..." />
  <span id="kbd-hint">Keys: Arrows navigate, Enter/Space select, +/-/0 zoom, Esc clear</span>
</div>
<div id="a11y-status" class="sr-only" role="status" aria-live="polite"></div>
<div id="canvas-wrap">
  <canvas id="graph" tabindex="0" role="application" aria-label="Code Map graph. Use Arrow keys to traverse nodes, Enter or Space to select and inspect, Plus or Minus to zoom, 0 to reset view, Escape to clear selection."></canvas>
  <div id="detail" role="region" aria-label="Selected component details"></div>
  <div id="ctx-menu" role="menu" aria-label="Node context actions"></div>
</div>
<script type="application/json" id="selfware-data" nonce="${nonce}">${dataJson}</script>
<script nonce="${nonce}">
(function() {
const vscode = acquireVsCodeApi();
const MAX_STR_LEN = 4096;
const MAX_NODES = 50000;
const MAX_EDGES = 200000;
const MAX_TOKENS = 100000000;

function safeParseInitial() {
  try {
    const el = document.getElementById('selfware-data');
    const parsed = JSON.parse((el && el.textContent) || '{}');
    return (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) ? parsed : {};
  } catch (_err) {
    return {};
  }
}

function cleanStr(val) {
  if (typeof val !== 'string') return null;
  if (val.length === 0 || val.length > MAX_STR_LEN || val.indexOf('\\0') !== -1) return null;
  return val;
}

function normalizeNode(raw) {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const id = cleanStr(raw.id);
  const label = cleanStr(raw.label);
  const kind = cleanStr(raw.kind);
  if (!id || !label || !kind) return null;
  const rawTokens = Number(raw.tokens);
  const tokens = (Number.isFinite(rawTokens) && rawTokens >= 0)
    ? Math.min(MAX_TOKENS, Math.floor(rawTokens))
    : 0;
  const path = cleanStr(raw.path) || undefined;
  const fusion_group = cleanStr(raw.fusion_group) || undefined;
  return { id: id, label: label, kind: kind, tokens: tokens, path: path, fusion_group: fusion_group };
}

function normalizeEdge(raw) {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const source = cleanStr(raw.source);
  const target = cleanStr(raw.target);
  const kind = cleanStr(raw.kind);
  if (!source || !target || !kind) return null;
  return { source: source, target: target, kind: kind };
}

function normalizeIdList(raw) {
  if (!Array.isArray(raw)) return [];
  const out = [];
  for (let i = 0; i < raw.length && out.length < MAX_NODES; i++) {
    const s = cleanStr(raw[i]);
    if (s) out.push(s);
  }
  return out;
}

function normalizeBudget(raw) {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { used: 0, total: 0, percent: 0 };
  }
  const used = Number.isFinite(Number(raw.used)) && Number(raw.used) >= 0 ? Number(raw.used) : 0;
  const total = Number.isFinite(Number(raw.total)) && Number(raw.total) >= 0 ? Number(raw.total) : 0;
  const percent = total > 0 ? (used / total * 100) : 0;
  return { used: used, total: total, percent: percent };
}

const initial = safeParseInitial();
const rawGraph = (initial.graph && typeof initial.graph === 'object' && !Array.isArray(initial.graph))
  ? initial.graph
  : {};
const rawNodes = Array.isArray(rawGraph.nodes) ? rawGraph.nodes.slice(0, MAX_NODES) : [];
const rawEdges = Array.isArray(rawGraph.edges) ? rawGraph.edges.slice(0, MAX_EDGES) : [];

const nodes = [];
for (let i = 0; i < rawNodes.length; i++) {
  const n = normalizeNode(rawNodes[i]);
  if (n) nodes.push(n);
}
const edges = [];
for (let i = 0; i < rawEdges.length; i++) {
  const e = normalizeEdge(rawEdges[i]);
  if (e) edges.push(e);
}

let contextIds = new Set(normalizeIdList(initial.contextNodeIds));
let budget = normalizeBudget(initial.budget);

const KIND_COLORS = {
  module: '#4a9eff', file: '#4ec9b0', struct: '#e5a34b',
  function: '#9e9e9e', trait: '#c586c0', impl: '#569cd6',
  enum: '#dcdcaa', default: '#888'
};
const FUSION_BORDERS = { binary: '#e5c244', trinary: '#e5a34b', quaternary: '#e54b4b' };

const canvas = document.getElementById('graph');
const ctx = canvas.getContext('2d');
const statusEl = document.getElementById('a11y-status');
const detailEl = document.getElementById('detail');
const ctxMenuEl = document.getElementById('ctx-menu');

let W = 800, H = 600, dpr = 1;
let camX = 0, camY = 0, zoom = 1;
let dragging = false, dragStartX = 0, dragStartY = 0, camStartX = 0, camStartY = 0;
let selectedNode = null, focusedNode = null, hoveredNode = null, searchFilter = '';
let dragNode = null;
let canvasHasFocus = false;

// Deterministic golden-angle initial positions so static / reduced-motion layout is reproducible
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));
const sim = nodes.map((n, i) => {
  const radius = 36 * Math.sqrt(i + 1);
  const theta = i * GOLDEN_ANGLE;
  return {
    x: Math.cos(theta) * radius,
    y: Math.sin(theta) * radius,
    vx: 0,
    vy: 0,
    r: Math.max(6, Math.min(30, Math.sqrt(n.tokens / 50))),
    node: n,
    index: i
  };
});
const nodeMap = new Map();
sim.forEach(s => nodeMap.set(s.node.id, s));

function announce(text) {
  if (statusEl) statusEl.textContent = text;
}

const motionQuery = (typeof window.matchMedia === 'function')
  ? window.matchMedia('(prefers-reduced-motion: reduce)')
  : null;
let reducedMotion = Boolean(motionQuery && motionQuery.matches);
let rafId = null;
let simAlpha = 1;

function resize() {
  dpr = window.devicePixelRatio || 1;
  const parent = canvas.parentElement;
  W = (parent && parent.clientWidth) ? parent.clientWidth : 800;
  H = (parent && parent.clientHeight) ? parent.clientHeight : 600;
  canvas.width = W * dpr;
  canvas.height = H * dpr;
  canvas.style.width = W + 'px';
  canvas.style.height = H + 'px';
  draw();
}

function stepPhysics() {
  if (simAlpha < 0.001) { simAlpha = 0; return; }
  simAlpha *= 0.995;
  for (let i = 0; i < sim.length; i++) {
    for (let j = i + 1; j < sim.length; j++) {
      let dx = sim[j].x - sim[i].x, dy = sim[j].y - sim[i].y;
      let d2 = dx * dx + dy * dy;
      if (d2 < 1) d2 = 1;
      let f = 800 / d2 * simAlpha;
      let fx = dx / Math.sqrt(d2) * f, fy = dy / Math.sqrt(d2) * f;
      sim[i].vx -= fx; sim[i].vy -= fy;
      sim[j].vx += fx; sim[j].vy += fy;
    }
  }
  for (const e of edges) {
    const a = nodeMap.get(e.source), b = nodeMap.get(e.target);
    if (!a || !b) continue;
    let dx = b.x - a.x, dy = b.y - a.y;
    let d = Math.sqrt(dx * dx + dy * dy);
    if (d < 1) d = 1;
    let f = (d - 80) * 0.005 * simAlpha;
    let fx = dx / d * f, fy = dy / d * f;
    a.vx += fx; a.vy += fy;
    b.vx -= fx; b.vy -= fy;
  }
  for (const s of sim) {
    s.vx -= s.x * 0.001 * simAlpha;
    s.vy -= s.y * 0.001 * simAlpha;
    s.vx *= 0.9; s.vy *= 0.9;
    if (s !== dragNode) { s.x += s.vx; s.y += s.vy; }
  }
}

function settleStaticLayout() {
  const steps = Math.min(180, Math.max(40, sim.length * 4));
  for (let k = 0; k < steps && simAlpha >= 0.001; k++) {
    stepPhysics();
  }
  for (const s of sim) {
    s.vx = 0;
    s.vy = 0;
  }
  simAlpha = 0;
}

function cancelAnimationLoop() {
  if (rafId !== null && typeof cancelAnimationFrame === 'function') {
    cancelAnimationFrame(rafId);
  }
  rafId = null;
}

function toScreen(x, y) {
  return [(x - camX) * zoom + W / 2, (y - camY) * zoom + H / 2];
}
function toWorld(sx, sy) {
  return [(sx - W / 2) / zoom + camX, (sy - H / 2) / zoom + camY];
}

function matchesFilter(n) {
  if (!searchFilter) return true;
  const q = searchFilter.toLowerCase();
  return n.id.toLowerCase().includes(q) || n.label.toLowerCase().includes(q) ||
         Boolean(n.path && n.path.toLowerCase().includes(q));
}

function visibleSimNodes() {
  return sim.filter(s => matchesFilter(s.node));
}

function ensureNodeInView(s) {
  if (!s) return;
  const [sx, sy] = toScreen(s.x, s.y);
  const margin = 48;
  if (sx < margin || sx > W - margin || sy < margin || sy > H - margin) {
    camX = s.x;
    camY = s.y;
  }
}

function draw() {
  if (!ctx) return;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, W, H);
  ctx.lineWidth = 1;
  for (const e of edges) {
    const a = nodeMap.get(e.source), b = nodeMap.get(e.target);
    if (!a || !b) continue;
    if (searchFilter && !matchesFilter(a.node) && !matchesFilter(b.node)) continue;
    const [x1, y1] = toScreen(a.x, a.y);
    const [x2, y2] = toScreen(b.x, b.y);
    ctx.strokeStyle = e.kind === 'contains' ? '#444' : '#335';
    ctx.globalAlpha = 0.4;
    ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
  }
  ctx.globalAlpha = 1;
  for (const s of sim) {
    if (searchFilter && !matchesFilter(s.node)) continue;
    const [sx, sy] = toScreen(s.x, s.y);
    const r = s.r * zoom;
    if (sx + r < 0 || sx - r > W || sy + r < 0 || sy - r > H) continue;
    if (contextIds.has(s.node.id) && !reducedMotion) {
      ctx.shadowColor = '#007acc';
      ctx.shadowBlur = 16 * zoom;
    }
    const fg = s.node.fusion_group;
    if (fg && FUSION_BORDERS[fg]) {
      ctx.beginPath(); ctx.arc(sx, sy, r + 3 * zoom, 0, Math.PI * 2);
      ctx.strokeStyle = FUSION_BORDERS[fg]; ctx.lineWidth = 2 * zoom; ctx.stroke();
    }
    ctx.beginPath(); ctx.arc(sx, sy, r, 0, Math.PI * 2);
    ctx.fillStyle = KIND_COLORS[s.node.kind] || KIND_COLORS.default;
    ctx.fill();
    ctx.shadowColor = 'transparent'; ctx.shadowBlur = 0;
    if (zoom > 0.5 && r > 4) {
      ctx.fillStyle = '#eee'; ctx.font = Math.max(8, Math.min(12, r * 0.8)) + 'px sans-serif';
      ctx.textAlign = 'center'; ctx.textBaseline = 'top';
      ctx.fillText(s.node.label, sx, sy + r + 2);
    }
    if (selectedNode === s) {
      ctx.beginPath(); ctx.arc(sx, sy, r + 2 * zoom, 0, Math.PI * 2);
      ctx.strokeStyle = '#fff'; ctx.lineWidth = 2; ctx.stroke();
    }
    if (focusedNode === s && canvasHasFocus) {
      ctx.save();
      if (typeof ctx.setLineDash === 'function') ctx.setLineDash([4, 3]);
      ctx.beginPath(); ctx.arc(sx, sy, r + 5 * zoom, 0, Math.PI * 2);
      ctx.strokeStyle = '#4fc1ff'; ctx.lineWidth = 2; ctx.stroke();
      ctx.restore();
    }
    ctx.globalAlpha = 1;
  }
}

function loop() {
  rafId = null;
  if (reducedMotion) {
    draw();
    return;
  }
  stepPhysics();
  draw();
  if (simAlpha >= 0.001 || dragNode) {
    rafId = requestAnimationFrame(loop);
  }
}

function requestRender(wakePhysics) {
  if (reducedMotion) {
    cancelAnimationLoop();
    draw();
    return;
  }
  if (wakePhysics) {
    simAlpha = Math.max(simAlpha, 0.3);
  }
  if (simAlpha >= 0.001 || dragNode) {
    if (rafId === null) {
      rafId = requestAnimationFrame(loop);
    }
  } else {
    draw();
  }
}

function onReducedMotionChange(ev) {
  reducedMotion = Boolean(ev && ev.matches);
  if (reducedMotion) {
    cancelAnimationLoop();
    settleStaticLayout();
    draw();
  } else {
    requestRender(false);
  }
}
if (motionQuery) {
  if (typeof motionQuery.addEventListener === 'function') {
    motionQuery.addEventListener('change', onReducedMotionChange);
  } else if (typeof motionQuery.addListener === 'function') {
    motionQuery.addListener(onReducedMotionChange);
  }
}

function hitTest(mx, my) {
  const [wx, wy] = toWorld(mx, my);
  let best = null, bestD = Infinity;
  for (const s of sim) {
    if (searchFilter && !matchesFilter(s.node)) continue;
    const dx = s.x - wx, dy = s.y - wy;
    const d = Math.sqrt(dx * dx + dy * dy);
    if (d < s.r / zoom + 4 && d < bestD) { best = s; bestD = d; }
  }
  return best;
}

function fmtTokens(t) {
  t = Number(t);
  if (!Number.isFinite(t) || t < 0) t = 0;
  if (t >= 1000) return (t / 1000).toFixed(1) + 'k';
  return '' + t;
}

function updateBudgetBar() {
  const fill = document.getElementById('budget-fill');
  const text = document.getElementById('budget-text');
  const pct = budget.total > 0 ? (budget.used / budget.total * 100) : 0;
  fill.style.width = Math.min(100, Math.max(0, pct)) + '%';
  fill.style.background = pct > 90 ? '#e54b4b' : pct > 70 ? '#e5a34b' : '#4ec9b0';
  text.textContent = fmtTokens(budget.used) + ' / ' + fmtTokens(budget.total) + ' tokens';
}
updateBudgetBar();

function esc(s) { const e = document.createElement('span'); e.textContent = String(s ?? ''); return e.innerHTML; }

function hideDetail() {
  detailEl.style.display = 'none';
  detailEl.innerHTML = '';
}

function hideContextMenu() {
  ctxMenuEl.style.display = 'none';
  ctxMenuEl.innerHTML = '';
}

function showDetail(s) {
  const n = s.node;
  const inCtx = contextIds.has(n.id);
  const actions = [
    { type: 'inspect', label: 'Inspect', cost: Math.ceil(n.tokens * 0.1) },
    { type: 'read_skeleton', label: 'Read Skeleton', cost: Math.ceil(n.tokens * 0.3) },
    { type: 'read_full', label: 'Read Full', cost: n.tokens },
    { type: 'alter', label: 'Alter', cost: Math.ceil(n.tokens * 1.5) },
    { type: 'build_new', label: 'Build New', cost: Math.ceil(n.tokens * 0.5) },
    { type: 'verify', label: 'Verify', cost: Math.ceil(n.tokens * 0.2) },
    { type: 'test', label: 'Test', cost: Math.ceil(n.tokens * 0.4) },
    { type: 'ship', label: 'Ship', cost: Math.ceil(n.tokens * 0.1) },
    { type: 'git_diff', label: 'Git Diff', cost: Math.ceil(n.tokens * 0.2) },
  ];
  let html = '<h3>' + esc(n.label) + '</h3>';
  html += '<div class="kind">' + esc(n.kind) + (n.path ? ' &mdash; ' + esc(n.path) : '') + '</div>';
  html += '<div class="tokens">' + fmtTokens(n.tokens) + ' tokens' +
    (n.fusion_group ? ' &bull; ' + esc(n.fusion_group) + ' fusion' : '') + '</div>';
  html += '<div class="actions">';
  if (!inCtx) {
    html += '<button type="button" class="action-btn" data-act="ctx_add">Add to Context<span class="action-cost">' + fmtTokens(n.tokens) + '</span></button>';
  } else {
    html += '<button type="button" class="action-btn" data-act="ctx_remove">Remove from Context</button>';
  }
  for (const a of actions) {
    html += '<button type="button" class="action-btn" data-act="' + a.type + '">' + a.label +
      '<span class="action-cost">' + fmtTokens(a.cost) + '</span></button>';
  }
  html += '</div>';
  detailEl.innerHTML = html;
  detailEl.style.display = 'block';
  detailEl.querySelectorAll('.action-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const act = btn.getAttribute('data-act');
      vscode.postMessage({ type: 'action', action: act, nodeId: n.id });
    });
  });
}

function traverseFocusByDirection(dirX, dirY, fallbackStep) {
  const candidates = visibleSimNodes();
  if (candidates.length === 0) return null;
  if (!focusedNode || !matchesFilter(focusedNode.node)) {
    return candidates[0];
  }
  let best = null;
  let bestScore = Infinity;
  for (const c of candidates) {
    if (c === focusedNode) continue;
    const dx = c.x - focusedNode.x;
    const dy = c.y - focusedNode.y;
    const dist = Math.sqrt(dx * dx + dy * dy);
    if (dist < 0.0001) continue;
    const proj = (dx * dirX + dy * dirY) / dist;
    if (proj <= 0.15) continue;
    const perp = Math.abs(dx * (-dirY) + dy * dirX);
    const score = dist + perp * 0.85;
    if (score < bestScore) {
      bestScore = score;
      best = c;
    }
  }
  if (best) return best;
  const idx = candidates.indexOf(focusedNode);
  const nextIdx = ((idx < 0 ? 0 : idx) + fallbackStep + candidates.length) % candidates.length;
  return candidates[nextIdx];
}

canvas.addEventListener('focus', () => {
  canvasHasFocus = true;
  if (!focusedNode) {
    const vis = visibleSimNodes();
    if (vis.length > 0) {
      focusedNode = selectedNode && matchesFilter(selectedNode.node) ? selectedNode : vis[0];
      announce('Focused ' + focusedNode.node.label + ' (' + focusedNode.node.kind + ')');
    }
  }
  draw();
});
canvas.addEventListener('blur', () => {
  canvasHasFocus = false;
  draw();
});

canvas.addEventListener('keydown', e => {
  const key = e.key;
  if (key === 'ArrowRight' || key === 'ArrowLeft' || key === 'ArrowDown' || key === 'ArrowUp') {
    e.preventDefault();
    const dirX = key === 'ArrowRight' ? 1 : key === 'ArrowLeft' ? -1 : 0;
    const dirY = key === 'ArrowDown' ? 1 : key === 'ArrowUp' ? -1 : 0;
    const step = (key === 'ArrowRight' || key === 'ArrowDown') ? 1 : -1;
    const next = traverseFocusByDirection(dirX, dirY, step);
    if (next) {
      focusedNode = next;
      ensureNodeInView(next);
      announce('Focused ' + next.node.label + ', ' + next.node.kind + ', ' + fmtTokens(next.node.tokens) + ' tokens');
      draw();
    }
    return;
  }
  if (key === 'Enter' || key === ' ') {
    e.preventDefault();
    if (!focusedNode) {
      const vis = visibleSimNodes();
      if (vis.length > 0) focusedNode = vis[0];
    }
    if (focusedNode) {
      const alreadySelected = (selectedNode === focusedNode && detailEl.style.display === 'block');
      selectedNode = focusedNode;
      showDetail(focusedNode);
      announce('Selected ' + focusedNode.node.label + ' (' + fmtTokens(focusedNode.node.tokens) + ' tokens)');
      if (alreadySelected && key === 'Enter') {
        const firstBtn = detailEl.querySelector('.action-btn');
        if (firstBtn && typeof firstBtn.focus === 'function') firstBtn.focus();
      }
      draw();
    }
    return;
  }
  if (key === 'Escape') {
    e.preventDefault();
    hideContextMenu();
    if (selectedNode || focusedNode || detailEl.style.display === 'block') {
      selectedNode = null;
      focusedNode = null;
      hideDetail();
      announce('Cleared selection');
    } else {
      camX = 0; camY = 0; zoom = 1;
      announce('Reset graph view');
    }
    draw();
    return;
  }
  if (key === '+' || key === '=') {
    e.preventDefault();
    zoom = Math.max(0.1, Math.min(5, zoom * 1.15));
    announce('Zoom ' + Math.round(zoom * 100) + '%');
    draw();
    return;
  }
  if (key === '-' || key === '_') {
    e.preventDefault();
    zoom = Math.max(0.1, Math.min(5, zoom / 1.15));
    announce('Zoom ' + Math.round(zoom * 100) + '%');
    draw();
    return;
  }
  if (key === '0') {
    e.preventDefault();
    camX = 0; camY = 0; zoom = 1;
    announce('Reset zoom to 100%');
    draw();
  }
});

detailEl.addEventListener('keydown', e => {
  if (e.key === 'Escape') {
    e.preventDefault();
    hideDetail();
    selectedNode = null;
    if (typeof canvas.focus === 'function') canvas.focus();
    announce('Closed detail panel');
    draw();
  }
});

ctxMenuEl.addEventListener('keydown', e => {
  if (e.key === 'Escape') {
    e.preventDefault();
    hideContextMenu();
    if (typeof canvas.focus === 'function') canvas.focus();
  }
});

// Pointer input handling
canvas.addEventListener('mousedown', e => {
  if (typeof canvas.focus === 'function') canvas.focus();
  const hit = hitTest(e.offsetX, e.offsetY);
  if (e.button === 0) {
    if (hit) {
      dragNode = hit;
      focusedNode = hit;
      requestRender(!reducedMotion);
    } else {
      dragging = true;
      dragStartX = e.offsetX; dragStartY = e.offsetY;
      camStartX = camX; camStartY = camY;
    }
  }
});
canvas.addEventListener('mousemove', e => {
  if (dragNode) {
    const [wx, wy] = toWorld(e.offsetX, e.offsetY);
    dragNode.x = wx; dragNode.y = wy;
    dragNode.vx = 0; dragNode.vy = 0;
    requestRender(!reducedMotion);
  } else if (dragging) {
    camX = camStartX - (e.offsetX - dragStartX) / zoom;
    camY = camStartY - (e.offsetY - dragStartY) / zoom;
    draw();
  }
});
canvas.addEventListener('mouseup', e => {
  if (dragNode && !dragging) {
    const hit = hitTest(e.offsetX, e.offsetY);
    if (hit === dragNode) {
      selectedNode = hit;
      focusedNode = hit;
      showDetail(hit);
      draw();
    }
  }
  dragNode = null; dragging = false;
});
canvas.addEventListener('wheel', e => {
  e.preventDefault();
  const f = e.deltaY > 0 ? 0.9 : 1.1;
  zoom = Math.max(0.1, Math.min(5, zoom * f));
  draw();
}, { passive: false });
canvas.addEventListener('contextmenu', e => {
  e.preventDefault();
  const hit = hitTest(e.offsetX, e.offsetY);
  if (!hit) { hideContextMenu(); return; }
  const inCtx = contextIds.has(hit.node.id);
  ctxMenuEl.innerHTML = inCtx
    ? '<button type="button" role="menuitem" data-act="ctx_remove">Remove from Context</button>'
    : '<button type="button" role="menuitem" data-act="ctx_add">Add to Context (' + fmtTokens(hit.node.tokens) + ' tokens)</button>';
  ctxMenuEl.style.left = e.offsetX + 'px'; ctxMenuEl.style.top = e.offsetY + 'px';
  ctxMenuEl.style.display = 'block';
  ctxMenuEl.querySelectorAll('button').forEach(btn => {
    btn.addEventListener('click', () => {
      vscode.postMessage({ type: 'action', action: btn.getAttribute('data-act'), nodeId: hit.node.id });
      hideContextMenu();
    });
  });
});
document.addEventListener('click', () => { hideContextMenu(); });

document.getElementById('search').addEventListener('input', e => {
  searchFilter = String((e.target && e.target.value) || '');
  if (focusedNode && !matchesFilter(focusedNode.node)) {
    const vis = visibleSimNodes();
    focusedNode = vis.length > 0 ? vis[0] : null;
  }
  draw();
});

window.addEventListener('message', e => {
  const msg = e && e.data;
  if (msg && msg.type === 'updateContext') {
    contextIds = new Set(normalizeIdList(msg.contextNodeIds));
    budget = normalizeBudget(msg.budget);
    updateBudgetBar();
    if (selectedNode) showDetail(selectedNode);
    draw();
  }
});

window.addEventListener('resize', resize);
if (reducedMotion) {
  settleStaticLayout();
}
resize();
if (!reducedMotion) {
  requestRender(true);
}
})();
</script>
</body>
</html>`;
}
