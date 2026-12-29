//! End-to-end integration test driving `gm_android::transport::AndroidHttpTransport` and
//! `GoodMorningClient` against the real Python `src/goodmorning/security/briefing_gateway.py`
//! and `Accounts` + `BrowserApp` stack.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use gm_core::appearance::{Appearance, DayScheme, Locale, NightScheme, StyleKind};
use gm_core::client::{ApiError, GoodMorningClient};
use goodmorning_android::transport::{
    AndroidHttpTransport, SESSION_COOKIE_NAME, block_on_immediate,
};

const GATEWAY_HARNESS_PY: &str = r#"
import json
import secrets
import sys
import tempfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

repo = Path(sys.argv[1])
sys.path.insert(0, str(repo / "src"))
sys.path.insert(0, str(repo / "tests"))

from goodmorning.records.inbox_store import initialize
from goodmorning.security import app_link
from goodmorning.security.briefing_accounts import Accounts
from goodmorning.security.briefing_gateway import Gateway, handler_for
from goodmorning.web.briefing_server import BrowserApp
from support import MockChamber, returning_viewer, start_server

tmp = tempfile.TemporaryDirectory(prefix="gm-android-gw-test-")
root = Path(tmp.name)

# Create gateway server first so its exact authority is known for backend public_origins.
class Placeholder(BaseHTTPRequestHandler):
    pass

server = ThreadingHTTPServer(("127.0.0.1", 0), Placeholder)
gw_port = server.server_address[1]
authority = f"127.0.0.1:{gw_port}"

# 1. Start real local BrowserApp backend in hosted gateway mode
runtime = root / "runtime"
runtime.mkdir()
(runtime / "profile.md").write_text(
    "secretary_name: Aria\nsecretary_language: English\ncity: London, GB\ntimezone: Europe/London\n"
)
(runtime / "daily").mkdir()
initialize(runtime)
returning_viewer(runtime)
backend_key = secrets.token_urlsafe(32)
backend_app = BrowserApp(runtime, MockChamber(runtime))
backend_server = start_server(
    backend_app,
    gateway_key=backend_key,
    public_origins=("https://gm.example.test",),
)
backend_port = backend_server.server_address[1]

# 2. Configure real Accounts + Gateway + backends.json + linked phone token
accounts_root = root / "accounts"
accounts_root.mkdir()
store = Accounts(accounts_root, testing=True, n=1024)
uid = store.create("alice", "temporary-alice-secret1")
with store.db() as db:
    db.execute("UPDATE users SET temporary=0 WHERE id=?", (uid,))
(accounts_root / "backends.json").write_text(
    json.dumps({uid: {"port": backend_port, "key": backend_key}})
)
pairing = app_link.pair(store, "Pixel Test")
app_link.confirm(store, uid, pairing["code"])
app_token = app_link.claim(store, pairing["secret"])["token"]

gateway = Gateway(store, {"gm.example.test": "gm"}, testing=True)
real_handler = handler_for(gateway)

class LocalTlsSimHandler(real_handler):
    def _inject_proxy_headers(self):
        del self.headers["Host"]
        self.headers["Host"] = "gm.example.test"
        if "X-Forwarded-Proto" not in self.headers:
            self.headers["X-Forwarded-Proto"] = "https"
        if "X-Real-IP" not in self.headers:
            self.headers["X-Real-IP"] = "192.0.2.1"

    def do_GET(self):
        self._inject_proxy_headers()
        return super().do_GET()

    def do_POST(self):
        self._inject_proxy_headers()
        # Verify AndroidHttpTransport sent an exact Origin header matching http://127.0.0.1:<port>;
        # rewrite strictly to https://gm.example.test for the non-TLS loopback test socket so
        # briefing_gateway.py's production `"https://" + host` check executes verbatim.
        orig = self.headers.get("Origin")
        if orig == f"http://{authority}":
            del self.headers["Origin"]
            self.headers["Origin"] = "https://gm.example.test"
        return super().do_POST()

server.RequestHandlerClass = LocalTlsSimHandler

import os
from PIL import Image
png_path = root / "upload-test.png"
img = Image.frombytes("RGB", (160, 160), os.urandom(160 * 160 * 3))
img.save(png_path, format="PNG")

print("READY:" + json.dumps({"origin": f"http://{authority}", "app_token": app_token, "png_path": str(png_path)}), flush=True)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
finally:
    server.server_close()
    backend_server.shutdown()
    backend_server.server_close()
    tmp.cleanup()
"#;

#[test]
fn real_python_briefing_gateway_signin_origin_mutations_and_logout() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("repo root");

    let mut child = Command::new("uv")
        .args([
            "run",
            "--no-project",
            "--with",
            "Pillow>=10,<13",
            "--with",
            "cryptography>=44",
            "python",
            "-c",
            GATEWAY_HARNESS_PY,
        ])
        .arg(repo_root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn uv python gateway harness");

    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);
    let mut ready_json = None;
    let mut line = String::new();
    while reader.read_line(&mut line).expect("read gateway stdout") > 0 {
        if let Some(rest) = line.trim().strip_prefix("READY:") {
            ready_json = Some(rest.to_string());
            break;
        }
        line.clear();
    }
    let Some(ready_line) = ready_json else {
        let out = child.wait_with_output().expect("wait child");
        panic!(
            "gateway harness exited before READY: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };

    let info: serde_json::Value =
        serde_json::from_str(&ready_line).expect("parse gateway startup JSON");
    let origin = info["origin"].as_str().expect("origin").to_string();
    let app_token = info["app_token"].as_str().expect("app_token").to_string();
    let png_path = info["png_path"].as_str().expect("png_path").to_string();

    let persisted = Arc::new(Mutex::new(Vec::<String>::new()));
    let persisted_hook = persisted.clone();

    let transport = AndroidHttpTransport::with_persist_hook(
        &origin,
        "GoodMorningAndroidTest GoodMorningApp/0.22".to_string(),
        Some(app_token),
        None,
        false,
        Arc::new(move |_orig, cookie| {
            persisted_hook.lock().unwrap().push(cookie.to_string());
        }),
    );
    let mut client = GoodMorningClient::new(transport.clone());

    // 1. Bootstrap triggers real /api/app/signin -> mints __Host-GoodMorning cookie + returns CSRF
    let bootstrap = block_on_immediate(client.bootstrap(Some("gm")))
        .expect("bootstrap via real briefing_gateway.py");
    assert!(
        !bootstrap.csrf.is_empty(),
        "gateway bootstrap must return non-empty CSRF token"
    );
    assert!(
        persisted
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.starts_with(&format!("{SESSION_COOKIE_NAME}="))),
        "expected __Host-GoodMorning cookie persisted via hook"
    );
    client.set_csrf(Some(bootstrap.csrf.clone()));

    // 2. Authenticated POST mutations must succeed with Origin + Sec-Fetch-Site + X-Briefing-CSRF
    let lang = block_on_immediate(client.set_language(Locale::ZhCn))
        .expect("POST /api/language through real gateway");
    assert_eq!(lang.language, Locale::ZhCn);

    let appearance = Appearance::new(StyleKind::Pixel, DayScheme::Picnic, NightScheme::Starry);
    let saved_app = block_on_immediate(client.set_color_schemes(&appearance))
        .expect("POST /api/color-schemes through real gateway");
    assert_eq!(saved_app.style, StyleKind::Pixel);
    assert_eq!(saved_app.day, DayScheme::Picnic);

    // 2b. Real streaming binary PNG upload succeeds through briefing_gateway.py with progress
    let png_bytes = std::fs::read(&png_path).expect("read generated PNG fixture");
    assert!(
        png_bytes.len() > 20_000,
        "expected multi-chunk PNG fixture (>20 KB), got {} bytes",
        png_bytes.len()
    );
    let upload_id = "f".repeat(32);
    let mut progress_updates = Vec::new();
    let (uploaded, refreshed_csrf) = transport
        .upload_chat_attachment_with_progress(
            &upload_id,
            "photo.png",
            client.csrf(),
            &png_bytes,
            None,
            |p| progress_updates.push(p),
        )
        .expect("streaming PNG upload through real gateway");
    assert_eq!(uploaded.id, upload_id);
    assert_eq!(uploaded.size, png_bytes.len() as u64);
    assert_eq!(uploaded.mime.as_deref(), Some("image/png"));
    assert!(refreshed_csrf.is_none());
    assert!(
        progress_updates.len() >= 2,
        "expected multiple progress callbacks, got {progress_updates:?}"
    );
    assert!(progress_updates.iter().all(|&p| p > 0.0 && p <= 0.95));
    assert!(progress_updates.windows(2).all(|w| w[1] >= w[0]));

    // 3. Real POST /api/auth/logout succeeds and blocks automatic re-signin on subsequent requests
    transport
        .logout(client.csrf())
        .expect("POST /api/auth/logout through real gateway");
    assert!(transport.is_signed_out());

    let after_logout = block_on_immediate(client.bootstrap(Some("gm")));
    assert_eq!(
        after_logout,
        Err(ApiError::Unauthorized),
        "signed_out client must receive HTTP 401 and NOT silently re-signin"
    );

    let _ = child.kill();
    let _ = child.wait();
}
