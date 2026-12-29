"""Hosted gateway and server tests for GoodMorning's additive Rune Web WASM shell."""

from __future__ import annotations

import gzip
import hashlib
import json
import os
import sys
import tempfile
import unittest
from datetime import UTC, datetime
from pathlib import Path
from unittest.mock import patch
from urllib.request import urlopen

from support import TEMP_ROOT, GatewayFixture, start_server
from test_briefing_web import GM

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from goodmorning.web import rune_app
from goodmorning.web.briefing_server import BrowserApp


def _create_fake_rune_dist(
    root: Path, *, wasm_size: int = 4_500_000
) -> tuple[str, bytes, bytes, bytes]:
    """Stages a realistic synthetic `gm_web` bundle (including a > 4 MB WASM binary + .br/.gz sidecars)."""
    bundle_hash = "a1b2c3d4e5f60718"
    bundle_dir = root / bundle_hash
    snippet_dir = bundle_dir / "snippets" / "rune-web-deadbeef" / "src"
    snippet_dir.mkdir(parents=True)

    # > 4 MB payload (exceeds Gateway.proxy's 4,000,000 B cap)
    chunk = b"\x00asm\x01\x00\x00\x00" + bytes(range(256)) * 64
    wasm_raw = (chunk * ((wasm_size // len(chunk)) + 1))[:wasm_size]
    wasm_gz = gzip.compress(wasm_raw, compresslevel=6, mtime=0)
    # Synthetic brotli sidecar payload (distinct bytes so tests confirm `.br` is served directly)
    wasm_br = b"FAKE-BROTLI-WASM-" + hashlib.sha256(wasm_raw).digest()

    (bundle_dir / "gm_web_bg.wasm").write_bytes(wasm_raw)
    (bundle_dir / "gm_web_bg.wasm.gz").write_bytes(wasm_gz)
    (bundle_dir / "gm_web_bg.wasm.br").write_bytes(wasm_br)
    (bundle_dir / "gm_web.js").write_text(
        "export default function init() {}\n", encoding="utf-8"
    )
    (bundle_dir / "gm_web.js.gz").write_bytes(
        gzip.compress(b"export default function init() {}\n", mtime=0)
    )
    media_dir = bundle_dir / "media"
    media_dir.mkdir(parents=True, exist_ok=True)
    # Synthetic 384x384 APNG payload staged inside `<bundle_hash>/media/`.
    (media_dir / "desk-secretary-day-animated.png").write_bytes(
        b"\x89PNG\r\n\x1a\nFAKE-SCALED-384-APNG"
    )
    fonts_dir = bundle_dir / "fonts"
    fonts_dir.mkdir(parents=True, exist_ok=True)
    # Already-compressed WOFF2 staged without `.br`/`.gz` sidecars to test identity fallback.
    (fonts_dir / "ebgaramond-regular.woff2").write_bytes(b"wOF2FAKE-EB-GARAMOND")
    # Synthetic Rune full Inter TTF staged beside `gm_web.js` with precompressed `.br`/`.gz`.
    inter_ttf_raw = b"\x00\x01\x00\x00FAKE-INTER-REGULAR-TTF" * 8
    (bundle_dir / "Inter-Regular.ttf").write_bytes(inter_ttf_raw)
    (bundle_dir / "Inter-Regular.ttf.gz").write_bytes(
        gzip.compress(inter_ttf_raw, compresslevel=9, mtime=0)
    )
    (bundle_dir / "Inter-Regular.ttf.br").write_bytes(b"FAKE-BROTLI-INTER-REGULAR")
    (snippet_dir / "helper.js").write_text(
        "export const ok = true;\n", encoding="utf-8"
    )
    # Unhashed top-level file to verify it does NOT get `immutable` caching.
    (root / "manifest.json").write_text(
        json.dumps(
            {
                "bundle_hash": bundle_hash,
                "wasm": f"{bundle_hash}/gm_web_bg.wasm",
                "media": {
                    "desk-secretary-day-animated.png": f"{bundle_hash}/media/desk-secretary-day-animated.png"
                },
            }
        ),
        encoding="utf-8",
    )
    (root / "index.html").write_text(
        '<!doctype html><html lang="en"><head>'
        '<meta name="briefing-csrf" content="__GM_CSRF__" />'
        '<meta name="gm-appearance" content="__GM_APPEARANCE__" />'
        '<meta name="gm-default-route" content="__GM_DEFAULT_ROUTE__" />'
        '<meta name="gm-asset-urls" content="__GM_ASSET_URLS__" />'
        '<link rel="icon" type="image/png" sizes="32x32" href="/icons/app-32.png" />'
        f'<link rel="preload" href="/rune-app/{bundle_hash}/gm_web_bg.wasm" as="fetch" crossorigin />'
        "</head><body>Rune shell</body></html>",
        encoding="utf-8",
    )
    return bundle_hash, wasm_raw, wasm_gz, wasm_br


class RuneWebGatewayTests(GatewayFixture):
    def setUp(self):
        super().setUp()
        self.dist_tmp = tempfile.TemporaryDirectory(
            dir=TEMP_ROOT, prefix="gm-rune-dist-"
        )
        self.addCleanup(self.dist_tmp.cleanup)
        self.dist_root = Path(self.dist_tmp.name)
        (
            self.bundle_hash,
            self.wasm_raw,
            self.wasm_gz,
            self.wasm_br,
        ) = _create_fake_rune_dist(self.dist_root)
        env_patch = patch.dict(os.environ, {"GM_RUNE_APP_DIR": str(self.dist_root)})
        env_patch.start()
        os.environ.pop("GM_UI", None)
        self.addCleanup(env_patch.stop)

    def test_unauthenticated_and_temporary_password_cannot_read_rune_app_assets(self):
        wasm_path = f"/rune-app/{self.bundle_hash}/gm_web_bg.wasm"
        status, headers, _ = self.request(wasm_path)
        self.assertEqual((status, headers["Location"]), (302, "/login"))

        # Unauthenticated API bootstrap returns 401 JSON.
        status, _, _ = self.request("/api/ui/bootstrap?page=gm")
        self.assertEqual(status, 401)

        # Signed in with temporary password must change password first.
        self.login()
        status, headers, _ = self.request(wasm_path)
        self.assertEqual((status, headers["Location"]), (302, "/password"))
        self.assertEqual(self.received, [])

    def test_gateway_serves_over_4mb_wasm_directly_from_disk_precompressed_and_identity(
        self,
    ):
        self.permanent()
        wasm_path = f"/rune-app/{self.bundle_hash}/gm_web_bg.wasm"

        # 1. Brotli precompressed sidecar served directly from disk (no backend proxy hit!)
        status, headers, body = self.request(
            wasm_path, headers={"Accept-Encoding": "gzip, deflate, br"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "application/wasm")
        self.assertEqual(headers.get("Content-Encoding"), "br")
        self.assertEqual(headers.get("Vary"), "Accept-Encoding")
        self.assertIn("immutable", headers["Cache-Control"])
        self.assertEqual(body, self.wasm_br)
        etag_br = headers["ETag"]

        # 2. ETag conditional request returns 304 without body or Content-Length.
        status, headers, body = self.request(
            wasm_path,
            headers={"Accept-Encoding": "br", "If-None-Match": etag_br},
        )
        self.assertEqual((status, body), (304, b""))
        self.assertIsNone(headers.get("Content-Length"))

        # 3. Gzip precompressed sidecar when client accepts gzip only.
        status, headers, body = self.request(
            wasm_path, headers={"Accept-Encoding": "gzip"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers.get("Content-Encoding"), "gzip")
        self.assertEqual(body, self.wasm_gz)
        self.assertEqual(gzip.decompress(body), self.wasm_raw)

        # 4. Identity (> 4 MB raw!) bypasses Gateway.proxy's 4,000,000 B cap cleanly.
        status, headers, body = self.request(
            wasm_path, headers={"Accept-Encoding": "identity"}
        )
        self.assertEqual(status, 200)
        self.assertIsNone(headers.get("Content-Encoding"))
        self.assertGreater(len(body), 4_000_000)
        self.assertEqual(body, self.wasm_raw)

        # 5. Nested snippets inside `<bundle_hash>/` are immutable; unhashed top-level `manifest.json` is `no-cache`.
        status, headers, body = self.request(
            f"/rune-app/{self.bundle_hash}/snippets/rune-web-deadbeef/src/helper.js",
            headers={"Accept-Encoding": "identity"},
        )
        self.assertEqual(status, 200)
        self.assertIn("immutable", headers["Cache-Control"])
        self.assertIn(b"export const ok = true;", body)

        status, headers, _ = self.request(
            "/rune-app/manifest.json", headers={"Accept-Encoding": "identity"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Cache-Control"], "no-cache")

        # None of the `/rune-app/` requests hit the per-user backend!
        self.assertEqual(self.received, [])

    def test_gateway_serves_rune_inter_ttf_immutable_with_brotli_and_woff2_fallback(
        self,
    ):
        self.permanent()
        ttf_path = f"/rune-app/{self.bundle_hash}/Inter-Regular.ttf"

        # Brotli precompressed `.ttf.br` sidecar served with `font/ttf` and `immutable`.
        status, headers, body = self.request(
            ttf_path, headers={"Accept-Encoding": "gzip, deflate, br"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "font/ttf")
        self.assertEqual(headers.get("Content-Encoding"), "br")
        self.assertEqual(headers.get("Vary"), "Accept-Encoding")
        self.assertIn("immutable", headers["Cache-Control"])
        self.assertEqual(body, b"FAKE-BROTLI-INTER-REGULAR")

        # Identity fallback serves raw `.ttf` with `font/ttf` and `immutable`.
        status, headers, body = self.request(
            ttf_path, headers={"Accept-Encoding": "identity"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "font/ttf")
        self.assertIsNone(headers.get("Content-Encoding"))
        self.assertIn("immutable", headers["Cache-Control"])
        self.assertTrue(body.startswith(b"\x00\x01\x00\x00FAKE-INTER-REGULAR-TTF"))

        # Staged `.woff2` without `.br`/`.gz` sidecars serves cleanly even when `br` is accepted.
        woff2_path = f"/rune-app/{self.bundle_hash}/fonts/ebgaramond-regular.woff2"
        status, headers, body = self.request(
            woff2_path, headers={"Accept-Encoding": "gzip, deflate, br"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "font/woff2")
        self.assertIsNone(headers.get("Content-Encoding"))
        self.assertIn("immutable", headers["Cache-Control"])
        self.assertEqual(body, b"wOF2FAKE-EB-GARAMOND")
        self.assertEqual(self.received, [])

    def test_gateway_preserves_ui_rune_query_on_root_and_uses_header_not_body_sniffing(
        self,
    ):
        self.permanent()
        # Verify `/` preserves `?ui=rune` when Gateway.proxy maps `/` -> `/gm`.
        status, _, _ = self.request("/?ui=rune")
        self.assertEqual(status, 200)
        self.assertEqual(self.received[-1][0], "/gm?ui=rune")

        # Real backend serving Rune shell with `X-GoodMorning-Rune-Shell: 1`:
        # Gateway must strip the internal marker, stamp the gateway session CSRF, and send RUNE_SHELL_CSP.
        runtime = self.root / "alice-runtime"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime)
        real_backend = start_server(
            app, gateway_key=self.key, public_origins=("https://gm.example.test",)
        )
        self.addCleanup(real_backend.server_close)
        self.addCleanup(real_backend.shutdown)
        (self.root / "backends.json").write_text(
            json.dumps({self.id: {"port": real_backend.server_port, "key": self.key}}),
            encoding="utf-8",
        )

        # Default `/` (no `?ui=rune` query!) serves Rune shell when dist is staged on disk.
        status, headers, body = self.request("/")
        self.assertEqual(status, 200)
        self.assertNotIn(rune_app.RUNE_SHELL_HEADER, headers)
        self.assertEqual(headers["Content-Security-Policy"], rune_app.RUNE_SHELL_CSP)
        self.assertEqual(headers["Cache-Control"], "no-store")
        html_text = body.decode("utf-8")
        self.assertIn(f'name="briefing-csrf" content="{self.csrf}"', html_text)
        self.assertIn('name="gm-default-route" content="/gm"', html_text)

        # Explicit `?ui=legacy` escape hatch falls back to legacy HTML and sets sticky cookie.
        status, headers, body = self.request("/?ui=legacy")
        self.assertEqual(status, 200)
        self.assertNotIn(rune_app.RUNE_SHELL_HEADER, headers)
        self.assertNotEqual(
            headers.get("Content-Security-Policy"), rune_app.RUNE_SHELL_CSP
        )
        self.assertNotIn(b"Rune shell", body)
        set_cookie = headers.get("Set-Cookie", "")
        self.assertIn("GoodMorningUI=legacy", set_cookie)
        self.assertIn("HttpOnly", set_cookie)
        self.assertIn("Secure", set_cookie)
        self.assertIn("SameSite=Lax", set_cookie)

        # Follow-up navigation with sticky `GoodMorningUI=legacy` cookie stays on legacy HTML.
        sticky_headers = {"Cookie": f"{self.cookie}; GoodMorningUI=legacy"}
        for next_path in ("/gn", "/schedule"):
            status, headers, body = self.request(next_path, headers=sticky_headers)
            self.assertEqual(status, 200)
            self.assertNotIn(b"Rune shell", body)

        # Explicit `?ui=rune` returns immediately to Rune and clears the sticky cookie.
        status, headers, body = self.request("/?ui=rune", headers=sticky_headers)
        self.assertEqual(status, 200)
        self.assertNotIn(rune_app.RUNE_SHELL_HEADER, headers)
        self.assertEqual(headers["Content-Security-Policy"], rune_app.RUNE_SHELL_CSP)
        clear_cookie = headers.get("Set-Cookie", "")
        self.assertIn("GoodMorningUI=;", clear_cookie)
        self.assertIn("Max-Age=0", clear_cookie)

    def test_briefing_runtime_forwards_validated_gm_ui_and_rune_app_dir(self):
        from goodmorning.security import briefing_runtime

        forwarded = briefing_runtime.forwarded_ui_env(
            {
                "GM_UI": " LEGACY ",
                "GM_RUNE_APP_DIR": str(self.dist_root),
                "UNRELATED_SECRET": "drop-me",
            }
        )
        self.assertEqual(
            forwarded,
            {"GM_UI": "legacy", "GM_RUNE_APP_DIR": str(self.dist_root)},
        )
        # Invalid GM_UI values are dropped rather than forwarded.
        self.assertEqual(
            briefing_runtime.forwarded_ui_env({"GM_UI": "evil-mode"}),
            {},
        )

        # Viewer running with the forwarded `GM_UI=legacy` serves legacy HTML even with dist staged.
        runtime = self.root / "runtime-env-check"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime, now=lambda: datetime(2026, 10, 13, 10, 0, tzinfo=UTC))
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"

        with patch.dict(os.environ, forwarded, clear=False):
            with urlopen(base + "/gm") as resp:
                self.assertNotIn(b"Rune shell", resp.read())

    def test_sticky_ui_cookie_precedence_and_standalone_server_roundtrip(self):
        from urllib.request import Request

        # Strict precedence: ?ui=... > GM_UI env > GoodMorningUI cookie > default.
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop("GM_UI", None)
            self.assertFalse(rune_app.wants_rune_ui("/gm", "", cookie_value="legacy"))
            self.assertTrue(
                rune_app.wants_rune_ui("/gm", "ui=rune", cookie_value="legacy")
            )
        with patch.dict(os.environ, {"GM_UI": "rune"}):
            self.assertTrue(rune_app.wants_rune_ui("/gm", "", cookie_value="legacy"))
            self.assertFalse(
                rune_app.wants_rune_ui("/gm", "ui=legacy", cookie_value="rune")
            )
        with patch.dict(os.environ, {"GM_UI": "legacy"}):
            self.assertFalse(rune_app.wants_rune_ui("/gm", "", cookie_value="rune"))
            self.assertTrue(
                rune_app.wants_rune_ui("/gm", "ui=rune", cookie_value="legacy")
            )

        # Standalone server sets GoodMorningUI=legacy on `?ui=legacy`, respects it on `/schedule`,
        # and clears it on `?ui=rune`.
        runtime = self.root / "sticky-local"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime, now=lambda: datetime(2026, 10, 13, 10, 0, tzinfo=UTC))
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"

        with urlopen(base + "/gm?ui=legacy") as resp:
            self.assertNotIn(b"Rune shell", resp.read())
            self.assertIn("GoodMorningUI=legacy", resp.headers.get("Set-Cookie", ""))

        req = Request(base + "/schedule", headers={"Cookie": "GoodMorningUI=legacy"})
        with urlopen(req) as resp:
            self.assertNotIn(b"Rune shell", resp.read())

        req = Request(
            base + "/schedule?ui=rune", headers={"Cookie": "GoodMorningUI=legacy"}
        )
        with urlopen(req) as resp:
            self.assertIn(b"Rune shell", resp.read())
            cleared = resp.headers.get("Set-Cookie", "")
            self.assertIn("GoodMorningUI=;", cleared)
            self.assertIn("Max-Age=0", cleared)

    def test_service_worker_rune_cache_handles_storage_errors_and_out_of_order_hashes(
        self,
    ):
        import shutil
        import subprocess

        node = shutil.which("node")
        if not node:
            self.skipTest("node is required for sw.js sandbox test")
        sw_path = Path(__file__).resolve().parents[1] / "assets" / "web" / "sw.js"
        script = r"""
const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');

const swCode = fs.readFileSync(process.argv[1], 'utf8');

function runHarness(opts = {}) {
  const listeners = {};
  const stores = new Map();
  let fetchCount = 0;

  function makeStore(name) {
    if (!stores.has(name)) stores.set(name, new Map());
    const map = stores.get(name);
    return {
      async match(req) {
        if (opts.throwOnMatch) throw new Error('QuotaExceededError');
        const key = typeof req === 'string' ? req : req.url;
        return map.get(key) || undefined;
      },
      async put(req, resp) {
        if (opts.throwOnPut) throw new Error('QuotaExceededError');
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
      if (opts.throwOnOpen) throw new Error('SecurityError');
      return makeStore(name);
    },
    async keys() { return [...stores.keys()]; },
    async delete(name) { return stores.delete(name); },
  };

  function makeResp(url, body, { status = 200, type = 'basic', redirected = false, cc = 'public, max-age=31536000, immutable' } = {}) {
    return {
      url,
      status,
      ok: status >= 200 && status < 300,
      type,
      redirected,
      headers: { get: (k) => (k.toLowerCase() === 'cache-control' ? cc : null) },
      body,
      clone() { return makeResp(url, body, { status, type, redirected, cc }); },
    };
  }

  const sandbox = {
    URL,
    Promise,
    Set,
    Map,
    Response: { error: () => ({ status: 0, ok: false }) },
    caches,
    location: { origin: 'https://gm.example.test' },
    self: null,
    clients: { claim: async () => {}, matchAll: async () => [] },
    setTimeout,
    clearTimeout,
    fetch: async (req) => {
      fetchCount++;
      const url = typeof req === 'string' ? req : req.url;
      if (opts.customFetch) return opts.customFetch(url, makeResp);
      return makeResp(url, `net:${url}`);
    },
  };
  sandbox.self = sandbox;
  sandbox.addEventListener = (type, fn) => { listeners[type] = fn; };
  vm.runInNewContext(swCode, sandbox);

  async function dispatchFetch(pathname) {
    const url = 'https://gm.example.test' + pathname;
    let responded = null;
    const waits = [];
    listeners.fetch({
      request: { method: 'GET', url, mode: 'cors', destination: '' },
      respondWith: (p) => { responded = p; },
      waitUntil: (p) => { waits.push(p); },
    });
    const resp = responded ? await responded : null;
    await Promise.all(waits);
    return resp;
  }

  return { dispatchFetch, stores, getFetchCount: () => fetchCount };
}

(async () => {
  // 1. Storage failure fallback (caches.open throws): still returns network response cleanly.
  const broken = runHarness({ throwOnOpen: true });
  const r0 = await broken.dispatchFetch('/rune-app/1111111111111111/gm_web_bg.wasm');
  assert.equal(r0.status, 200);
  assert.equal(broken.getFetchCount(), 1);

  // 2. Direct fetches cache-first without evicting existing live bundles;
  //    completed `sync-rune-cache` performs pruning cleanly.
  const h = runHarness();
  const cacheMap = new Map();
  h.stores.set('rune-app-v1', cacheMap);
  cacheMap.set('https://gm.example.test/rune-app/0000000000000000/old.wasm', { status: 200 });

  await h.dispatchFetch('/rune-app/1111111111111111/gm_web_bg.wasm');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/0000000000000000/old.wasm'), 'Direct fetch never evicts H0');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/1111111111111111/gm_web_bg.wasm'), 'H1 cached');

  // Repeat H1 fetch is cache-first (no extra network fetch).
  const beforeHit = h.getFetchCount();
  await h.dispatchFetch('/rune-app/1111111111111111/gm_web_bg.wasm');
  assert.equal(h.getFetchCount(), beforeHit);

  // New tab fetches H2 -> both H1 and H2 remain cached.
  await h.dispatchFetch('/rune-app/2222222222222222/gm_web_bg.wasm');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/1111111111111111/gm_web_bg.wasm'));
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/2222222222222222/gm_web_bg.wasm'));

  // Late response from old tab H1 arrives after H2 -> MUST NOT evict H2!
  await h.dispatchFetch('/rune-app/1111111111111111/media/late.png');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/2222222222222222/gm_web_bg.wasm'), 'H2 preserved');

  // Deploy 3 (H3) fetch arrives -> direct fetch still does NOT evict H1 or H2 before sync.
  await h.dispatchFetch('/rune-app/3333333333333333/gm_web_bg.wasm');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/1111111111111111/gm_web_bg.wasm'), 'H1 preserved on fetch');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/2222222222222222/gm_web_bg.wasm'), 'H2 preserved on fetch');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/3333333333333333/gm_web_bg.wasm'), 'H3 cached');

  // Redirected / non-public / non-immutable responses are never cached.
  const redir = runHarness({
    customFetch: (url, makeResp) => makeResp('https://gm.example.test/login', 'login', { redirected: true }),
  });
  await redir.dispatchFetch('/rune-app/4444444444444444/gm_web_bg.wasm');
  assert.equal((redir.stores.get('rune-app-v1') || new Map()).size, 0);
  const nonPublic = runHarness({
    customFetch: (url, makeResp) => makeResp(url, 'wasm', { cc: 'max-age=31536000, immutable' }),
  });
  await nonPublic.dispatchFetch('/rune-app/4444444444444444/gm_web_bg.wasm');
  assert.equal((nonPublic.stores.get('rune-app-v1') || new Map()).size, 0);
})();
"""
        proc = subprocess.run(
            [node, "-e", script, str(sw_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr or proc.stdout)

    def test_default_rune_cutover_escape_hatches_and_missing_dist_fallback(self):
        # 1. When dist is staged on disk, Rune is the default across all page routes.
        default_routes = (
            "/",
            "/index.html",
            "/gm",
            "/gn",
            "/d/2026-10-13/gm",
            "/d/2026-10-13/gn",
            "/schedule",
            "/chat",
            "/letters",
            "/letters/2026-10-12",
            "/about-me",
            "/initialize",
        )
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop("GM_UI", None)
            self.assertTrue(rune_app.dist_available())
            for route in default_routes:
                self.assertTrue(
                    rune_app.wants_rune_ui(route, ""),
                    f"Expected Rune default for {route}",
                )
                self.assertFalse(
                    rune_app.wants_rune_ui(route, "ui=legacy"),
                    f"Expected ?ui=legacy escape hatch for {route}",
                )
                self.assertFalse(
                    rune_app.wants_rune_ui(route, "ui=html"),
                    f"Expected ?ui=html escape hatch for {route}",
                )

            # Non-page routes never route to Rune shell.
            for non_page in ("/login", "/password", "/api/ui/bootstrap", "/sw.js"):
                self.assertFalse(rune_app.wants_rune_ui(non_page, ""))

            # Offline snapshots stay self-contained HTML by default unless `?ui=rune` is explicit.
            for offline_route in ("/offline/gm", "/offline/gn"):
                self.assertFalse(rune_app.wants_rune_ui(offline_route, ""))
                self.assertFalse(
                    rune_app.wants_rune_ui(offline_route, "", is_offline=True)
                )
                self.assertTrue(
                    rune_app.wants_rune_ui(offline_route, "ui=rune", is_offline=True)
                )

        # 2. `GM_UI=legacy` (and `GM_UI=html`) disable Rune by default while `?ui=rune` overrides it.
        for legacy_val in ("legacy", "html"):
            with patch.dict(os.environ, {"GM_UI": legacy_val}):
                self.assertFalse(rune_app.wants_rune_ui("/gm", ""))
                self.assertFalse(rune_app.wants_rune_ui("/schedule", ""))
                self.assertTrue(rune_app.wants_rune_ui("/gm", "ui=rune"))

        # 3. Bare checkout without staged dist falls back gracefully to legacy HTML.
        missing_dir = self.dist_root / "does-not-exist"
        with patch.dict(os.environ, {"GM_RUNE_APP_DIR": str(missing_dir)}):
            os.environ.pop("GM_UI", None)
            self.assertFalse(rune_app.dist_available())
            self.assertFalse(rune_app.wants_rune_ui("/gm", ""))
            self.assertFalse(rune_app.wants_rune_ui("/gm", "ui=rune"))

    def test_server_default_rune_legacy_escape_and_offline_html_default(
        self,
    ):
        runtime = self.root / "local-runtime"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        daily = runtime / "daily"
        daily.mkdir()
        (daily / "2026-10-13.gm.json").write_text(GM, encoding="utf-8")
        app = BrowserApp(runtime, now=lambda: datetime(2026, 10, 13, 10, 0, tzinfo=UTC))
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"

        # With dist staged and GM_UI unset: `/gm` defaults to Rune, `/gm?ui=legacy` serves HTML,
        # and `/offline/gm` stays self-contained offline HTML unless `?ui=rune` is passed.
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop("GM_UI", None)
            with urlopen(base + "/gm") as resp:
                self.assertIn(b"Rune shell", resp.read())
            with urlopen(base + "/gm?ui=legacy") as resp:
                self.assertNotIn(b"Rune shell", resp.read())
            with urlopen(base + "/offline/gm") as resp:
                self.assertNotIn(b"Rune shell", resp.read())
            with urlopen(base + "/offline/gm?ui=rune") as resp:
                self.assertIn(b"Rune shell", resp.read())

        # `GM_UI=legacy` restores legacy HTML on `/gm` without touching `?ui=rune`.
        with patch.dict(os.environ, {"GM_UI": "legacy"}):
            with urlopen(base + "/gm") as resp:
                self.assertNotIn(b"Rune shell", resp.read())
            with urlopen(base + "/gm?ui=rune") as resp:
                self.assertIn(b"Rune shell", resp.read())

        # Missing dist falls back cleanly to legacy HTML on `/gm`.
        with (
            patch.dict(
                os.environ, {"GM_RUNE_APP_DIR": str(self.dist_root / "missing-dist")}
            ),
            urlopen(base + "/gm") as resp,
        ):
            self.assertNotIn(b"Rune shell", resp.read())

        # `/offline/gm` still stays legacy HTML under `GM_UI=rune`.
        with patch.dict(os.environ, {"GM_UI": "rune"}):
            with urlopen(base + "/offline/gm") as resp:
                self.assertNotIn(b"Rune shell", resp.read())

    def test_gateway_logout_requires_valid_csrf_and_invalidates_session(self):
        self.permanent()
        # Missing / invalid CSRF must be rejected without Clear-Site-Data.
        status, headers, _ = self.request(
            "/api/auth/logout",
            {},
            headers={"X-Briefing-CSRF": "wrong-token"},
        )
        self.assertEqual(status, 403)
        self.assertIsNone(headers.get("Clear-Site-Data"))
        # Session is still valid.
        status, _, _ = self.request("/gm")
        self.assertEqual(status, 200)

        # Valid CSRF logs out cleanly, clears session cookie, and clears HTTP disk cache only.
        status, headers, _ = self.request("/api/auth/logout", {})
        self.assertEqual(status, 200)
        self.assertIn("Max-Age=0", headers.get("Set-Cookie", ""))
        self.assertEqual(headers.get("Clear-Site-Data"), '"cache"')
        # Old cookie is now rejected.
        status, headers, _ = self.request("/gm")
        self.assertEqual((status, headers["Location"]), (302, "/login"))

    def test_rune_static_asset_cache_reuses_bytes_and_invalidates_on_change(self):
        rel = f"{self.bundle_hash}/gm_web_bg.wasm"
        br_path = self.dist_root / self.bundle_hash / "gm_web_bg.wasm.br"
        rune_app.clear_static_asset_cache()

        with patch.object(
            rune_app.hashlib, "sha256", wraps=rune_app.hashlib.sha256
        ) as spy_hash:
            first = rune_app.read_static_asset(rel, "gzip, br")
            second = rune_app.read_static_asset(rel, "br")
            self.assertIsNotNone(first)
            self.assertIsNotNone(second)
            self.assertIs(first[0], second[0])
            self.assertEqual(first[4], second[4])
            self.assertEqual(spy_hash.call_count, 1)

            # Updating file size/content invalidates the cached bytes and ETag.
            updated = self.wasm_br + b"-v2"
            br_path.write_bytes(updated)
            third = rune_app.read_static_asset(rel, "br")
            self.assertIsNotNone(third)
            self.assertEqual(third[0], updated)
            self.assertNotEqual(third[4], first[4])
            self.assertEqual(spy_hash.call_count, 2)

            # Touching mtime with identical size also invalidates the cache entry.
            st = br_path.stat()
            os.utime(br_path, ns=(st.st_atime_ns, st.st_mtime_ns + 1_000_000_000))
            fourth = rune_app.read_static_asset(rel, "br")
            self.assertIsNotNone(fourth)
            self.assertEqual(fourth[0], updated)
            self.assertEqual(fourth[4], third[4])
            self.assertEqual(spy_hash.call_count, 3)

    def test_rune_static_asset_coalesces_concurrent_reads_above_cache_limit(self):
        import threading
        import time
        from concurrent.futures import ThreadPoolExecutor

        rel = f"{self.bundle_hash}/gm_web_bg.wasm"
        rune_app.clear_static_asset_cache()
        entered = threading.Event()
        release = threading.Event()
        orig_fdopen = rune_app.os.fdopen

        def slow_fdopen(fd, *args, **kwargs):
            entered.set()
            release.wait(timeout=5)
            return orig_fdopen(fd, *args, **kwargs)

        with (
            patch.object(rune_app, "_MAX_ASSET_ENTRY_BYTES", 16),
            patch.object(rune_app.os, "fdopen", side_effect=slow_fdopen) as spy_open,
            patch.object(
                rune_app.hashlib, "sha256", wraps=rune_app.hashlib.sha256
            ) as spy_hash,
            ThreadPoolExecutor(max_workers=4) as pool,
        ):
            first_fut = pool.submit(rune_app.read_static_asset, rel, "br")
            self.assertTrue(entered.wait(timeout=5))
            waiters = [
                pool.submit(rune_app.read_static_asset, rel, "br") for _ in range(3)
            ]
            # Wait deterministically until all 3 peer threads join the in-flight holder.
            deadline = time.monotonic() + 5.0
            while time.monotonic() < deadline:
                with rune_app._STATIC_CACHE_LOCK:
                    holders = list(rune_app._STATIC_INFLIGHT.values())
                    if len(holders) == 1 and holders[0].waiters == 3:
                        break
                time.sleep(0.005)
            release.set()
            results = [first_fut.result(timeout=5)] + [
                f.result(timeout=5) for f in waiters
            ]

        self.assertEqual(spy_open.call_count, 1)
        self.assertEqual(spy_hash.call_count, 1)
        for item in results:
            self.assertIsNotNone(item)
            self.assertIs(item[0], results[0][0])
            self.assertEqual(item[4], results[0][4])
        # Oversized entry must NOT remain in the long-lived byte cache.
        self.assertEqual(rune_app._STATIC_ASSET_CACHE.size, 0)

    def test_gateway_backends_json_cache_reuses_and_invalidates_on_change(self):
        backends_path = self.root / "backends.json"
        with patch.object(
            Path, "read_text", autospec=True, wraps=Path.read_text
        ) as spy_read:
            first = self.gateway.backend(self.id)
            second = self.gateway.backend(self.id)
            self.assertEqual(first, second)
            self.assertEqual(
                sum(
                    1
                    for call in spy_read.call_args_list
                    if call.args[0] == backends_path
                ),
                1,
            )

            # Modify backends.json -> cache must invalidate and return the new port.
            updated_port = first["port"] + 1 if first["port"] < 65535 else 1024
            backends_path.write_text(
                json.dumps({self.id: {"port": updated_port, "key": self.key}}),
                encoding="utf-8",
            )
            third = self.gateway.backend(self.id)
            self.assertEqual(third["port"], updated_port)
            self.assertEqual(
                sum(
                    1
                    for call in spy_read.call_args_list
                    if call.args[0] == backends_path
                ),
                2,
            )

            # Removing backends.json must not serve stale cached entries.
            backends_path.unlink()
            with self.assertRaises(FileNotFoundError):
                self.gateway.backend(self.id)

    def test_gateway_serves_precompressed_svg_resources(self):
        status, headers, body = self.request(
            "/grass-block-day.svg", headers={"Accept-Encoding": "gzip"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "image/svg+xml")
        self.assertEqual(headers.get("Content-Encoding"), "gzip")
        self.assertTrue(headers["ETag"].endswith('-gzip"'))
        self.assertTrue(gzip.decompress(body).startswith(b"<svg"))

    def test_rune_shell_embeds_immutable_asset_urls_and_serves_scaled_media_apngs(self):
        import html as html_mod
        import re

        from goodmorning.security.briefing_gateway import GET_ROUTES

        self.permanent()

        # Staged 384x384 media APNG under `/rune-app/<bundle_hash>/media/` is served directly
        # from disk with `immutable` caching and never proxies to the backend.
        media_path = (
            f"/rune-app/{self.bundle_hash}/media/desk-secretary-day-animated.png"
        )
        status, headers, body = self.request(
            media_path, headers={"Accept-Encoding": "identity"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "image/png")
        self.assertIn("immutable", headers["Cache-Control"])
        self.assertTrue(body.startswith(b"\x89PNG"))
        self.assertEqual(self.received, [])

        # Render shell with live Resources.urls -> verify hashed asset map + 384px APNG override + favicon.
        rendered = rune_app.render_shell(
            self.csrf,
            "en",
            asset_urls=self.gateway.icons.urls,
        ).decode("utf-8")
        match = re.search(r'<meta name="gm-asset-urls" content="([^"]+)"', rendered)
        self.assertIsNotNone(match)
        asset_map = json.loads(html_mod.unescape(match[1]))

        # Staged 384x384 APNG overrides the 1024x1024 original.
        self.assertEqual(asset_map["desk-secretary-day-animated.png"], media_path)
        # Favicon in `<link rel="icon">` is rewritten to its immutable `/assets/<sha256>/...` URL.
        self.assertIn(self.gateway.icons.urls["icons/app-32.png"], rendered)

        # Every static asset mapped for `gm_web` (fonts, icons, portraits, scenery, APNGs) must
        # match `briefing_gateway.GET_ROUTES` and serve with `public, max-age=31536000, immutable`.
        expected_samples = (
            "fonts/ebgaramond-regular.woff2",
            "fonts/lora-italic.woff2",
            "fonts/pixelify-sans.woff2",
            "fonts/silkscreen.woff2",
            "fonts/jersey-10.woff2",
            "fonts/fusion-pixel-zh.woff2",
            "desk-secretary-profile.png",
            "icons/desk-morning.svg",
            "icons/desk-done.svg",
            "icons/todo-project.svg",
            "icons/todo-oneoff.svg",
            "icons/gen-news.png",
            "icons/desk-person-woman.png",
            "morning-clouds.webp",
            "morning-clouds-continuation.webp",
            "morning-sky-briefing.svg",
            "grass-block-day.svg",
            "picnic-night.svg",
            "starry-sky.svg",
        )
        for rel in expected_samples:
            hashed_url = asset_map.get(rel)
            self.assertIsNotNone(hashed_url, f"Missing {rel} in gm-asset-urls")
            self.assertTrue(hashed_url.startswith("/assets/"), hashed_url)
            self.assertIsNotNone(
                GET_ROUTES.fullmatch(hashed_url),
                f"GET_ROUTES must allow {hashed_url}",
            )
            status, headers, _ = self.request(hashed_url)
            self.assertEqual(status, 200, f"Failed to fetch {hashed_url}")
            self.assertIn("immutable", headers["Cache-Control"])

    def test_stale_hashed_static_asset_falls_back_with_no_cache_across_deploys(self):
        # A stale 64-hex hash for a known static asset serves the current bytes with `no-cache`
        # (never `immutable` and never 404) on both briefing_gateway.py and briefing_server.py.
        stale_hash = "0" * 64
        stale_url = f"/assets/{stale_hash}/fonts/lora-italic.woff2"
        current_url = self.gateway.icons.urls["fonts/lora-italic.woff2"]
        self.assertNotEqual(stale_url, current_url)

        status, headers, stale_body = self.request(stale_url)
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "font/woff2")
        self.assertEqual(headers["Cache-Control"], "public, no-cache")
        self.assertNotIn("immutable", headers["Cache-Control"])

        _, current_headers, current_body = self.request(current_url)
        self.assertIn("immutable", current_headers["Cache-Control"])
        self.assertEqual(stale_body, current_body)

        # Unknown filenames under a 64-hex hash are rejected by gateway (403) and 404 on server.
        self.permanent()
        status, _, _ = self.request(f"/assets/{stale_hash}/does-not-exist.svg")
        self.assertEqual(status, 403)

        # Standalone briefing_server.py also serves stale hashes with `no-cache` and 404s unknown names.
        from urllib.error import HTTPError

        runtime = self.root / "stale-asset-runtime"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime)
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"
        with urlopen(base + stale_url) as resp:
            self.assertEqual(resp.status, 200)
            self.assertEqual(resp.headers["Cache-Control"], "no-cache")
            self.assertEqual(resp.read(), current_body)
        with self.assertRaises(HTTPError) as ctx:
            urlopen(base + f"/assets/{stale_hash}/does-not-exist.svg")
        self.assertEqual(ctx.exception.code, 404)

    def test_briefing_server_skips_gzip_compress_when_client_omits_gzip_and_skips_disk_prefs_on_static(
        self,
    ):
        from urllib.request import Request

        from goodmorning.web import briefing_server

        runtime = self.root / "perf-hotpath-runtime"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        (runtime / "website-language.json").write_text(
            '{"language": "en"}\n', encoding="utf-8"
        )
        (runtime / "website-color-schemes.json").write_text(
            '{"style": "soft", "day": "morning-sky", "night": "starry"}\n',
            encoding="utf-8",
        )
        app = BrowserApp(runtime)
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"

        # Create a bundle asset without .br/.gz sidecars so `compress=True` is exercised in respond().
        no_sidecar = (
            self.dist_root
            / self.bundle_hash
            / "snippets"
            / "rune-web-deadbeef"
            / "src"
            / "helper.js"
        )
        self.assertTrue(no_sidecar.is_file())
        helper_url = (
            f"/rune-app/{self.bundle_hash}/snippets/rune-web-deadbeef/src/helper.js"
        )
        wasm_url = f"/rune-app/{self.bundle_hash}/gm_web_bg.wasm"
        static_asset_url = app.resources.urls["fonts/lora-italic.woff2"]

        with (
            patch.object(
                briefing_server.gzip, "compress", wraps=briefing_server.gzip.compress
            ) as spy_gzip,
            patch.object(
                briefing_server.site_colors,
                "read",
                wraps=briefing_server.site_colors.read,
            ) as spy_colors,
        ):
            # 1. Identity request (no gzip in Accept-Encoding) must NEVER call gzip.compress.
            req = Request(
                base + helper_url,
                headers={"Accept-Encoding": "identity"},
            )
            with urlopen(req) as resp:
                self.assertEqual(resp.status, 200)
                self.assertIsNone(resp.headers.get("Content-Encoding"))
                self.assertIn("immutable", resp.headers["Cache-Control"])
                self.assertIn("ETag", resp.headers)
                self.assertIn("Content-Security-Policy", resp.headers)
                self.assertEqual(resp.headers.get("Vary"), "Accept-Encoding")
                self.assertEqual(resp.read(), b"export const ok = true;\n")
            self.assertEqual(spy_gzip.call_count, 0)
            self.assertEqual(spy_colors.call_count, 0)

            # 2. Precompressed .br WASM request must NOT call gzip.compress or read color schemes.
            req_br = Request(
                base + wasm_url,
                headers={"Accept-Encoding": "gzip, br"},
            )
            with urlopen(req_br) as resp:
                self.assertEqual(resp.status, 200)
                self.assertEqual(resp.headers.get("Content-Encoding"), "br")
                self.assertEqual(resp.headers.get("Content-Type"), "application/wasm")
                self.assertIn("immutable", resp.headers["Cache-Control"])
                self.assertIn("ETag", resp.headers)
                self.assertEqual(resp.read(), self.wasm_br)
            self.assertEqual(spy_gzip.call_count, 0)
            self.assertEqual(spy_colors.call_count, 0)

            # 3. Static `/assets/<sha256>/...` hit skips color-scheme disk read and preserves headers.
            req_asset = Request(
                base + static_asset_url,
                headers={"Accept-Encoding": "identity"},
            )
            with urlopen(req_asset) as resp:
                self.assertEqual(resp.status, 200)
                self.assertIn("immutable", resp.headers["Cache-Control"])
                self.assertIn("ETag", resp.headers)
                self.assertGreater(len(resp.read()), 0)
            self.assertEqual(spy_gzip.call_count, 0)
            self.assertEqual(spy_colors.call_count, 0)

            # 4. Identity request on oversized (> _MAX_ASSET_ENTRY_BYTES) raw WASM must NOT call
            # gzip.compress and must use the O(1) path+size ETag fast path without hashing 4.5 MB.
            rune_app.clear_static_asset_cache()
            with (
                patch.object(rune_app, "_MAX_ASSET_ENTRY_BYTES", 1_000_000),
                patch.object(
                    rune_app.hashlib, "sha256", wraps=rune_app.hashlib.sha256
                ) as spy_sha256,
            ):
                req_raw = Request(
                    base + wasm_url,
                    headers={"Accept-Encoding": "identity"},
                )
                with urlopen(req_raw) as resp:
                    self.assertEqual(resp.status, 200)
                    self.assertIsNone(resp.headers.get("Content-Encoding"))
                    self.assertIn("ETag", resp.headers)
                    self.assertEqual(resp.read(), self.wasm_raw)
                self.assertEqual(spy_gzip.call_count, 0)
                self.assertEqual(spy_colors.call_count, 0)
                self.assertEqual(spy_sha256.call_count, 1)
                expected_etag_input = (
                    f"{self.bundle_hash}/gm_web_bg.wasm:{len(self.wasm_raw)}".encode()
                )
                self.assertEqual(spy_sha256.call_args.args[0], expected_etag_input)

    def test_stale_hash_rune_media_falls_back_with_no_cache_and_rejects_traversal(
        self,
    ):
        from urllib.error import HTTPError

        self.permanent()
        stale_hash = "0" * 16
        stale_media = f"/rune-app/{stale_hash}/media/desk-secretary-day-animated.png"
        expected_bytes = (
            self.dist_root
            / self.bundle_hash
            / "media"
            / "desk-secretary-day-animated.png"
        ).read_bytes()

        # 1. Gateway serves stale-hash media from current bundle with `no-cache` (never `immutable`).
        status, headers, body = self.request(
            stale_media, headers={"Accept-Encoding": "identity"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "image/png")
        self.assertIn("no-cache", headers["Cache-Control"])
        self.assertNotIn("immutable", headers["Cache-Control"])
        self.assertEqual(body, expected_bytes)

        # 2. Unknown filename or traversal under a stale hash is rejected.
        self.assertIsNone(
            rune_app.read_static_asset(f"{stale_hash}/media/does-not-exist.png")
        )
        self.assertIsNone(
            rune_app.read_static_asset(f"{stale_hash}/media/../gm_web.js")
        )
        self.assertIsNone(
            rune_app.read_static_asset(f"{stale_hash}/media/../../etc/passwd.png")
        )

        # 3. Standalone briefing_server.py also serves stale-hash media with `no-cache` and 404s unknown names.
        runtime = self.root / "stale-rune-media-runtime"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime)
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"
        with urlopen(base + stale_media) as resp:
            self.assertEqual(resp.status, 200)
            self.assertEqual(resp.headers["Content-Type"], "image/png")
            self.assertEqual(resp.headers["Cache-Control"], "no-cache")
            self.assertNotIn("immutable", resp.headers["Cache-Control"])
            self.assertEqual(resp.read(), expected_bytes)
        with self.assertRaises(HTTPError) as ctx:
            urlopen(base + f"/rune-app/{stale_hash}/media/does-not-exist.png")
        self.assertEqual(ctx.exception.code, 404)

    def test_rune_shell_injects_night_edition_and_scheme_attrs_without_inline_scripts(
        self,
    ):
        # Copy real index.html template into fake dist to verify progressive loading shell handoff.
        index_path = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "crates"
            / "gm_web"
            / "web"
            / "index.html"
        )
        if not index_path.is_file():
            self.skipTest("rust/ source tree is not deployed")
        real_index = index_path.read_text(encoding="utf-8")
        (self.dist_root / "index.html").write_text(real_index, encoding="utf-8")

        rendered_gn = rune_app.render_shell(
            self.csrf,
            "zh-CN",
            appearance={
                "style": "pixel",
                "day": "warm",
                "night": "midnight-violet",
            },
            default_route="/gn",
            asset_urls=self.gateway.icons.urls,
        ).decode("utf-8")

        self.assertIn('lang="zh-CN"', rendered_gn)
        self.assertIn('data-edition="gn"', rendered_gn)
        self.assertIn('data-style="pixel"', rendered_gn)
        self.assertIn('data-day-scheme="warm"', rendered_gn)
        self.assertIn('data-night-scheme="midnight-violet"', rendered_gn)
        self.assertIn('id="gm-boot-shell"', rendered_gn)
        self.assertIn("正在加载 GoodMorning…", rendered_gn)
        self.assertIn('id="gm-boot-bar"', rendered_gn)
        self.assertIn('name="gm-wasm-bytes"', rendered_gn)
        self.assertIn("打开经典 HTML 视图", rendered_gn)
        self.assertNotIn("__GM_BOOT_STATUS__", rendered_gn)
        self.assertNotIn("__GM_BOOT_SUBTITLE__", rendered_gn)
        self.assertNotIn("__GM_BOOT_RECOVERY_PREFIX__", rendered_gn)
        self.assertNotIn("__GM_BOOT_RECOVERY_LINK__", rendered_gn)
        # Strict CSP: zero inline scripts (only external `<script type="module" src="...">`).
        self.assertNotRegex(rendered_gn, r"<script(?![^>]*\bsrc=)")

        # Secondary routes follow local-clock day/night window (night at 21:00, day at 09:00).
        night_chat = rune_app.render_shell(
            self.csrf,
            "en",
            default_route="/chat",
            timezone="UTC",
            now=datetime(2026, 10, 13, 21, 0, tzinfo=UTC),
            asset_urls=self.gateway.icons.urls,
        ).decode("utf-8")
        self.assertIn('data-edition="gn"', night_chat)

        day_schedule = rune_app.render_shell(
            self.csrf,
            "en",
            default_route="/schedule",
            timezone="UTC",
            now=datetime(2026, 10, 13, 9, 0, tzinfo=UTC),
            asset_urls=self.gateway.icons.urls,
        ).decode("utf-8")
        self.assertIn('data-edition="gm"', day_schedule)

    def test_rune_shell_gzip_and_private_api_weak_etag_304(self):
        from urllib.error import HTTPError
        from urllib.request import Request

        from goodmorning.web import briefing_server

        index_path = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "crates"
            / "gm_web"
            / "web"
            / "index.html"
        )
        if not index_path.is_file():
            self.skipTest("rust/ source tree is not deployed")
        real_index = index_path.read_text(encoding="utf-8")
        (self.dist_root / "index.html").write_text(real_index, encoding="utf-8")

        runtime = self.root / "perf-http-cache-runtime"
        runtime.mkdir()
        (runtime / "daily").mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime, now=lambda: datetime(2026, 10, 13, 9, 0, tzinfo=UTC))
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"

        # 1. Rune HTML shell (/gm, /gn) stays uncompressed even with Accept-Encoding: gzip
        # (BREACH defense because <meta name="gm-csrf"> is embedded in the HTML).
        for page_path in ("/gm", "/gn"):
            with urlopen(
                Request(base + page_path, headers={"Accept-Encoding": "identity"})
            ) as raw_resp:
                raw_html = raw_resp.read()
                self.assertIsNone(raw_resp.headers.get("Content-Encoding"))
            with urlopen(
                Request(base + page_path, headers={"Accept-Encoding": "gzip"})
            ) as resp:
                self.assertEqual(resp.status, 200)
                self.assertIsNone(resp.headers.get("Content-Encoding"))
                self.assertEqual(resp.headers.get("Cache-Control"), "no-store")
                self.assertIn("Accept-Encoding", resp.headers.get("Vary", ""))
                self.assertIn("Cookie", resp.headers.get("Vary", ""))
                self.assertEqual(resp.read(), raw_html)

        # 2. Read-only authenticated JSON endpoints emit weak ETag, private/no-cache, Vary Cookie,
        # gzip compression when smaller, and 304 Not Modified without calling gzip.compress.
        endpoints = [
            "/api/ui/bootstrap?page=gm",
            "/api/edition/2026-10-13/gm?format=json",
            "/api/activity",
            "/api/schedule?format=json",
            "/api/chats",
        ]
        for ep in endpoints:
            with urlopen(
                Request(
                    base + ep,
                    headers={
                        "Accept": "application/json",
                        "Accept-Encoding": "gzip",
                    },
                )
            ) as resp:
                self.assertEqual(resp.status, 200, ep)
                cc = resp.headers.get("Cache-Control", "")
                self.assertEqual(cc, "private, no-cache", ep)
                self.assertNotIn("public", cc, ep)
                self.assertNotIn("max-age", cc, ep)
                vary = resp.headers.get("Vary", "")
                self.assertIn("Accept-Encoding", vary, ep)
                self.assertIn("Cookie", vary, ep)
                etag = resp.headers.get("ETag", "")
                self.assertTrue(
                    etag.startswith('W/"') and etag.endswith('"'), (ep, etag)
                )
                raw = resp.read()
                if resp.headers.get("Content-Encoding") == "gzip":
                    raw = gzip.decompress(raw)
                parsed = json.loads(raw)
                self.assertIsInstance(parsed, dict, ep)
                if ep in ("/api/ui/bootstrap?page=gm", "/api/chats"):
                    self.assertEqual(resp.headers.get("Content-Encoding"), "gzip", ep)

            # Conditional If-None-Match -> 304 Not Modified with empty body & zero gzip work.
            with patch.object(
                briefing_server.gzip, "compress", wraps=briefing_server.gzip.compress
            ) as spy_gzip:
                with self.assertRaises(HTTPError) as caught:
                    urlopen(
                        Request(
                            base + ep,
                            headers={
                                "Accept": "application/json",
                                "Accept-Encoding": "gzip",
                                "If-None-Match": etag,
                            },
                        )
                    )
                self.assertEqual(caught.exception.code, 304, ep)
                self.assertEqual(caught.exception.headers.get("ETag"), etag, ep)
                self.assertEqual(
                    caught.exception.headers.get("Cache-Control"),
                    "private, no-cache",
                    ep,
                )
                self.assertEqual(caught.exception.read(), b"", ep)
                caught.exception.close()
                self.assertEqual(spy_gzip.call_count, 0, ep)

    def test_build_web_app_skips_woff2_sidecars(self):
        import importlib.util

        script = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "scripts"
            / "build_web_app.py"
        )
        if not script.is_file():
            self.skipTest("rust/scripts/ is not deployed")
        spec = importlib.util.spec_from_file_location("build_web_app_test", script)
        mod = importlib.util.module_from_spec(spec)
        assert spec.loader is not None
        spec.loader.exec_module(mod)

        self.assertNotIn(".woff2", mod.COMPRESSIBLE_SUFFIXES)
        woff2 = self.root / "sample-font.woff2"
        woff2.write_bytes(b"wOF2" + b"a" * 4096)
        mod.write_sidecars_and_measure(woff2)
        self.assertFalse(woff2.with_name(woff2.name + ".br").exists())
        self.assertFalse(woff2.with_name(woff2.name + ".gz").exists())

    def test_shared_assets_generation_serving_validation_and_backward_compatibility(
        self,
    ):
        import html as html_mod
        import importlib.util
        import re
        from urllib.error import HTTPError
        from urllib.request import Request

        script = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "scripts"
            / "build_web_app.py"
        )
        index_path = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "crates"
            / "gm_web"
            / "web"
            / "index.html"
        )
        if not script.is_file() or not index_path.is_file():
            self.skipTest("rust/ source tree is not deployed")
        spec = importlib.util.spec_from_file_location("build_web_app_shared", script)
        mod = importlib.util.module_from_spec(spec)
        assert spec.loader is not None
        spec.loader.exec_module(mod)

        # 1. `build_web_app.py` stages startup WOFF2 fonts and scaled 384x384 APNGs under
        #    deterministic per-file `shared/<sha16>/...` paths with zero `.woff2`/`.png` sidecars.
        shared_dir = self.dist_root / "shared"
        font_paths_1, font_sizes_1 = mod.stage_web_fonts(shared_dir)
        font_paths_2, _ = mod.stage_web_fonts(shared_dir)
        self.assertEqual(font_paths_1, font_paths_2)
        eb_rel = font_paths_1["fonts/ebgaramond-regular.woff2"]
        self.assertRegex(
            eb_rel, r"^shared/[0-9a-f]{16}/fonts/ebgaramond-regular\.woff2$"
        )
        eb_file = self.dist_root / eb_rel
        self.assertTrue(eb_file.is_file())
        self.assertEqual(
            font_sizes_1["ebgaramond-regular.woff2"], eb_file.stat().st_size
        )
        self.assertEqual(
            eb_rel.split("/")[1],
            hashlib.sha256(eb_file.read_bytes()).hexdigest()[:16],
        )
        self.assertFalse(eb_file.with_name(eb_file.name + ".br").exists())
        self.assertFalse(eb_file.with_name(eb_file.name + ".gz").exists())

        media_paths, media_sizes = mod.generate_scaled_web_apngs(shared_dir)
        self.assertIn("desk-secretary-day-animated.png", media_paths)
        apng_rel = media_paths["desk-secretary-day-animated.png"]
        self.assertRegex(
            apng_rel,
            r"^shared/[0-9a-f]{16}/media/desk-secretary-day-animated\.png$",
        )
        apng_file = self.dist_root / apng_rel
        self.assertTrue(apng_file.is_file())
        self.assertEqual(
            apng_rel.split("/")[1],
            hashlib.sha256(apng_file.read_bytes()).hexdigest()[:16],
        )
        self.assertEqual(media_sizes["desk-secretary-day-animated.png"]["width"], 384)
        self.assertFalse(apng_file.with_name(apng_file.name + ".br").exists())
        self.assertFalse(apng_file.with_name(apng_file.name + ".gz").exists())

        # Unsafe relative paths are rejected by stage_shared_bytes.
        with self.assertRaises(ValueError):
            mod.stage_shared_bytes(b"bad", "../escape.woff2", shared_dir)

        # Also stage a compressible shared CSS file with `.br`/`.gz` sidecars to test encoding negotiation.
        css_rel, css_path = mod.stage_shared_bytes(
            b":root { --gm-shared: 1; }\n" * 64, "styles/shared.css", shared_dir
        )
        mod.write_sidecars_and_measure(css_path)
        self.assertTrue(css_path.with_name(css_path.name + ".gz").is_file())

        # Write real index.html template and updated manifest.json with `shared` entries.
        real_index = index_path.read_text(encoding="utf-8")
        rendered_template = (
            real_index.replace("__GM_BUNDLE_HASH__", self.bundle_hash)
            .replace("__GM_WASM_JS__", f"{self.bundle_hash}/gm_web.js")
            .replace("__GM_WASM_BIN__", f"{self.bundle_hash}/gm_web_bg.wasm")
            .replace("__GM_BRIDGE_JS__", f"{self.bundle_hash}/gm_web_bridge.js")
            .replace("__GM_SHELL_CSS__", f"{self.bundle_hash}/gm_web_shell.css")
        )
        (self.dist_root / "index.html").write_text(rendered_template, encoding="utf-8")
        (self.dist_root / self.bundle_hash / "gm_web_bridge.js").write_text(
            "export {};\n", encoding="utf-8"
        )
        (self.dist_root / self.bundle_hash / "gm_web_shell.css").write_text(
            "body{}\n", encoding="utf-8"
        )
        shared_map = {**media_paths, **font_paths_1, "styles/shared.css": css_rel}
        manifest_payload = {
            "bundle_hash": self.bundle_hash,
            "assets": {
                "gm_web_bg.wasm": f"{self.bundle_hash}/gm_web_bg.wasm",
                "gm_web.js": f"{self.bundle_hash}/gm_web.js",
                "gm_web_bridge.js": f"{self.bundle_hash}/gm_web_bridge.js",
                "gm_web_shell.css": f"{self.bundle_hash}/gm_web_shell.css",
                "Inter-Regular.ttf": f"{self.bundle_hash}/Inter-Regular.ttf",
            },
            "snippets": [
                f"{self.bundle_hash}/snippets/rune-web-deadbeef/src/helper.js"
            ],
            "shared": shared_map,
            "media": media_paths,
            "fonts": font_paths_1,
        }
        (self.dist_root / "manifest.json").write_text(
            json.dumps(manifest_payload), encoding="utf-8"
        )
        rune_app.clear_static_asset_cache()

        # 2. Shell emits `gm-bundle-hash`, `gm-precache-urls`, `modulepreload` for bridge + glue,
        #    and resolves shared font/APNG URLs to `/rune-app/shared/<sha16>/...`.
        rendered = rune_app.render_shell(
            self.csrf, "en", asset_urls=self.gateway.icons.urls
        ).decode("utf-8")
        self.assertIn(
            f'<meta name="gm-bundle-hash" content="{self.bundle_hash}" />', rendered
        )
        self.assertIn(
            f'<link rel="modulepreload" href="/rune-app/{self.bundle_hash}/gm_web.js" />',
            rendered,
        )
        self.assertIn(
            f'<link rel="modulepreload" href="/rune-app/{self.bundle_hash}/gm_web_bridge.js" />',
            rendered,
        )
        guard_pos = rendered.find('<script src="/rune-app/boot-guard.js"></script>')
        bridge_pos = rendered.find(
            f'<script type="module" src="/rune-app/{self.bundle_hash}/gm_web_bridge.js" data-gm-bridge-script="1"></script>'
        )
        self.assertGreater(guard_pos, 0, "boot-guard.js script tag missing")
        self.assertGreater(
            bridge_pos, guard_pos, "boot-guard.js must precede gm_web_bridge.js"
        )
        precache_m = re.search(
            r'<meta name="gm-precache-urls" content="([^"]+)"', rendered
        )
        self.assertIsNotNone(precache_m)
        precache_urls = json.loads(html_mod.unescape(precache_m[1]))
        self.assertIn(f"/rune-app/{self.bundle_hash}/gm_web_bg.wasm", precache_urls)
        self.assertIn(f"/rune-app/{self.bundle_hash}/gm_web.js", precache_urls)
        self.assertIn(f"/rune-app/{self.bundle_hash}/gm_web_bridge.js", precache_urls)
        self.assertIn(
            f"/rune-app/{self.bundle_hash}/snippets/rune-web-deadbeef/src/helper.js",
            precache_urls,
        )
        self.assertIn(f"/rune-app/{eb_rel}", precache_urls)
        # Unused desk APNGs and pixel fonts are NOT eagerly added to startup precache list.
        self.assertNotIn(f"/rune-app/{apng_rel}", precache_urls)

        asset_m = re.search(r'<meta name="gm-asset-urls" content="([^"]+)"', rendered)
        self.assertIsNotNone(asset_m)
        asset_map = json.loads(html_mod.unescape(asset_m[1]))
        self.assertEqual(
            asset_map["fonts/ebgaramond-regular.woff2"], f"/rune-app/{eb_rel}"
        )
        self.assertEqual(
            asset_map["desk-secretary-day-animated.png"], f"/rune-app/{apng_rel}"
        )

        # 3. Gateway serves `/rune-app/shared/<sha16>/...` and `/rune-app/boot-guard.js` directly
        #    with auth gate, immutable headers, ETag/304, encoding negotiation, strict validation,
        #    and ZERO `Set-Cookie` headers on immutable routes.
        status, headers, _ = self.request(f"/rune-app/{eb_rel}")
        self.assertEqual((status, headers["Location"]), (302, "/login"))
        status, headers, _ = self.request("/rune-app/boot-guard.js")
        self.assertEqual((status, headers["Location"]), (302, "/login"))

        self.permanent()
        status, headers, body = self.request("/rune-app/boot-guard.js")
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "text/javascript; charset=utf-8")
        self.assertEqual(headers["Cache-Control"], "no-cache")
        self.assertIsNone(headers.get("Set-Cookie"))
        self.assertIn(b"gm:bundle-reload:", body)
        guard_etag = headers["ETag"]
        status, _, body = self.request(
            "/rune-app/boot-guard.js", headers={"If-None-Match": guard_etag}
        )
        self.assertEqual((status, body), (304, b""))

        status, headers, body = self.request(
            f"/rune-app/{eb_rel}", headers={"Accept-Encoding": "gzip, br"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "font/woff2")
        self.assertIsNone(headers.get("Content-Encoding"))
        self.assertEqual(
            headers["Cache-Control"], "public, max-age=31536000, immutable"
        )
        self.assertIsNone(headers.get("Set-Cookie"))
        self.assertEqual(headers.get("Vary"), "Accept-Encoding")
        self.assertEqual(body, eb_file.read_bytes())
        eb_etag = headers["ETag"]
        status, _, body = self.request(
            f"/rune-app/{eb_rel}", headers={"If-None-Match": eb_etag}
        )
        self.assertEqual((status, body), (304, b""))

        # Verify `/rune-app/<hash>/*` and `/assets/<sha64>/*` also emit explicit `public` + `immutable`
        # and ZERO `Set-Cookie` headers on gateway.
        for imm_url in (
            f"/rune-app/{self.bundle_hash}/gm_web_bg.wasm",
            self.gateway.icons.urls["fonts/lora-italic.woff2"],
        ):
            st_i, hdr_i, _ = self.request(imm_url)
            self.assertEqual(st_i, 200, imm_url)
            self.assertEqual(
                hdr_i["Cache-Control"], "public, max-age=31536000, immutable", imm_url
            )
            self.assertIsNone(hdr_i.get("Set-Cookie"), imm_url)

        status, headers, body = self.request(
            f"/rune-app/{css_rel}", headers={"Accept-Encoding": "gzip"}
        )
        self.assertEqual(status, 200)
        self.assertEqual(headers.get("Content-Encoding"), "gzip")
        self.assertEqual(
            headers["Cache-Control"], "public, max-age=31536000, immutable"
        )
        self.assertEqual(gzip.decompress(body), css_path.read_bytes())

        # Strict path validation rejects bad hashes and traversal.
        for bad_rel in (
            "shared/0123456789abcde/fonts/ebgaramond-regular.woff2",
            "shared/0123456789abcdef0/fonts/ebgaramond-regular.woff2",
            "shared/0123456789ABCDEF/fonts/ebgaramond-regular.woff2",
            f"shared/{eb_rel.split('/')[1]}/../manifest.json",
            f"shared/{eb_rel.split('/')[1]}/fonts/.hidden.woff2",
            f"shared/{eb_rel.split('/')[1]}/fonts/a..b.woff2",
            f"shared/{eb_rel.split('/')[1]}/fonts\\ebgaramond-regular.woff2",
        ):
            self.assertIsNone(
                rune_app.RUNE_APP_ROUTE.fullmatch(f"/rune-app/{bad_rel}"), bad_rel
            )
            self.assertIsNone(rune_app.read_static_asset(bad_rel), bad_rel)

        # Stale shared hash falls back to current file with `no-cache` (never immutable).
        stale_shared = (
            "/rune-app/shared/0000000000000000/fonts/ebgaramond-regular.woff2"
        )
        status, headers, body = self.request(stale_shared)
        self.assertEqual(status, 200)
        self.assertEqual(headers["Cache-Control"], "no-cache")
        self.assertNotIn("immutable", headers["Cache-Control"])
        self.assertEqual(body, eb_file.read_bytes())

        # Standalone briefing_server.py serves shared assets with immutable headers and skips gzip on woff2.
        runtime = self.root / "shared-assets-runtime"
        runtime.mkdir()
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime)
        server = start_server(app)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"
        with urlopen(
            Request(
                base + f"/rune-app/{eb_rel}", headers={"Accept-Encoding": "gzip, br"}
            )
        ) as resp:
            self.assertEqual(resp.status, 200)
            self.assertEqual(
                resp.headers["Cache-Control"], "public, max-age=31536000, immutable"
            )
            self.assertIsNone(resp.headers.get("Content-Encoding"))
            self.assertIsNone(resp.headers.get("Set-Cookie"))
            self.assertEqual(resp.read(), eb_file.read_bytes())
        for imm_url in (
            f"/rune-app/{self.bundle_hash}/gm_web_bg.wasm",
            app.resources.urls["fonts/lora-italic.woff2"],
        ):
            with urlopen(
                Request(base + imm_url, headers={"Accept-Encoding": "gzip, br"})
            ) as resp:
                self.assertEqual(resp.status, 200, imm_url)
                self.assertEqual(
                    resp.headers["Cache-Control"],
                    "public, max-age=31536000, immutable",
                    imm_url,
                )
                self.assertIsNone(resp.headers.get("Set-Cookie"), imm_url)
                self.assertGreater(len(resp.read()), 0, imm_url)
        with urlopen(Request(base + "/rune-app/boot-guard.js")) as resp:
            self.assertEqual(resp.status, 200)
            self.assertEqual(resp.headers["Cache-Control"], "no-cache")
            self.assertIsNone(resp.headers.get("Set-Cookie"))
            self.assertIn(b"gm:bundle-reload:", resp.read())
        with self.assertRaises(HTTPError) as ctx:
            urlopen(base + "/rune-app/shared/0000000000000000/fonts/unknown.woff2")
        self.assertEqual(ctx.exception.code, 404)
        ctx.exception.close()

        # 4. Backward compatibility: manifest lacking `shared` entries still resolves legacy paths.
        legacy_manifest = {
            "bundle_hash": self.bundle_hash,
            "media": {
                "desk-secretary-day-animated.png": f"{self.bundle_hash}/media/desk-secretary-day-animated.png"
            },
            "fonts": {
                "fonts/ebgaramond-regular.woff2": f"{self.bundle_hash}/fonts/ebgaramond-regular.woff2"
            },
        }
        (self.dist_root / "manifest.json").write_text(
            json.dumps(legacy_manifest), encoding="utf-8"
        )
        rune_app.clear_static_asset_cache()
        legacy_rendered = rune_app.render_shell(
            self.csrf, "en", asset_urls=self.gateway.icons.urls
        ).decode("utf-8")
        legacy_assets = json.loads(
            html_mod.unescape(
                re.search(
                    r'<meta name="gm-asset-urls" content="([^"]+)"', legacy_rendered
                )[1]
            )
        )
        self.assertEqual(
            legacy_assets["fonts/ebgaramond-regular.woff2"],
            f"/rune-app/{self.bundle_hash}/fonts/ebgaramond-regular.woff2",
        )
        self.assertEqual(
            legacy_assets["desk-secretary-day-animated.png"],
            f"/rune-app/{self.bundle_hash}/media/desk-secretary-day-animated.png",
        )

    def test_gateway_html_uncompressed_and_readonly_json_weak_etag_304_parity(self):
        from goodmorning.security import briefing_gateway

        self.permanent()
        runtime = self.root / "gateway-parity-alice"
        runtime.mkdir()
        (runtime / "daily").mkdir()
        (runtime / "daily" / "2026-10-13.gm.json").write_text(GM, encoding="utf-8")
        (runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        app = BrowserApp(runtime, now=lambda: datetime(2026, 10, 13, 9, 0, tzinfo=UTC))
        real_backend = start_server(
            app, gateway_key=self.key, public_origins=("https://gm.example.test",)
        )
        self.addCleanup(real_backend.server_close)
        self.addCleanup(real_backend.shutdown)

        # Provision Bob on a separate runtime so cross-user ETag isolation is verified end-to-end.
        bob_id = self.other
        bob_temp = "temporary-bob-secret1"
        bob_key = "b" * 43
        bob_runtime = self.root / "gateway-parity-bob"
        bob_runtime.mkdir()
        (bob_runtime / "daily").mkdir()
        (bob_runtime / "profile.md").write_text(
            "secretary_language: English\ntimezone: Europe/London\ncity: London, GB\nnews_country: GB\n",
            encoding="utf-8",
        )
        bob_app = BrowserApp(
            bob_runtime, now=lambda: datetime(2026, 10, 13, 9, 0, tzinfo=UTC)
        )
        bob_backend = start_server(
            bob_app, gateway_key=bob_key, public_origins=("https://gm.example.test",)
        )
        self.addCleanup(bob_backend.server_close)
        self.addCleanup(bob_backend.shutdown)
        (self.root / "backends.json").write_text(
            json.dumps(
                {
                    self.id: {"port": real_backend.server_port, "key": self.key},
                    bob_id: {"port": bob_backend.server_port, "key": bob_key},
                }
            ),
            encoding="utf-8",
        )
        bob_tok, _ = self.store.anonymous("gm.example.test")
        bob_pre = self.store.session(bob_tok, "gm.example.test")
        bob_tok, _, _ = self.store.login(
            "bob", bob_temp, "gm.example.test", "192.0.2.9", bob_pre
        )
        bob_sess = self.store.session(bob_tok, "gm.example.test")
        bob_tok, _ = self.store.change_password(
            bob_sess, bob_temp, "permanent-bob-secret1", "192.0.2.9"
        )
        bob_cookie = f"{briefing_gateway.COOKIE}={bob_tok}"

        # 1. Rune HTML shell through gateway stays uncompressed (BREACH defense), no-store, Vary Accept-Encoding, Cookie.
        for page_path in ("/gm", "/gn"):
            status, headers, body = self.request(
                page_path, headers={"Accept-Encoding": "gzip, br"}
            )
            self.assertEqual(status, 200)
            self.assertIsNone(headers.get("Content-Encoding"))
            self.assertEqual(headers.get("Cache-Control"), "no-store")
            self.assertIn("Accept-Encoding", headers.get("Vary", ""))
            self.assertIn("Cookie", headers.get("Vary", ""))
            self.assertIn(f'name="briefing-csrf" content="{self.csrf}"', body.decode())

        # 2. Read-only JSON APIs through gateway emit owner-scoped weak ETag, private/no-cache,
        #    Vary Accept-Encoding + Cookie, and return 304 on matching If-None-Match without gzip work.
        endpoints = [
            "/api/ui/bootstrap?page=gm",
            "/api/activity",
            "/api/edition/2026-10-13/gm?format=json",
            "/api/schedule?format=json",
            "/api/chats",
            "/api/about-me",
            "/api/letters",
        ]
        alice_etags = {}
        for ep in endpoints:
            status, headers, body = self.request(
                ep,
                headers={"Accept": "application/json", "Accept-Encoding": "gzip"},
            )
            self.assertEqual(status, 200, ep)
            self.assertEqual(headers.get("Cache-Control"), "private, no-cache", ep)
            vary = headers.get("Vary", "")
            self.assertIn("Accept-Encoding", vary, ep)
            self.assertIn("Cookie", vary, ep)
            etag = headers.get("ETag", "")
            self.assertTrue(etag.startswith('W/"') and etag.endswith('"'), (ep, etag))
            alice_etags[ep] = etag
            raw = (
                gzip.decompress(body)
                if headers.get("Content-Encoding") == "gzip"
                else body
            )
            self.assertIsInstance(json.loads(raw), dict, ep)

            with patch.object(
                briefing_gateway.gzip, "compress", wraps=briefing_gateway.gzip.compress
            ) as spy_gzip:
                status_304, headers_304, body_304 = self.request(
                    ep,
                    headers={
                        "Accept": "application/json",
                        "Accept-Encoding": "gzip",
                        "If-None-Match": etag,
                    },
                )
                self.assertEqual((status_304, body_304), (304, b""), ep)
                self.assertEqual(headers_304.get("ETag"), etag, ep)
                self.assertEqual(
                    headers_304.get("Cache-Control"), "private, no-cache", ep
                )
                self.assertEqual(spy_gzip.call_count, 0, ep)

        # 3. Cross-user owner isolation: Bob replaying Alice's weak ETag gets 200 and his own distinct ETag.
        for ep in ("/api/ui/bootstrap?page=gm", "/api/activity", "/api/chats"):
            status_bob, headers_bob, _ = self.request(
                ep,
                headers={
                    "Cookie": bob_cookie,
                    "Accept": "application/json",
                    "If-None-Match": alice_etags[ep],
                },
            )
            self.assertEqual(status_bob, 200, ep)
            self.assertNotEqual(headers_bob.get("ETag"), alice_etags[ep], ep)

    def test_accepts_encoding_trims_whitespace_before_q_parameter(self):
        self.assertFalse(rune_app.accepts_encoding("br ; q=0, gzip", "br"))
        self.assertFalse(rune_app.accepts_encoding("br ; q=0, *", "br"))
        self.assertTrue(rune_app.accepts_encoding("br ; q=0.5, gzip", "br"))
        self.assertTrue(rune_app.accepts_encoding("br ; q=0, gzip", "gzip"))

    def test_preferred_encodings_and_sidecar_selection_honor_q_values(self):
        # Descending q-values: gzip;q=1.0 beats br;q=0.5 even though br is listed first in server prefs.
        self.assertEqual(
            rune_app.preferred_encodings("br;q=0.5, gzip;q=1.0"), ["gzip", "br"]
        )
        # Ties favor br.
        self.assertEqual(
            rune_app.preferred_encodings("gzip;q=0.8, br;q=0.8"), ["br", "gzip"]
        )
        # q=0 excluded even when wildcard is present.
        self.assertEqual(rune_app.preferred_encodings("br;q=0, *;q=0.5"), ["gzip"])
        # End-to-end read_static_asset picks .gz when gzip has higher q-value than br.
        rune_app.clear_static_asset_cache()
        found = rune_app.read_static_asset(
            f"{self.bundle_hash}/gm_web_bg.wasm", "gzip;q=1.0, br;q=0.2"
        )
        self.assertIsNotNone(found)
        data, _, _, enc, etag = found
        self.assertEqual(enc, "gzip")
        self.assertEqual(data, self.wasm_gz)
        self.assertTrue(etag.endswith('-gzip"'))

    def test_rune_app_on_the_fly_gzip_appends_gzip_etag_before_if_none_match(self):
        self.permanent()
        # helper.js has NO .br or .gz sidecar in _create_fake_rune_dist, so gateway compresses on the fly.
        path = f"/rune-app/{self.bundle_hash}/snippets/rune-web-deadbeef/src/helper.js"
        status, headers, body = self.request(path, headers={"Accept-Encoding": "gzip"})
        self.assertEqual(status, 200)
        self.assertEqual(headers.get("Content-Encoding"), "gzip")
        etag_gzip = headers["ETag"]
        self.assertTrue(etag_gzip.endswith('-gzip"'), etag_gzip)
        self.assertEqual(gzip.decompress(body), b"export const ok = true;\n")

        # Conditional request with Accept-Encoding: gzip and matching -gzip ETag returns 304.
        status_304, headers_304, body_304 = self.request(
            path,
            headers={"Accept-Encoding": "gzip", "If-None-Match": etag_gzip},
        )
        self.assertEqual((status_304, body_304), (304, b""))
        self.assertEqual(headers_304["ETag"], etag_gzip)

        # RFC 9110 §8.8.3: identity request carrying the -gzip ETag MUST NOT receive 304.
        status_id, headers_id, body_id = self.request(
            path, headers={"Accept-Encoding": "identity", "If-None-Match": etag_gzip}
        )
        self.assertEqual(status_id, 200)
        self.assertIsNone(headers_id.get("Content-Encoding"))
        self.assertFalse(headers_id["ETag"].endswith('-gzip"'))
        self.assertEqual(body_id, b"export const ok = true;\n")

    def test_precache_urls_omits_unstaged_lora_italic_font(self):
        asset_urls = {
            "fonts/lora-italic.woff2": f"/assets/{'a' * 64}/fonts/lora-italic.woff2",
            "fonts/ebgaramond-regular.woff2": f"/assets/{'b' * 64}/fonts/ebgaramond-regular.woff2",
            "icons/app-32.png": f"/assets/{'c' * 64}/icons/app-32.png",
        }
        web_assets = rune_app._build_web_asset_urls(self.dist_root, asset_urls)
        precache = rune_app._build_precache_urls(self.dist_root, web_assets, asset_urls)
        self.assertFalse(
            any("lora-italic" in url for url in precache),
            f"Unstaged lora-italic must not be precached: {precache}",
        )

    def test_build_web_app_modulepreload_dts_exclusion_and_one_gen_retention(self):
        import importlib.util

        script = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "scripts"
            / "build_web_app.py"
        )
        if not script.is_file():
            self.skipTest("rust/scripts/ is not deployed")
        spec = importlib.util.spec_from_file_location("build_web_app_r3", script)
        mod = importlib.util.module_from_spec(spec)
        assert spec and spec.loader
        spec.loader.exec_module(mod)

        with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as tmp:
            root = Path(tmp)
            # 1. Dead .d.ts files excluded from bundle and hash computation.
            bdir = root / "raw"
            snip = bdir / "snippets" / "pkg-abc" / "src"
            snip.mkdir(parents=True)
            (bdir / "gm_web.js").write_text(
                "import { foo } from './snippets/pkg-abc/src/bridge.js';\nexport default function() {}\n",
                encoding="utf-8",
            )
            (snip / "bridge.js").write_text("export const foo = 1;\n", encoding="utf-8")
            h_clean = mod.compute_directory_hash(bdir)
            (bdir / "gm_web.d.ts").write_text(
                "export type X = number;\n", encoding="utf-8"
            )
            (bdir / "gm_web_bg.wasm.d.ts").write_text(
                "export const m: any;\n", encoding="utf-8"
            )
            self.assertEqual(mod.compute_directory_hash(bdir), h_clean)
            removed = mod.prune_dead_dts_files(bdir)
            self.assertEqual(sorted(removed), ["gm_web.d.ts", "gm_web_bg.wasm.d.ts"])
            self.assertFalse((bdir / "gm_web.d.ts").exists())

            # 2. Static snippet imports parsed and emitted as modulepreload tags.
            imports = mod.extract_static_snippet_imports(
                (bdir / "gm_web.js").read_text(encoding="utf-8"), bdir
            )
            self.assertEqual(imports, ["snippets/pkg-abc/src/bridge.js"])
            html_in = f'<head><link rel="modulepreload" href="/rune-app/{h_clean}/gm_web.js" /></head>'
            html_out = mod.inject_snippet_modulepreloads(html_in, h_clean, imports)
            self.assertIn(
                f'<link rel="modulepreload" href="/rune-app/{h_clean}/snippets/pkg-abc/src/bridge.js" />',
                html_out,
            )

            # 3. Publish retains at most 1 prior <bundle_hash>/ across 3 builds without recursing.
            out_dir = root / "app"
            for h in ("1111111111111111", "2222222222222222", "3333333333333333"):
                stage = root / f".app.next-{h}"
                (stage / h).mkdir(parents=True)
                (stage / h / "gm_web.js").write_text(f"// {h}\n", encoding="utf-8")
                (stage / "index.html").write_text("<!doctype html>", encoding="utf-8")
                (stage / "manifest.json").write_text(
                    json.dumps({"bundle_hash": h}), encoding="utf-8"
                )
                mod.publish_staged_dir(stage, out_dir, h)
                self.assertFalse(stage.exists())
            hash_dirs = sorted(
                p.name
                for p in out_dir.iterdir()
                if p.is_dir() and mod.BUNDLE_HASH_RE.fullmatch(p.name)
            )
            self.assertEqual(hash_dirs, ["2222222222222222", "3333333333333333"])
            self.assertFalse((out_dir / "1111111111111111").exists())

            # 4. Published output dir gets world-readable 0o755 (not mkdtemp's 0o700).
            stage_700 = Path(tempfile.mkdtemp(prefix=".app.next-", dir=root))
            self.assertEqual(stage_700.stat().st_mode & 0o777, 0o700)
            (stage_700 / "4444444444444444").mkdir()
            (stage_700 / "manifest.json").write_text(
                json.dumps({"bundle_hash": "4444444444444444"}), encoding="utf-8"
            )
            mod.publish_staged_dir(stage_700, out_dir, "4444444444444444")
            self.assertEqual(out_dir.stat().st_mode & 0o777, 0o755)

            # 5. If both fallback publish and rollback restore fail, backup_dir is preserved.
            stage_fail = root / ".app.next-fail"
            (stage_fail / "5555555555555555").mkdir(parents=True)
            (stage_fail / "manifest.json").write_text(
                json.dumps({"bundle_hash": "5555555555555555"}), encoding="utf-8"
            )
            orig_rename = Path.rename

            def flaky_rename(path_self, target):
                if path_self == stage_fail:
                    raise OSError("simulated publish rename failure")
                if path_self.name.startswith(".app.bak-"):
                    raise OSError("simulated rollback rename failure")
                return orig_rename(path_self, target)

            with (
                patch.object(mod, "_atomic_exchange_dirs", return_value=False),
                patch.object(Path, "rename", autospec=True, side_effect=flaky_rename),
                self.assertRaisesRegex(OSError, "simulated publish rename failure"),
            ):
                mod.publish_staged_dir(stage_fail, out_dir, "5555555555555555")
            backups = [p for p in root.iterdir() if p.name.startswith(".app.bak-")]
            self.assertEqual(len(backups), 1, "Recovery backup_dir must be preserved")
            self.assertTrue((backups[0] / "4444444444444444").is_dir())

    def test_node_web_caching_suite_passes(self):
        import shutil
        import subprocess

        web_dir = (
            Path(__file__).resolve().parents[1] / "rust" / "crates" / "gm_web" / "web"
        )
        if (
            not (web_dir / "gm_web_bridge.js").is_file()
            or not (web_dir / "boot_guard.js").is_file()
        ):
            self.skipTest("rust/ source tree is not deployed")
        node = shutil.which("node")
        if not node:
            self.skipTest("node is required for test_web_caching.mjs")
        test_file = Path(__file__).resolve().parent / "test_web_caching.mjs"
        proc = subprocess.run(
            [node, "--test", str(test_file)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + "\n" + proc.stderr)


if __name__ == "__main__":
    unittest.main()
