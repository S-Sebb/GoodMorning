//! Headless E2E tests for the unified GoodMorning Rune app shell and secondary views (`gm_app`).
//!
//! Uses real `gm_core/tests/fixtures/` JSON payloads with `gm_ui::testing::UiTestHarness` to
//! verify multi-route switching, zero horizontal overflow on desktop (`1280×900`) and phone
//! (`390×844`), live EN ↔ `zh-CN` / Soft ↔ Pixel / Day ↔ Night / `°C` ↔ `°F` switching without
//! reload, Activity / Settings / Patch Notes / Location modals (`Escape` dismiss, debounce,
//! `MarkReleaseSeen`), About Me in-place save preserving edits on failure, single Quick Chat
//! coordination, Offline read-only chrome hiding, and global 401/403/503 overlays.

#![cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "headless"
))]

use gm_app::{
    ActiveOverlay, AppCommand, AuthPromptKind, GoodMorningAppState, app_view, build_app_spec,
};
use gm_core::appearance::{
    AppRoute, Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind,
};
use gm_core::bootstrap::BootstrapResponse;
use gm_core::briefing::{EditionResponse, OfflineSnapshotResponse};
use gm_core::chat::{ChatDetailResponse, ChatListResponse};
use gm_core::client::ApiError;
use gm_core::format::TemperatureUnit;
use gm_core::schedule::ScheduleResponse;
use gm_core::secondary::{
    AboutMePatchResponse, AboutMeResponse, ActivityItem, ActivityResponse, LettersResponse,
    LocationSaveResponse, LocationSearchResponse, QueueItem, QueueStatusResponse,
};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::{App, Key, TextEdit};

const BOOTSTRAP_GM_JSON: &str = include_str!("../../gm_core/tests/fixtures/bootstrap_gm.json");
const MORNING_EN_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_morning_en.json");
const EVENING_ZH_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_evening_zh.json");
const OFFLINE_GM_JSON: &str = include_str!("../../gm_core/tests/fixtures/offline_morning.json");
const SCHEDULE_WEEK_JSON: &str = include_str!("../../gm_core/tests/fixtures/schedule_week.json");
const CHAT_LIST_JSON: &str = include_str!("../../gm_core/tests/fixtures/chat_list.json");
const CHAT_DETAIL_JSON: &str = include_str!("../../gm_core/tests/fixtures/chat_detail.json");
const LETTERS_JSON: &str = include_str!("../../gm_core/tests/fixtures/letters.json");
const ABOUT_ME_JSON: &str = include_str!("../../gm_core/tests/fixtures/about_me.json");
const LOCATION_SEARCH_JSON: &str =
    include_str!("../../gm_core/tests/fixtures/location_search.json");

fn populated_state() -> GoodMorningAppState {
    let mut state = GoodMorningAppState::new(
        AppRoute::Morning,
        Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry),
        Locale::En,
    );
    state.set_reduced_motion(true);

    let mut bootstrap: BootstrapResponse =
        serde_json::from_str(BOOTSTRAP_GM_JSON).expect("bootstrap_gm.json");
    bootstrap.secretary.name = Some("Aria".to_string());
    bootstrap.appearance.day = DayScheme::Warm;
    bootstrap.release.latest = Some("0.89.0".to_string());
    bootstrap.release.has_unseen = true;
    bootstrap.release.seen_enabled = true;
    state.apply_bootstrap(bootstrap);

    let morning: EditionResponse =
        serde_json::from_str(MORNING_EN_JSON).expect("edition_morning_en.json");
    let evening: EditionResponse =
        serde_json::from_str(EVENING_ZH_JSON).expect("edition_evening_zh.json");
    let schedule: ScheduleResponse =
        serde_json::from_str(SCHEDULE_WEEK_JSON).expect("schedule_week.json");
    let chat_list: ChatListResponse = serde_json::from_str(CHAT_LIST_JSON).expect("chat_list.json");
    let chat_detail: ChatDetailResponse =
        serde_json::from_str(CHAT_DETAIL_JSON).expect("chat_detail.json");
    let letters: LettersResponse = serde_json::from_str(LETTERS_JSON).expect("letters.json");
    let about_me: AboutMeResponse = serde_json::from_str(ABOUT_ME_JSON).expect("about_me.json");

    state.apply_edition(morning);
    state.apply_edition(evening);
    state.apply_schedule(schedule);
    state.apply_chat_list(chat_list);
    state.apply_chat_detail(chat_detail);
    state.apply_letters(letters);
    state.apply_about_me(about_me);
    state.apply_activity(ActivityResponse {
        activity: vec![ActivityItem {
            mode: "gm".to_string(),
            state: "working".to_string(),
            url: "/gm".to_string(),
        }],
    });
    state.apply_queue(QueueStatusResponse {
        queue: vec![QueueItem {
            work: "secretary".to_string(),
            position: 1,
            chat: Some("0123456789abcdef0123456789abcdef".to_string()),
            job: None,
            date: Some("2026-10-10".to_string()),
            edition: Some(EditionKind::Gm),
            previous: None,
        }],
        depth: 1,
        active: Some(true),
    });
    let _ = state.drain_commands();
    state
}

fn make_harness(size: (f32, f32)) -> UiTestHarness<GoodMorningAppState> {
    let spec = build_app_spec("GoodMorning App Test", size, GoodMorningAppState::default);
    let app = App::new(spec).init(populated_state);
    let mut h = UiTestHarness::layout_only(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .reduced_motion(true),
    );
    h.step_frames(2);
    h
}

#[test]
fn desktop_and_phone_route_switching_has_zero_overflow_and_no_duplicate_quick_chat() {
    for &(w, h) in &[(1280.0, 900.0), (390.0, 844.0)] {
        let mut harness = make_harness((w, h));
        let routes = [
            AppRoute::Morning,
            AppRoute::Evening,
            AppRoute::Schedule,
            AppRoute::Chat,
            AppRoute::Letters,
            AppRoute::AboutMe,
            AppRoute::Initialize,
        ];

        for route in routes {
            harness.update(|s, _| s.navigate(route));
            harness.step_frames(3);
            harness.assert_a11y_no_horizontal_overflow();

            // Verify at most ONE floating Quick Chat launcher pill is ever rendered
            let qc_keys = [
                "briefing-quick-chat-btn",
                "schedule-quick-chat-pill",
                "quick-chat-launcher",
            ];
            let visible_pills = qc_keys
                .iter()
                .filter(|k| harness.presented(k).is_some())
                .count();
            if route == AppRoute::Chat {
                assert_eq!(
                    visible_pills, 0,
                    "Chat route must not render floating Quick Chat pill"
                );
            } else {
                assert!(
                    visible_pills <= 1,
                    "route {route:?} at {w}x{h} rendered {visible_pills} overlapping Quick Chat pills!"
                );
            }
        }
    }
}

#[test]
fn desktop_nav_tabs_and_live_language_style_scheme_and_temp_unit_switching() {
    let mut harness = make_harness((1280.0, 900.0));

    // Switch routes by clicking real kawaii nav tabs
    harness.click_by_key("nav-evening");
    assert_eq!(harness.state().route, AppRoute::Evening);
    assert!(harness.state().effective_is_night());

    harness.click_by_key("nav-schedule");
    assert_eq!(harness.state().route, AppRoute::Schedule);

    harness.click_by_key("nav-chat");
    assert_eq!(harness.state().route, AppRoute::Chat);

    harness.click_by_key("nav-letters");
    assert_eq!(harness.state().route, AppRoute::Letters);

    harness.click_by_key("nav-about-me");
    assert_eq!(harness.state().route, AppRoute::AboutMe);
    let _ = harness.state_mut().drain_commands();

    // Live EN -> zh-CN switch via top quick toggle (no reload)
    harness.click_by_key("top-lang-toggle");
    assert_eq!(harness.state().locale, Locale::ZhCn);
    assert_eq!(harness.state().morning.locale, Locale::ZhCn);
    assert_eq!(harness.state().schedule.locale, Locale::ZhCn);
    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.contains(&AppCommand::SaveLanguage(Locale::ZhCn)));

    // Open Settings modal, switch Soft -> Pixel, Picnic Day, CityLights Night, and °C -> °F
    harness.click_by_key("top-settings-btn");
    assert_eq!(harness.state().overlay, ActiveOverlay::Settings);
    harness.assert_a11y_no_horizontal_overflow();

    harness.click_by_key("settings-style-control-1");
    assert_eq!(harness.state().appearance.style, StyleKind::Pixel);
    assert_eq!(harness.state().morning.appearance.style, StyleKind::Pixel);

    harness.click_by_key("swatch-day-picnic");
    assert_eq!(harness.state().appearance.day, DayScheme::Picnic);

    harness.click_by_key("swatch-night-city-lights");
    assert_eq!(harness.state().appearance.night, NightScheme::CityLights);

    harness.click_by_key("settings-temp-unit-control-1");
    assert_eq!(harness.state().temp_unit, TemperatureUnit::Fahrenheit);
    assert_eq!(
        harness.state().morning.temperature_unit,
        TemperatureUnit::Fahrenheit
    );
    assert_eq!(
        harness.state().evening.temperature_unit,
        TemperatureUnit::Fahrenheit
    );
    assert_eq!(
        harness.state().offline.temperature_unit,
        TemperatureUnit::Fahrenheit
    );

    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.iter().any(|c| matches!(c, AppCommand::SaveAppearance(a) if a.style == StyleKind::Pixel && a.day == DayScheme::Picnic && a.night == NightScheme::CityLights)));
    assert!(cmds.contains(&AppCommand::SaveTemperatureUnit(
        TemperatureUnit::Fahrenheit
    )));

    // Escape dismisses Settings modal
    harness.press_key(Key::Escape);
    assert_eq!(harness.state().overlay, ActiveOverlay::None);
}

#[test]
fn activity_patch_notes_and_location_modals_work_end_to_end() {
    let mut harness = make_harness((1280.0, 900.0));

    // 1. Activity drawer opens, fetches activity/queue, and closes on Escape
    harness.click_by_key("top-activity-btn");
    assert_eq!(harness.state().overlay, ActiveOverlay::Activity);
    assert!(harness.presented("activity-item-0").is_some());
    assert!(harness.presented("queue-item-0").is_some());
    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.contains(&AppCommand::FetchActivity));
    assert!(cmds.contains(&AppCommand::FetchQueue));
    harness.press_key(Key::Escape);
    assert_eq!(harness.state().overlay, ActiveOverlay::None);

    // 2. Patch Notes opens, emits MarkReleaseSeen for unseen release, and closes on Escape
    assert!(harness.state().patch_notes.release_status.has_unseen);
    harness.click_by_key("top-whats-new-btn");
    assert_eq!(harness.state().overlay, ActiveOverlay::PatchNotes);
    assert!(!harness.state().patch_notes.release_status.has_unseen);
    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.contains(&AppCommand::MarkReleaseSeen {
        version: "0.89.0".to_string()
    }));
    harness.press_key(Key::Escape);
    assert_eq!(harness.state().overlay, ActiveOverlay::None);

    // 3. Location modal: debounced search -> results -> save
    harness.update(|s, _| s.open_location());
    harness.step_frames(2);
    assert_eq!(harness.state().overlay, ActiveOverlay::Location);

    harness.update(|s, _| {
        s.location.query = TextEdit::new("Edinburgh");
        s.location.on_query_changed();
        s.tick_location_debounce(350);
    });
    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.contains(&AppCommand::SearchLocation {
        query: "Edinburgh".to_string()
    }));

    let search_resp: LocationSearchResponse =
        serde_json::from_str(LOCATION_SEARCH_JSON).expect("location_search.json");
    harness.update(|s, _| s.apply_location_search(search_resp));
    harness.step_frames(2);
    assert!(harness.presented("location-candidate-0").is_some());

    harness.click_by_key("location-save-btn");
    let cmds = harness.state_mut().drain_commands();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, AppCommand::SaveLocation(_)))
    );

    harness.update(|s, _| {
        s.apply_location_saved(LocationSaveResponse {
            city: "Edinburgh, Scotland, GB".to_string(),
            region: "global".to_string(),
            timezone: "Europe/London".to_string(),
            offset: "UTC+01:00".to_string(),
            date: "2026-10-10".to_string(),
            theme: EditionKind::Gm,
        });
    });
    assert_eq!(
        harness.state().location.current.city.as_deref(),
        Some("Edinburgh, Scotland, GB")
    );
    assert_eq!(
        harness
            .state()
            .about_me
            .data
            .as_ref()
            .map(|a| a.profile.city.as_str()),
        Some("Edinburgh, Scotland, GB")
    );
}

#[test]
fn about_me_inplace_save_preserves_unsaved_edits_on_failure_and_applies_on_retry() {
    let mut harness = make_harness((1280.0, 900.0));
    harness.update(|s, _| {
        if let Some(d) = s.about_me.data.as_mut() {
            d.readonly = false;
        }
        s.navigate(AppRoute::AboutMe);
    });
    harness.step_frames(2);
    let _ = harness.state_mut().drain_commands();

    // Open in-place editor for user_name
    harness.click_by_key("about-edit-user_name");
    assert_eq!(
        harness
            .state()
            .about_me
            .active_edit
            .as_ref()
            .map(|e| e.field.as_str()),
        Some("user_name")
    );

    // Edit text and save
    harness.update(|s, _| {
        s.about_me.active_edit.as_mut().unwrap().text = TextEdit::new("Tony Starlight");
    });
    harness.step_frames(1);
    harness.click_by_key("about-save-user_name");

    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.iter().any(|c| matches!(
        c,
        AppCommand::SaveAboutMe(req) if req.field == "user_name" && req.value == "Tony Starlight"
    )));

    // Simulate server failure — unsaved text MUST remain intact in `active_edit`!
    harness.update(|s, _| s.apply_about_me_failed("user_name", "Network timeout"));
    harness.step_frames(1);
    assert_eq!(
        harness
            .state()
            .about_me
            .active_edit
            .as_ref()
            .map(|e| e.text.text.as_str()),
        Some("Tony Starlight"),
        "failed About Me save must preserve unsaved edits!"
    );

    // Retry save succeeds -> clears editor and updates profile
    harness.click_by_key("about-save-user_name");
    harness.update(|s, _| {
        s.apply_about_me_saved(AboutMePatchResponse {
            field: "user_name".to_string(),
            value: "Tony Starlight".to_string(),
            revision: None,
        });
    });
    harness.step_frames(1);
    assert!(harness.state().about_me.active_edit.is_none());
    assert_eq!(
        harness
            .state()
            .about_me
            .data
            .as_ref()
            .map(|d| d.profile.user_name.as_str()),
        Some("Tony Starlight")
    );
}

#[test]
fn offline_route_hides_mutating_chrome_and_quick_chat_and_global_overlays_work() {
    let mut harness = make_harness((1280.0, 900.0));
    let snap: OfflineSnapshotResponse =
        serde_json::from_str(OFFLINE_GM_JSON).expect("offline_morning.json");
    harness.update(|s, _| s.apply_offline(snap));
    harness.step_frames(2);
    harness.assert_a11y_no_horizontal_overflow();

    assert_eq!(harness.state().route, AppRoute::Offline(EditionKind::Gm));
    assert!(harness.presented("top-settings-btn").is_none());
    assert!(harness.presented("top-activity-btn").is_none());
    assert!(harness.presented("top-lang-toggle").is_none());
    assert!(harness.presented("quick-chat-launcher").is_none());
    assert!(harness.presented("briefing-quick-chat-btn").is_none());

    // HTTP 503 Maintenance overlay + retry
    harness.update(|s, _| {
        s.apply_api_error(&ApiError::Maintenance {
            retry_after: Some(30),
            message: Some("Deploying update".to_string()),
        });
    });
    harness.step_frames(2);
    assert!(harness.presented("maintenance-overlay").is_some());
    harness.click_by_key("maintenance-retry-btn");
    assert!(harness.state().maintenance.is_none());
    assert!(
        harness
            .state_mut()
            .drain_commands()
            .iter()
            .any(|c| matches!(c, AppCommand::FetchBootstrap { .. }))
    );

    // HTTP 401 Auth overlay -> OpenAuthRoute("/login")
    harness.update(|s, _| s.apply_api_error(&ApiError::Unauthorized));
    harness.step_frames(2);
    assert_eq!(
        harness.state().auth_required,
        Some(AuthPromptKind::Unauthorized)
    );
    assert!(harness.presented("auth-overlay").is_some());
    harness.click_by_key("auth-action-btn");
    assert!(
        harness
            .state_mut()
            .drain_commands()
            .contains(&AppCommand::OpenAuthRoute("/login".to_string()))
    );

    // Verify `app_view` symbol works directly as well
    let _ = app_view as fn(&GoodMorningAppState, &mut rune::Cx<GoodMorningAppState>) -> rune::El;
}
