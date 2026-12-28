//! Browser (`wasm32-unknown-unknown`) [`HttpTransport`] implementation.
//!
//! Enforces:
//! - `RequestMode::SameOrigin`
//! - `RequestCredentials::Include`
//! - `RequestCache::NoCache` on `GET` (always revalidates via `If-None-Match` / `304 Not Modified`
//!   when the server permits `private, no-cache`, while never serving stale data) and
//!   `RequestCache::NoStore` on mutations (`POST`/uploads)
//! - `X-Briefing-CSRF` header on mutations
//! - `Content-Type: application/json` response verification (so HTML redirects never pass as JSON)
//! - Raw binary `Blob` or byte-slice uploads (`application/octet-stream`) to
//!   `POST /api/chat-uploads/<32-hex>?name=<urlencoded>`
//! - Zero JSPI (standard `js_sys::futures::JsFuture` only, preserving Safari/Firefox/older
//!   Chromium compatibility).

#![cfg(target_arch = "wasm32")]

use crate::chat::ChatUploadResponse;
use crate::client::{
    ApiError, HttpBody, HttpRequest, HttpResponse, HttpTransport, is_json_content_type,
    parse_json_response, validate_browser_csrf,
};
use crate::format::{
    percent_encode_component, validate_same_origin_api_path, validate_upload_filename,
    validate_upload_id,
};
use crate::secondary::{AvatarSettingsResponse, AvatarUploadVariant, MAX_AVATAR_UPLOAD_BYTES};
use js_sys::futures::JsFuture;
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};

/// Default request timeout for ordinary browser JSON `fetch()` calls (milliseconds).
const FETCH_TIMEOUT_MS: i32 = 30_000;

/// Generous timeout for binary attachment/avatar uploads (10 minutes, milliseconds) so large
/// transfers on slower connections are not aborted by the 30 s JSON timeout.
const UPLOAD_TIMEOUT_MS: i32 = 600_000;

/// Browser `window.fetch` transport for `wasm32-unknown-unknown`.
#[derive(Debug, Clone, Copy, Default)]
pub struct BrowserTransport;

impl BrowserTransport {
    pub const fn new() -> Self {
        Self
    }

    /// Reads the active CSRF token from `<meta name="briefing-csrf" content="...">` or
    /// `window.__GM_CSRF__`.
    pub fn read_page_csrf_token() -> Option<String> {
        let window = web_sys::window()?;
        if let Some(doc) = window.document()
            && let Ok(Some(meta)) = doc.query_selector(r#"meta[name="briefing-csrf"]"#)
            && let Some(content) = meta.get_attribute("content")
        {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let Ok(val) = js_sys::Reflect::get(&window, &JsValue::from_str("__GM_CSRF__"))
            && let Some(s) = val.as_string()
        {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        None
    }

    /// Uploads a browser `Blob` / `File` directly to GoodMorning's binary upload endpoint without
    /// copying bytes into WASM linear memory.
    pub async fn upload_blob_same_origin(
        &self,
        upload_id: &str,
        filename: &str,
        blob: &web_sys::Blob,
        csrf_token: &str,
    ) -> Result<ChatUploadResponse, ApiError> {
        let (parsed, _raw) = self
            .upload_blob_same_origin_with_raw(upload_id, filename, blob, csrf_token)
            .await?;
        Ok(parsed)
    }

    /// Uploads a browser `Blob` / `File` and returns both the parsed [`ChatUploadResponse`] and
    /// the original validated JSON body so callers can forward JSON to JS without re-serializing.
    pub async fn upload_blob_same_origin_with_raw(
        &self,
        upload_id: &str,
        filename: &str,
        blob: &web_sys::Blob,
        csrf_token: &str,
    ) -> Result<(ChatUploadResponse, String), ApiError> {
        let upload_id = validate_upload_id(upload_id).map_err(|e| ApiError::InvalidInput(e.0))?;
        let filename =
            validate_upload_filename(filename).map_err(|e| ApiError::InvalidInput(e.0))?;
        if csrf_token.trim().is_empty() {
            return Err(ApiError::InvalidInput(
                "X-Briefing-CSRF token is required for uploads".to_string(),
            ));
        }
        let path = format!(
            "/api/chat-uploads/{upload_id}?name={}",
            percent_encode_component(filename)
        );
        validate_same_origin_api_path(&path).map_err(|e| ApiError::InvalidInput(e.0))?;

        let headers = build_headers(true, Some(csrf_token), Some("application/octet-stream"))?;
        let init = build_request_init("POST", &headers);
        init.set_body(blob.as_ref());

        let resp = perform_fetch(&path, &init, Some(UPLOAD_TIMEOUT_MS)).await?;
        parse_upload_with_raw(resp)
    }

    /// Uploads a custom secretary avatar `Blob` / `File` directly to
    /// `POST /api/avatar/upload/{day|night|profile}` with `Content-Type: application/octet-stream`
    /// and `X-Briefing-CSRF`.
    pub async fn upload_avatar_blob_same_origin(
        &self,
        variant: AvatarUploadVariant,
        blob: &web_sys::Blob,
        csrf_token: &str,
    ) -> Result<AvatarSettingsResponse, ApiError> {
        let (parsed, _raw) = self
            .upload_avatar_blob_same_origin_with_raw(variant, blob, csrf_token)
            .await?;
        Ok(parsed)
    }

    /// Uploads a custom secretary avatar `Blob` / `File` and returns both the parsed
    /// [`AvatarSettingsResponse`] and the original validated JSON body without re-serializing.
    pub async fn upload_avatar_blob_same_origin_with_raw(
        &self,
        variant: AvatarUploadVariant,
        blob: &web_sys::Blob,
        csrf_token: &str,
    ) -> Result<(AvatarSettingsResponse, String), ApiError> {
        if csrf_token.trim().is_empty() {
            return Err(ApiError::InvalidInput(
                "X-Briefing-CSRF token is required for avatar uploads".to_string(),
            ));
        }
        let size = blob.size();
        if size <= 0.0 || size > MAX_AVATAR_UPLOAD_BYTES as f64 {
            return Err(ApiError::InvalidInput(
                "Avatar images must be 5 MB or smaller.".to_string(),
            ));
        }
        let path = format!("/api/avatar/upload/{}", variant.as_str());
        validate_same_origin_api_path(&path).map_err(|e| ApiError::InvalidInput(e.0))?;

        let headers = build_headers(true, Some(csrf_token), Some("application/octet-stream"))?;
        let init = build_request_init("POST", &headers);
        init.set_body(blob.as_ref());

        let resp = perform_fetch(&path, &init, Some(UPLOAD_TIMEOUT_MS)).await?;
        parse_upload_with_raw(resp)
    }
}

fn parse_upload_with_raw<R: serde::de::DeserializeOwned>(
    resp: HttpResponse,
) -> Result<(R, String), ApiError> {
    if (200..300).contains(&resp.status) {
        let parsed = serde_json::from_str::<R>(&resp.body)
            .map_err(|err| ApiError::Decode(format!("Invalid JSON response: {err}")))?;
        return Ok((parsed, resp.body));
    }
    let _: R = parse_json_response(resp)?;
    unreachable!("non-2xx parse_json_response always returns Err")
}

fn build_headers(
    accept_json: bool,
    csrf: Option<&str>,
    content_type: Option<&str>,
) -> Result<web_sys::Headers, ApiError> {
    let headers = web_sys::Headers::new()
        .map_err(|e| ApiError::Network(format!("Headers::new failed: {e:?}")))?;
    if accept_json {
        headers
            .set("Accept", "application/json")
            .map_err(|e| ApiError::Network(format!("Headers::set(Accept) failed: {e:?}")))?;
    }
    if let Some(token) = csrf.filter(|s| !s.trim().is_empty()) {
        headers.set("X-Briefing-CSRF", token).map_err(|e| {
            ApiError::Network(format!("Headers::set(X-Briefing-CSRF) failed: {e:?}"))
        })?;
    }
    if let Some(ct) = content_type {
        headers
            .set("Content-Type", ct)
            .map_err(|e| ApiError::Network(format!("Headers::set(Content-Type) failed: {e:?}")))?;
    }
    Ok(headers)
}

fn build_request_init(method: &str, headers: &web_sys::Headers) -> web_sys::RequestInit {
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    init.set_mode(web_sys::RequestMode::SameOrigin);
    init.set_credentials(web_sys::RequestCredentials::Include);
    let cache_mode = if method.eq_ignore_ascii_case("GET") {
        web_sys::RequestCache::NoCache
    } else {
        web_sys::RequestCache::NoStore
    };
    init.set_cache(cache_mode);
    init.set_headers(headers);
    init
}

fn parse_retry_after_header(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return Some(seconds);
    }
    let parsed_ms = js_sys::Date::parse(trimmed);
    if !parsed_ms.is_finite() {
        return None;
    }
    let diff_secs = ((parsed_ms - js_sys::Date::now()) / 1000.0).ceil();
    if diff_secs <= 0.0 {
        Some(0)
    } else {
        Some(diff_secs as u64)
    }
}

struct FetchTimeoutGuard {
    window: web_sys::Window,
    timeout_id: Option<i32>,
    _closure: Option<Closure<dyn FnMut()>>,
}

impl Drop for FetchTimeoutGuard {
    fn drop(&mut self) {
        if let Some(id) = self.timeout_id.take() {
            self.window.clear_timeout_with_handle(id);
        }
    }
}

async fn perform_fetch(
    path: &str,
    init: &web_sys::RequestInit,
    timeout_ms: Option<i32>,
) -> Result<HttpResponse, ApiError> {
    let window = web_sys::window()
        .ok_or_else(|| ApiError::Network("No browser Window available".to_string()))?;

    let timed_out = Rc::new(Cell::new(false));
    let timeout_secs = timeout_ms.unwrap_or(0) / 1000;
    let _timeout_guard = if let Some(ms) = timeout_ms
        && let Ok(controller) = web_sys::AbortController::new()
    {
        init.set_signal(Some(&controller.signal()));
        let timed_out_cb = Rc::clone(&timed_out);
        let controller_cb = controller;
        let closure = Closure::once(move || {
            timed_out_cb.set(true);
            controller_cb.abort();
        });
        let timeout_id = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                closure.as_ref().unchecked_ref(),
                ms,
            )
            .ok();
        Some(FetchTimeoutGuard {
            window: window.clone(),
            timeout_id,
            _closure: Some(closure),
        })
    } else {
        None
    };

    let promise = window.fetch_with_str_and_init(path, init);
    let resp: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(|e| {
            if timed_out.get() {
                ApiError::Network(format!("fetch({path}) timed out after {timeout_secs}s"))
            } else {
                ApiError::Network(format!("fetch({path}) failed: {e:?}"))
            }
        })?
        .dyn_into()
        .map_err(|_| ApiError::Network("Unexpected non-Response value from fetch".to_string()))?;

    let status = resp.status();
    let content_type = resp.headers().get("content-type").ok().flatten();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .ok()
        .flatten()
        .and_then(|v| parse_retry_after_header(&v));

    let text_promise = resp
        .text()
        .map_err(|e| ApiError::Network(format!("response.text() failed: {e:?}")))?;
    let body = JsFuture::from(text_promise)
        .await
        .map_err(|e| {
            if timed_out.get() {
                ApiError::Network(format!(
                    "reading response body for {path} timed out after {timeout_secs}s"
                ))
            } else {
                ApiError::Network(format!("reading response body failed: {e:?}"))
            }
        })?
        .as_string()
        .unwrap_or_default();

    // Enforce strict JSON content-type header presence on 2xx browser responses so an HTML login
    // redirect, `application/jsonp`, or reverse-proxy page without Content-Type can never be
    // accepted as API JSON.
    if (200..300).contains(&status) {
        let ct = content_type.as_deref().unwrap_or("");
        if !is_json_content_type(ct) {
            return Err(ApiError::Decode(format!(
                "Expected application/json response, got '{ct}'"
            )));
        }
    }

    Ok(HttpResponse {
        status,
        content_type,
        retry_after,
        body,
    })
}

impl HttpTransport for BrowserTransport {
    async fn execute(&self, request: HttpRequest) -> Result<HttpResponse, ApiError> {
        validate_same_origin_api_path(&request.path).map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_browser_csrf(request.method, request.csrf.as_deref())?;
        let content_type = match &request.body {
            HttpBody::Empty => None,
            HttpBody::Json(_) => Some("application/json"),
            HttpBody::OctetStream(_) => Some("application/octet-stream"),
        };
        let headers = build_headers(request.accept_json, request.csrf.as_deref(), content_type)?;
        let init = build_request_init(request.method.as_str(), &headers);

        match &request.body {
            HttpBody::Empty => {}
            HttpBody::Json(json) => {
                init.set_body(&JsValue::from_str(json));
            }
            HttpBody::OctetStream(bytes) => {
                let array = js_sys::Uint8Array::from(bytes.as_slice());
                init.set_body(array.as_ref());
            }
        }

        let timeout_ms = match &request.body {
            HttpBody::OctetStream(_) => Some(UPLOAD_TIMEOUT_MS),
            _ => Some(FETCH_TIMEOUT_MS),
        };
        perform_fetch(&request.path, &init, timeout_ms).await
    }
}
