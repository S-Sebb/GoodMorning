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
const BOOT_GUARD_PATH = path.join(ROOT, 'rust', 'crates', 'gm_web', 'web', 'boot_guard.js');

const swCode = fs.readFileSync(SW_PATH, 'utf8');
const authCode = fs.readFileSync(AUTH_PATH, 'utf8');
const bridgeCode = fs.readFileSync(BRIDGE_PATH, 'utf8');
const bootGuardCode = fs.readFileSync(BOOT_GUARD_PATH, 'utf8');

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
  onDeleteCache = null,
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
      if (onDeleteCache) await onDeleteCache(name);
      return stores.delete(name);
    },
  };

  class MockResponse {
    constructor(body, init = {}) {
      const hdrs = new Map();
      for (const [k, v] of Object.entries(init.headers || {})) {
        hdrs.set(k.toLowerCase(), String(v));
      }
      this._hdrs = hdrs;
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
      return new MockResponse(this.body, {
        status: this.status,
        headers: Object.fromEntries(this._hdrs),
      });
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
    fetch: async (req, init) => {
      const url = typeof req === 'string' ? req : req.url;
      fetchedUrls.push(url);
      if (customFetch) return customFetch(url, makeMockResponse, init);
      return makeMockResponse(url, `net:${url}`);
    },
  };
  sandbox.self = sandbox;
  sandbox.addEventListener = (type, fn) => {
    listeners[type] = fn;
  };
  vm.runInNewContext(swCode, sandbox);

  function startFetch(pathname, { mode = 'cors', destination = '' } = {}) {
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
    return { responded, waits };
  }

  async function dispatchFetch(pathname, { mode = 'cors', destination = '', awaitWaitUntil = true } = {}) {
    const { responded, waits } = startFetch(pathname, { mode, destination });
    const resp = responded ? await responded : null;
    if (awaitWaitUntil) await Promise.all(waits);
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
    startFetch,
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

  // Deploy H4 on tab-3 with all 3 live tabs open -> retains at most 1 prior hash (H3 + H4), prunes H2 and sNewApng.
  const h4 = '4444444444444444';
  sw4.setClients([{ id: 'tab-1' }, { id: 'tab-2' }, { id: 'tab-3' }]);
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

  // Live-client prioritization: tab-2 (H3) stays open while tab-3 upgrades H4 -> H5 (no live tab on H4).
  // Must retain live peer tab-2's H3 rather than dead H4!
  const h5 = '5555555555555555';
  sw4.setClients([{ id: 'tab-2' }, { id: 'tab-3' }]);
  await sw4.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: h5,
      precacheUrls: [`/rune-app/${h5}/gm_web_bg.wasm`],
      sharedUrls: [sCommon, sV3Apng],
      validSharedUrls: [sCommon, sV3Apng],
    },
    { id: 'tab-3' },
  );
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h3}/gm_web_bg.wasm`),
    'Live peer tab-2 hash (H3) prioritized over dead H4',
  );
  assert.ok(
    !persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h4}/gm_web_bg.wasm`),
    'Dead H4 pruned when no live tab uses it',
  );
  assert.ok(
    persistentStores.get('rune-app-v1').has(`https://gm.example.test/rune-app/${h5}/gm_web_bg.wasm`),
    'Active H5 retained',
  );
});

test('Closed or superseded tab finishing sync-rune-cache late cannot promote old bundle or evict current bundle', async () => {
  const hA = 'aaaaaaaaaaaaaaaa';
  const hB = 'bbbbbbbbbbbbbbbb';
  let resolveSlowFetchA;
  const slowFetchA = new Promise((resolve) => {
    resolveSlowFetchA = resolve;
  });

  const sw = createSwHarness({
    clientsList: [{ id: 'tab-A' }],
    customFetch: async (url, makeResp) => {
      if (url.includes(hA)) {
        await slowFetchA;
      }
      return makeResp(url, `net:${url}`);
    },
  });

  // Tab A starts warming bundle A, then closes before warming finishes.
  const syncA = sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hA,
      precacheUrls: [`/rune-app/${hA}/gm_web_bg.wasm`],
      sharedUrls: [],
      validSharedUrls: [],
    },
    { id: 'tab-A' },
  );

  // Tab A closes; Tab B opens and completes warming + committing bundle B.
  sw.setClients([{ id: 'tab-B' }]);
  await sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hB,
      precacheUrls: [`/rune-app/${hB}/gm_web_bg.wasm`],
      sharedUrls: [],
      validSharedUrls: [],
    },
    { id: 'tab-B' },
  );

  // Now Tab A's delayed warming finishes and enters the commit queue.
  resolveSlowFetchA();
  await syncA;

  const runeStore = sw.stores.get('rune-app-v1');
  assert.ok(
    runeStore.has(`https://gm.example.test/rune-app/${hB}/gm_web_bg.wasm`),
    'Bundle B must stay cached after closed Tab A finishes warming late',
  );
  assert.ok(
    !runeStore.has(`https://gm.example.test/rune-app/${hA}/gm_web_bg.wasm`),
    'Closed Tab A stray warmed bytes must not linger or replace B',
  );
  const metaResp = runeStore.get('https://gm.example.test/__gm_sw_meta__/rune-state.json');
  const meta = await metaResp.json();
  assert.equal(meta.activeHash, hB, 'Active hash must remain B');

  // Also test still-open superseded tab: Tab C (old bundle C) starts warming BEFORE Tab D (new D),
  // stays open while Tab D commits D, then Tab C finishes warming late -> D stays activeHash & cached!
  const hC = 'cccccccccccccccc';
  const hD = 'dddddddddddddddd';
  let resolveSlowFetchC;
  const slowFetchC = new Promise((resolve) => {
    resolveSlowFetchC = resolve;
  });
  const sw2 = createSwHarness({
    clientsList: [{ id: 'tab-C' }, { id: 'tab-D' }],
    customFetch: async (url, makeResp) => {
      if (url.includes(hC)) await slowFetchC;
      return makeResp(url, `net:${url}`);
    },
  });
  const syncC = sw2.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hC,
      precacheUrls: [`/rune-app/${hC}/gm_web_bg.wasm`],
      sharedUrls: [],
      validSharedUrls: [],
    },
    { id: 'tab-C' },
  );
  await sw2.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hD,
      precacheUrls: [`/rune-app/${hD}/gm_web_bg.wasm`],
      sharedUrls: [],
      validSharedUrls: [],
    },
    { id: 'tab-D' },
  );
  resolveSlowFetchC();
  await syncC;
  const store2 = sw2.stores.get('rune-app-v1');
  assert.ok(store2.has(`https://gm.example.test/rune-app/${hD}/gm_web_bg.wasm`), 'Newer D preserved');
  assert.ok(store2.has(`https://gm.example.test/rune-app/${hC}/gm_web_bg.wasm`), 'Open Tab C preserved');
  const meta2 = await store2.get('https://gm.example.test/__gm_sw_meta__/rune-state.json').json();
  assert.equal(meta2.activeHash, hD, 'Superseded Tab C must not demote activeHash D');
});

test('Direct fetches of a new bundle never evict live tabs before sync-rune-cache completes', async () => {
  const hA = '1111111111111111';
  const hB = '2222222222222222';
  const hC = '3333333333333333';
  const sw = createSwHarness({ clientsList: [{ id: 'tab-A' }, { id: 'tab-B' }] });

  await sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hA,
      precacheUrls: [`/rune-app/${hA}/gm_web_bg.wasm`],
      sharedUrls: [],
      validSharedUrls: [],
    },
    { id: 'tab-A' },
  );
  await sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hB,
      precacheUrls: [`/rune-app/${hB}/gm_web_bg.wasm`],
      sharedUrls: [],
      validSharedUrls: [],
    },
    { id: 'tab-B' },
  );

  // New deploy C begins fetching its JS/WASM while tabs A and B are open, before C boots/syncs.
  await sw.dispatchFetch(`/rune-app/${hC}/gm_web.js`);
  await sw.dispatchFetch(`/rune-app/${hC}/gm_web_bg.wasm`);

  const runeStore = sw.stores.get('rune-app-v1');
  assert.ok(
    runeStore.has(`https://gm.example.test/rune-app/${hA}/gm_web_bg.wasm`),
    'Direct fetch of C must NOT evict live tab A before C syncs',
  );
  assert.ok(
    runeStore.has(`https://gm.example.test/rune-app/${hB}/gm_web_bg.wasm`),
    'Direct fetch of C must NOT evict live tab B before C syncs',
  );
  assert.ok(
    runeStore.has(`https://gm.example.test/rune-app/${hC}/gm_web_bg.wasm`),
    'C is cached on miss',
  );
});

test('Cache-poisoning guards require explicit public + immutable and reject private/no-store/no-cache/non-200/HTML', async () => {
  const cases = [
    { name: '404', opts: { status: 404 } },
    { name: '500', opts: { status: 500 } },
    { name: '206 partial', opts: { status: 206 } },
    { name: 'opaque', opts: { status: 200, type: 'opaque' } },
    { name: 'redirected', opts: { status: 200, redirected: true } },
    {
      name: 'missing public',
      opts: { status: 200, headers: { 'Cache-Control': 'max-age=31536000, immutable' } },
    },
    {
      name: 'missing immutable',
      opts: { status: 200, headers: { 'Cache-Control': 'public, max-age=31536000' } },
    },
    {
      name: 'private + immutable',
      opts: { status: 200, headers: { 'Cache-Control': 'private, max-age=31536000, immutable' } },
    },
    {
      name: 'public + private + immutable',
      opts: { status: 200, headers: { 'Cache-Control': 'public, private, immutable' } },
    },
    {
      name: 'public + no-store + immutable',
      opts: { status: 200, headers: { 'Cache-Control': 'public, no-store, immutable' } },
    },
    {
      name: 'public + no-cache + immutable',
      opts: { status: 200, headers: { 'Cache-Control': 'public, no-cache, immutable' } },
    },
    {
      name: 'no-cache fallback',
      opts: { status: 200, headers: { 'Cache-Control': 'public, no-cache' } },
    },
    {
      name: 'CSRF HTML masquerading as public immutable',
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
  assert.ok(second.getFatalBanner().text.includes('Reload page'));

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

function runBootGuardInSandbox({
  bundleHash = 'deadbeef12345678',
  online = true,
  sessionStorageImpl = null,
} = {}) {
  const storageData = new Map();
  const sessionStorage = sessionStorageImpl || {
    getItem: (k) => (storageData.has(k) ? storageData.get(k) : null),
    setItem: (k, v) => storageData.set(k, String(v)),
    removeItem: (k) => storageData.delete(k),
  };

  let reloadCount = 0;
  let errorListener = null;
  const bootShell = {
    hidden: false,
    attrs: {},
    setAttribute(k, v) {
      this.attrs[k] = v;
    },
  };
  const banner = {
    hidden: true,
    children: [],
    text: '',
    set textContent(v) {
      this.text = v;
      this.children = [];
    },
    get textContent() {
      return this.text;
    },
    appendChild(node) {
      this.children.push(node);
      this.text += node.textContent || '';
    },
  };

  const win = {
    location: {
      origin: 'https://gm.example.test',
      pathname: '/gm',
      search: '?webgl2=1',
      hash: '',
      href: 'https://gm.example.test/gm?webgl2=1',
      reload() {
        reloadCount++;
      },
    },
    sessionStorage,
    addEventListener(type, fn, capture) {
      if (type === 'error' && capture === true) errorListener = fn;
    },
  };

  const bridgeScriptEl = {
    tagName: 'SCRIPT',
    src: `https://gm.example.test/rune-app/${bundleHash}/gm_web_bridge.js`,
  };

  const sandbox = {
    window: win,
    URL,
    navigator: { onLine: online },
    document: {
      querySelector: (sel) => {
        if (sel === 'meta[name="gm-bundle-hash"]') return { content: bundleHash };
        if (sel === 'meta[name="gm-wasm-js"]') return { content: `/rune-app/${bundleHash}/gm_web.js` };
        if (sel === 'script[data-gm-bridge-script="1"]') return bridgeScriptEl;
        return null;
      },
      getElementById: (id) => {
        if (id === 'gm-boot-shell') return bootShell;
        if (id === 'gm-fatal-banner') return banner;
        return null;
      },
      createElement: (tag) => ({ tag, textContent: '', href: '' }),
    },
  };

  vm.runInNewContext(bootGuardCode, sandbox);
  assert.ok(errorListener, 'boot-guard.js must install capture-phase error listener');

  return {
    bridgeScriptEl,
    dispatchError(target) {
      errorListener({ target });
    },
    dispatchScriptError(src) {
      bridgeScriptEl.src = src;
      errorListener({ target: bridgeScriptEl });
    },
    getReloadCount: () => reloadCount,
    bootShell,
    banner,
    storageData,
  };
}

test('boot-guard.js recovers when gm_web_bridge.js itself 404s, reloads at most once, and shares guard key with bridge', async () => {
  const bundleHash = 'cafebabe12345678';
  const sharedStorage = new Map();
  const makeStorage = () => ({
    getItem: (k) => (sharedStorage.has(k) ? sharedStorage.get(k) : null),
    setItem: (k, v) => sharedStorage.set(k, String(v)),
    removeItem: (k) => sharedStorage.delete(k),
  });

  // 1. First load error on versioned `gm_web_bridge.js` -> reloads ONCE and sets shared sessionStorage key.
  const first = runBootGuardInSandbox({ bundleHash, sessionStorageImpl: makeStorage() });
  first.dispatchScriptError(`https://gm.example.test/rune-app/${bundleHash}/gm_web_bridge.js`);
  assert.equal(first.getReloadCount(), 1, 'First gm_web_bridge.js 404 must trigger one reload');
  assert.equal(sharedStorage.get(`gm:bundle-reload:${bundleHash}`), '1');
  assert.equal(first.banner.hidden, true);

  // 2. Second load error on `gm_web_bridge.js` for same bundleHash -> refuses loop and shows recovery banner!
  const second = runBootGuardInSandbox({ bundleHash, sessionStorageImpl: makeStorage() });
  second.dispatchScriptError(`https://gm.example.test/rune-app/${bundleHash}/gm_web_bridge.js`);
  assert.equal(second.getReloadCount(), 0, 'Repeat gm_web_bridge.js 404 must NOT loop');
  assert.equal(second.bootShell.hidden, true, 'Boot shell hidden on unrecoverable failure');
  assert.equal(second.banner.hidden, false, 'Fatal recovery banner shown');
  assert.ok(second.banner.text.includes('Reload page'));

  // 3. Cross-guard deduplication: if boot-guard.js already reloaded once for bundleHash,
  //    a later WASM 404 in gm_web_bridge.js sees the same key and does NOT trigger a 2nd reload.
  const bridgeAfterGuard = await runBridgeInSandbox({
    bundleHash,
    sessionStorageImpl: makeStorage(),
    fetchImpl: async (url, _init, makeResp) => {
      if (String(url).endsWith('.wasm')) {
        return makeResp(url, 'Not found', { status: 404, headers: { 'content-type': 'text/plain' } });
      }
      return makeResp(url, '{}', { headers: { 'content-type': 'application/json' } });
    },
  });
  assert.equal(bridgeAfterGuard.getReloadCount(), 0, 'Total reloads across boot-guard + bridge stay <= 1');
  assert.equal(bridgeAfterGuard.getFatalBanner().hidden, false);

  // 4. Offline or blocked sessionStorage refuses reload and shows recovery banner cleanly.
  const offlineGuard = runBootGuardInSandbox({ bundleHash: '1234567890abcdef', online: false });
  offlineGuard.dispatchScriptError('https://gm.example.test/rune-app/1234567890abcdef/gm_web_bridge.js');
  assert.equal(offlineGuard.getReloadCount(), 0);
  assert.equal(offlineGuard.banner.hidden, false);

  const blockedStorageGuard = runBootGuardInSandbox({
    bundleHash: 'fedcba0987654321',
    sessionStorageImpl: {
      getItem() {
        throw new Error('SecurityError');
      },
      setItem() {
        throw new Error('SecurityError');
      },
    },
  });
  blockedStorageGuard.dispatchScriptError('https://gm.example.test/rune-app/fedcba0987654321/gm_web_bridge.js');
  assert.equal(blockedStorageGuard.getReloadCount(), 0);
  assert.equal(blockedStorageGuard.banner.hidden, false);

  // 5. Negative cases: unrelated versioned assets, preloads, stylesheets, images, and non-bridge scripts
  //    must NOT trigger reloads, show the fatal banner, or consume the reload allowance.
  const negHash = '0011223344556677';
  const negStorage = new Map();
  const negGuard = runBootGuardInSandbox({
    bundleHash: negHash,
    sessionStorageImpl: {
      getItem: (k) => (negStorage.has(k) ? negStorage.get(k) : null),
      setItem: (k, v) => negStorage.set(k, String(v)),
      removeItem: (k) => negStorage.delete(k),
    },
  });
  negGuard.dispatchError({ tagName: 'IMG', src: `https://gm.example.test/rune-app/${negHash}/desk.png` });
  negGuard.dispatchError({ tagName: 'LINK', href: `https://gm.example.test/rune-app/${negHash}/gm_web_shell.css` });
  negGuard.dispatchError({ tagName: 'LINK', href: `https://gm.example.test/rune-app/${negHash}/gm_web_bridge.js` });
  negGuard.dispatchError({ tagName: 'SCRIPT', src: `https://gm.example.test/rune-app/${negHash}/other.js` });
  negGuard.dispatchError({ tagName: 'SCRIPT', src: `https://gm.example.test/rune-app/${negHash}/gm_web_bridge.js` }); // duplicate unmarked script
  negGuard.dispatchError({ tagName: 'SCRIPT', src: 'https://gm.example.test/assets/unrelated.js' });
  assert.equal(negGuard.getReloadCount(), 0, 'Unrelated resource/script errors must not reload');
  assert.equal(negGuard.banner.hidden, true, 'Unrelated resource/script errors must not show fatal banner');
  assert.equal(negStorage.size, 0, 'Unrelated errors must not consume the one-shot reload allowance');

  // After all unrelated errors, a real bridge script failure still gets its one-shot reload.
  negGuard.dispatchScriptError(`https://gm.example.test/rune-app/${negHash}/gm_web_bridge.js`);
  assert.equal(negGuard.getReloadCount(), 1, 'Real bridge script failure still reloads once');
  assert.equal(negStorage.get(`gm:bundle-reload:${negHash}`), '1');
});

test('SW Guard 2 evicts displaced hash and shared assets instead of keeping 3 bundle hashes', async () => {
  const hA = 'aaaa1111aaaa1111';
  const hB = 'bbbb2222bbbb2222';
  const hC = 'cccc3333cccc3333';
  const sharedA = '/rune-app/shared/1111111111111111/only-a.svg';
  const sharedB = '/rune-app/shared/2222222222222222/only-b.svg';
  const sharedC = '/rune-app/shared/3333333333333333/only-c.svg';
  let resolveSlowFetchA;
  const slowFetchA = new Promise((resolve) => {
    resolveSlowFetchA = resolve;
  });

  const sw = createSwHarness({
    clientsList: [{ id: 'tab-A' }, { id: 'tab-B' }, { id: 'tab-C' }],
    customFetch: async (url, makeResp) => {
      if (url.includes(hA)) await slowFetchA;
      return makeResp(url, `net:${url}`);
    },
  });

  const syncA = sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hA,
      precacheUrls: [`/rune-app/${hA}/gm_web_bg.wasm`],
      sharedUrls: [sharedA],
      validSharedUrls: [sharedA],
    },
    { id: 'tab-A' },
  );

  await sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hB,
      precacheUrls: [`/rune-app/${hB}/gm_web_bg.wasm`],
      sharedUrls: [sharedB],
      validSharedUrls: [sharedB],
    },
    { id: 'tab-B' },
  );

  await sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: hC,
      precacheUrls: [`/rune-app/${hC}/gm_web_bg.wasm`],
      sharedUrls: [sharedC],
      validSharedUrls: [sharedC],
    },
    { id: 'tab-C' },
  );

  const staticStore = sw.stores.get('static-assets-v1');
  assert.ok(
    staticStore.has(`https://gm.example.test${sharedB}`),
    'Precondition: hB shared asset is cached before late Guard 2 syncA completes',
  );

  resolveSlowFetchA();
  await syncA;

  const runeStore = sw.stores.get('rune-app-v1');
  const meta = await runeStore.get('https://gm.example.test/__gm_sw_meta__/rune-state.json').json();

  assert.equal(meta.activeHash, hC);
  assert.deepEqual(meta.recentHashes, [hA, hC]);
  assert.ok(runeStore.has(`https://gm.example.test/rune-app/${hC}/gm_web_bg.wasm`));
  assert.ok(runeStore.has(`https://gm.example.test/rune-app/${hA}/gm_web_bg.wasm`));
  assert.ok(
    !runeStore.has(`https://gm.example.test/rune-app/${hB}/gm_web_bg.wasm`),
    'Displaced hB must be evicted so at most 2 bundle hashes stay cached',
  );
  assert.equal(meta.sharedByHash[hB], undefined, 'Displaced hB sharedByHash metadata cleaned');
  assert.ok(staticStore.has(`https://gm.example.test${sharedA}`), 'Retained hA shared asset stays cached');
  assert.ok(staticStore.has(`https://gm.example.test${sharedC}`), 'Active hC shared asset stays cached');
  assert.ok(
    !staticStore.has(`https://gm.example.test${sharedB}`),
    'Displaced hB orphaned shared asset evicted',
  );
});

test('SW offline refresh aborts and deletes offline-<owner> cache on forget-offline race', async () => {
  async function runRace(hookPhase) {
    const stores = new Map();
    const listeners = {};
    const fetchedUrls = [];
    let raceHookCount = 0;
    let openOwnerCalls = 0;
    let forgetAck = null;

    const makeStore = (name) => {
      if (!stores.has(name)) stores.set(name, new Map());
      const map = stores.get(name);
      return {
        async match(req) {
          const key = typeof req === 'string' ? req : req.url;
          return map.get(key) || undefined;
        },
        async put(req, resp) {
          const key = typeof req === 'string' ? req : req.url;
          map.set(key, resp);
        },
        async add() {},
        async keys() {
          return [...map.keys()].map((url) => ({ url }));
        },
        async delete(req) {
          const key = typeof req === 'string' ? req : req.url;
          return map.delete(key);
        },
      };
    };

    class MockResponse {
      constructor(body, init = {}) {
        const hdrs = new Map();
        for (const [k, v] of Object.entries(init.headers || {})) hdrs.set(k.toLowerCase(), String(v));
        this.body = body;
        this.status = init.status ?? 200;
        this.ok = this.status >= 200 && this.status < 300;
        this.type = 'basic';
        this.headers = { get: (k) => hdrs.get(String(k).toLowerCase()) ?? null };
      }
      async text() {
        return String(this.body ?? '');
      }
      clone() {
        return new MockResponse(this.body, { status: this.status });
      }
    }

    const sendForgetOffline = async () => {
      const waits = [];
      listeners.message({
        data: { type: 'forget-offline' },
        source: { id: 'tab-1' },
        ports: [{ postMessage: (msg) => { forgetAck = msg; } }],
        waitUntil: (p) => waits.push(p),
      });
      await Promise.all(waits);
    };

    let keysCalls = 0;
    const caches = {
      async open(name) {
        if (name === 'offline-owner1') openOwnerCalls++;
        const store = makeStore(name);
        if (hookPhase === 'after-open' && name === 'offline-owner1' && raceHookCount === 0) {
          raceHookCount++;
          await sendForgetOffline();
        }
        return store;
      },
      async keys() {
        keysCalls++;
        const current = [...stores.keys()];
        // Call 1 is kept() at start of refresh(); Call 2 is forget(PREFIX + owner) inside refresh().
        if (hookPhase === 'during-forget' && keysCalls === 2 && raceHookCount === 0) {
          raceHookCount++;
          await sendForgetOffline();
        }
        return current;
      },
      async delete(name) {
        return stores.delete(name);
      },
    };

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
      clients: { claim: async () => {}, matchAll: async () => [] },
      setTimeout,
      clearTimeout,
      fetch: async (req) => {
        const url = typeof req === 'string' ? req : req.url;
        fetchedUrls.push(url);
        return new MockResponse('<html>private</html>', {
          status: 200,
          headers: { 'X-GoodMorning-Owner': 'owner1', ETag: '"e1"' },
        });
      },
    };
    sandbox.self = sandbox;
    sandbox.addEventListener = (type, fn) => {
      listeners[type] = fn;
    };
    vm.runInNewContext(swCode, sandbox);

    // Trigger real refresh() directly via update() (activate now defers legacy offline fetches).
    await sandbox.update();

    return { stores, fetchedUrls, raceHookCount, openOwnerCalls, forgetAck };
  }

  const afterOpen = await runRace('after-open');
  assert.equal(afterOpen.raceHookCount, 1, 'after-open race hook must have executed');
  assert.equal(afterOpen.forgetAck?.ok, true, 'forget-offline must acknowledge on MessagePort');
  assert.ok(afterOpen.fetchedUrls.includes('/api/offline/gm'), 'Real refresh() fetched /api/offline/gm');
  assert.ok(
    !afterOpen.stores.has('offline-owner1'),
    'Signed-out offline-owner1 cache must be deleted when stale() trips after caches.open()',
  );

  const duringForget = await runRace('during-forget');
  assert.equal(duringForget.raceHookCount, 1, 'during-forget race hook must have executed');
  assert.equal(duringForget.forgetAck?.ok, true);
  assert.equal(duringForget.openOwnerCalls, 0, 'stale() after forget() must abort before caches.open()');
  assert.ok(!duringForget.stores.has('offline-owner1'));
});

test('SW refresh() omits If-None-Match when cached offline copy has no ETag', async () => {
  const stores = new Map();
  const seenHeaders = [];
  const listeners = {};

  function makeStore(name) {
    if (!stores.has(name)) stores.set(name, new Map());
    const map = stores.get(name);
    return {
      async match(req) {
        const key = typeof req === 'string' ? req : req.url;
        return map.get(key) || undefined;
      },
      async put(req, resp) {
        const key = typeof req === 'string' ? req : req.url;
        map.set(key, resp);
      },
      async add() {},
      async keys() { return [...map.keys()].map((url) => ({ url })); },
      async delete(req) { return map.delete(typeof req === 'string' ? req : req.url); },
    };
  }

  // Pre-seed an offline copy without an ETag header.
  stores.set('offline-owner1', new Map([
    ['/api/offline/gm', { headers: { get: () => null }, text: async () => '{"timezone":"UTC"}', json: async () => ({ timezone: 'UTC' }) }],
    ['/api/offline/gn', { headers: { get: (k) => (k.toLowerCase() === 'etag' ? '"gn-tag"' : null) }, text: async () => '{"timezone":"UTC"}', json: async () => ({ timezone: 'UTC' }) }],
  ]));

  const sandbox = {
    URL, Promise, Set, Map, Array, Object, JSON, String, Number,
    Headers: globalThis.Headers, Intl,
    caches: {
      open: async (name) => makeStore(name),
      keys: async () => [...stores.keys()],
      delete: async (name) => stores.delete(name),
    },
    location: { origin: 'https://gm.example.test' },
    self: null,
    clients: { claim: async () => {}, matchAll: async () => [] },
    setTimeout, clearTimeout,
    fetch: async (path, init = {}) => {
      seenHeaders.push({ path, headers: init.headers || {} });
      return {
        status: 304, ok: false, type: 'basic',
        headers: { get: (k) => (k.toLowerCase() === 'x-goodmorning-owner' ? 'owner1' : null) },
      };
    },
  };
  sandbox.self = sandbox;
  sandbox.addEventListener = (type, fn) => { listeners[type] = fn; };
  vm.runInNewContext(swCode, sandbox);

  await sandbox.update();
  const gmCall = seenHeaders.find((c) => c.path === '/api/offline/gm');
  const gnCall = seenHeaders.find((c) => c.path === '/api/offline/gn');
  assert.ok(gmCall, 'refresh() fetched /api/offline/gm');
  assert.equal('If-None-Match' in gmCall.headers, false, 'Must not send If-None-Match: null');
  assert.equal(gnCall.headers['If-None-Match'], '"gn-tag"', 'Valid ETag is still sent');
});

test('SW activate claims clients immediately and defers legacy offline fetches', async () => {
  const fetched = [];
  const timers = [];
  const listeners = {};
  const sandbox = {
    URL, Promise, Set, Map, Array, Object, JSON, String, Number,
    Headers: globalThis.Headers, Intl,
    caches: {
      open: async () => ({ match: async () => undefined, put: async () => {}, keys: async () => [], delete: async () => false }),
      keys: async () => [],
      delete: async () => false,
    },
    location: { origin: 'https://gm.example.test' },
    self: null,
    clients: { claim: async () => {}, matchAll: async () => [] },
    setTimeout: (fn, delay) => { timers.push({ fn, delay }); return timers.length; },
    clearTimeout: () => {},
    fetch: async (url) => {
      fetched.push(url);
      return { status: 200, ok: true, type: 'basic', headers: { get: () => null } };
    },
  };
  sandbox.self = sandbox;
  sandbox.addEventListener = (type, fn) => { listeners[type] = fn; };
  vm.runInNewContext(swCode, sandbox);

  const waits = [];
  listeners.activate({ waitUntil: (p) => waits.push(p) });
  await Promise.all(waits);

  assert.equal(fetched.length, 0, 'activate must not synchronously fetch /offline/* during Visit #1 boot');
  assert.equal(timers.length, 1, 'activate schedules deferred quiet refresh');
  assert.ok(timers[0].delay >= 3000);
});

test('SW syncRuneCache warms with bounded concurrency (<= 4) and caps shared entries at 64 when unknown', async () => {
  let inflight = 0;
  let maxInflight = 0;
  const h1 = '1111111111111111';
  const h2 = '2222222222222222';
  const sw = createSwHarness({
    clientsList: [{ id: 'tab-1' }, { id: 'tab-2' }],
    customFetch: async (url, makeResp) => {
      inflight++;
      if (inflight > maxInflight) maxInflight = inflight;
      await new Promise((r) => setTimeout(r, 5));
      inflight--;
      return makeResp(url, `net:${url}`);
    },
  });

  const bundleUrls = Array.from({ length: 10 }, (_, i) => `/rune-app/${h1}/chunk-${i}.js`);
  await sw.dispatchMessage({ type: 'sync-rune-cache', bundleHash: h1, precacheUrls: bundleUrls }, { id: 'tab-1' });
  assert.ok(maxInflight > 1, `Expected concurrent warming (>1), got ${maxInflight}`);
  assert.ok(maxInflight <= 4, `Expected bounded concurrency (<=4), got ${maxInflight}`);

  // Seed 75 /rune-app/shared/<sha16>/... entries while h1 has no recorded sharedByHash,
  // then sync h2 with 2 tabs so both h1 and h2 are kept and allKeptHaveSharedSets is false.
  const staticStore = sw.stores.get('static-assets-v1');
  for (let i = 0; i < 75; i++) {
    const sha = i.toString(16).padStart(16, '0');
    const url = `https://gm.example.test/rune-app/shared/${sha}/file-${i}.woff2`;
    staticStore.set(url, makeMockResponse(url, `shared-${i}`));
  }
  await sw.dispatchMessage(
    {
      type: 'sync-rune-cache',
      bundleHash: h2,
      precacheUrls: [`/rune-app/${h2}/gm_web_bg.wasm`],
      validSharedUrls: [],
    },
    { id: 'tab-2' },
  );
  const sharedCount = [...staticStore.keys()].filter((u) => u.includes('/rune-app/shared/')).length;
  assert.equal(sharedCount, 64, 'STATIC_MAX_SHARED safety cap bounds unpruned shared entries to 64');
});

test('SW Rune offline refresh caches /api/offline JSON, Rune offline shells, sanitized bootstrap (no CSRF), and referenced /media/* images, with 503 maintenance fallback', async () => {
  const mediaHash = 'a'.repeat(64);
  const mediaPath = `/media/${mediaHash}.webp`;
  let offline = false;

  const sw = createSwHarness({
    clientsList: [{ id: 'tab-1' }],
    customFetch: async (url, makeResp) => {
      const pathname = new URL(url, 'https://gm.example.test').pathname;
      if (offline) throw new Error('Network offline');
      if (pathname === '/api/offline/gm') {
        return makeResp(
          url,
          JSON.stringify({
            kind: 'gm',
            timezone: 'UTC',
            sections: [{ blocks: [{ stories: [{ image: { src: mediaPath } }] }] }],
          }),
          {
            status: 200,
            headers: {
              'content-type': 'application/json',
              'x-goodmorning-owner': 'owner-abc',
              etag: '"gm-v1"',
            },
          },
        );
      }
      if (pathname === '/api/offline/gn') {
        return makeResp(url, JSON.stringify({ error: 'Not found' }), {
          status: 404,
          headers: {
            'content-type': 'application/json',
            'x-goodmorning-owner': 'owner-abc',
          },
        });
      }
      if (pathname === '/offline/gm') {
        return makeResp(url, '<!doctype html><html data-gm-rune-shell="1"><meta name="briefing-csrf" content=""></html>', {
          status: 200,
          headers: { 'content-type': 'text/html; charset=utf-8' },
        });
      }
      if (pathname === '/api/ui/bootstrap') {
        return makeResp(
          url,
          JSON.stringify({ csrf: 'SECRET-SESSION-TOKEN', language: 'en', timezone: 'UTC' }),
          {
            status: 200,
            headers: {
              'content-type': 'application/json',
              'x-goodmorning-owner': 'owner-abc',
              etag: '"boot-v1"',
            },
          },
        );
      }
      if (pathname === mediaPath) {
        return makeResp(url, 'WEBP-BYTES', {
          status: 200,
          headers: { 'content-type': 'image/webp' },
        });
      }
      return makeResp(url, '<html>maintenance</html>', { status: 503, headers: { 'content-type': 'text/html' } });
    },
  });

  // Trigger refresh via refresh-offline -> wait? Let's invoke directly via /password navigate (calls update() immediately).
  const pwResp = await sw.dispatchFetch('/password', { mode: 'navigate' });
  assert.equal(pwResp.status, 503); // uncached before refresh

  // Now simulate a 200 /password response to trigger immediate update().
  const sw2 = createSwHarness({
    clientsList: [{ id: 'tab-1' }],
    customFetch: async (url, makeResp) => {
      const pathname = new URL(url, 'https://gm.example.test').pathname;
      if (offline) throw new Error('Network offline');
      if (pathname === '/password') {
        return makeResp(url, '<html>password</html>', { status: 200, headers: { 'content-type': 'text/html' } });
      }
      if (pathname === '/api/offline/gm') {
        return makeResp(
          url,
          JSON.stringify({
            kind: 'gm',
            timezone: 'UTC',
            sections: [{ blocks: [{ stories: [{ image: { src: mediaPath } }] }] }],
          }),
          {
            status: 200,
            headers: {
              'content-type': 'application/json',
              'x-goodmorning-owner': 'owner-abc',
              etag: '"gm-v1"',
            },
          },
        );
      }
      if (pathname === '/api/offline/gn') {
        return makeResp(url, JSON.stringify({ error: 'Not found' }), {
          status: 404,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-abc' },
        });
      }
      if (pathname === '/offline/gm') {
        return makeResp(url, '<!doctype html><html data-gm-rune-shell="1"><meta name="briefing-csrf" content=""></html>', {
          status: 200,
          headers: { 'content-type': 'text/html; charset=utf-8' },
        });
      }
      if (pathname === '/api/ui/bootstrap') {
        return makeResp(
          url,
          JSON.stringify({ csrf: 'SECRET-SESSION-TOKEN', language: 'en', timezone: 'UTC' }),
          {
            status: 200,
            headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-abc', etag: '"boot-v1"' },
          },
        );
      }
      if (pathname === mediaPath) {
        return makeResp(url, 'WEBP-BYTES', {
          status: 200,
          headers: { 'content-type': 'image/webp', 'x-goodmorning-owner': 'owner-abc' },
        });
      }
      return makeResp(url, 'ok', { status: 200 });
    },
  });
  await sw2.dispatchFetch('/password', { mode: 'navigate' });

  const ownerStore = sw2.stores.get('offline-owner-abc');
  assert.ok(ownerStore, 'Owner cache must be created');
  assert.ok(ownerStore.has('/api/offline/gm'), 'Caches /api/offline/gm JSON');
  assert.ok(ownerStore.has('/offline/gm'), 'Caches /offline/gm Rune shell');
  assert.ok(ownerStore.has('/api/ui/bootstrap'), 'Caches /api/ui/bootstrap');
  assert.ok(ownerStore.has(mediaPath), 'Caches referenced /media/* image');
  const cachedBoot = await ownerStore.get('/api/ui/bootstrap').json();
  assert.equal(cachedBoot.csrf, '', 'CSRF token must be empty string in cached bootstrap (gm_core serde compat)');

  // Offline navigation to /offline/gm serves cached Rune shell; /gm redirects to /offline/gm;
  // /api/offline/gm and /media/* serve straight from owner cache.
  offline = true;
  const shellHit = await sw2.dispatchFetch('/offline/gm', { mode: 'navigate' });
  assert.equal(shellHit.status, 200);
  assert.ok((await shellHit.text()).includes('data-gm-rune-shell="1"'));
  const navRedirect = await sw2.dispatchFetch('/gm', { mode: 'navigate' });
  assert.equal(navRedirect.status, 302);
  assert.equal(navRedirect.headers.get('location'), '/offline/gm');
  const apiHit = await sw2.dispatchFetch('/api/offline/gm');
  assert.equal(apiHit.status, 200);
  assert.equal((await apiHit.json()).kind, 'gm');
  const mediaHit = await sw2.dispatchFetch(mediaPath, { destination: 'image' });
  assert.equal(mediaHit.status, 200);
  assert.equal(await mediaHit.text(), 'WEBP-BYTES');
});

test('SW keepMedia blocks opaqueredirect, 401/403, mismatched owner, and non-image HTML responses', async () => {
  const mediaPath = `/media/${'e'.repeat(64)}.webp`;
  const runMediaCase = async (mediaResponder) => {
    const fetchCalls = [];
    const sw = createSwHarness({
      clientsList: [{ id: 'tab-1' }],
      customFetch: async (url, makeResp, init) => {
        const pathname = new URL(url, 'https://gm.example.test').pathname;
        fetchCalls.push({ pathname, init: init || {} });
        if (pathname === '/password') {
          return makeResp(url, '<html>pw</html>', { status: 200, headers: { 'content-type': 'text/html' } });
        }
        if (pathname === '/api/offline/gm') {
          return makeResp(
            url,
            JSON.stringify({ kind: 'gm', timezone: 'UTC', sections: [{ blocks: [{ image: { src: mediaPath } }] }] }),
            { status: 200, headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-a' } },
          );
        }
        if (pathname === '/api/offline/gn') {
          return makeResp(url, '{}', { status: 404, headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-a' } });
        }
        if (pathname === '/offline/gm') {
          return makeResp(url, '<!doctype html><html data-gm-rune-shell="1"></html>', {
            status: 200,
            headers: { 'content-type': 'text/html', 'x-goodmorning-owner': 'owner-a' },
          });
        }
        if (pathname === '/api/ui/bootstrap') {
          return makeResp(url, JSON.stringify({ csrf: 'live-csrf' }), {
            status: 200,
            headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-a' },
          });
        }
        if (pathname === mediaPath) {
          return mediaResponder(url, makeResp);
        }
        return makeResp(url, '/* boot-guard */', { status: 200, headers: { 'content-type': 'application/javascript' } });
      },
    });
    await sw.dispatchFetch('/password', { mode: 'navigate' });
    return { sw, fetchCalls };
  };

  // 1. opaqueredirect (e.g. expired session redirect to /login) must abort and purge offline cache.
  const redir = await runMediaCase((url, makeResp) =>
    makeResp(url, '<html data-csrf="secret-login-csrf"></html>', { status: 0, type: 'opaqueredirect', headers: { 'content-type': 'text/html' } }),
  );
  const mediaCall = redir.fetchCalls.find((c) => c.pathname === mediaPath);
  assert.equal(mediaCall.init.redirect, 'manual', 'keepMedia must use redirect: manual');
  assert.equal(mediaCall.init.cache, 'no-store', 'keepMedia must use cache: no-store');
  assert.ok(!redir.sw.stores.has('offline-owner-a'), 'opaqueredirect on media must purge offline cache');

  // 2. 401 and 403 on media must purge offline cache.
  for (const status of [401, 403]) {
    const authLoss = await runMediaCase((url, makeResp) =>
      makeResp(url, 'unauthorized', { status, headers: { 'content-type': 'text/plain' } }),
    );
    assert.ok(!authLoss.sw.stores.has('offline-owner-a'), `HTTP ${status} on media must purge offline cache`);
  }

  // 3. Mismatched X-GoodMorning-Owner on media (account switch between bootstrap and keepMedia) must purge offline cache.
  const wrongOwner = await runMediaCase((url, makeResp) =>
    makeResp(url, 'WEBP', { status: 200, headers: { 'content-type': 'image/webp', 'x-goodmorning-owner': 'owner-b' } }),
  );
  assert.ok(!wrongOwner.sw.stores.has('offline-owner-a'), 'Mismatched owner on media must purge offline-owner-a');
  assert.ok(!wrongOwner.sw.stores.has('offline-owner-b'), 'Mismatched owner on media must not create offline-owner-b');

  // 4. 200 text/html (non-image payload) must never be cached under the media URL.
  const htmlMedia = await runMediaCase((url, makeResp) =>
    makeResp(url, '<html>login csrf</html>', {
      status: 200,
      headers: { 'content-type': 'text/html; charset=utf-8', 'x-goodmorning-owner': 'owner-a' },
    }),
  );
  const store = htmlMedia.sw.stores.get('offline-owner-a');
  assert.ok(store, 'Non-image 200 leaves existing owner cache intact but refuses to store HTML');
  assert.ok(!store.has(mediaPath), 'Non-image text/html must never enter media cache');

  // 5. 200 image/webp WITHOUT X-GoodMorning-Owner must NOT be cached.
  const untaggedMedia = await runMediaCase((url, makeResp) =>
    makeResp(url, 'WEBP-UNTAGGED', { status: 200, headers: { 'content-type': 'image/webp' } }),
  );
  const untaggedStore = untaggedMedia.sw.stores.get('offline-owner-a');
  assert.ok(untaggedStore, 'Untagged media refuses caching without wiping existing owner cache');
  assert.ok(!untaggedStore.has(mediaPath), 'Untagged 200 image/webp must never enter media cache');
});

test('SW immediately reconciles owner on foreground responses and purges on mid-refresh owner mismatch', async () => {
  // 1. Pre-existing offline-alice cache must be purged IMMEDIATELY when Bob receives a foreground response,
  // before any 3s deferred refresh fires, so an immediate offline fallback never leaks Alice's data.
  let bobOffline = false;
  const stores = new Map([
    [
      'offline-alice',
      new Map([
        [
          '/api/offline/gm',
          {
            status: 200,
            ok: true,
            headers: new Map([['content-type', 'application/json']]),
            text: async () => JSON.stringify({ kind: 'gm', greeting: 'Alice private', timezone: 'UTC' }),
            json: async () => ({ kind: 'gm', greeting: 'Alice private', timezone: 'UTC' }),
          },
        ],
        [
          '/offline/gm',
          {
            status: 200,
            ok: true,
            headers: new Map([['content-type', 'text/html']]),
            text: async () => '<!doctype html><html data-gm-rune-shell="1"></html>',
          },
        ],
        [
          '/api/ui/bootstrap',
          {
            status: 200,
            ok: true,
            headers: new Map([['content-type', 'application/json']]),
            text: async () => JSON.stringify({ csrf: '', owner: { username: 'alice' } }),
            json: async () => ({ csrf: '', owner: { username: 'alice' } }),
          },
        ],
      ]),
    ],
  ]);
  const sw = createSwHarness({
    stores,
    customFetch: async (url, makeResp) => {
      if (bobOffline) throw new Error('Network offline');
      const pathname = new URL(url, 'https://gm.example.test').pathname;
      if (pathname === '/api/ui/bootstrap') {
        return makeResp(url, JSON.stringify({ csrf: 'bob-csrf', owner: { username: 'bob' } }), {
          status: 200,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'bob' },
        });
      }
      return makeResp(url, '<!doctype html><html></html>', {
        status: 200,
        headers: { 'content-type': 'text/html', 'x-goodmorning-owner': 'bob' },
      });
    },
  });

  // Foreground bootstrap response for Bob immediately purges Alice's offline cache.
  const bootResp = await sw.dispatchFetch('/api/ui/bootstrap?page=gm');
  assert.equal(bootResp.status, 200);
  assert.ok(!stores.has('offline-alice'), 'Foreground response for Bob must immediately purge offline-alice');

  // Connection drops immediately before deferred refresh: Bob gets network error, NEVER Alice's cached data.
  bobOffline = true;
  const fallbackApi = await sw.dispatchFetch('/api/offline/gm');
  assert.equal(fallbackApi.type, 'error', 'Bob offline fallback must not receive Alice data');
  const fallbackNav = await sw.dispatchFetch('/gm', { mode: 'navigate' });
  assert.equal(fallbackNav.type, 'error', 'Bob offline navigate must not receive Alice shell');

  // 2. Mid-refresh owner mismatch (e.g. /api/offline/gm -> alice, /api/ui/bootstrap -> bob) purges everything.
  const swMismatch = createSwHarness({
    clientsList: [{ id: 'tab-1' }],
    customFetch: async (url, makeResp) => {
      const pathname = new URL(url, 'https://gm.example.test').pathname;
      if (pathname === '/password') {
        return makeResp(url, '<html>pw</html>', { status: 200, headers: { 'content-type': 'text/html' } });
      }
      if (pathname === '/api/offline/gm') {
        return makeResp(url, JSON.stringify({ kind: 'gm', timezone: 'UTC' }), {
          status: 200,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'alice' },
        });
      }
      if (pathname === '/api/offline/gn') {
        return makeResp(url, '{}', {
          status: 404,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'alice' },
        });
      }
      if (pathname === '/offline/gm') {
        return makeResp(url, '<!doctype html><html data-gm-rune-shell="1"></html>', {
          status: 200,
          headers: { 'content-type': 'text/html', 'x-goodmorning-owner': 'alice' },
        });
      }
      if (pathname === '/api/ui/bootstrap') {
        return makeResp(url, JSON.stringify({ csrf: 'bob-csrf' }), {
          status: 200,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'bob' },
        });
      }
      return makeResp(url, 'ok', { status: 200 });
    },
  });
  await swMismatch.dispatchFetch('/password', { mode: 'navigate' });
  assert.ok(!swMismatch.stores.has('offline-alice'), 'Mid-refresh owner mismatch must purge offline-alice');
  assert.ok(!swMismatch.stores.has('offline-bob'), 'Mid-refresh owner mismatch must not leave partial offline-bob');
});

test('SW preserves cached offline shell on preflight 503, caches boot-guard.js, and keeps bundle hash referenced by offline shell until refresh updates it', async () => {
  const oldHash = '1111111111111111';
  const newHash = '2222222222222222';
  let gmStatus = 200;
  let activeShellHash = oldHash;
  let offline = false;

  const sw = createSwHarness({
    clientsList: [{ id: 'tab-1' }],
    customFetch: async (url, makeResp) => {
      if (offline) throw new Error('Network offline');
      const pathname = new URL(url, 'https://gm.example.test').pathname;
      if (pathname === '/password') {
        return makeResp(url, '<html>pw</html>', { status: 200, headers: { 'content-type': 'text/html' } });
      }
      if (pathname === '/api/offline/gm') {
        if (gmStatus === 503) {
          return makeResp(url, JSON.stringify({ error: 'Checking briefing' }), {
            status: 503,
            headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-1' },
          });
        }
        return makeResp(url, JSON.stringify({ kind: 'gm', timezone: 'UTC' }), {
          status: 200,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-1', etag: '"gm-1"' },
        });
      }
      if (pathname === '/api/offline/gn') {
        return makeResp(url, JSON.stringify({ error: 'No saved offline briefing' }), {
          status: 404,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-1' },
        });
      }
      if (pathname === '/offline/gm') {
        return makeResp(
          url,
          `<!doctype html><html data-gm-rune-shell="1"><meta name="gm-bundle-hash" content="${activeShellHash}" /><script type="module" src="/rune-app/${activeShellHash}/gm_web_bridge.js"></script></html>`,
          { status: 200, headers: { 'content-type': 'text/html', 'x-goodmorning-owner': 'owner-1' } },
        );
      }
      if (pathname === '/api/ui/bootstrap') {
        return makeResp(url, JSON.stringify({ csrf: 'secret', language: 'en' }), {
          status: 200,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'owner-1', etag: '"b-1"' },
        });
      }
      if (pathname === '/rune-app/boot-guard.js') {
        return makeResp(url, 'window.__gmBootGuard = true;', {
          status: 200,
          headers: { 'content-type': 'application/javascript; charset=utf-8', 'cache-control': 'no-cache' },
        });
      }
      if (pathname.startsWith('/rune-app/')) {
        return makeResp(url, 'WASM-OR-JS', {
          status: 200,
          headers: { 'content-type': 'application/javascript', 'cache-control': 'public, max-age=31536000, immutable' },
        });
      }
      return makeResp(url, 'ok', { status: 200 });
    },
  });

  // 1. Warm oldHash bundle, then run initial single-edition refresh (GM 200, GN owner-tagged 404).
  await sw.dispatchMessage(
    { type: 'sync-rune-cache', bundleHash: oldHash, precacheUrls: [`/rune-app/${oldHash}/gm_web_bridge.js`] },
    { id: 'tab-1' },
  );
  await sw.dispatchFetch('/password', { mode: 'navigate' });
  const ownerStore = sw.stores.get('offline-owner-1');
  assert.ok(ownerStore.has('/api/offline/gm'), 'Single-edition refresh caches GM JSON');
  assert.ok(ownerStore.has('/offline/gm'), 'Single-edition refresh caches GM shell');
  assert.ok(!ownerStore.has('/api/offline/gn'), '404 GN is not cached');
  assert.ok(
    sw.stores.get('static-assets-v1').has('https://gm.example.test/rune-app/boot-guard.js'),
    'boot-guard.js is cached in static-assets-v1 for clean offline boots',
  );

  // 2. Owner-tagged 503 (briefing preflight) must preserve BOTH /api/offline/gm JSON AND /offline/gm shell.
  gmStatus = 503;
  await sw.dispatchFetch('/password', { mode: 'navigate' });
  assert.ok(ownerStore.has('/api/offline/gm'), 'Preflight 503 must preserve cached GM JSON');
  assert.ok(ownerStore.has('/offline/gm'), 'Preflight 503 must preserve cached GM shell');

  // 3. Deploy rolls to newHash; sync-rune-cache on single tab must NOT prune oldHash while /offline/gm still references oldHash.
  await sw.dispatchMessage(
    { type: 'sync-rune-cache', bundleHash: newHash, precacheUrls: [`/rune-app/${newHash}/gm_web_bridge.js`] },
    { id: 'tab-1' },
  );
  const runeStore = sw.stores.get('rune-app-v1');
  assert.ok(
    runeStore.has(`https://gm.example.test/rune-app/${oldHash}/gm_web_bridge.js`),
    'Previous bundle hash referenced by cached /offline/gm shell must survive until refresh() updates the shell',
  );
  assert.ok(
    runeStore.has(`https://gm.example.test/rune-app/${newHash}/gm_web_bridge.js`),
    'New bundle hash is cached',
  );

  // 4. Once refresh() updates /offline/gm to newHash, oldHash is pruned automatically.
  gmStatus = 200;
  activeShellHash = newHash;
  await sw.dispatchFetch('/password', { mode: 'navigate' });
  assert.ok(
    !runeStore.has(`https://gm.example.test/rune-app/${oldHash}/gm_web_bridge.js`),
    'Old bundle hash is pruned once /offline/gm shell moves to newHash',
  );

  // 5. Offline fetch for /rune-app/boot-guard.js serves cached script without error.
  offline = true;
  const guardResp = await sw.dispatchFetch('/rune-app/boot-guard.js', { destination: 'script' });
  assert.equal(guardResp.status, 200);
  assert.equal(await guardResp.text(), 'window.__gmBootGuard = true;');
});

test('SW reconciles mismatched-owner 503 BEFORE fallback on navigation, offline API, and personal media', async () => {
  const mediaPath = `/media/${'f'.repeat(64)}.webp`;
  const makeAliceStores = () =>
    new Map([
      [
        'offline-alice',
        new Map([
          [
            '/api/offline/gm',
            {
              status: 200,
              ok: true,
              headers: new Map([['content-type', 'application/json']]),
              text: async () => JSON.stringify({ kind: 'gm', greeting: 'Alice secret', timezone: 'UTC' }),
              json: async () => ({ kind: 'gm', greeting: 'Alice secret', timezone: 'UTC' }),
            },
          ],
          [
            '/offline/gm',
            {
              status: 200,
              ok: true,
              headers: new Map([['content-type', 'text/html']]),
              text: async () => '<!doctype html><html data-gm-rune-shell="1">Alice Shell</html>',
            },
          ],
          [
            '/api/ui/bootstrap',
            {
              status: 200,
              ok: true,
              headers: new Map([['content-type', 'application/json']]),
              text: async () => JSON.stringify({ csrf: '', owner: { username: 'alice' } }),
              json: async () => ({ csrf: '', owner: { username: 'alice' } }),
            },
          ],
          [
            mediaPath,
            {
              status: 200,
              ok: true,
              headers: new Map([['content-type', 'image/webp']]),
              text: async () => 'ALICE-PRIVATE-IMAGE',
            },
          ],
        ]),
      ],
    ]);

  // 1. Mismatched-owner 503 on /api/offline/gm must purge offline-alice and return Bob's 503 (NOT Alice's JSON).
  {
    const stores = makeAliceStores();
    const sw = createSwHarness({
      stores,
      customFetch: async (url, makeResp) =>
        makeResp(url, JSON.stringify({ error: 'Bob preflight 503' }), {
          status: 503,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'bob' },
        }),
    });
    const resp = await sw.dispatchFetch('/api/offline/gm');
    assert.equal(resp.status, 503, 'Bob must receive 503, never Alice cached JSON');
    assert.equal((await resp.json()).error, 'Bob preflight 503');
    assert.ok(!stores.has('offline-alice'), 'Mismatched-owner 503 on /api/offline/gm must purge offline-alice');
  }

  // 2. Mismatched-owner 503 on navigation / must purge offline-alice and return Bob's 503 (NOT Alice's shell).
  {
    const stores = makeAliceStores();
    const sw = createSwHarness({
      stores,
      customFetch: async (url, makeResp) =>
        makeResp(url, '<html>Bob unavailable 503</html>', {
          status: 503,
          headers: { 'content-type': 'text/html', 'x-goodmorning-owner': 'bob' },
        }),
    });
    const resp = await sw.dispatchFetch('/', { mode: 'navigate' });
    assert.equal(resp.status, 503, 'Bob must receive 503, never Alice cached shell');
    assert.equal(await resp.text(), '<html>Bob unavailable 503</html>');
    assert.ok(!stores.has('offline-alice'), 'Mismatched-owner 503 on navigation must purge offline-alice');
  }

  // 3. Mismatched-owner 503 on personal media must purge offline-alice and return Bob's 503 (NOT Alice's image).
  {
    const stores = makeAliceStores();
    const sw = createSwHarness({
      stores,
      customFetch: async (url, makeResp) =>
        makeResp(url, 'Bob media unavailable', {
          status: 503,
          headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'bob' },
        }),
    });
    const resp = await sw.dispatchFetch(mediaPath, { destination: 'image' });
    assert.equal(resp.status, 503, 'Bob must receive 503, never Alice cached media');
    assert.ok(!stores.has('offline-alice'), 'Mismatched-owner 503 on media must purge offline-alice');
  }

  // 4. Same-owner 503 (Alice) and ownerless 503 (NGINX outage) still serve Alice's cached data.
  for (const headers of [
    { 'content-type': 'application/json', 'x-goodmorning-owner': 'alice' },
    { 'content-type': 'text/html' },
  ]) {
    const stores = makeAliceStores();
    const sw = createSwHarness({
      stores,
      customFetch: async (url, makeResp) => makeResp(url, 'outage', { status: 503, headers }),
    });
    const apiResp = await sw.dispatchFetch('/api/offline/gm');
    assert.equal(apiResp.status, 200);
    assert.equal((await apiResp.json()).greeting, 'Alice secret');
    const navResp = await sw.dispatchFetch('/', { mode: 'navigate' });
    assert.equal(navResp.status, 200);
    assert.ok((await navResp.text()).includes('Alice Shell'));
    assert.ok(stores.has('offline-alice'));
  }
});

test('SW awaits owner purge before delivering responses and serializes concurrent offline fallbacks behind delayed caches.delete', async () => {
  const stores = new Map([
    [
      'offline-alice',
      new Map([
        [
          '/api/offline/gm',
          {
            status: 200,
            ok: true,
            headers: new Map([['content-type', 'application/json']]),
            text: async () => JSON.stringify({ kind: 'gm', greeting: 'Alice private', timezone: 'UTC' }),
            json: async () => ({ kind: 'gm', greeting: 'Alice private', timezone: 'UTC' }),
          },
        ],
        [
          '/offline/gm',
          {
            status: 200,
            ok: true,
            headers: new Map([['content-type', 'text/html']]),
            text: async () => '<!doctype html><html data-gm-rune-shell="1">Alice Shell</html>',
          },
        ],
      ]),
    ],
  ]);

  let offline = false;
  let deleteStartedResolve;
  const deleteStarted = new Promise((r) => {
    deleteStartedResolve = r;
  });
  let releaseDelete;
  const deleteGate = new Promise((r) => {
    releaseDelete = r;
  });

  const sw = createSwHarness({
    stores,
    onDeleteCache: async (name) => {
      if (name === 'offline-alice') {
        deleteStartedResolve();
        await deleteGate;
      }
    },
    customFetch: async (url, makeResp) => {
      if (offline) throw new Error('Network offline');
      return makeResp(url, JSON.stringify({ csrf: 'bob-csrf', owner: { username: 'bob' } }), {
        status: 200,
        headers: { 'content-type': 'application/json', 'x-goodmorning-owner': 'bob' },
      });
    },
  });

  // Start Bob's foreground bootstrap fetch WITHOUT awaiting waitUntil.
  const fg = sw.startFetch('/api/ui/bootstrap?page=gm');
  let fgResolved = false;
  const fgDone = fg.responded.then((resp) => {
    fgResolved = true;
    return resp;
  });

  // Wait until caches.delete('offline-alice') is actively in flight and blocked on deleteGate.
  await deleteStarted;
  assert.equal(fgResolved, false, 'Foreground response must wait for reconcileOwner() purge before resolving');
  assert.ok(stores.has('offline-alice'), 'Sanity check: delete is still blocked on deleteGate');

  // While caches.delete is still in flight (and waitUntil has NOT been awaited), go offline and fire
  // concurrent offline fallback requests for Bob.
  offline = true;
  let fallbackApiResolved = false;
  let fallbackNavResolved = false;
  const fallbackApi = sw.startFetch('/api/offline/gm').responded.then((resp) => {
    fallbackApiResolved = true;
    return resp;
  });
  const fallbackNav = sw.startFetch('/gm', { mode: 'navigate' }).responded.then((resp) => {
    fallbackNavResolved = true;
    return resp;
  });

  // Flush microtasks: concurrent fallbacks MUST block on pendingForget instead of reading offline-alice.
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(fallbackApiResolved, false, 'Concurrent offline API fallback must wait behind in-flight purge');
  assert.equal(fallbackNavResolved, false, 'Concurrent offline nav fallback must wait behind in-flight purge');

  // Now allow caches.delete('offline-alice') to complete.
  releaseDelete();
  const [fgResp, apiResp, navResp] = await Promise.all([fgDone, fallbackApi, fallbackNav]);
  assert.equal(fgResp.status, 200);
  assert.ok(!stores.has('offline-alice'), 'offline-alice must be deleted');
  assert.equal(apiResp.type, 'error', 'Concurrent offline API fallback must NEVER observe Alice cache');
  assert.equal(navResp.type, 'error', 'Concurrent offline nav fallback must NEVER observe Alice shell');
});
