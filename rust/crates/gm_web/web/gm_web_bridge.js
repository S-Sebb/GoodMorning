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

function readMeta(name) {
  const el = document.querySelector(`meta[name="${name}"]`);
  return el && el.content ? el.content.trim() : '';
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

// Defer Service Worker registration until after `first_frame` / idle so cold load
// never contends with SW script evaluation & precache fetches.
let swRegistrationScheduled = false;
function scheduleServiceWorkerRegistration() {
  if (swRegistrationScheduled || !('serviceWorker' in navigator)) return;
  swRegistrationScheduled = true;
  const doRegister = () => {
    navigator.serviceWorker.register('/sw.js').catch(() => {});
  };
  if (typeof window.requestIdleCallback === 'function') {
    window.requestIdleCallback(doRegister, { timeout: 2500 });
  } else {
    window.setTimeout(doRegister, 1500);
  }
}

let bootShellDismissed = false;
function dismissBootShell() {
  if (bootShellDismissed) return;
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
    }
  },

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

async function boot() {
  const jsUrl = readMeta('gm-wasm-js') || '/rune-app/gm_web.js';
  const wasmUrl = readMeta('gm-wasm-bin') || '/rune-app/gm_web_bg.wasm';

  bridge.mark('import_start');
  const wasmMod = await import(jsUrl);
  bridge.mark('import_done');
  await wasmMod.default({ module_or_path: wasmUrl });
  bridge.mark('wasm_initialized');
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
  console.error('[gm_web] failed to boot:', err);
  showFatalBanner(`Failed to start GoodMorning Web WASM: ${err}`);
});
