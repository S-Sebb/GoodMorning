//! Renders 4 crisp 2× HiDPI visual previews of the unified GoodMorning Rune app shell (`gm_app`):
//! 1. `app-whole-morning-warm-desktop-en.png` (`1280×950`, full unified website on Morning Briefing, Soft Warm Day, EN)
//! 2. `app-whole-letters-pixel-picnic-zh.png` (`1280×900`, Letters view inside unified shell, Pixel Picnic Day, `zh-CN`)
//! 3. `app-whole-about-me-starry-en.png` (`1280×900`, About Me inside unified shell, Soft Starry Night, EN)
//! 4. `app-whole-settings-phone-morning-en.png` (`390×844`, Phone unified shell with Appearance 12-theme swatch picker open!)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_app \
//!     --features tooling --example app_preview -- "$OUT_DIR"

use std::path::{Path, PathBuf};

use gm_app::{ActiveOverlay, GoodMorningAppState, SettingsTab, build_app_spec};
use gm_core::appearance::{
    AppRoute, Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind,
};
use gm_core::bootstrap::BootstrapResponse;
use gm_core::briefing::{BriefingBlock, CheckinState, EditionResponse, WeatherHourly, WeekDayChip};
use gm_core::chat::{AvatarOption, ChatDetailResponse, ChatListResponse};
use gm_core::format::compute_weather_y_scale;
use gm_core::schedule::ScheduleResponse;
use gm_core::secondary::{
    AboutMeResponse, ActivityItem, ActivityResponse, AppLinkItem, LetterFinishedGroup,
    LetterFinishedItem, LetterHabit, LetterWeekSummary, LettersResponse, ProfileStockHolding,
    PushDeviceItem, PushNotificationSettings, PushOverviewResponse, WidgetTheme,
};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::App;

const BOOTSTRAP_GM_JSON: &str = include_str!("../../gm_core/tests/fixtures/bootstrap_gm.json");
const MORNING_EN_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_morning_en.json");
const EVENING_ZH_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_evening_zh.json");
const CHAT_LIST_JSON: &str = include_str!("../../gm_core/tests/fixtures/chat_list.json");
const CHAT_DETAIL_JSON: &str = include_str!("../../gm_core/tests/fixtures/chat_detail.json");
const LETTERS_JSON: &str = include_str!("../../gm_core/tests/fixtures/letters.json");
const ABOUT_ME_JSON: &str = include_str!("../../gm_core/tests/fixtures/about_me.json");
const SCHEDULE_WEEK_JSON: &str = include_str!("../../gm_core/tests/fixtures/schedule_week.json");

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
            }
        }
        doc.sections = ordered.clone();
        ed.sections = ordered;
    }
    ed
}

fn base_bootstrap(
    appearance: Appearance,
    locale: Locale,
    is_night: bool,
    secretary_name: &str,
) -> BootstrapResponse {
    let mut bs: BootstrapResponse = serde_json::from_str(BOOTSTRAP_GM_JSON).unwrap();
    bs.language = locale;
    bs.appearance.style = appearance.style;
    bs.appearance.day = appearance.day;
    bs.appearance.night = appearance.night;
    bs.secretary.name = Some(secretary_name.to_string());
    bs.secretary.theme = if is_night {
        EditionKind::Gn
    } else {
        EditionKind::Gm
    };
    bs.release.latest = Some("0.89.0".to_string());
    bs.release.has_unseen = true;
    bs
}

/// 1. Full unified website on Morning Briefing (1280×950, Soft Warm Day, EN)
fn state_morning_warm_desktop_en() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    state.apply_edition(build_cute_morning_en());
    state.apply_activity(ActivityResponse {
        activity: vec![ActivityItem {
            mode: "secretary".to_string(),
            state: "working".to_string(),
            url: "/chat".to_string(),
        }],
    });
    let _ = state.drain_commands();
    state
}

/// 2. Letters view inside unified shell (1280×900, Pixel Picnic Day, `zh-CN`)
fn state_letters_pixel_picnic_zh() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Pixel, DayScheme::Picnic, NightScheme::Picnic);
    let mut state = GoodMorningAppState::new(AppRoute::Letters, app, Locale::ZhCn);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::ZhCn, false, "小雅"));

    let mut resp: LettersResponse = serde_json::from_str(LETTERS_JSON).unwrap();
    resp.weeks.push(LetterWeekSummary {
        week: "2026-09-28".to_string(),
        number: 2,
        latest: false,
        name: "First week of October".to_string(),
        names: gm_core::secondary::LocalizedPair {
            en: "First week of October".to_string(),
            zh_cn: "10月第1周".to_string(),
        },
        range: "Sep 28 – Oct 4".to_string(),
        ranges: gm_core::secondary::LocalizedPair {
            en: "Sep 28 – Oct 4".to_string(),
            zh_cn: "9月28日 – 10月4日".to_string(),
        },
    });
    resp.weeks.push(LetterWeekSummary {
        week: "2026-09-21".to_string(),
        number: 1,
        latest: false,
        name: "Late September".to_string(),
        names: gm_core::secondary::LocalizedPair {
            en: "Late September".to_string(),
            zh_cn: "9月下旬".to_string(),
        },
        range: "Sep 21 – 27".to_string(),
        ranges: gm_core::secondary::LocalizedPair {
            en: "Sep 21 – 27".to_string(),
            zh_cn: "9月21日 – 27日".to_string(),
        },
    });

    if let Some(letter) = resp.letter.as_mut() {
        letter.number = 3;
        letter.lang = "zh-CN".to_string();
        letter.opening =
            "这一周节奏很稳，既完成了 GoodMorning 统一应用外壳，也留出了清晨散步和整理灵感的时间。"
                .to_string();
        letter.signoff = "周日好好休息，下周的日程与提醒我都已经帮你整理妥当啦。".to_string();
        letter.signature.name = "小雅".to_string();
        letter.counts.finished = 5;
        letter.counts.habits = 2;
        letter.counts.ideas = 2;
        letter.finished = vec![
            LetterFinishedGroup {
                project: "GoodMorning".to_string(),
                label: "GoodMorning".to_string(),
                items: vec![
                    LetterFinishedItem {
                        title: "完成 Phase 3D 统一外壳与次级页面迁移".to_string(),
                        count: 1,
                    },
                    LetterFinishedItem {
                        title: "上线 12 套日夜配色主题预览卡片".to_string(),
                        count: 1,
                    },
                    LetterFinishedItem {
                        title: "补齐早晚报天气迷你曲线与无障碍测试".to_string(),
                        count: 1,
                    },
                ],
            },
            LetterFinishedGroup {
                project: String::new(),
                label: "日常生活".to_string(),
                items: vec![
                    LetterFinishedItem {
                        title: "续费铁路年卡并整理秋冬外套".to_string(),
                        count: 1,
                    },
                    LetterFinishedItem {
                        title: "给阳台薄荷和迷迭香浇水修剪".to_string(),
                        count: 1,
                    },
                ],
            },
        ];
        letter.habits = vec![
            LetterHabit {
                title: "清晨公园快走 20 分钟".to_string(),
                times: 5,
                streak_weeks: 3,
            },
            LetterHabit {
                title: "睡前远离屏幕阅读纸质书".to_string(),
                times: 4,
                streak_weeks: 2,
            },
        ];
        letter.ideas = vec![
            "周末试做柠檬百里香野餐三明治".to_string(),
            "把 Pixel 野餐主题做成桌宠日历卡片".to_string(),
        ];
        for item in &mut letter.next.items {
            match item.title.as_str() {
                "Weekly standup" => {
                    item.day_text = "周一 10月12日".to_string();
                    item.title = "团队周例会同步".to_string();
                }
                "Autumn bank holiday" => {
                    item.day_text = "周二 10月13日".to_string();
                    item.time_label = "全天".to_string();
                    item.title = "秋日调休与公园野餐".to_string();
                }
                "Dentist checkup" => {
                    item.day_text = "周三 10月14日".to_string();
                    item.time_label = "时间待确认".to_string();
                    item.title = "牙科常规复查".to_string();
                }
                "Phase 2A PR ready" => {
                    item.day_text = "周四 10月15日".to_string();
                    item.time_label = "截止".to_string();
                    item.title = "Phase 4 WASM 宿主打包联调".to_string();
                }
                _ => {}
            }
        }
    }

    state.apply_letters(resp);
    let _ = state.drain_commands();
    state
}

/// 3. About Me inside unified shell (1280×900, Soft Starry Night, EN)
fn state_about_me_starry_en() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::AboutMe, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, true, "Aria"));
    state.set_is_night(true);

    let mut about: AboutMeResponse = serde_json::from_str(ABOUT_ME_JSON).unwrap();
    about.readonly = false;
    about.ready = true;
    about.secretary.name = "Aria".to_string();
    about.secretary.heading = "What Aria remembers about you".to_string();
    about.secretary.greeting =
        "Edit any line in place — changes save quietly without interrupting your day.".to_string();
    about.profile.secretary_name = "Aria".to_string();
    about.profile.user_name = "Sam".to_string();
    about.profile.city = "London, GB".to_string();
    about.profile.timezone = "Europe/London".to_string();
    about.profile.work_days = "Mon – Fri".to_string();
    about.profile.work_hours = "09:30 – 18:30".to_string();
    about.profile.sleep_time = "23:30".to_string();
    about.profile.secretary_tone = "Warm, concise, reassuring".to_string();
    about.profile.occupations = "Researcher & Systems Builder".to_string();
    about.profile.industry = "AI & Human-Centered Tools".to_string();
    about.news.countries = vec!["GB".to_string(), "US".to_string(), "JP".to_string()];
    about.extras.anime_updates.enabled = true;
    about.extras.anime_updates.titles_count = 4;
    about.extras.game_sales.enabled = true;
    about.extras.game_sales.titles_count = 7;
    about.extras.stock_report.enabled = true;
    about.extras.stock_report.holdings = vec![
        ProfileStockHolding {
            symbol: "AAPL".to_string(),
            code: "AAPL".to_string(),
            name: "Apple".to_string(),
            shares: 12.0,
            cost: Some(185.0),
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
        },
        ProfileStockHolding {
            symbol: "NVDA".to_string(),
            code: "NVDA".to_string(),
            name: "NVIDIA".to_string(),
            shares: 25.0,
            cost: Some(112.0),
            currency: "USD".to_string(),
            currency_symbol: "$".to_string(),
        },
    ];
    about.extras.weekly_letter.enabled = true;
    about.calendar.linked = true;
    about.calendar.holiday_countries.codes = vec!["GB-ENG".to_string(), "CN".to_string()];

    state.apply_about_me(about);
    let _ = state.drain_commands();
    state
}

/// 4. Phone unified shell with Appearance 12-theme swatch picker open (390×844, Morning Sky, EN)
fn state_settings_phone_morning_en() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    state.apply_edition(build_cute_morning_en());
    state.overlay = ActiveOverlay::Settings;
    let _ = state.drain_commands();
    state
}

fn build_cute_morning_zh() -> EditionResponse {
    let mut ed = build_cute_morning_en();
    ed.greeting = "早上好，今天留一点从容的空间。".to_string();
    ed.opening = "伦敦 · 节奏清晰的一天，一步一步来。清晨微凉，15:00 后可能有阵雨。".to_string();
    ed.closing = "慢慢开启今天吧——备一件薄外套和折叠伞就够了。".to_string();
    ed.week_days = sample_week_days(Locale::ZhCn);
    if let Some(doc) = ed.document.as_mut() {
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
        doc.closing = ed.closing.clone();
        for sec in &mut doc.sections {
            match sec.section_type.as_str() {
                "weather" => {
                    sec.title = "今日天气".to_string();
                    sec.title_base = "天气".to_string();
                    sec.note = "温和的秋日节奏——早间通勤清爽，傍晚回家记得带把小伞。".to_string();
                }
                "news" => {
                    sec.title = "要闻速览 — 07:12".to_string();
                    sec.title_base = "要闻".to_string();
                }
                "schedule" => {
                    sec.title = "今日日程".to_string();
                    sec.title_base = "日程".to_string();
                }
                "tasks" => {
                    sec.title = "今日待办".to_string();
                    sec.title_base = "待办".to_string();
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

/// 5. Desktop Pixel Grass Block `zh-CN` Morning (1440×900)
fn state_pixel_morning_grass_zh() -> GoodMorningAppState {
    let app = Appearance::new(
        StyleKind::Pixel,
        DayScheme::GrassBlock,
        NightScheme::GrassBlock,
    );
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, Locale::ZhCn);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::ZhCn, false, "小雅"));
    state.apply_edition(build_cute_morning_zh());
    state.apply_activity(ActivityResponse {
        activity: vec![ActivityItem {
            mode: "secretary".to_string(),
            state: "working".to_string(),
            url: "/chat".to_string(),
        }],
    });
    let _ = state.drain_commands();
    state
}

/// 6. Phone Pixel Grass Block EN Morning (390×844)
fn state_pixel_morning_phone_en() -> GoodMorningAppState {
    let app = Appearance::new(
        StyleKind::Pixel,
        DayScheme::GrassBlock,
        NightScheme::GrassBlock,
    );
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    state.apply_edition(build_cute_morning_en());
    let _ = state.drain_commands();
    state
}

/// 7. Desktop Pixel Picnic Schedule (1440×900)
fn state_pixel_schedule_picnic() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Pixel, DayScheme::Picnic, NightScheme::Picnic);
    let mut state = GoodMorningAppState::new(AppRoute::Schedule, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    let sched: ScheduleResponse = serde_json::from_str(SCHEDULE_WEEK_JSON).unwrap();
    state.apply_schedule(sched);
    let _ = state.drain_commands();
    state
}

/// Declutter suite states (Phone 390×844 & Desktop 1440×900)
fn state_declutter_morning_soft() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    let mut ed = build_cute_morning_en();
    ed.greeting = "Team check-in at 09:30, rain from 15:00".to_string();
    ed.opening = "Good morning, Alex.".to_string();
    if let Some(doc) = ed.document.as_mut() {
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
    }
    state.apply_edition(ed);
    let _ = state.drain_commands();
    state
}

fn state_declutter_morning_pixel() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Pixel, DayScheme::Warm, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    let mut ed = build_cute_morning_en();
    ed.greeting = "Team check-in at 09:30, rain from 15:00".to_string();
    ed.opening = "Good morning, Alex.".to_string();
    if let Some(doc) = ed.document.as_mut() {
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
    }
    state.apply_edition(ed);
    let _ = state.drain_commands();
    state
}

fn state_declutter_evening_starry() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Evening, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, true, "Aria"));
    state.set_is_night(true);
    let mut ed: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    ed.kind = EditionKind::Gn;
    ed.date = "2026-10-13".to_string();
    ed.greeting = "Design review and workshop overlap at 14:30".to_string();
    ed.opening = "Good evening, Alex.".to_string();
    ed.week_days = sample_week_days(Locale::En);
    if let Some(doc) = ed.document.as_mut() {
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
    }
    state.apply_edition(ed);
    let _ = state.drain_commands();
    state
}

fn state_declutter_schedule_week() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Schedule, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    let sched: ScheduleResponse = serde_json::from_str(SCHEDULE_WEEK_JSON).unwrap();
    state.apply_schedule(sched);
    let _ = state.drain_commands();
    state
}

fn state_declutter_full_chat() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Chat, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    let mut list: ChatListResponse = serde_json::from_str(CHAT_LIST_JSON).unwrap();
    list.secretary_name = Some("Aria".to_string());
    state.apply_chat_list(list);
    let mut detail: ChatDetailResponse = serde_json::from_str(CHAT_DETAIL_JSON).unwrap();
    detail.secretary_name = Some("Aria".to_string());
    state.apply_chat_detail(detail);
    let _ = state.drain_commands();
    state
}

fn state_declutter_letters() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Letters, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, false, "Aria"));
    let resp: LettersResponse = serde_json::from_str(LETTERS_JSON).unwrap();
    state.apply_letters(resp);
    let _ = state.drain_commands();
    state
}

fn state_declutter_about_me() -> GoodMorningAppState {
    state_about_me_starry_en()
}

fn state_declutter_evening_checkin() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Evening, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, true, "Aria"));
    state.set_is_night(true);
    let mut ed: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    ed.kind = EditionKind::Gn;
    ed.date = "2026-10-13".to_string();
    ed.greeting = "Before I write tonight's note".to_string();
    ed.opening = "Good evening, Alex.".to_string();
    ed.week_days = sample_week_days(Locale::En);
    ed.checkin = Some(
        serde_json::from_value::<CheckinState>(serde_json::json!({
            "active": true,
            "job_id": "job_checkin_1",
            "form_id": "preflight_0123456789abcdef0123456789abcdef",
            "title": "Evening check-in",
            "recovery": "Refresh task list",
            "recovery_action": "refresh",
            "fields": [
                {
                    "key": "completed",
                    "title": "Due today",
                    "type": "multiselect",
                    "options": [
                        { "value": "t1", "label": "Draft the methods", "description": "Atlas · Fri, Oct 16" },
                        { "value": "t2", "label": "Prepare comparison figure", "description": "Atlas" }
                    ]
                },
                {
                    "key": "completed_longterm",
                    "title": "Anything extra?",
                    "type": "multiselect",
                    "options": [
                        { "value": "e1", "label": "Take a short walk", "group": "Personal", "rest": true }
                    ]
                },
                {
                    "key": "tidy_1",
                    "title": "Renew railcard",
                    "description": "Open for 14 days",
                    "tidy": true,
                    "type": "select",
                    "options": [
                        { "value": "done", "label": "Done" },
                        { "value": "drop", "label": "Drop it" }
                    ]
                },
                {
                    "key": "details",
                    "title": "Anything else?",
                    "description": "Optional note",
                    "type": "string"
                }
            ]
        }))
        .unwrap(),
    );
    state.apply_edition(ed);
    let _ = state.drain_commands();
    state
}

fn render_preview_with_hook(
    out_dir: &Path,
    filename: &str,
    size: (f32, f32),
    is_night: bool,
    build_state: impl FnOnce() -> GoodMorningAppState + 'static,
    post_init: impl FnOnce(&mut GoodMorningAppState),
) {
    let spec = build_app_spec(
        "GoodMorning App Preview",
        size,
        GoodMorningAppState::default,
    );
    let app = App::new(spec).init(build_state);
    let mut harness = UiTestHarness::new(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .scale(2.0)
            .dark(is_night)
            .reduced_motion(true),
    )
    .expect("create UiTestHarness");

    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
        reg.desk_anim.pause();
        reg.desk_anim.seek_frame(12);
    }
    harness.update(|s, _| post_init(s));
    harness.step_frames(6);
    harness.assert_a11y_no_horizontal_overflow();

    let out_path = out_dir.join(filename);
    let (w, h, bytes) = harness
        .save_png(&out_path)
        .expect("save 2x HiDPI app preview PNG");
    println!(
        "Rendered {} ({w}x{h} px, {:.1} KiB)",
        out_path.display(),
        bytes as f64 / 1024.0
    );
}

fn render_preview(
    out_dir: &Path,
    filename: &str,
    size: (f32, f32),
    is_night: bool,
    build_state: impl FnOnce() -> GoodMorningAppState + 'static,
) {
    render_preview_with_hook(out_dir, filename, size, is_night, build_state, |_| {});
}

fn attach_sample_custom_avatar(state: &mut GoodMorningAppState) {
    let (day_img, night_img, profile_img) = {
        let Some(reg) = state.assets.as_ref() else {
            return;
        };
        let profile = reg.cache.load_scaled(
            std::sync::Arc::<[u8]>::from(gm_ui::assets::bundled::PORTRAIT_F2),
            128.0,
            2.0,
        );
        let day = reg.cache.load_scaled(
            std::sync::Arc::<[u8]>::from(gm_ui::assets::bundled::PORTRAIT_M2),
            256.0,
            2.0,
        );
        (day.clone(), day, profile)
    };
    state.settings.avatar_id = "custom".into();
    if !state.settings.avatars.iter().any(|a| a.id == "custom") {
        state.settings.avatars.push(AvatarOption {
            id: "custom".into(),
            night: Some("/api/avatar/image/preview_night.png".into()),
            day: Some("/api/avatar/image/preview_day.png".into()),
            night_animated: None,
            day_animated: None,
            profile: Some("/api/avatar/image/preview_profile.png".into()),
        });
    }
    state.set_custom_avatar_images(
        Some(day_img),
        Some(night_img),
        Some(profile_img),
        (
            Some("/api/avatar/image/preview_day.png".into()),
            Some("/api/avatar/image/preview_night.png".into()),
            Some("/api/avatar/image/preview_profile.png".into()),
        ),
    );
}

fn state_hosted_settings_tab(tab: Option<SettingsTab>, style: StyleKind) -> GoodMorningAppState {
    let app = Appearance::new(style, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, Locale::En);
    state.set_reduced_motion(true);
    let mut bs = base_bootstrap(app, Locale::En, false, "Aria");
    bs.gateway.hosted = true;
    bs.gateway.can_change_password = true;
    bs.gateway.can_logout = true;
    bs.gateway.push.enabled = true;
    bs.gateway.push.public_key = Some("BPubKeyPreview123".into());
    bs.gateway.app_link_id = Some("fedcba9876543210".into());
    bs.location.city = Some("London, GB".into());
    bs.location.timezone = Some("Europe/London".into());
    bs.location.offset = Some("UTC+01:00".into());
    state.apply_bootstrap(bs);
    state.apply_edition(build_cute_morning_en());
    state.set_device_id(Some("fedcba9876543210".into()));
    state.set_current_push_device_id(Some("0123456789abcdef".into()));
    state.settings.push_enabled = true;
    state.settings.confirmed_push_enabled = true;
    state.apply_push_overview(PushOverviewResponse {
        public_key: "BPubKeyPreview123".into(),
        devices: vec![PushDeviceItem {
            id: "0123456789abcdef".into(),
            label: "Chrome on Linux".into(),
            created: Some(1_728_518_400.0),
            linked: false,
            settings: PushNotificationSettings {
                briefing: true,
                waiting: true,
                chat: true,
                events: true,
                lead: 15,
                gm: true,
                gm_time: "07:30".into(),
                gn: true,
                gn_time: "21:00".into(),
            },
        }],
        links: vec![
            AppLinkItem {
                id: "fedcba9876543210".into(),
                label: "Pixel 9 Pro".into(),
                created: Some(1_728_518_500.0),
                used: Some(1_728_604_800.0),
                notifies: true,
                settings: PushNotificationSettings::default(),
                appearance: None,
                widgets: WidgetTheme::Clock,
            },
            AppLinkItem {
                id: "1122334455667788".into(),
                label: "Galaxy S24".into(),
                created: Some(1_727_740_800.0),
                used: Some(1_728_518_400.0),
                notifies: false,
                settings: PushNotificationSettings::default().with_all_disabled(),
                appearance: None,
                widgets: WidgetTheme::Phone,
            },
        ],
    });
    if let Some(t) = tab {
        state.overlay = ActiveOverlay::Settings;
        state.settings.active_tab = t;
    }
    let _ = state.drain_commands();
    state
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pixel_icons_only = args.iter().any(|a| a == "--pixel-icons");
    let declutter_suite = args.iter().any(|a| a == "--declutter");
    let settings_tabs_suite = args.iter().any(|a| a == "--settings-tabs");
    let prefix = args
        .windows(2)
        .find(|w| w[0] == "--prefix")
        .map(|w| w[1].clone())
        .unwrap_or_else(|| "after".to_string());
    let mut positional: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--prefix" {
            i += 2;
            continue;
        }
        if !args[i].starts_with("--") {
            positional.push(args[i].clone());
        }
        i += 1;
    }
    let out_dir = positional
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-app-previews"));
    std::fs::create_dir_all(&out_dir).expect("create preview output dir");

    if settings_tabs_suite {
        render_preview(
            &out_dir,
            "header-gear-phone.png",
            (390.0, 844.0),
            false,
            || state_hosted_settings_tab(None, StyleKind::Soft),
        );
        render_preview(
            &out_dir,
            "header-gear-desktop.png",
            (1440.0, 900.0),
            false,
            || state_hosted_settings_tab(None, StyleKind::Soft),
        );
        for (name, tab) in [
            ("appearance", SettingsTab::Appearance),
            ("notifications", SettingsTab::Notifications),
            ("phones", SettingsTab::Phones),
            ("account", SettingsTab::Account),
        ] {
            render_preview(
                &out_dir,
                &format!("settings-{name}-phone.png"),
                (390.0, 844.0),
                false,
                move || state_hosted_settings_tab(Some(tab), StyleKind::Soft),
            );
            render_preview(
                &out_dir,
                &format!("settings-{name}-desktop.png"),
                (1440.0, 900.0),
                false,
                move || state_hosted_settings_tab(Some(tab), StyleKind::Soft),
            );
        }
        render_preview(
            &out_dir,
            "settings-appearance-pixel-desktop.png",
            (1440.0, 900.0),
            false,
            || state_hosted_settings_tab(Some(SettingsTab::Appearance), StyleKind::Pixel),
        );
        // Pixel phone previews at 390x844 and 360x800 for all 4 tabs
        for (name, tab) in [
            ("appearance", SettingsTab::Appearance),
            ("notifications", SettingsTab::Notifications),
            ("phones", SettingsTab::Phones),
            ("account", SettingsTab::Account),
        ] {
            render_preview(
                &out_dir,
                &format!("settings-{name}-pixel-phone-390.png"),
                (390.0, 844.0),
                false,
                move || state_hosted_settings_tab(Some(tab), StyleKind::Pixel),
            );
            render_preview(
                &out_dir,
                &format!("settings-{name}-pixel-phone-360.png"),
                (360.0, 800.0),
                false,
                move || state_hosted_settings_tab(Some(tab), StyleKind::Pixel),
            );
        }
        // Soft 360x800 narrow phone checks
        for (name, tab) in [
            ("appearance", SettingsTab::Appearance),
            ("account", SettingsTab::Account),
        ] {
            render_preview(
                &out_dir,
                &format!("settings-{name}-soft-phone-360.png"),
                (360.0, 800.0),
                false,
                move || state_hosted_settings_tab(Some(tab), StyleKind::Soft),
            );
        }
        // Custom uploaded avatar previews (Settings Account tab + live Morning briefing desk)
        render_preview_with_hook(
            &out_dir,
            "settings-account-custom-avatar-phone.png",
            (390.0, 844.0),
            false,
            || state_hosted_settings_tab(Some(SettingsTab::Account), StyleKind::Soft),
            attach_sample_custom_avatar,
        );
        render_preview_with_hook(
            &out_dir,
            "settings-account-custom-avatar-desktop.png",
            (1440.0, 900.0),
            false,
            || state_hosted_settings_tab(Some(SettingsTab::Account), StyleKind::Soft),
            attach_sample_custom_avatar,
        );
        render_preview_with_hook(
            &out_dir,
            "briefing-custom-avatar-phone.png",
            (390.0, 844.0),
            false,
            || state_hosted_settings_tab(None, StyleKind::Soft),
            attach_sample_custom_avatar,
        );
        return;
    }

    if declutter_suite {
        let suites: [(&str, bool, fn() -> GoodMorningAppState); 8] = [
            ("morning-soft", false, state_declutter_morning_soft),
            ("morning-pixel", false, state_declutter_morning_pixel),
            ("evening-starry", true, state_declutter_evening_starry),
            ("schedule-week", false, state_declutter_schedule_week),
            ("full-chat", false, state_declutter_full_chat),
            ("letters", false, state_declutter_letters),
            ("about-me", true, state_declutter_about_me),
            ("evening-checkin", true, state_declutter_evening_checkin),
        ];
        for (name, is_night, builder) in suites {
            render_preview(
                &out_dir,
                &format!("{prefix}-{name}-phone.png"),
                (390.0, 844.0),
                is_night,
                builder,
            );
            render_preview(
                &out_dir,
                &format!("{prefix}-{name}-desktop.png"),
                (1440.0, 900.0),
                is_night,
                builder,
            );
        }
        render_preview(
            &out_dir,
            &format!("{prefix}-schedule-day-phone.png"),
            (390.0, 844.0),
            false,
            || {
                let mut s = state_declutter_schedule_week();
                let mut sched: ScheduleResponse = serde_json::from_str(SCHEDULE_WEEK_JSON).unwrap();
                sched.mode = gm_core::schedule::ScheduleMode::Day;
                if let Some(today_day) = sched.days.iter().find(|d| d.is_today).cloned() {
                    sched.heading = Some("Sat, Oct 10".to_string());
                    sched.days = vec![today_day];
                }
                s.schedule.mode = gm_core::schedule::ScheduleMode::Day;
                s.apply_schedule(sched);
                let _ = s.drain_commands();
                s
            },
        );
        return;
    }

    if pixel_icons_only {
        render_preview(
            &out_dir,
            "pixel-morning-grass-zh.png",
            (1440.0, 900.0),
            false,
            state_pixel_morning_grass_zh,
        );
        render_preview(
            &out_dir,
            "pixel-morning-phone-en.png",
            (390.0, 844.0),
            false,
            state_pixel_morning_phone_en,
        );
        render_preview(
            &out_dir,
            "pixel-schedule-picnic.png",
            (1440.0, 900.0),
            false,
            state_pixel_schedule_picnic,
        );
        return;
    }

    render_preview(
        &out_dir,
        "app-whole-morning-warm-desktop-en.png",
        (1280.0, 950.0),
        false,
        state_morning_warm_desktop_en,
    );
    render_preview(
        &out_dir,
        "app-whole-letters-pixel-picnic-zh.png",
        (1280.0, 900.0),
        false,
        state_letters_pixel_picnic_zh,
    );
    render_preview(
        &out_dir,
        "app-whole-about-me-starry-en.png",
        (1280.0, 900.0),
        true,
        state_about_me_starry_en,
    );
    render_preview(
        &out_dir,
        "app-whole-settings-phone-morning-en.png",
        (390.0, 844.0),
        false,
        state_settings_phone_morning_en,
    );
}
