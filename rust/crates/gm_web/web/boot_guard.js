// Stable unversioned bootstrap recovery guard served at `/rune-app/boot-guard.js`
// (`Cache-Control: no-cache`). Loaded before the versioned `gm_web_bridge.js` module so
// if a mid-deploy rollout removes `gm_web_bridge.js` itself (404), the browser reloads at
// most once per bundle hash via `sessionStorage` and otherwise reveals the classic HTML
// recovery banner instead of looping or hanging on the boot skeleton.
(function () {
  const BUNDLE_HASH_RE = /^[0-9a-f]{16}$/;
  const VERSIONED_RUNE_RE = /^\/rune-app\/([0-9a-f]{16})\/.+$/;
  const BRIDGE_SCRIPT_RE = /^\/rune-app\/([0-9a-f]{16})\/gm_web_bridge\.js$/;
  const RELOAD_GUARD_PREFIX = 'gm:bundle-reload:';

  function readMeta(name) {
    const el = document.querySelector(`meta[name="${name}"]`);
    return el && el.content ? el.content.trim() : '';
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

  function extractBundleHash(failingUrl) {
    const explicit = readMeta('gm-bundle-hash');
    if (BUNDLE_HASH_RE.test(explicit)) return explicit;
    const fromMeta = VERSIONED_RUNE_RE.exec(readMeta('gm-wasm-js'));
    if (fromMeta) return fromMeta[1];
    const pathname = sameOriginPathname(failingUrl);
    const fromUrl = pathname ? VERSIONED_RUNE_RE.exec(pathname) : null;
    return fromUrl ? fromUrl[1] : '';
  }

  function showRecoveryBanner(message) {
    const shell = document.getElementById('gm-boot-shell');
    if (shell) {
      shell.setAttribute('aria-busy', 'false');
      shell.hidden = true;
    }
    const banner = document.getElementById('gm-fatal-banner');
    if (!banner || !banner.hidden) return;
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

  function tryOneShotReload(reason, failingUrl) {
    if (typeof navigator !== 'undefined' && navigator.onLine === false) {
      return false;
    }
    const bundleHash = extractBundleHash(failingUrl);
    const key = `${RELOAD_GUARD_PREFIX}${bundleHash || readMeta('gm-wasm-js') || 'default'}`;
    try {
      if (typeof window.sessionStorage === 'undefined' || window.sessionStorage === null) {
        return false;
      }
      if (window.sessionStorage.getItem(key) === '1') {
        return false;
      }
      window.sessionStorage.setItem(key, '1');
    } catch {
      // Refuse to reload when sessionStorage is unavailable so loops are impossible.
      return false;
    }
    window.__gmBootGuardReload = { bundleHash, reason };
    window.location.reload();
    return true;
  }

  function isBridgeScriptTarget(target) {
    if (!target || target === window) return false;
    if (String(target.tagName || '').toUpperCase() !== 'SCRIPT') return false;
    const pathname = sameOriginPathname(target.src || '');
    if (!pathname || !BRIDGE_SCRIPT_RE.test(pathname)) return false;
    const marked = document.querySelector('script[data-gm-bridge-script="1"]');
    if (marked) return target === marked;
    return true;
  }

  window.addEventListener(
    'error',
    (event) => {
      const target = event && event.target;
      if (!isBridgeScriptTarget(target)) return;
      const pathname = sameOriginPathname(target.src || '');
      if (!pathname) return;
      if (tryOneShotReload('script-load-error', pathname)) return;
      showRecoveryBanner('Failed to load GoodMorning web bundle after update.');
    },
    true,
  );
})();
