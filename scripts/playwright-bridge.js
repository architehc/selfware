#!/usr/bin/env node
// Playwright Bridge for Selfware
//
// A long-running Node.js process that accepts JSON commands on stdin
// and returns results on stdout. Uses newline-delimited JSON (NDJSON).
//
// Protocol: Each line on stdin is a JSON object with fields:
//   { "id": <number>, "action": <string>, ...params }
// Each line on stdout is a JSON response:
//   { "id": <number>, "success": <bool>, "result": <any>, "error": <string|null> }
//
// Lifecycle:
//   - The bridge launches a Playwright browser on first use (lazy init).
//   - It maintains multiple pages (tabs) indexed from 0.
//   - The "shutdown" action closes everything and exits.

const readline = require('readline');
const fs = require('fs');
const path = require('path');
const dns = require('dns').promises;
const net = require('net');
const { fileURLToPath } = require('url');

let browser = null;
let context = null;
let pages = [];
let currentTabIndex = 0;
let sessionTaintedReason = null;
const allowedLocalOrigins = new WeakMap();
const pendingFileDescriptors = new WeakMap();

const MAX_PAGES = 5;
const DEFAULT_TIMEOUT = 30000;
const NAV_RATE_LIMIT_MS = 1000;
let lastNavTime = 0;

// ---- Helpers ----

function respond(id, success, result, error) {
  const resp = JSON.stringify({ id, success, result: result ?? null, error: error ?? null });
  process.stdout.write(resp + '\n');
}

async function ensureBrowser() {
  if (browser) return;
  let pw;
  try {
    pw = require('playwright');
  } catch (_) {
    try {
      pw = require('playwright-core');
    } catch (_) {
      throw new Error('Playwright not installed. Run: npm install playwright');
    }
  }
  const executablePath =
    process.env.SELFWARE_PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH ||
    process.env.SELFWARE_CHROME_EXECUTABLE_PATH;
  const launchOptions = {
    headless: true,
    // Keep in step with CHROMIUM_PROXY_ARGS in src/tools/browser.rs. QUIC and
    // WebRTC ICE (STUN/TURN) use UDP that an HTTP proxy never sees, so QUIC is
    // off and WebRTC may only use the proxy.
    args: [
      '--disable-quic',
      '--proxy-bypass-list=<-loopback>',
      '--force-webrtc-ip-handling-policy=disable_non_proxied_udp',
    ],
  };
  if (process.env.SELFWARE_BROWSER_PROXY) {
    launchOptions.proxy = { server: process.env.SELFWARE_BROWSER_PROXY };
  }
  if (executablePath && fs.existsSync(executablePath)) {
    launchOptions.executablePath = executablePath;
  }
  browser = await pw.chromium.launch(launchOptions);
  // Service workers can hide requests from route interception. Blocking them
  // keeps every browser-initiated HTTP request inside the policy hook below;
  // the Rust connection proxy independently checks the resolved destination.
  context = await browser.newContext({ serviceWorkers: 'block' });
  await context.route('**/*', enforceRequestPolicy);
  await installContextWebSocketPolicy(context);
  const page = await context.newPage();
  await installWebSocketPolicy(page);
  pages = [page];
  currentTabIndex = 0;
}

function workspaceRoot() {
  return process.env.SELFWARE_WORKSPACE_ROOT || process.cwd();
}

function applyCommandWorkspaceRoot(cmd) {
  if (cmd && typeof cmd.selfware_workspace_root === 'string' && cmd.selfware_workspace_root.length > 0) {
    process.env.SELFWARE_WORKSPACE_ROOT = cmd.selfware_workspace_root;
  }
}

function isSensitiveWorkspacePath(relativePath) {
  if (!relativePath || typeof relativePath !== 'string') return false;
  const segments = relativePath.split(/[\\/]+/).filter(Boolean);
  for (const seg of segments) {
    const lower = seg.toLowerCase();
    if (
      lower === '.git' ||
      lower === '.selfware' ||
      lower === '.claude' ||
      lower === '.codex' ||
      lower === '.agents' ||
      lower === '.qwen' ||
      lower === '.superpowers' ||
      lower === '.ssh' ||
      lower === '.aws' ||
      lower === '.gnupg' ||
      lower === '.kube' ||
      lower === '.docker' ||
      lower === '.azure' ||
      lower === '.env' ||
      lower.startsWith('.env.') ||
      lower.endsWith('.pem') ||
      lower.endsWith('.key') ||
      lower === 'id_rsa' ||
      lower === 'id_ed25519'
    ) {
      return true;
    }
  }
  return false;
}

function isWorkspaceFileUrl(url) {
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== 'file:') return false;
    // Resolve both paths through the filesystem. A lexical prefix check lets
    // `workspace/link -> /etc` escape the workspace, and hand-decoding URL
    // pathnames mishandles Windows drive/UNC forms.
    const targetPath = fs.realpathSync(fileURLToPath(parsed));
    const rawTarget = fileURLToPath(parsed);
    const lstat = fs.lstatSync(rawTarget);
    if (lstat.isSymbolicLink() || lstat.isDirectory() || !lstat.isFile()) {
      return false;
    }
    const stat = fs.statSync(targetPath);
    if (stat.isDirectory() || !stat.isFile()) {
      return false;
    }
    if (stat.nlink !== 1) {
      return false;
    }
    const root = fs.realpathSync(workspaceRoot());
    const relative = path.relative(root, targetPath);
    const inWorkspace = relative === '' ||
      (relative !== '..' && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative));
    if (!inWorkspace) return false;
    const rawRelative = path.relative(workspaceRoot(), rawTarget);
    if (isSensitiveWorkspacePath(relative) || isSensitiveWorkspacePath(rawRelative)) {
      return false;
    }
    return true;
  } catch (_) {
    return false;
  }
}

function currentPage() {
  if (sessionTaintedReason) {
    throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
  }
  if (pages.length === 0) throw new Error('No pages open');
  if (currentTabIndex < 0 || currentTabIndex >= pages.length) {
    throw new Error(`Invalid tab index ${currentTabIndex}, have ${pages.length} tabs`);
  }
  return pages[currentTabIndex];
}

async function enforceNavRateLimit() {
  const now = Date.now();
  const elapsed = now - lastNavTime;
  if (elapsed < NAV_RATE_LIMIT_MS) {
    await new Promise(resolve => setTimeout(resolve, NAV_RATE_LIMIT_MS - elapsed));
  }
  lastNavTime = Date.now();
}

function validateUrl(url) {
  if (!url || typeof url !== 'string') throw new Error('URL is required');
  const parsed = new URL(url);
  if (parsed.protocol === 'file:') {
    if (!isWorkspaceFileUrl(url)) {
      throw new Error('file:// URLs are allowed only inside the current workspace');
    }
    return;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new Error(`Unsupported URL scheme: ${parsed.protocol}`);
  }
  // Block common private IPs unless SELFWARE_ALLOW_PRIVATE_NETWORK=1
  if (process.env.SELFWARE_ALLOW_PRIVATE_NETWORK !== '1') {
    const host = normalizeHost(parsed.hostname);
    if (isTrustedLocalHost(host)) return;
    if (net.isIP(host) && isPrivateAddress(host)) {
      throw new Error(`Blocked request to private/internal address: ${host}`);
    }
  }
}

function normalizeHost(host) {
  return host.replace(/^\[/, '').replace(/\]$/, '').replace(/\.$/, '').toLowerCase();
}

function isTrustedLocalHost(host) {
  host = normalizeHost(host);
  if (host === 'localhost' || host.endsWith('.localhost')) return true;
  if (net.isIPv4(host)) {
    return host.split('.')[0] === '127' || host === '0.0.0.0';
  }
  return net.isIPv6(host) && (host === '::1' || host === '::');
}

function mappedIpv4Address(address) {
  address = normalizeHost(address);
  if (!net.isIPv6(address)) return null;

  // WHATWG URL parsing canonicalizes dotted IPv4-in-IPv6 literals such as
  // `::ffff:169.254.169.254` to `::ffff:a9fe:a9fe`. Canonicalize every IPv6
  // input the same way, then reconstruct the embedded IPv4 bytes from all
  // transition/translation prefixes: IPv4-mapped (`::ffff:x:y`),
  // IPv4-compatible (`::x:y`), SIIT (`::ffff:0:x:y`), Well-Known/Local-Use
  // NAT64 (`64:ff9b::x:y`, `64:ff9b:1:…:x:y`), and 6to4 (`2002:x:y::`).
  let canonical;
  try {
    canonical = normalizeHost(new URL(`http://[${address}]/`).hostname);
  } catch (_) {
    return null;
  }
  if (canonical === '::' || canonical === '::1') return null;

  const toDotted = (hiHex, loHex) => {
    const high = Number.parseInt(hiHex, 16);
    const low = Number.parseInt(loHex, 16);
    return `${high >>> 8}.${high & 0xff}.${low >>> 8}.${low & 0xff}`;
  };

  let m = /^(?:::ffff:(?:0:)?|::|64:ff9b::|64:ff9b:1:(?:[0-9a-f]{1,4}:){0,3}:?)([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(canonical);
  if (m) return toDotted(m[1], m[2]);

  m = /^2002:([0-9a-f]{1,4}):([0-9a-f]{1,4})(?::|$)/.exec(canonical);
  if (m) return toDotted(m[1], m[2]);

  return null;
}

function isPrivateAddress(address) {
  address = normalizeHost(address);
  address = mappedIpv4Address(address) || address;
  if (net.isIPv4(address)) {
    const octets = address.split('.').map(Number);
    return octets[0] === 0 || octets[0] === 10 || octets[0] === 127 ||
      (octets[0] === 100 && octets[1] >= 64 && octets[1] <= 127) ||
      (octets[0] === 169 && octets[1] === 254) ||
      (octets[0] === 172 && octets[1] >= 16 && octets[1] <= 31) ||
      (octets[0] === 192 && octets[1] === 0 && octets[2] === 2) ||
      (octets[0] === 192 && octets[1] === 168) ||
      (octets[0] === 198 && octets[1] === 51 && octets[2] === 100) ||
      (octets[0] === 203 && octets[1] === 0 && octets[2] === 113) ||
      octets[0] >= 224;
  }
  if (net.isIPv6(address)) {
    return address === '::' || address === '::1' ||
      address.startsWith('fc') || address.startsWith('fd') ||
      /^fe[89ab]/.test(address) || address.startsWith('ff');
  }
  return false;
}

function isLoopbackOrUnspecified(address) {
  address = normalizeHost(address);
  address = mappedIpv4Address(address) || address;
  return address === '::' || address === '::1' || address === '0.0.0.0' ||
    (net.isIPv4(address) && address.startsWith('127.'));
}

function sameLocalAuthority(parsed, allowedOrigin) {
  if (!allowedOrigin || !isTrustedLocalHost(parsed.hostname)) return false;
  try {
    const allowed = new URL(allowedOrigin);
    const port = parsed.port || (parsed.protocol === 'https:' || parsed.protocol === 'wss:' ? '443' : '80');
    const allowedPort = allowed.port || (allowed.protocol === 'https:' ? '443' : '80');
    return normalizeHost(parsed.hostname) === normalizeHost(allowed.hostname) && port === allowedPort;
  } catch (_) {
    return false;
  }
}

async function enforceRequestPolicy(route) {
  const request = route.request();
  let parsed;
  try {
    parsed = new URL(request.url());
  } catch (_) {
    await route.abort('blockedbyclient');
    return;
  }

  let page = null;
  let reqFrame = null;
  try {
    reqFrame = typeof request.frame === 'function' ? request.frame() : null;
    page = reqFrame ? reqFrame.page() : null;
  } catch (_) {
    // Worker requests have no page-scoped localhost authorization.
  }
  const isMainFrame = Boolean(page && reqFrame && reqFrame === page.mainFrame());
  let allowedOrigin = (page && isMainFrame) ? allowedLocalOrigins.get(page) : null;
  // Once the main frame leaves the explicitly authorized local authority,
  // revoke that exception before the new document can issue subrequests.
  if (page && allowedOrigin && request.isNavigationRequest() &&
      isMainFrame && !sameLocalAuthority(parsed, allowedOrigin)) {
    allowedLocalOrigins.delete(page);
    allowedOrigin = null;
  } else if (page && allowedOrigin && !request.isNavigationRequest()) {
    try {
      const mainUrl = new URL(page.mainFrame().url());
      if (!sameLocalAuthority(mainUrl, allowedOrigin)) {
        allowedLocalOrigins.delete(page);
        allowedOrigin = null;
      }
    } catch (_) {
      allowedLocalOrigins.delete(page);
      allowedOrigin = null;
    }
  }

  // The Rust side validates model-authored goto/new_tab calls, but links,
  // redirects, history traversal, reloads, frames, popups, and page.evaluate
  // can all initiate a later navigation without another tool-level URL check.
  // Apply the workspace boundary to every file request at the browser choke
  // point. All other non-network schemes are unsupported and fail closed.
  if (parsed.protocol === 'file:') {
    if (!isWorkspaceFileUrl(parsed.href)) {
      await route.abort('blockedbyclient');
      return;
    }
    if (typeof route.fulfill === 'function') {
      const desc = (page && isMainFrame && request.isNavigationRequest())
        ? consumePendingFileDescriptor(page, parsed.href)
        : null;
      if (!desc) {
        await route.abort('blockedbyclient');
        return;
      }
      await route.fulfill({
        status: 200,
        contentType: desc.contentType,
        body: desc.body,
      });
      return;
    }
    if (!isMainFrame || !request.isNavigationRequest()) {
      await route.abort('blockedbyclient');
      return;
    }
    await route.continue();
    return;
  }
  if (!['http:', 'https:', 'ws:', 'wss:'].includes(parsed.protocol)) {
    await route.abort('blockedbyclient');
    return;
  }

  if (process.env.SELFWARE_ALLOW_PRIVATE_NETWORK === '1') {
    await route.continue();
    return;
  }
  if (!await networkTargetAllowed(parsed, allowedOrigin)) {
    await route.abort('blockedbyclient');
    return;
  }
  await route.continue();
}

async function networkTargetAllowed(parsed, allowedOrigin) {
  if (process.env.SELFWARE_ALLOW_PRIVATE_NETWORK === '1') return true;
  const explicitLocal = sameLocalAuthority(parsed, allowedOrigin);
  let addresses;
  if (net.isIP(normalizeHost(parsed.hostname))) {
    addresses = [{ address: normalizeHost(parsed.hostname) }];
  } else {
    try {
      addresses = await dns.lookup(normalizeHost(parsed.hostname), { all: true, verbatim: true });
    } catch (_) {
      return false;
    }
  }
  return addresses.length > 0 && !addresses.some(({ address }) =>
    isPrivateAddress(address) && !(explicitLocal && isLoopbackOrUnspecified(address)));
}

async function routeWebSocketWithPolicy(webSocket, allowedOrigin) {
  let parsed;
  try {
    parsed = new URL(webSocket.url());
  } catch (_) {
    await webSocket.close({ code: 1008, reason: 'Invalid WebSocket URL' });
    return;
  }
  if (!await networkTargetAllowed(parsed, allowedOrigin)) {
    await webSocket.close({ code: 1008, reason: 'Blocked by network policy' });
    return;
  }
  webSocket.connectToServer();
}

async function installContextWebSocketPolicy(browserContext) {
  // This fallback is registered before any page exists, so popups and any
  // other untracked pages cannot reuse a local proxy authority. Tracked pages
  // install a more specific page route below; Playwright gives page routes
  // precedence over context routes.
  if (typeof browserContext.routeWebSocket !== 'function') {
    throw new Error('page_control requires Playwright with routeWebSocket support');
  }
  await browserContext.routeWebSocket('**/*', webSocket =>
    routeWebSocketWithPolicy(webSocket, null));
}

async function installWebSocketPolicy(page) {
  // A per-page WebSocket route prevents a public tab from reusing a local
  // authority that another tab authorized in the connection proxy.
  // Fail closed on old Playwright rather than losing that isolation boundary.
  if (typeof page.routeWebSocket !== 'function') {
    throw new Error('page_control requires Playwright with page.routeWebSocket support');
  }
  if (typeof page.on === 'function') {
    page.on('framenavigated', frame => {
      try {
        if (frame !== page.mainFrame()) return;
        const allowed = allowedLocalOrigins.get(page);
        if (!allowed) return;
        const current = new URL(frame.url());
        if (!sameLocalAuthority(current, allowed)) {
          allowedLocalOrigins.delete(page);
        }
      } catch (_) {
        allowedLocalOrigins.delete(page);
      }
    });
  }
  await page.routeWebSocket('**/*', webSocket => {
    let allowedOrigin = allowedLocalOrigins.get(page) || null;
    if (allowedOrigin) {
      try {
        const mainUrl = new URL(page.mainFrame().url());
        if (!sameLocalAuthority(mainUrl, allowedOrigin)) {
          allowedLocalOrigins.delete(page);
          allowedOrigin = null;
        }
      } catch (_) {
        allowedLocalOrigins.delete(page);
        allowedOrigin = null;
      }
    }
    return routeWebSocketWithPolicy(webSocket, allowedOrigin);
  });
}

function applyLocalAuthorization(page, cmd) {
  if (typeof cmd.selfware_allowed_local_origin === 'string') {
    allowedLocalOrigins.set(page, cmd.selfware_allowed_local_origin);
  } else {
    allowedLocalOrigins.delete(page);
  }
}

function normalizeFileDescriptorUrl(rawUrl) {
  const parsed = new URL(rawUrl);
  parsed.hash = '';
  return parsed.href;
}

function armPendingFileDescriptor(page, cmd, targetUrl) {
  const parsed = new URL(targetUrl);
  if (parsed.protocol !== 'file:') {
    pendingFileDescriptors.delete(page);
    return false;
  }
  if (
    typeof cmd.file_descriptor_body_base64 !== 'string' ||
    typeof cmd.file_descriptor_mime !== 'string' ||
    !cmd.file_descriptor_mime ||
    typeof cmd.file_descriptor_url !== 'string'
  ) {
    pendingFileDescriptors.delete(page);
    throw new Error('Refusing file:// navigation without verified Rust file descriptor');
  }
  const expectedUrl = normalizeFileDescriptorUrl(targetUrl);
  const descriptorUrl = normalizeFileDescriptorUrl(cmd.file_descriptor_url);
  if (descriptorUrl !== expectedUrl) {
    pendingFileDescriptors.delete(page);
    throw new Error(
      `Refusing file:// navigation: descriptor URL '${descriptorUrl}' does not match '${expectedUrl}'`
    );
  }
  const body = Buffer.from(cmd.file_descriptor_body_base64, 'base64');
  pendingFileDescriptors.set(page, {
    url: expectedUrl,
    contentType: cmd.file_descriptor_mime,
    body,
    consumed: false,
  });
  return true;
}

function consumePendingFileDescriptor(page, requestUrl) {
  if (!page) return null;
  const entry = pendingFileDescriptors.get(page);
  if (!entry || entry.consumed) return null;
  let normalizedReq;
  try {
    normalizedReq = normalizeFileDescriptorUrl(requestUrl);
  } catch (_) {
    return null;
  }
  if (entry.url !== normalizedReq) {
    return null;
  }
  entry.consumed = true;
  pendingFileDescriptors.delete(page);
  return entry;
}

function isBlankPageUrl(rawUrl) {
  return rawUrl === 'about:blank';
}

async function replacePoisonedPage(page, causeMessage) {
  const idx = pages.indexOf(page);
  let closeErr = null;
  if (typeof page.close === 'function') {
    try {
      await page.close();
    } catch (err) {
      closeErr = err;
    }
  } else {
    closeErr = new Error('page.close is unavailable');
  }

  if (closeErr) {
    if (idx !== -1) {
      pages.splice(idx, 1);
      if (currentTabIndex >= pages.length) {
        currentTabIndex = Math.max(0, pages.length - 1);
      }
    }
    sessionTaintedReason =
      `Failed to reset or close disallowed page (${causeMessage}; close failed: ${closeErr.message || closeErr})`;
    throw new Error(sessionTaintedReason);
  }

  if (context && typeof context.newPage === 'function') {
    try {
      const replacement = await context.newPage();
      await installWebSocketPolicy(replacement);
      if (idx !== -1) {
        pages[idx] = replacement;
      } else {
        pages.push(replacement);
        currentTabIndex = pages.length - 1;
      }
      const initialRepUrl = typeof replacement.url === 'function' ? replacement.url() : '';
      if (!isBlankPageUrl(initialRepUrl)) {
        await replacement.goto('about:blank');
      }
      const verifiedRepUrl = typeof replacement.url === 'function' ? replacement.url() : '';
      if (!isBlankPageUrl(verifiedRepUrl)) {
        throw new Error(`replacement page remained at '${verifiedRepUrl}'`);
      }
      return replacement;
    } catch (recreateErr) {
      if (idx !== -1) {
        pages.splice(idx, 1);
        if (currentTabIndex >= pages.length) {
          currentTabIndex = Math.max(0, pages.length - 1);
        }
      }
      sessionTaintedReason =
        `Closed disallowed page (${causeMessage}), and opening replacement blank page failed: ${recreateErr.message || recreateErr}`;
      throw new Error(sessionTaintedReason);
    }
  }

  if (idx !== -1) {
    pages.splice(idx, 1);
    if (currentTabIndex >= pages.length) {
      currentTabIndex = Math.max(0, pages.length - 1);
    }
  }
  return null;
}

async function resetPageToBlank(page) {
  if (!page) {
    if (sessionTaintedReason) {
      throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
    }
    throw new Error('No active page to reset');
  }
  allowedLocalOrigins.delete(page);
  pendingFileDescriptors.delete(page);
  let lastErr = null;
  if (typeof page.goto === 'function') {
    for (let attempt = 0; attempt < 2; attempt++) {
      try {
        await page.goto('about:blank');
        const afterUrl = typeof page.url === 'function' ? page.url() : '';
        if (isBlankPageUrl(afterUrl)) {
          return page;
        }
        lastErr = new Error(`page.url() remained '${afterUrl}' after goto('about:blank')`);
      } catch (err) {
        lastErr = err;
      }
    }
  } else {
    lastErr = new Error('page.goto is unavailable');
  }
  const reason = lastErr ? (lastErr.message || String(lastErr)) : 'goto about:blank failed';
  return replacePoisonedPage(page, reason);
}

async function isAllowedDocumentUrl(rawUrl, page) {
  if (!rawUrl || rawUrl === 'about:blank' || rawUrl === 'about:srcdoc') {
    return true;
  }
  let parsed;
  try {
    parsed = new URL(rawUrl);
  } catch (_) {
    return false;
  }
  if (parsed.protocol === 'file:') {
    return isWorkspaceFileUrl(parsed.href);
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    return false;
  }
  const allowedOrigin = page ? (allowedLocalOrigins.get(page) || null) : null;
  return networkTargetAllowed(parsed, allowedOrigin);
}

async function assertAllowedPageState(page) {
  if (sessionTaintedReason) {
    throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
  }
  if (!page) throw new Error('No active page');
  if (typeof page.url !== 'function') {
    await resetPageToBlank(page);
    throw new Error('Blocked page action: page.url() is unavailable');
  }
  const mainUrl = page.url();
  const mainAllowed = await isAllowedDocumentUrl(mainUrl, page);
  const frames = typeof page.frames === 'function' ? page.frames() : [];
  let disallowedFrameUrl = null;
  for (const frame of frames) {
    const frameUrl = frame && typeof frame.url === 'function' ? frame.url() : '';
    if (!await isAllowedDocumentUrl(frameUrl, page) && disallowedFrameUrl === null) {
      disallowedFrameUrl = frameUrl;
    }
  }
  if (!mainAllowed || disallowedFrameUrl !== null) {
    const cleanPage = await resetPageToBlank(page);
    if (cleanPage && (typeof cleanPage.url !== 'function' || !isBlankPageUrl(cleanPage.url()))) {
      sessionTaintedReason = `Page remained on '${typeof cleanPage.url === 'function' ? cleanPage.url() : '<unknown>'}' after reset`;
      throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
    }
    if (!mainAllowed) {
      throw new Error(`Blocked page action on disallowed URL: ${mainUrl}`);
    }
    throw new Error(`Blocked page action on disallowed frame URL: ${disallowedFrameUrl}`);
  }
}

async function runGuardedPageAction(page, fn) {
  try {
    const out = await fn();
    await assertAllowedPageState(page);
    return out;
  } catch (err) {
    if (!sessionTaintedReason && page) {
      let needsReset = false;
      try {
        const curUrl = typeof page.url === 'function' ? page.url() : '';
        if (!await isAllowedDocumentUrl(curUrl, page)) {
          needsReset = true;
        } else {
          const frames = typeof page.frames === 'function' ? page.frames() : [];
          for (const frame of frames) {
            const fUrl = frame && typeof frame.url === 'function' ? frame.url() : '';
            if (!await isAllowedDocumentUrl(fUrl, page)) {
              needsReset = true;
              break;
            }
          }
        }
      } catch (_) {
        needsReset = true;
      }
      if (needsReset) {
        await resetPageToBlank(page);
      }
    }
    throw err;
  }
}

// ---- Action handlers ----

const handlers = {
  // -- Navigation --
  async goto(cmd) {
    validateUrl(cmd.url);
    await enforceNavRateLimit();
    const page = currentPage();
    applyLocalAuthorization(page, cmd);
    armPendingFileDescriptor(page, cmd, cmd.url);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    let response;
    try {
      response = await runGuardedPageAction(page, () =>
        page.goto(cmd.url, {
          timeout,
          waitUntil: cmd.wait_until || 'load',
        })
      );
    } finally {
      pendingFileDescriptors.delete(page);
    }
    return {
      url: currentPage().url(),
      status: response ? response.status() : null,
      ok: response ? response.ok() : null,
    };
  },

  async back(_cmd) {
    const page = currentPage();
    await runGuardedPageAction(page, () => page.goBack({ timeout: DEFAULT_TIMEOUT }));
    return { url: currentPage().url() };
  },

  async forward(_cmd) {
    const page = currentPage();
    await runGuardedPageAction(page, () => page.goForward({ timeout: DEFAULT_TIMEOUT }));
    return { url: currentPage().url() };
  },

  async reload(cmd) {
    const page = currentPage();
    const curUrl = typeof page.url === 'function' ? page.url() : '';
    if (curUrl.startsWith('file:')) {
      armPendingFileDescriptor(page, cmd, curUrl);
    } else {
      pendingFileDescriptors.delete(page);
    }
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    try {
      await runGuardedPageAction(page, () => page.reload({ timeout }));
    } finally {
      pendingFileDescriptors.delete(page);
    }
    return { url: currentPage().url() };
  },

  async wait_for(cmd) {
    const page = currentPage();
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    if (cmd.selector) {
      await runGuardedPageAction(page, () =>
        page.waitForSelector(cmd.selector, { timeout, state: cmd.state || 'visible' })
      );
      return { waited_for: 'selector', selector: cmd.selector, url: currentPage().url() };
    } else if (cmd.url) {
      await runGuardedPageAction(page, () => page.waitForURL(cmd.url, { timeout }));
      return { waited_for: 'url', waited_url: cmd.url, url: currentPage().url() };
    } else if (cmd.load_state) {
      await runGuardedPageAction(page, () => page.waitForLoadState(cmd.load_state, { timeout }));
      return { waited_for: 'load_state', state: cmd.load_state, url: currentPage().url() };
    } else {
      throw new Error('wait_for requires selector, url, or load_state');
    }
  },

  // -- Interaction --
  async click(cmd) {
    if (!cmd.selector) throw new Error('selector is required for click');
    const page = currentPage();
    await assertAllowedPageState(page);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    await runGuardedPageAction(page, () =>
      page.click(cmd.selector, {
        timeout,
        button: cmd.button || 'left',
        clickCount: cmd.click_count || 1,
      })
    );
    return { clicked: cmd.selector, url: currentPage().url() };
  },

  async type(cmd) {
    if (!cmd.selector) throw new Error('selector is required for type');
    if (cmd.text == null) throw new Error('text is required for type');
    const page = currentPage();
    await assertAllowedPageState(page);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    await runGuardedPageAction(page, () =>
      page.type(cmd.selector, cmd.text, { timeout, delay: cmd.delay || 0 })
    );
    return { typed: cmd.text, into: cmd.selector, url: currentPage().url() };
  },

  async fill(cmd) {
    if (!cmd.selector) throw new Error('selector is required for fill');
    if (cmd.text == null) throw new Error('text is required for fill');
    const page = currentPage();
    await assertAllowedPageState(page);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    await runGuardedPageAction(page, () => page.fill(cmd.selector, cmd.text, { timeout }));
    return { filled: cmd.selector, with: cmd.text, url: currentPage().url() };
  },

  async select(cmd) {
    if (!cmd.selector) throw new Error('selector is required for select');
    if (cmd.value == null && cmd.values == null) throw new Error('value or values is required for select');
    const page = currentPage();
    await assertAllowedPageState(page);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    const values = cmd.values || [cmd.value];
    const selected = await runGuardedPageAction(page, () =>
      page.selectOption(cmd.selector, values, { timeout })
    );
    return { selected, selector: cmd.selector, url: currentPage().url() };
  },

  async check(cmd) {
    if (!cmd.selector) throw new Error('selector is required for check');
    const page = currentPage();
    await assertAllowedPageState(page);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    await runGuardedPageAction(page, () => page.check(cmd.selector, { timeout }));
    return { checked: cmd.selector, url: currentPage().url() };
  },

  async uncheck(cmd) {
    if (!cmd.selector) throw new Error('selector is required for uncheck');
    const page = currentPage();
    await assertAllowedPageState(page);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    await runGuardedPageAction(page, () => page.uncheck(cmd.selector, { timeout }));
    return { unchecked: cmd.selector, url: currentPage().url() };
  },

  async hover(cmd) {
    if (!cmd.selector) throw new Error('selector is required for hover');
    const page = currentPage();
    await assertAllowedPageState(page);
    const timeout = cmd.timeout_ms || DEFAULT_TIMEOUT;
    await runGuardedPageAction(page, () => page.hover(cmd.selector, { timeout }));
    return { hovered: cmd.selector, url: currentPage().url() };
  },

  async press(cmd) {
    if (!cmd.key) throw new Error('key is required for press');
    const page = currentPage();
    await assertAllowedPageState(page);
    await runGuardedPageAction(page, () => {
      if (cmd.selector) {
        return page.press(cmd.selector, cmd.key, { timeout: cmd.timeout_ms || DEFAULT_TIMEOUT });
      }
      return page.keyboard.press(cmd.key);
    });
    return { pressed: cmd.key, url: currentPage().url() };
  },

  // -- Content extraction --
  async text(cmd) {
    if (!cmd.selector) throw new Error('selector is required for text');
    const page = currentPage();
    await assertAllowedPageState(page);
    if (cmd.all) {
      const elements = await page.locator(cmd.selector).allTextContents();
      return { texts: elements, count: elements.length, url: page.url() };
    }
    const text = await page.textContent(cmd.selector, { timeout: cmd.timeout_ms || DEFAULT_TIMEOUT });
    return { text, url: page.url() };
  },

  async html(cmd) {
    if (!cmd.selector) throw new Error('selector is required for html');
    const page = currentPage();
    await assertAllowedPageState(page);
    if (cmd.outer) {
      const html = await page.locator(cmd.selector).first().evaluate(el => el.outerHTML);
      return { html, url: page.url() };
    }
    const html = await page.innerHTML(cmd.selector, { timeout: cmd.timeout_ms || DEFAULT_TIMEOUT });
    return { html, url: page.url() };
  },

  async attribute(cmd) {
    if (!cmd.selector) throw new Error('selector is required for attribute');
    if (!cmd.name) throw new Error('name is required for attribute');
    const page = currentPage();
    await assertAllowedPageState(page);
    const value = await page.getAttribute(cmd.selector, cmd.name, {
      timeout: cmd.timeout_ms || DEFAULT_TIMEOUT,
    });
    return { attribute: cmd.name, value, url: page.url() };
  },

  async value(cmd) {
    if (!cmd.selector) throw new Error('selector is required for value');
    const page = currentPage();
    await assertAllowedPageState(page);
    const val = await page.inputValue(cmd.selector, {
      timeout: cmd.timeout_ms || DEFAULT_TIMEOUT,
    });
    return { value: val, url: page.url() };
  },

  async count(cmd) {
    if (!cmd.selector) throw new Error('selector is required for count');
    const page = currentPage();
    await assertAllowedPageState(page);
    const count = await page.locator(cmd.selector).count();
    return { count, selector: cmd.selector, url: page.url() };
  },

  async visible(cmd) {
    if (!cmd.selector) throw new Error('selector is required for visible');
    const page = currentPage();
    await assertAllowedPageState(page);
    const visible = await page.isVisible(cmd.selector);
    return { visible, selector: cmd.selector, url: page.url() };
  },

  // -- Page info --
  async title(_cmd) {
    const page = currentPage();
    await assertAllowedPageState(page);
    const title = await page.title();
    return { title, url: page.url() };
  },

  async url(_cmd) {
    const page = currentPage();
    await assertAllowedPageState(page);
    return { url: page.url() };
  },

  async screenshot(cmd) {
    const page = currentPage();
    await assertAllowedPageState(page);
    const opts = {};
    if (cmd.path) opts.path = cmd.path;
    if (cmd.full_page) opts.fullPage = true;
    const buffer = cmd.selector
      ? await page.locator(cmd.selector).screenshot(opts)
      : await page.screenshot(opts);
    if (!buffer || buffer.length === 0) {
      throw new Error('Screenshot capture produced empty 0-byte buffer');
    }
    return {
      path: cmd.path || null,
      size: buffer.length,
      base64: cmd.path ? null : buffer.toString('base64'),
      url: page.url(),
    };
  },

  async pdf(cmd) {
    const page = currentPage();
    await assertAllowedPageState(page);
    const opts = {};
    if (cmd.path) opts.path = cmd.path;
    if (cmd.format) opts.format = cmd.format;
    const buffer = await page.pdf(opts);
    if (!buffer || buffer.length === 0) {
      throw new Error('PDF capture produced empty 0-byte buffer');
    }
    return {
      path: cmd.path || null,
      size: buffer.length,
      url: page.url(),
    };
  },

  // -- JavaScript --
  async evaluate(cmd) {
    if (cmd.expression == null) throw new Error('expression is required for evaluate');
    const page = currentPage();
    await assertAllowedPageState(page);
    const result = await runGuardedPageAction(page, () => page.evaluate(cmd.expression));
    return { result, url: currentPage().url() };
  },

  async evaluate_handle(cmd) {
    if (cmd.expression == null) throw new Error('expression is required for evaluate_handle');
    const page = currentPage();
    await assertAllowedPageState(page);
    const json = await runGuardedPageAction(page, async () => {
      const handle = await page.evaluateHandle(cmd.expression);
      const val = await handle.jsonValue().catch(() => '<non-serializable>');
      await handle.dispose();
      return val;
    });
    return { result: json, url: currentPage().url() };
  },

  // -- Multi-tab --
  async new_tab(cmd) {
    if (sessionTaintedReason) {
      throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
    }
    if (pages.length >= MAX_PAGES) {
      throw new Error(`Maximum ${MAX_PAGES} tabs reached`);
    }
    const page = await context.newPage();
    await installWebSocketPolicy(page);
    pages.push(page);
    currentTabIndex = pages.length - 1;
    if (cmd.url) {
      try {
        validateUrl(cmd.url);
        armPendingFileDescriptor(page, cmd, cmd.url);
      } catch (err) {
        pendingFileDescriptors.delete(page);
        await resetPageToBlank(page);
        throw err;
      }
      applyLocalAuthorization(page, cmd);
      await enforceNavRateLimit();
      try {
        await runGuardedPageAction(page, () =>
          page.goto(cmd.url, { timeout: cmd.timeout_ms || DEFAULT_TIMEOUT })
        );
      } finally {
        pendingFileDescriptors.delete(page);
      }
    }
    return { tab_index: currentTabIndex, total_tabs: pages.length, url: currentPage().url() };
  },

  async switch_tab(cmd) {
    if (cmd.tab_index == null) throw new Error('tab_index is required for switch_tab');
    if (cmd.tab_index < 0 || cmd.tab_index >= pages.length) {
      throw new Error(`tab_index ${cmd.tab_index} out of range [0, ${pages.length - 1}]`);
    }
    currentTabIndex = cmd.tab_index;
    const page = currentPage();
    await assertAllowedPageState(page);
    return { tab_index: currentTabIndex, url: page.url() };
  },

  async close_tab(_cmd) {
    if (pages.length <= 1) throw new Error('Cannot close the last tab');
    const page = pages[currentTabIndex];
    await page.close();
    pages.splice(currentTabIndex, 1);
    if (currentTabIndex >= pages.length) currentTabIndex = pages.length - 1;
    return { closed: true, tab_index: currentTabIndex, total_tabs: pages.length, url: currentPage().url() };
  },

  async list_tabs(_cmd) {
    const tabs = pages.map((p, i) => ({
      index: i,
      url: p.url(),
      active: i === currentTabIndex,
    }));
    return { tabs, current: currentTabIndex, url: currentPage().url() };
  },

  async reset_blank(_cmd) {
    if (sessionTaintedReason) {
      throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
    }
    if (pages.length === 0) {
      if (context && typeof context.newPage === 'function') {
        const fresh = await context.newPage();
        await installWebSocketPolicy(fresh);
        pages = [fresh];
        currentTabIndex = 0;
        const freshUrl = typeof fresh.url === 'function' ? fresh.url() : '';
        if (!isBlankPageUrl(freshUrl)) {
          await fresh.goto('about:blank');
        }
        if (typeof fresh.url !== 'function' || !isBlankPageUrl(fresh.url())) {
          sessionTaintedReason = 'reset_blank could not create a blank page';
          throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
        }
        return { url: fresh.url() };
      }
      throw new Error('No pages open to reset');
    }
    const targetIdx = Math.min(Math.max(currentTabIndex, 0), pages.length - 1);
    const page = pages[targetIdx];
    const clean = await resetPageToBlank(page);
    const finalUrl = clean
      ? (typeof clean.url === 'function' ? clean.url() : '')
      : (pages.length > 0 && typeof currentPage().url === 'function' ? currentPage().url() : 'about:blank');
    if (!isBlankPageUrl(finalUrl)) {
      sessionTaintedReason = `reset_blank left page at '${finalUrl}'`;
      throw new Error(`Playwright session tainted: ${sessionTaintedReason}`);
    }
    return { url: finalUrl };
  },

  // -- Lifecycle --
  async shutdown(_cmd) {
    sessionTaintedReason = null;
    if (browser) {
      await browser.close().catch(() => {});
      browser = null;
      context = null;
      pages = [];
    }
    return { shutdown: true };
  },
};

// ---- Main loop ----

function startBridgeProtocol() {
  const rl = readline.createInterface({ input: process.stdin, terminal: false });

  rl.on('line', async (line) => {
    let cmd;
    try {
      cmd = JSON.parse(line);
    } catch (e) {
      respond(null, false, null, `Invalid JSON: ${e.message}`);
      return;
    }

    const id = cmd.id ?? null;
    const action = cmd.action;

    if (!action) {
      respond(id, false, null, 'Missing "action" field');
      return;
    }

    const handler = handlers[action];
    if (!handler) {
      respond(id, false, null, `Unknown action: ${action}`);
      return;
    }

    try {
      applyCommandWorkspaceRoot(cmd);
      // Lazy-init browser on first real action (not shutdown)
      if (action !== 'shutdown') {
        await ensureBrowser();
      }
      const result = await handler(cmd);
      respond(id, true, result, null);
    } catch (e) {
      respond(id, false, null, e.message || String(e));
    }

    // Exit after shutdown
    if (action === 'shutdown') {
      process.exit(0);
    }
  });

  rl.on('close', async () => {
    if (browser) {
      await browser.close().catch(() => {});
    }
    process.exit(0);
  });

  // Handle unexpected errors only in the bridge process. Importing the pure
  // policy helpers in a test must not replace the test runner's handlers.
  process.on('uncaughtException', (err) => {
    respond(null, false, null, `Uncaught exception: ${err.message}`);
  });

  process.on('unhandledRejection', (err) => {
    respond(null, false, null, `Unhandled rejection: ${err}`);
  });
}

if (require.main === module) {
  startBridgeProtocol();
}

module.exports = {
  applyCommandWorkspaceRoot,
  assertAllowedPageState,
  enforceRequestPolicy,
  handlers,
  isWorkspaceFileUrl,
  resetPageToBlank,
  validateUrl,
  _setTestPages(testPages, activeIdx = 0, testContext = null) {
    pages = testPages;
    currentTabIndex = activeIdx;
    context = testContext;
    sessionTaintedReason = null;
  },
};
