//! Native Rust HTTP transport for Android (`gm_android::transport`).
//!
//! Backed by `ureq` + `rustls` (`ring` + `webpki-roots`), keeping the Android `.so` free of
//! Tokio and OpenSSL bloat while providing:
//! - Same-origin validated API requests with `Origin` + `Sec-Fetch-Site: same-origin` on all POSTs
//!   (matching `src/goodmorning/security/briefing_gateway.py::do_POST`),
//! - Exact session-cookie tracking (`__Host-GoodMorning`) distinct from appearance/language cookies,
//! - Linked-phone sign-in exchange (`POST /api/app/signin` with `X-GoodMorning-App`) with
//!   exponential backoff on transient errors, HTTP 401 stale-cookie recovery + single retry, and
//!   strict respect for explicit `signed_out` state,
//! - Encrypted session-cookie persistence callback via JNI (`GmBridge.saveSessionCookie`),
//! - Real server logout (`POST /api/auth/logout` with `Origin` + `X-Briefing-CSRF`),
//! - Automatic `X-Briefing-CSRF` header attachment on mutating requests,
//! - Synchronous execution on a dedicated worker thread via [`block_on_immediate`].

use std::collections::BTreeMap;
use std::future::Future;
use std::io::{self, Read};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
use std::time::{Duration, Instant};

use gm_core::chat::ChatUploadResponse;
use gm_core::client::{
    ApiError, HttpBody, HttpMethod, HttpRequest, HttpResponse, HttpTransport, chat_upload_path,
    parse_chat_upload_response,
};
use gm_core::format::validate_same_origin_api_path;
use serde::Deserialize;

use crate::config::normalize_origin;
use crate::jni_bridge;

/// Exact session cookie name issued by `briefing_accounts.py` / `briefing_gateway.py`.
pub const SESSION_COOKIE_NAME: &str = "__Host-GoodMorning";

const SIGNIN_BACKOFF_SECS: &[u64] = &[5, 15, 30, 60];

/// Callback invoked whenever a fresh session cookie is minted or received from the server.
pub type SessionPersistHook = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// Shared mutable session state (cookie jar, app link token, signed-out flag, and server origin).
struct SessionState {
    base_url: String,
    cookies: BTreeMap<String, String>,
    app_token: Option<String>,
    user_agent: String,
    signed_out: bool,
    token_revoked: bool,
    signin_failures: u32,
    next_signin_retry_at: Option<Instant>,
    persist_hook: SessionPersistHook,
}

impl SessionState {
    fn seed_cookie_header(&mut self, raw: &str) {
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some((name, val)) = trimmed.split_once('=') {
                let name = name.trim();
                let val = val.trim();
                if !name.is_empty() && !val.is_empty() {
                    self.cookies.insert(name.to_string(), val.to_string());
                }
            }
        }
    }

    /// Parses one `Set-Cookie` header value. Returns `Some(cookie_pair)` when a fresh non-empty
    /// session cookie (`__Host-GoodMorning=<token>`) was stored.
    fn apply_set_cookie(&mut self, header_val: &str) -> Option<String> {
        let mut parts = header_val.split(';');
        let first = parts.next()?.trim();
        let (name, val) = first.split_once('=')?;
        let name = name.trim();
        let val = val.trim();
        if name.is_empty() {
            return None;
        }
        let expired = parts.any(|attr| {
            let trimmed = attr.trim();
            trimmed.split_once('=').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("Max-Age")
                    && v.trim().parse::<i64>().is_ok_and(|n| n <= 0)
            })
        });
        if val.is_empty() || expired {
            self.cookies.remove(name);
            return None;
        }
        self.cookies.insert(name.to_string(), val.to_string());
        if name == SESSION_COOKIE_NAME {
            Some(format!("{SESSION_COOKIE_NAME}={val}"))
        } else {
            None
        }
    }

    /// Applies every `Set-Cookie` header from one HTTP response and returns the resulting
    /// `SESSION_COOKIE_NAME=<val>` pair once if the session cookie was touched and remains live.
    fn apply_set_cookie_headers<'a>(
        &mut self,
        headers: impl IntoIterator<Item = &'a str>,
    ) -> Option<String> {
        let mut session_touched = false;
        for raw in headers {
            if self.apply_set_cookie(raw).is_some()
                || raw
                    .split_once('=')
                    .is_some_and(|(name, _)| name.trim() == SESSION_COOKIE_NAME)
            {
                session_touched = true;
            }
        }
        if session_touched {
            self.cookies
                .get(SESSION_COOKIE_NAME)
                .filter(|v| !v.is_empty())
                .map(|v| format!("{SESSION_COOKIE_NAME}={v}"))
        } else {
            None
        }
    }

    fn has_session_cookie(&self) -> bool {
        self.cookies
            .get(SESSION_COOKIE_NAME)
            .is_some_and(|v| !v.is_empty())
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
    upload_agent: ureq::Agent,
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
        signed_out: bool,
    ) -> Self {
        Self::with_persist_hook(
            base_url,
            user_agent,
            app_token,
            initial_cookie,
            signed_out,
            Arc::new(jni_bridge::save_session_cookie),
        )
    }

    /// Creates a transport with a custom session persistence hook (used in unit tests).
    pub fn with_persist_hook(
        base_url: &str,
        user_agent: String,
        app_token: Option<String>,
        initial_cookie: Option<String>,
        signed_out: bool,
        persist_hook: SessionPersistHook,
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
        let upload_cfg = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_write(Some(Duration::from_secs(45)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(30)))
            .timeout_global(Some(Duration::from_secs(600)))
            .build();
        let upload_agent = ureq::Agent::new_with_config(upload_cfg);

        let mut state = SessionState {
            base_url: normalize_origin(base_url)
                .unwrap_or_else(|| crate::config::DEFAULT_SERVER_URL.to_string()),
            cookies: BTreeMap::new(),
            app_token: app_token.filter(|s| !s.trim().is_empty()),
            user_agent,
            signed_out,
            token_revoked: false,
            signin_failures: 0,
            next_signin_retry_at: None,
            persist_hook,
        };
        if !signed_out && let Some(cookie) = initial_cookie.as_deref() {
            state.seed_cookie_header(cookie);
        }

        Self {
            agent,
            upload_agent,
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

    /// Returns whether the user explicitly signed out.
    pub fn is_signed_out(&self) -> bool {
        self.session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .signed_out
    }

    /// Updates the server origin and clears all credentials/cookies scoped to the previous origin.
    /// Returns `true` when the origin actually changed.
    pub fn set_base_url(&self, origin: &str) -> bool {
        let Some(norm) = normalize_origin(origin) else {
            return false;
        };
        let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
        if s.base_url != norm {
            s.base_url = norm;
            s.cookies.clear();
            s.app_token = None;
            s.token_revoked = false;
            s.signin_failures = 0;
            s.next_signin_retry_at = None;
            return true;
        }
        false
    }

    /// Installs a freshly captured session cookie (e.g. from `AuthWebActivity`), clearing any
    /// explicit `signed_out` flag.
    pub fn install_session_cookie(&self, raw_cookie: &str) {
        let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
        s.signed_out = false;
        s.token_revoked = false;
        s.signin_failures = 0;
        s.next_signin_retry_at = None;
        s.seed_cookie_header(raw_cookie);
    }

    /// Calls `POST /api/auth/logout` with `Origin`, `Sec-Fetch-Site: same-origin`, and
    /// `X-Briefing-CSRF`. Only clears local session cookies and marks `signed_out = true` when
    /// the server confirms HTTP 2xx (or HTTP 401 when already unauthenticated).
    pub fn logout(&self, csrf: Option<&str>) -> Result<(), ApiError> {
        let resp = self.send_once(&HttpRequest {
            method: HttpMethod::Post,
            path: "/api/auth/logout".to_string(),
            csrf: csrf.map(str::to_string),
            accept_json: true,
            body: HttpBody::Json("{}".to_string()),
        })?;
        if (200..300).contains(&resp.status) || resp.status == 401 {
            let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            s.cookies.clear();
            s.signed_out = true;
            s.signin_failures = 0;
            s.next_signin_retry_at = None;
            Ok(())
        } else {
            let message = serde_json::from_str::<serde_json::Value>(&resp.body)
                .ok()
                .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
                .unwrap_or_else(|| resp.body.trim().to_string());
            Err(ApiError::HttpStatus {
                status: resp.status,
                message: if message.is_empty() {
                    format!("Sign out failed (HTTP {})", resp.status)
                } else {
                    message
                },
            })
        }
    }

    /// Attempts to exchange a linked phone's `X-GoodMorning-App` token for a `__Host-GoodMorning`
    /// session cookie via `POST /api/app/signin`.
    ///
    /// Returns `true` when a fresh session cookie was obtained and stored.
    pub fn try_linked_signin(&self, force: bool) -> bool {
        let (base_url, token, user_agent, persist_hook) = {
            let s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            if s.signed_out || s.token_revoked {
                return false;
            }
            if !force && s.has_session_cookie() {
                return false;
            }
            if !force
                && let Some(retry_at) = s.next_signin_retry_at
                && Instant::now() < retry_at
            {
                return false;
            }
            let Some(tok) = s.app_token.clone() else {
                return false;
            };
            (
                s.base_url.clone(),
                tok,
                s.user_agent.clone(),
                s.persist_hook.clone(),
            )
        };

        let url = format!("{base_url}/api/app/signin");
        let resp = self
            .agent
            .post(&url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .header("Origin", &base_url)
            .header("Sec-Fetch-Site", "same-origin")
            .header("User-Agent", &user_agent)
            .header("X-GoodMorning-App", &token)
            .send(b"{}".as_slice());

        #[derive(Deserialize)]
        struct SigninResp {
            cookie: Option<String>,
        }

        match resp {
            Ok(resp) => {
                let status = resp.status().as_u16();
                if status == 200
                    && let Ok(body) = resp.into_body().read_to_string()
                    && let Ok(parsed) = serde_json::from_str::<SigninResp>(&body)
                    && let Some(cookie) = parsed.cookie
                {
                    let minted = {
                        let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
                        s.signin_failures = 0;
                        s.next_signin_retry_at = None;
                        s.apply_set_cookie(&cookie)
                    };
                    if let Some(pair) = minted {
                        persist_hook(&base_url, &pair);
                        return true;
                    }
                    return false;
                }
                let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
                if status == 401 || status == 403 {
                    // Phone link was revoked or rejected; stop hammering with this token.
                    s.token_revoked = true;
                    s.app_token = None;
                } else {
                    // Transient 429/5xx: back off instead of permanently disabling.
                    let idx = (s.signin_failures as usize).min(SIGNIN_BACKOFF_SECS.len() - 1);
                    s.signin_failures = s.signin_failures.saturating_add(1);
                    s.next_signin_retry_at =
                        Some(Instant::now() + Duration::from_secs(SIGNIN_BACKOFF_SECS[idx]));
                }
                false
            }
            Err(_) => {
                let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
                let idx = (s.signin_failures as usize).min(SIGNIN_BACKOFF_SECS.len() - 1);
                s.signin_failures = s.signin_failures.saturating_add(1);
                s.next_signin_retry_at =
                    Some(Instant::now() + Duration::from_secs(SIGNIN_BACKOFF_SECS[idx]));
                false
            }
        }
    }

    fn send_once(&self, request: &HttpRequest) -> Result<HttpResponse, ApiError> {
        let (base_url, cookie_hdr, user_agent, persist_hook) = {
            let s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            (
                s.base_url.clone(),
                s.cookie_header(),
                s.user_agent.clone(),
                s.persist_hook.clone(),
            )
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
                let mut req = self
                    .agent
                    .post(&url)
                    .header("User-Agent", &user_agent)
                    .header("Origin", &base_url)
                    .header("Sec-Fetch-Site", "same-origin");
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

        let persisted_session = {
            let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            s.apply_set_cookie_headers(
                resp.headers()
                    .get_all("set-cookie")
                    .iter()
                    .filter_map(|v| v.to_str().ok()),
            )
        };
        if let Some(pair) = persisted_session {
            persist_hook(&base_url, &pair);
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

    fn fetch_csrf_once(&self) -> Result<String, ApiError> {
        let resp = self.send_once(&HttpRequest {
            method: HttpMethod::Get,
            path: "/api/ui/bootstrap?page=chat".to_string(),
            csrf: None,
            accept_json: true,
            body: HttpBody::Empty,
        })?;
        parse_csrf_from_bootstrap(resp)
    }

    /// Fetches a fresh CSRF token from `GET /api/ui/bootstrap?page=chat` using normal 401 recovery.
    pub fn fetch_csrf(&self) -> Result<String, ApiError> {
        let resp = self.execute_blocking(HttpRequest {
            method: HttpMethod::Get,
            path: "/api/ui/bootstrap?page=chat".to_string(),
            csrf: None,
            accept_json: true,
            body: HttpBody::Empty,
        })?;
        parse_csrf_from_bootstrap(resp)
    }

    fn send_upload_once<F>(
        &self,
        path: &str,
        csrf: &str,
        bytes: &[u8],
        shutdown: &Option<Arc<AtomicBool>>,
        on_progress: &mut F,
    ) -> Result<HttpResponse, ApiError>
    where
        F: FnMut(f32),
    {
        let (base_url, cookie_hdr, user_agent, persist_hook) = {
            let s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            (
                s.base_url.clone(),
                s.cookie_header(),
                s.user_agent.clone(),
                s.persist_hook.clone(),
            )
        };
        let url = format!("{base_url}{path}");
        let mut reader = ProgressReader {
            data: bytes,
            pos: 0,
            chunk_cap: UPLOAD_CHUNK_BYTES,
            last_reported: 0.02,
            last_emit: Instant::now(),
            shutdown: shutdown.as_ref().map(Arc::clone),
            on_progress,
        };
        let mut req = self
            .upload_agent
            .post(&url)
            .header("User-Agent", &user_agent)
            .header("Origin", &base_url)
            .header("Sec-Fetch-Site", "same-origin")
            .header("Accept", "application/json")
            .header("Content-Type", "application/octet-stream")
            // Explicitly setting Content-Length prevents ureq from switching to chunked encoding,
            // which briefing_gateway.py rejects for uploads.
            .header("Content-Length", &bytes.len().to_string())
            .header("X-Briefing-CSRF", csrf);
        if let Some(c) = cookie_hdr.as_deref() {
            req = req.header("Cookie", c);
        }
        let resp = req
            .send(ureq::SendBody::from_reader(&mut reader))
            .map_err(|err| ApiError::Network(err.to_string()))?;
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

        let persisted_session = {
            let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            s.apply_set_cookie_headers(
                resp.headers()
                    .get_all("set-cookie")
                    .iter()
                    .filter_map(|v| v.to_str().ok()),
            )
        };
        if let Some(pair) = persisted_session {
            persist_hook(&base_url, &pair);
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

    /// Streams a raw binary chat attachment with live progress updates, a generous upload timeout,
    /// explicit `Content-Length` (no chunked transfer encoding), and 401 recovery that refreshes
    /// `X-Briefing-CSRF` before retrying once.
    ///
    /// Returns `(upload_response, refreshed_csrf)` where `refreshed_csrf` is `Some` whenever a
    /// fresh CSRF token was fetched during this call.
    pub fn upload_chat_attachment_with_progress<F>(
        &self,
        upload_id: &str,
        filename: &str,
        csrf: Option<&str>,
        bytes: &[u8],
        shutdown: Option<Arc<AtomicBool>>,
        mut on_progress: F,
    ) -> Result<(ChatUploadResponse, Option<String>), ApiError>
    where
        F: FnMut(f32),
    {
        let path = chat_upload_path(upload_id, filename)?;
        let _ = self.try_linked_signin(false);

        let mut refreshed_csrf = None;
        let mut active_csrf = match csrf.filter(|s| !s.trim().is_empty()) {
            Some(tok) => tok.to_string(),
            None => {
                let fresh = self.fetch_csrf()?;
                refreshed_csrf = Some(fresh.clone());
                fresh
            }
        };

        on_progress(0.02);
        let mut resp = self.send_upload_once(&path, &active_csrf, bytes, &shutdown, &mut on_progress)?;
        if resp.status == 401 {
            let can_recover = {
                let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
                if !s.signed_out && !s.token_revoked && s.app_token.is_some() {
                    s.cookies.remove(SESSION_COOKIE_NAME);
                    true
                } else {
                    false
                }
            };
            if can_recover && self.try_linked_signin(true) {
                active_csrf = self.fetch_csrf_once()?;
                refreshed_csrf = Some(active_csrf.clone());
                on_progress(0.02);
                resp = self.send_upload_once(
                    &path,
                    &active_csrf,
                    bytes,
                    &shutdown,
                    &mut on_progress,
                )?;
            }
        }
        let uploaded = parse_chat_upload_response(resp)?;
        Ok((uploaded, refreshed_csrf))
    }

    /// Executes one blocking HTTP request against the active server origin, performing automatic
    /// linked-phone sign-in when needed and retrying once after HTTP 401 on stale session cookies.
    pub fn execute_blocking(&self, mut request: HttpRequest) -> Result<HttpResponse, ApiError> {
        validate_same_origin_api_path(&request.path).map_err(|e| ApiError::InvalidInput(e.0))?;
        let _ = self.try_linked_signin(false);

        let resp = self.send_once(&request)?;
        if resp.status == 401 {
            let can_recover = {
                let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
                if !s.signed_out && !s.token_revoked && s.app_token.is_some() {
                    s.cookies.remove(SESSION_COOKIE_NAME);
                    true
                } else {
                    false
                }
            };
            if can_recover && self.try_linked_signin(true) {
                if request.method == HttpMethod::Post
                    && request.csrf.as_deref().is_some_and(|s| !s.trim().is_empty())
                    && let Ok(fresh_csrf) = self.fetch_csrf_once()
                {
                    request.csrf = Some(fresh_csrf);
                }
                return self.send_once(&request);
            }
        }
        Ok(resp)
    }

    fn fetch_bytes_once(&self, path: &str) -> Result<(u16, Vec<u8>), ApiError> {
        let (base_url, cookie_hdr, user_agent) = {
            let s = self.session.lock().unwrap_or_else(|p| p.into_inner());
            (s.base_url.clone(), s.cookie_header(), s.user_agent.clone())
        };
        let url = format!("{base_url}{path}");
        let mut req = self.agent.get(&url).header("User-Agent", &user_agent);
        if let Some(c) = cookie_hdr.as_deref() {
            req = req.header("Cookie", c);
        }
        let resp = req
            .call()
            .map_err(|err| ApiError::Network(err.to_string()))?;
        let status = resp.status().as_u16();
        let bytes = resp
            .into_body()
            .with_config()
            .limit(10 * 1024 * 1024)
            .read_to_vec()
            .map_err(|err| ApiError::Network(err.to_string()))?;
        Ok((status, bytes))
    }

    /// Fetches authenticated same-origin binary bytes (e.g. `/api/avatar/image/<64-hex>.png`),
    /// retrying once after HTTP 401 when linked-phone sign-in can mint a fresh cookie.
    pub fn fetch_bytes(&self, path: &str) -> Result<Vec<u8>, ApiError> {
        validate_same_origin_api_path(path).map_err(|e| ApiError::InvalidInput(e.0))?;
        let _ = self.try_linked_signin(false);
        let (status, bytes) = self.fetch_bytes_once(path)?;
        if status == 401 {
            let can_recover = {
                let mut s = self.session.lock().unwrap_or_else(|p| p.into_inner());
                if !s.signed_out && !s.token_revoked && s.app_token.is_some() {
                    s.cookies.remove(SESSION_COOKIE_NAME);
                    true
                } else {
                    false
                }
            };
            if can_recover && self.try_linked_signin(true) {
                let (retry_status, retry_bytes) = self.fetch_bytes_once(path)?;
                if (200..=299).contains(&retry_status) {
                    return Ok(retry_bytes);
                }
                return Err(ApiError::HttpStatus {
                    status: retry_status,
                    message: "Image fetch failed".to_string(),
                });
            }
            return Err(ApiError::Unauthorized);
        }
        if (200..=299).contains(&status) {
            Ok(bytes)
        } else {
            Err(ApiError::HttpStatus {
                status,
                message: "Image fetch failed".to_string(),
            })
        }
    }
}

const UPLOAD_CHUNK_BYTES: usize = 16 * 1024;

struct ProgressReader<'a, F> {
    data: &'a [u8],
    pos: usize,
    chunk_cap: usize,
    last_reported: f32,
    last_emit: Instant,
    shutdown: Option<Arc<AtomicBool>>,
    on_progress: &'a mut F,
}

impl<F: FnMut(f32)> Read for ProgressReader<'_, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self
            .shutdown
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Upload cancelled",
            ));
        }
        let remaining = self.data.len().saturating_sub(self.pos);
        if remaining == 0 {
            return Ok(0);
        }
        let take = buf.len().min(self.chunk_cap).min(remaining);
        buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
        self.pos += take;

        let total = self.data.len();
        let frac = if total == 0 {
            0.95
        } else {
            (0.02 + 0.93 * (self.pos as f32 / total as f32)).min(0.95)
        };
        if frac - self.last_reported >= 0.02
            || self.last_emit.elapsed() >= Duration::from_millis(120)
            || self.pos == total
        {
            self.last_reported = frac;
            self.last_emit = Instant::now();
            (self.on_progress)(frac);
        }
        Ok(take)
    }
}

fn parse_csrf_from_bootstrap(resp: HttpResponse) -> Result<String, ApiError> {
    if resp.status == 401 {
        return Err(ApiError::Unauthorized);
    }
    if !(200..=299).contains(&resp.status) {
        return Err(ApiError::HttpStatus {
            status: resp.status,
            message: "Could not refresh session security token".to_string(),
        });
    }
    #[derive(Deserialize)]
    struct CsrfOnly {
        csrf: Option<String>,
    }
    let parsed: CsrfOnly = serde_json::from_str(&resp.body)
        .map_err(|err| ApiError::Decode(format!("Invalid bootstrap JSON: {err}")))?;
    parsed
        .csrf
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ApiError::Decode("Bootstrap response missing csrf token".to_string()))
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

    fn read_http_req(stream: &mut std::net::TcpStream) -> String {
        let mut buf = [0u8; 8192];
        let n = stream.read(&mut buf).unwrap();
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    fn write_http_resp(
        stream: &mut std::net::TcpStream,
        status: &str,
        extra_headers: &str,
        body: &str,
    ) {
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(resp.as_bytes()).unwrap();
    }

    #[test]
    fn transport_sends_origin_sec_fetch_csrf_and_persists_session_cookie() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_origin = format!("http://{addr}");
        let origin_for_srv = expected_origin.clone();

        let server = std::thread::spawn(move || {
            let (mut s1, _) = listener.accept().unwrap();
            let req1 = read_http_req(&mut s1);
            assert!(req1.starts_with("GET /api/language HTTP/1.1"));
            write_http_resp(
                &mut s1,
                "200 OK",
                &format!(
                    "Set-Cookie: {SESSION_COOKIE_NAME}=tok123; Path=/; HttpOnly\r\nSet-Cookie: GoodMorningLanguage=en; Path=/\r\n"
                ),
                r#"{"language":"en"}"#,
            );

            let (mut s2, _) = listener.accept().unwrap();
            let req2 = read_http_req(&mut s2);
            assert!(req2.starts_with("POST /api/language HTTP/1.1"));
            let req2_lower = req2.to_ascii_lowercase();
            assert!(
                req2_lower.contains(&format!("origin: {}", origin_for_srv.to_ascii_lowercase())),
                "missing Origin header: {req2}"
            );
            assert!(
                req2_lower.contains("sec-fetch-site: same-origin"),
                "missing Sec-Fetch-Site header: {req2}"
            );
            assert!(
                req2.contains(&format!("{SESSION_COOKIE_NAME}=tok123")),
                "missing session cookie: {req2}"
            );
            assert!(req2.contains("csrf-abc-999"), "missing CSRF: {req2}");
            write_http_resp(&mut s2, "200 OK", "", r#"{"language":"zh-CN"}"#);
        });

        let persisted = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let persisted_clone = persisted.clone();
        let transport = AndroidHttpTransport::with_persist_hook(
            &expected_origin,
            "GoodMorningAndroidTest/1.0".to_string(),
            None,
            None,
            false,
            Arc::new(move |origin, cookie| {
                persisted_clone
                    .lock()
                    .unwrap()
                    .push((origin.to_string(), cookie.to_string()));
            }),
        );
        let client = GoodMorningClient::with_csrf(transport, "csrf-abc-999");

        let lang = block_on_immediate(client.get_language()).unwrap();
        assert_eq!(lang.language, gm_core::appearance::Locale::En);
        assert_eq!(
            persisted.lock().unwrap().as_slice(),
            &[(
                expected_origin.clone(),
                format!("{SESSION_COOKIE_NAME}=tok123")
            )]
        );

        let updated =
            block_on_immediate(client.set_language(gm_core::appearance::Locale::ZhCn)).unwrap();
        assert_eq!(updated.language, gm_core::appearance::Locale::ZhCn);

        server.join().unwrap();
    }

    #[test]
    fn non_session_cookie_does_not_block_linked_signin_and_401_recovers_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let origin = format!("http://{addr}");

        let server = std::thread::spawn(move || {
            // 1. Even though GoodMorningLanguage=en is seeded, __Host-GoodMorning is absent -> calls /api/app/signin
            let (mut s1, _) = listener.accept().unwrap();
            let req1 = read_http_req(&mut s1);
            assert!(req1.starts_with("POST /api/app/signin HTTP/1.1"), "{req1}");
            assert!(req1.contains("phone-tok-1"), "{req1}");
            write_http_resp(
                &mut s1,
                "200 OK",
                "",
                &format!(r#"{{"cookie":"{SESSION_COOKIE_NAME}=stale_tok; Path=/; HttpOnly"}}"#),
            );

            // 2. First GET /api/language sees stale_tok -> returns 401
            let (mut s2, _) = listener.accept().unwrap();
            let req2 = read_http_req(&mut s2);
            assert!(req2.starts_with("GET /api/language HTTP/1.1"), "{req2}");
            assert!(req2.contains("stale_tok"), "{req2}");
            write_http_resp(&mut s2, "401 Unauthorized", "", r#"{"error":"expired"}"#);

            // 3. Transport drops stale cookie and calls /api/app/signin again
            let (mut s3, _) = listener.accept().unwrap();
            let req3 = read_http_req(&mut s3);
            assert!(req3.starts_with("POST /api/app/signin HTTP/1.1"), "{req3}");
            write_http_resp(
                &mut s3,
                "200 OK",
                "",
                &format!(r#"{{"cookie":"{SESSION_COOKIE_NAME}=fresh_tok; Path=/; HttpOnly"}}"#),
            );

            // 4. Retries GET /api/language with fresh_tok -> 200 OK
            let (mut s4, _) = listener.accept().unwrap();
            let req4 = read_http_req(&mut s4);
            assert!(req4.starts_with("GET /api/language HTTP/1.1"), "{req4}");
            assert!(req4.contains("fresh_tok"), "{req4}");
            write_http_resp(&mut s4, "200 OK", "", r#"{"language":"en"}"#);
        });

        let transport = AndroidHttpTransport::with_persist_hook(
            &origin,
            "GoodMorningAndroidTest/1.0".to_string(),
            Some("phone-tok-1".to_string()),
            Some("GoodMorningLanguage=en".to_string()),
            false,
            Arc::new(|_, _| {}),
        );
        let client = GoodMorningClient::new(transport);
        let lang = block_on_immediate(client.get_language()).unwrap();
        assert_eq!(lang.language, gm_core::appearance::Locale::En);
        server.join().unwrap();
    }

    #[test]
    fn logout_calls_api_auth_logout_and_blocks_auto_signin() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let origin = format!("http://{addr}");
        let origin_srv = origin.clone();

        let server = std::thread::spawn(move || {
            // 1. POST /api/auth/logout with Origin + CSRF + Cookie -> 200 OK
            let (mut s1, _) = listener.accept().unwrap();
            let req1 = read_http_req(&mut s1);
            assert!(req1.starts_with("POST /api/auth/logout HTTP/1.1"), "{req1}");
            assert!(
                req1.to_ascii_lowercase()
                    .contains(&format!("origin: {}", origin_srv.to_ascii_lowercase())),
                "{req1}"
            );
            assert!(req1.contains("csrf-logout"), "{req1}");
            write_http_resp(
                &mut s1,
                "200 OK",
                &format!("Set-Cookie: {SESSION_COOKIE_NAME}=; Path=/; Max-Age=0\r\n"),
                r#"{"next":"/login"}"#,
            );

            // 2. Subsequent GET /api/language must NOT call /api/app/signin because signed_out=true
            let (mut s2, _) = listener.accept().unwrap();
            let req2 = read_http_req(&mut s2);
            assert!(
                req2.starts_with("GET /api/language HTTP/1.1"),
                "signed_out transport must not call /api/app/signin: {req2}"
            );
            assert!(!req2.contains(SESSION_COOKIE_NAME), "{req2}");
            write_http_resp(
                &mut s2,
                "401 Unauthorized",
                "",
                r#"{"error":"Login required"}"#,
            );
        });

        let transport = AndroidHttpTransport::with_persist_hook(
            &origin,
            "GoodMorningAndroidTest/1.0".to_string(),
            Some("phone-tok-1".to_string()),
            Some(format!("{SESSION_COOKIE_NAME}=active_tok")),
            false,
            Arc::new(|_, _| {}),
        );
        transport.logout(Some("csrf-logout")).unwrap();
        assert!(transport.is_signed_out());

        let client = GoodMorningClient::new(transport);
        let err = block_on_immediate(client.get_language()).unwrap_err();
        assert_eq!(err, ApiError::Unauthorized);
        server.join().unwrap();
    }

    #[test]
    fn set_base_url_clears_credentials_and_cookies() {
        let transport = AndroidHttpTransport::with_persist_hook(
            "https://gm.love765.me",
            "UA".to_string(),
            Some("secret-token".to_string()),
            Some(format!("{SESSION_COOKIE_NAME}=abc")),
            false,
            Arc::new(|_, _| {}),
        );
        assert!(transport.set_base_url("http://127.0.0.1:18792"));
        let s = transport.session.lock().unwrap();
        assert_eq!(s.base_url, "http://127.0.0.1:18792");
        assert!(s.cookies.is_empty());
        assert!(s.app_token.is_none());
    }

    #[test]
    fn set_cookie_expires_on_any_non_positive_max_age() {
        let mut state = SessionState {
            base_url: "https://gm.love765.me".to_string(),
            cookies: BTreeMap::new(),
            app_token: None,
            user_agent: "UA".to_string(),
            signed_out: false,
            token_revoked: false,
            signin_failures: 0,
            next_signin_retry_at: None,
            persist_hook: Arc::new(|_, _| {}),
        };

        assert_eq!(
            state.apply_set_cookie(&format!(
                "{SESSION_COOKIE_NAME}=tok1; Path=/; Max-Age=3600; HttpOnly"
            )),
            Some(format!("{SESSION_COOKIE_NAME}=tok1"))
        );
        assert!(state.has_session_cookie());

        // Negative Max-Age expires the cookie even when the value is non-empty.
        assert_eq!(
            state.apply_set_cookie(&format!(
                "{SESSION_COOKIE_NAME}=tok1; Path=/; Max-Age=-1"
            )),
            None
        );
        assert!(!state.has_session_cookie());

        // Re-seed and verify lowercase + whitespace negative Max-Age and Max-Age=0 also expire it.
        state.apply_set_cookie(&format!("{SESSION_COOKIE_NAME}=tok2; Path=/"));
        assert!(state.has_session_cookie());
        assert_eq!(
            state.apply_set_cookie(&format!(
                "{SESSION_COOKIE_NAME}=tok2; max-age = -3600; Path=/"
            )),
            None
        );
        assert!(!state.has_session_cookie());

        state.apply_set_cookie(&format!("{SESSION_COOKIE_NAME}=tok3; Path=/"));
        assert_eq!(
            state.apply_set_cookie(&format!("{SESSION_COOKIE_NAME}=tok3; Max-Age=0")),
            None
        );
        assert!(!state.has_session_cookie());
    }

    #[test]
    fn set_cookie_headers_set_then_expire_does_not_persist_dead_cookie() {
        let mut state = SessionState {
            base_url: "https://gm.love765.me".to_string(),
            cookies: BTreeMap::new(),
            app_token: None,
            user_agent: "UA".to_string(),
            signed_out: false,
            token_revoked: false,
            signin_failures: 0,
            next_signin_retry_at: None,
            persist_hook: Arc::new(|_, _| {}),
        };

        let set_live = format!("{SESSION_COOKIE_NAME}=live_tok; Path=/; HttpOnly");
        let expire = format!("{SESSION_COOKIE_NAME}=; Path=/; Max-Age=0");
        let lang = "GoodMorningLanguage=en; Path=/".to_string();

        // Set followed by Max-Age=0 expiry in the same response must NOT persist the dead token.
        assert_eq!(
            state.apply_set_cookie_headers([set_live.as_str(), expire.as_str()]),
            None
        );
        assert!(!state.has_session_cookie());

        // Set twice returns only the final live token once.
        let set_rotated = format!("{SESSION_COOKIE_NAME}=rotated_tok; Path=/; HttpOnly");
        assert_eq!(
            state.apply_set_cookie_headers([set_live.as_str(), set_rotated.as_str()]),
            Some(format!("{SESSION_COOKIE_NAME}=rotated_tok"))
        );

        // Unrelated cookie header does not re-persist the unchanged session cookie.
        assert_eq!(state.apply_set_cookie_headers([lang.as_str()]), None);
    }

    fn read_http_req_full(stream: &mut std::net::TcpStream) -> (String, Vec<u8>) {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 8192];
        let header_end = loop {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP headers");
            raw.extend_from_slice(&buf[..n]);
            if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&raw[..header_end]).into_owned();
        let content_len = headers
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while raw.len() < header_end + content_len {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP body");
            raw.extend_from_slice(&buf[..n]);
        }
        (headers, raw[header_end..header_end + content_len].to_vec())
    }

    #[test]
    fn upload_with_progress_sends_content_length_and_emits_monotonic_updates() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let origin = format!("http://{addr}");
        let payload = vec![0x42u8; 64 * 1024];
        let expected_len = payload.len();
        let upload_id = "1".repeat(32);
        let resp_body = format!(
            r#"{{"id":"{upload_id}","name":"shot.png","size":{expected_len},"mime":"image/png"}}"#
        );

        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let (headers, body) = read_http_req_full(&mut s);
            let lower = headers.to_ascii_lowercase();
            assert!(
                headers.starts_with(&format!("POST /api/chat-uploads/{}?", "1".repeat(32))),
                "unexpected request line: {headers}"
            );
            assert!(
                lower.contains(&format!("content-length: {expected_len}\r\n")),
                "upload must send explicit Content-Length: {headers}"
            );
            assert!(
                !lower.contains("transfer-encoding: chunked"),
                "upload must not use chunked encoding: {headers}"
            );
            assert!(
                lower.contains("content-type: application/octet-stream\r\n"),
                "upload must send octet-stream Content-Type: {headers}"
            );
            assert!(
                lower.contains("x-briefing-csrf: csrf-upload\r\n"),
                "upload must send X-Briefing-CSRF: {headers}"
            );
            assert_eq!(body.len(), expected_len);
            write_http_resp(&mut s, "201 Created", "", &resp_body);
        });

        let transport = AndroidHttpTransport::with_persist_hook(
            &origin,
            "GoodMorningAndroidTest/1.0".to_string(),
            None,
            Some(format!("{SESSION_COOKIE_NAME}=tok")),
            false,
            Arc::new(|_, _| {}),
        );
        let mut updates = Vec::new();
        let (uploaded, refreshed) = transport
            .upload_chat_attachment_with_progress(
                &upload_id,
                "shot.png",
                Some("csrf-upload"),
                &payload,
                None,
                |p| updates.push(p),
            )
            .expect("upload should succeed");
        server.join().unwrap();

        assert_eq!(uploaded.id, upload_id);
        assert_eq!(uploaded.size, expected_len as u64);
        assert!(refreshed.is_none());
        assert!(
            updates.len() >= 2,
            "expected multiple progress updates, got {updates:?}"
        );
        assert!((updates[0] - 0.02).abs() < 1e-6);
        assert!(updates.windows(2).all(|w| w[1] >= w[0]));
        assert!(updates.last().copied().unwrap() <= 0.95);
    }

    #[test]
    fn upload_401_recovery_refreshes_csrf_before_retrying() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let origin = format!("http://{addr}");
        let upload_id = "2".repeat(32);
        let upload_id_resp = upload_id.clone();

        let server = std::thread::spawn(move || {
            // 1. Stale session upload returns 401
            let (mut s1, _) = listener.accept().unwrap();
            let (h1, _) = read_http_req_full(&mut s1);
            assert!(h1.to_ascii_lowercase().contains("x-briefing-csrf: old-csrf"));
            write_http_resp(&mut s1, "401 Unauthorized", "", r#"{"error":"expired"}"#);

            // 2. Linked-phone signin mints fresh cookie
            let (mut s2, _) = listener.accept().unwrap();
            let (h2, _) = read_http_req_full(&mut s2);
            assert!(h2.starts_with("POST /api/app/signin HTTP/1.1"), "{h2}");
            write_http_resp(
                &mut s2,
                "200 OK",
                "",
                &format!(r#"{{"cookie":"{SESSION_COOKIE_NAME}=fresh_tok; Path=/; HttpOnly"}}"#),
            );

            // 3. Transport fetches fresh CSRF from /api/ui/bootstrap?page=chat
            let (mut s3, _) = listener.accept().unwrap();
            let (h3, _) = read_http_req_full(&mut s3);
            assert!(
                h3.starts_with("GET /api/ui/bootstrap?page=chat HTTP/1.1"),
                "{h3}"
            );
            assert!(h3.contains(&format!("{SESSION_COOKIE_NAME}=fresh_tok")), "{h3}");
            write_http_resp(&mut s3, "200 OK", "", r#"{"csrf":"fresh-csrf"}"#);

            // 4. Retried upload uses both fresh cookie and fresh CSRF
            let (mut s4, _) = listener.accept().unwrap();
            let (h4, b4) = read_http_req_full(&mut s4);
            let h4_low = h4.to_ascii_lowercase();
            assert!(h4.contains(&format!("{SESSION_COOKIE_NAME}=fresh_tok")), "{h4}");
            assert!(h4_low.contains("x-briefing-csrf: fresh-csrf\r\n"), "{h4}");
            assert_eq!(b4, b"pngdata");
            write_http_resp(
                &mut s4,
                "201 Created",
                "",
                &format!(
                    r#"{{"id":"{upload_id_resp}","name":"a.png","size":7,"mime":"image/png"}}"#
                ),
            );
        });

        let transport = AndroidHttpTransport::with_persist_hook(
            &origin,
            "GoodMorningAndroidTest/1.0".to_string(),
            Some("phone-tok".to_string()),
            Some(format!("{SESSION_COOKIE_NAME}=stale_tok")),
            false,
            Arc::new(|_, _| {}),
        );
        let (uploaded, refreshed) = transport
            .upload_chat_attachment_with_progress(
                &upload_id,
                "a.png",
                Some("old-csrf"),
                b"pngdata",
                None,
                |_| {},
            )
            .expect("upload should recover on 401 with refreshed CSRF");
        server.join().unwrap();

        assert_eq!(uploaded.id, upload_id);
        assert_eq!(refreshed.as_deref(), Some("fresh-csrf"));
    }
}
