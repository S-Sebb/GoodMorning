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

  // 2. Out-of-order late response from older tab H1 must NEVER evict newer bundle H2;
  //    loading H3 prunes H1 while retaining {H2, H3}; pre-existing disk hash H0 is pruned on H1.
  const h = runHarness();
  const cacheMap = new Map();
  h.stores.set('rune-app-v1', cacheMap);
  cacheMap.set('https://gm.example.test/rune-app/0000000000000000/old.wasm', { status: 200 });

  await h.dispatchFetch('/rune-app/1111111111111111/gm_web_bg.wasm');
  assert.ok(!cacheMap.has('https://gm.example.test/rune-app/0000000000000000/old.wasm'), 'H0 pruned');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/1111111111111111/gm_web_bg.wasm'), 'H1 cached');

  // Repeat H1 fetch is cache-first (no extra network fetch).
  const beforeHit = h.getFetchCount();
  await h.dispatchFetch('/rune-app/1111111111111111/gm_web_bg.wasm');
  assert.equal(h.getFetchCount(), beforeHit);

  // New tab loads H2 -> keeps {H1, H2}.
  await h.dispatchFetch('/rune-app/2222222222222222/gm_web_bg.wasm');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/1111111111111111/gm_web_bg.wasm'));
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/2222222222222222/gm_web_bg.wasm'));

  // Late response from old tab H1 arrives after H2 -> MUST NOT evict H2!
  await h.dispatchFetch('/rune-app/1111111111111111/media/late.png');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/2222222222222222/gm_web_bg.wasm'), 'H2 preserved');

  // Deploy 3 (H3) arrives -> prunes oldest H1, retains {H2, H3}.
  await h.dispatchFetch('/rune-app/3333333333333333/gm_web_bg.wasm');
  assert.ok(!cacheMap.has('https://gm.example.test/rune-app/1111111111111111/gm_web_bg.wasm'), 'H1 pruned on H3');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/2222222222222222/gm_web_bg.wasm'), 'H2 retained');
  assert.ok(cacheMap.has('https://gm.example.test/rune-app/3333333333333333/gm_web_bg.wasm'), 'H3 cached');

  // Redirected / non-immutable responses are never cached.
  const redir = runHarness({
    customFetch: (url, makeResp) => makeResp('https://gm.example.test/login', 'login', { redirected: true }),
  });
  await redir.dispatchFetch('/rune-app/4444444444444444/gm_web_bg.wasm');
  assert.equal((redir.stores.get('rune-app-v1') || new Map()).size, 0);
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
        # Missing / invalid CSRF must be rejected.
        status, _, _ = self.request(
            "/api/auth/logout",
            {},
            headers={"X-Briefing-CSRF": "wrong-token"},
        )
        self.assertEqual(status, 403)
        # Session is still valid.
        status, _, _ = self.request("/gm")
        self.assertEqual(status, 200)

        # Valid CSRF logs out cleanly and clears session cookie.
        status, headers, _ = self.request("/api/auth/logout", {})
        self.assertEqual(status, 200)
        self.assertIn("Max-Age=0", headers.get("Set-Cookie", ""))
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
        real_index = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "crates"
            / "gm_web"
            / "web"
            / "index.html"
        ).read_text(encoding="utf-8")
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
        self.assertIn("正在打开你的书桌…", rendered_gn)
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

        real_index = (
            Path(__file__).resolve().parents[1]
            / "rust"
            / "crates"
            / "gm_web"
            / "web"
            / "index.html"
        ).read_text(encoding="utf-8")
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

        # 1. Rune HTML shell (/gm, /gn) compresses with gzip when Accept-Encoding: gzip.
        for page_path in ("/gm", "/gn"):
            with urlopen(
                Request(base + page_path, headers={"Accept-Encoding": "identity"})
            ) as raw_resp:
                raw_html = raw_resp.read()
                self.assertIsNone(raw_resp.headers.get("Content-Encoding"))
            with urlopen(
                Request(base + page_path, headers={"Accept-Encoding": "gzip"})
            ) as gz_resp:
                self.assertEqual(gz_resp.status, 200)
                self.assertEqual(gz_resp.headers.get("Content-Encoding"), "gzip")
                self.assertEqual(gz_resp.headers.get("Cache-Control"), "no-store")
                self.assertIn("Accept-Encoding", gz_resp.headers.get("Vary", ""))
                self.assertIn("Cookie", gz_resp.headers.get("Vary", ""))
                gz_body = gz_resp.read()
                self.assertLess(len(gz_body), len(raw_html) // 2)
                self.assertEqual(gzip.decompress(gz_body), raw_html)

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


if __name__ == "__main__":
    unittest.main()
