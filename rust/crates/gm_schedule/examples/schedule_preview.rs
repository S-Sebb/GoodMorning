//! GoodMorning Schedule 2× HiDPI visual preview generator (`gm_schedule`).
//!
//! Renders 4 crisp 2× HiDPI showcase PNGs covering Week & Day views, Soft & Pixel themes,
//! EN & `zh-CN` localization, desktop & phone viewports, optimistic ticks, and active Undo toasts:
//!
//! 1. `schedule-week-soft-morning-en.png` (`1280×900`, Week view, Soft Morning Sky Day, EN)
//! 2. `schedule-day-pixel-grass-zh.png` (`1280×900`, Day view + Undo toast, Pixel Grass Block, `zh-CN`)
//! 3. `schedule-phone-soft-starry-en.png` (`390×844`, Day view, Soft Starry Night at 21:15, EN)
//! 4. `schedule-phone-undo-pixel-night-en.png` (`390×844`, Day view + mobile Undo toast, Pixel Grass Block Night, EN)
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
use gm_ui::assets::{self, AssetRegistry};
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

fn build_rich_week_en() -> ScheduleViewState {
    let mut week: ScheduleResponse =
        serde_json::from_str(WEEK_FIXTURE).expect("valid schedule_week.json");

    week.days[0].holidays.push(ScheduleHoliday {
        kind: "holiday".to_string(),
        title: "Autumn Holiday".to_string(),
    });
    week.days[0].events.push(ScheduleEvent {
        id: "ev-mon-standup".to_string(),
        title: "Weekly Kickoff".to_string(),
        unknown_time: false,
        all_day: false,
        tbc: false,
        start: "09:30".to_string(),
        start_label: "09:30".to_string(),
        end: "10:15".to_string(),
        end_label: "10:15".to_string(),
        starts_at: None,
        ends_at: None,
        continues: false,
        state: "past".to_string(),
        overlaps: vec![],
        place: "Studio A".to_string(),
        notes: String::new(),
        source: "custom".to_string(),
        timezone: "Europe/London".to_string(),
    });
    week.days[2].events.push(ScheduleEvent {
        id: "ev-wed-demo".to_string(),
        title: "Rune UI Demo".to_string(),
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
        state: "past".to_string(),
        overlaps: vec![],
        place: "Main Hall".to_string(),
        notes: String::new(),
        source: "custom".to_string(),
        timezone: "Europe/London".to_string(),
    });
    week.days[2].tasks.push(ScheduleTask {
        id: "oc_wed_1".to_string(),
        task_id: Some("task_wed_1".to_string()),
        revision: Some(2),
        title: "Audit theme contrast".to_string(),
        status: "done".to_string(),
        done: true,
        tickable: true,
        kind: "todo".to_string(),
        icon: "project".to_string(),
        icon_hint: "Project step".to_string(),
        category: Some("day".to_string()),
        section: "flexible".to_string(),
        optional: false,
        project: "GoodMorning".to_string(),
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
    });
    week.days[4].tasks.push(ScheduleTask {
        id: "oc_fri_1".to_string(),
        task_id: Some("task_fri_1".to_string()),
        revision: Some(1),
        title: "Prepare release notes".to_string(),
        status: "partial".to_string(),
        done: false,
        tickable: true,
        kind: "todo".to_string(),
        icon: "project".to_string(),
        icon_hint: "Project step".to_string(),
        category: Some("day".to_string()),
        section: "flexible".to_string(),
        optional: false,
        project: "Release".to_string(),
        cadence: String::new(),
        time_of_day: "afternoon".to_string(),
        time_label: "In the afternoon".to_string(),
        timezone: Some("Europe/London".to_string()),
        when: None,
        trigger_label: String::new(),
        due_date: Some("2026-10-12".to_string()),
        due_at: None,
        due_soft: true,
        due_label: "Soft target: Mon, Oct 12".to_string(),
        marker: None,
        closed: false,
        detail: String::new(),
        report_detail: String::new(),
    });
    week.days[6].events.push(ScheduleEvent {
        id: "ev-sun-walk".to_string(),
        title: "Park Stroll".to_string(),
        unknown_time: false,
        all_day: false,
        tbc: false,
        start: "11:00".to_string(),
        start_label: "11:00".to_string(),
        end: "12:30".to_string(),
        end_label: "12:30".to_string(),
        starts_at: None,
        ends_at: None,
        continues: false,
        state: "next".to_string(),
        overlaps: vec![],
        place: "Kew Gardens".to_string(),
        notes: String::new(),
        source: "custom".to_string(),
        timezone: "Europe/London".to_string(),
    });
    week.totals.events = 7;
    week.totals.tasks = 4;
    week.totals.done = 1;

    let mut state = ScheduleViewState::new(
        Some(week),
        Locale::En,
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
    );
    state.set_clock("10:30", EditionKind::Gm);
    state
}

fn build_day_pixel_grass_zh_with_undo() -> ScheduleViewState {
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

    // Localize fixture events & add an afternoon upcoming event so Now · 10:30 separates started vs next!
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

    // Optional task + one already-settled Done task so both held-in-place Undo and Done fold show cleanly.
    d.tasks.push(ScheduleTask {
        id: "oc_zh_extra".to_string(),
        task_id: Some("task_zh_extra".to_string()),
        revision: Some(2),
        title: "整理晚报天气图表配色".to_string(),
        status: "open".to_string(),
        done: false,
        tickable: true,
        kind: "todo".to_string(),
        icon: "project".to_string(),
        icon_hint: "项目步骤".to_string(),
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
        Appearance::new(
            StyleKind::Pixel,
            DayScheme::GrassBlock,
            NightScheme::GrassBlock,
        ),
    );
    state.set_clock("10:30", EditionKind::Gm);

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

fn build_phone_soft_starry_en() -> ScheduleViewState {
    let mut day: ScheduleResponse =
        serde_json::from_str(DAY_FIXTURE).expect("valid schedule_day.json");
    day.theme = EditionKind::Gn;
    day.checked = Some("21:15".to_string());

    // Coherent evening timeline at 21:15: morning 09:00/10:00 events are ended ("past"),
    // 21:00 evening session is ongoing ("now"), and 22:30 is upcoming ("next").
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
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
    );
    state.set_clock("21:15", EditionKind::Gn);
    state
}

fn build_phone_undo_pixel_night_en() -> ScheduleViewState {
    let mut state = build_phone_soft_starry_en();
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
        "schedule-week-soft-morning-en.png",
        (1280.0, 900.0),
        false,
        build_rich_week_en(),
    );
    render_preview(
        &out_dir,
        "schedule-day-pixel-grass-zh.png",
        (1280.0, 900.0),
        false,
        build_day_pixel_grass_zh_with_undo(),
    );
    render_preview(
        &out_dir,
        "schedule-phone-soft-starry-en.png",
        (390.0, 844.0),
        true,
        build_phone_soft_starry_en(),
    );
    render_preview(
        &out_dir,
        "schedule-phone-undo-pixel-night-en.png",
        (390.0, 844.0),
        true,
        build_phone_undo_pixel_night_en(),
    );
}
