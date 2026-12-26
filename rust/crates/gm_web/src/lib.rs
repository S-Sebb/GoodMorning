//! GoodMorning Live Web WASM Host (`gm_web`, Issue #504 Phase 4A).
//!
//! Thin `cdylib` mounting [`gm_app::GoodMorningAppState`] in a real web browser via `rune::App`
//! (`CpuFirst::Auto`, supporting `?cpu=1` -> `window.RUNE_CPU_FIRST = 'only'`) with:
//! - **ZERO `jspi`** (`js_sys::futures::spawn_local` + `AppHandle::update_if` only, preserving
//!   Safari, Firefox, and older Chromium compatibility),
//! - **ZERO `wgsl-compiler`** and **ZERO embedded binary assets**,
//! - Lazy WOFF2 font loading (`font_url` / `font_url_later` / `font_url_for` for CJK),
//! - Lazy per-asset image loading and pure-Rust scaled APNG decoding for the active desk variant,
//! - Complete live `AppCommand` execution against GoodMorning's Python server JSON APIs.

pub mod routing;

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod host;

#[cfg(target_arch = "wasm32")]
mod wasm_entry {
    use gm_app::{GoodMorningAppState, app_view};
    use gm_core::appearance::{Appearance, Locale};
    use gm_ui::assets;
    use rune::{App, AppSpec, CpuFirst};
    use wasm_bindgen::prelude::*;

    use crate::browser;
    use crate::host;
    use crate::routing::parse_web_location;

    /// Browser WASM entrypoint invoked automatically when `gm_web.js` initializes.
    #[wasm_bindgen(start)]
    pub fn start() {
        browser::record_metric_mark("wasm_start");
        let (pathname, search) = browser::current_pathname_and_search();
        let initial_loc = parse_web_location(&pathname, &search);
        let initial_route = initial_loc.route;
        let initial_appearance = browser::read_initial_appearance().unwrap_or_default();
        let initial_temp_unit = browser::read_temp_unit();

        let mut spec = AppSpec::new(
            "GoodMorning",
            (1280.0, 820.0),
            GoodMorningAppState::default,
            app_view,
        );
        assets::apply_spec_fonts(&mut spec);
        spec.setup = Some(host::init_web_assets);
        spec.poll = Some(host::poll_app);

        let app = App::new(spec);
        let handle = app.handle();
        host::configure_host(handle, initial_loc.clone());

        let app = app
            .init(move || {
                let mut state =
                    GoodMorningAppState::new(initial_route, initial_appearance, Locale::En);
                state.set_temperature_unit(initial_temp_unit, false);
                if let Some(mode) = initial_loc.schedule_mode {
                    state.schedule.mode = mode;
                }
                if let Some(chat_id) = initial_loc.chat_id {
                    state.chat.select_chat(chat_id);
                }
                if let Some(week) = initial_loc.letter_week {
                    state.letters.selected_week = Some(week);
                }
                state
            })
            .cpu_first(CpuFirst::Auto)
            .on_ready(|_| host::on_app_ready())
            .on_url_change(host::on_browser_url_change)
            .on_visibility(host::on_visibility_change)
            .on_quit(host::on_app_quit);

        let app = assets::configure_app_fonts(app, "/");
        let _ = Appearance::default();
        app.run();
    }

    /// Browser JS bridge: stages and uploads a picked, pasted, or dropped `File` to
    /// `POST /api/chat-uploads/<32-hex>?name=<urlencoded>` (`application/octet-stream`).
    #[wasm_bindgen]
    pub fn gm_web_upload_file(file: web_sys::File) -> js_sys::Promise {
        js_sys::futures::future_to_promise(async move {
            host::handle_browser_file_upload(file)
                .await
                .map(|json| JsValue::from_str(&json))
                .map_err(|err| JsValue::from_str(&err))
        })
    }

    /// Browser JS bridge: notifies the running Rust app of an external push subscription update.
    #[wasm_bindgen]
    pub fn gm_web_set_push_result(enabled: bool, error: Option<String>) {
        host::apply_external_push_result(enabled, error);
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm_entry::{gm_web_set_push_result, gm_web_upload_file, start};
