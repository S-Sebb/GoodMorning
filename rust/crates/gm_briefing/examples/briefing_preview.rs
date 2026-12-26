//! Renders 5 crisp 2× HiDPI visual previews of `gm_briefing`:
//! 1. `briefing-desktop-soft-morning-en.png` (1280×1000, Soft Morning Sky Day, EN)
//! 2. `briefing-desktop-pixel-grass-zh.png` (1280×1000, Pixel Grass Block Day, zh-CN)
//! 3. `briefing-phone-soft-starry-en.png` (390×844, Soft Starry Night, EN)
//! 4. `briefing-desktop-bento-news-pixel-night.png` (1280×1000, Pixel Grass Block Night, EN — Bento News/Events/Tasks/Reminders/Stocks)
//! 5. `briefing-evening-checkin-en.png` (1280×1000, Soft Starry Night, EN — Evening Check-in + Permission card)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_briefing \
//!     --features tooling --example briefing_preview -- "$OUT_DIR"

use std::path::{Path, PathBuf};

use gm_briefing::{BriefingViewState, briefing_view};
use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::briefing::{BriefingBlock, BriefingJob, CheckinState, EditionResponse, WeatherHourly};
use gm_core::chat::{PermissionRequest, QuestionField, QuestionOption};
use gm_core::format::compute_weather_y_scale;
use gm_ui::assets::{self, AssetRegistry};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::{App, AppSpec, Cx, El};

const MORNING_EN_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_morning_en.json");
const EVENING_ZH_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_evening_zh.json");

struct PreviewHost {
    briefing: BriefingViewState,
    assets: Option<AssetRegistry>,
}

impl Default for PreviewHost {
    fn default() -> Self {
        Self {
            briefing: BriefingViewState::error(
                EditionKind::Gm,
                None,
                "preview",
                Appearance::default(),
                Locale::En,
            ),
            assets: None,
        }
    }
}

fn preview_view(s: &PreviewHost, cx: &mut Cx<PreviewHost>) -> El {
    briefing_view(
        &s.briefing,
        s.assets.as_ref(),
        cx,
        |st: &mut PreviewHost| &mut st.briefing,
        |_, _| {},
    )
}

/// Applies a realistic diurnal temperature curve (12°C morning -> 20°C mid-afternoon peak ->
/// 14°C late evening) and realistic good/moderate AQI progression so summary cards and hourly
/// charts are 100% consistent in previews.
fn apply_realistic_hourly_curve(hourly: &mut WeatherHourly, low_c: f64, high_c: f64) {
    let curve: [f64; 18] = [
        0.00, 0.05, 0.16, 0.34, 0.56, 0.74, 0.88, 0.96, 1.00, 0.94, 0.84, 0.70, 0.56, 0.44, 0.35,
        0.28, 0.22, 0.18,
    ];
    let precip: [f64; 18] = [
        10.0, 10.0, 12.0, 15.0, 20.0, 35.0, 65.0, 58.0, 42.0, 20.0, 15.0, 10.0, 10.0, 8.0, 8.0,
        5.0, 5.0, 5.0,
    ];
    let aqi_vals: [f64; 18] = [
        34.0, 36.0, 38.0, 42.0, 46.0, 52.0, 58.0, 55.0, 48.0, 44.0, 41.0, 39.0, 38.0, 37.0, 36.0,
        35.0, 34.0, 34.0,
    ];
    let span = (high_c - low_c).max(2.0);
    let mut rounded = Vec::with_capacity(hourly.points.len());
    for (idx, pt) in hourly.points.iter_mut().enumerate() {
        let f = curve[idx % curve.len()];
        let t = low_c + f * span;
        pt.temperature_c = (t * 10.0).round() / 10.0;
        pt.temperature_rounded = t.round() as i32;
        pt.precip_prob_pct = precip[idx % precip.len()];
        pt.wet = pt.precip_prob_pct >= hourly.wet_threshold_pct;
        pt.aqi = Some(aqi_vals[idx % aqi_vals.len()]);
        rounded.push(pt.temperature_rounded);
    }
    if let Some(scale) = compute_weather_y_scale(&rounded) {
        hourly.y_scale = scale;
    }
}

fn render_preview(
    out_dir: &Path,
    filename: &str,
    mut briefing: BriefingViewState,
    size: (f32, f32),
    dark: bool,
) {
    briefing.reduced_motion_override = Some(true);
    let mut spec = AppSpec::new(
        "GoodMorning Briefing Preview",
        size,
        PreviewHost::default,
        preview_view,
    );
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(|s: &mut PreviewHost, waker| {
        s.assets = Some(AssetRegistry::load(waker, ""));
    });
    let app = App::new(spec).init(move || PreviewHost {
        briefing,
        assets: None,
    });

    let cfg = HarnessConfig::default()
        .size(size.0, size.1)
        .scale(2.0)
        .dark(dark)
        .reduced_motion(true);
    let mut harness = UiTestHarness::new(app, cfg).expect("create headless stepper");
    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
        reg.desk_anim.pause();
        reg.desk_anim.seek_frame(12);
    }
    harness.step_frames(6);
    harness.assert_a11y_no_horizontal_overflow();

    let out_path = out_dir.join(filename);
    let (w, h, bytes) = harness
        .save_png(&out_path)
        .expect("save 2x HiDPI briefing preview PNG");
    println!(
        "Rendered {} ({w}x{h} px, {:.1} KiB)",
        out_path.display(),
        bytes as f64 / 1024.0
    );
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-briefing-previews"));
    std::fs::create_dir_all(&out_dir).expect("create output directory");

    // 1. Desktop Soft Morning Sky Day (EN) — consistent diurnal weather curve + 3 balanced cards
    let mut morning_en: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    morning_en.can_regenerate = true;
    morning_en.prepared_time = Some("07:05".to_string());
    if let Some(doc) = morning_en.document.as_mut() {
        for sec in &mut doc.sections {
            for blk in &mut sec.blocks {
                if let BriefingBlock::Weather(wx) = blk {
                    if let Some(hourly) = wx.hourly.as_mut() {
                        apply_realistic_hourly_curve(hourly, 12.0, 20.0);
                    }
                    for card in &mut wx.cards {
                        if card.kind == "air" {
                            card.sub = Some("AQI 34–58 through the day".to_string());
                        }
                    }
                }
            }
        }
        morning_en.sections = doc.sections.clone();
    }
    render_preview(
        &out_dir,
        "briefing-desktop-soft-morning-en.png",
        BriefingViewState::from_edition(
            morning_en.clone(),
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::En,
        ),
        (1280.0, 1000.0),
        false,
    );

    // 2. Desktop Pixel Grass Block Day (zh-CN) — 100% localized Chinese + realistic curve + paired bento
    let mut pixel_zh: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    pixel_zh.kind = EditionKind::Gm;
    pixel_zh.greeting = "午后阵雨，两场会议".to_string();
    pixel_zh.opening = "早安，Sam。今日气温舒适，午后有阵雨。".to_string();
    pixel_zh.prepared_time = Some("07:05".to_string());
    pixel_zh.can_regenerate = true;
    if let Some(doc) = pixel_zh.document.as_mut() {
        doc.kind = EditionKind::Gm;
        doc.greeting = pixel_zh.greeting.clone();
        doc.opening = pixel_zh.opening.clone();
        if let Some(first) = doc.sections.first_mut() {
            first.title = "今日天气".to_string();
            if let Some(BriefingBlock::Outlook(out)) = first.blocks.first_mut() {
                out.low_c = 12.0;
                out.high_c = 20.0;
                out.sky_text = "上午多云，午后阵雨".to_string();
                out.compare_text = "比昨天暖和一点".to_string();
                if let Some(air) = out.air_summary.as_mut() {
                    air.sub = "全天 AQI 34–58".to_string();
                }
                if let Some(hourly) = out.hourly.as_mut() {
                    apply_realistic_hourly_curve(hourly, 12.0, 20.0);
                }
            }
        }
        let next_idx = doc.sections.len();
        for (offset, mut sec) in morning_en
            .sections
            .iter()
            .skip(2)
            .take(2)
            .cloned()
            .enumerate()
        {
            sec.index = next_idx + offset;
            sec.number = sec.index + 1;
            sec.title = match sec.section_type.as_str() {
                "schedule" => "今日日程".to_string(),
                "tasks" => "待办任务".to_string(),
                _ => sec.title,
            };
            doc.sections.push(sec);
        }
        pixel_zh.sections = doc.sections.clone();
    }
    render_preview(
        &out_dir,
        "briefing-desktop-pixel-grass-zh.png",
        BriefingViewState::from_edition(
            pixel_zh,
            Appearance::new(
                StyleKind::Pixel,
                DayScheme::GrassBlock,
                NightScheme::GrassBlock,
            ),
            Locale::ZhCn,
        ),
        (1280.0, 1000.0),
        false,
    );

    // 3. Phone Soft Starry Night (EN) — 390×844 compact 1-row 7-col week strip, consistent outlook, zero FAB overlap
    let mut phone_night: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    phone_night.kind = EditionKind::Gn;
    phone_night.greeting = "Afternoon showers tomorrow".to_string();
    phone_night.opening = "Good evening, Sam. Here is tomorrow's outlook.".to_string();
    phone_night.prepared_time = Some("21:15".to_string());
    phone_night.week_days = morning_en.week_days.clone();
    if let Some(doc) = phone_night.document.as_mut() {
        doc.greeting = phone_night.greeting.clone();
        doc.opening = phone_night.opening.clone();
        if let Some(first) = doc.sections.first_mut() {
            first.title = "Tomorrow’s weather".to_string();
            if let Some(BriefingBlock::Outlook(out)) = first.blocks.first_mut() {
                out.low_c = 11.0;
                out.high_c = 19.0;
                out.sky_text = "Dry morning, showers after 12:00".to_string();
                out.compare_text = "A bit warmer than today".to_string();
                if let Some(rain) = out.rain_summary.as_mut() {
                    rain.value = "Dry until 12:00".to_string();
                    rain.sub = "Showers likely · up to 65%".to_string();
                }
                if let Some(air) = out.air_summary.as_mut() {
                    air.value = "Good".to_string();
                    air.sub = "AQI 34–58".to_string();
                }
                if let Some(bring) = out.bring.first_mut() {
                    bring.text = "Umbrella & light jacket".to_string();
                }
                if let Some(hourly) = out.hourly.as_mut() {
                    apply_realistic_hourly_curve(hourly, 11.0, 19.0);
                }
            }
        }
        phone_night.sections = doc.sections.clone();
    }
    render_preview(
        &out_dir,
        "briefing-phone-soft-starry-en.png",
        BriefingViewState::from_edition(
            phone_night,
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::En,
        ),
        (390.0, 844.0),
        true,
    );

    // 4. Desktop Pixel Grass Block Night (EN) — Full 2-col Bento grid (Schedule, Tasks, Reminders, News, Stocks)
    let mut bento_night = morning_en.clone();
    bento_night.kind = EditionKind::Gn;
    bento_night.greeting = "Evening desk overview".to_string();
    bento_night.opening = "Schedule, tasks, reminders, and filtered news at a glance.".to_string();
    bento_night.prepared_time = Some("21:05".to_string());
    if let Some(doc) = bento_night.document.as_mut() {
        doc.kind = EditionKind::Gn;
        doc.greeting = bento_night.greeting.clone();
        doc.opening = bento_night.opening.clone();
        // Start directly at the paired 2-col column sections (Schedule, Tasks, Reminders, News, Stocks)
        doc.sections = morning_en
            .sections
            .iter()
            .skip(2)
            .take(5)
            .cloned()
            .collect();
        for (i, sec) in doc.sections.iter_mut().enumerate() {
            sec.index = i;
            sec.number = i + 1;
        }
        bento_night.sections = doc.sections.clone();
    }
    render_preview(
        &out_dir,
        "briefing-desktop-bento-news-pixel-night.png",
        BriefingViewState::from_edition(
            bento_night,
            Appearance::new(
                StyleKind::Pixel,
                DayScheme::GrassBlock,
                NightScheme::GrassBlock,
            ),
            Locale::En,
        ),
        (1280.0, 1000.0),
        true,
    );

    // 5. Desktop Soft Starry Night (EN) — Evening Check-in (due, rest-day extra, tidy descriptions) + Permission card
    let mut checkin_ed: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    checkin_ed.kind = EditionKind::Gn;
    checkin_ed.greeting = "Quick evening check-in".to_string();
    checkin_ed.opening =
        "Confirm today’s progress before tonight’s briefing is written.".to_string();
    checkin_ed.week_days = morning_en.week_days.clone();
    checkin_ed.sections.clear();
    if let Some(doc) = checkin_ed.document.as_mut() {
        doc.sections.clear();
        doc.greeting = checkin_ed.greeting.clone();
        doc.opening = checkin_ed.opening.clone();
    }
    checkin_ed.status = Some(BriefingJob {
        id: Some("0123456789abcdef0123456789abcdef".to_string()),
        state: "waiting".to_string(),
        progress: Some(62.0),
        step_label: Some("Waiting for your evening check-in".to_string()),
        permissions: vec![PermissionRequest {
            id: "perm-cal".to_string(),
            action: "Read tomorrow’s work calendar events".to_string(),
            resources: vec!["calendar://work/primary".to_string()],
        }],
        ..BriefingJob::default()
    });
    checkin_ed.checkin = Some(CheckinState {
        active: true,
        job_id: "0123456789abcdef0123456789abcdef".to_string(),
        form_id: "preflight_0123456789abcdef0123456789abcdef".to_string(),
        title: "Evening check-in".to_string(),
        recovery: Some("Refresh task list".to_string()),
        recovery_action: Some("refresh".to_string()),
        fields: vec![
            QuestionField {
                key: "completed".to_string(),
                field_type: Some("multiselect".to_string()),
                title: Some("Due today".to_string()),
                description: None,
                placeholder: None,
                format: None,
                required: false,
                hidden: false,
                custom: false,
                custom_first: false,
                tidy: false,
                default: None,
                min_items: None,
                max_items: None,
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: Some(vec![
                    QuestionOption {
                        value: "task_1".to_string(),
                        label: "Ship JSON API & Rune briefing view".to_string(),
                        description: Some("GoodMorning · Due today".to_string()),
                        group: None,
                        rest: false,
                    },
                    QuestionOption {
                        value: "task_2".to_string(),
                        label: "Review weather chart x-axis alignment".to_string(),
                        description: Some("Polish PR #511 feedback".to_string()),
                        group: None,
                        rest: false,
                    },
                    QuestionOption {
                        value: "none".to_string(),
                        label: "None".to_string(),
                        description: None,
                        group: None,
                        rest: false,
                    },
                ]),
                when: vec![],
            },
            QuestionField {
                key: "completed_longterm".to_string(),
                field_type: Some("multiselect".to_string()),
                title: Some("Extras".to_string()),
                description: None,
                placeholder: None,
                format: None,
                required: false,
                hidden: false,
                custom: false,
                custom_first: false,
                tidy: false,
                default: None,
                min_items: None,
                max_items: None,
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: Some(vec![QuestionOption {
                    value: "rest_run".to_string(),
                    label: "Easy 5km jog".to_string(),
                    description: Some(
                        "Scheduled rest day — tick only if you ran anyway".to_string(),
                    ),
                    group: Some("Fitness".to_string()),
                    rest: true,
                }]),
                when: vec![],
            },
            QuestionField {
                key: "tidy_old_1".to_string(),
                field_type: Some("select".to_string()),
                title: Some("Archive old receipts".to_string()),
                description: Some("Open for 21 days".to_string()),
                placeholder: None,
                format: None,
                required: false,
                hidden: false,
                custom: false,
                custom_first: false,
                tidy: true,
                default: None,
                min_items: None,
                max_items: None,
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: Some(vec![
                    QuestionOption {
                        value: "done".to_string(),
                        label: "Done".to_string(),
                        description: Some("Marks it complete today".to_string()),
                        group: None,
                        rest: false,
                    },
                    QuestionOption {
                        value: "drop".to_string(),
                        label: "Drop it".to_string(),
                        description: Some(
                            "Removed from your list, but kept in your history".to_string(),
                        ),
                        group: None,
                        rest: false,
                    },
                ]),
                when: vec![],
            },
            QuestionField {
                key: "details".to_string(),
                field_type: Some("string".to_string()),
                title: Some("Anything else for tonight’s briefing?".to_string()),
                description: Some("Optional quick note for your secretary.".to_string()),
                placeholder: Some("Feeling energized after wrapping Phase 3A...".to_string()),
                format: None,
                required: false,
                hidden: false,
                custom: false,
                custom_first: false,
                tidy: false,
                default: None,
                min_items: None,
                max_items: None,
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: Some(vec![QuestionOption {
                    value: "nothing".to_string(),
                    label: "Nothing".to_string(),
                    description: None,
                    group: None,
                    rest: false,
                }]),
                when: vec![],
            },
        ],
    });
    let mut checkin_state = BriefingViewState::from_edition(
        checkin_ed,
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
        Locale::En,
    );
    if let Some(d) = checkin_state.checkin_draft.as_mut() {
        d.verdicts.insert("task_1".to_string(), true);
        d.tidy.insert("tidy_old_1".to_string(), "drop".to_string());
    }
    render_preview(
        &out_dir,
        "briefing-evening-checkin-en.png",
        checkin_state,
        (1280.0, 1000.0),
        true,
    );
}
