//! Browser (`wasm32-unknown-unknown`) HTTP & JS interop bridge for GoodMorning:
//! - Same-origin `fetch` enforcing `RequestMode::SameOrigin`, `RequestCredentials::Include`,
//!   `RequestCache::NoStore`, and `X-Briefing-CSRF` header, driven purely via
//!   `js_sys::futures::spawn_local` + `AppHandle::update_if` (NO JSPI, preserving Safari,
//!   Firefox, and older Chromium compatibility).
//! - Binary attachment upload matching GoodMorning's real contract (`assets/web/chat.js` +
//!   `briefing_server.py` / `briefing_gateway.py`):
//!   `POST /api/chat-uploads/<32-hex-id>?name=<urlencoded-filename>` with
//!   `Content-Type: application/octet-stream` and raw `Blob` body.
//! - Same-origin raw byte fetch for APNG assets so `ImageCache::load_scaled_with_limits`
//!   decodes 54-frame APNGs through Rust's `png` + `animated` decoder across all browsers.

#![cfg(target_arch = "wasm32")]

use js_sys::futures::JsFuture;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// Rejects cross-origin, protocol-relative, or header-injecting API paths.
fn validate_same_origin_api_path(path: &str) -> Result<&str, String> {
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains("://")
        || path.contains('\r')
        || path.contains('\n')
    {
        return Err(format!("Refused non-same-origin API path: {path}"));
    }
    Ok(path)
}

/// Validates a relative or root-relative same-origin static asset path.
fn validate_same_origin_asset_path(path: &str) -> Result<&str, String> {
    if path.is_empty()
        || path.starts_with("//")
        || path.contains("://")
        || path.contains("..")
        || path.contains('\r')
        || path.contains('\n')
    {
        return Err(format!("Refused invalid asset path: {path}"));
    }
    Ok(path)
}

/// Validates GoodMorning's 32-lowercase-hex attachment upload identifier (`UPLOAD_ROUTE`).
fn validate_upload_id(upload_id: &str) -> Result<&str, String> {
    if upload_id.len() != 32
        || !upload_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("upload_id must be 32 lowercase hex characters".to_string());
    }
    Ok(upload_id)
}

fn ensure_json_response(resp: &web_sys::Response, body: &str) -> Result<(), String> {
    let content_type = resp
        .headers()
        .get("content-type")
        .ok()
        .flatten()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !content_type.contains("application/json") {
        return Err(format!(
            "Expected application/json response, got '{content_type}'"
        ));
    }
    js_sys::JSON::parse(body)
        .map(|_| ())
        .map_err(|_| "Response body was not valid JSON".to_string())
}

/// Fetches raw bytes of a same-origin static asset (used to feed 54-frame APNG bytes into
/// Rust's `png` + `animated` decoder instead of browser `ImageDecoder`).
pub async fn fetch_bytes_same_origin(path: &str) -> Result<Vec<u8>, String> {
    let path = validate_same_origin_asset_path(path)?;
    let window = web_sys::window().ok_or_else(|| "No browser Window available".to_string())?;
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    init.set_mode(web_sys::RequestMode::SameOrigin);
    init.set_credentials(web_sys::RequestCredentials::Include);

    let promise = window.fetch_with_str_and_init(path, &init);
    let resp: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(|e| format!("fetch({path}) failed: {e:?}"))?
        .dyn_into()
        .map_err(|_| "Unexpected non-Response value from fetch".to_string())?;
    if !resp.ok() {
        return Err(format!("HTTP {} fetching {path}", resp.status()));
    }
    let buf_promise = resp
        .array_buffer()
        .map_err(|e| format!("response.arrayBuffer() failed: {e:?}"))?;
    let array_buf = JsFuture::from(buf_promise)
        .await
        .map_err(|e| format!("reading arrayBuffer failed: {e:?}"))?;
    let bytes = js_sys::Uint8Array::new(&array_buf).to_vec();
    Ok(bytes)
}

/// Reads a CSRF token from `<meta name="briefing-csrf" content="...">` or `window.__GM_CSRF__`.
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

/// Resolves the active session CSRF token from the page or `GET /api/ui/bootstrap`.
pub async fn resolve_csrf_token() -> Option<String> {
    if let Some(token) = read_page_csrf_token() {
        return Some(token);
    }
    let body = fetch_same_origin_json("/api/ui/bootstrap", "GET", None, None)
        .await
        .ok()?;
    let parsed = js_sys::JSON::parse(&body).ok()?;
    let val = js_sys::Reflect::get(&parsed, &JsValue::from_str("csrf")).ok()?;
    val.as_string().filter(|s| !s.trim().is_empty())
}

/// Same-origin JSON fetch carrying session cookies (`RequestMode::SameOrigin`,
/// `RequestCredentials::Include`, `RequestCache::NoStore`) and `X-Briefing-CSRF`.
/// Validates both HTTP 2xx status and `application/json` content + JSON syntax so an HTML
/// login redirect can never be mistaken for an authenticated API response.
pub async fn fetch_same_origin_json(
    path: &str,
    method: &str,
    csrf_token: Option<&str>,
    json_body: Option<&str>,
) -> Result<String, String> {
    let path = validate_same_origin_api_path(path)?;
    let window = web_sys::window().ok_or_else(|| "No browser Window available".to_string())?;
    let headers = web_sys::Headers::new().map_err(|e| format!("Headers::new failed: {e:?}"))?;
    headers
        .set("Accept", "application/json")
        .map_err(|e| format!("set Accept failed: {e:?}"))?;
    if let Some(csrf) = csrf_token.filter(|s| !s.is_empty()) {
        headers
            .set("X-Briefing-CSRF", csrf)
            .map_err(|e| format!("set X-Briefing-CSRF failed: {e:?}"))?;
    }
    if json_body.is_some() {
        headers
            .set("Content-Type", "application/json")
            .map_err(|e| format!("set Content-Type failed: {e:?}"))?;
    }

    let init = web_sys::RequestInit::new();
    init.set_method(method);
    init.set_mode(web_sys::RequestMode::SameOrigin);
    init.set_credentials(web_sys::RequestCredentials::Include);
    init.set_cache(web_sys::RequestCache::NoStore);
    init.set_headers(&headers);
    if let Some(body) = json_body {
        init.set_body(&JsValue::from_str(body));
    }

    let promise = window.fetch_with_str_and_init(path, &init);
    let resp: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(|e| format!("fetch({path}) failed: {e:?}"))?
        .dyn_into()
        .map_err(|_| "Unexpected non-Response value from fetch".to_string())?;

    let status = resp.status();
    let text_promise = resp
        .text()
        .map_err(|e| format!("response.text() failed: {e:?}"))?;
    let body = JsFuture::from(text_promise)
        .await
        .map_err(|e| format!("reading body failed: {e:?}"))?
        .as_string()
        .unwrap_or_default();

    if !resp.ok() {
        return Err(format!("HTTP {status}: {body}"));
    }
    ensure_json_response(&resp, &body)?;
    Ok(body)
}

/// Same-origin raw binary upload matching GoodMorning's real attachment upload contract:
/// `POST /api/chat-uploads/<32-hex-id>?name=<urlencoded-filename>` with
/// `Content-Type: application/octet-stream`, `X-Briefing-CSRF`, `RequestMode::SameOrigin`,
/// and `RequestCredentials::Include`.
pub async fn upload_chat_attachment_same_origin(
    upload_id: &str,
    filename: &str,
    blob: &web_sys::Blob,
    csrf_token: &str,
) -> Result<String, String> {
    let upload_id = validate_upload_id(upload_id)?;
    if filename.trim().is_empty() {
        return Err("filename must not be empty".to_string());
    }
    if csrf_token.trim().is_empty() {
        return Err("X-Briefing-CSRF token is required for uploads".to_string());
    }
    let encoded_name: String = js_sys::encode_uri_component(filename).into();
    let path = format!("/api/chat-uploads/{upload_id}?name={encoded_name}");
    validate_same_origin_api_path(&path)?;

    let window = web_sys::window().ok_or_else(|| "No browser Window available".to_string())?;
    let headers = web_sys::Headers::new().map_err(|e| format!("Headers::new failed: {e:?}"))?;
    headers
        .set("Accept", "application/json")
        .map_err(|e| format!("set Accept failed: {e:?}"))?;
    headers
        .set("Content-Type", "application/octet-stream")
        .map_err(|e| format!("set Content-Type failed: {e:?}"))?;
    headers
        .set("X-Briefing-CSRF", csrf_token)
        .map_err(|e| format!("set X-Briefing-CSRF failed: {e:?}"))?;

    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    init.set_mode(web_sys::RequestMode::SameOrigin);
    init.set_credentials(web_sys::RequestCredentials::Include);
    init.set_cache(web_sys::RequestCache::NoStore);
    init.set_headers(&headers);
    init.set_body(blob.as_ref());

    let promise = window.fetch_with_str_and_init(&path, &init);
    let resp: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(|e| format!("upload fetch({path}) failed: {e:?}"))?
        .dyn_into()
        .map_err(|_| "Unexpected non-Response value from upload fetch".to_string())?;

    let status = resp.status();
    let text_promise = resp
        .text()
        .map_err(|e| format!("upload response.text() failed: {e:?}"))?;
    let body = JsFuture::from(text_promise)
        .await
        .map_err(|e| format!("reading upload body failed: {e:?}"))?
        .as_string()
        .unwrap_or_default();

    if !resp.ok() {
        return Err(format!("HTTP {status}: {body}"));
    }
    ensure_json_response(&resp, &body)?;
    Ok(body)
}

/// Exported JS bridge entrypoint for same-origin CSRF-protected JSON `POST` requests
/// (returning a standard JS `Promise` via `future_to_promise`, no JSPI).
#[wasm_bindgen]
pub fn gm_bridge_post_json(
    path: String,
    csrf_token: Option<String>,
    json_body: String,
) -> js_sys::Promise {
    js_sys::futures::future_to_promise(async move {
        fetch_same_origin_json(&path, "POST", csrf_token.as_deref(), Some(&json_body))
            .await
            .map(|body| JsValue::from_str(&body))
            .map_err(|e| JsValue::from_str(&e))
    })
}

/// Exported JS bridge entrypoint allowing the host page's `paste` or `<input type="file">`
/// handler to upload a browser `File`/`Blob` directly to GoodMorning's binary upload API
/// (`POST /api/chat-uploads/<32-hex-id>?name=<urlencoded-filename>`, `application/octet-stream`).
#[wasm_bindgen]
pub fn gm_bridge_upload_file(
    upload_id: String,
    filename: String,
    csrf_token: String,
    blob: web_sys::Blob,
) -> js_sys::Promise {
    js_sys::futures::future_to_promise(async move {
        upload_chat_attachment_same_origin(&upload_id, &filename, &blob, &csrf_token)
            .await
            .map(|body| JsValue::from_str(&body))
            .map_err(|e| JsValue::from_str(&e))
    })
}

/// Exported JS bridge helper that inspects a browser `File` from clipboard paste or file picker
/// and returns a valid RFC 8259 JSON summary (`name`, `mime`, `size`) via `JSON.stringify`
/// without copying file bytes.
#[wasm_bindgen]
pub fn gm_bridge_describe_file(file: &web_sys::File) -> String {
    let obj = js_sys::Object::new();
    let _ = js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("name"),
        &JsValue::from_str(&file.name()),
    );
    let _ = js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("mime"),
        &JsValue::from_str(&file.type_()),
    );
    let _ = js_sys::Reflect::set(
        &obj,
        &JsValue::from_str("size"),
        &JsValue::from_f64(file.size()),
    );
    js_sys::JSON::stringify(&obj)
        .ok()
        .and_then(|s| s.as_string())
        .unwrap_or_else(|| "{}".to_string())
}
