// Shows notifications, caches Rune WASM bundles and static assets, and keeps the account's latest
// morning and evening briefings (JSON + Rune offline shell + referenced media) for reading offline.
// The account-scoped copies live in one cache named after the account's owner tag (briefing_gateway.py),
// which is deleted as soon as the site answers for nobody, or for another account; auth.js and
// gm_web_bridge.js also delete it at sign-out.
const OFFLINE_KINDS = ['gm', 'gn'];
const OFFLINE_APIS = ['/api/offline/gm', '/api/offline/gn'];
const OFFLINE_SHELLS = ['/offline/gm', '/offline/gn'];
const BOOTSTRAP_API = '/api/ui/bootstrap';
const BOOT_GUARD_PATH = '/rune-app/boot-guard.js';
const PREFIX = 'offline-';
const RUNE_CACHE = 'rune-app-v1';
const STATIC_CACHE = 'static-assets-v1';
const RUNE_META_PATH = '/__gm_sw_meta__/rune-state.json';
const BUNDLE_HASH_RE = /^[0-9a-f]{16}$/;
const RUNE_BUNDLE_RE = /^\/rune-app\/([0-9a-f]{16})\/.+$/;
const RUNE_SHARED_RE = /^\/rune-app\/shared\/([0-9a-f]{16})\/.+$/;
const STATIC_IMMUTABLE_RE = /^\/assets\/([0-9a-f]{64})\/.+$/;
const MEDIA_URL_RE = /^\/(?:media\/(?:thumb-v1\/)?[0-9a-f]{64}\.webp|d\/\d{4}-\d{2}-\d{2}\/media\/[0-9a-f]+\.webp|api\/avatar\/image\/[0-9a-f]{64}\.png)$/;
const STATIC_MAX_ASSETS = 160;
const STATIC_MAX_SHARED = 64;
const WARM_CONCURRENCY = 4;
let runePruneQueue = Promise.resolve();
let syncSeqCounter = 0;
let lastCommittedSyncSeq = 0;
let refreshing = null;
let again = false;
let quiet = null;
// Tracks in-flight offline cache purges and owner reconciliations so concurrent fallback reads
// wait for any pending deletion without deadlocking re-entrant purges.
const activePurges = new Set();
// Raised whenever the copies are forgotten, so a refresh already under way never writes them back.
let generation = 0;

self.addEventListener('install', () => self.skipWaiting());
// Claim clients immediately without contending with Visit #1 Rune boot; defer offline snapshot fetches.
self.addEventListener('activate', event => event.waitUntil(self.clients.claim().then(() => { updateWhenQuiet(); })));
// Finishing a briefing in place does not navigate, so gm_web asks for an offline refresh here.
// Rune web pages send `sync-rune-cache` after boot/handover to warm Visit #1 and prune old bundles.
self.addEventListener('message', event => {
  if (event.data?.type === 'refresh-offline') event.waitUntil(updateWhenQuiet());
  else if (event.data?.type === 'forget-offline') {
    event.waitUntil(
      forgetAll().finally(() => {
        try { event.ports?.[0]?.postMessage({ok: true}); } catch {}
      })
    );
  }
  else if (event.data?.type === 'sync-rune-cache') event.waitUntil(syncRuneCache(event.data, event.source));
});

self.addEventListener('fetch', event => {
  const request = event.request;
  const url = new URL(request.url);
  if (request.method !== 'GET' || url.origin !== self.location.origin) return;
  const runeMatch = RUNE_BUNDLE_RE.exec(url.pathname);
  if (runeMatch) {
    event.respondWith(immutableAsset(request, RUNE_CACHE, runeMatch[1], event));
    return;
  }
  if (RUNE_SHARED_RE.test(url.pathname) || STATIC_IMMUTABLE_RE.test(url.pathname)) {
    event.respondWith(immutableAsset(request, STATIC_CACHE, null, event));
    return;
  }
  if (url.pathname === BOOT_GUARD_PATH) {
    event.respondWith(bootGuardAsset(request, event));
    return;
  }
  if (request.mode === 'navigate') {
    event.respondWith((async () => {
      let response;
      try {
        response = await fetch(request);
      } catch {
        return offlineNavigate(request);
      }
      // The sign-in page means nobody is signed in here; the password page may mean a password change is due.
      // Neither waits, so a connection lost right after never leaves the copies behind.
      const path = url.pathname;
      const finalPath = response.url ? new URL(response.url, self.location.origin).pathname : path;
      if (response.status === 401 || response.status === 403 || (response.ok && (path === '/login' || finalPath === '/login'))) {
        await forgetAll();
        return response;
      }
      // Always reconcile owner BEFORE checking 502/503/504 fallback or returning the response so an
      // owner-tagged response (including preflight/unavailable 503) for another account purges the
      // prior account's offline cache immediately instead of serving it.
      await reconcileOwner(response);
      if (failed(response)) return offlineNavigate(request, response);
      event.waitUntil(response.ok && path === '/password' ? update() : updateWhenQuiet());
      return response;
    })());
    return;
  }
  if (OFFLINE_APIS.includes(url.pathname) || url.pathname === BOOTSTRAP_API) {
    event.respondWith((async () => {
      let response;
      try {
        response = await fetch(request);
      } catch {
        return offlineApi(url.pathname);
      }
      if (response.status === 401 || response.status === 403) {
        await forgetAll();
        return response;
      }
      await reconcileOwner(response);
      if (failed(response)) return offlineApi(url.pathname, response);
      return response;
    })());
    return;
  }
  if (MEDIA_URL_RE.test(url.pathname) || ['style', 'script', 'font', 'image'].includes(request.destination)) {
    // Online, everything comes from the network as before; offline, cached media and static files come from cache.
    const keptFile = async otherwise => {
      const offlineCache = await kept();
      if (offlineCache) {
        const hit = await offlineCache.match(url.pathname, {ignoreVary: true})
          || await offlineCache.match(request, {ignoreVary: true});
        if (hit) return hit;
      }
      try {
        const staticCache = await caches.open(STATIC_CACHE);
        const hit = await staticCache.match(url.origin + url.pathname, {ignoreVary: true});
        if (hit) return hit;
      } catch {
        // Ignore Cache Storage errors.
      }
      return otherwise;
    };
    event.respondWith((async () => {
      let response;
      try {
        response = await fetch(request);
      } catch {
        return keptFile(Response.error());
      }
      if ((response.status === 401 || response.status === 403) && MEDIA_URL_RE.test(url.pathname)) {
        await forgetAll();
        return response;
      }
      await reconcileOwner(response);
      if (failed(response)) return keptFile(response);
      return response;
    })());
  }
});

function parseCacheControlTokens(headerValue) {
  return (headerValue || '')
    .toLowerCase()
    .split(',')
    .map(part => part.trim().split('=')[0].trim())
    .filter(Boolean);
}

// Strict cache-poisoning guard for immutable caches (`rune-app-v1` and `static-assets-v1`):
// requires explicit `public` + `immutable` (note: browser Fetch filters `Set-Cookie` from JS,
// so server/gateway invariants guarantee zero `Set-Cookie` on immutable routes) and rejects
// `private`, `no-store`, `no-cache`, redirects, non-200, non-`basic`, and `text/html` payloads.
function isCacheableImmutableResponse(requestUrl, response) {
  if (!response || !response.ok || response.status !== 200) return false;
  if (response.type !== 'basic' || response.redirected) return false;
  const reqUrl = new URL(requestUrl, self.location.origin);
  if (reqUrl.origin !== self.location.origin) return false;
  if (response.url) {
    const finalUrl = new URL(response.url, self.location.origin);
    if (finalUrl.origin !== self.location.origin || finalUrl.pathname !== reqUrl.pathname) {
      return false;
    }
  }
  const headers = response.headers;
  if (!headers || typeof headers.get !== 'function') return false;
  const ccTokens = parseCacheControlTokens(headers.get('Cache-Control'));
  if (!ccTokens.includes('public') || !ccTokens.includes('immutable')) return false;
  if (
    ccTokens.includes('private') ||
    ccTokens.includes('no-store') ||
    ccTokens.includes('no-cache')
  ) {
    return false;
  }
  const contentType = (headers.get('Content-Type') || '').toLowerCase();
  if (contentType.includes('text/html')) return false;
  return true;
}

function runeMetaUrl() {
  return self.location.origin + RUNE_META_PATH;
}

function defaultRuneMeta() {
  return {
    activeHash: null,
    previousHash: null,
    recentHashes: [],
    sharedByHash: {},
    clientHashes: {},
  };
}

function makeJsonResponse(payload, extraHeaders = {}) {
  const serialized = JSON.stringify(payload);
  const headers = {'Content-Type': 'application/json', ...extraHeaders};
  if (typeof Response === 'function') {
    return new Response(serialized, {headers});
  }
  const normalized = {};
  for (const [k, v] of Object.entries(headers)) normalized[k.toLowerCase()] = String(v);
  return {
    status: 200,
    ok: true,
    type: 'basic',
    headers: {get: key => normalized[String(key).toLowerCase()] ?? null},
    text: async () => serialized,
    json: async () => JSON.parse(serialized),
  };
}

async function readRuneMeta(cache) {
  const meta = defaultRuneMeta();
  try {
    const entry = await cache.match(runeMetaUrl());
    if (!entry) return meta;
    const raw = typeof entry.json === 'function'
      ? await entry.json()
      : JSON.parse(typeof entry.text === 'function' ? await entry.text() : String(entry.body || '{}'));
    if (!raw || typeof raw !== 'object') return meta;
    if (typeof raw.activeHash === 'string' && BUNDLE_HASH_RE.test(raw.activeHash)) {
      meta.activeHash = raw.activeHash;
    }
    if (typeof raw.previousHash === 'string' && BUNDLE_HASH_RE.test(raw.previousHash)) {
      meta.previousHash = raw.previousHash;
    }
    if (Array.isArray(raw.recentHashes)) {
      for (const h of raw.recentHashes) {
        if (typeof h === 'string' && BUNDLE_HASH_RE.test(h) && !meta.recentHashes.includes(h)) {
          meta.recentHashes.push(h);
        }
      }
    }
    if (raw.sharedByHash && typeof raw.sharedByHash === 'object') {
      for (const [h, list] of Object.entries(raw.sharedByHash)) {
        if (!BUNDLE_HASH_RE.test(h) || !Array.isArray(list)) continue;
        meta.sharedByHash[h] = [...new Set(list.filter(p => typeof p === 'string' && RUNE_SHARED_RE.test(p)))];
      }
    }
    if (raw.clientHashes && typeof raw.clientHashes === 'object') {
      for (const [cid, h] of Object.entries(raw.clientHashes)) {
        if (typeof cid === 'string' && typeof h === 'string' && BUNDLE_HASH_RE.test(h)) {
          meta.clientHashes[cid] = h;
        }
      }
    }
  } catch {
    return defaultRuneMeta();
  }
  return meta;
}

async function writeRuneMeta(cache, meta) {
  await cache.put(runeMetaUrl(), makeJsonResponse(meta));
}

async function offlineShellBundleHashes() {
  const hashes = new Set();
  try {
    const offlineCache = await kept();
    if (!offlineCache) return hashes;
    for (const shellPath of OFFLINE_SHELLS) {
      const entry = await offlineCache.match(shellPath, {ignoreVary: true});
      if (!entry || typeof entry.text !== 'function') continue;
      const html = await entry.clone().text();
      for (const match of html.matchAll(/\/rune-app\/([0-9a-f]{16})\//g)) {
        hashes.add(match[1]);
      }
      const metaMatch = /name=["']gm-bundle-hash["'][^>]*content=["']([0-9a-f]{16})["']/.exec(html);
      if (metaMatch) hashes.add(metaMatch[1]);
    }
  } catch {
    // Ignore Cache Storage or body read errors.
  }
  return hashes;
}

async function pruneRuneCacheKeys(runeCache, keepHashes) {
  for (const entry of await runeCache.keys()) {
    const pathname = new URL(entry.url).pathname;
    if (pathname === RUNE_META_PATH) continue;
    const match = RUNE_BUNDLE_RE.exec(pathname);
    if (!match || !keepHashes.has(match[1])) await runeCache.delete(entry);
  }
}

async function pruneRuneAfterOfflineRefresh() {
  await enqueueRuneOp(async () => {
    try {
      const runeCache = await caches.open(RUNE_CACHE);
      const meta = await readRuneMeta(runeCache);
      const keepHashes = new Set(meta.recentHashes);
      if (meta.activeHash) keepHashes.add(meta.activeHash);
      if (keepHashes.size === 0) return;
      for (const h of await offlineShellBundleHashes()) keepHashes.add(h);
      await pruneRuneCacheKeys(runeCache, keepHashes);
    } catch {
      // Ignore Cache Storage errors.
    }
  });
}

async function boundStaticAssetsCache(staticCache, capShared = false) {
  try {
    const assetEntries = [];
    const sharedEntries = [];
    for (const entry of await staticCache.keys()) {
      const pathname = new URL(entry.url).pathname;
      if (STATIC_IMMUTABLE_RE.test(pathname)) assetEntries.push(entry);
      else if (capShared && RUNE_SHARED_RE.test(pathname)) sharedEntries.push(entry);
    }
    while (assetEntries.length > STATIC_MAX_ASSETS) {
      const oldest = assetEntries.shift();
      await staticCache.delete(oldest);
    }
    if (capShared) {
      while (sharedEntries.length > STATIC_MAX_SHARED) {
        const oldest = sharedEntries.shift();
        await staticCache.delete(oldest);
      }
    }
  } catch {
    // Ignore Cache Storage errors.
  }
}

async function runBounded(items, concurrency, worker) {
  const queue = [...items];
  const limit = Math.min(concurrency, queue.length);
  await Promise.all(Array.from({length: limit}, async () => {
    while (queue.length > 0) {
      await worker(queue.shift());
    }
  }));
}

function enqueueRuneOp(fn) {
  runePruneQueue = runePruneQueue
    .then(fn)
    .catch(() => {});
  return runePruneQueue;
}

function normalizeSameOriginPath(rawUrl) {
  if (typeof rawUrl !== 'string' || !rawUrl) return null;
  try {
    const parsed = new URL(rawUrl, self.location.origin);
    if (parsed.origin !== self.location.origin) return null;
    return parsed.pathname;
  } catch {
    return null;
  }
}

async function warmCacheUrl(cache, pathname) {
  const fullUrl = self.location.origin + pathname;
  try {
    const existing = await cache.match(fullUrl, {ignoreVary: true});
    if (existing) return;
    const response = await fetch(fullUrl, {credentials: 'same-origin'});
    if (isCacheableImmutableResponse(fullUrl, response)) {
      await cache.put(fullUrl, response);
    }
  } catch {
    // Individual asset warming failure must never abort warming remaining assets.
  }
}

// Visit #1 warming and restart-safe multi-tab pruning triggered by `gm_web_bridge.js`.
// Warms active bundle and shared/static assets FIRST, then inside the serialized commit step:
// - Discards closed/dead source tabs and superseded syncs so late warming never evicts a newer bundle.
// - <= 1 open tab/client: immediately deletes all superseded `<bundle_hash>` entries.
// - > 1 open tabs/clients: retains at most 1 prior `<bundle_hash>`, prioritizing actual live
//   peer client hashes intersected with `clients.matchAll()`, so open tabs don't break.
// - Unreferenced `/rune-app/shared/<sha16>/` entries are pruned only once all retained
//   bundles have known shared sets so no active or retained tab loses a shared asset.
async function syncRuneCache(message, sourceClient) {
  const bundleHash = typeof message?.bundleHash === 'string' ? message.bundleHash.trim() : '';
  if (!BUNDLE_HASH_RE.test(bundleHash)) return;
  const startedSeq = ++syncSeqCounter;
  const sourceId = sourceClient && typeof sourceClient.id === 'string' ? sourceClient.id : null;

  const bundleToWarm = new Set();
  const staticToWarm = new Set();
  const validSharedPaths = new Set();
  const hasExplicitValidShared = Array.isArray(message.validSharedUrls);

  const classify = rawUrl => {
    const pathname = normalizeSameOriginPath(rawUrl);
    if (!pathname) return;
    const bundleMatch = RUNE_BUNDLE_RE.exec(pathname);
    if (bundleMatch) {
      if (bundleMatch[1] === bundleHash) bundleToWarm.add(pathname);
      return;
    }
    if (RUNE_SHARED_RE.test(pathname)) {
      staticToWarm.add(pathname);
      validSharedPaths.add(pathname);
      return;
    }
    if (STATIC_IMMUTABLE_RE.test(pathname)) {
      staticToWarm.add(pathname);
    }
  };

  if (Array.isArray(message.precacheUrls)) {
    for (const url of message.precacheUrls) classify(url);
  }
  if (Array.isArray(message.sharedUrls)) {
    for (const url of message.sharedUrls) classify(url);
  }
  if (hasExplicitValidShared) {
    for (const url of message.validSharedUrls) {
      const pathname = normalizeSameOriginPath(url);
      if (pathname && RUNE_SHARED_RE.test(pathname)) validSharedPaths.add(pathname);
    }
  }

  let runeCache;
  let staticCache;
  try {
    [runeCache, staticCache] = await Promise.all([
      caches.open(RUNE_CACHE),
      caches.open(STATIC_CACHE),
    ]);
  } catch {
    return;
  }

  // If a deferred offline refresh was scheduled by `activate`, push it past Rune warming.
  if (quiet) updateWhenQuiet();

  // Warm active bundle and shared/static assets BEFORE pruning anything, with bounded concurrency.
  await runBounded(bundleToWarm, WARM_CONCURRENCY, pathname => warmCacheUrl(runeCache, pathname));
  await runBounded(staticToWarm, WARM_CONCURRENCY, pathname => warmCacheUrl(staticCache, pathname));
  if (quiet) updateWhenQuiet();

  await enqueueRuneOp(async () => {
    try {
      const meta = await readRuneMeta(runeCache);
      let openClients = [];
      try {
        openClients = await self.clients.matchAll({type: 'window', includeUncontrolled: true});
      } catch {
        openClients = [];
      }
      const liveIds = new Set(openClients.map(client => client && client.id).filter(Boolean));

      // Guard 1: If the originating tab closed while warming, discard this stale sync so it
      // can never promote its old bundle or evict a newer live bundle; clean up any stray
      // bytes it warmed outside the currently committed `recentHashes`.
      if (sourceId && !liveIds.has(sourceId)) {
        if (meta.recentHashes.length > 0) {
          const keepOnDiscard = new Set(meta.recentHashes);
          for (const h of await offlineShellBundleHashes()) keepOnDiscard.add(h);
          await pruneRuneCacheKeys(runeCache, keepOnDiscard);
        }
        return;
      }

      const nextClientHashes = {};
      for (const [cid, h] of Object.entries(meta.clientHashes)) {
        if (liveIds.has(cid)) nextClientHashes[cid] = h;
      }
      if (sourceId) nextClientHashes[sourceId] = bundleHash;
      meta.clientHashes = nextClientHashes;

      const recordSharedForHash = targetHash => {
        if (hasExplicitValidShared) {
          meta.sharedByHash[targetHash] = [...validSharedPaths];
        } else if (validSharedPaths.size > 0) {
          meta.sharedByHash[targetHash] = [
            ...new Set([...(meta.sharedByHash[targetHash] || []), ...validSharedPaths]),
          ];
        }
      };

      // Guard 2: If a newer sync already committed while this still-open tab was warming,
      // never demote or evict `meta.activeHash`; keep at most two recent hashes and prune any
      // displaced bundle or shared asset references.
      if (startedSeq < lastCommittedSyncSeq && meta.activeHash) {
        if (bundleHash !== meta.activeHash && openClients.length > 1) {
          meta.previousHash = bundleHash;
          meta.recentHashes = [bundleHash, meta.activeHash];
        }
        const keepHashes = new Set(
          meta.recentHashes.length > 0 ? meta.recentHashes : [meta.activeHash],
        );
        if (keepHashes.has(bundleHash)) recordSharedForHash(bundleHash);
        for (const h of Object.keys(meta.sharedByHash)) {
          if (!keepHashes.has(h)) delete meta.sharedByHash[h];
        }
        await writeRuneMeta(runeCache, meta);
        const pruneKeep = new Set(keepHashes);
        for (const h of await offlineShellBundleHashes()) pruneKeep.add(h);
        await pruneRuneCacheKeys(runeCache, pruneKeep);
        const allKeptHaveSharedSets = [...pruneKeep].every(h => Array.isArray(meta.sharedByHash[h]));
        if (allKeptHaveSharedSets) {
          const referencedShared = new Set();
          for (const h of pruneKeep) {
            for (const p of meta.sharedByHash[h]) referencedShared.add(p);
          }
          for (const entry of await staticCache.keys()) {
            const pathname = new URL(entry.url).pathname;
            if (RUNE_SHARED_RE.test(pathname) && !referencedShared.has(pathname)) {
              await staticCache.delete(entry);
            }
          }
        }
        await boundStaticAssetsCache(staticCache, !allKeptHaveSharedSets);
        return;
      }

      lastCommittedSyncSeq = startedSeq;

      const keepHashes = new Set([bundleHash]);
      let retainedPrior = null;
      if (openClients.length > 1) {
        // Prioritize actual live peer client hashes intersected with `clients.matchAll()`
        // so an open older tab is never evicted in favor of an already-closed tab's hash.
        const peerHashes = [...new Set(
          Object.entries(nextClientHashes)
            .filter(([cid, h]) => cid !== sourceId && h !== bundleHash && BUNDLE_HASH_RE.test(h))
            .map(([, h]) => h),
        )];
        if (peerHashes.length > 0) {
          if (meta.activeHash && peerHashes.includes(meta.activeHash)) {
            retainedPrior = meta.activeHash;
          } else {
            for (let i = meta.recentHashes.length - 1; i >= 0; i--) {
              if (peerHashes.includes(meta.recentHashes[i])) {
                retainedPrior = meta.recentHashes[i];
                break;
              }
            }
            if (!retainedPrior) retainedPrior = peerHashes[peerHashes.length - 1];
          }
        }
        // Fallback only when another open window has not reported its client hash yet.
        if (!retainedPrior && meta.activeHash && meta.activeHash !== bundleHash) {
          retainedPrior = meta.activeHash;
        }
        if (!retainedPrior && meta.previousHash && meta.previousHash !== bundleHash) {
          retainedPrior = meta.previousHash;
        }
        if (!retainedPrior) {
          for (let i = meta.recentHashes.length - 1; i >= 0; i--) {
            if (meta.recentHashes[i] !== bundleHash) {
              retainedPrior = meta.recentHashes[i];
              break;
            }
          }
        }
        if (retainedPrior) keepHashes.add(retainedPrior);
      }

      meta.activeHash = bundleHash;
      meta.previousHash = retainedPrior;
      meta.recentHashes = retainedPrior ? [retainedPrior, bundleHash] : [bundleHash];

      recordSharedForHash(bundleHash);
      for (const h of Object.keys(meta.sharedByHash)) {
        if (!keepHashes.has(h)) delete meta.sharedByHash[h];
      }

      await writeRuneMeta(runeCache, meta);
      const pruneKeep = new Set(keepHashes);
      for (const h of await offlineShellBundleHashes()) pruneKeep.add(h);
      await pruneRuneCacheKeys(runeCache, pruneKeep);

      const allKeptHaveSharedSets = [...pruneKeep].every(h => Array.isArray(meta.sharedByHash[h]));
      if (allKeptHaveSharedSets) {
        const referencedShared = new Set();
        for (const h of pruneKeep) {
          for (const p of meta.sharedByHash[h]) referencedShared.add(p);
        }
        for (const entry of await staticCache.keys()) {
          const pathname = new URL(entry.url).pathname;
          if (RUNE_SHARED_RE.test(pathname) && !referencedShared.has(pathname)) {
            await staticCache.delete(entry);
          }
        }
      }
      await boundStaticAssetsCache(staticCache, !allKeptHaveSharedSets);
    } catch {
      // Cache Storage failure must never destabilize the worker.
    }
  });
}

function isCacheableBootGuardResponse(response) {
  if (!response || !response.ok || response.status !== 200) return false;
  if (response.type !== 'basic' || response.redirected) return false;
  const contentType = (response.headers?.get?.('Content-Type') || '').toLowerCase();
  return contentType.includes('javascript');
}

async function bootGuardAsset(request, event) {
  const cacheKey = self.location.origin + BOOT_GUARD_PATH;
  const fallback = async otherwise => {
    try {
      const staticCache = await caches.open(STATIC_CACHE);
      const hit = await staticCache.match(cacheKey, {ignoreVary: true});
      if (hit) return hit;
    } catch {
      // Ignore Cache Storage errors.
    }
    return otherwise;
  };
  let response;
  try {
    response = await fetch(request);
  } catch {
    return fallback(Response.error());
  }
  if (failed(response)) return fallback(response);
  if (isCacheableBootGuardResponse(response)) {
    const copy = response.clone();
    event.waitUntil((async () => {
      try {
        const staticCache = await caches.open(STATIC_CACHE);
        await staticCache.put(cacheKey, copy);
      } catch {
        // Ignore Cache Storage errors.
      }
    })());
  }
  return response;
}

async function warmBootGuard() {
  const cacheKey = self.location.origin + BOOT_GUARD_PATH;
  try {
    const staticCache = await caches.open(STATIC_CACHE);
    const response = await fetch(cacheKey, {credentials: 'same-origin', redirect: 'manual', cache: 'no-store'});
    if (isCacheableBootGuardResponse(response)) {
      await staticCache.put(cacheKey, response);
    }
  } catch {
    // Non-fatal: boot-guard.js is also cached on live fetches.
  }
}

// Immediately clears stale offline caches when a foreground response names a different account owner,
// closing any cross-account offline read window before a deferred refresh runs. Registered in
// `activePurges` synchronously so concurrent fallback reads wait for any in-flight purge.
function reconcileOwner(response) {
  const responseOwner = response?.headers?.get?.('X-GoodMorning-Owner');
  if (!responseOwner) return Promise.resolve();
  return trackOfflinePurge(async () => {
    try {
      const names = (await caches.keys()).filter(key => key.startsWith(PREFIX));
      if (names.some(name => name !== PREFIX + responseOwner)) {
        cancelPendingRefresh();
        await deleteOfflineCaches();
      }
    } catch {
      // Ignore Cache Storage errors.
    }
  });
}

// Cache-first storage for immutable bundle and shared/static assets. Direct fetches NEVER
// evict existing bundles so loading a new deploy in another tab cannot break live tabs before
// `sync-rune-cache` completes.
async function immutableAsset(request, cacheName, _bundleHash, event) {
  const url = new URL(request.url);
  const cacheKey = url.origin + url.pathname;
  let cache = null;
  try {
    cache = await caches.open(cacheName);
    const hit = await cache.match(cacheKey, {ignoreVary: true});
    if (hit) return hit;
  } catch {
    cache = null;
  }
  let response;
  try {
    response = await fetch(request);
  } catch {
    if (cacheName === STATIC_CACHE) {
      const offlineHit = await (await kept())?.match(request, {ignoreVary: true});
      if (offlineHit) return offlineHit;
    }
    return Response.error();
  }
  if (cacheName === STATIC_CACHE && failed(response)) {
    const offlineHit = await (await kept())?.match(request, {ignoreVary: true});
    if (offlineHit) return offlineHit;
  }
  if (cache && isCacheableImmutableResponse(request.url, response)) {
    const copy = response.clone();
    event.waitUntil((async () => {
      try {
        await cache.put(cacheKey, copy);
        if (STATIC_IMMUTABLE_RE.test(url.pathname)) {
          await boundStaticAssetsCache(cache);
        }
      } catch {
        // Ignore quota / private-mode / corrupt Cache Storage write errors.
      }
    })());
  }
  return response;
}

// NGINX in front of a stopped gateway, a deployment pause or an unavailable secretary: the server, not the connection.
function failed(response) {
  return [502, 503, 504].includes(response.status);
}

// A refresh asked for while one runs follows it once, so the newest page load always gets its own check.
function update() {
  if (refreshing) {
    again = true;
    return refreshing;
  }
  refreshing = (async () => {
    do {
      again = false;
      await refresh().catch(() => {});
    } while (again);
  })().finally(() => { refreshing = null; });
  return refreshing;
}

// Defer background snapshot refreshes until the page has loaded its own files and settled;
// quick navigations refresh once, after the last one.
function updateWhenQuiet() {
  if (quiet) clearTimeout(quiet.timer);
  else {
    let done;
    quiet = {settled: new Promise(resolve => { done = resolve; })};
    quiet.done = done;
  }
  const waiting = quiet;
  waiting.timer = setTimeout(() => { quiet = null; update().then(waiting.done); }, 3000);
  return waiting.settled;
}

function cancelPendingRefresh() {
  generation++;
  again = false;
  if (quiet) {
    clearTimeout(quiet.timer);
    const waiting = quiet;
    quiet = null;
    waiting.done();
  }
}

async function deleteOfflineCaches(except) {
  try {
    for (const name of await caches.keys()) {
      if (name.startsWith(PREFIX) && name !== except) await caches.delete(name);
    }
  } catch {
    // Ignore Cache Storage errors.
  }
}

function trackOfflinePurge(work) {
  let promise;
  promise = Promise.resolve()
    .then(work)
    .catch(() => {})
    .finally(() => { activePurges.delete(promise); });
  activePurges.add(promise);
  return promise;
}

async function waitForOfflinePurges() {
  while (activePurges.size > 0) {
    await Promise.all([...activePurges]);
  }
}

async function kept() {
  await waitForOfflinePurges();
  const name = (await caches.keys()).find(key => key.startsWith(PREFIX));
  return name && caches.open(name);
}

function forgetAll() {
  cancelPendingRefresh();
  return forget();
}

function forget(except) {
  return trackOfflinePurge(() => deleteOfflineCaches(except));
}

async function readJsonEntry(response) {
  if (!response) return null;
  try {
    return typeof response.json === 'function'
      ? await response.json()
      : JSON.parse(await response.text());
  } catch {
    return null;
  }
}

async function offlineApi(pathname, failure) {
  const cache = await kept();
  const cached = cache && await cache.match(pathname, {ignoreVary: true});
  if (cached) return cached;
  return failure || Response.error();
}

// Offline/outage navigation fallback: serves the cached Rune SPA offline shell when the account
// has a cached offline edition, otherwise preserves the server's 502/503/504 maintenance page.
async function offlineNavigate(request, failure) {
  const cache = await kept();
  if (!cache) return failure || Response.error();
  const apiCopies = await Promise.all(OFFLINE_APIS.map(path => cache.match(path, {ignoreVary: true})));
  if (!apiCopies.some(Boolean)) return failure || Response.error();
  const payloads = await Promise.all(apiCopies.map(readJsonEntry));
  const zone = payloads.find(p => p && typeof p.timezone === 'string')?.timezone;
  let hour = 12;
  try {
    hour = Number(new Intl.DateTimeFormat('en', {timeZone: zone, hour: 'numeric', hourCycle: 'h23'}).format());
  } catch {
    hour = new Date().getHours();
  }
  const pathname = new URL(request.url).pathname;
  const wanted = (pathname.match(/\/(gm|gn)(?:\.html)?$/) || [])[1] || (hour >= 4 && hour < 17 ? 'gm' : 'gn');
  const order = wanted === 'gm' ? [0, 1] : [1, 0];
  const chosenIndex = order.find(index => apiCopies[index]);
  const chosenKind = OFFLINE_KINDS[chosenIndex];
  const targetShell = `/offline/${chosenKind}`;
  const shell = await cache.match(targetShell, {ignoreVary: true})
    || await cache.match(OFFLINE_SHELLS[1 - chosenIndex], {ignoreVary: true});
  if (!shell) return failure || Response.error();
  if (pathname !== targetShell && pathname !== '/' && pathname !== '/index.html') {
    return new Response(null, {status: 302, headers: {Location: targetShell}});
  }
  return shell;
}

function collectMediaPaths(value, out) {
  if (!value) return;
  if (typeof value === 'string') {
    const pathname = normalizeSameOriginPath(value);
    if (pathname && MEDIA_URL_RE.test(pathname)) out.add(pathname);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collectMediaPaths(item, out);
    return;
  }
  if (typeof value === 'object') {
    for (const entry of Object.values(value)) collectMediaPaths(entry, out);
  }
}

async function sanitizeBootstrapResponse(response, owner) {
  const payload = await readJsonEntry(response);
  if (!payload || typeof payload !== 'object') return null;
  // Never store a live session CSRF token inside offline Cache Storage.
  // Empty string matches gm_core::bootstrap::BootstrapResponse (`pub csrf: String`).
  const sanitized = {...payload, csrf: ''};
  const extra = {};
  const etag = response.headers?.get?.('ETag');
  if (etag) extra.ETag = etag;
  if (owner) extra['X-GoodMorning-Owner'] = owner;
  return makeJsonResponse(sanitized, extra);
}

async function refresh() {
  const started = generation;
  const stale = () => generation !== started;
  let cache = await kept();
  let owner = null;
  const refreshShellKinds = new Set();

  for (let i = 0; i < OFFLINE_APIS.length; i++) {
    const apiPath = OFFLINE_APIS[i];
    const kind = OFFLINE_KINDS[i];
    const copy = cache && await cache.match(apiPath, {ignoreVary: true});
    const etag = copy?.headers?.get?.('ETag');
    const headers = {Accept: 'application/json'};
    if (etag) headers['If-None-Match'] = etag;
    const response = await fetch(apiPath, {cache: 'no-store', redirect: 'manual', headers});
    // A redirect to sign-in or the password page, or a refusal: nobody this device may keep a copy for.
    if (response.type === 'opaqueredirect' || response.status === 401 || response.status === 403) return forgetAll();
    const responseOwner = response.headers?.get?.('X-GoodMorning-Owner');
    if (!responseOwner || stale()) return;  // Maintenance or an outage: keep what this device has.
    if (owner && responseOwner !== owner) return forgetAll();
    owner = responseOwner;
    await forget(PREFIX + owner);
    if (stale()) return;
    cache = await caches.open(PREFIX + owner);
    if (stale()) {
      await caches.delete(PREFIX + owner);
      return;
    }
    if (response.status === 200) {
      await cache.put(apiPath, response);
      if (stale()) {
        await caches.delete(PREFIX + owner);
        return;
      }
      refreshShellKinds.add(kind);
    } else if (response.status === 304) {
      if (copy) refreshShellKinds.add(kind);
    } else if (response.status === 404) {
      await cache.delete(apiPath);  // No saved edition this week.
      await cache.delete(`/offline/${kind}`);
    }
    // Any other status (e.g. preflight HTTP 503): preserve both cached JSON and cached shell untouched.
  }

  if (!cache || !owner || stale()) return;

  // Refresh the read-only Rune SPA offline shells (which carry zero CSRF tokens) for 200/304 editions.
  // Never delete a shell whose cached JSON snapshot is preserved (e.g. during preflight HTTP 503).
  for (const kind of OFFLINE_KINDS) {
    const shellPath = `/offline/${kind}`;
    if (!refreshShellKinds.has(kind)) {
      const hasJson = await cache.match(`/api/offline/${kind}`, {ignoreVary: true});
      if (!hasJson) await cache.delete(shellPath);
      continue;
    }
    const shellRes = await fetch(shellPath, {cache: 'no-store', redirect: 'manual'});
    if (shellRes.type === 'opaqueredirect' || shellRes.status === 401 || shellRes.status === 403) return forgetAll();
    const shellOwner = shellRes.headers?.get?.('X-GoodMorning-Owner');
    if (shellOwner && shellOwner !== owner) return forgetAll();
    if (stale()) {
      await caches.delete(PREFIX + owner);
      return;
    }
    const contentType = (shellRes.headers?.get?.('Content-Type') || '').toLowerCase();
    if (shellRes.status === 200 && contentType.includes('text/html')) {
      await cache.put(shellPath, shellRes);
      if (stale()) {
        await caches.delete(PREFIX + owner);
        return;
      }
    }
  }

  // Refresh sanitized `/api/ui/bootstrap` (CSRF set to '') for offline appearance/language metadata.
  const existingBootstrap = await cache.match(BOOTSTRAP_API, {ignoreVary: true});
  const bootEtag = existingBootstrap?.headers?.get?.('ETag');
  const bootHeaders = {Accept: 'application/json'};
  if (bootEtag) bootHeaders['If-None-Match'] = bootEtag;
  const bootRes = await fetch(BOOTSTRAP_API, {cache: 'no-store', redirect: 'manual', headers: bootHeaders});
  if (bootRes.type === 'opaqueredirect' || bootRes.status === 401 || bootRes.status === 403) return forgetAll();
  const bootOwner = bootRes.headers?.get?.('X-GoodMorning-Owner');
  if (bootOwner && bootOwner !== owner) return forgetAll();
  if (stale()) {
    await caches.delete(PREFIX + owner);
    return;
  }
  if (bootRes.status === 200) {
    const cleanBoot = await sanitizeBootstrapResponse(bootRes, owner);
    if (cleanBoot && !stale()) {
      await cache.put(BOOTSTRAP_API, cleanBoot);
      if (stale()) {
        await caches.delete(PREFIX + owner);
        return;
      }
    }
  }

  if (!stale()) await keepMedia(cache, owner, stale);
  if (!stale()) await warmBootGuard();
  if (!stale()) await pruneRuneAfterOfflineRefresh();
}

// Keeps exactly the `/media/*` (and custom avatar) images referenced by the cached JSON snapshots
// and prunes unreferenced media entries from the owner cache.
async function keepMedia(cache, owner, stale) {
  const media = new Set();
  for (const path of [...OFFLINE_APIS, BOOTSTRAP_API]) {
    const entry = await cache.match(path, {ignoreVary: true});
    const payload = await readJsonEntry(entry);
    if (payload) collectMediaPaths(payload, media);
  }
  const preserved = new Set([...OFFLINE_APIS, ...OFFLINE_SHELLS, BOOTSTRAP_API, ...media]);
  for (const request of await cache.keys()) {
    const pathname = new URL(request.url, self.location.origin).pathname;
    if (!preserved.has(pathname)) await cache.delete(request);
  }
  await runBounded(media, WARM_CONCURRENCY, async pathname => {
    if (stale() || await cache.match(pathname, {ignoreVary: true})) return;
    try {
      const response = await fetch(pathname, {credentials: 'same-origin', redirect: 'manual', cache: 'no-store'});
      if (response.type === 'opaqueredirect' || response.status === 401 || response.status === 403) {
        await forgetAll();
        return;
      }
      const mediaOwner = response.headers?.get?.('X-GoodMorning-Owner');
      if (mediaOwner && mediaOwner !== owner) {
        await forgetAll();
        return;
      }
      if (!mediaOwner) return;
      const contentType = (response.headers?.get?.('Content-Type') || '').toLowerCase();
      if (response.status === 200 && contentType.startsWith('image/') && !stale()) {
        await cache.put(pathname, response);
        if (stale()) await caches.delete(PREFIX + owner);
      }
    } catch {
      // Individual media caching failures never abort other offline assets.
    }
  });
}

self.addEventListener('push', event => {
  const message = event.data.json();
  event.waitUntil((async () => {
    // Status updates are already on screen while GoodMorning is in front; reminders always show.
    if (!['events', 'gm', 'gn'].includes(message.kind)) {
      const windows = await clients.matchAll({type: 'window', includeUncontrolled: true});
      if (windows.some(window => window.focused && window.visibilityState === 'visible')) return;
    }
    await self.registration.showNotification(message.title, {
      body: message.body, tag: message.tag, data: {url: message.url}, icon: '/icons/app-192.png'
    });
  })());
});

self.addEventListener('notificationclick', event => {
  event.notification.close();
  const url = new URL(event.notification.data.url, self.location.origin);
  if (url.origin !== self.location.origin) return;
  event.waitUntil((async () => {
    // navigate() works only on pages this worker controls, and a click allows a single
    // focus() or openWindow(), so navigate first and spend the click on focus last.
    const open = (await clients.matchAll({type: 'window'})).find(window => 'navigate' in window);
    if (!open) return clients.openWindow(url.href);
    const navigated = await open.navigate(url.href);
    return (navigated || open).focus();
  })());
});
