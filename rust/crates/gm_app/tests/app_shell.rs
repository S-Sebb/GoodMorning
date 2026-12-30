//! Headless E2E tests for the unified GoodMorning Rune app shell and secondary views (`gm_app`).
//!
//! Uses real `gm_core/tests/fixtures/` JSON payloads with `gm_ui::testing::UiTestHarness` to
//! verify multi-route switching, zero horizontal overflow on desktop (`1280×900`) and phone
//! (`390×844`), live EN ↔ `zh-CN` / Soft ↔ Pixel / Day ↔ Night / `°C` ↔ `°F` switching without
//! reload, Activity / Queue in-app jumps, Settings / Patch Notes / Location modals (`Escape`
//! dismiss, real typing debounce, stale-response guard, `MarkReleaseSeen`), About Me in-place
//! edits (birthday update/clear, extras `"true"`/`"false"`, captured memory revision, draft
//! preservation & pending edit lock), single authoritative `AppCommand` emission, true modal
//! Maintenance/Auth trapping, Initialize lifecycle, consistent clock theme, and per-edition
//! Offline snapshots.

#![cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "headless"
))]

use gm_app::{
    ActiveOverlay, AppCommand, AuthPromptKind, GoodMorningAppState, SettingsTab, app_view,
    build_app_spec,
};
use gm_briefing::BriefingAction;
use gm_core::appearance::{
    AppRoute, Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind,
};
use gm_core::bootstrap::BootstrapResponse;
use gm_core::briefing::{EditionResponse, OfflineSnapshotResponse};
use gm_core::chat::{AvatarOption, ChatDetailResponse, ChatListResponse};
use gm_core::client::ApiError;
use gm_core::format::TemperatureUnit;
use gm_core::schedule::{ScheduleMode, ScheduleResponse};
use gm_core::secondary::{
    AboutMePatchResponse, AboutMeResponse, ActivityItem, ActivityResponse, AppLinkItem,
    AvatarSettingsResponse, AvatarUploadVariant, LettersResponse, LocationSaveRequest,
    LocationSaveResponse, LocationSearchResponse, LocationSearchResult, PushDeviceItem,
    PushNotificationSettings, PushOverviewResponse, PushTarget, WidgetTheme,
};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::{App, Ime, Key, TextEdit, TouchPhase};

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
    bootstrap.gateway.hosts = vec!["https://gm.example.test".to_string()];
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
        activity: vec![
            ActivityItem {
                mode: "secretary".to_string(),
                state: "working".to_string(),
                url: "https://gm.example.test/chat?id=0123456789abcdef0123456789abcdef".to_string(),
            },
            ActivityItem {
                mode: "gn".to_string(),
                state: "working".to_string(),
                url: "/d/2026-10-12/gn".to_string(),
            },
            ActivityItem {
                mode: "secretary".to_string(),
                state: "queued".to_string(),
                url: "/chat?id=abcdef0123456789abcdef0123456789".to_string(),
            },
        ],
    });
    let _ = state.drain_commands();
    state
}

fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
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
    for &(w, h) in &[
        (1440.0, 900.0),
        (1280.0, 900.0),
        (840.0, 720.0),
        (390.0, 844.0),
        (360.0, 780.0),
    ] {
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

            // Sub-views hosted inside gm_app must never render a duplicate scene backdrop.
            assert!(!harness.state().morning.render_backdrop);
            assert!(!harness.state().evening.render_backdrop);
            assert!(!harness.state().schedule.render_backdrop);
            assert!(!harness.state().chat.render_backdrop);

            // Exactly one way into Quick Chat: docked in the header, or floating in the wide gutter.
            let qc_keys = [
                "top-quick-chat-btn",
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
                    "Chat route must not render a Quick Chat button"
                );
            } else if route != AppRoute::Initialize {
                assert_eq!(
                    visible_pills, 1,
                    "route {route:?} at {w}x{h} must render exactly one Quick Chat button"
                );
                if let (Some((pill, _)), Some((card, _))) = (
                    harness.presented("briefing-quick-chat-btn"),
                    harness.presented("briefing-section-0"),
                ) {
                    assert!(
                        card[0] + card[2] <= pill[0],
                        "floating Quick Chat must stay in the gutter ({card:?} vs {pill:?})"
                    );
                }
                assert_eq!(
                    harness.presented("top-quick-chat-btn").is_some(),
                    w < 1400.0,
                    "route {route:?} at {w}x{h} must dock Quick Chat unless the gutter has room"
                );
            } else {
                assert!(visible_pills <= 1);
            }
        }
    }
}

#[test]
fn desktop_nav_tabs_live_settings_pending_rollback_and_standalone_account_hiding() {
    let mut harness = make_harness((1280.0, 900.0));

    // Clock starts Day; visiting Evening forces Night on Evening only and does NOT clobber clock_is_night!
    assert!(!harness.state().clock_is_night);
    harness.click_by_key("nav-evening");
    assert_eq!(harness.state().route, AppRoute::Evening);
    assert!(harness.state().effective_is_night());
    assert!(!harness.state().clock_is_night);

    harness.click_by_key("nav-schedule");
    assert_eq!(harness.state().route, AppRoute::Schedule);
    assert!(
        !harness.state().effective_is_night(),
        "Schedule must follow clock_is_night (Day), not the previously visited Evening route"
    );

    harness.click_by_key("nav-chat");
    assert_eq!(harness.state().route, AppRoute::Chat);

    harness.click_by_key("nav-letters");
    assert_eq!(harness.state().route, AppRoute::Letters);

    harness.click_by_key("nav-about-me");
    assert_eq!(harness.state().route, AppRoute::AboutMe);
    let _ = harness.state_mut().drain_commands();

    // Duplicate EN / 中文 pill is removed from top header; Language lives cleanly in Settings!
    assert!(harness.presented("top-lang-toggle").is_none());

    // Open Settings modal: in local standalone mode (hosted=false), only Appearance & Account tabs
    // exist (no empty hosted-only Notifications/Phones tabs) and Change password / Sign out stay hidden!
    harness.click_by_key("top-settings-btn");
    assert_eq!(harness.state().overlay, ActiveOverlay::Settings);
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::FetchSettingsOverview]
    );
    assert!(harness.presented("settings-tab-appearance").is_some());
    assert!(harness.presented("settings-tab-account").is_some());
    assert!(harness.presented("settings-tab-notifications").is_none());
    assert!(harness.presented("settings-tab-phones").is_none());
    harness.assert_a11y_no_horizontal_overflow();

    // Appearance tab controls (Style + Day/Night swatches)
    harness.click_by_key("settings-style-control-1");
    assert_eq!(harness.state().appearance.style, StyleKind::Pixel);
    assert!(harness.state().settings.appearance_pending);
    assert_eq!(harness.state().morning.appearance.style, StyleKind::Pixel);

    harness.click_by_key("swatch-day-picnic");
    assert_eq!(harness.state().appearance.day, DayScheme::Picnic);

    harness.click_by_key("swatch-night-city-lights");
    assert_eq!(harness.state().appearance.night, NightScheme::CityLights);

    // Switch to Account tab for Language, Location, Temperature unit & Avatar
    harness.click_by_key("settings-tab-account");
    assert_eq!(harness.state().settings.active_tab, SettingsTab::Account);
    assert!(harness.presented("settings-change-password-btn").is_none());
    assert!(harness.presented("settings-sign-out-btn").is_none());
    harness.assert_a11y_no_horizontal_overflow();

    // Live EN -> zh-CN switch via Settings language segmented control (pending until confirmed)
    let _ = harness.state_mut().drain_commands();
    harness.click_by_key("settings-lang-control-1");
    assert_eq!(harness.state().locale, Locale::ZhCn);
    assert!(harness.state().settings.language_pending);
    assert_eq!(harness.state().morning.locale, Locale::ZhCn);
    assert_eq!(harness.state().schedule.locale, Locale::ZhCn);
    let cmds = harness.state_mut().drain_commands();
    assert_eq!(cmds, vec![AppCommand::SaveLanguage(Locale::ZhCn)]);
    harness.update(|s, _| s.apply_language_saved(Locale::ZhCn));
    assert!(!harness.state().settings.language_pending);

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
        harness.state().offline_morning.temperature_unit,
        TemperatureUnit::Fahrenheit
    );
    assert_eq!(
        harness.state().offline_evening.temperature_unit,
        TemperatureUnit::Fahrenheit
    );

    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.contains(&AppCommand::SaveTemperatureUnit(
        TemperatureUnit::Fahrenheit
    )));

    // Failure rolls back appearance cleanly to last confirmed value
    harness.update(|s, _| s.apply_appearance_failed("Could not save"));
    assert_eq!(harness.state().appearance.style, StyleKind::Soft);
    assert_eq!(harness.state().appearance.day, DayScheme::Warm);

    // Push toggle rollback on error
    harness.update(|s, _| s.toggle_push_notifications());
    assert!(harness.state().settings.push_enabled);
    assert!(harness.state().settings.push_pending);
    harness.update(|s, _| s.apply_push_failed("Permission denied"));
    assert!(!harness.state().settings.push_enabled);
    assert!(!harness.state().settings.push_pending);

    // Escape dismisses Settings modal
    harness.press_key(Key::Escape);
    assert_eq!(harness.state().overlay, ActiveOverlay::None);
}

#[test]
fn activity_in_app_links_queue_jumps_and_patch_notes_work_end_to_end() {
    let mut harness = make_harness((1280.0, 900.0));

    // 1. Top-right Activity button is gone; Activity lives solely in the floating window,
    //    driven exclusively by `/api/activity` (including `state: "queued"` items).
    assert!(harness.presented("top-activity-btn").is_none());
    assert!(harness.presented("floating-activity-window").is_some());
    assert!(harness.presented("floating-activity-restore").is_none());
    assert!(harness.presented("activity-item-0").is_some());
    assert!(harness.presented("activity-item-1").is_some());
    assert!(harness.presented("activity-item-2").is_some());

    // Clicking activity item 0 (`https://gm.example.test/chat?id=0123...`) opens chat in-app!
    harness.click_by_key("activity-open-0");
    assert_eq!(harness.state().overlay, ActiveOverlay::None);
    assert_eq!(harness.state().route, AppRoute::Chat);
    assert_eq!(
        harness.state().chat.active_chat_id.as_deref(),
        Some("0123456789abcdef0123456789abcdef")
    );
    let cmds = harness.state_mut().drain_commands();
    assert_eq!(
        cmds,
        vec![AppCommand::OpenChat {
            chat_id: "0123456789abcdef0123456789abcdef".to_string()
        }],
        "own-origin /chat?id=... must emit OpenChat and NEVER OpenExternalUrl"
    );

    // On desktop Chat route, floating Activity defaults to the compact pill (never covers the
    // conversation) and omits the currently open chat (`0123...`) from its visible rows.
    assert!(harness.presented("floating-activity-window").is_none());
    assert!(harness.presented("floating-activity-restore").is_some());
    harness.click_by_key("floating-activity-restore");
    harness.step_frames(2);
    let (chat_win, _) = harness
        .presented("floating-activity-window")
        .expect("floating-activity-window visible on Chat route after expand");
    let (sidebar_r, _) = harness
        .presented("chat-sidebar")
        .expect("chat-sidebar visible at 1280x900");
    let (composer_r, _) = harness
        .presented("chat-composer")
        .expect("chat-composer visible");
    assert!(
        !rects_overlap(chat_win, sidebar_r),
        "floating Activity {chat_win:?} must not overlap chat-sidebar {sidebar_r:?}"
    );
    assert!(
        !rects_overlap(chat_win, composer_r),
        "floating Activity {chat_win:?} must not overlap chat-composer {composer_r:?}"
    );

    // Since item 0 (`0123...`) is currently open, `/d/2026-10-12/gn` is filtered to index 0.
    harness.click_by_key("activity-open-0");
    assert_eq!(harness.state().route, AppRoute::Evening);
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::FetchEdition {
            date: Some("2026-10-12".to_string()),
            kind: EditionKind::Gn,
        }]
    );

    // Click queued `/api/activity` row -> OpenChat with queued chat ID
    harness.click_by_key("activity-open-2");
    assert_eq!(harness.state().route, AppRoute::Chat);
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::OpenChat {
            chat_id: "abcdef0123456789abcdef0123456789".to_string()
        }]
    );

    // 2. Patch Notes opens, emits MarkReleaseSeen for unseen release, and closes on Escape
    assert!(harness.state().patch_notes.release_status.has_unseen);
    harness.click_by_key("top-whats-new-btn");
    assert_eq!(harness.state().overlay, ActiveOverlay::PatchNotes);
    assert!(
        harness.presented("floating-activity-window").is_none(),
        "floating Activity must hide while Patch Notes overlay is open"
    );
    assert!(!harness.state().patch_notes.release_status.has_unseen);
    let cmds = harness.state_mut().drain_commands();
    assert!(cmds.contains(&AppCommand::MarkReleaseSeen {
        version: "0.89.0".to_string()
    }));
    harness.press_key(Key::Escape);
    assert_eq!(harness.state().overlay, ActiveOverlay::None);
}

#[test]
fn location_real_typing_debounce_invalidates_stale_selection_and_drops_stale_responses() {
    let mut harness = make_harness((1280.0, 900.0));
    harness.update(|s, _| s.open_location());
    harness.step_frames(2);
    assert_eq!(harness.state().overlay, ActiveOverlay::Location);

    // Click the real input box and type "Edinburgh" via IME commit (real text_input path)
    harness.click_by_key("location-search-input");
    harness.ime(Ime::Commit("Edinburgh".to_string()));
    harness.step_frames(1);
    assert_eq!(harness.state().location.query.text, "Edinburgh");

    // Advance 350ms debounce -> emits SearchLocation { query: "Edinburgh" }
    harness.update(|s, _| s.tick_location_debounce(350));
    let cmds = harness.state_mut().drain_commands();
    assert_eq!(
        cmds,
        vec![AppCommand::SearchLocation {
            query: "Edinburgh".to_string()
        }]
    );

    let edinburgh_resp: LocationSearchResponse =
        serde_json::from_str(LOCATION_SEARCH_JSON).expect("location_search.json");
    harness.update(|s, _| s.apply_location_search(edinburgh_resp.clone()));
    harness.step_frames(2);
    assert!(harness.presented("location-candidate-0").is_some());
    assert_eq!(harness.state().location.selected_index, Some(0));

    // Now user edits the input to "Tokyo" -> Edinburgh candidate MUST disappear immediately and
    // NEVER be saved when clicking Save!
    harness.update(|s, _| {
        s.location.query = TextEdit::new("Tokyo");
    });
    harness.step_frames(1);
    assert!(
        harness.presented("location-candidate-0").is_none(),
        "stale Edinburgh candidate must hide immediately once query changes to Tokyo"
    );

    // Late Edinburgh response arriving after typing Tokyo MUST be ignored!
    harness.update(|s, _| s.apply_location_search_for("Edinburgh", edinburgh_resp));
    assert!(harness.state().location.results.is_empty());

    // Debounce fires search for Tokyo
    harness.update(|s, _| s.tick_location_debounce(350));
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::SearchLocation {
            query: "Tokyo".to_string()
        }]
    );

    // Apply Tokyo search result & click Save -> saves Tokyo (never Edinburgh!)
    harness.update(|s, _| {
        s.apply_location_search(LocationSearchResponse {
            results: vec![LocationSearchResult {
                city: "Tokyo, JP".into(),
                label: "Tokyo, Japan".into(),
                name: "Tokyo".into(),
                admin1: "Tokyo".into(),
                country: "Japan".into(),
                country_code: "JP".into(),
                region: "global".into(),
                timezone: "Asia/Tokyo".into(),
                offset: "UTC+09:00".into(),
                latitude: 35.6762,
                longitude: 139.6503,
                population: 13_960_000,
            }],
        });
    });
    harness.step_frames(2);
    assert!(harness.presented("location-candidate-0").is_some());

    harness.click_by_key("location-save-btn");
    let cmds = harness.state_mut().drain_commands();
    assert!(matches!(
        cmds.as_slice(),
        [AppCommand::SaveLocation(LocationSaveRequest::Candidate { city, timezone, .. })]
            if city == "Tokyo, JP" && timezone == "Asia/Tokyo"
    ));

    harness.update(|s, _| {
        s.apply_location_saved(LocationSaveResponse {
            city: "Tokyo, JP".to_string(),
            region: "global".to_string(),
            timezone: "Asia/Tokyo".to_string(),
            offset: "UTC+09:00".to_string(),
            date: "2026-10-10".to_string(),
            theme: EditionKind::Gn,
        });
    });
    assert_eq!(
        harness.state().location.current.city.as_deref(),
        Some("Tokyo, JP")
    );
    assert!(harness.state().clock_is_night);
}

#[test]
fn about_me_extras_birthday_memory_revision_and_pending_edit_lock() {
    let mut harness = make_harness((1280.0, 900.0));
    harness.update(|s, _| {
        if let Some(d) = s.about_me.data.as_mut() {
            d.readonly = false;
            d.profile.birthday.value = "07-15".to_string();
            d.profile.birthday.raw = "07-15".to_string();
            d.profile.birthday.label = "July 15".to_string();
            d.memory.revision = 7;
        }
        s.navigate(AppRoute::AboutMe);
    });
    harness.step_frames(2);
    let _ = harness.state_mut().drain_commands();

    // 1. Extras switches MUST send strictly "true" / "false" (never "on" / "off")!
    harness.update(|s, _| s.toggle_about_me_extra("anime_updates", true));
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::SaveAboutMe(
            gm_core::secondary::AboutMePatchRequest {
                field: "anime_updates".to_string(),
                value: "true".to_string(),
                revision: None,
            }
        )]
    );
    harness.update(|s, _| {
        s.apply_about_me_saved(AboutMePatchResponse {
            field: "anime_updates".to_string(),
            value: "true".to_string(),
            revision: None,
        });
    });
    assert!(
        harness
            .state()
            .about_me
            .data
            .as_ref()
            .unwrap()
            .extras
            .anime_updates
            .enabled
    );

    harness.update(|s, _| s.toggle_about_me_extra("anime_updates", false));
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::SaveAboutMe(
            gm_core::secondary::AboutMePatchRequest {
                field: "anime_updates".to_string(),
                value: "false".to_string(),
                revision: None,
            }
        )]
    );
    harness.update(|s, _| {
        s.apply_about_me_saved(AboutMePatchResponse {
            field: "anime_updates".to_string(),
            value: "false".to_string(),
            revision: None,
        });
    });
    assert!(
        !harness
            .state()
            .about_me
            .data
            .as_ref()
            .unwrap()
            .extras
            .anime_updates
            .enabled
    );

    // 2. Birthday edits use `edit.text` as single source of truth: change "07-15" -> "10-24", then clear -> ""
    harness.click_by_key("about-edit-birthday");
    harness.update(|s, _| {
        s.about_me.active_edit.as_mut().unwrap().text = TextEdit::new("10-24");
    });
    harness.step_frames(1);
    harness.click_by_key("about-save-birthday");
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::SaveAboutMe(
            gm_core::secondary::AboutMePatchRequest {
                field: "birthday".to_string(),
                value: "10-24".to_string(),
                revision: None,
            }
        )]
    );
    harness.update(|s, _| {
        s.apply_about_me_saved(AboutMePatchResponse {
            field: "birthday".to_string(),
            value: "10-24".to_string(),
            revision: None,
        });
    });
    harness.step_frames(1);
    assert_eq!(
        harness
            .state()
            .about_me
            .data
            .as_ref()
            .unwrap()
            .profile
            .birthday
            .value,
        "10-24"
    );

    // Clear birthday to ""
    harness.click_by_key("about-edit-birthday");
    harness.update(|s, _| {
        s.about_me.active_edit.as_mut().unwrap().text = TextEdit::new("");
    });
    harness.step_frames(1);
    harness.click_by_key("about-save-birthday");
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::SaveAboutMe(
            gm_core::secondary::AboutMePatchRequest {
                field: "birthday".to_string(),
                value: String::new(),
                revision: None,
            }
        )]
    );
    harness.update(|s, _| {
        s.apply_about_me_saved(AboutMePatchResponse {
            field: "birthday".to_string(),
            value: String::new(),
            revision: None,
        });
    });
    assert_eq!(
        harness
            .state()
            .about_me
            .data
            .as_ref()
            .unwrap()
            .profile
            .birthday
            .value,
        ""
    );

    // 3. Memory edit captures revision=7 at edit start, sends revision=7 even if background refresh
    // bumps memory.revision to 8, and locks typing while pending!
    let first_mem_field = harness
        .state()
        .about_me
        .data
        .as_ref()
        .unwrap()
        .memory
        .parts
        .first()
        .map(|p| p.field.clone())
        .unwrap_or_else(|| "memory:notes".to_string());
    harness.update(|s, _| {
        s.about_me
            .begin_edit(&first_mem_field, "Initial note", true, Some(500), true);
        // Simulate background refresh advancing server revision from 7 -> 8 while editing!
        s.about_me.data.as_mut().unwrap().memory.revision = 8;
        s.about_me.active_edit.as_mut().unwrap().text = TextEdit::new("Updated note by Sam");
    });
    harness.step_frames(1);
    harness.update(|s, _| s.submit_about_me_edit());

    let cmds = harness.state_mut().drain_commands();
    assert_eq!(
        cmds,
        vec![AppCommand::SaveAboutMe(
            gm_core::secondary::AboutMePatchRequest {
                field: first_mem_field.clone(),
                value: "Updated note by Sam".to_string(),
                revision: Some(7),
            }
        )],
        "memory save must send the revision captured at edit start (7), not bumped background revision (8)"
    );

    // While pending, typing into the input or switching fields MUST be blocked!
    harness.update(|s, _| {
        s.about_me
            .begin_edit("user_name", "Alex", false, None, false);
    });
    assert_eq!(
        harness
            .state()
            .about_me
            .active_edit
            .as_ref()
            .map(|e| e.field.as_str()),
        Some(first_mem_field.as_str()),
        "cannot switch active edit while save is in flight"
    );

    // Failure preserves unsaved edit & unlocks retry
    harness.update(|s, _| s.apply_about_me_failed(&first_mem_field, "Conflict 409"));
    assert_eq!(
        harness
            .state()
            .about_me
            .active_edit
            .as_ref()
            .map(|e| e.text.text.as_str()),
        Some("Updated note by Sam")
    );

    // Switching fields after failure stashes unsaved draft and restores it when returning
    harness.update(|s, _| {
        s.about_me
            .begin_edit("user_name", "Sam", false, None, false);
    });
    assert_eq!(
        harness
            .state()
            .about_me
            .saved_drafts
            .get(&first_mem_field)
            .map(String::as_str),
        Some("Updated note by Sam")
    );
}

#[test]
fn single_command_emission_initialize_lifecycle_offline_editions_and_modal_blocking() {
    let mut harness = make_harness((1280.0, 900.0));

    // 1. Single authoritative AppCommand per user action (zero duplicate commands!)
    harness.update(|s, _| {
        s.schedule.on_mode_selected(ScheduleMode::Day);
    });
    let cmds = harness.state_mut().drain_commands();
    assert_eq!(
        cmds,
        vec![AppCommand::FetchSchedule {
            mode: ScheduleMode::Day,
            offset: 0,
        }]
    );

    harness.update(|s, _| {
        s.handle_briefing_action(BriefingAction::SelectWeekDay {
            date: "2026-10-09".to_string(),
            kind: EditionKind::Gm,
        });
    });
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::FetchEdition {
            date: Some("2026-10-09".to_string()),
            kind: EditionKind::Gm,
        }]
    );

    // 2. Initialize lifecycle: StartInitializeChat + mid-setup bootstrap refresh stays in Chat +
    // initialized=true automatically leaves AppRoute::Initialize!
    let mut uninit_bs: BootstrapResponse =
        serde_json::from_str(BOOTSTRAP_GM_JSON).expect("bootstrap_gm.json");
    uninit_bs.initialized = false;
    harness.update(|s, _| s.apply_bootstrap(uninit_bs.clone()));
    harness.step_frames(2);
    assert_eq!(harness.state().route, AppRoute::Initialize);

    harness.click_by_key("init-start-btn");
    assert_eq!(harness.state().route, AppRoute::Chat);
    assert!(harness.state().initialize_chat_active);
    assert_eq!(
        harness.state_mut().drain_commands(),
        vec![AppCommand::StartInitializeChat]
    );

    // Mid-setup bootstrap refresh (still initialized=false) MUST keep active setup chat open!
    harness.update(|s, _| s.apply_bootstrap(uninit_bs));
    assert_eq!(harness.state().route, AppRoute::Chat);

    // Back on Initialize, once bootstrap.initialized becomes true -> leaves Initialize automatically!
    harness.update(|s, _| {
        s.initialize_chat_active = false;
        s.navigate(AppRoute::Initialize);
    });
    let mut ready_bs: BootstrapResponse =
        serde_json::from_str(BOOTSTRAP_GM_JSON).expect("bootstrap_gm.json");
    ready_bs.initialized = true;
    harness.update(|s, _| s.apply_bootstrap(ready_bs));
    assert_eq!(harness.state().route, AppRoute::Morning);

    // 3. Per-edition Offline snapshots + late non-requested edition dropped!
    let mut snap_gm: OfflineSnapshotResponse =
        serde_json::from_str(OFFLINE_GM_JSON).expect("offline_morning.json");
    snap_gm.kind = EditionKind::Gm;
    let mut snap_gn = snap_gm.clone();
    snap_gn.kind = EditionKind::Gn;

    harness.update(|s, _| s.navigate(AppRoute::Offline(EditionKind::Gm)));
    let _ = harness.state_mut().drain_commands();
    // Late Evening snapshot arrives while Morning was requested -> dropped!
    harness.update(|s, _| s.apply_offline(snap_gn.clone()));
    assert_eq!(harness.state().route, AppRoute::Offline(EditionKind::Gm));

    // Matching Morning snapshot applies cleanly and hides mutating chrome + Quick Chat
    harness.update(|s, _| s.apply_offline(snap_gm));
    harness.step_frames(2);
    harness.assert_a11y_no_horizontal_overflow();
    assert!(harness.presented("top-settings-btn").is_none());
    assert!(harness.presented("top-activity-btn").is_none());
    assert!(harness.presented("top-lang-toggle").is_none());
    assert!(harness.presented("quick-chat-launcher").is_none());
    assert!(harness.presented("top-quick-chat-btn").is_none());
    assert!(harness.presented("briefing-quick-chat-btn").is_none());

    // Switch back online to Morning and test TRUE MODAL blocking on Maintenance 503 & Auth 401!
    harness.update(|s, _| s.navigate(AppRoute::Morning));
    harness.step_frames(2);
    let _ = harness.state_mut().drain_commands();

    let (sched_x, sched_y) = harness
        .find_key("nav-schedule")
        .expect("nav-schedule visible before maintenance");
    let (settings_x, settings_y) = harness
        .find_key("top-settings-btn")
        .expect("top-settings-btn visible before maintenance");

    // Open Maintenance 503 modal -> clicks behind it MUST NOT change route or open Settings!
    harness.update(|s, _| {
        s.apply_api_error(&ApiError::Maintenance {
            retry_after: Some(30),
            message: Some("Deploying update".to_string()),
        });
    });
    harness.step_frames(2);
    assert!(harness.presented("maintenance-overlay").is_some());
    harness.click_point(sched_x, sched_y);
    harness.click_point(settings_x, settings_y);
    assert_eq!(
        harness.state().route,
        AppRoute::Morning,
        "clicks behind Maintenance modal must not navigate!"
    );
    assert_eq!(
        harness.state().overlay,
        ActiveOverlay::None,
        "clicks behind Maintenance modal must not open Settings!"
    );
    harness.click_by_key("maintenance-retry-btn");
    assert!(harness.state().maintenance.is_none());
    assert!(
        harness
            .state_mut()
            .drain_commands()
            .iter()
            .any(|c| matches!(c, AppCommand::FetchBootstrap { .. }))
    );

    // Open Auth 401 modal -> clicks behind it MUST NOT change route or open Settings!
    harness.update(|s, _| s.apply_api_error(&ApiError::Unauthorized));
    harness.step_frames(2);
    assert_eq!(
        harness.state().auth_required,
        Some(AuthPromptKind::Unauthorized)
    );
    assert!(harness.presented("auth-overlay").is_some());
    harness.click_point(sched_x, sched_y);
    harness.click_point(settings_x, settings_y);
    assert_eq!(harness.state().route, AppRoute::Morning);
    assert_eq!(harness.state().overlay, ActiveOverlay::None);

    harness.click_by_key("auth-action-btn");
    assert!(
        harness
            .state_mut()
            .drain_commands()
            .contains(&AppCommand::OpenAuthRoute("/login".to_string()))
    );

    let _ = app_view as fn(&GoodMorningAppState, &mut rune::Cx<GoodMorningAppState>) -> rune::El;
}

#[test]
fn visual_polish_regressions_wrapped_letters_quote_and_accessible_phone_quick_chat() {
    // 1. Weekly Letters intro quote wraps vertically without mid-word clipping on PC and phone
    for (w, h) in [(1280.0_f32, 900.0_f32), (390.0_f32, 844.0_f32)] {
        let mut harness = make_harness((w, h));
        harness.update(|s, _| {
            if let Some(letter) = s
                .letters
                .data
                .as_mut()
                .and_then(|d| d.letter.as_mut())
            {
                letter.opening = "A remarkably calm week with quiet pockets of sunlight, steady coding progress across three milestones, and plenty of room to rest before Monday arrives.".to_string();
            }
            s.navigate(AppRoute::Letters);
        });
        harness.step_frames(3);
        let ([nx, _ny, nw, nh], _alpha) = harness
            .presented("letter-opening-note")
            .expect("letter-opening-note should be presented");
        assert!(
            nh > 44.0,
            "letter-opening-note at {w}x{h} must wrap onto multiple lines (got height={nh})"
        );
        assert!(
            nx + nw <= w + 1.0,
            "letter-opening-note at {w}x{h} must not clip past right edge"
        );
        harness.assert_a11y_no_horizontal_overflow();
    }

    // 2. Phone Quick Chat orb is accessible as Role::Button("Ask Aria"), and opening Quick Chat
    // hides all floating Briefing/Schedule pills; Phone "More" tab reaches Letters/AboutMe/Activity.
    let mut phone = make_harness((390.0, 844.0));
    phone.update(|s, _| {
        s.morning.set_reading_progress(0.25);
    });
    phone.step_frames(2);
    assert!(phone.presented("top-lang-toggle").is_none());
    assert!(
        phone.presented("top-quick-chat-btn").is_some(),
        "Phone header should dock the secretary button"
    );
    assert!(
        phone
            .runtime()
            .accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == rune::a11y::Role::Button && n.label() == Some("Ask Aria")),
        "Phone Quick Chat orb must be exposed as interactive Button labelled 'Ask Aria'"
    );

    // Opening Quick Chat hides all floating Briefing pills (no pale sliver peeking behind drawer)
    phone.click_by_key("top-quick-chat-btn");
    phone.step_frames(2);
    assert!(phone.state().is_quick_chat_open());
    assert!(
        phone.presented("top-quick-chat-btn").is_none(),
        "docked Quick Chat button must hide cleanly when Quick Chat drawer opens"
    );
    assert!(phone.presented("briefing-mobile-sections-fab").is_none());
    phone.press_key(Key::Escape);
    phone.step_frames(2);
    assert!(!phone.state().is_quick_chat_open());

    // Phone "More" tab opens drawer with 1-tap access to Weekly letters, About me, and Location
    // (Activity lives solely in the floating Activity window, never in top bar or More drawer).
    phone.click_by_key("nav-more");
    phone.step_frames(2);
    assert!(phone.state().phone_more_open);
    assert!(phone.presented("phone-more-letters").is_some());
    assert!(phone.presented("phone-more-about-me").is_some());
    assert!(phone.presented("phone-more-activity").is_none());
    assert!(phone.presented("top-activity-btn").is_none());
    assert!(phone.presented("floating-activity-restore").is_none());
    phone.click_by_key("phone-more-letters");
    phone.step_frames(2);
    assert_eq!(phone.state().route, AppRoute::Letters);
    assert!(!phone.state().phone_more_open);
    phone.assert_a11y_no_horizontal_overflow();

    // Desktop (`>= 760pt`) clears stale `phone_more_open` and never suppresses floating Quick Chat.
    let mut desktop = make_harness((1280.0, 900.0));
    desktop.update(|s, _| {
        s.phone_more_open = true;
    });
    desktop.step_frames(3);
    assert!(
        !desktop.state().phone_more_open,
        "desktop viewport layout must clear stale phone_more_open"
    );
    assert!(
        desktop.presented("top-quick-chat-btn").is_some(),
        "stale phone_more_open must never suppress Quick Chat at desktop viewport widths"
    );

    // Mid-width desktop (`760..1020pt`) exposes Letters and About me via `nav-desktop-more`.
    let mut mid = make_harness((840.0, 720.0));
    mid.step_frames(2);
    assert!(mid.presented("nav-desktop-more").is_some());
    mid.click_by_key("nav-desktop-more");
    mid.step_frames(2);
    assert!(mid.presented("desktop-more-letters").is_some());
    assert!(mid.presented("desktop-more-about-me").is_some());
    mid.click_by_key("desktop-more-letters");
    mid.step_frames(2);
    assert_eq!(mid.state().route, AppRoute::Letters);
    assert!(!mid.state().desktop_more_open);

    // HTTP 401 overlay hides the Dismiss button so unauthenticated users cannot dismiss it.
    mid.update(|s, _| s.apply_api_error(&gm_core::client::ApiError::Unauthorized));
    mid.step_frames(2);
    assert!(mid.presented("auth-action-btn").is_some());
    assert!(
        mid.presented("auth-dismiss-btn").is_none(),
        "HTTP 401 modal must hide Dismiss button"
    );
}

#[test]
fn desk_apng_pauses_when_scrolled_offscreen_on_inactive_route_hidden_or_reduced_motion() {
    let mut state = GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);

    // Visible at top of Morning Briefing (even when partially scrolled on a short briefing!).
    assert!(state.should_play_desk_animation(false));
    state.morning.set_reading_progress(0.25);
    assert!(
        state.should_play_desk_animation(false),
        "short briefing scrolled slightly must NOT freeze APNG while hero still intersects viewport"
    );

    // Pauses as soon as IntersectionObserver reports the hero left the viewport.
    state.morning.set_desk_hero_visible(false);
    assert!(!state.should_play_desk_animation(false));

    // Resumes smoothly when scrolled back into view.
    state.morning.set_desk_hero_visible(true);
    assert!(state.should_play_desk_animation(false));

    // Pauses when document is hidden (`document.hidden`).
    state.host_visible = false;
    assert!(!state.should_play_desk_animation(false));
    state.host_visible = true;
    assert!(state.should_play_desk_animation(false));

    // Pauses on non-desk routes (Schedule, Letters, AboutMe).
    state.navigate(AppRoute::Schedule);
    assert!(!state.should_play_desk_animation(false));

    // Opening an empty Quick Chat drawer allows its empty-state desk illustration to animate!
    state.open_quick_chat(None);
    assert!(state.should_play_desk_animation(false));
    state.close_quick_chat();
    assert!(!state.should_play_desk_animation(false));

    // Pauses when a modal overlay covers Morning Briefing.
    state.navigate(AppRoute::Morning);
    assert!(state.should_play_desk_animation(false));
    state.open_settings();
    assert!(!state.should_play_desk_animation(false));
    state.close_overlay();
    assert!(state.should_play_desk_animation(false));

    // Reduced motion (`prefers_reduced_motion` OR `Cx::is_reduced_motion()` via
    // `sync_system_reduced_motion`) keeps desk animation paused across route switches & polls!
    state.sync_system_reduced_motion(true);
    assert!(!state.should_play_desk_animation(false));
    state.navigate(AppRoute::Evening);
    assert!(!state.should_play_desk_animation(false));
    state.sync_system_reduced_motion(false);
    state.set_reduced_motion(true);
    assert!(!state.should_play_desk_animation(false));
}

#[test]
fn patch_notes_lazy_fetches_defers_mark_seen_until_loaded_and_caches_after_apply() {
    let mut state = GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
    state.patch_notes.document.notes.clear();
    state.patch_notes.selected_version = None;
    state.patch_notes.release_status.latest = Some("0.89.0".to_string());
    state.patch_notes.release_status.seen_enabled = true;
    state.patch_notes.release_status.has_unseen = true;
    let _ = state.drain_commands();

    // Opening empty patch notes queues FetchReleaseInfo and DEFERS MarkReleaseSeen so a failed
    // fetch never erases the unread badge.
    state.open_patch_notes();
    assert!(state.patch_notes.loading);
    assert!(state.patch_notes.release_status.has_unseen);
    let cmds = state.drain_commands();
    assert!(
        cmds.contains(&AppCommand::FetchReleaseInfo),
        "opening empty patch notes must emit AppCommand::FetchReleaseInfo: {cmds:?}"
    );
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, AppCommand::MarkReleaseSeen { .. })),
        "MarkReleaseSeen must be deferred until /api/release succeeds: {cmds:?}"
    );

    // A failed fetch preserves the unread badge.
    state.apply_release_info_failed("offline");
    assert!(!state.patch_notes.loading);
    assert!(state.patch_notes.release_status.has_unseen);

    // Successful `/api/release` response caches notes, clears loading, and emits MarkReleaseSeen!
    let resp = gm_core::secondary::ReleaseInfoResponse {
        version: "0.89.0".to_string(),
        release: Some("0.89.0".to_string()),
        note: None,
        notes: vec![gm_core::secondary::PatchNoteEntry {
            version: "0.89.0".to_string(),
            date: "2026-10-13".to_string(),
            author: "GoodMorning".to_string(),
            title_en: "Faster web load".to_string(),
            title_zh: "更快的网页加载".to_string(),
            commits: vec![],
            changes: vec![],
        }],
    };
    state.apply_release_info(resp);
    assert!(!state.patch_notes.loading);
    assert!(!state.patch_notes.release_status.has_unseen);
    assert_eq!(state.patch_notes.document.notes.len(), 1);
    assert_eq!(
        state.patch_notes.selected_version.as_deref(),
        Some("0.89.0")
    );
    let seen_cmds = state.drain_commands();
    assert!(
        seen_cmds.contains(&AppCommand::MarkReleaseSeen {
            version: "0.89.0".to_string()
        }),
        "MarkReleaseSeen must fire once /api/release loads while modal is open: {seen_cmds:?}"
    );

    // Closing and reopening uses cached notes without re-fetching `/api/release`.
    state.close_overlay();
    state.open_patch_notes();
    let cmds2 = state.drain_commands();
    assert!(!cmds2.contains(&AppCommand::FetchReleaseInfo));
}

#[test]
fn route_switch_unmounts_outgoing_route_immediately_without_ghost_frame() {
    let spec = build_app_spec(
        "GoodMorning Motion Test",
        (411.0, 914.0),
        GoodMorningAppState::default,
    );
    let app = App::new(spec).init(|| {
        let mut s = populated_state();
        s.set_reduced_motion(false);
        s
    });
    let mut harness = UiTestHarness::layout_only(
        app,
        HarnessConfig::default()
            .size(411.0, 914.0)
            .scale(2.625)
            .reduced_motion(false),
    );
    harness.step_frames(3);
    assert!(harness.presented("route-morning").is_some());

    let transitions = [
        (
            "nav-evening",
            AppRoute::Evening,
            "route-morning",
            "route-evening",
        ),
        (
            "nav-schedule",
            AppRoute::Schedule,
            "route-evening",
            "route-schedule",
        ),
        ("nav-chat", AppRoute::Chat, "route-schedule", "route-chat"),
        (
            "nav-morning",
            AppRoute::Morning,
            "route-chat",
            "route-morning",
        ),
    ];

    for (nav_btn, next_route, old_key, new_key) in transitions {
        // Settle the current route completely before clicking the next tab, matching real user taps.
        harness.step_frames(30);
        harness.click_by_key(nav_btn);
        assert_eq!(harness.state().route, next_route);
        // `click_by_key` advances 1 frame (16.7ms): the outgoing route must already be unmounted
        // with zero ghosting elements on top of the incoming route.
        assert!(
            harness.presented(old_key).is_none(),
            "outgoing route {old_key:?} must unmount immediately with zero ghost frame when switching to {next_route:?} (got {:?})",
            harness.presented(old_key)
        );
        let exiting_keys: Vec<_> = harness
            .runtime()
            .elements()
            .into_iter()
            .filter(|e| e.exiting)
            .map(|e| e.key)
            .collect();
        assert!(
            exiting_keys.is_empty(),
            "switching to {next_route:?} must leave zero exiting ghost elements (got {exiting_keys:?})"
        );
        assert!(
            harness.presented(new_key).is_some(),
            "incoming route {new_key:?} must be mounted immediately"
        );
        // Settle the entrance spring (0.30s) and verify the incoming route lands flush at x = 0.0.
        harness.step_frames(40);
        let (settled_rect, settled_alpha) = harness
            .presented(new_key)
            .expect("settled incoming route presented");
        assert!(
            settled_rect[0].abs() < 0.5 && (settled_alpha - 1.0).abs() < 0.01,
            "incoming route {new_key:?} must settle flush at x=0, alpha=1 (got rect={settled_rect:?}, alpha={settled_alpha})"
        );
    }
}

#[test]
fn phone_morning_briefing_touch_swipe_scrolls_smoothly() {
    let spec = build_app_spec(
        "GoodMorning Touch Scroll Test",
        (411.0, 914.0),
        GoodMorningAppState::default,
    );
    let app = App::new(spec).init(|| {
        let mut s = populated_state();
        s.set_reduced_motion(false);
        s
    });
    let mut harness = UiTestHarness::layout_only(
        app,
        HarnessConfig::default()
            .size(411.0, 914.0)
            .scale(2.625)
            .reduced_motion(false),
    );
    harness.step_frames(3);

    let before_anchor_y = harness
        .presented("briefing-anchor-bar")
        .expect("briefing-anchor-bar visible before swipe")
        .0[1];

    // Mirror `adb shell input swipe 540 1550 540 500 900` on 1080x2400 @ 420dpi (scale=2.625)
    let x = 540.0 / 2.625;
    let y0 = 1550.0 / 2.625;
    let y1 = 500.0 / 2.625;
    let steps = 18;
    harness
        .runtime_mut()
        .touch(1, TouchPhase::Started, x, y0, 1.0);
    harness.step_frames(1);
    for i in 1..=steps {
        let frac = i as f32 / steps as f32;
        let y = y0 + (y1 - y0) * frac;
        let t = 1.0 + 0.9 * f64::from(frac);
        harness.runtime_mut().touch(1, TouchPhase::Moved, x, y, t);
        harness.step_frames(1);
    }
    harness
        .runtime_mut()
        .touch(1, TouchPhase::Ended, x, y1, 1.92);
    harness.step_frames(10);

    let after_anchor_y = harness
        .presented("briefing-anchor-bar")
        .expect("briefing-anchor-bar tracked after swipe")
        .0[1];
    assert!(
        after_anchor_y < before_anchor_y - 200.0,
        "touch swipe must move content upward (before={before_anchor_y}, after={after_anchor_y})"
    );
    assert!(
        harness.state().morning.reading_progress > 0.05,
        "touch swipe on phone Morning Briefing must scroll briefing-scroll (got progress={})",
        harness.state().morning.reading_progress
    );

    // Open Settings via touch tap, tap Pixel toggle via touch, and verify Escape/Back dismisses it!
    let (sx, sy) = harness
        .find_key("top-settings-btn")
        .expect("top-settings-btn");
    harness
        .runtime_mut()
        .touch(2, TouchPhase::Started, sx, sy, 3.0);
    harness.step_frames(1);
    harness
        .runtime_mut()
        .touch(2, TouchPhase::Ended, sx, sy, 3.05);
    harness.step_frames(15);
    assert_eq!(harness.state().overlay, ActiveOverlay::Settings);

    let (px, py) = harness
        .find_key("settings-style-control-1")
        .expect("settings-style-control-1");
    harness
        .runtime_mut()
        .touch(3, TouchPhase::Started, px, py, 4.0);
    harness.step_frames(1);
    harness
        .runtime_mut()
        .touch(3, TouchPhase::Ended, px, py, 4.05);
    harness.step_frames(5);
    assert_eq!(
        harness.state().appearance.style,
        StyleKind::Pixel,
        "touch tap on Pixel segment in Settings modal must switch style to Pixel"
    );
}

#[test]
fn tabbed_full_settings_modal_hosted_all_four_tabs_avatar_push_phones_and_widgets() {
    // 1. Standalone Android exposes Appearance + Notifications + Account (no Phones tab)
    let mut android_local = populated_state();
    android_local.settings.is_android_host = true;
    assert_eq!(
        android_local.visible_settings_tabs(),
        vec![
            SettingsTab::Appearance,
            SettingsTab::Notifications,
            SettingsTab::Account,
        ]
    );

    // 2. Hosted mode with linked phone exposes all 4 tabs and zero overflow on Phone & Desktop
    for &(w, h) in &[(1440.0, 900.0), (390.0, 844.0)] {
        let mut harness = make_harness((w, h));
        harness.update(|s, _| {
            if let Some(bs) = s.bootstrap.as_mut() {
                bs.gateway.hosted = true;
                bs.gateway.can_change_password = true;
                bs.gateway.can_logout = true;
                bs.gateway.push.enabled = true;
                bs.gateway.push.public_key = Some("BPubKeyTest".into());
            }
            s.set_device_id(Some("fedcba9876543210".into()));
            s.set_current_push_device_id(Some("0123456789abcdef".into()));
            s.settings.push_enabled = true;
            s.settings.confirmed_push_enabled = true;
            s.apply_push_overview(PushOverviewResponse {
                public_key: "BPubKeyTest".into(),
                devices: vec![PushDeviceItem {
                    id: "0123456789abcdef".into(),
                    label: "Chrome on Linux".into(),
                    created: Some(1_728_518_400.0),
                    linked: false,
                    settings: PushNotificationSettings::default(),
                }],
                links: vec![AppLinkItem {
                    id: "fedcba9876543210".into(),
                    label: "Pixel 9".into(),
                    created: Some(1_728_518_500.0),
                    used: Some(1_728_522_000.0),
                    notifies: true,
                    settings: PushNotificationSettings::default(),
                    appearance: None,
                    widgets: WidgetTheme::Clock,
                }],
            });
            let _ = s.drain_commands();
        });

        harness.click_by_key("top-settings-btn");
        assert_eq!(harness.state().overlay, ActiveOverlay::Settings);
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::FetchSettingsOverview]
        );

        // All 4 tabs visible
        for key in [
            "settings-tab-appearance",
            "settings-tab-notifications",
            "settings-tab-phones",
            "settings-tab-account",
        ] {
            assert!(harness.presented(key).is_some(), "{key} missing at {w}x{h}");
        }

        // Tab 1: Appearance + Android Widget Theme
        harness.assert_a11y_no_horizontal_overflow();
        assert!(harness.presented("settings-widget-theme-section").is_some());
        harness.update(|s, _| s.select_widget_theme(WidgetTheme::Night));
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::SaveWidgetTheme {
                link_id: "fedcba9876543210".into(),
                theme: WidgetTheme::Night,
            }]
        );
        harness.update(|s, _| s.apply_widget_theme_saved(WidgetTheme::Night));
        assert_eq!(harness.state().settings.widget_theme, WidgetTheme::Night);

        // Tab 2: Notifications (toggles, lead time, reminder times, device removal)
        harness.click_by_key("settings-tab-notifications");
        assert_eq!(
            harness.state().settings.active_tab,
            SettingsTab::Notifications
        );
        harness.assert_a11y_no_horizontal_overflow();
        harness.click_by_key("settings-notify-lead-30");
        let lead_cmds = harness.state_mut().drain_commands();
        assert!(matches!(
            lead_cmds.as_slice(),
            [AppCommand::SavePushSettings {
                target: PushTarget::Device(id),
                settings,
            }] if id == "0123456789abcdef" && settings.lead == 30
        ));
        harness.update(|s, _| {
            let mut next = s.settings.push_settings.clone();
            next.lead = 30;
            s.apply_push_settings_saved(&PushTarget::Device("0123456789abcdef".into()), next);
        });

        harness.update(|s, _| {
            s.settings.gm_time_edit = TextEdit::new("08:15");
            s.settings.gn_time_edit = TextEdit::new("22:00");
            s.save_push_reminder_times();
        });
        let time_cmds = harness.state_mut().drain_commands();
        assert!(matches!(
            time_cmds.as_slice(),
            [AppCommand::SavePushSettings { settings, .. }]
                if settings.gm_time == "08:15" && settings.gn_time == "22:00"
        ));

        harness.update(|s, _| {
            s.apply_push_settings_failed("Transient error");
            s.remove_push_device(PushTarget::Link("fedcba9876543210".into()));
        });
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::RemovePushDevice {
                target: PushTarget::Link("fedcba9876543210".into()),
                is_current: false,
            }]
        );
        harness.update(|s, _| s.apply_push_device_removed(Some("Pixel 9")));

        // Tab 3: Phones (link + unlink)
        harness.click_by_key("settings-tab-phones");
        assert_eq!(harness.state().settings.active_tab, SettingsTab::Phones);
        harness.assert_a11y_no_horizontal_overflow();
        harness.update(|s, _| {
            s.settings.phone_code_edit = TextEdit::new("abcd2345");
            s.submit_link_phone();
        });
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::LinkPhone {
                code: "ABCD-2345".into(),
            }]
        );
        harness.update(|s, _| {
            s.apply_phone_link_failed("Code expired");
            s.unlink_phone("fedcba9876543210");
        });
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::UnlinkPhone {
                id: "fedcba9876543210".into(),
            }]
        );
        harness.update(|s, _| s.apply_phone_unlinked(Vec::new()));

        // Tab 4: Account (avatar selection + upload + hosted password/sign-out)
        harness.click_by_key("settings-tab-account");
        assert_eq!(harness.state().settings.active_tab, SettingsTab::Account);
        harness.assert_a11y_no_horizontal_overflow();
        assert!(harness.presented("settings-avatar-f1").is_some());
        assert!(harness.presented("settings-avatar-m2").is_some());
        assert!(harness.presented("settings-change-password-btn").is_some());
        assert!(harness.presented("settings-sign-out-btn").is_some());

        harness.click_by_key("settings-avatar-m2");
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::SelectAvatar("m2".into())]
        );
        harness.update(|s, _| s.apply_avatar_saved("m2".into()));
        harness.step_frames(1);
        assert_eq!(harness.state().settings.avatar_id, "m2");

        harness.click_by_key("settings-avatar-upload-profile");
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::PickAvatarUpload {
                variant: AvatarUploadVariant::Profile,
            }]
        );

        harness.click_by_key("settings-change-password-btn");
        assert_eq!(
            harness.state_mut().drain_commands(),
            vec![AppCommand::OpenAuthRoute("/password".into())]
        );
    }
}

#[test]
fn settings_unmatched_push_device_cannot_edit_other_devices_or_assume_enabled() {
    let mut harness = make_harness((390.0, 844.0));
    harness.update(|s, _| {
        let mut bs: BootstrapResponse = serde_json::from_str(BOOTSTRAP_GM_JSON).unwrap();
        bs.gateway.hosted = true;
        // Server-wide VAPID is enabled, NOT this browser!
        bs.gateway.push.enabled = true;
        bs.gateway.push.public_key = Some("BPubKeyVapid".into());
        s.apply_bootstrap(bs);
        assert!(
            !s.settings.push_enabled,
            "bootstrap gateway.push.enabled must NOT mark current browser subscribed"
        );
        // Server knows other devices, none matching this browser or phone.
        s.set_device_id(Some("9999999999999999".into()));
        s.set_current_push_device_id(Some("8888888888888888".into()));
        s.apply_push_overview(PushOverviewResponse {
            public_key: "BPubKeyVapid".into(),
            devices: vec![PushDeviceItem {
                id: "0123456789abcdef".into(),
                label: "Other Browser".into(),
                created: Some(1_728_518_400.0),
                linked: false,
                settings: PushNotificationSettings::default(),
            }],
            links: vec![AppLinkItem {
                id: "fedcba9876543210".into(),
                label: "Other Phone".into(),
                created: Some(1_728_518_500.0),
                used: Some(1_728_522_000.0),
                notifies: true,
                settings: PushNotificationSettings::default(),
                appearance: None,
                widgets: WidgetTheme::Clock,
            }],
        });
        assert_eq!(
            s.current_push_target(),
            None,
            "unmatched device/phone must never fall back to another registered browser"
        );
        assert!(
            !s.settings.push_enabled,
            "unmatched device must stay push_enabled == false"
        );
        assert!(
            s.active_linked_phone().is_none(),
            "device_id not in links must not expose active_linked_phone"
        );
        let _ = s.drain_commands();
    });

    // Open Settings -> Appearance: Widget theme must be hidden because device_id is not in links.
    harness.click_by_key("top-settings-btn");
    let _ = harness.state_mut().drain_commands();
    assert!(
        harness.presented("settings-widget-theme-section").is_none(),
        "widget theme must not render when device_id is not in account links"
    );
    harness.update(|s, _| s.select_widget_theme(WidgetTheme::Night));
    assert!(
        harness.state_mut().drain_commands().is_empty(),
        "unlinked device must not emit SaveWidgetTheme"
    );

    // Switch to Notifications: detailed preferences must not render & mutation helpers must be no-ops.
    harness.click_by_key("settings-tab-notifications");
    assert!(
        harness.presented("settings-notify-lead-15").is_none(),
        "detailed notification prefs must not render when current_push_target is None"
    );
    harness.update(|s, _| {
        s.toggle_push_kind("briefing");
        s.set_push_lead(30);
        s.save_push_reminder_times();
    });
    assert!(
        harness.state_mut().drain_commands().is_empty(),
        "unmatched device must never emit SavePushSettings targeting another device"
    );
}

#[test]
fn settings_dirty_reminders_serialized_avatars_and_overview_upload_race_guards() {
    let mut state = populated_state();
    if let Some(bs) = state.bootstrap.as_mut() {
        bs.gateway.hosted = true;
    }
    state.set_current_push_device_id(Some("0123456789abcdef".into()));
    state.apply_push_overview(PushOverviewResponse {
        public_key: "BPubKey".into(),
        devices: vec![PushDeviceItem {
            id: "0123456789abcdef".into(),
            label: "This Browser".into(),
            created: None,
            linked: false,
            settings: PushNotificationSettings {
                briefing: true,
                waiting: true,
                chat: true,
                events: true,
                lead: 15,
                gm: true,
                gm_time: "08:00".into(),
                gn: true,
                gn_time: "21:00".into(),
            },
        }],
        links: Vec::new(),
    });
    let _ = state.drain_commands();

    // 1. Dirty reminder time edit survives switch flips, save receipts, and late push overviews.
    state.settings.gm_time_edit = TextEdit::new("08:45");
    assert!(state.settings.has_unsaved_reminder_times());
    state.toggle_push_kind("chat");
    let cmds = state.drain_commands();
    assert!(matches!(
        cmds.as_slice(),
        [AppCommand::SavePushSettings { settings, .. }]
            if !settings.chat && settings.gm_time == "08:00"
    ));
    let mut saved = state.settings.push_settings.clone();
    saved.chat = false;
    state.apply_push_settings_saved(&PushTarget::Device("0123456789abcdef".into()), saved);
    assert_eq!(
        state.settings.gm_time_edit.text, "08:45",
        "unsaved gm_time edit must not be clobbered by switch save"
    );
    assert!(state.settings.has_unsaved_reminder_times());

    // Late /api/push overview must also preserve the unsaved time edit.
    state.apply_push_overview(PushOverviewResponse {
        public_key: "BPubKey".into(),
        devices: vec![PushDeviceItem {
            id: "0123456789abcdef".into(),
            label: "This Browser".into(),
            created: None,
            linked: false,
            settings: PushNotificationSettings {
                gm_time: "08:00".into(),
                gn_time: "21:00".into(),
                ..PushNotificationSettings::default()
            },
        }],
        links: Vec::new(),
    });
    assert_eq!(
        state.settings.gm_time_edit.text, "08:45",
        "late /api/push overview must not overwrite dirty gm_time edit"
    );

    // 2. Rapid avatar selections serialize: only first is sent immediately, latest queued wins.
    state.select_avatar("f2");
    state.select_avatar("m1");
    state.select_avatar("m2");
    assert_eq!(
        state.drain_commands(),
        vec![AppCommand::SelectAvatar("f2".into())],
        "only one SelectAvatar should be in flight at once"
    );
    assert!(state.settings.avatar_pending);
    assert_eq!(state.settings.avatar_id, "m2");

    state.apply_avatar_saved("f2".into());
    assert_eq!(
        state.drain_commands(),
        vec![AppCommand::SelectAvatar("m2".into())],
        "completing first selection must flush latest queued selection"
    );
    assert!(state.settings.avatar_pending);

    state.apply_avatar_saved("m2".into());
    assert!(state.drain_commands().is_empty());
    assert!(!state.settings.avatar_pending);
    assert_eq!(state.settings.avatar_id, "m2");

    // 3. Reopening Settings mid-upload (apply_avatar_overview) must NOT clear uploading state.
    state.mark_avatar_uploading();
    assert!(state.settings.avatar_uploading);
    state.apply_avatar_overview(AvatarSettingsResponse {
        avatar: "m2".into(),
        avatars: vec![AvatarOption {
            id: "f1".into(),
            night: None,
            day: None,
            night_animated: None,
            day_animated: None,
            profile: None,
        }],
    });
    assert!(
        state.settings.avatar_uploading,
        "overview refresh must not prematurely clear in-flight upload flag"
    );
    assert!(
        state
            .settings
            .avatar_feedback
            .as_ref()
            .map(|(m, _)| m.as_str())
            != Some("Avatar uploaded."),
        "overview refresh must not show 'Avatar uploaded.'"
    );

    state.apply_avatar_upload_complete(AvatarSettingsResponse {
        avatar: "custom".into(),
        avatars: vec![AvatarOption {
            id: "custom".into(),
            night: Some("/api/avatar/image/a.png".into()),
            day: Some("/api/avatar/image/b.png".into()),
            night_animated: None,
            day_animated: None,
            profile: Some("/api/avatar/image/c.png".into()),
        }],
    });
    assert!(!state.settings.avatar_uploading);
    assert_eq!(state.settings.avatar_id, "custom");
    assert!(state.settings.avatar_feedback.is_some());
}

#[test]
fn settings_link_query_prefill_custom_avatar_propagation_and_signout_cleanup() {
    // 1. ?link=CODE before bootstrap defers until hosted bootstrap, then opens Phones prefilled.
    let mut state = GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
    state.open_phone_link_code("abcd2345");
    assert_eq!(state.overlay, ActiveOverlay::None);
    assert!(state.drain_commands().is_empty());

    let mut bs: BootstrapResponse = serde_json::from_str(BOOTSTRAP_GM_JSON).unwrap();
    bs.gateway.hosted = true;
    state.apply_bootstrap(bs);
    assert_eq!(state.overlay, ActiveOverlay::Settings);
    assert_eq!(state.settings.active_tab, SettingsTab::Phones);
    assert_eq!(state.settings.phone_code_edit.text, "ABCD-2345");
    let cmds = state.drain_commands();
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, AppCommand::LinkPhone { .. })),
        "?link=CODE must prefill only and require explicit user tap to confirm"
    );

    // 2. Custom avatar propagation + preset reset + sign-out cleanup.
    let mut harness = make_harness((390.0, 844.0));
    harness.update(|s, _| {
        let reg = s.assets.as_ref().expect("asset registry");
        let img = reg.cache.load_scaled(
            std::sync::Arc::<[u8]>::from(gm_ui::assets::bundled::PORTRAIT_F2),
            128.0,
            2.0,
        );
        s.settings.avatar_id = "custom".into();
        s.set_custom_avatar_images(
            Some(img.clone()),
            Some(img.clone()),
            Some(img),
            (
                Some("/api/avatar/image/day.png".into()),
                Some("/api/avatar/image/night.png".into()),
                Some("/api/avatar/image/profile.png".into()),
            ),
        );
        assert!(s.chat.custom_avatar_image.is_some());
        assert!(s.chat.custom_desk_day.is_some());
        assert!(s.morning.custom_avatar_profile.is_some());
        assert!(s.morning.custom_desk_image.is_some());
        assert!(s.evening.custom_desk_image.is_some());
        assert!(s.schedule.custom_avatar_profile.is_some());

        // Switching back to a preset clears active view custom images while keeping preview.
        s.apply_avatar_saved("f1".into());
        assert!(s.chat.custom_avatar_image.is_none());
        assert!(s.morning.custom_desk_image.is_none());
        assert!(s.schedule.custom_avatar_profile.is_none());
        assert!(s.settings.custom_avatar_profile.is_some());

        // Sign-out / 401 wipes account session state cleanly.
        s.set_device_id(Some("fedcba9876543210".into()));
        s.settings.app_links = vec![AppLinkItem {
            id: "fedcba9876543210".into(),
            label: "Pixel 9".into(),
            created: None,
            used: None,
            notifies: true,
            settings: PushNotificationSettings::default(),
            appearance: None,
            widgets: WidgetTheme::Clock,
        }];
        s.apply_api_error(&ApiError::Unauthorized);
        assert!(s.settings.device_id.is_none());
        assert!(s.settings.app_links.is_empty());
        assert!(s.settings.push_devices.is_empty());
        assert!(s.settings.custom_avatar_profile.is_none());
        assert!(s.settings.custom_avatar_day.is_none());
        assert!(s.settings.custom_avatar_night.is_none());
    });
}

#[test]
fn settings_phone_360_and_390_pixel_and_soft_zero_overflow_all_four_tabs() {
    for &(style, w, h) in &[
        (StyleKind::Pixel, 390.0, 844.0),
        (StyleKind::Pixel, 360.0, 800.0),
        (StyleKind::Soft, 360.0, 800.0),
    ] {
        let mut harness = make_harness((w, h));
        harness.update(|s, _| {
            s.appearance.style = style;
            if let Some(bs) = s.bootstrap.as_mut() {
                bs.gateway.hosted = true;
                bs.gateway.can_change_password = true;
                bs.gateway.can_logout = true;
                bs.gateway.push.enabled = true;
                bs.gateway.push.public_key = Some("BPubKeyTest".into());
            }
            s.set_device_id(Some("fedcba9876543210".into()));
            s.set_current_push_device_id(Some("0123456789abcdef".into()));
            s.apply_push_overview(PushOverviewResponse {
                public_key: "BPubKeyTest".into(),
                devices: vec![PushDeviceItem {
                    id: "0123456789abcdef".into(),
                    label: "Chrome on Linux".into(),
                    created: Some(1_728_518_400.0),
                    linked: false,
                    settings: PushNotificationSettings::default(),
                }],
                links: vec![AppLinkItem {
                    id: "fedcba9876543210".into(),
                    label: "Pixel 9 Pro".into(),
                    created: Some(1_728_518_500.0),
                    used: Some(1_728_522_000.0),
                    notifies: true,
                    settings: PushNotificationSettings::default(),
                    appearance: None,
                    widgets: WidgetTheme::Clock,
                }],
            });
            s.overlay = ActiveOverlay::Settings;
            let _ = s.drain_commands();
        });

        for tab in [
            SettingsTab::Appearance,
            SettingsTab::Notifications,
            SettingsTab::Phones,
            SettingsTab::Account,
        ] {
            harness.update(|s, _| s.select_settings_tab(tab));
            harness.step_frames(3);
            harness.assert_a11y_no_horizontal_overflow();
        }
    }
}

#[test]
fn settings_appearance_peeks_at_night_schemes_and_shows_its_scrollbar() {
    for (w, hh) in [
        (360.0, 780.0),
        (390.0, 844.0),
        (1280.0, 900.0),
        (1440.0, 1000.0),
    ] {
        for style in [StyleKind::Soft, StyleKind::Pixel] {
            let mut h = make_harness((w, hh));
            h.update(|s, _| {
                s.appearance = Appearance::new(style, DayScheme::Warm, NightScheme::Starry);
                s.overlay = ActiveOverlay::Settings;
                s.select_settings_tab(SettingsTab::Appearance);
            });
            h.step_frames(4);
            let body = h.presented("settings-modal-scroll").expect("body").0;
            let sheet = h.presented("settings-modal").expect("sheet").0;
            assert!(body[1] + body[3] <= sheet[1] + sheet[3], "{w} {style:?}");
            let night = h.presented("settings-night-schemes").expect("night").0;
            let peek = body[1] + body[3] - night[1];
            // Readable heading above the 28pt bottom fade.
            assert!(
                peek >= 44.0,
                "{w}x{hh} {style:?}: night heading peeks {peek}pt"
            );
            let (thumb, opacity) = h
                .presented("settings-modal-scroll-scrollbar-thumb")
                .expect("scrollbar");
            assert!(opacity > 0.99 && thumb[3] >= 40.0);
            assert!(
                thumb[0] + thumb[2] <= sheet[0] + sheet[2],
                "{w} {style:?}: scrollbar inside the sheet"
            );
        }
    }
}

#[test]
fn phone_header_fits_docked_secretary_beside_title_at_360pt() {
    for style in [StyleKind::Soft, StyleKind::Pixel] {
        for language in [Locale::En, Locale::ZhCn] {
            let mut h = make_harness((360.0, 780.0));
            h.update(|s, _| {
                s.appearance = Appearance::new(style, DayScheme::Warm, NightScheme::Starry);
                s.locale = language;
            });
            h.step_frames(3);
            let title = h.presented("gm-phone-brand-box").expect("brand").0;
            let chat = h.presented("top-quick-chat-btn").expect("docked chat").0;
            let news = h.presented("top-whats-new-btn").expect("what's new").0;
            let settings = h.presented("top-settings-btn").expect("settings").0;
            assert!(title[0] + title[2] + 4.0 <= chat[0], "{title:?} {chat:?}");
            assert!(chat[0] + chat[2] <= news[0], "{chat:?} {news:?}");
            assert!(news[0] + news[2] <= settings[0], "{news:?} {settings:?}");
            assert!(
                settings[0] + settings[2] <= 360.0 - 16.0 + 0.5,
                "{settings:?}"
            );
            h.assert_a11y_no_horizontal_overflow();
        }
    }
}

#[test]
fn wave_2c_masthead_height_nav_alignment_and_zero_phantom_scrollbars() {
    let mut harness = make_harness((1280.0, 720.0));
    harness.update(|s, _| {
        s.appearance = Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry);
        if let Some(bs) = s.bootstrap.as_mut() {
            bs.gateway.hosted = true;
            bs.gateway.push.enabled = true;
            bs.gateway.push.public_key = Some("BPubKeyTest".into());
        }
        s.set_device_id(Some("fedcba9876543210".into()));
    });
    harness.step_frames(4);

    // 1. Masthead height <= 112pt at 1280x720pt and nav tabs are 40pt high with matching height.
    let (chrome_rect, _) = harness.presented("gm-top-chrome").expect("gm-top-chrome");
    assert!(
        chrome_rect[3] <= 112.0,
        "masthead height {} exceeded 112pt at 1280x720pt",
        chrome_rect[3]
    );
    let (chrome_inner, _) = harness
        .presented("gm-top-chrome-inner")
        .expect("gm-top-chrome-inner");
    let (tab_morning, _) = harness.presented("nav-morning").expect("nav-morning");
    let (tab_evening, _) = harness.presented("nav-evening").expect("nav-evening");
    assert!(
        (tab_morning[3] - 40.0).abs() < 1.0,
        "active nav tab height {} should be 40pt",
        tab_morning[3]
    );
    assert!(
        (tab_morning[3] - tab_evening[3]).abs() < 0.5,
        "active/inactive nav tabs must match height ({} vs {})",
        tab_morning[3],
        tab_evening[3]
    );

    // 2. Letters shares masthead edge and hides scrollbar when a short letter fits.
    harness.update(|s, _| {
        s.navigate(AppRoute::Letters);
        if let Some(data) = s.letters.data.as_mut()
            && let Some(letter) = data.letter.as_mut()
        {
            letter.finished.clear();
            letter.habits.clear();
            letter.ideas.clear();
            letter.next.items.clear();
            letter.opening = "A short Sunday note.".into();
            letter.signoff = "See you Monday.".into();
        }
    });
    harness.step_frames(6);
    let (letters_page, _) = harness.presented("letters-page").expect("letters-page");
    assert!(
        (letters_page[0] - chrome_inner[0]).abs() < 1.0
            && (letters_page[2] - chrome_inner[2]).abs() < 1.0,
        "Letters edge ({letters_page:?}) must align with masthead ({chrome_inner:?})"
    );
    if let Some((_, op)) = harness.presented("letters-scroll-scrollbar-hit") {
        assert!(
            op < 0.01,
            "short Letters page must not show a phantom scrollbar (opacity={op})"
        );
    }

    // 3. About Me shares masthead edge and paired cards end level.
    harness.update(|s, _| s.navigate(AppRoute::AboutMe));
    harness.step_frames(6);
    let (about_page, _) = harness.presented("about-me-page").expect("about-me-page");
    assert!(
        (about_page[0] - chrome_inner[0]).abs() < 1.0
            && (about_page[2] - chrome_inner[2]).abs() < 1.0,
        "About Me edge ({about_page:?}) must align with masthead ({chrome_inner:?})"
    );
    let (profile_r, _) = harness
        .presented("about-profile-card")
        .expect("about-profile-card");
    let (memory_r, _) = harness
        .presented("about-memory-card")
        .expect("about-memory-card");
    let (extras_r, _) = harness
        .presented("about-extras-card")
        .expect("about-extras-card");
    let (calendar_r, _) = harness
        .presented("about-calendar-card")
        .expect("about-calendar-card");
    assert!(
        (profile_r[1] - memory_r[1]).abs() < 1.0,
        "Profile & Memory paired cards must align at the top"
    );
    assert!(
        (extras_r[0] - profile_r[0]).abs() < 1.0
            && (calendar_r[0] - memory_r[0]).abs() < 1.0
            && extras_r[1] >= profile_r[1] + profile_r[3]
            && calendar_r[1] >= memory_r[1] + memory_r[3],
        "About Me desktop columns must stack independently without leaving hollow gaps"
    );

    // 4. Settings desktop tabs are 40pt high and short tabs show zero phantom scrollbar at 1280x720.
    harness.update(|s, _| s.open_settings());
    harness.step_frames(4);
    let (tab_r, _) = harness
        .presented("settings-tab-phones")
        .expect("settings-tab-phones");
    assert!(
        (tab_r[3] - 40.0).abs() < 1.0,
        "Settings desktop tab height {} should be 40pt",
        tab_r[3]
    );
    for tab in [SettingsTab::Phones, SettingsTab::Account] {
        harness.update(|s, _| s.select_settings_tab(tab));
        harness.step_frames(4);
        if let Some((_, op)) = harness.presented("settings-modal-scroll-scrollbar-hit") {
            assert!(
                op < 0.01,
                "Settings tab {tab:?} must not show a phantom scrollbar at 1280x720 (opacity={op})"
            );
        }
    }
    harness.update(|s, _| s.close_overlay());

    // 5. Short floating Activity window shows zero phantom scrollbar at 1280x720.
    harness.update(|s, _| {
        s.apply_activity(ActivityResponse {
            activity: vec![ActivityItem {
                mode: "gm".to_string(),
                state: "working".to_string(),
                url: "/d/2026-10-12/gm".to_string(),
            }],
        });
    });
    harness.step_frames(4);
    assert!(harness.presented("floating-activity-window").is_some());
    if let Some((_, op)) = harness.presented("activity-list-scroll-scrollbar-hit") {
        assert!(
            op < 0.01,
            "short Activity list must not show a phantom scrollbar (opacity={op})"
        );
    }
}

#[test]
fn floating_activity_window_responsive_behavior_visibility_and_commands() {
    // 1. Desktop 1440x900 Briefing: never shows top-activity-btn; expanded by default when active;
    //    zero bounding-box overlap with SectionScrollRail, Back-to-top, and Quick Chat pill;
    //    minimize button >= 40x40; focus transfers cleanly between minimize and restore controls.
    let mut desktop = make_harness((1440.0, 900.0));
    desktop.update(|s, _| {
        s.morning.set_reading_progress(0.35);
    });
    desktop.step_frames(3);
    assert!(desktop.presented("top-activity-btn").is_none());
    let (win_r, _) = desktop
        .presented("floating-activity-window")
        .expect("floating-activity-window expanded on desktop");
    let (min_btn_r, _) = desktop
        .presented("activity-minimize-btn")
        .expect("activity-minimize-btn visible");
    assert!(
        min_btn_r[2] >= 40.0 && min_btn_r[3] >= 40.0,
        "desktop minimize button hit target must be >= 40x40 (got {min_btn_r:?})"
    );
    let (qc_r, _) = desktop
        .presented("briefing-quick-chat-btn")
        .expect("briefing-quick-chat-btn visible at 1440x900");
    let (btt_r, _) = desktop
        .presented("briefing-back-to-top-btn")
        .expect("briefing-back-to-top-btn visible at 1440x900");
    assert!(
        !rects_overlap(win_r, qc_r),
        "1440x900 floating-activity-window {win_r:?} must not overlap briefing-quick-chat-btn {qc_r:?}"
    );
    assert!(
        !rects_overlap(win_r, btt_r),
        "1440x900 floating-activity-window {win_r:?} must not overlap briefing-back-to-top-btn {btt_r:?}"
    );
    if let Some((rail_r, _)) = desktop.presented("briefing-section-rail")
        && rail_r[2] > 0.0
    {
        assert!(
            !rects_overlap(win_r, rail_r),
            "1440x900 floating-activity-window {win_r:?} must not overlap briefing-section-rail {rail_r:?}"
        );
    }

    // Minimize -> pill (with focus transfer & zero overlap); Restore -> expanded card (focus back)
    desktop.click_by_key("activity-minimize-btn");
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_none());
    assert_eq!(
        desktop.runtime().presented_focus_key(),
        Some("floating-activity-restore"),
        "minimizing floating Activity must transfer focus to floating-activity-restore"
    );
    let (pill_r, _) = desktop
        .presented("floating-activity-restore")
        .expect("minimized floating-activity-restore pill");
    assert!(
        !rects_overlap(pill_r, qc_r),
        "1440x900 minimized pill {pill_r:?} must not overlap briefing-quick-chat-btn {qc_r:?}"
    );
    assert!(
        !rects_overlap(pill_r, btt_r),
        "1440x900 minimized pill {pill_r:?} must not overlap briefing-back-to-top-btn {btt_r:?}"
    );
    if let Some((rail_r, _)) = desktop.presented("briefing-section-rail")
        && rail_r[2] > 0.0
    {
        assert!(
            !rects_overlap(pill_r, rail_r),
            "1440x900 minimized pill {pill_r:?} must not overlap briefing-section-rail {rail_r:?}"
        );
    }

    desktop.click_by_key("floating-activity-restore");
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_some());
    assert!(desktop.presented("floating-activity-restore").is_none());
    assert_eq!(
        desktop.runtime().presented_focus_key(),
        Some("activity-minimize-btn"),
        "restoring floating Activity must transfer focus to activity-minimize-btn"
    );

    // 1b. Desktop 1280x900 Briefing: zero overlap with SectionScrollRail & Back-to-top!
    let mut desk_1280 = make_harness((1280.0, 900.0));
    desk_1280.update(|s, _| {
        s.morning.set_reading_progress(0.35);
    });
    desk_1280.step_frames(3);
    let (win_1280, _) = desk_1280
        .presented("floating-activity-window")
        .expect("1280x900 floating-activity-window");
    let (btt_1280, _) = desk_1280
        .presented("briefing-back-to-top-btn")
        .expect("1280x900 briefing-back-to-top-btn");
    assert!(
        !rects_overlap(win_1280, btt_1280),
        "1280x900 floating-activity-window {win_1280:?} must not overlap briefing-back-to-top-btn {btt_1280:?}"
    );
    if let Some((rail_1280, _)) = desk_1280.presented("briefing-section-rail")
        && rail_1280[2] > 0.0
    {
        assert!(
            !rects_overlap(win_1280, rail_1280),
            "1280x900 floating-activity-window {win_1280:?} must not overlap briefing-section-rail {rail_1280:?}"
        );
    }

    // 2. Hidden completely when idle (`total_active() == 0`), and top-activity-btn stays absent.
    desktop.update(|s, _| {
        s.apply_activity(ActivityResponse::default());
    });
    desktop.step_frames(2);
    assert!(desktop.presented("top-activity-btn").is_none());
    assert!(desktop.presented("floating-activity-window").is_none());
    assert!(desktop.presented("floating-activity-restore").is_none());

    // Restore active items for overlay suppression checks.
    desktop.update(|s, _| {
        s.apply_activity(ActivityResponse {
            activity: vec![ActivityItem {
                mode: "gm".to_string(),
                state: "working".to_string(),
                url: "/d/2026-10-12/gm".to_string(),
            }],
        });
    });
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_some());

    // Hides when Quick Chat opens
    desktop.click_by_key("briefing-quick-chat-btn");
    desktop.step_frames(2);
    assert!(desktop.state().is_quick_chat_open());
    assert!(desktop.presented("floating-activity-window").is_none());
    assert!(desktop.presented("floating-activity-restore").is_none());
    desktop.press_key(Key::Escape);
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_some());

    // Hides when Settings opens
    desktop.click_by_key("top-settings-btn");
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_none());
    desktop.press_key(Key::Escape);
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_some());

    // Hides when Check-in modal is visible
    desktop.update(|s, _| {
        let mut evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
        evening.checkin = Some(
            serde_json::from_value(serde_json::json!({
                "active": true,
                "job_id": "job_1",
                "form_id": "preflight_0123456789abcdef0123456789abcdef",
                "title": "Evening check-in",
                "fields": [{ "key": "details", "title": "Anything else?", "type": "string" }]
            }))
            .unwrap(),
        );
        s.apply_edition(evening);
        s.navigate(AppRoute::Evening);
    });
    desktop.step_frames(2);
    assert!(desktop.state().is_checkin_modal_visible());
    assert!(desktop.presented("floating-activity-window").is_none());
    desktop.press_key(Key::Escape);
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_some());

    // Hides on Offline route
    let snap_gm: OfflineSnapshotResponse =
        serde_json::from_str(OFFLINE_GM_JSON).expect("offline_morning.json");
    desktop.update(|s, _| s.apply_offline(snap_gm));
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_none());
    assert!(desktop.presented("floating-activity-restore").is_none());
    desktop.update(|s, _| s.navigate(AppRoute::Morning));
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_some());

    // Hides on Maintenance 503
    desktop.update(|s, _| {
        s.apply_api_error(&ApiError::Maintenance {
            retry_after: Some(30),
            message: Some("Updating".to_string()),
        });
    });
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_none());
    desktop.update(|s, _| s.maintenance = None);
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_some());

    // Hides on Auth 401 (and resets activity + collapsed state)
    desktop.update(|s, _| {
        s.activity.set_collapsed(true);
        s.apply_api_error(&ApiError::Unauthorized);
    });
    desktop.step_frames(2);
    assert!(desktop.presented("floating-activity-window").is_none());
    assert!(desktop.presented("floating-activity-restore").is_none());
    assert_eq!(desktop.state().activity.collapsed, None);

    // 3. Phone 390x844: never shows top-activity-btn; defaults to collapsed pill;
    //    tapping pill expands; minimize hit target >= 44x44; zero horizontal overflow.
    let mut phone = make_harness((390.0, 844.0));
    assert!(phone.presented("top-activity-btn").is_none());
    assert!(phone.presented("floating-activity-window").is_none());
    let (phone_pill, _) = phone
        .presented("floating-activity-restore")
        .expect("phone defaults to collapsed floating-activity-restore pill");
    assert!(
        phone_pill[0] >= 0.0 && phone_pill[0] + phone_pill[2] <= 390.0 + 0.5,
        "phone pill must stay within 390pt viewport"
    );
    phone.assert_a11y_no_horizontal_overflow();

    phone.click_by_key("floating-activity-restore");
    phone.step_frames(2);
    let (phone_card, _) = phone
        .presented("floating-activity-window")
        .expect("tapping phone pill expands floating-activity-window");
    let (phone_min_r, _) = phone
        .presented("activity-minimize-btn")
        .expect("phone minimize button");
    assert!(
        phone_min_r[2] >= 44.0 && phone_min_r[3] >= 44.0,
        "phone minimize hit target must be >= 44x44 (got {phone_min_r:?})"
    );
    assert!(
        phone_card[0] >= 0.0 && phone_card[0] + phone_card[2] <= 390.0 + 0.5,
        "phone expanded card must stay within 390pt viewport (rect={phone_card:?})"
    );
    phone.assert_a11y_no_horizontal_overflow();

    // Idle phone hides both pill and card, and still never renders top-activity-btn.
    phone.update(|s, _| {
        s.apply_activity(ActivityResponse::default());
    });
    phone.step_frames(2);
    assert!(phone.presented("top-activity-btn").is_none());
    assert!(phone.presented("floating-activity-window").is_none());
    assert!(phone.presented("floating-activity-restore").is_none());

    // 4. Chat route non-overlap across all 4 layouts + mobile_sidebar_open suppression!
    // 4a. Chat 1280x900 sidebar OPEN & COLLAPSED (defaults collapsed; expands on click!)
    let mut chat_1280 = make_harness((1280.0, 900.0));
    chat_1280.update(|s, _| s.navigate(AppRoute::Chat));
    chat_1280.step_frames(3);
    assert!(chat_1280.presented("floating-activity-window").is_none());
    assert!(chat_1280.presented("floating-activity-restore").is_some());
    chat_1280.click_by_key("floating-activity-restore");
    chat_1280.step_frames(2);
    for collapsed in [false, true] {
        chat_1280.update(|s, _| s.chat.desktop_sidebar_collapsed = collapsed);
        chat_1280.step_frames(2);
        let (act_r, _) = chat_1280
            .presented("floating-activity-window")
            .expect("chat 1280 floating-activity-window");
        let (sb_r, _) = chat_1280
            .presented("chat-sidebar")
            .expect("chat 1280 chat-sidebar");
        let (hdr_r, _) = chat_1280
            .presented("chat-main-header")
            .expect("chat 1280 chat-main-header");
        let (comp_r, _) = chat_1280
            .presented("chat-composer")
            .expect("chat 1280 chat-composer");
        assert!(
            !rects_overlap(act_r, sb_r),
            "chat 1280 (sidebar_collapsed={collapsed}) activity {act_r:?} must not overlap sidebar {sb_r:?}"
        );
        assert!(
            !rects_overlap(act_r, hdr_r),
            "chat 1280 (sidebar_collapsed={collapsed}) activity {act_r:?} must not overlap header {hdr_r:?}"
        );
        assert!(
            !rects_overlap(act_r, comp_r),
            "chat 1280 (sidebar_collapsed={collapsed}) activity {act_r:?} must not overlap composer {comp_r:?}"
        );
    }

    // 4b. Chat mid-width 800x900 (< 840pt sidebar breakpoint; defaults collapsed; expands on click!)
    let mut chat_800 = make_harness((800.0, 900.0));
    chat_800.update(|s, _| s.navigate(AppRoute::Chat));
    chat_800.step_frames(3);
    assert!(chat_800.presented("floating-activity-window").is_none());
    chat_800.click_by_key("floating-activity-restore");
    chat_800.step_frames(2);
    let (act_800, _) = chat_800
        .presented("floating-activity-window")
        .expect("chat 800 floating-activity-window");
    let (hdr_800, _) = chat_800
        .presented("chat-phone-header-wrap")
        .expect("chat 800 chat-phone-header-wrap");
    let (comp_800, _) = chat_800
        .presented("chat-composer")
        .expect("chat 800 chat-composer");
    assert!(
        !rects_overlap(act_800, hdr_800),
        "chat 800 activity {act_800:?} must not overlap header {hdr_800:?}"
    );
    assert!(
        !rects_overlap(act_800, comp_800),
        "chat 800 activity {act_800:?} must not overlap composer {comp_800:?}"
    );
    // Opening Conversations drawer suppresses floating Activity completely.
    chat_800.update(|s, _| s.chat.mobile_sidebar_open = true);
    chat_800.step_frames(2);
    assert!(chat_800.presented("floating-activity-window").is_none());
    assert!(chat_800.presented("floating-activity-restore").is_none());

    // 4c. Chat phone 390x844 with a tall 6-line draft in composer (collapsed + expanded)
    let mut chat_phone = make_harness((390.0, 844.0));
    chat_phone.update(|s, _| {
        s.navigate(AppRoute::Chat);
        s.chat.composer = TextEdit::new(
            "Line 1: Please check my calendar for tomorrow morning.\n\
             Line 2: Also remind me to pack the charger and passport.\n\
             Line 3: Move the dentist appointment to Thursday afternoon.\n\
             Line 4: Add groceries: oat milk, blueberries, sourdough.\n\
             Line 5: Summarize any rain alerts for the weekend trip.\n\
             Line 6: Thanks Aria!",
        );
    });
    chat_phone.step_frames(3);
    let (hdr_ph, _) = chat_phone
        .presented("chat-phone-header-wrap")
        .expect("chat phone header");
    let (comp_ph, _) = chat_phone
        .presented("chat-composer")
        .expect("chat phone composer");
    let (pill_ph, _) = chat_phone
        .presented("floating-activity-restore")
        .expect("chat phone collapsed pill");
    assert!(
        !rects_overlap(pill_ph, hdr_ph),
        "chat phone pill {pill_ph:?} must not overlap header {hdr_ph:?}"
    );
    assert!(
        !rects_overlap(pill_ph, comp_ph),
        "chat phone pill {pill_ph:?} must not overlap 6-line composer {comp_ph:?}"
    );

    chat_phone.click_by_key("floating-activity-restore");
    chat_phone.step_frames(2);
    let (card_ph, _) = chat_phone
        .presented("floating-activity-window")
        .expect("chat phone expanded card");
    let (comp_ph2, _) = chat_phone
        .presented("chat-composer")
        .expect("chat phone composer after expand");
    assert!(
        !rects_overlap(card_ph, hdr_ph),
        "chat phone expanded card {card_ph:?} must not overlap header {hdr_ph:?}"
    );
    assert!(
        !rects_overlap(card_ph, comp_ph2),
        "chat phone expanded card {card_ph:?} must not overlap 6-line composer {comp_ph2:?}"
    );
    chat_phone.assert_a11y_no_horizontal_overflow();

    // Conversations drawer suppresses floating Activity on phone too.
    chat_phone.update(|s, _| s.chat.mobile_sidebar_open = true);
    chat_phone.step_frames(2);
    assert!(chat_phone.presented("floating-activity-window").is_none());
    assert!(chat_phone.presented("floating-activity-restore").is_none());

    // 4d. Reduced-height Chat phone viewports (e.g. soft keyboard open + 6-line draft):
    //     390x480 forces the compact pill (even if expanded was requested) and opens item 0;
    //     390x390 hides the floating Activity widget completely so the composer stays clear.
    let multiline_draft = "Line 1: Please check my calendar for tomorrow morning.\n\
        Line 2: Also remind me to pack the charger and passport.\n\
        Line 3: Move the dentist appointment to Thursday afternoon.\n\
        Line 4: Add groceries: oat milk, blueberries, sourdough.\n\
        Line 5: Summarize any rain alerts for the weekend trip.\n\
        Line 6: Thanks Aria!";
    let mut chat_short = make_harness((390.0, 480.0));
    chat_short.update(|s, _| {
        s.navigate(AppRoute::Chat);
        s.activity.set_collapsed(false);
        s.apply_activity(ActivityResponse {
            activity: vec![ActivityItem {
                mode: "gn".to_string(),
                state: "working".to_string(),
                url: "/d/2026-10-12/gn".to_string(),
            }],
        });
        s.chat.composer = TextEdit::new(multiline_draft);
    });
    chat_short.step_frames(3);
    assert!(
        chat_short.presented("floating-activity-window").is_none(),
        "390x480 Chat viewport must not render expanded floating-activity-window"
    );
    let (short_pill, _) = chat_short
        .presented("floating-activity-restore")
        .expect("390x480 Chat viewport should keep compact pill");
    let (short_hdr, _) = chat_short
        .presented("chat-phone-header-wrap")
        .expect("390x480 chat header");
    let (short_comp, _) = chat_short
        .presented("chat-composer")
        .expect("390x480 chat composer");
    assert!(
        !rects_overlap(short_pill, short_hdr),
        "390x480 pill {short_pill:?} must not overlap header {short_hdr:?}"
    );
    assert!(
        !rects_overlap(short_pill, short_comp),
        "390x480 pill {short_pill:?} must not overlap 6-line composer {short_comp:?}"
    );
    chat_short.click_by_key("floating-activity-restore");
    chat_short.step_frames(2);
    assert_eq!(
        chat_short.state().route,
        AppRoute::Evening,
        "tapping unexpandable compact pill should open the first active item in-app"
    );

    let mut chat_tiny = make_harness((390.0, 390.0));
    chat_tiny.update(|s, _| {
        s.navigate(AppRoute::Chat);
        s.activity.set_collapsed(false);
        s.chat.composer = TextEdit::new(multiline_draft);
    });
    chat_tiny.step_frames(3);
    assert!(
        chat_tiny.presented("floating-activity-window").is_none(),
        "390x390 Chat viewport must hide expanded floating Activity"
    );
    assert!(
        chat_tiny.presented("floating-activity-restore").is_none(),
        "390x390 Chat viewport must hide compact floating Activity pill"
    );

    // 5. Sending chat messages and generating/regenerating briefings emit FetchActivity;
    //    sign_out resets collapsed state.
    let mut state = populated_state();
    state.activity.set_collapsed(true);
    state.handle_briefing_action(BriefingAction::Generate {
        kind: EditionKind::Gm,
    });
    assert!(state.drain_commands().contains(&AppCommand::FetchActivity));

    state.handle_briefing_action(BriefingAction::Regenerate {
        date: "2026-10-12".to_string(),
        kind: EditionKind::Gn,
    });
    assert!(state.drain_commands().contains(&AppCommand::FetchActivity));

    state.handle_chat_action(gm_chat::ChatAction::SendMessage {
        chat_id: None,
        text: "Hello secretary".to_string(),
        attachment_ids: Vec::new(),
    });
    assert!(state.drain_commands().contains(&AppCommand::FetchActivity));

    state.sign_out();
    assert_eq!(state.activity.collapsed, None);
}

#[test]
fn evening_checkin_pop_up_covers_the_whole_window_and_yields_to_other_overlays() {
    for size in [(1280.0, 900.0), (390.0, 844.0)] {
        let mut h = make_harness(size);
        h.update(|s, _| {
            let mut evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
            evening.checkin = Some(
                serde_json::from_value(serde_json::json!({
                    "active": true,
                    "job_id": "job_1",
                    "form_id": "preflight_0123456789abcdef0123456789abcdef",
                    "title": "Evening check-in",
                    "fields": [
                        { "key": "completed", "type": "multiselect", "options": [
                            { "value": "t1", "label": "Draft the methods" }
                        ] },
                        { "key": "details", "title": "Anything else?", "type": "string" }
                    ]
                }))
                .unwrap(),
            );
            s.apply_edition(evening);
            s.navigate(AppRoute::Morning);
        });
        h.step_frames(3);
        assert!(
            h.presented("checkin-modal").is_none(),
            "stays on its own page"
        );

        h.update(|s, _| s.navigate(AppRoute::Evening));
        h.step_frames(3);
        assert!(h.presented("checkin-modal").is_some());
        let backdrop = h.presented("checkin-modal-scrim").expect("backdrop").0;
        assert_eq!(backdrop, [0.0, 0.0, size.0, size.1]);

        // Another overlay takes its place instead of stacking, then it comes back.
        h.update(|s, _| s.open_settings());
        h.step_frames(3);
        assert!(h.presented("checkin-modal").is_none());
        h.press_key(Key::Escape);
        h.step_frames(3);
        assert!(h.presented("checkin-modal").is_some());

        h.press_key(Key::Escape);
        h.step_frames(3);
        assert!(h.presented("checkin-modal").is_none());
        assert!(h.presented("checkin-open-modal").is_some());
        assert_eq!(h.state().route, AppRoute::Evening);
    }
}
