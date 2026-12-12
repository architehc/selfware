const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const { pathToFileURL } = require('node:url');

const {
  applyCommandWorkspaceRoot,
  assertAllowedPageState,
  enforceRequestPolicy,
  handlers,
  isWorkspaceFileUrl,
  validateUrl,
  _setTestPages,
} = require('../playwright-bridge.js');

function fakeNavigationRoute(url) {
  const calls = [];
  const page = {};
  const frame = { page: () => page };
  page.mainFrame = () => frame;
  return {
    calls,
    request() {
      return {
        url: () => url,
        frame: () => frame,
        isNavigationRequest: () => true,
      };
    },
    async abort(reason) {
      calls.push(['abort', reason]);
    },
    async continue() {
      calls.push(['continue']);
    },
  };
}

async function withWorkspaceFixture(callback) {
  const fixture = fs.mkdtempSync(path.join(os.tmpdir(), 'selfware-bridge-policy-'));
  const workspace = path.join(fixture, 'workspace');
  const outside = path.join(fixture, 'outside.txt');
  fs.mkdirSync(workspace);
  fs.writeFileSync(path.join(workspace, 'index.html'), '<a href="../outside.txt">escape</a>');
  fs.writeFileSync(outside, 'outside workspace');
  const previousRoot = process.env.SELFWARE_WORKSPACE_ROOT;
  const previousPrivate = process.env.SELFWARE_ALLOW_PRIVATE_NETWORK;
  process.env.SELFWARE_WORKSPACE_ROOT = workspace;
  delete process.env.SELFWARE_ALLOW_PRIVATE_NETWORK;
  try {
    await callback({ workspace, outside });
  } finally {
    if (previousRoot === undefined) delete process.env.SELFWARE_WORKSPACE_ROOT;
    else process.env.SELFWARE_WORKSPACE_ROOT = previousRoot;
    if (previousPrivate === undefined) delete process.env.SELFWARE_ALLOW_PRIVATE_NETWORK;
    else process.env.SELFWARE_ALLOW_PRIVATE_NETWORK = previousPrivate;
    fs.rmSync(fixture, { recursive: true, force: true });
  }
}

test('workspace file requests remain allowed', { concurrency: false }, async () => {
  await withWorkspaceFixture(async ({ workspace }) => {
    const url = pathToFileURL(path.join(workspace, 'index.html')).href;
    assert.equal(isWorkspaceFileUrl(url), true);
    assert.doesNotThrow(() => validateUrl(url));

    const route = fakeNavigationRoute(url);
    await enforceRequestPolicy(route);
    assert.deepEqual(route.calls, [['continue']]);
  });
});

test('link navigation cannot escape to an outside file', { concurrency: false }, async () => {
  await withWorkspaceFixture(async ({ outside }) => {
    // This route has the same shape Playwright emits when a click, redirect,
    // history traversal, frame, popup, or page.evaluate changes location.
    const url = pathToFileURL(outside).href;
    const route = fakeNavigationRoute(url);
    await enforceRequestPolicy(route);
    assert.deepEqual(route.calls, [['abort', 'blockedbyclient']]);
    assert.throws(() => validateUrl(url), /only inside the current workspace/);
  });
});

test('a workspace symlink cannot alias an outside file', {
  concurrency: false,
  skip: process.platform === 'win32',
}, async () => {
  await withWorkspaceFixture(async ({ workspace, outside }) => {
    const alias = path.join(workspace, 'outside-alias.txt');
    fs.symlinkSync(outside, alias);
    const url = pathToFileURL(alias).href;
    assert.equal(isWorkspaceFileUrl(url), false);

    const route = fakeNavigationRoute(url);
    await enforceRequestPolicy(route);
    assert.deepEqual(route.calls, [['abort', 'blockedbyclient']]);
  });
});

test('browser-initiated unsupported schemes fail closed', { concurrency: false }, async () => {
  await withWorkspaceFixture(async () => {
    for (const url of ['data:text/html,hello', 'ftp://example.com/file']) {
      const route = fakeNavigationRoute(url);
      await enforceRequestPolicy(route);
      assert.deepEqual(route.calls, [['abort', 'blockedbyclient']], url);
      assert.throws(() => validateUrl(url), /Unsupported URL scheme/, url);
    }
  });
});

test('IPv4-mapped IPv6 cannot bypass private and special-address blocking', {
  concurrency: false,
}, async () => {
  await withWorkspaceFixture(async () => {
    const blocked = [
      '0.0.0.1',
      '10.1.2.3',
      '100.64.0.1',
      '127.0.0.1',
      '169.254.169.254',
      '172.16.0.1',
      '192.168.0.1',
      '224.0.0.1',
    ];

    for (const ipv4 of blocked) {
      const url = `http://[::ffff:${ipv4}]/metadata`;
      assert.throws(
        () => validateUrl(url),
        /Blocked request to private\/internal address/,
        ipv4,
      );

      const route = fakeNavigationRoute(url);
      await enforceRequestPolicy(route);
      assert.deepEqual(route.calls, [['abort', 'blockedbyclient']], ipv4);
    }

    // Exercise the fully expanded spelling as well as WHATWG's compressed
    // canonical form used by the route policy.
    const expanded = 'http://[0:0:0:0:0:ffff:a9fe:a9fe]/latest/meta-data/';
    assert.throws(() => validateUrl(expanded), /Blocked request/);
  });
});

test('public IPv4-mapped IPv6 remains allowed', { concurrency: false }, async () => {
  await withWorkspaceFixture(async () => {
    const url = 'https://[::ffff:8.8.8.8]/';
    assert.doesNotThrow(() => validateUrl(url));

    const route = fakeNavigationRoute(url);
    await enforceRequestPolicy(route);
    assert.deepEqual(route.calls, [['continue']]);
  });
});

test('private discovery dirs, directories, and multi-link hardlinks are blocked in file URLs', {
  concurrency: false,
}, async () => {
  await withWorkspaceFixture(async ({ workspace, outside }) => {
    // 1. Directory URL itself is rejected (prevents Chromium directory index listing).
    const dirUrl = pathToFileURL(workspace).href;
    assert.equal(isWorkspaceFileUrl(dirUrl), false);
    assert.throws(() => validateUrl(dirUrl), /only inside the current workspace/);

    // 2. Case-varied private discovery directories are rejected by validateUrl and route policy.
    const privateDirs = [
      '.claude',
      '.Claude',
      '.codex',
      '.CODEX',
      '.agents',
      '.Agents',
      '.qwen',
      '.QWEN',
      '.superpowers',
      '.Superpowers',
      '.selfware',
      '.git',
    ];
    for (const dirName of privateDirs) {
      const subDir = path.join(workspace, dirName);
      fs.mkdirSync(subDir, { recursive: true });
      const secretFile = path.join(subDir, 'secret.txt');
      fs.writeFileSync(secretFile, 'top-secret');
      const secretUrl = pathToFileURL(secretFile).href;
      assert.equal(isWorkspaceFileUrl(secretUrl), false, dirName);
      assert.throws(() => validateUrl(secretUrl), /only inside the current workspace/, dirName);

      const route = fakeNavigationRoute(secretUrl);
      await enforceRequestPolicy(route);
      assert.deepEqual(route.calls, [['abort', 'blockedbyclient']], dirName);
    }

    // 3. Multi-link hardlinks inside workspace (aliasing outside files or private
    //    discovery files) are rejected identically on POSIX and win32, abort routes,
    //    and force assertAllowedPageState / handlers through resetPageToBlank.
    const hardlinkOutside = path.join(workspace, 'hardlinked-outside.txt');
    fs.linkSync(outside, hardlinkOutside);
    const hardlinkClaude = path.join(workspace, 'hardlinked-claude.txt');
    fs.linkSync(path.join(workspace, '.claude', 'secret.txt'), hardlinkClaude);
    const okUrl = pathToFileURL(path.join(workspace, 'index.html')).href;

    const origPlatformDesc = Object.getOwnPropertyDescriptor(process, 'platform');
    try {
      for (const simulatedPlatform of [process.platform, 'linux', 'win32']) {
        Object.defineProperty(process, 'platform', {
          ...origPlatformDesc,
          value: simulatedPlatform,
        });

        // Sanity-check: single-link workspace file still passes under simulatedPlatform.
        assert.equal(isWorkspaceFileUrl(okUrl), true, `okUrl under ${simulatedPlatform}`);

        for (const hardlinkPath of [hardlinkOutside, hardlinkClaude]) {
          const hardlinkUrl = pathToFileURL(hardlinkPath).href;
          assert.equal(
            isWorkspaceFileUrl(hardlinkUrl),
            false,
            `${hardlinkPath} must be refused under ${simulatedPlatform}`,
          );
          assert.throws(
            () => validateUrl(hardlinkUrl),
            /only inside the current workspace/,
            `${hardlinkPath} validateUrl under ${simulatedPlatform}`,
          );

          const route = fakeNavigationRoute(hardlinkUrl);
          await enforceRequestPolicy(route);
          assert.deepEqual(
            route.calls,
            [['abort', 'blockedbyclient']],
            `${hardlinkPath} route abort under ${simulatedPlatform}`,
          );

          // If a document or frame lands on a hard-linked file URL, guarded actions
          // must fail closed and reset the page to about:blank.
          let currentPageUrl = hardlinkUrl;
          const gotoCalls = [];
          const hardlinkPage = {
            url: () => currentPageUrl,
            frames: () => [{ url: () => currentPageUrl }],
            async goto(target) {
              gotoCalls.push(target);
              currentPageUrl = target;
              return { status: () => 200, ok: () => true };
            },
            async textContent() { return 'leaked'; },
          };
          _setTestPages([hardlinkPage], 0);
          await assert.rejects(
            () => handlers.text({ selector: 'body' }),
            /Blocked page action on disallowed URL/,
            `handlers.text must reject hardlink under ${simulatedPlatform}`,
          );
          assert.deepEqual(gotoCalls, ['about:blank']);
          assert.equal(hardlinkPage.url(), 'about:blank');
        }
      }
    } finally {
      Object.defineProperty(process, 'platform', origPlatformDesc);
    }
  });
});

test('assertAllowedPageState and content/JS/capture handlers enforce main + child frame policy and reset to about:blank', {
  concurrency: false,
}, async () => {
  await withWorkspaceFixture(async ({ workspace }) => {
    const okUrl = pathToFileURL(path.join(workspace, 'index.html')).href;
    const claudeDir = path.join(workspace, '.claude');
    fs.mkdirSync(claudeDir);
    const badFile = path.join(claudeDir, 'secret.txt');
    fs.writeFileSync(badFile, 'claude-secret');
    const badFileUrl = pathToFileURL(badFile).href;

    function makeMockPage(initialUrl, childFrameUrls = []) {
      let currentUrl = initialUrl;
      const gotoCalls = [];
      const page = {
        gotoCalls,
        url: () => currentUrl,
        frames: () => [
          { url: () => currentUrl },
          ...childFrameUrls.map((u) => ({ url: () => u })),
        ],
        async goto(target) {
          gotoCalls.push(target);
          currentUrl = target;
          return { status: () => 200, ok: () => true };
        },
        async textContent() { return 'hello'; },
        async innerHTML() { return '<b>hello</b>'; },
        async getAttribute() { return 'href-val'; },
        async inputValue() { return 'input-val'; },
        locator() {
          return {
            allTextContents: async () => ['hello'],
            first: () => ({ evaluate: async () => '<b>hello</b>' }),
            count: async () => 1,
            screenshot: async () => Buffer.from('png'),
          };
        },
        async isVisible() { return true; },
        async title() { return 'Doc'; },
        async screenshot() { return Buffer.from('png'); },
        async pdf() { return Buffer.from('pdf'); },
        async evaluate() { return 42; },
        async evaluateHandle() {
          return {
            jsonValue: async () => ({ ok: true }),
            dispose: async () => {},
          };
        },
      };
      return page;
    }

    // Disallowed main-frame URL resets to about:blank before text/html/evaluate/screenshot/etc.
    const gatedActions = [
      ['text', { selector: 'body' }],
      ['html', { selector: 'body' }],
      ['attribute', { selector: 'a', name: 'href' }],
      ['value', { selector: 'input' }],
      ['count', { selector: 'a' }],
      ['visible', { selector: 'a' }],
      ['title', {}],
      ['url', {}],
      ['screenshot', {}],
      ['pdf', {}],
      ['evaluate', { expression: '1 + 1' }],
      ['evaluate_handle', { expression: '({a: 1})' }],
    ];

    for (const [actionName, cmd] of gatedActions) {
      const badPage = makeMockPage(badFileUrl);
      _setTestPages([badPage], 0);
      await assert.rejects(
        () => handlers[actionName](cmd),
        /Blocked page action on disallowed URL/,
        actionName,
      );
      assert.deepEqual(badPage.gotoCalls, ['about:blank'], `${actionName} must reset disallowed page`);
      assert.equal(badPage.url(), 'about:blank');
    }

    // Disallowed child iframe URL on an otherwise-allowed main page also fails closed and resets.
    const childBadPage = makeMockPage(okUrl, [badFileUrl]);
    await assert.rejects(
      () => assertAllowedPageState(childBadPage),
      /Blocked page action on disallowed frame URL/,
    );
    assert.deepEqual(childBadPage.gotoCalls, ['about:blank']);

    // Allowed workspace page succeeds and includes `url` on every response.
    const goodPage = makeMockPage(okUrl);
    _setTestPages([goodPage], 0);
    for (const [actionName, cmd] of gatedActions) {
      const res = await handlers[actionName](cmd);
      assert.equal(res.url, okUrl, `${actionName} response must include url`);
    }

    // Per-command workspace root sync updates file:// boundary dynamically.
    const subWs = path.join(workspace, 'subws');
    fs.mkdirSync(subWs);
    const subFile = path.join(subWs, 'page.html');
    fs.writeFileSync(subFile, 'sub');
    applyCommandWorkspaceRoot({ selfware_workspace_root: subWs });
    assert.equal(isWorkspaceFileUrl(okUrl), false, 'parent workspace file must be outside synced subws');
    assert.equal(isWorkspaceFileUrl(pathToFileURL(subFile).href), true);
  });
});

test('handlers.screenshot and handlers.pdf reject empty 0-byte capture buffers', {
  concurrency: false,
}, async () => {
  await withWorkspaceFixture(async ({ workspace }) => {
    const okUrl = pathToFileURL(path.join(workspace, 'index.html')).href;
    const emptyPage = {
      url: () => okUrl,
      frames: () => [{ url: () => okUrl }],
      async screenshot() { return Buffer.alloc(0); },
      async pdf() { return Buffer.alloc(0); },
      locator() {
        return {
          screenshot: async () => Buffer.alloc(0),
        };
      },
    };
    _setTestPages([emptyPage], 0);

    await assert.rejects(
      () => handlers.screenshot({}),
      /Screenshot capture produced empty 0-byte buffer/,
    );
    await assert.rejects(
      () => handlers.screenshot({ selector: '#hero' }),
      /Screenshot capture produced empty 0-byte buffer/,
    );
    await assert.rejects(
      () => handlers.screenshot({ path: path.join(workspace, 'empty.png') }),
      /Screenshot capture produced empty 0-byte buffer/,
    );
    await assert.rejects(
      () => handlers.pdf({}),
      /PDF capture produced empty 0-byte buffer/,
    );
  });
});
