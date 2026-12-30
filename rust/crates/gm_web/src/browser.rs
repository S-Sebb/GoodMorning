//! Browser-only DOM, storage, prefetched bootstrap, ETag fetch, APNG raw-byte fetch,
//! Service Worker, and PushManager interop helpers for `gm_web` (`wasm32-unknown-unknown`,
//! zero JSPI).

#![cfg(target_arch = "wasm32")]

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gm_core::appearance::{APPEARANCE_COOKIE_NAME, Appearance, EditionKind, Locale};
use gm_core::bootstrap::BootstrapResponse;
use gm_core::briefing::OfflineSnapshotResponse;
use gm_core::client::{ApiError, HttpResponse, is_json_content_type, parse_json_response};
use gm_core::format::{TemperatureUnit, validate_same_origin_api_path};
use gm_core::schedule::ScheduleMode;
use gm_core::secondary::AvatarUploadVariant;
use js_sys::futures::JsFuture;
use serde::{Deserialize, Serialize};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

const TEMP_UNIT_STORAGE_KEY: &str = "goodmorning:temp_unit";
const WORKSPACE_STORAGE_PREFIX: &str = "goodmorning:workspace:v1:";
const BROWSER_FETCH_TIMEOUT_MS: i32 = 30_000;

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

fn attach_fetch_timeout(
    window: &web_sys::Window,
    init: &web_sys::RequestInit,
    timeout_ms: i32,
) -> (Rc<Cell<bool>>, Option<FetchTimeoutGuard>) {
    let timed_out = Rc::new(Cell::new(false));
    let guard = if let Ok(controller) = web_sys::AbortController::new() {
        init.set_signal(Some(&controller.signal()));
        let timed_out_cb = Rc::clone(&timed_out);
        let closure = Closure::once(move || {
            timed_out_cb.set(true);
            controller.abort();
        });
        let timeout_id = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                closure.as_ref().unchecked_ref(),
                timeout_ms,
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
    (timed_out, guard)
}

/// Persisted per-tab workspace state stored in `sessionStorage` and flushed on `pagehide`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TabWorkspaceState {
    #[serde(default)]
    pub active_chat_id: Option<String>,
    #[serde(default)]
    pub composer_draft: String,
    #[serde(default)]
    pub schedule_mode: Option<ScheduleMode>,
    #[serde(default)]
    pub schedule_offset: i32,
    #[serde(default)]
    pub chat_away_since_secs: Option<f64>,
}

/// Reads the persisted temperature unit (`°C` / `°F`) from `window.localStorage`.
pub fn read_temp_unit() -> TemperatureUnit {
    let Some(window) = web_sys::window() else {
        return TemperatureUnit::Celsius;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return TemperatureUnit::Celsius;
    };
    match storage
        .get_item(TEMP_UNIT_STORAGE_KEY)
        .ok()
        .flatten()
        .as_deref()
    {
        Some("F" | "f" | "fahrenheit") => TemperatureUnit::Fahrenheit,
        _ => TemperatureUnit::Celsius,
    }
}

/// Persists the temperature unit (`°C` / `°F`) to `window.localStorage`.
pub fn write_temp_unit(unit: TemperatureUnit) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return;
    };
    let val = match unit {
        TemperatureUnit::Celsius => "C",
        TemperatureUnit::Fahrenheit => "F",
    };
    let _ = storage.set_item(TEMP_UNIT_STORAGE_KEY, val);
}

fn workspace_storage_key(scope: &str) -> String {
    let suffix = if scope.trim().is_empty() {
        "default"
    } else {
        scope.trim()
    };
    format!("{WORKSPACE_STORAGE_PREFIX}{suffix}")
}

/// Restores tab workspace state from `window.sessionStorage`.
pub fn load_workspace_state(scope: &str) -> Option<TabWorkspaceState> {
    let window = web_sys::window()?;
    let storage = window.session_storage().ok().flatten()?;
    let raw = storage
        .get_item(&workspace_storage_key(scope))
        .ok()
        .flatten()?;
    serde_json::from_str(&raw).ok()
}

/// Saves tab workspace state synchronously into `window.sessionStorage` (safe in `pagehide`).
pub fn save_workspace_state(scope: &str, workspace: &TabWorkspaceState) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(Some(storage)) = window.session_storage() else {
        return;
    };
    if let Ok(encoded) = serde_json::to_string(workspace) {
        let _ = storage.set_item(&workspace_storage_key(scope), &encoded);
    }
}

/// Reads the initial appearance from `<meta name="gm-appearance" content="...">` (stamped by
/// GoodMorning's server from saved color schemes) or the `GoodMorningAppearance` cookie so
/// frame 1 paints with the active theme immediately without fetching inactive scenery.
pub fn read_initial_appearance() -> Option<Appearance> {
    let doc = web_sys::window()?.document()?;
    if let Ok(Some(meta)) = doc.query_selector(r#"meta[name="gm-appearance"]"#)
        && let Some(content) = meta.get_attribute("content")
        && let Ok(parsed) = Appearance::from_cookie(content.trim())
    {
        return Some(parsed);
    }
    let html_doc: web_sys::HtmlDocument = doc.dyn_into().ok()?;
    let cookies = html_doc.cookie().ok()?;
    for pair in cookies.split(';') {
        let trimmed = pair.trim();
        if let Some(value) = trimmed.strip_prefix(&format!("{APPEARANCE_COOKIE_NAME}="))
            && let Ok(parsed) = Appearance::from_cookie(value.trim())
        {
            return Some(parsed);
        }
    }
    None
}

/// Reads the initial locale from `<html lang="...">` so offline or zh-CN pages start localized
/// immediately before bootstrap completes.
pub fn read_initial_locale() -> Locale {
    let Some(lang) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
        .and_then(|el| el.get_attribute("lang"))
    else {
        return Locale::En;
    };
    let trimmed = lang.trim();
    if trimmed.eq_ignore_ascii_case("zh-cn") || trimmed.eq_ignore_ascii_case("zh") {
        Locale::ZhCn
    } else {
        Locale::En
    }
}

/// Reads `<meta name="gm-default-route" content="...">` stamped by GoodMorning's server when `/`
/// maps to a hostname-specific default route (`/gm`, `/gn`, or `/chat`).
pub fn read_default_route_hint() -> Option<String> {
    let doc = web_sys::window()?.document()?;
    let meta = doc
        .query_selector(r#"meta[name="gm-default-route"]"#)
        .ok()??;
    let content = meta.get_attribute("content")?;
    let trimmed = content.trim();
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Reads `<meta name="gm-asset-urls" content="...">` stamped by GoodMorning's server, returning a
/// sanitized map of relative static asset paths to content-hashed immutable same-origin URLs.
pub fn read_asset_url_map() -> HashMap<String, String> {
    let Some(content) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| {
            d.query_selector(r#"meta[name="gm-asset-urls"]"#)
                .ok()
                .flatten()
        })
        .and_then(|el| el.get_attribute("content"))
    else {
        return HashMap::new();
    };
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return HashMap::new();
    }
    let Ok(parsed) = serde_json::from_str::<HashMap<String, String>>(trimmed) else {
        return HashMap::new();
    };
    parsed
        .into_iter()
        .filter_map(|(k, v)| {
            let key = k.trim_start_matches('/').to_string();
            let val = v.trim().to_string();
            if !key.is_empty() && gm_ui::assets::is_safe_same_origin_asset_url(&val) {
                Some((key, val))
            } else {
                None
            }
        })
        .collect()
}

/// Reads `window.location.pathname` and `window.location.search`.
pub fn current_pathname_and_search() -> (String, String) {
    let Some(window) = web_sys::window() else {
        return ("/gm".to_string(), String::new());
    };
    let loc = window.location();
    let pathname = loc.pathname().unwrap_or_else(|_| "/gm".to_string());
    let search = loc.search().unwrap_or_default();
    (pathname, search)
}

/// Returns whether the browser tab is currently hidden (`document.hidden`).
pub fn is_document_hidden() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.hidden())
}

/// Returns whether the user's browser/OS requests reduced motion
/// (`window.matchMedia("(prefers-reduced-motion: reduce)").matches`).
pub fn prefers_reduced_motion() -> bool {
    web_sys::window()
        .and_then(|w| {
            w.match_media("(prefers-reduced-motion: reduce)")
                .ok()
                .flatten()
        })
        .is_some_and(|mql| mql.matches())
}

/// Registers a one-time `MediaQueryList` `"change"` listener for `(prefers-reduced-motion: reduce)`
/// so per-frame `poll_app` never calls `window.matchMedia(...)` JS interop on every frame.
pub fn install_reduced_motion_listener(on_change: impl Fn(bool) + 'static) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Ok(Some(mql)) = window.match_media("(prefers-reduced-motion: reduce)") else {
        return;
    };
    let mql_for_cb = mql.clone();
    let cb = Closure::<dyn FnMut()>::new(move || {
        on_change(mql_for_cb.matches());
    });
    let _ = mql.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
    cb.forget();
}

/// Updates `document.title`, `<html lang="...">`, and `<html data-edition="...">`.
pub fn sync_document_metadata(title: &str, locale: Locale, is_night: bool) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if doc.title() != title {
        doc.set_title(title);
    }
    if let Some(root) = doc.document_element() {
        let lang = locale.as_str();
        if root.get_attribute("lang").as_deref() != Some(lang) {
            let _ = root.set_attribute("lang", lang);
        }
        let edition = if is_night { "gn" } else { "gm" };
        if root.get_attribute("data-edition").as_deref() != Some(edition) {
            let _ = root.set_attribute("data-edition", edition);
        }
    }
}

/// Schedules a one-shot browser `setTimeout` callback (standard Web API, zero JSPI).
pub fn set_timeout(delay_ms: i32, callback: impl FnOnce() + 'static) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let cb = Closure::once_into_js(callback);
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
        cb.as_ref().unchecked_ref(),
        delay_ms.max(0),
    );
}

/// Cancellable one-shot browser `setTimeout` timer handle. Dropping it cancels the pending timer
/// and frees its closure without leaking.
pub struct TimeoutHandle {
    window: web_sys::Window,
    id: Option<i32>,
    _closure: Closure<dyn FnMut()>,
}

impl Drop for TimeoutHandle {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            self.window.clear_timeout_with_handle(id);
        }
    }
}

/// Schedules a cancellable one-shot `setTimeout` callback.
pub fn set_cancellable_timeout(
    delay_ms: i32,
    callback: impl FnOnce() + 'static,
) -> Option<TimeoutHandle> {
    let window = web_sys::window()?;
    let closure = Closure::once(callback);
    let id = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            closure.as_ref().unchecked_ref(),
            delay_ms.max(0),
        )
        .ok()?;
    Some(TimeoutHandle {
        window,
        id: Some(id),
        _closure: closure,
    })
}

/// Validates a same-origin static asset path and fetches its raw bytes (used for pure-Rust
/// scaled APNG decoding via `ImageCache::load_scaled_with_limits`).
pub async fn fetch_bytes_same_origin(path: &str) -> Result<Vec<u8>, String> {
    if !gm_ui::assets::is_safe_same_origin_asset_url(path) {
        return Err(format!("Refused invalid asset path: {path}"));
    }
    let window = web_sys::window().ok_or_else(|| "No browser Window available".to_string())?;
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    init.set_mode(web_sys::RequestMode::SameOrigin);
    init.set_credentials(web_sys::RequestCredentials::Include);

    let (timed_out, _timeout_guard) = attach_fetch_timeout(&window, &init, BROWSER_FETCH_TIMEOUT_MS);
    let timeout_secs = BROWSER_FETCH_TIMEOUT_MS / 1000;

    let promise = window.fetch_with_str_and_init(path, &init);
    let resp: web_sys::Response = JsFuture::from(promise)
        .await
        .map_err(|e| {
            if timed_out.get() {
                format!("fetch({path}) timed out after {timeout_secs}s")
            } else {
                format!("fetch({path}) failed: {e:?}")
            }
        })?
        .dyn_into()
        .map_err(|_| "Unexpected non-Response from fetch".to_string())?;
    if !resp.ok() {
        return Err(format!("HTTP {} fetching {path}", resp.status()));
    }
    let buf_promise = resp
        .array_buffer()
        .map_err(|e| format!("response.arrayBuffer() failed: {e:?}"))?;
    let array_buf = JsFuture::from(buf_promise).await.map_err(|e| {
        if timed_out.get() {
            format!("reading arrayBuffer for {path} timed out after {timeout_secs}s")
        } else {
            format!("reading arrayBuffer failed: {e:?}")
        }
    })?;
    Ok(js_sys::Uint8Array::new(&array_buf).to_vec())
}

/// Outcome of an ETag-conditional `GET /api/offline/<gm|gn>` request.
pub enum OfflineFetchResult {
    NotModified,
    Fresh {
        etag: Option<String>,
        snapshot: OfflineSnapshotResponse,
    },
}

/// Fetches `GET /api/offline/<gm|gn>` with `If-None-Match` ETag revalidation.
pub async fn fetch_offline_with_etag(
    kind: EditionKind,
    if_none_match: Option<&str>,
) -> Result<OfflineFetchResult, ApiError> {
    let path = format!("/api/offline/{}", kind.as_str());
    validate_same_origin_api_path(&path).map_err(|e| ApiError::InvalidInput(e.0))?;

    let window = web_sys::window()
        .ok_or_else(|| ApiError::Network("No browser Window available".to_string()))?;
    let headers = web_sys::Headers::new()
        .map_err(|e| ApiError::Network(format!("Headers::new failed: {e:?}")))?;
    headers
        .set("Accept", "application/json")
        .map_err(|e| ApiError::Network(format!("Headers::set(Accept) failed: {e:?}")))?;
    if let Some(etag) = if_none_match.filter(|s| !s.trim().is_empty()) {
        let _ = headers.set("If-None-Match", etag);
    }

    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    init.set_mode(web_sys::RequestMode::SameOrigin);
    init.set_credentials(web_sys::RequestCredentials::Include);
    init.set_cache(web_sys::RequestCache::NoStore);
    init.set_headers(&headers);

    let (timed_out, _timeout_guard) = attach_fetch_timeout(&window, &init, BROWSER_FETCH_TIMEOUT_MS);
    let timeout_secs = BROWSER_FETCH_TIMEOUT_MS / 1000;

    let promise = window.fetch_with_str_and_init(&path, &init);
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
        .map_err(|_| ApiError::Network("Unexpected non-Response from fetch".to_string()))?;

    let status = resp.status();
    if status == 304 {
        return Ok(OfflineFetchResult::NotModified);
    }
    let etag = resp.headers().get("etag").ok().flatten();
    let content_type = resp.headers().get("content-type").ok().flatten();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<u64>().ok());
    let text_promise = resp
        .text()
        .map_err(|e| ApiError::Network(format!("response.text() failed: {e:?}")))?;
    let body = JsFuture::from(text_promise)
        .await
        .map_err(|e| {
            if timed_out.get() {
                ApiError::Network(format!(
                    "reading response text for {path} timed out after {timeout_secs}s"
                ))
            } else {
                ApiError::Network(format!("reading response text failed: {e:?}"))
            }
        })?
        .as_string()
        .unwrap_or_default();

    match status {
        200..=299 => {
            let ct = content_type.as_deref().unwrap_or("");
            if !is_json_content_type(ct) {
                return Err(ApiError::Decode(format!(
                    "Expected application/json response, got '{ct}'"
                )));
            }
            let snapshot: OfflineSnapshotResponse = serde_json::from_str(&body)
                .map_err(|e| ApiError::Decode(format!("Invalid offline snapshot JSON: {e}")))?;
            Ok(OfflineFetchResult::Fresh { etag, snapshot })
        }
        401 => Err(ApiError::Unauthorized),
        403 => Err(ApiError::PasswordChangeRequired),
        503 => Err(ApiError::Maintenance {
            retry_after,
            message: (!body.trim().is_empty()).then_some(body),
        }),
        _ => Err(ApiError::HttpStatus {
            status,
            message: body,
        }),
    }
}

/// Calls a named method on `window.__gmWebBridge` if present.
fn call_bridge_method(method: &str, args: &[JsValue]) -> Option<JsValue> {
    let window = web_sys::window()?;
    let bridge = js_sys::Reflect::get(&window, &JsValue::from_str("__gmWebBridge")).ok()?;
    if bridge.is_null() || bridge.is_undefined() {
        return None;
    }
    let func = js_sys::Reflect::get(&bridge, &JsValue::from_str(method)).ok()?;
    let func: js_sys::Function = func.dyn_into().ok()?;
    let js_args = js_sys::Array::new();
    for arg in args {
        js_args.push(arg);
    }
    func.apply(&bridge, &js_args).ok()
}

/// Consumes the parallel `GET /api/ui/bootstrap?page=...` Promise started by `gm_web_bridge.js`
/// while WASM was downloading and instantiating, if available for `expected_page`.
pub async fn take_prefetched_bootstrap(
    expected_page: Option<&str>,
) -> Option<Result<BootstrapResponse, ApiError>> {
    let ret = call_bridge_method(
        "takePrefetchedBootstrap",
        &[expected_page.map_or(JsValue::NULL, JsValue::from_str)],
    )?;
    if ret.is_null() || ret.is_undefined() {
        return None;
    }
    let promise: js_sys::Promise = ret.dyn_into().ok()?;
    let val = match JsFuture::from(promise).await {
        Ok(v) => v,
        Err(e) => return Some(Err(ApiError::Network(format!("prefetch failed: {e:?}")))),
    };
    if let Ok(err) = js_sys::Reflect::get(&val, &JsValue::from_str("error"))
        && let Some(msg) = err.as_string()
    {
        return Some(Err(ApiError::Network(msg)));
    }
    let status = js_sys::Reflect::get(&val, &JsValue::from_str("status"))
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as u16;
    if status == 0 {
        return None;
    }
    let content_type = js_sys::Reflect::get(&val, &JsValue::from_str("contentType"))
        .ok()
        .and_then(|v| v.as_string())
        .filter(|s| !s.is_empty());
    let retry_after = js_sys::Reflect::get(&val, &JsValue::from_str("retryAfter"))
        .ok()
        .and_then(|v| v.as_string())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let body = js_sys::Reflect::get(&val, &JsValue::from_str("body"))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    if (200..300).contains(&status) {
        let ct = content_type.as_deref().unwrap_or("");
        if !is_json_content_type(ct) {
            return Some(Err(ApiError::Decode(format!(
                "Expected application/json response, got '{ct}'"
            ))));
        }
    }
    Some(parse_json_response(HttpResponse {
        status,
        content_type,
        retry_after,
        body,
    }))
}

/// Checks whether THIS browser currently holds an active Service Worker `PushSubscription`.
pub async fn is_push_subscribed() -> bool {
    let Some(ret) = call_bridge_method("isPushSubscribed", &[]) else {
        return false;
    };
    let Ok(promise) = ret.dyn_into::<js_sys::Promise>() else {
        return false;
    };
    JsFuture::from(promise)
        .await
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// Computes the 16-hex SHA-256 device id for THIS browser's active `PushSubscription`, if any.
pub async fn current_push_device_id() -> Option<String> {
    let ret = call_bridge_method("currentPushDeviceId", &[])?;
    let promise = ret.dyn_into::<js_sys::Promise>().ok()?;
    JsFuture::from(promise)
        .await
        .ok()
        .and_then(|v| v.as_string())
        .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Extracts `GoodMorningLink/<16-hex>` from `navigator.userAgent` when running inside the linked
/// GoodMorning app WebView.
pub fn read_user_agent_link_id() -> Option<String> {
    let ua = web_sys::window()?.navigator().user_agent().ok()?;
    let marker = "GoodMorningLink/";
    let idx = ua.find(marker)?;
    let rest = &ua[idx + marker.len()..];
    if rest.len() < 16 {
        return None;
    }
    let candidate = &rest[..16];
    if candidate
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        Some(candidate.to_string())
    } else {
        None
    }
}

/// Opens the hidden avatar image picker (`image/png,image/jpeg,image/webp`) for `variant`.
pub fn trigger_avatar_picker(variant: AvatarUploadVariant) {
    let _ = call_bridge_method(
        "triggerAvatarPicker",
        &[JsValue::from_str(variant.as_str())],
    );
}

/// Removes any `?link=` query parameter from `window.location` via `history.replaceState` after
/// capturing it into Settings → Phones (matching `assets/web/app.js`).
pub fn strip_link_query_param() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let loc = window.location();
    let pathname = loc.pathname().unwrap_or_else(|_| "/".to_string());
    let search = loc.search().unwrap_or_default();
    let hash = loc.hash().unwrap_or_default();
    let raw_query = search.strip_prefix('?').unwrap_or(&search);
    if raw_query.is_empty() {
        return;
    }
    let mut removed = false;
    let kept: Vec<&str> = raw_query
        .split('&')
        .filter(|pair| {
            let key = pair.split('=').next().unwrap_or("");
            if key == "link" {
                removed = true;
                false
            } else {
                !pair.is_empty()
            }
        })
        .collect();
    if !removed {
        return;
    }
    let next = if kept.is_empty() {
        format!("{pathname}{hash}")
    } else {
        format!("{pathname}?{}{hash}", kept.join("&"))
    };
    if let Ok(history) = js_sys::Reflect::get(&window, &JsValue::from_str("history"))
        && let Ok(replace_fn) = js_sys::Reflect::get(&history, &JsValue::from_str("replaceState"))
        && let Ok(func) = replace_fn.dyn_into::<js_sys::Function>()
    {
        let _ = func.call3(
            &history,
            &JsValue::NULL,
            &JsValue::from_str(""),
            &JsValue::from_str(&next),
        );
    }
}

/// Opens the hidden `<input id="gm-file-input" type="file">` picker in the host shell.
pub fn trigger_file_picker() {
    if call_bridge_method("triggerFilePicker", &[]).is_some() {
        return;
    }
    if let Some(doc) = web_sys::window().and_then(|w| w.document())
        && let Some(el) = doc.get_element_by_id("gm-file-input")
        && let Ok(input) = el.dyn_into::<web_sys::HtmlInputElement>()
    {
        input.click();
    }
}

/// Asks the active Service Worker (`sw.js`) to refresh cached `/offline/gm` and `/offline/gn`.
pub fn notify_service_worker_refresh_offline() {
    let _ = call_bridge_method("refreshOffline", &[]);
}

/// Invokes the JS PushManager / VAPID toggle hook (`window.__gmWebBridge.togglePush`).
pub async fn toggle_push_notifications(
    enable: bool,
    public_key: Option<&str>,
    csrf: &str,
) -> Result<bool, String> {
    let Some(ret) = call_bridge_method(
        "togglePush",
        &[
            JsValue::from_bool(enable),
            public_key.map_or(JsValue::NULL, JsValue::from_str),
            JsValue::from_str(csrf),
        ],
    ) else {
        return Err("Push notifications are not available in this browser.".to_string());
    };
    let promise: js_sys::Promise = ret
        .dyn_into()
        .map_err(|_| "Unexpected push bridge return value".to_string())?;
    let val = JsFuture::from(promise).await.map_err(|e| {
        e.as_string()
            .or_else(|| {
                js_sys::Reflect::get(&e, &JsValue::from_str("message"))
                    .ok()
                    .and_then(|m| m.as_string())
            })
            .unwrap_or_else(|| "Push notification update failed.".to_string())
    })?;
    Ok(val.as_bool().unwrap_or(enable))
}

/// Runs CSRF-authenticated `POST /api/auth/logout`, clears local check-ins/push/offline caches,
/// and navigates to `/login` only after server confirmation. Returns `Err(message)` on failure.
pub async fn perform_sign_out(csrf: Option<&str>) -> Result<(), String> {
    let Some(ret) = call_bridge_method("signOut", &[csrf.map_or(JsValue::NULL, JsValue::from_str)])
    else {
        return Err("Sign-out bridge unavailable. Reload and try again.".to_string());
    };
    let promise: js_sys::Promise = ret
        .dyn_into()
        .map_err(|_| "Unexpected sign-out bridge return value".to_string())?;
    JsFuture::from(promise).await.map(|_| ()).map_err(|e| {
        e.as_string()
            .or_else(|| {
                js_sys::Reflect::get(&e, &JsValue::from_str("message"))
                    .ok()
                    .and_then(|m| m.as_string())
            })
            .unwrap_or_else(|| "Sign-out failed. Please try again.".to_string())
    })
}

/// Navigates the top-level browser window to a validated same-origin path (e.g. `/login`, `/password`).
pub fn navigate_same_origin_top(path: &str) {
    if !path.starts_with('/') || path.starts_with("//") {
        return;
    }
    if let Some(window) = web_sys::window() {
        let _ = window.location().assign(path);
    }
}

/// Reloads the current document cleanly (used when `workspace_scope` changes across accounts).
pub fn reload_page() {
    if let Some(window) = web_sys::window() {
        let _ = window.location().reload();
    }
}

/// Records a boot/load milestone timestamp on `window.__gmWebMetrics` for telemetry and E2E checks.
pub fn record_metric_mark(name: &str) {
    let _ = call_bridge_method("mark", &[JsValue::from_str(name)]);
}
