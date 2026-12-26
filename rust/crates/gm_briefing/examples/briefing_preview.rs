//! Renders 3 crisp 2× HiDPI visual previews of `gm_briefing` using real fixtures:
//! 1. `briefing-desktop-soft-morning-en.png` (1280×1000, Soft Morning Sky Day, EN)
//! 2. `briefing-desktop-pixel-grass-zh.png` (1280×1000, Pixel Grass Block Day, zh-CN)
//! 3. `briefing-phone-soft-starry-en.png` (390×844, Soft Starry Night, EN)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_briefing \
//!     --features tooling --example briefing_preview -- "$OUT_DIR"

use std::path::{Path, PathBuf};

use gm_briefing::{BriefingViewState, briefing_view};
use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::briefing::EditionResponse;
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
            briefing: BriefingViewState::error("preview", Appearance::default(), Locale::En),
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

    // 1. Desktop Soft Morning Sky Day (EN) — real morning fixture (move celebration after weather
    // or keep full real fixture; keep real fixture verbatim!)
    let mut morning_en: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    morning_en.can_regenerate = true;
    morning_en.prepared_time = Some("07:05".to_string());
    let state_1 = BriefingViewState::from_edition(
        morning_en.clone(),
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
        Locale::En,
    );
    render_preview(
        &out_dir,
        "briefing-desktop-soft-morning-en.png",
        state_1,
        (1280.0, 1000.0),
        false,
    );

    // 2. Desktop Pixel Grass Block Day (zh-CN) — real evening weather/outlook + localized morning bento
    let mut pixel_zh: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    pixel_zh.kind = EditionKind::Gm;
    pixel_zh.greeting = "午后小雨，两场会议".to_string();
    pixel_zh.opening = "早安，Sam。今天气温舒适，午后有阵雨。".to_string();
    pixel_zh.prepared_time = Some("07:05".to_string());
    pixel_zh.can_regenerate = true;
    // Append Schedule & Tasks sections from morning fixture so the Pixel Grass Block desktop view
    // showcases both the native hourly weather chart AND paired 2-column Pixel bento cards!
    if let Some(doc) = pixel_zh.document.as_mut() {
        doc.kind = EditionKind::Gm;
        doc.greeting = pixel_zh.greeting.clone();
        doc.opening = pixel_zh.opening.clone();
        if let Some(first) = doc.sections.first_mut() {
            first.title = "今日天气".to_string();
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
    let state_2 = BriefingViewState::from_edition(
        pixel_zh,
        Appearance::new(
            StyleKind::Pixel,
            DayScheme::GrassBlock,
            NightScheme::GrassBlock,
        ),
        Locale::ZhCn,
    );
    render_preview(
        &out_dir,
        "briefing-desktop-pixel-grass-zh.png",
        state_2,
        (1280.0, 1000.0),
        false,
    );

    // 3. Phone Soft Starry Night (EN) — 390×844 evening mobile layout
    let mut phone_night: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    phone_night.kind = EditionKind::Gn;
    phone_night.greeting = "Clear skies tomorrow".to_string();
    phone_night.opening = "Good evening, Sam. Here is tomorrow's outlook.".to_string();
    phone_night.prepared_time = Some("21:15".to_string());
    phone_night.week_days = morning_en.week_days.clone();
    if let Some(doc) = phone_night.document.as_mut() {
        doc.greeting = phone_night.greeting.clone();
        doc.opening = phone_night.opening.clone();
        if let Some(first) = doc.sections.first_mut() {
            first.title = "Tomorrow’s weather".to_string();
            if let Some(gm_core::briefing::BriefingBlock::Outlook(out)) = first.blocks.first_mut() {
                out.sky_text = "Dry all day".to_string();
                out.compare_text = "A bit warmer than today".to_string();
                if let Some(rain) = out.rain_summary.as_mut() {
                    rain.value = "Dry until 12:00".to_string();
                    rain.sub = "Rain likely after lunch · 65%".to_string();
                }
                if let Some(air) = out.air_summary.as_mut() {
                    air.value = "Good".to_string();
                    air.sub = "AQI 32–49".to_string();
                }
                if let Some(bring) = out.bring.first_mut() {
                    bring.text = "Light jacket".to_string();
                }
                if let Some(hourly) = out.hourly.as_mut() {
                    hourly.periods = vec![
                        "Morning".to_string(),
                        "Afternoon".to_string(),
                        "Evening".to_string(),
                    ];
                }
            }
        }
        phone_night.sections = doc.sections.clone();
    }
    let state_3 = BriefingViewState::from_edition(
        phone_night,
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
        Locale::En,
    );
    render_preview(
        &out_dir,
        "briefing-phone-soft-starry-en.png",
        state_3,
        (390.0, 844.0),
        true,
    );
}
