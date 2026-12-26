#![cfg(not(any(target_arch = "wasm32", target_os = "android")))]

use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::schedule::{
    ScheduleHoliday, ScheduleMode, ScheduleResponse, ScheduleTickResponse, UnlistedHoliday,
};
use gm_schedule::{ScheduleAction, ScheduleViewState, schedule_view};
use gm_ui::assets::{self, AssetRegistry};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::a11y::{Role, Toggled};
use rune::{App, AppSpec, Cx, El};

const WEEK_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/schedule_week.json");
const DAY_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/schedule_day.json");
const TICK_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/schedule_tick.json");

struct TestAppState {
    schedule: ScheduleViewState,
    assets: Option<AssetRegistry>,
}

fn test_view(state: &TestAppState, cx: &mut Cx<TestAppState>) -> El {
    schedule_view(&state.schedule, cx, state.assets.as_ref(), |s| {
        &mut s.schedule
    })
}

fn make_harness(
    schedule: ScheduleViewState,
    size: (f32, f32),
    dark: bool,
    reduced_motion: bool,
) -> UiTestHarness<TestAppState> {
    let mut spec = AppSpec::new(
        "gm_schedule test",
        size,
        || TestAppState {
            schedule: ScheduleViewState::default(),
            assets: None,
        },
        test_view,
    );
    assets::apply_spec_fonts(&mut spec);
    let app = App::new(spec).init(move || TestAppState {
        schedule: schedule.clone(),
        assets: None,
    });
    let mut harness = UiTestHarness::layout_only(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .scale(1.0)
            .dark(dark)
            .reduced_motion(reduced_motion),
    );
    harness.settle(20);
    harness
}

fn parse_week_fixture() -> ScheduleResponse {
    serde_json::from_str(WEEK_FIXTURE).expect("valid schedule_week.json fixture")
}

fn parse_day_fixture() -> ScheduleResponse {
    serde_json::from_str(DAY_FIXTURE).expect("valid schedule_day.json fixture")
}

fn parse_tick_fixture() -> ScheduleTickResponse {
    serde_json::from_str(TICK_FIXTURE).expect("valid schedule_tick.json fixture")
}

#[test]
fn week_view_renders_all_seven_days_holidays_events_tasks_and_triggers_without_overflow() {
    let mut week = parse_week_fixture();
    // Add a public holiday, make-up workday, warning, and unlisted holiday to cover all banners.
    week.days[0].holidays.push(ScheduleHoliday {
        kind: "holiday".to_string(),
        title: "Autumn Bank Holiday".to_string(),
    });
    week.days[6].holidays.push(ScheduleHoliday {
        kind: "workday".to_string(),
        title: "Make-up Workday".to_string(),
    });
    week.warnings
        .push("Calendar records could not be read. Other saved plans are still shown.".to_string());
    week.unlisted_holidays.push(UnlistedHoliday {
        year: 2027,
        regions: "United Kingdom".to_string(),
    });

    for size in [(1280.0, 900.0), (390.0, 844.0)] {
        let state = ScheduleViewState::new(Some(week.clone()), Locale::En, Appearance::default());
        let harness = make_harness(state, size, false, false);

        // Header, clock pill, warnings, and unlisted holidays present
        assert!(harness.presented("schedule-header").is_some());
        assert!(harness.presented("schedule-clock-pill").is_some());
        assert!(harness.presented("schedule-warnings-banner").is_some());
        assert!(harness.presented("schedule-unlisted-holidays").is_some());

        // All 7 days rendered
        let day_keys: Vec<String> = week
            .days
            .iter()
            .map(|d| format!("week-day-{}", d.date))
            .collect();
        let day_key_refs: Vec<&str> = day_keys.iter().map(String::as_str).collect();
        for key in &day_key_refs {
            assert!(
                harness.presented(key).is_some(),
                "expected week day {key} to be laid out at {size:?}"
            );
        }

        // Events & tasks on Saturday Oct 10 (including morning reminder trigger task)
        assert!(
            harness
                .presented("week-event-2026-10-10-bc6ca2de3f974a1d")
                .is_some()
        );
        assert!(
            harness
                .presented("week-task-2026-10-10-task_d933ddcb74764bfd")
                .is_some()
        );
        assert!(
            harness
                .presented("week-task-2026-10-10-task_eb26e1a6bbfb4048")
                .is_some()
        );

        // Zero horizontal overflow across both Desktop and Phone viewports
        harness.assert_no_horizontal_overflow(&day_key_refs);
        harness.assert_a11y_no_horizontal_overflow();
    }
}

#[test]
fn switching_week_and_day_via_segmented_control_emits_set_mode_and_updates_view() {
    let week = parse_week_fixture();
    let state = ScheduleViewState::new(Some(week), Locale::En, Appearance::default());
    let mut harness = make_harness(state, (1280.0, 900.0), false, false);

    assert_eq!(harness.state().schedule.mode, ScheduleMode::Week);
    assert!(harness.presented("schedule-week-grid").is_some());
    assert!(harness.presented("day-events-panel").is_none());

    // Switch Week -> Day via SegmentedControl
    harness.click_by_key("schedule-mode-1");
    harness.settle(12);

    assert_eq!(harness.state().schedule.mode, ScheduleMode::Day);
    assert_eq!(
        harness.state_mut().schedule.drain_actions(),
        vec![ScheduleAction::SetMode(ScheduleMode::Day)]
    );
    assert!(harness.presented("day-events-panel").is_some());
    assert!(harness.presented("day-tasks-panel").is_some());
    harness.assert_a11y_no_horizontal_overflow();

    // Switch Day -> Week via SegmentedControl
    harness.click_by_key("schedule-mode-0");
    harness.settle(12);

    assert_eq!(harness.state().schedule.mode, ScheduleMode::Week);
    assert_eq!(
        harness.state_mut().schedule.drain_actions(),
        vec![ScheduleAction::SetMode(ScheduleMode::Week)]
    );
    assert!(harness.presented("schedule-week-grid").is_some());
}

#[test]
fn optimistic_tick_shows_undo_toast_and_undo_restores_partial_status() {
    let mut day = parse_day_fixture();
    // Mark first task as "partial" so we prove Undo restores "partial" rather than resetting to "open".
    day.days[0].tasks[0].status = "partial".to_string();

    let state = ScheduleViewState::new(Some(day), Locale::En, Appearance::default());
    let mut harness = make_harness(state, (1280.0, 900.0), false, false);

    let task_key = "day-task-2026-10-10-task_d933ddcb74764bfd";
    let cb_before = harness
        .find_by_role_and_name(Role::CheckBox, "Ship gm_core contract tests")
        .expect("task checkbox in a11y tree");
    assert_eq!(cb_before.toggled, Some(Toggled::False));

    // 1. Click checkbox -> immediate optimistic toggle + SubmitTick action
    harness.click_by_key(task_key);
    harness.step_frames(2);

    let actions = harness.state_mut().schedule.drain_actions();
    assert_eq!(actions.len(), 1);
    match &actions[0] {
        ScheduleAction::SubmitTick(req) => {
            assert_eq!(req.id, "task_d933ddcb74764bfd");
            assert_eq!(req.date, "2026-10-10");
            assert_eq!(req.revision, 1);
            assert!(req.done);
        }
        other => panic!("expected SubmitTick, got {other:?}"),
    }

    let task_after_click = &harness.state().schedule.schedule.as_ref().unwrap().days[0].tasks[0];
    assert!(task_after_click.done);
    assert_eq!(task_after_click.status, "done");

    harness.settle(30);
    let cb_checked = harness
        .find_by_role_and_name(Role::CheckBox, "Ship gm_core contract tests")
        .expect("checked task checkbox");
    assert_eq!(cb_checked.toggled, Some(Toggled::True));

    // 2. Apply server confirmation (from real schedule_tick.json fixture) -> Undo ToastBanner appears
    let tick_resp = parse_tick_fixture();
    harness.update(move |s, _| {
        s.schedule.apply_tick_confirmed(&tick_resp);
    });
    harness.settle(20);

    assert!(harness.presented("schedule-undo-toast").is_some());
    assert!(harness.presented("schedule-undo-toast-action").is_some());

    // 3. Click Undo -> restores original "partial" status & emits reverse SubmitTick with revision 2
    harness.click_by_key("schedule-undo-toast-action");
    harness.settle(20);

    let undo_actions = harness.state_mut().schedule.drain_actions();
    assert_eq!(undo_actions.len(), 1);
    match &undo_actions[0] {
        ScheduleAction::SubmitTick(req) => {
            assert_eq!(req.id, "task_d933ddcb74764bfd");
            assert_eq!(req.date, "2026-10-10");
            assert_eq!(req.revision, 2);
            assert!(!req.done);
        }
        other => panic!("expected reverse SubmitTick, got {other:?}"),
    }

    let task_after_undo = &harness.state().schedule.schedule.as_ref().unwrap().days[0].tasks[0];
    assert!(!task_after_undo.done);
    assert_eq!(
        task_after_undo.status, "partial",
        "Undo must restore original 'partial' status verbatim"
    );

    // 4. Confirm undo -> toast clears and needs_refresh is set
    harness.update(|s, _| {
        s.schedule.apply_tick_confirmed(&ScheduleTickResponse {
            saved: true,
            id: "task_d933ddcb74764bfd".to_string(),
            date: "2026-10-10".to_string(),
            done: false,
            revision: 3,
        });
    });
    harness.settle(20);

    assert!(harness.presented("schedule-undo-toast").is_none());
    assert!(harness.state().schedule.needs_refresh());
}

#[test]
fn conflict_409_rolls_back_task_and_shows_conflict_banner_with_refresh_action() {
    let day = parse_day_fixture();
    let state = ScheduleViewState::new(Some(day), Locale::En, Appearance::default());
    let mut harness = make_harness(state, (1280.0, 900.0), false, true);

    let task_key = "day-task-2026-10-10-task_d933ddcb74764bfd";
    harness.click_by_key(task_key);
    let _ = harness.state_mut().schedule.drain_actions();
    assert!(harness.state().schedule.schedule.as_ref().unwrap().days[0].tasks[0].done);

    // Simulate HTTP 409 conflict from server
    harness.update(|s, _| {
        s.schedule
            .apply_tick_conflict("2026-10-10", "task_d933ddcb74764bfd");
    });
    harness.settle(12);

    let sched = harness.state().schedule.schedule.as_ref().unwrap();
    assert!(!sched.days[0].tasks[0].done);
    assert_eq!(sched.totals.done, 0);
    assert!(harness.presented("schedule-conflict-banner").is_some());
    assert!(harness.presented("schedule-conflict-refresh").is_some());

    // Clicking Refresh inside conflict banner emits ScheduleAction::Refresh
    harness.click_by_key("schedule-conflict-refresh");
    assert_eq!(
        harness.state_mut().schedule.drain_actions(),
        vec![ScheduleAction::Refresh]
    );
}

#[test]
fn soft_pixel_day_night_and_zh_cn_themes_render_cleanly_with_navigation_actions() {
    let configs = [
        (
            Locale::En,
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            EditionKind::Gm,
            (1280.0, 900.0),
        ),
        (
            Locale::ZhCn,
            Appearance::new(
                StyleKind::Pixel,
                DayScheme::GrassBlock,
                NightScheme::GrassBlock,
            ),
            EditionKind::Gm,
            (1280.0, 900.0),
        ),
        (
            Locale::En,
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            EditionKind::Gn,
            (390.0, 844.0),
        ),
    ];

    for (locale, appearance, edition, size) in configs {
        let mut day = parse_day_fixture();
        day.theme = edition;
        let mut state = ScheduleViewState::new(Some(day), locale, appearance);
        state.set_clock(if edition.is_night() { "21:15" } else { "10:30" }, edition);

        let mut harness = make_harness(state, size, edition.is_night(), false);
        assert!(harness.presented("schedule-header").is_some());
        assert!(harness.presented("day-events-panel").is_some());
        assert!(harness.presented("day-tasks-panel").is_some());
        harness.assert_a11y_no_horizontal_overflow();

        // Exercise Prev / Today / Next navigation buttons
        harness.click_by_key("schedule-nav-prev");
        harness.click_by_key("schedule-nav-today");
        harness.click_by_key("schedule-nav-next");
        assert_eq!(
            harness.state_mut().schedule.drain_actions(),
            vec![
                ScheduleAction::NavigateOffset(-1),
                ScheduleAction::JumpToday,
                ScheduleAction::NavigateOffset(1),
            ]
        );
    }
}
