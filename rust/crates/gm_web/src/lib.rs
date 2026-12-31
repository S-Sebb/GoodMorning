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
    let gm_core::briefing::BriefingJob {
        id: a_id,
        state: a_state,
        progress: a_progress,
        progress_cap: a_progress_cap,
        label: a_label,
        step_label: a_step_label,
        section: a_section,
        scene: a_scene,
        language: a_language,
        date: a_date,
        kind: a_kind,
        elapsed: _,
        preview_revision: a_preview_revision,
        image_revision: a_image_revision,
        preview_error: a_preview_error,
        reservation_required: a_reservation_required,
        recovery: a_recovery,
        recovery_action: a_recovery_action,
        regeneratable: a_regeneratable,
        forms: a_forms,
        permissions: a_permissions,
    } = a;
    let gm_core::briefing::BriefingJob {
        id: b_id,
        state: b_state,
        progress: b_progress,
        progress_cap: b_progress_cap,
        label: b_label,
        step_label: b_step_label,
        section: b_section,
        scene: b_scene,
        language: b_language,
        date: b_date,
        kind: b_kind,
        elapsed: _,
        preview_revision: b_preview_revision,
        image_revision: b_image_revision,
        preview_error: b_preview_error,
        reservation_required: b_reservation_required,
        recovery: b_recovery,
        recovery_action: b_recovery_action,
        regeneratable: b_regeneratable,
        forms: b_forms,
        permissions: b_permissions,
    } = b;
    a_id == b_id
        && a_state == b_state
        && a_progress == b_progress
        && a_progress_cap == b_progress_cap
        && a_label == b_label
        && a_step_label == b_step_label
        && a_section == b_section
        && a_scene == b_scene
        && a_language == b_language
        && a_date == b_date
        && a_kind == b_kind
        && a_preview_revision == b_preview_revision
        && a_image_revision == b_image_revision
        && a_preview_error == b_preview_error
        && a_reservation_required == b_reservation_required
        && a_recovery == b_recovery
        && a_recovery_action == b_recovery_action
        && a_regeneratable == b_regeneratable
        && a_forms == b_forms
        && a_permissions == b_permissions
}

/// Returns `true` when an incremental live-preview poll (`after >= 0` with `sections: None`)
/// observed an `image_revision` change while the job is still running, meaning previously
/// published sections need an immediate full (`after = -1`) preview refresh to pick up newly
/// cached thumbnails.
pub fn should_refresh_preview_for_images(
    after: i32,
    sections_present: bool,
    existing_image_revision: Option<&str>,
    incoming_image_revision: Option<&str>,
    still_active: bool,
    finished_ready: bool,
) -> bool {
    after >= 0
        && !sections_present
        && existing_image_revision != incoming_image_revision
        && still_active
        && !finished_ready
}

/// Applies an incremental live-preview update (`after >= 0`, `sections: None`) to `existing`
/// and returns `true` when an immediate full (`after = -1`) refresh is needed for newly cached
/// images. When a refresh is needed, `existing.image_revision` is preserved at its previous
/// value until the `after = -1` response succeeds, so transient errors on that fetch still retry.
pub fn apply_incremental_preview_update(
    existing: &mut gm_core::briefing::PreviewResponse,
    preview: gm_core::briefing::PreviewResponse,
    after: i32,
    still_active: bool,
    finished_ready: bool,
) -> bool {
    let prev_image_rev = existing.image_revision.clone();
    let needs_image_refresh = should_refresh_preview_for_images(
        after,
        preview.sections.is_some(),
        prev_image_rev.as_deref(),
        preview.image_revision.as_deref(),
        still_active,
        finished_ready,
    );
    existing.apply_preview_update(preview);
    if needs_image_refresh {
        existing.image_revision = prev_image_rev;
    }
    needs_image_refresh
}

/// Load state of one briefing media URL in `BriefingViewState::loaded_media`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaLoadState {
    Missing,
    PendingOrReady,
    Errored,
}

fn is_local_media_url(url: &str) -> bool {
    url.starts_with('/') && !url.starts_with("//")
}

/// Chooses the next single-size briefing media URL to fetch for a `CachedImage`:
/// prefers `small_src` first, skips refetching `small_src` if full `src` is already pending or
/// ready, and falls back to `src` only if `small_src` already failed (`MediaLoadState::Errored`)
/// and `src` is distinct and not yet requested.
pub fn next_briefing_media_url<'a>(
    small_src: Option<&'a str>,
    src: &'a str,
    state_of: impl Fn(&str) -> MediaLoadState,
) -> Option<&'a str> {
    let valid_small = small_src.filter(|s| is_local_media_url(s));
    let valid_src = is_local_media_url(src).then_some(src);
    if valid_src.is_some_and(|s| state_of(s) == MediaLoadState::PendingOrReady) {
        return None;
    }
    match valid_small {
        Some(small) => match state_of(small) {
            MediaLoadState::Missing => Some(small),
            MediaLoadState::PendingOrReady => None,
            MediaLoadState::Errored => {
                valid_src.filter(|s| *s != small && state_of(s) == MediaLoadState::Missing)
            }
        },
        None => valid_src.filter(|s| state_of(s) == MediaLoadState::Missing),
    }
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
mod host;

#[cfg(test)]
mod tests {
    use super::{
        MediaLoadState, apply_incremental_preview_update, jobs_visually_equal,
        next_briefing_media_url, should_refresh_preview_for_images,
    };
    use gm_core::briefing::{BriefingJob, PreviewResponse};

    #[test]
    fn apply_incremental_preview_update_preserves_image_revision_until_full_refresh_succeeds() {
        let running_job = BriefingJob {
            id: Some("0123456789abcdef0123456789abcdef".to_string()),
            state: "running".to_string(),
            ..BriefingJob::default()
        };
        let mut existing = PreviewResponse {
            schema_version: 1,
            v: None,
            date: "2026-10-13".to_string(),
            kind: gm_core::appearance::EditionKind::Gm,
            revision: Some("rev-1".to_string()),
            image_revision: None,
            resolved: 2,
            planned: 4,
            lang: "en".to_string(),
            greeting: "Good morning".to_string(),
            opening: String::new(),
            closing: String::new(),
            plan: vec![],
            changes: vec![],
            sections: Some(vec![]),
            job: running_job.clone(),
            checkin: None,
        };
        let delta = PreviewResponse {
            schema_version: 1,
            v: None,
            date: "2026-10-13".to_string(),
            kind: gm_core::appearance::EditionKind::Gm,
            revision: Some("rev-2".to_string()),
            image_revision: Some("100:200".to_string()),
            resolved: 2,
            planned: 4,
            lang: "en".to_string(),
            greeting: "Good morning".to_string(),
            opening: String::new(),
            closing: String::new(),
            plan: vec![],
            changes: vec![],
            sections: None,
            job: running_job,
            checkin: None,
        };

        // First incremental update detects new image_revision and preserves prior revision.
        assert!(apply_incremental_preview_update(
            &mut existing,
            delta.clone(),
            2,
            true,
            false
        ));
        assert_eq!(existing.image_revision, None);

        // If the `after = -1` fetch failed transiently, a subsequent incremental poll still
        // observes the mismatch and retries `after = -1`.
        assert!(apply_incremental_preview_update(
            &mut existing,
            delta.clone(),
            2,
            true,
            false
        ));
        assert_eq!(existing.image_revision, None);

        // Once the full `after = -1` response arrives (`sections: Some(...)`), image_revision
        // advances and further incremental polls no longer request full refreshes.
        let mut full = delta.clone();
        full.sections = Some(vec![]);
        existing.apply_preview_update(full);
        assert_eq!(existing.image_revision.as_deref(), Some("100:200"));
        assert!(!apply_incremental_preview_update(
            &mut existing,
            delta,
            2,
            true,
            false
        ));
    }

    #[test]
    fn should_refresh_preview_for_images_triggers_only_on_incremental_revision_change() {
        assert!(should_refresh_preview_for_images(
            2,
            false,
            None,
            Some("123:456"),
            true,
            false
        ));
        assert!(should_refresh_preview_for_images(
            0,
            false,
            Some("123:456"),
            Some("124:512"),
            true,
            false
        ));
        // Unchanged image_revision does not trigger a loop.
        assert!(!should_refresh_preview_for_images(
            2,
            false,
            Some("123:456"),
            Some("123:456"),
            true,
            false
        ));
        // Full refresh (`after < 0`) or response that already includes sections must not re-trigger.
        assert!(!should_refresh_preview_for_images(
            -1,
            false,
            None,
            Some("123:456"),
            true,
            false
        ));
        assert!(!should_refresh_preview_for_images(
            2,
            true,
            None,
            Some("123:456"),
            true,
            false
        ));
        // Finished or inactive jobs do not trigger extra preview fetches.
        assert!(!should_refresh_preview_for_images(
            2,
            false,
            None,
            Some("123:456"),
            true,
            true
        ));
        assert!(!should_refresh_preview_for_images(
            2,
            false,
            None,
            Some("123:456"),
            false,
            false
        ));
    }

    #[test]
    fn next_briefing_media_url_prefers_small_src_and_falls_back_on_error() {
        let small = "/media/thumb-v1/a.webp";
        let full = "/media/a.webp";
        assert_eq!(
            next_briefing_media_url(Some(small), full, |_| MediaLoadState::Missing),
            Some(small)
        );
        // Never double-fetches full src while small_src is pending or ready.
        assert_eq!(
            next_briefing_media_url(Some(small), full, |u| {
                if u == small {
                    MediaLoadState::PendingOrReady
                } else {
                    MediaLoadState::Missing
                }
            }),
            None
        );
        // Falls back to full src once small_src errors.
        assert_eq!(
            next_briefing_media_url(Some(small), full, |u| {
                if u == small {
                    MediaLoadState::Errored
                } else {
                    MediaLoadState::Missing
                }
            }),
            Some(full)
        );
        // Stops once fallback is already requested or errored.
        assert_eq!(
            next_briefing_media_url(Some(small), full, |_| MediaLoadState::Errored),
            None
        );
        // Does not re-fetch small_src on reload when full src is already healthy/in-flight.
        assert_eq!(
            next_briefing_media_url(Some(small), full, |u| {
                if u == full {
                    MediaLoadState::PendingOrReady
                } else {
                    MediaLoadState::Missing
                }
            }),
            None
        );
        // Rejects remote or protocol-relative URLs.
        assert_eq!(
            next_briefing_media_url(
                Some("https://evil.example/a.webp"),
                "//evil.example/a.webp",
                |_| MediaLoadState::Missing
            ),
            None
        );
    }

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

        let mut perm_changed = base.clone();
        perm_changed
            .permissions
            .push(gm_core::chat::PermissionRequest {
                id: "p1".into(),
                action: "read".into(),
                resources: vec![],
            });
        assert!(!jobs_visually_equal(&base, &perm_changed));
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
            .wheel_curve(rune::WheelCurve::Chromium)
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
