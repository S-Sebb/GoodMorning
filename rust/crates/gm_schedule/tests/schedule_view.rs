#![cfg(not(any(target_arch = "wasm32", target_os = "android")))]

use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::schedule::{
    ScheduleEvent, ScheduleHoliday, ScheduleMode, ScheduleResponse, ScheduleTickResponse,
    UnlistedHoliday,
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

        assert!(harness.presented("schedule-header").is_some());
        assert!(
            harness.presented("schedule-clock-pill").is_none(),
            "redundant clock pill is removed in decluttered header"
        );
        assert!(harness.presented("schedule-warnings-banner").is_some());
        assert!(harness.presented("schedule-unlisted-holidays").is_some());

        // Phones fold runs of free days into one card; every day with something on it keeps its own.
        let is_phone = size.0 < 720.0;
        let day_keys: Vec<String> = week
            .days
            .iter()
            .filter(|d| {
                !is_phone
                    || d.is_today
                    || !(d.events.is_empty() && d.tasks.is_empty() && d.holidays.is_empty())
            })
            .map(|d| format!("week-day-{}", d.date))
            .collect();
        let day_key_refs: Vec<&str> = day_keys.iter().map(String::as_str).collect();
        for key in &day_key_refs {
            assert!(
                harness.presented(key).is_some(),
                "expected week day {key} to be laid out at {size:?}"
            );
        }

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

        harness.assert_no_horizontal_overflow(&day_key_refs);
        harness.assert_a11y_no_horizontal_overflow();
    }
}

#[test]
fn switching_week_and_day_via_segmented_control_transitions_safely_and_updates_view() {
    let week = parse_week_fixture();
    let day = parse_day_fixture();
    let state = ScheduleViewState::new(Some(week.clone()), Locale::En, Appearance::default());
    let mut harness = make_harness(state, (1280.0, 900.0), false, false);

    assert_eq!(harness.state().schedule.mode, ScheduleMode::Week);
    assert!(harness.presented("schedule-week-grid").is_some());
    assert!(harness.presented("day-events-panel").is_none());

    // 1. Switch Week -> Day via SegmentedControl: enters loading transition, disables Prev/Next
    harness.click_by_key("schedule-mode-1");
    harness.settle(12);

    assert_eq!(harness.state().schedule.requested_mode(), ScheduleMode::Day);
    assert!(harness.state().schedule.is_mode_transitioning());
    assert_eq!(
        harness.state_mut().schedule.drain_actions(),
        vec![ScheduleAction::SetMode(ScheduleMode::Day)]
    );
    assert!(harness.presented("schedule-loading").is_some());
    assert!(harness.presented("day-events-panel").is_none());

    // Clicking disabled Prev/Next during transition must emit zero NavigateOffset actions
    harness.click_by_key("schedule-nav-prev");
    harness.click_by_key("schedule-nav-next");
    assert!(harness.state_mut().schedule.drain_actions().is_empty());

    // Late stale Week payload is ignored
    let stale_week = week.clone();
    harness.update(move |s, _| s.schedule.set_schedule(stale_week));
    harness.settle(6);
    assert!(harness.state().schedule.is_mode_transitioning());

    // 2. Deliver matching Day payload -> renders Day view cleanly
    harness.update(move |s, _| s.schedule.set_schedule(day));
    harness.settle(12);

    assert!(!harness.state().schedule.is_mode_transitioning());
    assert!(harness.presented("day-events-panel").is_some());
    assert!(harness.presented("day-tasks-panel").is_some());
    harness.assert_a11y_no_horizontal_overflow();

    // 3. Switch Day -> Week and deliver matching Week payload
    harness.click_by_key("schedule-mode-0");
    harness.settle(8);
    assert_eq!(
        harness.state_mut().schedule.drain_actions(),
        vec![ScheduleAction::SetMode(ScheduleMode::Week)]
    );
    harness.update(move |s, _| s.schedule.set_schedule(week));
    harness.settle(12);
    assert!(harness.presented("schedule-week-grid").is_some());
}

#[test]
fn optimistic_tick_holds_row_during_undo_and_undo_restores_partial_status() {
    let mut day = parse_day_fixture();
    day.days[0].tasks[0].status = "partial".to_string();

    let state = ScheduleViewState::new(Some(day), Locale::En, Appearance::default());
    let mut harness = make_harness(state, (1280.0, 900.0), false, false);

    let task0_key = "day-task-2026-10-10-task_d933ddcb74764bfd";
    let task1_key = "day-task-2026-10-10-task_eb26e1a6bbfb4048";

    let cb_before = harness
        .find_by_role_and_name(Role::CheckBox, "Ship gm_core contract tests")
        .expect("task checkbox in a11y tree");
    assert_eq!(cb_before.toggled, Some(Toggled::False));

    let y0_before = harness.presented(task0_key).unwrap().0[1];
    let y1_before = harness.presented(task1_key).unwrap().0[1];
    assert!(y0_before < y1_before, "task 0 starts above task 1");

    // 1. Click checkbox -> immediate optimistic toggle + SubmitTick action, row HELD in place
    harness.click_by_key(task0_key);
    harness.settle(20);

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

    let cb_checked = harness
        .find_by_role_and_name(Role::CheckBox, "Ship gm_core contract tests")
        .expect("checked task checkbox");
    assert_eq!(cb_checked.toggled, Some(Toggled::True));

    // Row does NOT jump beneath task 1 while in-flight
    let y0_inflight = harness.presented(task0_key).unwrap().0[1];
    let y1_inflight = harness.presented(task1_key).unwrap().0[1];
    assert!(
        y0_inflight < y1_inflight,
        "ticked row must stay held above task 1 while in-flight"
    );

    // 2. Apply server confirmation (schedule_tick.json) -> Undo ToastBanner appears, row STILL held
    let tick_resp = parse_tick_fixture();
    harness.update(move |s, _| {
        s.schedule.apply_tick_confirmed(&tick_resp);
    });
    harness.settle(20);

    assert!(harness.presented("schedule-undo-toast").is_some());
    assert!(harness.presented("schedule-undo-toast-action").is_some());
    let y0_during_undo = harness.presented(task0_key).unwrap().0[1];
    let y1_during_undo = harness.presented(task1_key).unwrap().0[1];
    assert!(
        y0_during_undo < y1_during_undo,
        "ticked row must stay held in place while Undo toast is active"
    );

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

    // 5. Tick again, confirm, and dismiss Undo -> row settles below task 1 under Done divider!
    harness.click_by_key(task0_key);
    let _ = harness.state_mut().schedule.drain_actions();
    harness.update(|s, _| {
        s.schedule.apply_tick_confirmed(&ScheduleTickResponse {
            saved: true,
            id: "task_d933ddcb74764bfd".to_string(),
            date: "2026-10-10".to_string(),
            done: true,
            revision: 4,
        });
    });
    harness.settle(16);
    harness.click_by_key("schedule-undo-toast-dismiss");
    harness.settle(36);

    let y0_settled = harness.presented(task0_key).unwrap().0[1];
    let y1_settled = harness.presented(task1_key).unwrap().0[1];
    assert!(
        y0_settled > y1_settled,
        "after Undo is dismissed, ticked task 0 should settle below open task 1 (y0={y0_settled}, y1={y1_settled})"
    );
}

#[test]
fn day_view_preserves_server_event_order_separates_tbc_and_places_now_divider() {
    let mut day = parse_day_fixture();
    // Server UTC order:
    // 1. 09:00-12:00 ongoing ("now") overlapping a shorter completed 10:00-10:15 ("past") event
    // 2. 10:00-10:15 completed ("past")
    // 3. 14:00-15:00 upcoming ("next")
    // 4. TBC event (must sit in its own section, NOT above the Now divider!)
    day.days[0].events = vec![
        ScheduleEvent {
            id: "ev-ongoing".to_string(),
            title: "All-Morning Workshop".to_string(),
            unknown_time: false,
            all_day: false,
            tbc: false,
            start: "09:00".to_string(),
            start_label: "09:00".to_string(),
            end: "12:00".to_string(),
            end_label: "12:00".to_string(),
            starts_at: None,
            ends_at: None,
            continues: false,
            state: "now".to_string(),
            overlaps: vec!["Quick Standup".to_string()],
            place: "Studio".to_string(),
            notes: String::new(),
            source: "custom".to_string(),
            timezone: "Europe/London".to_string(),
        },
        ScheduleEvent {
            id: "ev-past-overlap".to_string(),
            title: "Quick Standup".to_string(),
            unknown_time: false,
            all_day: false,
            tbc: false,
            start: "10:00".to_string(),
            start_label: "10:00".to_string(),
            end: "10:15".to_string(),
            end_label: "10:15".to_string(),
            starts_at: None,
            ends_at: None,
            continues: false,
            state: "past".to_string(),
            overlaps: vec!["All-Morning Workshop".to_string()],
            place: "Zoom".to_string(),
            notes: String::new(),
            source: "custom".to_string(),
            timezone: "Europe/London".to_string(),
        },
        ScheduleEvent {
            id: "ev-upcoming".to_string(),
            title: "Afternoon Sync".to_string(),
            unknown_time: false,
            all_day: false,
            tbc: false,
            start: "14:00".to_string(),
            start_label: "14:00".to_string(),
            end: "15:00".to_string(),
            end_label: "15:00".to_string(),
            starts_at: None,
            ends_at: None,
            continues: false,
            state: "next".to_string(),
            overlaps: vec![],
            place: "Room 2".to_string(),
            notes: String::new(),
            source: "custom".to_string(),
            timezone: "Europe/London".to_string(),
        },
        ScheduleEvent {
            id: "ev-tbc".to_string(),
            title: "Dentist Follow-up".to_string(),
            unknown_time: true,
            all_day: false,
            tbc: true,
            start: String::new(),
            start_label: "TBC".to_string(),
            end: String::new(),
            end_label: String::new(),
            starts_at: None,
            ends_at: None,
            continues: false,
            state: "tbc".to_string(),
            overlaps: vec![],
            place: "Clinic".to_string(),
            notes: String::new(),
            source: "draft".to_string(),
            timezone: "Europe/London".to_string(),
        },
    ];

    let state = ScheduleViewState::new(Some(day), Locale::En, Appearance::default());
    let harness = make_harness(state, (1280.0, 900.0), false, true);

    let y_ongoing = harness
        .presented("day-event-2026-10-10-ev-ongoing")
        .unwrap()
        .0[1];
    let y_past = harness
        .presented("day-event-2026-10-10-ev-past-overlap")
        .unwrap()
        .0[1];
    let y_now = harness.presented("day-now-line").unwrap().0[1];
    let y_upcoming = harness
        .presented("day-event-2026-10-10-ev-upcoming")
        .unwrap()
        .0[1];
    let y_tbc = harness.presented("day-tbc-events").unwrap().0[1];

    assert!(
        y_ongoing < y_past,
        "server chronological order must keep 09:00-12:00 above 10:00-10:15 (y_ongoing={y_ongoing}, y_past={y_past})"
    );
    assert!(
        y_past < y_now && y_now < y_upcoming,
        "Now divider must sit after started events and before the next upcoming event (y_past={y_past}, y_now={y_now}, y_upcoming={y_upcoming})"
    );
    assert!(
        y_upcoming < y_tbc,
        "TBC events must live in their own group outside the timed timeline (y_upcoming={y_upcoming}, y_tbc={y_tbc})"
    );
}

#[test]
fn long_all_day_title_and_multi_overlap_do_not_overflow_at_390pt() {
    let mut day = parse_day_fixture();
    // 74-character all-day event title + multi-event overlap on a 390pt phone viewport.
    day.days[0].events[0].title =
        "International Cross-Functional Annual Architecture & Design Systems Summit".to_string();
    assert_eq!(day.days[0].events[0].title.len(), 74);
    day.days[0].events[2].overlaps = vec![
        "Design Review".to_string(),
        "Quarterly Platform Roadmap Planning".to_string(),
        "Mobile Accessibility Audit".to_string(),
    ];

    let state = ScheduleViewState::new(Some(day), Locale::En, Appearance::default());
    let harness = make_harness(state, (390.0, 844.0), false, true);

    harness.assert_no_horizontal_overflow(&[
        "schedule-header",
        "day-events-panel",
        "day-allday-738b83faed884003",
        "day-event-2026-10-10-bc6ca2de3f974a1d",
        "day-tasks-panel",
    ]);
    harness.assert_a11y_no_horizontal_overflow();
}

#[test]
fn readonly_tasks_expose_disabled_checkbox_semantics_to_a11y() {
    let mut day = parse_day_fixture();
    day.days[0].tasks[0].tickable = false;
    day.days[0].tasks[0].status = "partial".to_string();
    day.days[0].tasks[1].tickable = false;
    day.days[0].tasks[1].done = true;
    day.days[0].tasks[1].status = "done".to_string();

    let state = ScheduleViewState::new(Some(day), Locale::En, Appearance::default());
    let harness = make_harness(state, (1280.0, 900.0), false, true);

    let checkboxes = harness.find_by_role(Role::CheckBox);
    let ro_partial = checkboxes
        .iter()
        .find(|n| {
            n.label
                .as_deref()
                .is_some_and(|l| l.contains("Ship gm_core contract tests") && l.contains("Partial"))
        })
        .expect("non-tickable partial task should expose disabled checkbox with status");
    assert!(ro_partial.disabled);
    assert_eq!(ro_partial.toggled, Some(Toggled::False));

    let ro_done = checkboxes
        .iter()
        .find(|n| {
            n.label
                .as_deref()
                .is_some_and(|l| l.contains("Take vitamins") && l.contains("Done"))
        })
        .expect("non-tickable done task should expose disabled checkbox with Done status");
    assert!(ro_done.disabled);
    assert_eq!(ro_done.toggled, Some(Toggled::True));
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

#[test]
fn floating_quick_chat_pill_emits_open_action_and_clears_undo_toast_on_phone_and_desktop() {
    for size in [(1440.0, 900.0), (1280.0, 900.0), (390.0, 844.0)] {
        let mut day = parse_day_fixture();
        day.days[0].tasks[0].status = "partial".to_string();
        let mut state = ScheduleViewState::new(
            Some(day),
            Locale::En,
            Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry),
        );
        state.set_secretary(Some("Aria".to_string()), gm_ui::assets::SecretaryAvatar::F1);
        let _ = state
            .on_tick_clicked("2026-10-10", "task_d933ddcb74764bfd")
            .expect("optimistic tick");
        state.apply_tick_confirmed(&parse_tick_fixture());
        let _ = state.drain_actions();

        let mut spec = AppSpec::new(
            "gm_schedule quick chat pill test",
            size,
            || TestAppState {
                schedule: ScheduleViewState::default(),
                assets: None,
            },
            test_view,
        );
        assets::apply_spec_fonts(&mut spec);
        spec.setup = Some(|s: &mut TestAppState, waker| {
            s.assets = Some(AssetRegistry::load(waker, ""));
        });
        let app = App::new(spec).init(move || TestAppState {
            schedule: state.clone(),
            assets: None,
        });
        let mut harness = UiTestHarness::layout_only(
            app,
            HarnessConfig::default().size(size.0, size.1).scale(1.0),
        );
        if let Some(reg) = &harness.state().assets {
            reg.wait_ready();
        }
        harness.settle(20);

        // Narrower windows reach Quick Chat from the app header instead.
        if size.0 < 1400.0 {
            assert!(harness.presented("schedule-quick-chat-pill").is_none());
            continue;
        }
        let pill_rect = harness
            .presented("schedule-quick-chat-pill")
            .expect("floating QuickChatPill must be presented")
            .0;
        let toast_rect = harness
            .presented("schedule-undo-toast")
            .expect("active Undo toast must be presented")
            .0;

        let overlaps_x = pill_rect[0] < toast_rect[0] + toast_rect[2]
            && toast_rect[0] < pill_rect[0] + pill_rect[2];
        let overlaps_y = pill_rect[1] < toast_rect[1] + toast_rect[3]
            && toast_rect[1] < pill_rect[1] + pill_rect[3];
        assert!(
            !(overlaps_x && overlaps_y),
            "QuickChatPill {pill_rect:?} and Undo ToastBanner {toast_rect:?} must not overlap at {size:?}"
        );

        harness.assert_a11y_no_horizontal_overflow();
        harness.click_by_key("schedule-quick-chat-pill");
        assert_eq!(
            harness.state_mut().schedule.drain_actions(),
            vec![ScheduleAction::OpenQuickChat { prompt: None }]
        );
    }
}

fn make_harness_with_assets(
    schedule: ScheduleViewState,
    size: (f32, f32),
    scale: f32,
    dark: bool,
    reduced_motion: bool,
) -> UiTestHarness<TestAppState> {
    let mut spec = AppSpec::new(
        "gm_schedule assets test",
        size,
        || TestAppState {
            schedule: ScheduleViewState::default(),
            assets: None,
        },
        test_view,
    );
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(|s: &mut TestAppState, waker| {
        s.assets = Some(AssetRegistry::load(waker, ""));
    });
    let app = App::new(spec).init(move || TestAppState {
        schedule: schedule.clone(),
        assets: None,
    });
    let mut harness = UiTestHarness::layout_only(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .scale(scale)
            .dark(dark)
            .reduced_motion(reduced_motion),
    );
    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
    }
    harness.settle(24);
    harness
}

#[test]
fn standard_week_at_1280x720_fits_without_phantom_scroll_and_lines_up_with_masthead() {
    // Representative balanced 7-day week (5 events + 5 tasks distributed across the week,
    // matching `assets/readme/weekly-schedule.png`).
    let mut week = parse_week_fixture();
    for day in &mut week.days {
        day.events.clear();
        day.tasks.clear();
    }
    let sample_ev = |id: &str, title: &str, start: &str, place: &str, state: &str| ScheduleEvent {
        id: id.to_string(),
        title: title.to_string(),
        unknown_time: false,
        all_day: false,
        tbc: false,
        start: start.to_string(),
        start_label: start.to_string(),
        end: "11:00".to_string(),
        end_label: "11:00".to_string(),
        starts_at: None,
        ends_at: None,
        continues: false,
        state: state.to_string(),
        overlaps: vec![],
        place: place.to_string(),
        notes: String::new(),
        source: "custom".to_string(),
        timezone: "Europe/London".to_string(),
    };
    week.days[1].events.push(sample_ev(
        "e1",
        "Team check-in",
        "09:30",
        "Studio 2",
        "next",
    ));
    week.days[2]
        .events
        .push(sample_ev("e2", "Design review", "14:00", "Library", "next"));
    week.days[2]
        .events
        .push(sample_ev("e3", "Planning", "15:00", "Studio 1", "next"));
    week.days[3]
        .events
        .push(sample_ev("e4", "Dentist", "10:00", "Clinic", "past"));
    week.days[4].events.push(sample_ev(
        "e5",
        "Tea with Sam",
        "15:00",
        "Garden café",
        "next",
    ));
    let sample_task = |id: &str, title: &str, done: bool| gm_core::schedule::ScheduleTask {
        id: id.to_string(),
        task_id: Some(id.to_string()),
        revision: Some(1),
        title: title.to_string(),
        status: if done { "done" } else { "open" }.to_string(),
        done,
        tickable: true,
        kind: "todo".to_string(),
        icon: "project".to_string(),
        icon_hint: String::new(),
        category: Some("day".to_string()),
        section: "flexible".to_string(),
        optional: false,
        project: String::new(),
        cadence: String::new(),
        time_of_day: String::new(),
        time_label: String::new(),
        timezone: Some("Europe/London".to_string()),
        when: None,
        trigger_label: String::new(),
        due_date: None,
        due_at: None,
        due_soft: false,
        due_label: String::new(),
        marker: None,
        closed: false,
        detail: String::new(),
        report_detail: String::new(),
    };
    week.days[0]
        .tasks
        .push(sample_task("t1", "Review the outline", true));
    week.days[1]
        .tasks
        .push(sample_task("t2", "Draft methods", false));
    week.days[1]
        .tasks
        .push(sample_task("t3", "Take a short walk", false));
    week.days[1]
        .tasks
        .push(sample_task("t4", "Pick up books", true));
    week.days[5]
        .tasks
        .push(sample_task("t5", "Water plants", false));
    week.totals.events = 5;
    week.totals.tasks = 5;
    week.totals.done = 2;

    let mut state = ScheduleViewState::new(
        Some(week.clone()),
        Locale::En,
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
    );
    state.set_secretary(Some("Aria".to_string()), gm_ui::assets::SecretaryAvatar::F1);

    let harness = make_harness_with_assets(state, (1280.0, 720.0), 1.25, false, false);

    let vp = harness
        .presented("schedule-scroll")
        .expect("scroll viewport")
        .0;
    let content = harness
        .presented("schedule-page-content")
        .expect("page content")
        .0;
    let max_y = (content[3] - vp[3]).max(0.0);
    assert!(
        max_y <= 0.5,
        "standard 7-day week at 1280x720pt must have zero phantom scroll (max_y={max_y}, content_h={}, vp_h={})",
        content[3],
        vp[3]
    );
    assert!(!harness.state().schedule.needs_extra_clearance_for(true));

    // Toggling show_quick_chat_pill updates clearance immediately from stored metrics even without
    // a new layout callback, and same-mode refresh preserves the measured corner rect.
    let mut toggle_state = ScheduleViewState::new(
        Some(week.clone()),
        Locale::En,
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
    );
    toggle_state.record_pane_rect([0.0, 0.0, 1280.0, 720.0], false);
    toggle_state.record_page_rect([0.0, 0.0, 1280.0, 670.0], false);
    toggle_state.record_corner_rect([1000.0, 0.0, 200.0, 660.0], false);
    assert!(!toggle_state.needs_extra_clearance_for(false));
    assert!(toggle_state.needs_extra_clearance_for(true));
    toggle_state.set_schedule(week.clone());
    assert!(
        toggle_state.needs_extra_clearance_for(true),
        "same-mode schedule refresh must preserve valid corner measurement"
    );
    assert!(!toggle_state.needs_extra_clearance_for(false));

    let bar_opacity = harness
        .presented("schedule-scroll-scrollbar-hit")
        .map_or(0.0, |(_, opacity)| opacity);
    assert!(
        bar_opacity <= 0.01,
        "scrollbar hit strip must stay hidden when page fits (opacity={bar_opacity})"
    );

    // Sheet left/right edges match masthead padding (48pt at >= 1200pt).
    let sheet = harness
        .presented("schedule-week-grid")
        .expect("week sheet")
        .0;
    assert!(
        (sheet[0] - 48.0).abs() <= 1.0,
        "expected left sheet edge at 48pt, got {}",
        sheet[0]
    );
    assert!(
        ((1280.0 - (sheet[0] + sheet[2])) - 48.0).abs() <= 1.0,
        "expected right sheet edge 48pt from viewport right, got {}",
        1280.0 - (sheet[0] + sheet[2])
    );

    // At 1600pt width, max_w 1360pt with 48pt padding -> inner sheet width = 1360 - 96 = 1264pt.
    let wide_state = ScheduleViewState::new(
        Some(week),
        Locale::En,
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
    );
    let wide = make_harness_with_assets(wide_state, (1600.0, 720.0), 1.0, false, true);
    let wide_sheet = wide.presented("schedule-week-grid").expect("wide sheet").0;
    assert!(
        (wide_sheet[2] - 1264.0).abs() <= 1.0,
        "expected wide sheet width 1264pt (1360 - 96), got {}",
        wide_sheet[2]
    );
    assert!(
        (wide_sheet[0] - (1600.0 - 1264.0) * 0.5).abs() <= 1.0,
        "expected wide sheet centered, got x={}",
        wide_sheet[0]
    );
}

#[test]
fn busy_week_scrolls_and_reserves_quick_chat_clearance() {
    let mut week = parse_week_fixture();
    let last_idx = week.days.len() - 1;
    let last_date = week.days[last_idx].date.clone();
    for i in 0..12 {
        week.days[last_idx].events.push(ScheduleEvent {
            id: format!("busy-{i}"),
            title: format!("Working Session {i}"),
            unknown_time: false,
            all_day: false,
            tbc: false,
            start: format!("{:02}:00", 8 + (i % 10)),
            start_label: format!("{:02}:00", 8 + (i % 10)),
            end: format!("{:02}:45", 8 + (i % 10)),
            end_label: format!("{:02}:45", 8 + (i % 10)),
            starts_at: None,
            ends_at: None,
            continues: false,
            state: "next".to_string(),
            overlaps: vec![],
            place: "Studio".to_string(),
            notes: String::new(),
            source: "custom".to_string(),
            timezone: "Europe/London".to_string(),
        });
    }

    let mut state = ScheduleViewState::new(
        Some(week),
        Locale::En,
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
    );
    state.set_secretary(Some("Aria".to_string()), gm_ui::assets::SecretaryAvatar::F1);

    let mut harness = make_harness_with_assets(state, (1440.0, 720.0), 1.25, false, true);
    assert!(
        harness.state().schedule.needs_extra_clearance(),
        "overflowing busy week must enable bottom clearance"
    );

    let vp = harness
        .presented("schedule-scroll")
        .expect("scroll viewport")
        .0;
    let content = harness
        .presented("schedule-page-content")
        .expect("page content")
        .0;
    assert!(
        content[3] > vp[3] + 20.0,
        "busy week must overflow and scroll (content_h={}, vp_h={})",
        content[3],
        vp[3]
    );

    // Scroll all the way down and confirm the last event clears the floating Quick Chat pill.
    let target_key = format!("week-event-{last_date}-busy-11");
    let ev_rect = harness.presented(&target_key).expect("last busy event").0;
    let pill_rect = harness
        .presented("schedule-quick-chat-pill")
        .expect("quick chat pill")
        .0;
    let max_scroll = (content[3] - vp[3]).max(0.0);
    let scrolled_ev_bottom = ev_rect[1] + ev_rect[3] - max_scroll;
    assert!(
        scrolled_ev_bottom <= pill_rect[1],
        "after scrolling to bottom, last event bottom ({scrolled_ev_bottom}) must clear Quick Chat pill top ({})",
        pill_rect[1]
    );

    harness.runtime_mut().check_live_only(false);
}

#[test]
fn day_view_panels_end_level_in_soft_and_pixel() {
    for style in [StyleKind::Soft, StyleKind::Pixel] {
        let day = parse_day_fixture();
        let state = ScheduleViewState::new(
            Some(day),
            Locale::En,
            Appearance::new(style, DayScheme::MorningSky, NightScheme::Starry),
        );
        let harness = make_harness(state, (1280.0, 720.0), false, true);
        let events_rect = harness
            .presented("day-events-panel")
            .expect("events panel")
            .0;
        let tasks_rect = harness.presented("day-tasks-panel").expect("tasks panel").0;
        let events_bottom = events_rect[1] + events_rect[3];
        let tasks_bottom = tasks_rect[1] + tasks_rect[3];
        assert!(
            (events_bottom - tasks_bottom).abs() <= 0.5,
            "day view panels must end level in {style:?}: events_bottom={events_bottom}, tasks_bottom={tasks_bottom}"
        );
    }
}

#[test]
fn phone_week_strip_reports_unavailable_instead_of_plans_on_calendar_error() {
    let mut week = parse_week_fixture();
    week.calendar_error = true;
    for day in &mut week.days {
        day.events.clear();
        day.tasks.clear();
        day.holidays.clear();
    }
    let state = ScheduleViewState::new(Some(week.clone()), Locale::En, Appearance::default());
    let harness = make_harness(state, (390.0, 844.0), false, true);

    let img_nodes = harness.find_by_role(Role::Image);
    for day in &week.days {
        let label = img_nodes
            .iter()
            .filter_map(|n| n.label.as_deref())
            .find(|l| l.contains(day.labels.day.as_str()))
            .unwrap_or_else(|| {
                panic!(
                    "expected strip label for {} (day={})",
                    day.date, day.labels.day
                )
            });
        assert!(
            label.contains("schedule unavailable"),
            "calendar_error day must announce 'schedule unavailable', got {label:?}"
        );
        assert!(
            !label.contains("has plans"),
            "calendar_error day must not announce 'has plans', got {label:?}"
        );
    }
}

#[test]
fn week_sheet_columns_are_equal_and_end_level_even_on_a_sparse_week() {
    for style in [StyleKind::Soft, StyleKind::Pixel] {
        for sparse in [false, true] {
            let mut week = parse_week_fixture();
            if sparse {
                for day in week.days.iter_mut().filter(|d| !d.is_today) {
                    day.events.clear();
                    day.tasks.clear();
                }
            }
            let rects_at = |size: (f32, f32)| -> Vec<[f32; 4]> {
                let state = ScheduleViewState::new(
                    Some(week.clone()),
                    Locale::En,
                    Appearance::new(style, DayScheme::Warm, NightScheme::Starry),
                );
                let h = make_harness(state, size, false, true);
                week.days
                    .iter()
                    .map(|d| h.presented(&format!("week-day-{}", d.date)).unwrap().0)
                    .collect()
            };
            let same = |a: f32, b: f32| (a - b).abs() <= 0.5;

            let days = rects_at((1280.0, 900.0));
            for day in &days {
                assert!(
                    same(day[1], days[0][1])
                        && same(day[2], days[0][2])
                        && same(day[3], days[0][3]),
                    "desktop days must share top, width and height ({style:?}): {days:?}"
                );
            }

            let days = rects_at((840.0, 1100.0));
            for pair in days.chunks(2) {
                assert!(
                    same(pair[0][2], days[0][2]),
                    "tablet days must share a width ({style:?}): {days:?}"
                );
                if let [left, right] = pair {
                    assert!(
                        same(left[1], right[1])
                            && same(left[2], right[2])
                            && same(left[3], right[3]),
                        "tablet pairs must end level ({style:?}): {days:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn phone_week_jump_button_says_this_week() {
    let state = ScheduleViewState::new(
        Some(parse_week_fixture()),
        Locale::En,
        Appearance::default(),
    );
    let harness = make_harness(state, (390.0, 844.0), false, true);
    assert!(
        harness
            .find_by_role_and_name(Role::Button, "This week")
            .is_some()
    );
}
