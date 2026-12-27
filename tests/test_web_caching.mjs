import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, '..');
const SW_PATH = path.join(ROOT, 'assets', 'web', 'sw.js');
const AUTH_PATH = path.join(ROOT, 'assets', 'web', 'auth.js');
const BRIDGE_PATH = path.join(ROOT, 'rust', 'crates', 'gm_web', 'web', 'gm_web_bridge.js');

const swCode = fs.readFileSync(SW_PATH, 'utf8');
const authCode = fs.readFileSync(AUTH_PATH, 'utf8');
const bridgeCode = fs.readFileSync(BRIDGE_PATH, 'utf8');

function makeMockResponse(
  url,
  body,
  {
    status = 200,
    type = 'basic',
    redirected = false,
    headers = {},
  } = {},
) {
  const normalized = new Map();
  for (const [k, v] of Object.entries(headers)) {
    if (v !== undefined && v !== null) normalized.set(k.toLowerCase(), String(v));
  }
  if (!normalized.has('cache-control')) {
    normalized.set('cache-control', 'public, max-age=31536000, immutable');
  }
  if (!normalized.has('content-type')) {
    normalized.set('content-type', 'application/octet-stream');
  }
  const resp = {
    url,
    status,
    ok: status >= 200 && status < 300,
    type,
    redirected,
    body,
    headers: {
      get: (k) => normalized.get(String(k).toLowerCase()) ?? null,
    },
    text: async () => String(body ?? ''),
    json: async () => JSON.parse(String(body ?? '{}')),
    arrayBuffer: async () =>
      body instanceof Uint8Array
        ? body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength)
        : new TextEncoder().encode(String(body ?? '')).buffer,
    clone() {
      return makeMockResponse(url, body, {
        status,
        type,
        redirected,
        headers: Object.fromEntries(normalized.entries()),
      });
    },
  };
  return resp;
}

function createSwHarness({
  stores = new Map(),
  clientsList = [],
  customFetch = null,
  throwOnOpen = false,
  throwOnMatch = false,
  throwOnPut = false,
} = {}) {
  const listeners = {};
  const fetchedUrls = [];

  function makeStore(name) {
    if (!stores.has(name)) stores.set(name, new Map());
    const map = stores.get(name);
    return {
      async match(req) {
        if (throwOnMatch) throw new Error('QuotaExceededError');
        const key = typeof req === 'string' ? req : req.url;
        return map.get(key) || undefined;
      },
      async put(req, resp) {
        if (throwOnPut) throw new Error('QuotaExceededError');
        const key = typeof req === 'string' ? req : req.url;
        map.set(key, resp);
      },
      async keys() {
        return [...map.keys()].map((url) => ({ url }));
      },
      async delete(req) {
        const key = typeof req === 'string' ? req : req.url;
        return map.delete(key);
      },
    };
  }

  const caches = {
    async open(name) {
      if (throwOnOpen) throw new Error('SecurityError');
      return makeStore(name);
    },
    async keys() {
      return [...stores.keys()];
    },
    async delete(name) {
      return stores.delete(name);
    },
  };

  class MockResponse {
    constructor(body, init = {}) {
      const hdrs = new Map();
      for (const [k, v] of Object.entries(init.headers || {})) {
        hdrs.set(k.toLowerCase(), String(v));
      }
      this.body = body;
      this.status = init.status ?? 200;
      this.ok = this.status >= 200 && this.status < 300;
      this.type = 'basic';
      this.redirected = false;
      this.headers = { get: (k) => hdrs.get(String(k).toLowerCase()) ?? null };
    }
    async text() {
      return String(this.body ?? '');
    }
    async json() {
      return JSON.parse(String(this.body ?? '{}'));
    }
    clone() {
      return new MockResponse(this.body, { status: this.status });
    }
    static error() {
      return { status: 0, ok: false, type: 'error' };
    }
  }

  const sandbox = {
    URL,
    Promise,
    Set,
    Map,
    Array,
    Object,
    JSON,
    String,
    Number,
    Headers: globalThis.Headers,
    Intl,
    Response: MockResponse,
    caches,
    location: { origin: 'https://gm.example.test' },
    self: null,
    clients: {
      claim: async () => {},
      matchAll: async () => clientsList.slice(),
    },
    setTimeout,
    clearTimeout,
    fetch: async (req) => {
      const url = typeof req === 'string' ? req : req.url;
      fetchedUrls.push(url);
      if (customFetch) return customFetch(url, makeMockResponse);
      return makeMockResponse(url, `net:${url}`);
    },
  };
  sandbox.self = sandbox;
  sandbox.addEventListener = (type, fn) => {
    listeners[type] = fn;
  };
  vm.runInNewContext(swCode, sandbox);

  async function dispatchFetch(pathname, { mode = 'cors', destination = '' } = {}) {
    const url = 'https://gm.example.test' + pathname;
    let responded = null;
    const waits = [];
    listeners.fetch({
      request: { method: 'GET', url, mode, destination },
      respondWith: (p) => {
        responded = p;
      },
      waitUntil: (p) => {
        waits.push(p);
      },
    });
    const resp = responded ? await responded : null;
    await Promise.all(waits);
    return resp;
  }

  async function dispatchMessage(data, source = { id: 'client-1' }) {
    const waits = [];
    listeners.message({
      data,
      source,
      waitUntil: (p) => {
        waits.push(p);
      },
    });
    await Promise.all(waits);
  }

  return {
    stores,
    fetchedUrls,
    dispatchFetch,
    dispatchMessage,
    setClients(next) {
      clientsList = next;
    },
  };
}

test('Visit #1 sync-rune-cache warms rune-app-v1 and static-assets-v1 so Visit #2 is 0-wire Cache-First', async () => {
  const sw = createSwHarness({ clientsList: [{ id: 'tab-1' }] });
  const h1 = '1111111111111111';
  const sFont = '/rune-app/shared/aaaaaaaaaaaaaaaa/fonts/ebgaramond-regular.woff2';
  const sApng = '/rune-app/shared/bbbbbbbbbbbbbbbb/media/desk-secretary-day-animated.png';
  const staticAsset = `/assets/${'a'.repeat(64)}/fonts/lora-italic.woff2`;

  await sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: h1,
      precacheUrls: [
        `/rune-app/${h1}/gm_web_bg.wasm`,
        `/rune-app/${h1}/gm_web.js`,
        `/rune-app/${h1}/gm_web_bridge.js`,
        `/rune-app/${h1}/gm_web_shell.css`,
      ],
      sharedUrls: [sFont, sApng, staticAsset],
      validSharedUrls: [sFont, sApng],
    },
    { id: 'tab-1' },
  );

  const runeStore = sw.stores.get('rune-app-v1');
  const staticStore = sw.stores.get('static-assets-v1');
  assert.ok(runeStore.has(`https://gm.example.test/rune-app/${h1}/gm_web_bg.wasm`));
  assert.ok(runeStore.has(`https://gm.example.test/rune-app/${h1}/gm_web.js`));
  assert.ok(staticStore.has(`https://gm.example.test${sFont}`));
  assert.ok(staticStore.has(`https://gm.example.test${sApng}`));
  assert.ok(staticStore.has(`https://gm.example.test${staticAsset}`));
  // Shared assets stay in static-assets-v1, never duplicated in rune-app-v1.
  assert.ok(!runeStore.has(`https://gm.example.test${sFont}`));

  // Visit #2: every bundle, shared, and static asset hits Cache-First with 0 network fetches!
  const beforeVisit2 = sw.fetchedUrls.length;
  for (const p of [
    `/rune-app/${h1}/gm_web_bg.wasm`,
    `/rune-app/${h1}/gm_web.js`,
    sFont,
    sApng,
    staticAsset,
  ]) {
    const r = await sw.dispatchFetch(p);
    assert.equal(r.status, 200, `Expected cache hit for ${p}`);
  }
  assert.equal(sw.fetchedUrls.length, beforeVisit2, 'Visit #2 should trigger 0 network fetches');
});

test('Restart-safe SW pruning: <=1 tab deletes old hash immediately; >1 tabs retains at most 1 prior hash', async () => {
  const persistentStores = new Map();
  const h1 = '1111111111111111';
  const h2 = '2222222222222222';
  const h3 = '3333333333333333';
  const sCommon = '/rune-app/shared/cccccccccccccccc/fonts/ebgaramond-regular.woff2';
  const sOldApng = '/rune-app/shared/1111111111111111/media/desk-secretary-day-animated.png';
  const sNewApng = '/rune-app/shared/2222222222222222/media/desk-secretary-day-animated.png';

  // SW instance #1: Visit #1 on H1 with 1 tab.
  const sw1 = createSwHarness({ stores: persistentStores, clientsList: [{ id: 'tab-1' }] });
  await sw1.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: h1,
      precacheUrls: [`/rune-app/${h1}/gm_web_bg.wasm`],
      sharedUrls: [sCommon, sOldApng],
      validSharedUrls: [sCommon, sOldApng],
    },
    { id: 'tab-1' },
  );
  assert.ok(persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h1}/gm_web_bg.wasm`));
  assert.ok(persistentStores.get('static-assets-v1').has(`https://gm.example.test${sOldApng}`));

  // Simulate full SW restart (fresh VM context, zero volatile JS memory, same Cache Storage).
  // Case A: Single tab upgrades to H2 -> H1 and unreferenced sOldApng are pruned immediately!
  const sw2 = createSwHarness({ stores: persistentStores, clientsList: [{ id: 'tab-1' }] });
  await sw2.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: h2,
      precacheUrls: [`/rune-app/${h2}/gm_web_bg.wasm`],
      sharedUrls: [sCommon, sNewApng],
      validSharedUrls: [sCommon, sNewApng],
    },
    { id: 'tab-1' },
  );
  assert.ok(
    !persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h1}/gm_web_bg.wasm`),
    'Single-tab upgrade must immediately delete H1',
  );
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h2}/gm_web_bg.wasm`),
    'H2 warmed and retained',
  );
  assert.ok(
    !persistentStores.get('static-assets-v1').has(`https://gm.example.test${sOldApng}`),
    'Unreferenced old shared APNG pruned',
  );
  assert.ok(
    persistentStores.get('static-assets-v1').has(`https://gm.example.test${sCommon}`),
    'Unchanged shared font survives deploy',
  );
  assert.ok(
    persistentStores.get('static-assets-v1').has(`https://gm.example.test${sNewApng}`),
    'New shared APNG warmed and kept',
  );

  // Case B: Simulate another SW restart with 2 open tabs (tab-1 still on H2, tab-2 opens H3).
  // Must retain BOTH H3 and prior H2 (and H2's sNewApng) so tab-1 does not break mid-session.
  const sV3Apng = '/rune-app/shared/3333333333333333/media/desk-secretary-day-animated.png';
  const sw3 = createSwHarness({
    stores: persistentStores,
    clientsList: [{ id: 'tab-1' }, { id: 'tab-2' }],
  });
  await sw3.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: h3,
      precacheUrls: [`/rune-app/${h3}/gm_web_bg.wasm`],
      sharedUrls: [sCommon, sV3Apng],
      validSharedUrls: [sCommon, sV3Apng],
    },
    { id: 'tab-2' },
  );
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h2}/gm_web_bg.wasm`),
    'Prior H2 retained when >1 tabs open',
  );
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h3}/gm_web_bg.wasm`),
    'Active H3 cached',
  );
  assert.ok(
    persistentStores.get('static-assets-v1').has(`https://gm.example.test${sNewApng}`),
    'Prior bundle shared APNG retained while prior tab is open',
  );

  // Simulate another SW restart: late fetch from older tab H2 MUST NOT evict newer H3!
  const sw4 = createSwHarness({
    stores: persistentStores,
    clientsList: [{ id: 'tab-1' }, { id: 'tab-2' }],
  });
  await sw4.dispatchFetch(`/rune-app/${h2}/Inter-Regular.ttf`);
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h3}/gm_web_bg.wasm`),
    'Late fetch from H2 after SW restart must never evict active H3',
  );

  // Deploy H4 with 2 open tabs -> retains at most 1 prior hash (H3 + H4), prunes H2 and sNewApng.
  const h4 = '4444444444444444';
  await sw4.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: h4,
      precacheUrls: [`/rune-app/${h4}/gm_web_bg.wasm`],
      sharedUrls: [sCommon, sV3Apng],
      validSharedUrls: [sCommon, sV3Apng],
    },
    { id: 'tab-3' },
  );
  assert.ok(
    !persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h2}/gm_web_bg.wasm`),
    'Oldest H2 pruned when H4 arrives even with >1 tabs',
  );
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h3}/gm_web_bg.wasm`),
    'At most 1 prior hash (H3) retained',
  );
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h4}/gm_web_bg.wasm`),
    'Active H4 retained',
  );
  assert.ok(
    !persistentStores.get('static-assets-v1').has(`https://gm.example.test${sNewApng}`),
    'H2-only shared APNG pruned once H2 is evicted',
  );
});

test('Cache-poisoning guards reject non-200, opaque, Set-Cookie, private, no-store, and HTML', async () => {
  const cases = [
    { name: '404', opts: { status: 404 } },
    { name: '500', opts: { status: 500 } },
    { name: '206 partial', opts: { status: 206 } },
    { name: 'opaque', opts: { status: 200, type: 'opaque' } },
    { name: 'redirected', opts: { status: 200, redirected: true } },
    { name: 'Set-Cookie', opts: { status: 200, headers: { 'Set-Cookie': 's=1; HttpOnly' } } },
    {
      name: 'private',
      opts: { status: 200, headers: { 'Cache-Control': 'private, max-age=31536000, immutable' } },
    },
    {
      name: 'no-store',
      opts: { status: 200, headers: { 'Cache-Control': 'no-store, immutable' } },
    },
    {
      name: 'no-cache fallback',
      opts: { status: 200, headers: { 'Cache-Control': 'public, no-cache' } },
    },
    {
      name: 'CSRF HTML masquerading as immutable',
      opts: {
        status: 200,
        headers: {
          'Content-Type': 'text/html; charset=utf-8',
          'Cache-Control': 'public, max-age=31536000, immutable',
        },
      },
    },
  ];

  for (const tc of cases) {
    const sw = createSwHarness({
      customFetch: (url, makeResp) => makeResp(url, 'bad', tc.opts),
    });
    await sw.dispatchFetch('/rune-app/aaaaaaaaaaaaaaaa/gm_web_bg.wasm');
    await sw.dispatchFetch('/rune-app/shared/bbbbbbbbbbbbbbbb/fonts/ebgaramond-regular.woff2');
    await sw.dispatchFetch(`/assets/${'c'.repeat(64)}/fonts/lora-italic.woff2`);
    assert.equal(
      (sw.stores.get('rune-app-v1') || new Map()).size,
      0,
      `rune-app-v1 must reject ${tc.name}`,
    );
    assert.equal(
      (sw.stores.get('static-assets-v1') || new Map()).size,
      0,
      `static-assets-v1 must reject ${tc.name}`,
    );
  }

  // Private user JSON and CSRF HTML page routes never touch rune-app-v1 or static-assets-v1.
  const swPrivate = createSwHarness({
    customFetch: (url, makeResp) =>
      makeResp(url, '{"secret":true}', {
        headers: {
          'Content-Type': 'application/json',
          'Cache-Control': 'private, no-cache',
        },
      }),
  });
  await swPrivate.dispatchFetch('/api/ui/bootstrap?page=gm');
  await swPrivate.dispatchFetch('/gm', { mode: 'navigate' });
  assert.equal((swPrivate.stores.get('rune-app-v1') || new Map()).size, 0);
  assert.equal((swPrivate.stores.get('static-assets-v1') || new Map()).size, 0);
});

test('Sign-out isolation: auth.js and sw.js clear offline-* only and preserve immutable caches', async () => {
  // 1. sw.js navigation to /login deletes offline-* but keeps rune-app-v1 and static-assets-v1.
  const stores = new Map([
    ['offline-alice', new Map([['https://gm.example.test/offline/gm', { status: 200 }]])],
    ['rune-app-v1', new Map([['https://gm.example.test/rune-app/aaaaaaaaaaaaaaaa/gm_web_bg.wasm', { status: 200 }]])],
    ['static-assets-v1', new Map([['https://gm.example.test/rune-app/shared/bbbbbbbbbbbbbbbb/fonts/ebgaramond-regular.woff2', { status: 200 }]])],
  ]);
  const sw = createSwHarness({ stores });
  await sw.dispatchFetch('/login', { mode: 'navigate' });
  assert.ok(!stores.has('offline-alice'), 'offline-* deleted on /login');
  assert.ok(stores.has('rune-app-v1'), 'rune-app-v1 preserved on /login');
  assert.ok(stores.has('static-assets-v1'), 'static-assets-v1 preserved on /login');

  // 2. assets/web/auth.js sign-out handler deletes offline-* only and leaves immutable caches intact.
  const authCaches = new Map([
    ['offline-alice', true],
    ['rune-app-v1', true],
    ['static-assets-v1', true],
  ]);
  let logoutClickHandler = null;
  let replacedUrl = null;
  const logoutBtn = {
    disabled: false,
    dataset: { csrf: 'csrf-tok' },
    addEventListener: (type, fn) => {
      if (type === 'click') logoutClickHandler = fn;
    },
  };
  const authSandbox = {
    document: {
      querySelectorAll: () => [],
      querySelector: (sel) => (sel === '#sign-out' ? logoutBtn : null),
      addEventListener: () => {},
    },
    localStorage: {},
    Object,
    caches: {
      keys: async () => [...authCaches.keys()],
      delete: async (name) => authCaches.delete(name),
    },
    fetch: async () => ({ ok: true }),
    location: { replace: (u) => { replacedUrl = u; } },
  };
  vm.runInNewContext(authCode, authSandbox);
  assert.ok(logoutClickHandler, 'auth.js attached click listener to #sign-out');
  await logoutClickHandler();
  assert.equal(replacedUrl, '/login');
  assert.ok(!authCaches.has('offline-alice'), 'auth.js deleted offline-* cache');
  assert.ok(authCaches.has('rune-app-v1'), 'auth.js preserved rune-app-v1');
  assert.ok(authCaches.has('static-assets-v1'), 'auth.js preserved static-assets-v1');
});

async function runBridgeInSandbox({
  bundleHash = 'a1b2c3d4e5f60718',
  search = '?webgl2=1',
  precacheUrls = null,
  assetUrls = null,
  resourceEntries = [],
  online = true,
  sessionStorageImpl = null,
  fetchImpl = null,
  compileStreamingImpl = null,
  compileImpl = null,
  importImpl = null,
  swPostMessage = null,
} = {}) {
  const events = [];
  const metaMap = {
    'gm-bundle-hash': bundleHash,
    'gm-wasm-js': `/rune-app/${bundleHash}/gm_web.js`,
    'gm-wasm-bin': `/rune-app/${bundleHash}/gm_web_bg.wasm`,
    'gm-precache-urls': JSON.stringify(
      precacheUrls || [
        `/rune-app/${bundleHash}/gm_web_bg.wasm`,
        `/rune-app/${bundleHash}/gm_web.js`,
        `/rune-app/shared/1111111111111111/fonts/ebgaramond-regular.woff2`,
      ],
    ),
    'gm-asset-urls': JSON.stringify(
      assetUrls || {
        'fonts/ebgaramond-regular.woff2': '/rune-app/shared/1111111111111111/fonts/ebgaramond-regular.woff2',
        'desk-secretary-day-animated.png': '/rune-app/shared/2222222222222222/media/desk-secretary-day-animated.png',
      },
    ),
    'gm-default-route': '/gm',
  };

  const storageData = new Map();
  const sessionStorage =
    sessionStorageImpl ||
    new Proxy(
      {
        getItem: (k) => (storageData.has(k) ? storageData.get(k) : null),
        setItem: (k, v) => {
          storageData.set(k, String(v));
        },
        removeItem: (k) => {
          storageData.delete(k);
        },
      },
      {
        ownKeys: () => [...storageData.keys()],
        getOwnPropertyDescriptor: (_, k) =>
          storageData.has(k)
            ? { enumerable: true, configurable: true, value: storageData.get(k) }
            : undefined,
      },
    );

  let reloadCount = 0;
  let fatalBannerHidden = true;
  let fatalBannerText = '';
  const listeners = new Map();
  const postedSwMessages = [];
  let adapterProbeCalls = 0;

  const bannerEl = {
    hidden: true,
    children: [],
    set textContent(val) {
      fatalBannerText = val;
      this.children = [];
    },
    get textContent() {
      return fatalBannerText;
    },
    appendChild(node) {
      this.children.push(node);
      fatalBannerText += node.textContent || '';
    },
  };
  Object.defineProperty(bannerEl, 'hidden', {
    get: () => fatalBannerHidden,
    set: (v) => {
      fatalBannerHidden = v;
    },
  });

  const swWorker = {
    postMessage(msg) {
      postedSwMessages.push(msg);
      if (swPostMessage) swPostMessage(msg);
    },
  };

  const timers = [];
  const win = {
    location: {
      origin: 'https://gm.example.test',
      pathname: '/gm',
      search,
      hash: '',
      href: `https://gm.example.test/gm${search}`,
      reload() {
        reloadCount++;
        events.push('reload');
      },
      replace(u) {
        events.push(`replace:${u}`);
      },
    },
    sessionStorage,
    localStorage: {},
    setTimeout(fn, delay) {
      const id = timers.length + 1;
      timers.push({ id, fn, delay, cleared: false });
      return id;
    },
    clearTimeout(id) {
      const t = timers.find((item) => item.id === id);
      if (t) t.cleared = true;
    },
    requestIdleCallback(fn) {
      const id = timers.length + 1;
      timers.push({ id, fn, delay: 0, cleared: false, idle: true });
      return id;
    },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    matchMedia: () => ({ matches: true }),
    caches: {
      keys: async () => [],
      delete: async () => true,
    },
  };

  const sandbox = {
    window: win,
    URL,
    URLSearchParams,
    Promise,
    Set,
    Map,
    Array,
    Object,
    JSON,
    Error,
    TypeError,
    Uint8Array,
    console: { error: () => {}, warn: () => {}, log: () => {} },
    document: {
      querySelector: (sel) => {
        const m = /^meta\[name="([^"]+)"\]$/.exec(sel);
        if (m && m[1] in metaMap) return { content: metaMap[m[1]] };
        return null;
      },
      getElementById: (id) => (id === 'gm-fatal-banner' ? bannerEl : null),
      createElement: (tag) => ({ tag, textContent: '', href: '' }),
    },
    navigator: {
      userAgent: 'Chrome on Linux',
      onLine: online,
      gpu: {
        requestAdapter: async () => {
          adapterProbeCalls++;
          return { info: { vendor: 'test', architecture: '', device: '', description: '' } };
        },
      },
      serviceWorker: {
        register: async (scriptUrl) => {
          events.push(`sw.register:${scriptUrl}`);
          return { active: swWorker };
        },
        ready: Promise.resolve({ active: swWorker }),
        controller: swWorker,
      },
    },
    performance: {
      now: () => 10,
      getEntriesByName: () => [],
      getEntriesByType: (type) => (type === 'resource' ? resourceEntries : []),
    },
    WebAssembly: {
      CompileError: class CompileError extends Error {},
      compileStreaming:
        compileStreamingImpl ||
        (async (res) => {
          events.push(`compileStreaming:${res.url}`);
          return { __compiled: true, mode: 'streaming', url: res.url };
        }),
      compile:
        compileImpl ||
        (async (bytes) => {
          events.push(`compile:${bytes.byteLength}`);
          return { __compiled: true, mode: 'buffer', byteLength: bytes.byteLength };
        }),
    },
    fetch: async (url, init) => {
      events.push(`fetch:${url}`);
      if (fetchImpl) return fetchImpl(url, init, makeMockResponse);
      if (String(url).startsWith('/api/ui/bootstrap')) {
        return makeMockResponse(url, '{}', { headers: { 'content-type': 'application/json' } });
      }
      return makeMockResponse(url, new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]), {
        headers: { 'content-type': 'application/wasm' },
      });
    },
  };

  // Replace dynamic `import(jsUrl)` with an injectable importer inside the VM test only
  // (keeps production `gm_web_bridge.js` completely free of global import hooks).
  sandbox.__testImport =
    importImpl ||
    (async (url) => {
      events.push(`import:${url}`);
      return {
        default: async (arg) => {
          events.push(`wasm.default:${arg?.module_or_path?.mode || typeof arg?.module_or_path}`);
        },
      };
    });
  const runnable = bridgeCode.replace(/\bimport\(jsUrl\)/g, '__testImport(jsUrl)');
  vm.runInNewContext(runnable, sandbox);
  // Flush microtasks for boot()
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));

  return {
    win,
    events,
    timers,
    storageData,
    postedSwMessages,
    getReloadCount: () => reloadCount,
    getFatalBanner: () => ({ hidden: fatalBannerHidden, text: fatalBannerText, children: bannerEl.children }),
    getAdapterProbeCalls: () => adapterProbeCalls,
  };
}

test('gm_web_bridge.js overlaps WebAssembly.compileStreaming with import(jsUrl) and preserves ?webgl2=1 + deferred probe', async () => {
  let resolveImport;
  const importPromise = new Promise((r) => {
    resolveImport = r;
  });
  let wasmFetchStartedBeforeImportDone = false;
  let importResolved = false;

  const env = await runBridgeInSandbox({
    search: '?webgl2=1',
    fetchImpl: async (url, _init, makeResp) => {
      if (String(url).endsWith('.wasm')) {
        if (!importResolved) wasmFetchStartedBeforeImportDone = true;
        return makeResp(url, new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]), {
          headers: { 'content-type': 'application/wasm' },
        });
      }
      return makeResp(url, '{}', { headers: { 'content-type': 'application/json' } });
    },
    importImpl: async (url) => {
      await importPromise;
      return {
        default: async (arg) => {
          env.wasmInitArg = arg;
        },
      };
    },
  });

  // WASM fetch + compileStreaming already started BEFORE import(jsUrl) resolved!
  assert.equal(wasmFetchStartedBeforeImportDone, true, 'WASM compile must overlap with import(jsUrl)');
  // WebGPU adapter probe is deferred (never runs during startup!).
  assert.equal(env.getAdapterProbeCalls(), 0);
  // `?webgl2=1` search parameter is untouched.
  assert.equal(env.win.location.search, '?webgl2=1');

  importResolved = true;
  resolveImport();
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));

  assert.equal(env.wasmInitArg.module_or_path.mode, 'streaming');
  assert.ok(env.win.__gmWebMetrics.marks.wasm_initialized !== undefined);
});

test('gm_web_bridge.js falls back to arrayBuffer + WebAssembly.compile when streaming fails or MIME mismatches', async () => {
  // 1. Streaming throws -> falls back to fetch + arrayBuffer + WebAssembly.compile
  const env1 = await runBridgeInSandbox({
    compileStreamingImpl: async () => {
      throw new TypeError('compileStreaming failed');
    },
  });
  assert.ok(env1.events.some((e) => e.startsWith('compile:')), 'Should fall back to WebAssembly.compile');
  assert.ok(env1.events.includes('wasm.default:buffer'));

  // 2. Non-wasm MIME (application/octet-stream) -> falls back directly to arrayBuffer + compile
  const env2 = await runBridgeInSandbox({
    fetchImpl: async (url, _init, makeResp) => {
      if (String(url).endsWith('.wasm')) {
        return makeResp(url, new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]), {
          headers: { 'content-type': 'application/octet-stream' },
        });
      }
      return makeResp(url, '{}', { headers: { 'content-type': 'application/json' } });
    },
  });
  assert.ok(!env2.events.some((e) => e.startsWith('compileStreaming:')));
  assert.ok(env2.events.includes('wasm.default:buffer'));
});

test('gm_web_bridge.js sends Visit #1 sync-rune-cache with active bundle, precache, loaded resources, and validSharedUrls', async () => {
  const bundleHash = 'a1b2c3d4e5f60718';
  const loadedApng = 'https://gm.example.test/rune-app/shared/2222222222222222/media/desk-secretary-day-animated.png';
  const loadedStatic = `https://gm.example.test/assets/${'e'.repeat(64)}/icons/desk-morning.svg`;
  const env = await runBridgeInSandbox({
    bundleHash,
    resourceEntries: [{ name: loadedApng }, { name: loadedStatic }],
  });

  // Trigger first_frame + route_data_ready and flush scheduled idle callback
  env.win.__gmWebBridge.mark('first_frame');
  env.win.__gmWebBridge.mark('route_data_ready');
  for (const t of env.timers) {
    if (!t.cleared) t.fn();
  }
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));

  assert.equal(env.postedSwMessages.length, 1);
  const msg = env.postedSwMessages[0];
  assert.equal(msg.type, 'sync-rune-cache');
  assert.equal(msg.bundleHash, bundleHash);
  assert.ok(msg.precacheUrls.includes(`/rune-app/${bundleHash}/gm_web_bg.wasm`));
  assert.ok(msg.precacheUrls.includes(`/rune-app/${bundleHash}/gm_web.js`));
  assert.ok(msg.sharedUrls.includes('/rune-app/shared/1111111111111111/fonts/ebgaramond-regular.woff2'));
  assert.ok(msg.sharedUrls.includes('/rune-app/shared/2222222222222222/media/desk-secretary-day-animated.png'));
  assert.ok(msg.sharedUrls.includes(`/assets/${'e'.repeat(64)}/icons/desk-morning.svg`));
  assert.ok(msg.validSharedUrls.includes('/rune-app/shared/2222222222222222/media/desk-secretary-day-animated.png'));
});

test('gm_web_bridge.js one-shot sessionStorage reload guard reloads once on mid-deploy 404 and refuses loops', async () => {
  const bundleHash = 'deadbeef12345678';
  const sharedStorage = new Map();
  const makeSessionStorage = () => ({
    getItem: (k) => (sharedStorage.has(k) ? sharedStorage.get(k) : null),
    setItem: (k, v) => sharedStorage.set(k, String(v)),
    removeItem: (k) => sharedStorage.delete(k),
  });

  const fetch404 = async (url, _init, makeResp) => {
    if (String(url).endsWith('.wasm')) {
      return makeResp(url, 'Not found', { status: 404, headers: { 'content-type': 'text/plain' } });
    }
    return makeResp(url, '{}', { headers: { 'content-type': 'application/json' } });
  };

  // Attempt #1: mid-deploy 404 triggers ONE reload and records sessionStorage guard for bundleHash.
  const first = await runBridgeInSandbox({
    bundleHash,
    sessionStorageImpl: makeSessionStorage(),
    fetchImpl: fetch404,
  });
  assert.equal(first.getReloadCount(), 1, 'First mid-deploy 404 must trigger one reload');
  assert.equal(sharedStorage.get(`gm:bundle-reload:${bundleHash}`), '1');
  assert.equal(first.getFatalBanner().hidden, true);

  // Attempt #2 (same bundleHash after reload): refuses to reload again and displays recovery banner!
  const second = await runBridgeInSandbox({
    bundleHash,
    sessionStorageImpl: makeSessionStorage(),
    fetchImpl: fetch404,
  });
  assert.equal(second.getReloadCount(), 0, 'Second failure for same bundleHash must NOT loop');
  assert.equal(second.getFatalBanner().hidden, false);
  assert.ok(second.getFatalBanner().text.includes('Open classic HTML view'));

  // Broken sessionStorage (throws SecurityError): refuses to reload (guaranteed loop-free).
  const blockedStorage = await runBridgeInSandbox({
    bundleHash,
    sessionStorageImpl: {
      getItem() {
        throw new Error('SecurityError');
      },
      setItem() {
        throw new Error('SecurityError');
      },
    },
    fetchImpl: fetch404,
  });
  assert.equal(blockedStorage.getReloadCount(), 0);
  assert.equal(blockedStorage.getFatalBanner().hidden, false);

  // Offline browser: refuses to reload.
  const offline = await runBridgeInSandbox({
    bundleHash: 'feedface87654321',
    online: false,
    fetchImpl: fetch404,
  });
  assert.equal(offline.getReloadCount(), 0);
  assert.equal(offline.getFatalBanner().hidden, false);
});
