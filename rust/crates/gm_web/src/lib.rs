//! GoodMorning Live Web WASM Host (`gm_web`, Issue #504 Phase 4A).
//!
//! Thin `cdylib` mounting [`gm_app::GoodMorningAppState`] in a real web browser via `rune::App`
//! (`CpuFirst::Auto`, supporting `?cpu=1` -> `window.RUNE_CPU_FIRST = 'only'` and `?webgl2=1` ->
//! `window.RUNE_FORCE_WEBGL2 = true`) with:
//! - **ZERO `jspi`** (`js_sys::futures::spawn_local` + `AppHandle::update_if` only, preserving
//!   Safari, Firefox, and older Chromium compatibility),
//! - **ZERO `wgsl-compiler`** and **ZERO embedded binary assets**,
//! - Lazy WOFF2 font loading (Soft English downloads zero pixel/CJK font bytes),
//! - Lazy per-asset image loading and pure-Rust scaled APNG decoding for the active desk variant,
//! - Complete live `AppCommand` execution against GoodMorning's Python server JSON APIs.

pub mod routing;

/// Compares two [`gm_core::briefing::BriefingJob`] snapshots for any visually relevant change
/// (including `scene`, `section`, `recovery`, `forms`, and `permissions`), ignoring only the
/// ticking `elapsed` counter so unchanged waiting/preview polls skip redundant view rebuilds.
pub fn jobs_visually_equal(
    a: &gm_core::briefing::BriefingJob,
    b: &gm_core::briefing::BriefingJob,
) -> bool {
    let mut lhs = a.clone();
    let mut rhs = b.clone();
    lhs.elapsed = None;
    rhs.elapsed = None;
    lhs == rhs
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod host;

#[cfg(test)]
mod tests {
    use super::jobs_visually_equal;
    use gm_core::briefing::BriefingJob;

    #[test]
    fn jobs_visually_equal_ignores_elapsed_but_detects_scene_section_and_recovery() {
        let base = BriefingJob {
            id: Some("job1".to_string()),
            state: "waiting".to_string(),
            progress: Some(0.5),
            label: Some("Working".to_string()),
            scene: Some("desk".to_string()),
            section: Some("weather".to_string()),
            recovery: None,
            elapsed: Some(12),
            ..BriefingJob::default()
        };

        let mut tick = base.clone();
        tick.elapsed = Some(14);
        assert!(jobs_visually_equal(&base, &tick));

        let mut scene_changed = base.clone();
        scene_changed.scene = Some("coffee".to_string());
        assert!(!jobs_visually_equal(&base, &scene_changed));

        let mut section_changed = base.clone();
        section_changed.section = Some("news".to_string());
        assert!(!jobs_visually_equal(&base, &section_changed));

        let mut recovery_changed = base.clone();
        recovery_changed.recovery = Some("Retry in a moment.".to_string());
        assert!(!jobs_visually_equal(&base, &recovery_changed));
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_entry {
    use gm_app::{GoodMorningAppState, app_view};
    use gm_core::appearance::{Locale, StyleKind};
    use gm_ui::assets;
    use rune::{App, AppSpec, CpuFirst};
    use wasm_bindgen::prelude::*;

    use crate::browser;
    use crate::host;
    use crate::routing::parse_web_location_with_default;

    /// Browser WASM entrypoint invoked automatically when `gm_web.js` initializes.
    #[wasm_bindgen(start)]
    pub fn start() {
        browser::record_metric_mark("wasm_start");
        assets::register_asset_urls(browser::read_asset_url_map());
        let (pathname, search) = browser::current_pathname_and_search();
        let default_route_hint = browser::read_default_route_hint();
        let initial_loc =
            parse_web_location_with_default(&pathname, &search, default_route_hint.as_deref());
        let initial_route = initial_loc.route;
        let initial_appearance = browser::read_initial_appearance().unwrap_or_default();
        let initial_locale = browser::read_initial_locale();
        let initial_temp_unit = browser::read_temp_unit();
        let initial_link_id = browser::read_user_agent_link_id();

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
        host::configure_host(
            handle,
            initial_loc.clone(),
            initial_appearance.style,
            initial_locale,
        );

        let app = app
            .init(move || {
                let mut state =
                    GoodMorningAppState::new(initial_route, initial_appearance, initial_locale);
                state.set_reduced_motion(browser::prefers_reduced_motion());
                state.set_temperature_unit(initial_temp_unit, false);
                state.set_device_id(initial_link_id);
                if let Some(mode) = initial_loc.schedule_mode {
                    state.schedule.mode = mode;
                }
                if let Some(chat_id) = initial_loc.chat_id {
                    state.chat.select_chat(chat_id);
                }
                if let Some(week) = initial_loc.letter_week {
                    state.letters.selected_week = Some(week);
                }
                if let Some(code) = initial_loc.link_code {
                    browser::strip_link_query_param();
                    state.open_phone_link_code(&code);
                }
                assets::ensure_web_style_fonts(
                    initial_appearance.style == StyleKind::Pixel,
                    initial_locale == Locale::ZhCn,
                    "/",
                );
                state
            })
            .cpu_first(CpuFirst::Auto)
            .wheel_curve(rune::WheelCurve::Spring(rune::Spring::new(0.15, 0.0)))
            .on_ready(|_| host::on_app_ready())
            .on_url_change(host::on_browser_url_change)
            .on_visibility(host::on_visibility_change)
            .on_quit(host::on_app_quit);

        let app = assets::configure_app_fonts(app, "/");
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

    /// Browser JS bridge: uploads a picked custom secretary avatar image (`day`, `night`, or
    /// `profile`) directly to `POST /api/avatar/upload/{variant}` (`application/octet-stream`).
    #[wasm_bindgen]
    pub fn gm_web_upload_avatar(variant: String, file: web_sys::File) -> js_sys::Promise {
        js_sys::futures::future_to_promise(async move {
            host::handle_browser_avatar_upload(variant, file)
                .await
                .map(|json| JsValue::from_str(&json))
                .map_err(|err| JsValue::from_str(&err))
        })
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm_entry::{gm_web_set_push_result, gm_web_upload_avatar, gm_web_upload_file, start};
