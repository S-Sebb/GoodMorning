// Thin browser-only host bridge for GoodMorning's Rune Web WASM app (`gm_web`).
// Zero inline scripts are used so GoodMorning's strict CSP (`script-src 'self' 'wasm-unsafe-eval'`)
// stays intact without `'unsafe-inline'`.

const bootStartMs = performance.now();
const metrics = {
  bootStartMs,
  marks: {},
  gpuFallback: null,
  adapterProbe: null,
  panics: [],
};
window.__gmWebMetrics = metrics;

// Lazy read-only WebGPU adapter diagnostic probe (never runs on script parse so it never
// competes with Rune's own WebGPU adapter lock during startup). Exposed on demand as
// `window.__gmProbeAdapter()` and scheduled lazily 2 s after `web.handover.done` + `route_data_ready`.
let adapterProbePromise = null;
let adapterProbeTimer = null;
let handoverDone = false;
let routeDataReady = false;

function probeAdapter() {
  if (adapterProbeTimer !== null) {
    window.clearTimeout(adapterProbeTimer);
    adapterProbeTimer = null;
  }
  if (metrics.adapterProbe) {
    return Promise.resolve(metrics.adapterProbe);
  }
  if (adapterProbePromise) {
    return adapterProbePromise;
  }
  if (typeof navigator === 'undefined' || !navigator.gpu || typeof navigator.gpu.requestAdapter !== 'function') {
    metrics.adapterProbe = { supported: false, available: false, durationMs: 0 };
    return Promise.resolve(metrics.adapterProbe);
  }
  const probeStart = performance.now();
  adapterProbePromise = navigator.gpu
    .requestAdapter()
    .then((adapter) => {
      const durationMs = Math.round((performance.now() - probeStart) * 10) / 10;
      if (!adapter) {
        metrics.adapterProbe = { supported: true, available: false, durationMs };
        return metrics.adapterProbe;
      }
      const rawInfo = adapter.info || null;
      const isFallbackAdapter =
        rawInfo && typeof rawInfo.isFallbackAdapter === 'boolean'
          ? rawInfo.isFallbackAdapter
          : typeof adapter.isFallbackAdapter === 'boolean'
            ? adapter.isFallbackAdapter
            : null;
      metrics.adapterProbe = {
        supported: true,
        available: true,
        isFallbackAdapter,
        info: rawInfo
          ? {
              vendor: rawInfo.vendor || '',
              architecture: rawInfo.architecture || '',
              device: rawInfo.device || '',
              description: rawInfo.description || '',
            }
          : null,
        durationMs,
      };
      return metrics.adapterProbe;
    })
    .catch((err) => {
      metrics.adapterProbe = {
        supported: true,
        available: false,
        durationMs: Math.round((performance.now() - probeStart) * 10) / 10,
        error: String(err),
      };
      return metrics.adapterProbe;
    });
  return adapterProbePromise;
}

window.__gmProbeAdapter = probeAdapter;

function maybeScheduleLazyAdapterProbe() {
  if (metrics.adapterProbe || adapterProbePromise || adapterProbeTimer !== null) return;
  if (!handoverDone || !routeDataReady) return;
  adapterProbeTimer = window.setTimeout(() => {
    adapterProbeTimer = null;
    if (typeof window.requestIdleCallback === 'function') {
      window.requestIdleCallback(() => {
        probeAdapter();
      }, { timeout: 1000 });
    } else {
      probeAdapter();
    }
  }, 2000);
}

function noteHandoverSettled() {
  if (handoverDone) return;
  handoverDone = true;
  maybeScheduleLazyAdapterProbe();
  maybeTriggerIdleServiceWorkerSync();
}

if (typeof performance !== 'undefined' && typeof performance.getEntriesByName === 'function') {
  if (performance.getEntriesByName('web.handover.done', 'mark').length > 0) {
    handoverDone = true;
  } else if (typeof PerformanceObserver === 'function') {
    try {
      const observer = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          if (entry.name === 'web.handover.done') {
            observer.disconnect();
            noteHandoverSettled();
            return;
          }
        }
      });
      observer.observe({ type: 'mark', buffered: true });
    } catch {
      // Older browsers without `buffered` mark observer fall back on `route_data_ready` / fallback event.
    }
  }
}

const params = new URLSearchParams(window.location.search);
if (params.get('cpu') === '1') {
  window.RUNE_CPU_FIRST = 'only';
  handoverDone = true;
}
if (params.get('webgl2') === '1') {
  window.RUNE_FORCE_WEBGL2 = true;
}

function readMeta(name) {
  const el = document.querySelector(`meta[name="${name}"]`);
  return el && el.content ? el.content.trim() : '';
}

const BUNDLE_HASH_RE = /^[0-9a-f]{16}$/;
const RUNE_BUNDLE_PATH_RE = /^\/rune-app\/([0-9a-f]{16})\/.+$/;
const RUNE_SHARED_PATH_RE = /^\/rune-app\/shared\/[0-9a-f]{16}\/.+$/;
const STATIC_ASSET_PATH_RE = /^\/assets\/[0-9a-f]{64}\/.+$/;
const RELOAD_GUARD_PREFIX = 'gm:bundle-reload:';

function readBundleHash() {
  const explicit = readMeta('gm-bundle-hash');
  if (BUNDLE_HASH_RE.test(explicit)) return explicit;
  const jsUrl = readMeta('gm-wasm-js');
  const match = RUNE_BUNDLE_PATH_RE.exec(jsUrl);
  return match ? match[1] : '';
}

function readJsonMeta(name, fallback) {
  const raw = readMeta(name);
  if (!raw) return fallback;
  try {
    return JSON.parse(raw);
  } catch {
    return fallback;
  }
}

function sameOriginPathname(rawUrl) {
  if (typeof rawUrl !== 'string' || !rawUrl) return null;
  try {
    const parsed = new URL(rawUrl, window.location.origin);
    if (parsed.origin !== window.location.origin) return null;
    return parsed.pathname;
  } catch {
    return null;
  }
}

function collectCacheSyncPayload() {
  const bundleHash = readBundleHash();
  if (!BUNDLE_HASH_RE.test(bundleHash)) return null;
  const precacheUrls = new Set();
  const sharedUrls = new Set();
  const validSharedUrls = new Set();

  const classifyWarmUrl = (rawUrl) => {
    const pathname = sameOriginPathname(rawUrl);
    if (!pathname) return;
    const bundleMatch = RUNE_BUNDLE_PATH_RE.exec(pathname);
    if (bundleMatch) {
      if (bundleMatch[1] === bundleHash) precacheUrls.add(pathname);
      return;
    }
    if (RUNE_SHARED_PATH_RE.test(pathname)) {
      sharedUrls.add(pathname);
      validSharedUrls.add(pathname);
      return;
    }
    if (STATIC_ASSET_PATH_RE.test(pathname)) {
      sharedUrls.add(pathname);
    }
  };

  const metaPrecache = readJsonMeta('gm-precache-urls', []);
  if (Array.isArray(metaPrecache)) {
    for (const url of metaPrecache) classifyWarmUrl(url);
  }
  classifyWarmUrl(readMeta('gm-wasm-js'));
  classifyWarmUrl(readMeta('gm-wasm-bin'));

  const assetMap = readJsonMeta('gm-asset-urls', {});
  if (assetMap && typeof assetMap === 'object') {
    for (const url of Object.values(assetMap)) {
      const pathname = sameOriginPathname(url);
      if (pathname && RUNE_SHARED_PATH_RE.test(pathname)) {
        validSharedUrls.add(pathname);
      }
    }
  }

  // Merge immutable bundle/shared/static resources actually loaded by this visit
  // (e.g. active desk APNG, icons, scenery, active style fonts) so Visit #1 warms
  // them straight from the HTTP cache without prefetching unused variants.
  if (typeof performance !== 'undefined' && typeof performance.getEntriesByType === 'function') {
    try {
      for (const entry of performance.getEntriesByType('resource')) {
        if (entry && typeof entry.name === 'string') classifyWarmUrl(entry.name);
      }
    } catch {
      // Ignore environments without Resource Timing support.
    }
  }

  return {
    type: 'sync-rune-cache',
    bundleHash,
    precacheUrls: [...precacheUrls],
    sharedUrls: [...sharedUrls],
    validSharedUrls: [...validSharedUrls],
  };
}

function reloadGuardKey(bundleHash) {
  return `${RELOAD_GUARD_PREFIX}${bundleHash || readMeta('gm-wasm-js') || 'default'}`;
}

function isMidDeployAssetError(err) {
  if (typeof navigator !== 'undefined' && navigator.onLine === false) return false;
  if (!err) return false;
  if (err.isBundleAssetError === true || err.redirected === true) return true;
  if (err.status === 404 || err.status === 410) return true;
  if (typeof WebAssembly !== 'undefined' && typeof WebAssembly.CompileError === 'function' && err instanceof WebAssembly.CompileError) {
    return true;
  }
  const msg = String(err.message || err).toLowerCase();
  if (err.name === 'TypeError') {
    return (
      msg.includes('failed to fetch') ||
      msg.includes('importing a module script failed') ||
      msg.includes('dynamically imported module') ||
      msg.includes('load failed') ||
      msg.includes('networkerror') ||
      msg.includes('mime')
    );
  }
  return msg.includes('failed to fetch dynamically imported module');
}

function tryMidDeployReload(reason, err) {
  if (err !== undefined && !isMidDeployAssetError(err)) return false;
  if (typeof navigator !== 'undefined' && navigator.onLine === false) return false;
  const bundleHash = readBundleHash();
  const key = reloadGuardKey(bundleHash);
  try {
    if (typeof window.sessionStorage === 'undefined' || window.sessionStorage === null) {
      return false;
    }
    if (window.sessionStorage.getItem(key) === '1') {
      return false;
    }
    window.sessionStorage.setItem(key, '1');
  } catch {
    // If sessionStorage is unavailable, refuse to reload to guarantee zero reload loops.
    return false;
  }
  metrics.midDeployReload = { bundleHash, reason };
  window.location.reload();
  return true;
}

function cleanupStaleReloadGuards() {
  const currentKey = reloadGuardKey(readBundleHash());
  try {
    if (typeof window.sessionStorage === 'undefined' || window.sessionStorage === null) return;
    for (const key of Object.keys(window.sessionStorage)) {
      if (key.startsWith(RELOAD_GUARD_PREFIX) && key !== currentKey) {
        window.sessionStorage.removeItem(key);
      }
    }
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

function resolveBootstrapPage() {
  const rawPath = window.location.pathname.replace(/\.html$/, '');
  const defaultRoute = readMeta('gm-default-route');
  const effectivePath = (rawPath === '/' || rawPath === '/index') && defaultRoute ? defaultRoute : rawPath;
  if (effectivePath.startsWith('/offline/')) return null;
  if (effectivePath === '/gn' || (effectivePath.startsWith('/d/') && effectivePath.endsWith('/gn'))) return 'gn';
  if (effectivePath === '/schedule') return 'schedule';
  if (effectivePath === '/letters' || effectivePath.startsWith('/letters/')) return 'letters';
  if (effectivePath === '/about-me') return 'about-me';
  if (effectivePath === '/initialize') return 'initialize';
  if (effectivePath === '/chat') {
    return params.get('mode') === 'initialize' ? 'initialize' : 'chat';
  }
  return 'gm';
}

// Kick off `GET /api/ui/bootstrap?page=...` IN PARALLEL with WASM download & instantiation so
// initial bootstrap JSON is already ready as soon as Rune starts.
const initialBootstrapPage = resolveBootstrapPage();
if (initialBootstrapPage) {
  const url = `/api/ui/bootstrap?page=${encodeURIComponent(initialBootstrapPage)}`;
  window.__gmBootstrapPrefetch = {
    page: initialBootstrapPage,
    promise: fetch(url, {
      method: 'GET',
      mode: 'same-origin',
      credentials: 'include',
      cache: 'no-cache',
      headers: { Accept: 'application/json' },
    })
      .then(async (res) => ({
        status: res.status,
        contentType: res.headers.get('content-type') || '',
        retryAfter: res.headers.get('retry-after') || '',
        body: await res.text(),
      }))
      .catch((err) => ({ error: String(err) })),
  };
}

// Defer Service Worker registration and Visit #1 cache warming until after
// `first_frame` / handover / idle so cold load never contends with SW evaluation
// or precache fetches.
let swRegistrationScheduled = false;
let swSyncStarted = false;
let swFallbackTimer = null;

async function syncRuneCache() {
  if (swSyncStarted || !('serviceWorker' in navigator)) return false;
  swSyncStarted = true;
  if (swFallbackTimer !== null) {
    window.clearTimeout(swFallbackTimer);
    swFallbackTimer = null;
  }
  try {
    const reg = await navigator.serviceWorker.register('/sw.js');
    const readyReg = await navigator.serviceWorker.ready;
    const worker =
      (readyReg && readyReg.active) ||
      (reg && reg.active) ||
      navigator.serviceWorker.controller;
    const payload = collectCacheSyncPayload();
    if (worker && payload) {
      worker.postMessage(payload);
      return true;
    }
  } catch {
    // Service Worker registration or messaging failure must never disrupt the app.
  }
  return false;
}

function scheduleServiceWorkerRegistration() {
  if (swRegistrationScheduled || !('serviceWorker' in navigator)) return;
  swRegistrationScheduled = true;
  const runIdleSync = () => {
    if (swSyncStarted) return;
    if (typeof window.requestIdleCallback === 'function') {
      window.requestIdleCallback(() => {
        syncRuneCache();
      }, { timeout: 2500 });
    } else {
      window.setTimeout(() => {
        syncRuneCache();
      }, 1500);
    }
  };
  if (handoverDone && routeDataReady) {
    runIdleSync();
  } else {
    // Ensure Visit #1 warming still runs even if `web.handover.done` never fires
    // (e.g. WebGL2 / CPU-only fallback or browsers without buffered mark observer).
    swFallbackTimer = window.setTimeout(runIdleSync, 2500);
  }
}

function maybeTriggerIdleServiceWorkerSync() {
  if (!swRegistrationScheduled || swSyncStarted) return;
  if (!handoverDone || !routeDataReady) return;
  if (swFallbackTimer !== null) {
    window.clearTimeout(swFallbackTimer);
    swFallbackTimer = null;
  }
  if (typeof window.requestIdleCallback === 'function') {
    window.requestIdleCallback(() => {
      syncRuneCache();
    }, { timeout: 2500 });
  } else {
    window.setTimeout(() => {
      syncRuneCache();
    }, 1500);
  }
}

let bootShellDismissed = false;
let bootProgressValue = 6;
function isBootZh() {
  const lang = (document.documentElement && document.documentElement.lang) || '';
  return lang.toLowerCase().startsWith('zh');
}

function setBootProgress(pct, stageText) {
  if (bootShellDismissed) return;
  const clamped = Math.max(bootProgressValue, Math.min(100, Math.round(pct)));
  bootProgressValue = clamped;
  const fill = document.getElementById('gm-boot-bar-fill');
  if (fill) {
    fill.style.width = `${clamped}%`;
  }
  const bar = document.getElementById('gm-boot-bar');
  if (bar && typeof bar.setAttribute === 'function') {
    bar.setAttribute('aria-valuenow', String(clamped));
  }
  const pctEl = document.getElementById('gm-boot-pct');
  if (pctEl) {
    pctEl.textContent = `${clamped}%`;
  }
  if (stageText) {
    const stageEl = document.getElementById('gm-boot-stage');
    if (stageEl) {
      stageEl.textContent = stageText;
    }
  }
}

function dismissBootShell() {
  if (bootShellDismissed) return;
  setBootProgress(100, isBootZh() ? '已就绪' : 'Ready');
  bootShellDismissed = true;
  const shell = document.getElementById('gm-boot-shell');
  if (!shell) return;
  shell.setAttribute('aria-busy', 'false');
  shell.classList.add('gm-boot-shell-done');
  const reduced =
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const hide = () => {
    shell.hidden = true;
    shell.remove();
  };
  if (reduced) {
    hide();
  } else {
    window.setTimeout(hide, 220);
  }
}

const banner = document.getElementById('gm-fatal-banner');
function showFatalBanner(message) {
  dismissBootShell();
  if (!banner) return;
  banner.textContent = '';
  const text = document.createElement('span');
  text.textContent = `${message} `;
  const link = document.createElement('a');
  const fallbackUrl = new URL(window.location.href);
  fallbackUrl.searchParams.set('ui', 'legacy');
  link.href = `${fallbackUrl.pathname}${fallbackUrl.search}${fallbackUrl.hash}`;
  link.textContent = 'Open classic HTML view';
  banner.appendChild(text);
  banner.appendChild(link);
  banner.hidden = false;
}

window.addEventListener('runegpufallback', (event) => {
  metrics.gpuFallback = event.detail || { stage: 'init', reason: 'fallback' };
  noteHandoverSettled();
});

window.addEventListener('runepanic', (event) => {
  const detail = event.detail || {};
  metrics.panics.push(detail);
  const msg = detail.message || 'Unexpected rendering error';
  showFatalBanner(`GoodMorning encountered a rendering error: ${msg}`);
});

function decodeVapidKey(base64Url) {
  const normalized = base64Url.replace(/-/g, '+').replace(/_/g, '/');
  const padding = '='.repeat((4 - (normalized.length % 4)) % 4);
  const raw = atob(normalized + padding);
  return Uint8Array.from(raw, (ch) => ch.charCodeAt(0));
}

function browserLabel() {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua)
    ? 'Edge'
    : /Firefox\//.test(ua)
      ? 'Firefox'
      : /Chrome\//.test(ua)
        ? 'Chrome'
        : /Safari\//.test(ua)
          ? 'Safari'
          : 'Browser';
  const os = /Android/.test(ua)
    ? 'Android'
    : /iPhone|iPad/.test(ua)
      ? 'iOS'
      : /Windows/.test(ua)
        ? 'Windows'
        : /Mac OS/.test(ua)
          ? 'macOS'
          : /Linux/.test(ua)
            ? 'Linux'
            : '';
  return os ? `${browser} on ${os}` : browser;
}

function forgetCheckins() {
  try {
    for (const key of Object.keys(localStorage)) {
      if (key.startsWith('goodmorningCheckin:')) {
        localStorage.removeItem(key);
      }
    }
  } catch {
    // Ignore storage errors in restricted environments.
  }
}

async function postJsonWithCsrf(path, csrf, payload) {
  const res = await fetch(path, {
    method: 'POST',
    mode: 'same-origin',
    credentials: 'include',
    cache: 'no-store',
    headers: {
      Accept: 'application/json',
      'Content-Type': 'application/json',
      'X-Briefing-CSRF': csrf,
    },
    body: JSON.stringify(payload),
  });
  const text = await res.text();
  let parsed = {};
  try {
    parsed = text ? JSON.parse(text) : {};
  } catch {
    parsed = {};
  }
  if (!res.ok) {
    throw new Error(parsed.error || `HTTP ${res.status}`);
  }
  return parsed;
}

async function currentPushSubscription() {
  if (!('serviceWorker' in navigator) || !('PushManager' in window)) return null;
  const reg = await navigator.serviceWorker.getRegistration('/');
  return reg ? reg.pushManager.getSubscription() : null;
}

async function hashPushEndpoint(endpoint) {
  if (!endpoint || !window.crypto || !window.crypto.subtle) return null;
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(endpoint));
  return [...new Uint8Array(digest)]
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('')
    .slice(0, 16);
}

let pendingAvatarVariant = 'night';

function ensureAvatarFileInput() {
  let input = document.getElementById('gm-avatar-file-input');
  if (!input) {
    input = document.createElement('input');
    input.id = 'gm-avatar-file-input';
    input.type = 'file';
    input.accept = 'image/png,image/jpeg,image/webp';
    input.hidden = true;
    document.body.appendChild(input);
    input.addEventListener('change', async () => {
      const file = input.files && input.files[0];
      input.value = '';
      if (!file || !window.__gmWebWasm || !window.__gmWebWasm.gm_web_upload_avatar) return;
      try {
        await window.__gmWebWasm.gm_web_upload_avatar(pendingAvatarVariant, file);
      } catch (err) {
        console.error('[gm_web] avatar upload failed:', err);
      }
    });
  }
  return input;
}

const bridge = {
  mark(name) {
    if (!metrics.marks[name]) {
      metrics.marks[name] = Math.round((performance.now() - bootStartMs) * 10) / 10;
    }
    if (name === 'first_frame' || name === 'route_data_ready') {
      dismissBootShell();
      scheduleServiceWorkerRegistration();
    }
    if (name === 'route_data_ready') {
      routeDataReady = true;
      if (
        !handoverDone &&
        typeof performance !== 'undefined' &&
        typeof performance.getEntriesByName === 'function' &&
        performance.getEntriesByName('web.handover.done', 'mark').length > 0
      ) {
        handoverDone = true;
      }
      maybeScheduleLazyAdapterProbe();
      maybeTriggerIdleServiceWorkerSync();
    }
  },

  collectCacheSyncPayload,
  syncRuneCache,
  tryMidDeployReload,

  takePrefetchedBootstrap(expectedPage) {
    const entry = window.__gmBootstrapPrefetch;
    window.__gmBootstrapPrefetch = null;
    if (!entry) return null;
    if (expectedPage && entry.page !== expectedPage) return null;
    return entry.promise;
  },

  triggerFilePicker() {
    const input = document.getElementById('gm-file-input');
    if (input) {
      input.value = '';
      input.click();
    }
  },

  triggerAvatarPicker(variant) {
    pendingAvatarVariant = variant || 'night';
    const input = ensureAvatarFileInput();
    input.value = '';
    input.click();
  },

  refreshOffline() {
    if (!('serviceWorker' in navigator)) return;
    navigator.serviceWorker.ready
      .then((reg) => {
        if (reg.active) {
          reg.active.postMessage({ type: 'refresh-offline' });
        }
      })
      .catch(() => {});
  },

  async isPushSubscribed() {
    try {
      const sub = await currentPushSubscription();
      return Boolean(sub);
    } catch {
      return false;
    }
  },

  async currentPushDeviceId() {
    try {
      const sub = await currentPushSubscription();
      if (!sub || !sub.endpoint) return null;
      return await hashPushEndpoint(sub.endpoint);
    } catch {
      return null;
    }
  },

  async togglePush(enable, publicKey, csrf) {
    if (!('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window)) {
      throw new Error('Web Push is not supported in this browser.');
    }
    if (!csrf) {
      throw new Error('Missing CSRF token for push notification settings.');
    }
    if (enable) {
      if (!publicKey) {
        throw new Error('Push notifications are not configured on this server.');
      }
      const perm = await Notification.requestPermission();
      if (perm !== 'granted') {
        throw new Error('Notification permission was not granted.');
      }
      const reg = await navigator.serviceWorker.register('/sw.js');
      await navigator.serviceWorker.ready;
      const sub = await reg.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: decodeVapidKey(publicKey),
      });
      try {
        await postJsonWithCsrf('/api/push/subscribe', csrf, {
          subscription: sub.toJSON(),
          label: browserLabel(),
        });
      } catch (err) {
        await sub.unsubscribe().catch(() => {});
        throw err;
      }
      return true;
    }
    const existing = await currentPushSubscription();
    if (existing) {
      await postJsonWithCsrf('/api/push/unsubscribe', csrf, { endpoint: existing.endpoint });
      await existing.unsubscribe();
    }
    return false;
  },

  async signOut(csrf) {
    if (!csrf) {
      throw new Error('Sign-out requires an active session token. Reload and try again.');
    }
    // Best-effort push unsubscribe before ending session (matches assets/web/auth.js).
    try {
      const existing = await currentPushSubscription();
      if (existing) {
        await postJsonWithCsrf('/api/push/unsubscribe', csrf, { endpoint: existing.endpoint }).catch(() => {});
        await existing.unsubscribe().catch(() => {});
      }
    } catch {
      // Signing out must still work when PushManager is unavailable.
    }
    forgetCheckins();
    await postJsonWithCsrf('/api/auth/logout', csrf, {});
    // Tell the active service worker to bump its generation and forget offline copies
    // before deleting offline-* caches directly (mirroring assets/web/auth.js).
    try {
      const reg =
        'serviceWorker' in navigator ? await navigator.serviceWorker.getRegistration() : null;
      const worker =
        (navigator.serviceWorker && navigator.serviceWorker.controller) || (reg && reg.active);
      if (worker) {
        await new Promise((resolve) => {
          const done = window.setTimeout(resolve, 1500);
          try {
            const channel = new MessageChannel();
            channel.port1.onmessage = () => {
              window.clearTimeout(done);
              resolve();
            };
            worker.postMessage({ type: 'forget-offline' }, [channel.port2]);
          } catch {
            window.clearTimeout(done);
            try {
              worker.postMessage({ type: 'forget-offline' });
            } catch {}
            resolve();
          }
        });
      }
    } catch {
      // No active service worker; fall through to direct cache cleanup.
    }
    if ('caches' in window) {
      try {
        for (const name of await caches.keys()) {
          if (name.startsWith('offline-')) {
            await caches.delete(name);
          }
        }
      } catch {
        // Ignore cache storage errors.
      }
    }
    window.location.replace('/login');
  },
};

window.__gmWebBridge = bridge;

async function compileWasmModule(wasmUrl) {
  const res = await fetch(wasmUrl, { credentials: 'same-origin' });
  const contentType = ((res.headers && res.headers.get('content-type')) || '').toLowerCase();
  if (!res.ok) {
    const err = new Error(`Failed to fetch WASM (${res.status})`);
    err.status = res.status;
    err.isBundleAssetError = res.status === 404 || res.status === 410;
    throw err;
  }
  if (res.redirected) {
    const err = new Error('Unexpected redirect while loading WASM');
    err.redirected = true;
    err.isBundleAssetError = true;
    throw err;
  }
  if (contentType.includes('text/html')) {
    const err = new Error(`Unexpected HTML response for WASM (${contentType})`);
    err.isBundleAssetError = true;
    throw err;
  }
  const rawExpected = Number(readMeta('gm-wasm-bytes')) || 0;
  const headerLen = Number(res.headers && res.headers.get('content-length')) || 0;
  const totalBytes = rawExpected > 0 ? rawExpected : headerLen;
  const zh = isBootZh();
  const dlLabel = zh ? '正在加载 GoodMorning…' : 'Loading GoodMorning…';
  let streamingSource = res;
  if (
    totalBytes > 0 &&
    res.body &&
    typeof res.body.getReader === 'function' &&
    typeof ReadableStream === 'function' &&
    typeof Response === 'function'
  ) {
    const reader = res.body.getReader();
    let received = 0;
    const progressStream = new ReadableStream({
      async pull(controller) {
        const { done, value } = await reader.read();
        if (done) {
          setBootProgress(82, dlLabel);
          controller.close();
          return;
        }
        received += value.byteLength;
        const frac = Math.min(1, received / totalBytes);
        setBootProgress(6 + frac * 76, dlLabel);
        controller.enqueue(value);
      },
      cancel(reason) {
        return reader.cancel(reason);
      },
    });
    streamingSource = new Response(progressStream, {
      status: res.status,
      statusText: res.statusText,
      headers: res.headers,
    });
  }
  if (
    typeof WebAssembly !== 'undefined' &&
    typeof WebAssembly.compileStreaming === 'function' &&
    contentType.includes('application/wasm')
  ) {
    try {
      return await WebAssembly.compileStreaming(streamingSource);
    } catch (streamErr) {
      // Fall back to arrayBuffer + WebAssembly.compile if streaming fails
      // (e.g. engine streaming error or response MIME quirk).
      const fallbackRes = await fetch(wasmUrl, { credentials: 'same-origin' });
      const fallbackType = (
        (fallbackRes.headers && fallbackRes.headers.get('content-type')) || ''
      ).toLowerCase();
      if (!fallbackRes.ok) {
        const err = new Error(`Failed to fetch WASM (${fallbackRes.status})`);
        err.status = fallbackRes.status;
        err.isBundleAssetError = fallbackRes.status === 404 || fallbackRes.status === 410;
        throw err;
      }
      if (fallbackRes.redirected || fallbackType.includes('text/html')) {
        const err = new Error('Unexpected non-WASM response during WASM fallback fetch');
        err.isBundleAssetError = true;
        throw err;
      }
      const bytes = await fallbackRes.arrayBuffer();
      setBootProgress(82, dlLabel);
      return await WebAssembly.compile(bytes);
    }
  }
  const bytes = await streamingSource.arrayBuffer();
  setBootProgress(82, dlLabel);
  return await WebAssembly.compile(bytes);
}

bridge.compileWasmModule = compileWasmModule;

// Catch mid-deploy versioned asset failures on lazy script/stylesheet loads.
window.addEventListener(
  'error',
  (event) => {
    const target = event && event.target;
    if (!target || target === window) return;
    const assetUrl = target.src || target.href || '';
    const pathname = sameOriginPathname(assetUrl);
    const bundleHash = readBundleHash();
    if (pathname && bundleHash && pathname.startsWith(`/rune-app/${bundleHash}/`)) {
      tryMidDeployReload('resource-error', { isBundleAssetError: true });
    }
  },
  true,
);

window.addEventListener('unhandledrejection', (event) => {
  const reason = event && event.reason;
  if (!reason) return;
  const bundleHash = readBundleHash();
  const msg = String(reason.message || reason);
  if (
    isMidDeployAssetError(reason) &&
    (reason.isBundleAssetError === true ||
      (bundleHash && msg.includes(`/rune-app/${bundleHash}/`)))
  ) {
    tryMidDeployReload('lazy-import', reason);
  }
});

async function boot() {
  const jsUrl = readMeta('gm-wasm-js') || '/rune-app/gm_web.js';
  const wasmUrl = readMeta('gm-wasm-bin') || '/rune-app/gm_web_bg.wasm';

  bridge.mark('import_start');
  // Overlap WASM fetch + streaming compilation with JS glue module import so the
  // compiled `WebAssembly.Module` is ready as soon as `gm_web.js` resolves.
  const wasmCompilePromise = compileWasmModule(wasmUrl);
  wasmCompilePromise.catch(() => {});
  const [wasmMod, compiledModule] = await Promise.all([
    import(jsUrl),
    wasmCompilePromise,
  ]);
  bridge.mark('import_done');
  setBootProgress(88, isBootZh() ? '正在启动…' : 'Starting up…');
  await wasmMod.default({ module_or_path: compiledModule });
  bridge.mark('wasm_initialized');
  setBootProgress(96, isBootZh() ? '正在打开你的书桌…' : 'Opening your desk…');
  cleanupStaleReloadGuards();
  window.__gmWebWasm = wasmMod;

  const uploadFiles = async (fileList) => {
    if (!fileList || !fileList.length) return;
    for (const file of fileList) {
      try {
        await wasmMod.gm_web_upload_file(file);
      } catch (err) {
        console.error('[gm_web] file upload failed:', err);
      }
    }
  };

  const fileInput = document.getElementById('gm-file-input');
  if (fileInput) {
    fileInput.addEventListener('change', async () => {
      if (fileInput.files && fileInput.files.length > 0) {
        await uploadFiles(Array.from(fileInput.files));
      }
    });
  }

  window.addEventListener('paste', async (event) => {
    const items = event.clipboardData && event.clipboardData.items;
    if (!items) return;
    const files = [];
    for (const item of items) {
      if (item.kind === 'file' && item.type.startsWith('image/')) {
        const f = item.getAsFile();
        if (f) files.push(f);
      }
    }
    if (files.length > 0) {
      await uploadFiles(files);
    }
  });

  window.addEventListener('dragover', (event) => {
    if (event.dataTransfer && Array.from(event.dataTransfer.types || []).includes('Files')) {
      event.preventDefault();
    }
  });

  window.addEventListener('drop', async (event) => {
    const files = event.dataTransfer && event.dataTransfer.files;
    if (files && files.length > 0) {
      event.preventDefault();
      await uploadFiles(Array.from(files));
    }
  });
}

boot().catch((err) => {
  if (tryMidDeployReload('boot', err)) return;
  console.error('[gm_web] failed to boot:', err);
  showFatalBanner(`Failed to start GoodMorning Web WASM: ${err}`);
});
