//! Renders 4 crisp 2× HiDPI visual previews of the restyled `gm_briefing` view:
//! 1. `briefing-cute-soft-warm-en.png` (1280×1050, Soft Warm Day, EN — open-air hero + 3 pastel weather cards + cute icons)
//! 2. `briefing-cute-soft-morning-en.png` (1280×1050, Soft Morning Sky Day, EN — sky/clouds/birds + 3 pastel weather cards)
//! 3. `briefing-cute-pixel-picnic-zh.png` (1280×1050, Pixel Picnic Day, zh-CN — gingham + kawaii pixel icons + 3 pastel weather cards)
//! 4. `briefing-cute-phone-starry-en.png` (390×844, Soft Starry Night Phone, EN — glowing desk lamp + crescent moon + stacked pastel weather card)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_briefing \
//!     --features tooling --example briefing_preview -- ./previews/briefing [--news-only]
//!   Or pass --edition-json edition.json --media-dir images --out news.png --size 1280x1250
//!     --style soft --locale en --scheme warm --scroll-section news

use std::path::{Path, PathBuf};

use gm_briefing::{BriefingViewState, briefing_view};
use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::briefing::{BriefingBlock, EditionResponse, WeatherHourly, WeekDayChip};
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

/// Applies a smooth diurnal temperature curve, realistic afternoon shower bell curve, and gentle
/// AQI arc matching `assets/readme/weather.png`.
fn apply_realistic_hourly_curve(hourly: &mut WeatherHourly, low_c: f64, high_c: f64) {
    let curve: [f64; 18] = [
        0.00, 0.06, 0.18, 0.34, 0.56, 0.72, 0.86, 0.96, 1.00, 0.92, 0.80, 0.68, 0.54, 0.44, 0.35,
        0.28, 0.22, 0.16,
    ];
    let precip: [f64; 18] = [
        5.0, 5.0, 8.0, 10.0, 12.0, 18.0, 24.0, 32.0, 48.0, 66.0, 70.0, 62.0, 40.0, 25.0, 15.0,
        10.0, 8.0, 5.0,
    ];
    let aqi_vals: [f64; 18] = [
        24.0, 26.0, 28.0, 30.0, 32.0, 34.0, 35.0, 33.0, 31.0, 29.0, 27.0, 26.0, 25.0, 24.0, 24.0,
        23.0, 23.0, 22.0,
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

fn sample_week_days(locale: Locale) -> Vec<WeekDayChip> {
    let entries: &[(&str, &str, &str, bool, bool)] = &[
        ("2026-10-07", "Wed, Oct 7", "10月7日 周三", false, false),
        ("2026-10-08", "Thu, Oct 8", "10月8日 周四", false, false),
        ("2026-10-09", "Fri, Oct 9", "10月9日 周五", false, false),
        ("2026-10-10", "Sat, Oct 10", "10月10日 周六", false, false),
        ("2026-10-11", "Sun, Oct 11", "10月11日 周日", false, false),
        ("2026-10-12", "Mon, Oct 12", "10月12日 周一", false, false),
        ("2026-10-13", "Tue, Oct 13", "10月13日 周二", true, true),
    ];
    entries
        .iter()
        .map(|&(date, en_lbl, zh_lbl, is_today, selected)| WeekDayChip {
            date: date.to_string(),
            label: if locale == Locale::ZhCn {
                zh_lbl.to_string()
            } else {
                en_lbl.to_string()
            },
            is_today,
            selected,
            ready: true,
            href: format!("/gm/{date}"),
        })
        .collect()
}

/// Builds a rich Morning EN edition with Weather first (`01`) so the 3 pastel weather cards +
/// mini-charts, open-air hero, floating `Saved` day tiles, cute icon anchor pills, and editorial
/// section headers all shine together.
fn build_cute_morning_en() -> EditionResponse {
    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    ed.date = "2026-10-13".to_string();
    ed.greeting = "Good morning. A little room for today.".to_string();
    ed.opening =
        "London · A clear plan, one useful step at a time. Cool start, gentle showers after 15:00."
            .to_string();
    ed.closing =
        "Take the morning slowly — a light layer and a small umbrella will see you through."
            .to_string();
    ed.prepared_time = Some("07:12".to_string());
    ed.can_regenerate = true;
    ed.week_days = sample_week_days(Locale::En);

    if let Some(doc) = ed.document.as_mut() {
        doc.date = ed.date.clone();
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
        doc.closing = ed.closing.clone();

        // Reorder so Weather is section 01 (matching `assets/readme/weather.png` & `morning-mobile.png`),
        // followed by News, Schedule, Tasks, Stocks!
        let mut ordered = Vec::new();
        for target_type in ["weather", "news", "schedule", "tasks", "stocks"] {
            if let Some(sec) = doc
                .sections
                .iter()
                .find(|s| s.section_type == target_type)
                .cloned()
            {
                ordered.push(sec);
            }
        }
        for (idx, sec) in ordered.iter_mut().enumerate() {
            sec.index = idx;
            sec.number = idx + 1;
            if sec.section_type == "weather" {
                sec.note = "A mild autumn rhythm — bright for the morning commute, then bring a compact umbrella for the walk home.".to_string();
                for blk in &mut sec.blocks {
                    if let BriefingBlock::Weather(wx) = blk {
                        wx.warning = None;
                        wx.wear = String::new();
                        wx.cards.retain(|c| c.kind != "warning");
                        for card in &mut wx.cards {
                            match card.kind.as_str() {
                                "temperature" => {
                                    card.style = "temperature cool".to_string();
                                    card.value = Some("18°".to_string());
                                    card.sub = Some("High · low 11°".to_string());
                                    card.detail =
                                        "A cool start, with a softer afternoon. A light layer should do."
                                            .to_string();
                                }
                                "precipitation" => {
                                    card.value = Some("Dry until 15:00".to_string());
                                    card.sub = Some("Then rain likely · up to 70%".to_string());
                                    card.detail =
                                        "Dry until mid-afternoon; bring a small umbrella for the way home."
                                            .to_string();
                                }
                                "air" => {
                                    card.value = Some("Good".to_string());
                                    card.sub = Some("AQI 22–35 through the day".to_string());
                                    card.detail = "A comfortable day for a short walk.".to_string();
                                    if let Some(src) = card.source.as_mut() {
                                        src.stale = false;
                                    }
                                }
                                _ => {}
                            }
                        }
                        if let Some(hourly) = wx.hourly.as_mut() {
                            apply_realistic_hourly_curve(hourly, 11.0, 18.0);
                            if let Some(air) = hourly.as_of.air.as_mut() {
                                air.stale = false;
                            }
                        }
                    }
                }
            } else if sec.section_type == "news" {
                sec.title = "News — as of 07:12".to_string();
                sec.title_base = "News".to_string();
                sec.title_date_human = None;
            } else if sec.section_type == "tasks" {
                sec.note = "GoodMorning is the main thread today. Keep the comparison focused; the walk is optional.".to_string();
            }
        }
        doc.sections = ordered.clone();
        ed.sections = ordered;
    }
    ed
}

/// Builds a 100% localized Simplified Chinese Morning edition for the Pixel Picnic preview.
fn build_cute_pixel_picnic_zh() -> EditionResponse {
    let mut ed = build_cute_morning_en();
    ed.greeting = "早安，给今天留一点从容。".to_string();
    ed.opening = "伦敦 · 按部就班，一次做好一件事。上午清爽，下午三点后可能有小雨。".to_string();
    ed.closing = "上午适合专心推进主线，傍晚散步记得带一把轻便小伞。".to_string();
    ed.week_days = sample_week_days(Locale::ZhCn);

    if let Some(doc) = ed.document.as_mut() {
        doc.lang = "zh-CN".to_string();
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
        doc.closing = ed.closing.clone();

        for sec in &mut doc.sections {
            match sec.section_type.as_str() {
                "weather" => {
                    sec.title = "今日天气".to_string();
                    sec.title_base = "天气".to_string();
                    sec.note = "秋意柔和，早晚微凉；午后三点起降雨概率升高，出门记得带上折叠伞。"
                        .to_string();
                    for blk in &mut sec.blocks {
                        if let BriefingBlock::Weather(wx) = blk {
                            for card in &mut wx.cards {
                                match card.kind.as_str() {
                                    "temperature" => {
                                        card.label = "气温".to_string();
                                        card.style = "temperature warm".to_string();
                                        card.value = Some("18°".to_string());
                                        card.sub = Some("最高 · 最低 11°".to_string());
                                        card.detail =
                                            "清晨微凉，午后温和，搭一件薄外套刚刚好。".to_string();
                                    }
                                    "precipitation" => {
                                        card.label = "降水".to_string();
                                        card.value = Some("15:00 前无雨".to_string());
                                        card.sub = Some("午后阵雨 · 最高 70%".to_string());
                                        card.detail =
                                            "下午三点后容易有阵雨，回家路上备把小伞。".to_string();
                                    }
                                    "air" => {
                                        card.label = "空气质量".to_string();
                                        card.value = Some("优".to_string());
                                        card.sub = Some("全天 AQI 22–35".to_string());
                                        card.detail =
                                            "空气清透舒适，很适合午间短途散步。".to_string();
                                    }
                                    _ => {}
                                }
                            }
                            if let Some(hourly) = wx.hourly.as_mut() {
                                hourly.periods = vec![
                                    "今天上午".to_string(),
                                    "今天下午".to_string(),
                                    "今天傍晚".to_string(),
                                ];
                            }
                        }
                    }
                }
                "news" => {
                    sec.title = "要闻速览 — 07:12".to_string();
                    sec.title_base = "要闻".to_string();
                    sec.title_date_human = None;
                    for blk in &mut sec.blocks {
                        if let BriefingBlock::News(nb) = blk {
                            match nb.category.as_str() {
                                "UK" => {
                                    nb.category = "英国".to_string();
                                    for st in &mut nb.stories {
                                        st.headline = "英国电网储能项目持续扩建".to_string();
                                        st.summary =
                                            "多座全新电池储能站点本周陆续并网运行。".to_string();
                                    }
                                }
                                "Technology" => {
                                    nb.category = "科技".to_string();
                                    for st in &mut nb.stories {
                                        st.headline =
                                            "WebAssembly 组件模型迎来新里程碑".to_string();
                                        st.summary = "更小的包体与更快的冷启动体验。".to_string();
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                "schedule" => {
                    sec.title = "今日日程".to_string();
                    sec.title_base = "日程".to_string();
                    for blk in &mut sec.blocks {
                        if let BriefingBlock::Events(ev_blk) = blk {
                            for day in &mut ev_blk.days {
                                for ev in &mut day.events {
                                    if ev.title == "Team Summit" {
                                        ev.title = "团队季度交流会".to_string();
                                        ev.place = "总部大会议室".to_string();
                                    } else if ev.title == "Dentist Follow-up" {
                                        ev.title = "牙科复诊".to_string();
                                        ev.place = "诊所".to_string();
                                        ev.preparation = "出发前电话确认".to_string();
                                    } else if ev.title == "Architecture Sync" {
                                        ev.title = "架构评审同步".to_string();
                                        ev.place = "4B 会议室".to_string();
                                        ev.preparation = "带上接口设计笔记".to_string();
                                    }
                                }
                            }
                        }
                    }
                }
                "tasks" => {
                    sec.title = "待办任务".to_string();
                    sec.title_base = "任务".to_string();
                    sec.note = "今天聚焦核心交付，弹性事项可留到晚间轻松收尾。".to_string();
                }
                "stocks" => {
                    sec.title = "自选行情".to_string();
                    sec.title_base = "行情".to_string();
                }
                _ => {}
            }
        }
        ed.sections = doc.sections.clone();
    }
    ed
}

/// Builds a cozy Starry Night Phone edition (`390×844`) matching `assets/readme/evening.png` +
/// `assets/readme/morning-mobile.png`.
fn build_cute_phone_starry_en() -> EditionResponse {
    let mut ed: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    ed.kind = EditionKind::Gn;
    ed.date = "2026-10-13".to_string();
    ed.greeting = "Good evening. You can put the day down.".to_string();
    ed.opening =
        "Some things finished, some still open. Tomorrow starts crisp with showers after 15:00."
            .to_string();
    ed.closing =
        "Rest well tonight — tomorrow's umbrella reminder is already tucked in.".to_string();
    ed.prepared_time = Some("21:15".to_string());
    ed.week_days = sample_week_days(Locale::En);

    let morning_ref = build_cute_morning_en();

    if let Some(doc) = ed.document.as_mut() {
        doc.kind = EditionKind::Gn;
        doc.date = ed.date.clone();
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
        doc.closing = ed.closing.clone();
        if let Some(first) = doc.sections.first_mut() {
            first.index = 0;
            first.number = 1;
            first.section_type = "weather".to_string();
            first.title = "Tomorrow’s weather".to_string();
            first.title_base = "Weather".to_string();
            first.note =
                "A gentle autumn rhythm tomorrow; bring a compact umbrella for the commute home."
                    .to_string();
            if let Some(BriefingBlock::Outlook(out)) = first.blocks.first_mut() {
                out.low_c = 11.0;
                out.high_c = 18.0;
                out.tone = "cool".to_string();
                out.sky_text = "A cool start, with a softer afternoon".to_string();
                out.compare_text = "About the same as today".to_string();
                if let Some(rain) = out.rain_summary.as_mut() {
                    rain.value = "Dry until 15:00".to_string();
                    rain.sub = "Then rain likely · up to 70%".to_string();
                }
                if let Some(air) = out.air_summary.as_mut() {
                    air.value = "Good".to_string();
                    air.sub = "AQI 22–35 through the day".to_string();
                }
                if let Some(bring) = out.bring.first_mut() {
                    bring.text = "Small umbrella & light layer".to_string();
                }
                if let Some(hourly) = out.hourly.as_mut() {
                    apply_realistic_hourly_curve(hourly, 11.0, 18.0);
                    if let Some(air) = hourly.as_of.air.as_mut() {
                        air.stale = false;
                    }
                    hourly.periods = vec![
                        "Tomorrow morning".to_string(),
                        "Afternoon".to_string(),
                        "Evening".to_string(),
                    ];
                }
            }
        }
        // Add Tasks & Schedule so anchor pills + mobile Sections FAB appear just like `morning-mobile.png`
        for target_type in ["schedule", "tasks"] {
            if let Some(mut sec) = morning_ref
                .sections
                .iter()
                .find(|s| s.section_type == target_type)
                .cloned()
            {
                sec.index = doc.sections.len();
                sec.number = sec.index + 1;
                doc.sections.push(sec);
            }
        }
        ed.sections = doc.sections.clone();
    }
    ed
}

enum Scroll {
    Offset(f32),
    Section(usize),
}

fn media_sources<'a>(
    value: &'a serde_json::Value,
    sources: &mut std::collections::BTreeSet<&'a str>,
) {
    match value {
        serde_json::Value::Object(fields) => {
            for (key, child) in fields {
                if matches!(key.as_str(), "src" | "small_src")
                    && let Some(src) = child.as_str()
                {
                    sources.insert(src);
                } else {
                    media_sources(child, sources);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                media_sources(child, sources);
            }
        }
        _ => {}
    }
}

fn load_media(state: &mut BriefingViewState, json: &serde_json::Value, directory: &Path) {
    let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
    let mut sources = std::collections::BTreeSet::new();
    media_sources(json, &mut sources);
    for src in sources {
        let path = Path::new(src.split(['?', '#']).next().unwrap());
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("webp" | "png" | "jpg" | "jpeg")
        ) {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        if !state.loaded_media.contains_key(name) {
            let file = directory.join(name);
            let bytes = match std::fs::read(&file) {
                Ok(bytes) => bytes,
                Err(err) => {
                    eprintln!("{}: {err}", file.display());
                    continue;
                }
            };
            let image = cache.load_scaled(bytes, 320.0, 2.0);
            let _ = image.wait();
            if let Some(err) = image.error() {
                eprintln!("{}: {err:?}", file.display());
                continue;
            }
            state.loaded_media.insert(name.into(), image);
        }
        state
            .loaded_media
            .insert(src.into(), state.loaded_media[name].clone());
    }
}

fn render_edition() {
    let mut args = std::env::args().skip(1);
    let mut input = None;
    let mut media = None;
    let mut output = None;
    let mut size = (1280.0, 1100.0);
    let mut style = StyleKind::Soft;
    let mut scheme = DayScheme::Warm;
    let mut locale = Locale::En;
    let mut section = String::from("0");
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .unwrap_or_else(|| panic!("missing value for {flag}"));
        match flag.as_str() {
            "--edition-json" => input = Some(value),
            "--media-dir" => media = Some(PathBuf::from(value)),
            "--out" => output = Some(PathBuf::from(value)),
            "--scroll-section" => section = value,
            "--size" => {
                let (w, h) = value.split_once('x').expect("--size WIDTHxHEIGHT");
                let (w, h) = (w.parse::<u16>().unwrap(), h.parse::<u16>().unwrap());
                assert!(w > 0 && h > 0, "dimensions must be positive");
                size = (w.into(), h.into());
            }
            "--style" => {
                style = match value.as_str() {
                    "soft" => StyleKind::Soft,
                    "pixel" => StyleKind::Pixel,
                    _ => panic!("--style soft|pixel"),
                }
            }
            "--scheme" => {
                scheme = match value.as_str() {
                    "warm" => DayScheme::Warm,
                    "morning-sky" => DayScheme::MorningSky,
                    "picnic" => DayScheme::Picnic,
                    _ => panic!("--scheme warm|morning-sky|picnic"),
                }
            }
            "--locale" => {
                locale = match value.as_str() {
                    "en" => Locale::En,
                    "zh" => Locale::ZhCn,
                    _ => panic!("--locale en|zh"),
                }
            }
            _ => panic!("unknown argument {flag}"),
        }
    }
    let path = output.expect("--out required");
    let data = std::fs::read(input.unwrap()).expect("read edition");
    let edition: EditionResponse = serde_json::from_slice(&data).expect("parse edition");
    let scroll = if section == "0" {
        Scroll::Offset(0.0)
    } else {
        let target = edition
            .sections
            .iter()
            .find(|s| s.id == section)
            .or_else(|| edition.sections.iter().find(|s| s.section_type == section))
            .unwrap_or_else(|| panic!("unknown section {section}"));
        Scroll::Section(target.index)
    };
    let appearance = Appearance::new(style, scheme, NightScheme::Starry);
    let mut state = BriefingViewState::from_edition(edition, appearance, locale);
    if let Some(directory) = media {
        load_media(
            &mut state,
            &serde_json::from_slice(&data).unwrap(),
            &directory,
        );
    }
    std::fs::create_dir_all(path.parent().unwrap()).expect("create output directory");
    render_preview(&path, state, size, 1.0, false, scroll, None);
}

fn render_preview(
    out_path: &Path,
    mut briefing: BriefingViewState,
    size: (f32, f32),
    scale: f32,
    dark: bool,
    scroll: Scroll,
    hover_key: Option<&str>,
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
        .scale(scale)
        .dark(dark)
        .reduced_motion(true);
    let mut harness = UiTestHarness::new(app, cfg).expect("create headless stepper");
    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
        reg.desk_anim.pause();
        reg.desk_anim.seek_frame(12);
    }
    harness.settle(20);
    let scroll_y = match scroll {
        Scroll::Offset(y) => y,
        Scroll::Section(index) => {
            let (rect, _) = harness
                .presented(&format!("briefing-section-{index}"))
                .expect("section rendered");
            rect[1] - 12.0
        }
    };
    if scroll_y > 0.0 {
        harness
            .runtime_mut()
            .wheel(size.0 * 0.5, size.1 * 0.5, -scroll_y);
        harness.settle(20);
    }
    if let Some(hk) = hover_key {
        harness.hover_by_key(hk);
        harness.settle(20);
    }
    harness.assert_a11y_no_horizontal_overflow();

    let (w, h, bytes) = harness
        .save_png(out_path)
        .expect("save HiDPI briefing preview PNG");
    println!(
        "Rendered {} ({w}x{h} px, {:.1} KiB)",
        out_path.display(),
        bytes as f64 / 1024.0
    );
}

fn main() {
    if std::env::args().any(|arg| arg == "--edition-json") {
        return render_edition();
    }
    let out_dir = std::env::args()
        .skip(1)
        .find(|arg| !arg.starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-briefing-previews"));
    std::fs::create_dir_all(&out_dir).expect("create output directory");

    if std::env::args().any(|arg| arg == "--news-only") {
        render_news_previews(&out_dir);
        return;
    }

    let morning_en = build_cute_morning_en();
    let pixel_zh = build_cute_pixel_picnic_zh();

    // 1. Soft Warm Day, EN (1280×1050 @2x)
    render_preview(
        &out_dir.join("briefing-cute-soft-warm-en.png"),
        BriefingViewState::from_edition(
            morning_en.clone(),
            Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry),
            Locale::En,
        ),
        (1280.0, 1050.0),
        2.0,
        false,
        Scroll::Offset(0.0),
        None,
    );

    // 2. Soft Morning Sky Day, EN (1280×1050 @2x)
    render_preview(
        &out_dir.join("briefing-cute-soft-morning-en.png"),
        BriefingViewState::from_edition(
            morning_en.clone(),
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::En,
        ),
        (1280.0, 1050.0),
        2.0,
        false,
        Scroll::Offset(0.0),
        None,
    );

    // 3. Pixel Picnic Day, zh-CN (1280×1050 @2x)
    render_preview(
        &out_dir.join("briefing-cute-pixel-picnic-zh.png"),
        BriefingViewState::from_edition(
            pixel_zh.clone(),
            Appearance::new(StyleKind::Pixel, DayScheme::Picnic, NightScheme::Picnic),
            Locale::ZhCn,
        ),
        (1280.0, 1050.0),
        2.0,
        false,
        Scroll::Offset(0.0),
        None,
    );

    // 4. Soft Starry Night Phone, EN (390×844 @2x)
    render_preview(
        &out_dir.join("briefing-cute-phone-starry-en.png"),
        BriefingViewState::from_edition(
            build_cute_phone_starry_en(),
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::En,
        ),
        (390.0, 844.0),
        2.0,
        true,
        Scroll::Offset(0.0),
        None,
    );

    // 5. Wave 2A: Soft Day paired Bento (Tasks + Schedule) + SectionScrollRail hover (1280×720 @1.25x = 1600×900)
    render_preview(
        &out_dir.join("briefing-wave2a-bento-soft-day.png"),
        BriefingViewState::from_edition(
            morning_en.clone(),
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::En,
        ),
        (1280.0, 720.0),
        1.25,
        false,
        Scroll::Offset(920.0),
        Some("briefing-section-rail-seg-3"),
    );

    // 6. Wave 2A: Soft Night zh-CN Stocks (red gains!) + News (1280×720 @1.25x = 1600×900)
    let mut night_zh = pixel_zh.clone();
    night_zh.kind = EditionKind::Gn;
    if let Some(doc) = night_zh.document.as_mut() {
        doc.kind = EditionKind::Gn;
    }
    render_preview(
        &out_dir.join("briefing-wave2a-stocks-soft-night-zh.png"),
        BriefingViewState::from_edition(
            night_zh,
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::ZhCn,
        ),
        (1280.0, 720.0),
        1.25,
        true,
        Scroll::Offset(1720.0),
        None,
    );

    // 7. Wave 2A: Pixel Day Bento + Stocks (1280×720 @1.25x = 1600×900)
    render_preview(
        &out_dir.join("briefing-wave2a-bento-pixel-day.png"),
        BriefingViewState::from_edition(
            morning_en,
            Appearance::new(StyleKind::Pixel, DayScheme::Picnic, NightScheme::Picnic),
            Locale::En,
        ),
        (1280.0, 720.0),
        1.25,
        false,
        Scroll::Offset(920.0),
        None,
    );
}

// A round sun makes stretching obvious. Vary the ridges for each decoded landscape.
fn landscape(seed: i32) -> rune::Image {
    let mut pixels = Vec::new();
    for y in 0..360_i32 {
        for x in 0..640_i32 {
            let t = x as f32 / 65.0 + seed as f32;
            let rgb = if y > 275 {
                [56, 113 + (y % 8) as u8, 139]
            } else if y > 225 + (t.sin() * 36.0) as i32 {
                [46, 86, 98]
            } else if y > 170 + ((t * 1.6).cos() * 30.0) as i32 {
                [103, 136, 146]
            } else if (x - 445 + seed * 40).pow(2) + (y - 90).pow(2) < 46 * 46 {
                [255, 246, 195]
            } else {
                [135 + (y / 2) as u8, 187, 214 - (y / 4) as u8]
            };
            pixels.extend_from_slice(&rgb);
            pixels.push(255);
        }
    }
    let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
    let png = rune::encode_png_rgba8(640, 360, &pixels).unwrap();
    let image = cache.load_scaled(png, 320.0, 2.0);
    let _ = image.wait();
    assert!(image.is_ready() && image.error().is_none());
    image
}

fn render_news_previews(out: &Path) {
    use gm_core::briefing::{CachedImage, NewsBlock, NewsStory, SourceLink};
    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    ed.sections.retain(|s| s.section_type == "news");
    let section = &mut ed.sections[0];
    section.id = "preview".into();
    section.index = 0;
    section.number = 1;
    let story = |headline: &str, summary: &str, label: &str, photo: Option<i32>| NewsStory {
        headline: headline.into(),
        summary: summary.into(),
        sources: vec![SourceLink {
            label: label.into(),
            url: "https://example.org".into(),
        }],
        image: photo.map(|id| CachedImage {
            src: id.to_string(),
            small_src: None,
            width: Some(640),
            height: Some(360),
            small_width: None,
            alt: None,
        }),
    };
    let group = |category: &str, code: Option<&str>, stories: Vec<NewsStory>| {
        BriefingBlock::News(NewsBlock {
            category: category.into(),
            country_code: code.map(str::to_owned),
            kind: None,
            story_count: stories.len(),
            stories,
        })
    };
    section.blocks = vec![
        group(
            "World",
            None,
            vec![
                story(
                    "Coastal nations agree on new marine reserves",
                    "The deal links island habitats and funds a decade of monitoring by local research teams.",
                    "Reuters",
                    Some(0),
                ),
                story(
                    "Spring ferries return",
                    "Three islands regain a daily link to the mainland.",
                    "AP",
                    Some(1),
                ),
                story(
                    "Cities share plans for cooler streets",
                    "New grants will fund trees near schools and bus stops.",
                    "BBC",
                    None,
                ),
            ],
        ),
        group(
            "AI",
            None,
            vec![
                story(
                    "Open models take on weather forecasting",
                    "Researchers published the first regional comparison.",
                    "Nature",
                    None,
                ),
                story(
                    "A field guide to birdsong",
                    "The recorder identifies calls without a data connection.",
                    "Science",
                    Some(5),
                ),
            ],
        ),
        group(
            "China",
            Some("CN"),
            vec![story(
                "Wetland trail opens",
                "The route links two lakes.",
                "Xinhua",
                Some(3),
            )],
        ),
        group(
            "UK",
            Some("GB"),
            vec![story(
                "Rail fares frozen until June",
                "Season tickets are included.",
                "BBC",
                None,
            )],
        ),
        group(
            "Life",
            None,
            vec![story(
                "Market moves to the quay",
                "Stalls open at nine.",
                "Local Post",
                Some(7),
            )],
        ),
    ];
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = ed.sections.clone();
    }
    let desktop = (1280.0, 900.0);
    let phone = (390.0, 844.0);
    for (file, size, style, photos) in [
        ("desktop-soft.png", desktop, StyleKind::Soft, true),
        ("desktop-pixel.png", desktop, StyleKind::Pixel, true),
        ("phone-soft.png", phone, StyleKind::Soft, true),
        ("phone-pixel.png", phone, StyleKind::Pixel, true),
        ("desktop-no-thumbs.png", desktop, StyleKind::Soft, false),
    ] {
        let mut state = BriefingViewState::from_edition(
            ed.clone(),
            Appearance::new(style, DayScheme::Warm, NightScheme::Starry),
            Locale::En,
        );
        if photos {
            for id in [0, 1, 3, 5, 7] {
                state.loaded_media.insert(id.to_string(), landscape(id));
            }
        }
        render_preview(
            &out.join(file),
            state,
            size,
            1.0,
            false,
            Scroll::Section(0),
            None,
        );
    }
}
