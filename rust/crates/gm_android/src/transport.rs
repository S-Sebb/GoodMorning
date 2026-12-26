//! Native Rust HTTP transport for Android (`gm_android::transport`).
//!
//! Backed by `ureq` + `rustls` (`ring` + `webpki-roots`), keeping the Android `.so` free of
//! Tokio and OpenSSL bloat while providing:
//! - Same-origin validated API requests against the configured GoodMorning server,
//! - Automatic `Cookie` jar persistence across requests (`Set-Cookie` capture),
//! - Optional Android linked-phone sign-in exchange (`POST /api/app/signin` with
//!   `X-GoodMorning-App: <token>` -> session cookie),
//! - Automatic `X-Briefing-CSRF` header attachment on mutating requests,
//! - Synchronous execution on a dedicated worker thread via [`block_on_immediate`].

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use std::time::Duration;

use gm_core::client::{ApiError, HttpBody, HttpMethod, HttpRequest, HttpResponse, HttpTransport};
use gm_core::format::validate_same_origin_api_path;
use serde::Deserialize;

use crate::config::normalize_origin;

/// Shared mutable session state (cookie jar, app link token, and active server origin).
#[derive(Debug, Default)]
struct SessionState {
    base_url: String,
    cookies: BTreeMap<String, String>,
    app_token: Option<String>,
    user_agent: String,
    signin_attempted: bool,
}

impl SessionState {
    fn seed_cookie_header(&mut self, raw: &str) {
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some((name, val)) = trimmed.split_once('=') {
                let name = name.trim();
                if !name.is_empty() {
                    self.cookies
                        .insert(name.to_string(), val.trim().to_string());
                }
            }
        }
    }

    fn apply_set_cookie(&mut self, header_val: &str) {
        let first = header_val.split(';').next().unwrap_or("").trim();
        if let Some((name, val)) = first.split_once('=') {
            let name = name.trim();
            if !name.is_empty() {
                if val.trim().is_empty() {
                    self.cookies.remove(name);
                } else {
                    self.cookies
                        .insert(name.to_string(), val.trim().to_string());
                }
            }
        }
    }

    fn cookie_header(&self) -> Option<String> {
        if self.cookies.is_empty() {
            return None;
        }
        let joined = self
            .cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        Some(joined)
    }
}

/// Native blocking HTTP transport implementing [`HttpTransport`] for Android background workers.
#[derive(Clone)]
pub struct AndroidHttpTransport {
    agent: ureq::Agent,
    session: Arc<Mutex<SessionState>>,
}

impl std::fmt::Debug for AndroidHttpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AndroidHttpTransport")
            .field("base_url", &self.base_url())
            .finish()
    }
}

impl AndroidHttpTransport {
    /// Creates a new transport targeting `base_url` with optional saved Android credentials.
    pub fn new(
        base_url: &str,
        user_agent: String,
        app_token: Option<String>,
        initial_cookie: Option<String>,
    ) -> Self {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let cfg = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(12)))
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        let agent = ureq::Agent::new_with_config(cfg);

        let mut state = SessionState {
            base_url: normalize_origin(base_url)
                .unwrap_or_else(|| crate::config::DEFAULT_SERVER_URL.to_string()),
            cookies: BTreeMap::new(),
            app_token: app_token.filter(|s| !s.trim().is_empty()),
            user_agent,
            signin_attempted: false,
        };
        if let Some(cookie) = initial_cookie.as_deref() {
            state.seed_cookie_header(cookie);
        }

        Self {
            agent,
            session: Arc::new(Mutex::new(state)),
        }
    }

    /// Returns the active normalized server origin (`http(s)://host[:port]`).
    pub fn base_url(&self) -> String {
        self.session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .base_url
            .clone()
    }

    /// Updates the server origin (e.g. when a debug intent targets a new local server).
    pub fn set_base_url(&self, origin: &str) {
        if let Some(norm) = normalize_origin(origin) {
            let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            if s.base_url != norm {
                s.base_url = norm;
                s.cookies.clear();
                s.signin_attempted = false;
            }
        }
    }

    /// Clears in-memory session cookies on sign-out.
    pub fn clear_cookies(&self) {
        let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
        s.cookies.clear();
        s.signin_attempted = true;
    }

    /// Exchanges a linked phone's `X-GoodMorning-App` token for a web session cookie via
    /// `POST /api/app/signin` if no cookie is loaded yet.
    pub fn ensure_linked_signin(&self) {
        let (base_url, token, user_agent) = {
            let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            if s.signin_attempted || !s.cookies.is_empty() {
                return;
            }
            let Some(tok) = s.app_token.clone() else {
                return;
            };
            s.signin_attempted = true;
            (s.base_url.clone(), tok, s.user_agent.clone())
        };

        let url = format!("{base_url}/api/app/signin");
        let resp = self
            .agent
            .post(&url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("User-Agent", &user_agent)
            .header("X-GoodMorning-App", &token)
            .send(b"{}".as_slice());

        #[derive(Deserialize)]
        struct SigninResp {
            cookie: Option<String>,
        }

        if let Ok(resp) = resp
            && resp.status().as_u16() == 200
            && let Ok(body) = resp.into_body().read_to_string()
            && let Ok(parsed) = serde_json::from_str::<SigninResp>(&body)
            && let Some(cookie) = parsed.cookie
        {
            let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            s.apply_set_cookie(&cookie);
        }
    }

    /// Executes one blocking HTTP request against the active server origin.
    pub fn execute_blocking(&self, request: HttpRequest) -> Result<HttpResponse, ApiError> {
        validate_same_origin_api_path(&request.path).map_err(|e| ApiError::InvalidInput(e.0))?;
        self.ensure_linked_signin();

        let (base_url, cookie_hdr, user_agent) = {
            let s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            (s.base_url.clone(), s.cookie_header(), s.user_agent.clone())
        };
        let url = format!("{base_url}{}", request.path);

        let result = match request.method {
            HttpMethod::Get => {
                let mut req = self.agent.get(&url).header("User-Agent", &user_agent);
                if request.accept_json {
                    req = req.header("Accept", "application/json");
                }
                if let Some(c) = cookie_hdr.as_deref() {
                    req = req.header("Cookie", c);
                }
                req.call()
            }
            HttpMethod::Post => {
                let mut req = self.agent.post(&url).header("User-Agent", &user_agent);
                if request.accept_json {
                    req = req.header("Accept", "application/json");
                }
                if let Some(c) = cookie_hdr.as_deref() {
                    req = req.header("Cookie", c);
                }
                if let Some(csrf) = request.csrf.as_deref().filter(|s| !s.trim().is_empty()) {
                    req = req.header("X-Briefing-CSRF", csrf);
                }
                match &request.body {
                    HttpBody::Empty => req.send_empty(),
                    HttpBody::Json(json) => req
                        .header("Content-Type", "application/json")
                        .send(json.as_bytes()),
                    HttpBody::OctetStream(bytes) => req
                        .header("Content-Type", "application/octet-stream")
                        .send(bytes.as_slice()),
                }
            }
        };

        let resp = result.map_err(|err| ApiError::Network(err.to_string()))?;
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok());

        {
            let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            for val in resp.headers().get_all("set-cookie") {
                if let Ok(raw) = val.to_str() {
                    s.apply_set_cookie(raw);
                }
            }
        }

        let body = resp
            .into_body()
            .read_to_string()
            .map_err(|err| ApiError::Network(err.to_string()))?;

        Ok(HttpResponse {
            status,
            content_type,
            retry_after,
            body,
        })
    }
}

impl HttpTransport for AndroidHttpTransport {
    fn execute(
        &self,
        request: HttpRequest,
    ) -> impl Future<Output = Result<HttpResponse, ApiError>> {
        let res = self.execute_blocking(request);
        std::future::ready(res)
    }
}

/// Polls an immediately-ready [`GoodMorningClient`] future backed by [`AndroidHttpTransport`]
/// without requiring an async runtime.
pub fn block_on_immediate<F: Future>(future: F) -> F::Output {
    fn clone(_: *const ()) -> RawWaker {
        RawWaker::new(std::ptr::null(), &VTABLE)
    }
    fn noop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);

    // SAFETY: The raw waker uses static no-op functions and null data pointer.
    let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut fut = pin!(future);
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(out) => out,
        Poll::Pending => unreachable!("AndroidHttpTransport futures resolve synchronously"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::client::GoodMorningClient;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn transport_sends_csrf_captures_cookies_and_parses_json() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = std::thread::spawn(move || {
            // Request 1: GET /api/language -> sets cookie
            let (mut s1, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s1.read(&mut buf).unwrap();
            let req1 = String::from_utf8_lossy(&buf[..n]);
            assert!(req1.starts_with("GET /api/language HTTP/1.1"));
            let body1 = r#"{"language":"en"}"#;
            let resp1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: gm_session=tok123; Path=/; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body1.len(),
                body1
            );
            s1.write_all(resp1.as_bytes()).unwrap();

            // Request 2: POST /api/language -> carries Cookie and X-Briefing-CSRF
            let (mut s2, _) = listener.accept().unwrap();
            let n = s2.read(&mut buf).unwrap();
            let req2 = String::from_utf8_lossy(&buf[..n]);
            assert!(req2.starts_with("POST /api/language HTTP/1.1"));
            assert!(req2.contains("gm_session=tok123"), "missing cookie: {req2}");
            assert!(
                req2.contains("csrf-abc-999"),
                "missing X-Briefing-CSRF: {req2}"
            );
            let body2 = r#"{"language":"zh-CN"}"#;
            let resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body2.len(),
                body2
            );
            s2.write_all(resp2.as_bytes()).unwrap();
        });

        let transport = AndroidHttpTransport::new(
            &format!("http://{addr}"),
            "GoodMorningAndroidTest/1.0".to_string(),
            None,
            None,
        );
        let client = GoodMorningClient::with_csrf(transport, "csrf-abc-999");

        let lang = block_on_immediate(client.get_language()).unwrap();
        assert_eq!(lang.language, gm_core::appearance::Locale::En);

        let updated =
            block_on_immediate(client.set_language(gm_core::appearance::Locale::ZhCn)).unwrap();
        assert_eq!(updated.language, gm_core::appearance::Locale::ZhCn);

        server.join().unwrap();
    }
}
