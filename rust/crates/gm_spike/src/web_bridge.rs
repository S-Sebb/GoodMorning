//! Browser (`wasm32-unknown-unknown`) HTTP & JS interop bridge for GoodMorning:
//! - Same-origin `fetch` with `credentials: "include"` (session cookies) + `X-Briefing-CSRF`
//!   header, driven purely via `js_sys::futures::spawn_local` + `AppHandle::update_if` (NO JSPI,
//!   so Safari, Firefox, and older Chromium all work cleanly).
//! - Multipart `FormData` file upload helper matching GoodMorning's `/api/chat/upload` contract.
//! - Clipboard image paste & file-picker JS bridge stub callable from host page JavaScript.

#![cfg(target_arch = "wasm32")]

use js_sys::futures::JsFuture;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// Same-origin JSON fetch carrying session cookies (`RequestCredentials::Include`) and the
/// `X-Briefing-CSRF` header required by GoodMorning's mutating API routes.
pub async fn fetch_same_origin(
    url: &str,
    method: &str,
    csrf_token: Option<&str>,
    json_body: Option<&str>,
) -> Result<String, String> {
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
    init.set_credentials(web_sys::RequestCredentials::Include);
    init.set_headers(&headers);
    if let Some(body) = json_body {
        init.set_body(&JsValue::from_str(body));
    }

    let promise = window.fetch_with_str_and_init(url, &init);
    let resp: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(|e| format!("fetch({url}) failed: {e:?}"))?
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
    Ok(body)
}

/// Same-origin `multipart/form-data` upload for a browser `File` or pasted image `Blob`,
/// preserving session cookies (`credentials: "include"`) and `X-Briefing-CSRF`.
pub async fn upload_blob_same_origin(
    url: &str,
    field_name: &str,
    filename: &str,
    blob: &web_sys::Blob,
    csrf_token: &str,
) -> Result<String, String> {
    let window = web_sys::window().ok_or_else(|| "No browser Window available".to_string())?;
    let form = web_sys::FormData::new().map_err(|e| format!("FormData::new failed: {e:?}"))?;
    form.append_with_blob_and_filename(field_name, blob, filename)
        .map_err(|e| format!("FormData::append failed: {e:?}"))?;

    let headers = web_sys::Headers::new().map_err(|e| format!("Headers::new failed: {e:?}"))?;
    headers
        .set("Accept", "application/json")
        .map_err(|e| format!("set Accept failed: {e:?}"))?;
    headers
        .set("X-Briefing-CSRF", csrf_token)
        .map_err(|e| format!("set X-Briefing-CSRF failed: {e:?}"))?;

    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    init.set_credentials(web_sys::RequestCredentials::Include);
    init.set_headers(&headers);
    init.set_body(&form);

    let promise = window.fetch_with_str_and_init(url, &init);
    let resp: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(|e| format!("upload fetch({url}) failed: {e:?}"))?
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
    Ok(body)
}

/// Exported JS bridge entrypoint allowing the host page's `paste` or `<input type="file">`
/// handler to hand a browser `File`/`Blob` directly into Rust for `FormData` upload.
/// Returns a standard JS `Promise` backed by `js_sys::futures::future_to_promise` (no JSPI).
#[wasm_bindgen]
pub fn gm_bridge_upload_file(
    upload_url: String,
    csrf_token: String,
    filename: String,
    blob: web_sys::Blob,
) -> js_sys::Promise {
    js_sys::futures::future_to_promise(async move {
        upload_blob_same_origin(&upload_url, "file", &filename, &blob, &csrf_token)
            .await
            .map(|body| JsValue::from_str(&body))
            .map_err(|e| JsValue::from_str(&e))
    })
}

/// Exported JS bridge helper that inspects a browser `File` from clipboard paste or file picker
/// and returns a lightweight JSON summary (`name`, `type`, `size`) without copying file bytes.
#[wasm_bindgen]
pub fn gm_bridge_describe_file(file: &web_sys::File) -> String {
    let name = file.name().replace('"', "\\\"");
    let mime = file.type_().replace('"', "\\\"");
    let size = file.size() as u64;
    format!(r#"{{"name":"{name}","mime":"{mime}","size":{size}}}"#)
}
