//! GoodMorning Schedule 2× HiDPI cute visual preview generator (`gm_schedule`).
//!
//! Renders 5 crisp 2× HiDPI showcase PNGs covering Week unified cream sheet & Day editorial views,
//! Soft & Pixel themes, EN & `zh-CN` localization, desktop, tablet & phone viewports, cute `DeskIcon` /
//! `TodoIcon` artwork, `TaskCheckMarker` rings (`○` / `◐` / `✓`), floating portrait
//! `QuickChatPill`, and active Undo toasts:
//!
//! 1. `schedule-cute-week-soft-warm-en.png` (`1280×950`, Week view, Soft Warm Day, EN)
//! 2. `schedule-cute-day-pixel-picnic-zh.png` (`1280×900`, Day view + Undo toast, Pixel Picnic Day, `zh-CN`)
//! 3. `schedule-cute-phone-starry-en.png` (`390×844`, Day view, Soft Starry Night Phone, EN)
//! 4. `schedule-cute-phone-pixel-night-en.png` (`390×844`, Day view + Undo toast, Pixel Grass Block Night Phone, EN)
//! 5. `schedule-cute-week-tablet-warm-en.png` (`820×1180`, Week view, Soft Warm Day, EN)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_schedule \
//!     --features tooling --example schedule_preview -- "$OUT_DIR"

use std::path::{Path, PathBuf};

use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::schedule::{
    ScheduleEvent, ScheduleHoliday, ScheduleResponse, ScheduleTask, ScheduleTickResponse, TaskWhen,
};
use gm_schedule::{ScheduleViewState, schedule_view};
use gm_ui::assets::{self, AssetRegistry, SecretaryAvatar};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::{App, AppSpec, Cx, El};

const WEEK_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/schedule_week.json");
const DAY_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/schedule_day.json");

struct PreviewAppState {
    schedule: ScheduleViewState,
    assets: Option<AssetRegistry>,
}

fn preview_view(state: &PreviewAppState, cx: &mut Cx<PreviewAppState>) -> El {
    schedule_view(&state.schedule, cx, state.assets.as_ref(), |s| {
        &mut s.schedule
    })
}

fn render_preview(
    out_dir: &Path,
    filename: &str,
    size: (f32, f32),
    is_night: bool,
    initial_state: ScheduleViewState,
) {
    let mut spec = AppSpec::new(
        "GoodMorning Schedule Preview",
        size,
        || PreviewAppState {
            schedule: ScheduleViewState::default(),
            assets: None,
        },
        preview_view,
    );
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(|s: &mut PreviewAppState, waker| {
        s.assets = Some(AssetRegistry::load(waker, ""));
    });

    let app = App::new(spec).init(move || PreviewAppState {
        schedule: initial_state.clone(),
        assets: None,
    });
    let mut harness = UiTestHarness::new(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .scale(2.0)
            .dark(is_night),
    )
    .expect("create UiTestHarness");

    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
    }
    harness.settle(24);
    harness.assert_a11y_no_horizontal_overflow();

    let out_path = out_dir.join(filename);
    let (w, h, bytes) = harness
        .save_png(&out_path)
        .expect("save schedule preview PNG");
    println!("rendered {} ({w}x{h}, {bytes} bytes)", out_path.display());
}

#[allow(clippy::too_many_arguments)]
fn make_task(
    id: &str,
    task_id: &str,
    title: &str,
    status: &str,
    icon: &str,
    project: &str,
    due_label: &str,
    optional: bool,
) -> ScheduleTask {
    ScheduleTask {
        id: id.to_string(),
        task_id: Some(task_id.to_string()),
        revision: Some(2),
        title: title.to_string(),
        status: status.to_string(),
        done: status == "done",
        tickable: true,
        kind: if icon == "routine" { "routine" } else { "todo" }.to_string(),
        icon: icon.to_string(),
        icon_hint: String::new(),
        category: Some("day".to_string()),
        section: if optional { "nice-to-do" } else { "flexible" }.to_string(),
        optional,
        project: project.to_string(),
        cadence: String::new(),
        time_of_day: String::new(),
        time_label: String::new(),
        timezone: Some("Europe/London".to_string()),
        when: None,
        trigger_label: String::new(),
        due_date: None,
        due_at: None,
        due_soft: false,
        due_label: due_label.to_string(),
        marker: None,
        closed: false,
        detail: String::new(),
        report_detail: String::new(),
    }
}

fn make_event(
    id: &str,
    title: &str,
    start: &str,
    end: &str,
    place: &str,
    tbc: bool,
    overlaps: Vec<String>,
) -> ScheduleEvent {
    ScheduleEvent {
        id: id.to_string(),
        title: title.to_string(),
        unknown_time: tbc,
        all_day: false,
        tbc,
        start: start.to_string(),
        start_label: if tbc { "TBC" } else { start }.to_string(),
        end: end.to_string(),
        end_label: end.to_string(),
        starts_at: None,
        ends_at: None,
        continues: false,
        state: if tbc { "tbc" } else { "next" }.to_string(),
        overlaps,
        place: place.to_string(),
        notes: String::new(),
        source: if tbc { "draft" } else { "custom" }.to_string(),
        timezone: "Europe/London".to_string(),
    }
}

/// Preview 1 (`schedule-cute-week-soft-warm-en.png`): Soft Warm Day unified cream calendar sheet
/// inspired directly by `assets/readme/weekly-schedule.png`.
fn build_cute_week_soft_warm_en() -> ScheduleViewState {
    let mut week: ScheduleResponse =
        serde_json::from_str(WEEK_FIXTURE).expect("valid schedule_week.json");

    // Shift week dates to Mon 12 .. Sun 18 with Tue 13 as Today (matching `weekly-schedule.png`!)
    let labels = [
        ("2026-10-12", "12", "Mon", "Monday, October 12", false),
        ("2026-10-13", "13", "Tue", "Tuesday, October 13", true),
        ("2026-10-14", "14", "Wed", "Wednesday, October 14", false),
        ("2026-10-15", "15", "Thu", "Thursday, October 15", false),
        ("2026-10-16", "16", "Fri", "Friday, October 16", false),
        ("2026-10-17", "17", "Sat", "Saturday, October 17", false),
        ("2026-10-18", "18", "Sun", "Sunday, October 18", false),
    ];
    week.heading = Some("October 2026".to_string());
    week.range_label = Some("12 – 18".to_string());
    week.checked = Some("10:30".to_string());
    week.today = Some("2026-10-13".to_string());

    for (day, (date, num, wd, full, is_today)) in week.days.iter_mut().zip(labels) {
        day.date = date.to_string();
        day.is_today = is_today;
        day.is_past = date < "2026-10-13";
        day.is_future = date > "2026-10-13";
        day.labels.day = num.to_string();
        day.labels.weekday = wd.to_string();
        day.labels.full = full.to_string();
        day.labels.weekday_date = format!("{wd}, Oct {num}");
        day.events.clear();
        day.tasks.clear();
        day.holidays.clear();
    }

    // Mon 12: completed task
    week.days[0].tasks.push(make_task(
        "oc_mon_1",
        "task_mon_1",
        "Review the outline",
        "done",
        "project",
        "Atlas",
        "",
        false,
    ));

    // Tue 13 (Today): cozy Team check-in + rich mix of partial, open, optional, and done tasks
    week.days[1].events.push(make_event(
        "ev-tue-checkin",
        "Team check-in",
        "09:30",
        "10:15",
        "Studio 2",
        false,
        vec![],
    ));
    week.days[1].tasks.push(make_task(
        "oc_tue_1",
        "task_tue_1",
        "Draft the methods",
        "partial",
        "project",
        "Atlas",
        "Due: Fri, Oct 16",
        false,
    ));
    week.days[1].tasks.push(make_task(
        "oc_tue_2",
        "task_tue_2",
        "Prepare comparison figure",
        "open",
        "prep",
        "Atlas",
        "Due: Fri, Oct 16",
        false,
    ));
    week.days[1].tasks.push(make_task(
        "oc_tue_3",
        "task_tue_3",
        "Take a short walk",
        "open",
        "routine",
        "",
        "",
        true,
    ));
    week.days[1].tasks.push(make_task(
        "oc_tue_4",
        "task_tue_4",
        "Water the balcony plants",
        "open",
        "oneoff",
        "",
        "",
        false,
    ));
    week.days[1].tasks.push(make_task(
        "oc_tue_5",
        "task_tue_5",
        "Pick up library books",
        "done",
        "oneoff",
        "",
        "",
        false,
    ));

    // Wed 14: two events (one overlapping) + prep task
    week.days[2].events.push(make_event(
        "ev-wed-design",
        "Design review",
        "14:00",
        "14:45",
        "Library",
        false,
        vec!["Planning workshop".to_string()],
    ));
    week.days[2].events.push(make_event(
        "ev-wed-plan",
        "Planning workshop",
        "14:30",
        "15:30",
        "Studio 1",
        false,
        vec!["Design review".to_string()],
    ));
    week.days[2].tasks.push(make_task(
        "oc_wed_1",
        "task_wed_1",
        "Prepare review slides",
        "open",
        "deadline",
        "Atlas",
        "Due: Thu, Oct 15",
        false,
    ));

    // Thu 15: TBC appointment
    week.days[3].events.push(make_event(
        "ev-thu-dentist",
        "Dentist",
        "",
        "",
        "Town Clinic",
        true,
        vec![],
    ));

    // Fri 16: Tea with Sam
    week.days[4].events.push(make_event(
        "ev-fri-tea",
        "Tea with Sam",
        "15:00",
        "16:00",
        "Garden café",
        false,
        vec![],
    ));

    // Sat 17: gentle weekend routine
    week.days[5].tasks.push(make_task(
        "oc_sat_1",
        "task_sat_1",
        "Water the balcony plants",
        "open",
        "routine",
        "",
        "",
        false,
    ));

    week.totals.events = week.days.iter().map(|d| d.events.len()).sum();
    week.totals.tasks = week.days.iter().map(|d| d.tasks.len()).sum();
    week.recount_done();

    let mut state = ScheduleViewState::new(
        Some(week),
        Locale::En,
        Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry),
    );
    state.set_clock("10:30", EditionKind::Gm);
    state.set_secretary(Some("Aria".to_string()), SecretaryAvatar::F1);
    state
}

/// Preview 2 (`schedule-cute-day-pixel-picnic-zh.png`): Pixel Picnic Day (`zh-CN`) with gingham
/// tablecloth, berry 3D bevels, unified `DeskIcon` icons inside Pixel frames, editorial headers,
/// and active Undo toast.
fn build_cute_day_pixel_picnic_zh_with_undo() -> ScheduleViewState {
    let mut day: ScheduleResponse =
        serde_json::from_str(DAY_FIXTURE).expect("valid schedule_day.json");
    day.heading = Some("10月10日星期六".to_string());
    day.range_label = Some("10月10日".to_string());
    day.relative_label = Some("今天".to_string());
    day.timezone = Some("Asia/Shanghai".to_string());
    day.checked = Some("10:30".to_string());

    let d = &mut day.days[0];
    d.labels.full = "10月10日星期六".to_string();
    d.labels.weekday = "周六".to_string();
    d.labels.weekday_date = "10月10日周六".to_string();
    d.holidays.push(ScheduleHoliday {
        kind: "workday".to_string(),
        title: "调休上班日".to_string(),
    });

    d.events[0].title = "团队季度峰会".to_string();
    d.events[0].start_label = "全天".to_string();
    d.events[0].place = "总部主会场".to_string();

    d.events[1].title = "牙科复诊确认".to_string();
    d.events[1].start_label = "时间待确认".to_string();
    d.events[1].place = "阳光诊所".to_string();
    d.events[1].notes = "上午打电话确认具体时段".to_string();
    d.events[1].timezone = "Asia/Shanghai".to_string();

    d.events[2].title = "架构同步评审".to_string();
    d.events[2].place = "4B 会议室".to_string();
    d.events[2].notes = "核对 gm_core 接口契约与撤销回滚流程".to_string();
    d.events[2].overlaps = vec!["视觉设计走查".to_string()];

    d.events[3].title = "视觉设计走查".to_string();
    d.events[3].place = "线上会议".to_string();
    d.events[3].overlaps = vec!["架构同步评审".to_string()];

    d.events.push(ScheduleEvent {
        id: "ev-zh-afternoon".to_string(),
        title: "版本发布前验收".to_string(),
        unknown_time: false,
        all_day: false,
        tbc: false,
        start: "15:00".to_string(),
        start_label: "15:00".to_string(),
        end: "16:00".to_string(),
        end_label: "16:00".to_string(),
        starts_at: None,
        ends_at: None,
        continues: false,
        state: "next".to_string(),
        overlaps: vec![],
        place: "3A 讨论室".to_string(),
        notes: String::new(),
        source: "custom".to_string(),
        timezone: "Asia/Shanghai".to_string(),
    });
    day.totals.events = d.events.len();

    d.tasks[0].title = "补齐 gm_core 契约测试".to_string();
    d.tasks[0].project = "GoodMorning".to_string();
    d.tasks[0].time_label = "上午".to_string();
    d.tasks[0].due_label = "截止：10月12日周一".to_string();
    d.tasks[0].status = "partial".to_string();

    d.tasks[1].title = "记得吃维生素".to_string();
    d.tasks[1].cadence = "每天".to_string();
    d.tasks[1].timezone = Some("Asia/Shanghai".to_string());
    d.tasks[1].trigger_label = "提醒条件：在 08:00（Asia/Shanghai）之前开始准备早报".to_string();
    d.tasks[1].when = Some(TaskWhen {
        morning_before: Some("08:00".to_string()),
    });

    d.tasks.push(ScheduleTask {
        id: "oc_zh_extra".to_string(),
        task_id: Some("task_zh_extra".to_string()),
        revision: Some(2),
        title: "整理晚报天气图表配色".to_string(),
        status: "partial".to_string(),
        done: false,
        tickable: true,
        kind: "todo".to_string(),
        icon: "prep".to_string(),
        icon_hint: "准备工作".to_string(),
        category: Some("day".to_string()),
        section: "nice-to-do".to_string(),
        optional: true,
        project: "UI 迁移".to_string(),
        cadence: String::new(),
        time_of_day: "afternoon".to_string(),
        time_label: "下午".to_string(),
        timezone: Some("Asia/Shanghai".to_string()),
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
    });
    d.tasks.push(ScheduleTask {
        id: "oc_zh_settled".to_string(),
        task_id: Some("task_zh_settled".to_string()),
        revision: Some(4),
        title: "晨间喝水拉伸".to_string(),
        status: "done".to_string(),
        done: true,
        tickable: true,
        kind: "routine".to_string(),
        icon: "routine".to_string(),
        icon_hint: "每天重复".to_string(),
        category: Some("routine".to_string()),
        section: "flexible".to_string(),
        optional: false,
        project: String::new(),
        cadence: "每天".to_string(),
        time_of_day: "morning".to_string(),
        time_label: "上午".to_string(),
        timezone: Some("Asia/Shanghai".to_string()),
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
    });
    day.totals.tasks = d.tasks.len();
    day.recount_done();

    let mut state = ScheduleViewState::new(
        Some(day),
        Locale::ZhCn,
        Appearance::new(StyleKind::Pixel, DayScheme::Picnic, NightScheme::Picnic),
    );
    state.set_clock("10:30", EditionKind::Gm);
    state.set_secretary(Some("小雅".to_string()), SecretaryAvatar::F1);

    // Trigger real optimistic tick + server confirmation so the active Undo ToastBanner renders
    // while holding the just-ticked row in place ("rows never move under the finger")!
    let _ = state
        .on_tick_clicked("2026-10-10", "task_d933ddcb74764bfd")
        .expect("optimistic tick");
    state.apply_tick_confirmed(&ScheduleTickResponse {
        saved: true,
        id: "task_d933ddcb74764bfd".to_string(),
        date: "2026-10-10".to_string(),
        done: true,
        revision: 2,
    });
    let _ = state.drain_actions();
    state
}

/// 3. `schedule-cute-phone-starry-en.png`: Soft Starry Night phone Day view at 21:15.
fn build_cute_phone_starry_en() -> ScheduleViewState {
    let mut day: ScheduleResponse =
        serde_json::from_str(DAY_FIXTURE).expect("valid schedule_day.json");
    day.theme = EditionKind::Gn;
    day.checked = Some("21:15".to_string());

    let d = &mut day.days[0];
    d.events[2].state = "past".to_string();
    d.events[3].state = "past".to_string();
    d.events.push(ScheduleEvent {
        id: "ev-evening-now".to_string(),
        title: "Evening Wind-down & Reading".to_string(),
        unknown_time: false,
        all_day: false,
        tbc: false,
        start: "21:00".to_string(),
        start_label: "21:00".to_string(),
        end: "22:00".to_string(),
        end_label: "22:00".to_string(),
        starts_at: None,
        ends_at: None,
        continues: false,
        state: "now".to_string(),
        overlaps: vec![],
        place: "Study".to_string(),
        notes: "Finish chapter 6 before lights out".to_string(),
        source: "custom".to_string(),
        timezone: "Europe/London".to_string(),
    });
    d.events.push(ScheduleEvent {
        id: "ev-evening-next".to_string(),
        title: "Prepare Tomorrow's Bag".to_string(),
        unknown_time: false,
        all_day: false,
        tbc: false,
        start: "22:30".to_string(),
        start_label: "22:30".to_string(),
        end: "22:45".to_string(),
        end_label: "22:45".to_string(),
        starts_at: None,
        ends_at: None,
        continues: false,
        state: "next".to_string(),
        overlaps: vec![],
        place: "Hallway".to_string(),
        notes: String::new(),
        source: "custom".to_string(),
        timezone: "Europe/London".to_string(),
    });
    day.totals.events = d.events.len();
    d.tasks[0].status = "partial".to_string();

    let mut state = ScheduleViewState::new(
        Some(day),
        Locale::En,
        Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry),
    );
    state.set_clock("21:15", EditionKind::Gn);
    state.set_secretary(Some("Aria".to_string()), SecretaryAvatar::F1);
    state
}

/// 4. `schedule-cute-phone-pixel-night-en.png`: Pixel Grass Block Night phone Day view + Undo toast.
fn build_cute_phone_pixel_night_en() -> ScheduleViewState {
    let mut state = build_cute_phone_starry_en();
    state.set_appearance(Appearance::new(
        StyleKind::Pixel,
        DayScheme::GrassBlock,
        NightScheme::GrassBlock,
    ));
    let _ = state
        .on_tick_clicked("2026-10-10", "task_d933ddcb74764bfd")
        .expect("optimistic tick");
    state.apply_tick_confirmed(&ScheduleTickResponse {
        saved: true,
        id: "task_d933ddcb74764bfd".to_string(),
        date: "2026-10-10".to_string(),
        done: true,
        revision: 2,
    });
    let _ = state.drain_actions();
    state
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-schedule-previews"));
    std::fs::create_dir_all(&out_dir).expect("create preview output dir");

    render_preview(
        &out_dir,
        "schedule-cute-week-soft-warm-en.png",
        (1280.0, 950.0),
        false,
        build_cute_week_soft_warm_en(),
    );
    render_preview(
        &out_dir,
        "schedule-cute-week-tablet-warm-en.png",
        (820.0, 1180.0),
        false,
        build_cute_week_soft_warm_en(),
    );
    render_preview(
        &out_dir,
        "schedule-cute-day-pixel-picnic-zh.png",
        (1280.0, 900.0),
        false,
        build_cute_day_pixel_picnic_zh_with_undo(),
    );
    render_preview(
        &out_dir,
        "schedule-cute-phone-starry-en.png",
        (390.0, 844.0),
        true,
        build_cute_phone_starry_en(),
    );
    render_preview(
        &out_dir,
        "schedule-cute-phone-pixel-night-en.png",
        (390.0, 844.0),
        true,
        build_cute_phone_pixel_night_en(),
    );
}
