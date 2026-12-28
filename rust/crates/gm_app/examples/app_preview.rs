//! Renders 4 crisp 2× HiDPI visual previews of the unified GoodMorning Rune app shell (`gm_app`):
//! 1. `app-whole-morning-warm-desktop-en.png` (`1280×950`, full unified website on Morning Briefing, Soft Warm Day, EN)
//! 2. `app-whole-letters-pixel-picnic-zh.png` (`1280×900`, Letters view inside unified shell, Pixel Picnic Day, `zh-CN`)
//! 3. `app-whole-about-me-starry-en.png` (`1280×900`, About Me inside unified shell, Soft Starry Night, EN)
//! 4. `app-whole-settings-phone-morning-en.png` (`390×844`, Phone unified shell with Appearance 12-theme swatch picker open!)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_app \
//!     --features tooling --example app_preview -- "$OUT_DIR"
//!
//! Suites: `--declutter`, `--settings-tabs`, `--pixel-icons`, `--overlays`.

use std::path::{Path, PathBuf};

use gm_app::state::{AuthPromptKind, MaintenanceOverlay};
use gm_app::{ActiveOverlay, GoodMorningAppState, SettingsTab, build_app_spec};
use gm_briefing::{BriefingSource, SubmissionStatus};
use gm_core::appearance::{
    AppRoute, Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind,
};
use gm_core::bootstrap::BootstrapResponse;
use gm_core::briefing::{
    BriefingBlock, BriefingSection, CheckinState, EditionResponse, OfflineSnapshotResponse,
    PreviewPlanItem, PreviewResponse, WeatherHourly, WeekDayChip,
};
use gm_core::chat::{AvatarOption, ChatDetailResponse, ChatListResponse};
use gm_core::format::compute_weather_y_scale;
use gm_core::schedule::ScheduleResponse;
use gm_core::secondary::{
    AboutMeResponse, ActivityItem, ActivityResponse, AppLinkItem, LetterFinishedGroup,
    LetterFinishedItem, LetterHabit, LetterWeekSummary, LettersResponse, PatchNotesDocument,
    ProfileStockHolding, PushDeviceItem, PushNotificationSettings, PushOverviewResponse, QueueItem,
    QueueStatusResponse, WidgetTheme,
};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::{App, TextEdit};

const BOOTSTRAP_GM_JSON: &str = include_str!("../../gm_core/tests/fixtures/bootstrap_gm.json");
const MORNING_EN_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_morning_en.json");
const EVENING_ZH_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_evening_zh.json");
const PREVIEW_JSON: &str = include_str!("../../gm_core/tests/fixtures/preview_initial.json");
const OFFLINE_JSON: &str = include_str!("../../gm_core/tests/fixtures/offline_morning.json");
const PATCH_NOTES_JSON: &str = include_str!("../../../../assets/web/patch-notes.json");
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

/// Replaces whole string values anywhere in a fixture.
fn translate(value: &mut serde_json::Value, pairs: &[(&str, &str)]) {
    match value {
        serde_json::Value::String(s) => {
            if let Some((_, zh)) = pairs.iter().find(|(en, _)| en == s) {
                *s = (*zh).to_string();
            }
        }
        serde_json::Value::Array(items) => {
            items.iter_mut().for_each(|v| translate(v, pairs));
        }
        serde_json::Value::Object(map) => {
            map.values_mut().for_each(|v| translate(v, pairs));
        }
        _ => {}
    }
}

fn build_cute_morning_zh() -> EditionResponse {
    const PAIRS: &[(&str, &str)] = &[
        // Weather
        ("Weather", "天气"),
        (
            "A mild autumn rhythm — bright for the morning commute, then bring a compact umbrella for the walk home.",
            "温和的秋日节奏——早间通勤清爽，傍晚回家记得带把小伞。",
        ),
        ("High · low 11°", "最高 · 最低 11°"),
        (
            "A cool start, with a softer afternoon. A light layer should do.",
            "清晨微凉，午后舒适，一件薄外套就够了。",
        ),
        ("Dry until 15:00", "15:00 前无雨"),
        ("Then rain likely · up to 70%", "之后可能下雨 · 最高 70%"),
        (
            "Dry until mid-afternoon; bring a small umbrella for the way home.",
            "下午三点前无雨，回家路上备把小伞。",
        ),
        ("Good", "优"),
        ("AQI 22–35 through the day", "全天 AQI 22–35"),
        ("A comfortable day for a short walk.", "很适合出门散散步。"),
        ("Temperature", "气温"),
        ("Precipitation", "降水"),
        ("AQI", "空气质量"),
        ("This morning", "上午"),
        ("This afternoon", "下午"),
        ("This evening", "晚上"),
        // News
        ("News — as of 07:12", "要闻 — 07:12"),
        ("News", "要闻"),
        ("UK", "英国"),
        ("Technology", "科技"),
        ("Grid battery rollout expands", "电网储能站加速铺开"),
        (
            "New storage sites go live across the UK.",
            "英国多地新储能站投入使用。",
        ),
        ("Battery storage site in Kent", "肯特郡的储能站"),
        (
            "WASM component model reaches milestone",
            "WASM 组件模型迎来重要进展",
        ),
        (
            "Smaller binaries and faster startup times.",
            "体积更小，启动更快。",
        ),
        // Schedule
        ("Schedule", "日程"),
        ("Today", "今天"),
        ("All day", "全天"),
        ("TBC", "待定"),
        ("Team Summit", "团队峰会"),
        ("HQ", "总部"),
        ("Dentist Follow-up", "牙科复诊"),
        ("Clinic", "诊所"),
        ("Call to confirm", "打电话确认时间"),
        ("Architecture Sync", "架构同步会"),
        ("Room 4B", "4B 会议室"),
        ("Bring API notes", "带上接口笔记"),
        ("Design Review", "设计评审"),
        ("Quick Triage", "快速分诊"),
        ("Desk", "工位"),
        // Tasks
        ("Tasks", "待办"),
        ("1 open", "1 项未完成"),
        ("To be scheduled", "待安排"),
        ("Ship JSON API", "上线 JSON 接口"),
        ("Due: Mon, Oct 12", "截止：10月12日 周一"),
        ("Tidy notes", "整理笔记"),
        ("General", "日常"),
        ("Optional", "可选"),
        ("Soft target: Tue, Oct 20", "目标：10月20日 周二"),
        ("Train fare watch", "火车票价关注"),
        ("Tickets dropped to £34.", "票价降到了 £34。"),
        ("Rail", "铁路"),
        // Stocks
        ("Stocks", "行情"),
        ("A-shares", "A 股"),
        ("US stocks", "美股"),
        ("SSE Composite", "上证指数"),
        ("Kweichow Moutai", "贵州茅台"),
        ("Apple", "苹果"),
    ];
    let mut value = serde_json::to_value(build_cute_morning_en()).unwrap();
    translate(&mut value, PAIRS);
    let mut ed: EditionResponse = serde_json::from_value(value).unwrap();
    ed.lang = "zh-CN".to_string();
    ed.greeting = "早上好，今天留一点从容的空间。".to_string();
    ed.opening = "伦敦 · 节奏清晰的一天，一步一步来。清晨微凉，15:00 后可能有阵雨。".to_string();
    ed.closing = "慢慢开启今天吧——备一件薄外套和折叠伞就够了。".to_string();
    ed.week_days = sample_week_days(Locale::ZhCn);
    if let Some(doc) = ed.document.as_mut() {
        doc.greeting = ed.greeting.clone();
        doc.opening = ed.opening.clone();
        doc.closing = ed.closing.clone();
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

/// English evening edition: the saved evening shell with the English forecast from the live
/// preview fixture, and a curve that peaks at the stated high.
fn build_evening_en() -> EditionResponse {
    let mut ed: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    let preview: PreviewResponse = serde_json::from_str(PREVIEW_JSON).unwrap();
    let mut sections = preview.sections.unwrap_or_default();
    match_evening_curve(&mut sections);
    ed.kind = EditionKind::Gn;
    ed.lang = "en".to_string();
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = sections.clone();
    }
    ed.sections = sections;
    ed
}

/// Gives the evening weather section an hourly curve that agrees with its headline.
fn match_evening_curve(sections: &mut [BriefingSection]) {
    for blk in sections.iter_mut().flat_map(|s| &mut s.blocks) {
        if let BriefingBlock::Outlook(outlook) = blk {
            outlook.sky_text = "Dry morning, showers later".to_string();
            if let Some(rain) = outlook.rain_summary.as_mut() {
                rain.value = "Dry until 15:00".to_string();
                rain.sub = "Then rain likely · up to 70%".to_string();
            }
            if let Some(hourly) = outlook.hourly.as_mut() {
                apply_realistic_hourly_curve(hourly, 9.0, 18.0);
            }
        }
    }
}

fn state_declutter_evening_starry() -> GoodMorningAppState {
    let app = Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Evening, app, Locale::En);
    state.set_reduced_motion(true);
    state.apply_bootstrap(base_bootstrap(app, Locale::En, true, "Aria"));
    state.set_is_night(true);
    let mut ed: EditionResponse = build_evening_en();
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
    let mut ed: EditionResponse = build_evening_en();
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
            "already_done": ["Morning run", "Review PR #548"],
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
                    "title": "Finished early?",
                    "type": "multiselect",
                    "options": [
                        { "value": "e1", "label": "Outline the results section", "description": "Due Mon, Oct 19", "group": "Atlas" },
                        { "value": "e2", "label": "Reply to the reviewers", "description": "Due Wed, Oct 21", "group": "Atlas" },
                        { "value": "e3", "label": "Book the dentist", "group": "Personal" },
                        { "value": "e4", "label": "Order Sam’s birthday present", "description": "Due Fri, Oct 23", "group": "Personal" }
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

/// The evening check-in pop-up, page by page.
fn render_checkin_suite(out_dir: &Path) {
    const DESKTOP: (f32, f32) = (1440.0, 900.0);
    const PHONE: (f32, f32) = (390.0, 844.0);
    let answer = |s: &mut GoodMorningAppState, verdicts: &[bool]| {
        let fields = s.evening.active_checkin().unwrap().fields.clone();
        let draft = s.evening.checkin_draft.as_mut().unwrap();
        for done in verdicts {
            draft.answer_due(&fields, *done);
        }
    };
    let details = move |s: &mut GoodMorningAppState| {
        answer(s, &[true, false]);
        let draft = s.evening.checkin_draft.as_mut().unwrap();
        draft.early.insert("e1".to_string());
        draft.tidy.insert("tidy_1".to_string(), "done".to_string());
        draft.step = 3;
        s.evening.checkin_details_edit =
            rune::TextEdit::new("A calm day. The methods section finally reads well.");
    };
    let style = |s: &mut GoodMorningAppState, style: StyleKind, locale: Locale| {
        let app = Appearance::new(style, DayScheme::Warm, NightScheme::Starry);
        s.apply_bootstrap(base_bootstrap(app, locale, true, "Aria"));
        s.set_is_night(true);
        let _ = s.drain_commands();
    };
    type Shot<'a> = (&'a str, (f32, f32), Box<dyn Fn(&mut GoodMorningAppState)>);
    let shots: Vec<Shot> = vec![
        ("step1-due-desktop", DESKTOP, Box::new(|_| {})),
        ("step1-due-phone", PHONE, Box::new(|_| {})),
        (
            "step1-due-answered-desktop",
            DESKTOP,
            Box::new(move |s| answer(s, &[true])),
        ),
        (
            "step2-early-desktop",
            DESKTOP,
            Box::new(move |s| answer(s, &[true, false])),
        ),
        (
            "step2-early-expanded-desktop",
            DESKTOP,
            Box::new(move |s| {
                answer(s, &[true, false]);
                let draft = s.evening.checkin_draft.as_mut().unwrap();
                draft.expanded_early_groups.insert("Atlas".to_string());
                draft.early.insert("e1".to_string());
            }),
        ),
        (
            "step2-early-phone",
            PHONE,
            Box::new(move |s| answer(s, &[true, false])),
        ),
        (
            "step2-early-expanded-phone",
            PHONE,
            Box::new(move |s| {
                answer(s, &[true, false]);
                let draft = s.evening.checkin_draft.as_mut().unwrap();
                draft.expanded_early_groups.insert("Atlas".to_string());
                draft.early.insert("e1".to_string());
            }),
        ),
        (
            "step3-tidy-desktop",
            DESKTOP,
            Box::new(move |s| {
                answer(s, &[true, false]);
                let draft = s.evening.checkin_draft.as_mut().unwrap();
                draft.step = 2;
                draft.tidy.insert("tidy_1".to_string(), "done".to_string());
            }),
        ),
        ("step4-summary-desktop", DESKTOP, Box::new(details)),
        ("step4-summary-phone", PHONE, Box::new(details)),
        (
            "launcher-closed-desktop",
            DESKTOP,
            Box::new(|s| s.close_checkin_modal()),
        ),
        (
            "launcher-closed-phone",
            PHONE,
            Box::new(|s| s.close_checkin_modal()),
        ),
        (
            "saved-desktop",
            DESKTOP,
            Box::new(move |s| {
                details(s);
                let checkin = s.evening.active_checkin().unwrap().clone();
                let form_id = {
                    let draft = s.evening.checkin_draft.as_mut().unwrap();
                    draft.sent_total = draft.done_total_with_earlier(&checkin);
                    draft.status = SubmissionStatus::Pending;
                    draft.form_id.clone()
                };
                s.evening.on_checkin_succeeded(&form_id);
            }),
        ),
        (
            "pixel-night-step1-desktop",
            DESKTOP,
            Box::new(move |s| {
                style(s, StyleKind::Pixel, Locale::En);
                answer(s, &[true]);
            }),
        ),
        (
            "pixel-night-step1-phone-zh",
            PHONE,
            Box::new(move |s| style(s, StyleKind::Pixel, Locale::ZhCn)),
        ),
        (
            "pixel-night-step2-desktop",
            DESKTOP,
            Box::new(move |s| {
                style(s, StyleKind::Pixel, Locale::En);
                answer(s, &[true, false]);
            }),
        ),
        (
            "pixel-night-launcher-desktop",
            DESKTOP,
            Box::new(move |s| {
                style(s, StyleKind::Pixel, Locale::En);
                s.close_checkin_modal();
            }),
        ),
    ];
    for (name, size, setup) in shots {
        render_preview_with_hook(
            out_dir,
            &format!("checkin-{name}.png"),
            size,
            true,
            state_declutter_evening_checkin,
            setup,
        );
    }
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

/// Base state of the overlay suite: a full Morning briefing in the given look and language.
fn state_overlay_base(style: StyleKind, locale: Locale, is_night: bool) -> GoodMorningAppState {
    let app = Appearance::new(style, DayScheme::MorningSky, NightScheme::Starry);
    let mut state = GoodMorningAppState::new(AppRoute::Morning, app, locale);
    state.set_reduced_motion(true);
    let name = match locale {
        Locale::En => "Aria",
        Locale::ZhCn => "小雅",
    };
    let mut bs = base_bootstrap(app, locale, is_night, name);
    bs.location.city = Some("London, GB".into());
    bs.location.timezone = Some("Europe/London".into());
    bs.location.offset = Some("UTC+01:00".into());
    state.apply_bootstrap(bs);
    state.set_is_night(is_night);
    state.apply_edition(match locale {
        Locale::En => build_cute_morning_en(),
        Locale::ZhCn => build_cute_morning_zh(),
    });
    if is_night {
        let mut ed = build_evening_en();
        ed.date = "2026-10-13".to_string();
        ed.greeting = "Clear morning, showers after 15:00".to_string();
        ed.opening = "Good evening, Alex.".to_string();
        ed.week_days = sample_week_days(locale);
        if let Some(doc) = ed.document.as_mut() {
            doc.greeting = ed.greeting.clone();
            doc.opening = ed.opening.clone();
        }
        state.navigate(AppRoute::Evening);
        state.apply_edition(ed);
    }
    let _ = state.drain_commands();
    state
}

fn fill_activity(state: &mut GoodMorningAppState) {
    let item = |mode: &str, status: &str| ActivityItem {
        mode: mode.to_string(),
        state: status.to_string(),
        url: "/chat".to_string(),
    };
    state.apply_activity(ActivityResponse {
        activity: vec![item("gm", "working"), item("secretary", "waiting")],
    });
    state.apply_queue(QueueStatusResponse {
        queue: vec![QueueItem {
            work: "gn".to_string(),
            position: 2,
            chat: None,
            job: None,
            date: Some("2026-10-13".to_string()),
            edition: Some(EditionKind::Gn),
            previous: None,
        }],
        depth: 2,
        active: Some(true),
    });
}

fn set_long_location(state: &mut GoodMorningAppState) {
    state.location.current.city = Some("Comodoro Rivadavia, Chubut, AR".into());
    state.location.current.timezone = Some("America/Argentina/Comodoro_Rivadavia".into());
    state.location.current.offset = Some("UTC\u{2212}03:00".into());
}

fn state_location_picker(style: StyleKind, locale: Locale) -> GoodMorningAppState {
    let mut state = state_overlay_base(style, locale, false);
    state.open_location();
    state.location.query = TextEdit::new("San");
    let _ = state.location.trigger_search_now();
    let result = |label: &str, zone: &str, offset: &str| {
        serde_json::json!({
            "label": label, "city": label, "name": label, "timezone": zone, "offset": offset,
            "admin1": "", "country": "", "country_code": "", "region": "global",
            "latitude": 0.0, "longitude": 0.0, "population": 0,
        })
    };
    let resp = serde_json::from_value(serde_json::json!({ "results": [
        result("San Juan, Argentina", "America/Argentina/San_Juan", "UTC-03:00"),
        result("San Salvador de Jujuy, Argentina", "America/Argentina/Jujuy", "UTC-03:00"),
        result("San Francisco, California, United States", "America/Los_Angeles", "UTC-07:00"),
    ] }))
    .unwrap();
    state.apply_location_search_for("San", resp);
    state.location.selected_index = Some(1);
    let _ = state.drain_commands();
    state
}

fn state_patch_notes(locale: Locale) -> GoodMorningAppState {
    let mut state = state_overlay_base(StyleKind::Soft, locale, false);
    state.patch_notes.document =
        serde_json::from_str::<PatchNotesDocument>(PATCH_NOTES_JSON).unwrap();
    state.open_patch_notes();
    let _ = state.drain_commands();
    state
}

/// Evening edition being written, two of five sections in.
fn state_waiting_writing() -> GoodMorningAppState {
    let mut state = state_overlay_base(StyleKind::Soft, Locale::En, true);
    let mut preview: PreviewResponse = serde_json::from_str(PREVIEW_JSON).unwrap();
    if let Some(sections) = preview.sections.as_mut() {
        match_evening_curve(sections);
    }
    for change in &mut preview.changes {
        match_evening_curve(change.section.as_mut_slice());
    }
    preview.planned = 5;
    preview.resolved = 2;
    let slot = |index: usize, icon: &str, title: &str, status: &str| PreviewPlanItem {
        index,
        number: index + 1,
        id: format!("section-{}", index + 1),
        tag: "today".to_string(),
        title: title.to_string(),
        state: status.to_string(),
        icon: icon.to_string(),
        scene: "today".to_string(),
    };
    preview.plan = vec![
        slot(0, "evening", "Tomorrow’s weather", "ready"),
        slot(1, "done", "Today review", "ready"),
        slot(2, "schedule", "Tomorrow’s schedule", "pending"),
        slot(3, "habit", "Tasks", "pending"),
        slot(4, "letters", "News", "pending"),
    ];
    preview.job.label = Some("Preparing tomorrow’s schedule".to_string());
    preview.job.elapsed = Some(48);
    preview.job.progress = Some(40.0);
    state.navigate(AppRoute::Evening);
    state.apply_preview(preview);
    let _ = state.drain_commands();
    state
}

fn state_morning_source(source: BriefingSource) -> GoodMorningAppState {
    let mut state = state_overlay_base(StyleKind::Soft, Locale::En, false);
    state.morning.set_source(source);
    state
}

fn state_schedule(locale: Locale) -> GoodMorningAppState {
    let mut state = state_overlay_base(StyleKind::Soft, locale, false);
    let mut value: serde_json::Value = serde_json::from_str(SCHEDULE_WEEK_JSON).unwrap();
    if locale == Locale::ZhCn {
        translate(&mut value, SCHEDULE_ZH);
    }
    state.navigate(AppRoute::Schedule);
    state.apply_schedule(serde_json::from_value(value).unwrap());
    let _ = state.drain_commands();
    state
}

const SCHEDULE_ZH: &[(&str, &str)] = &[
    ("All day", "全天"),
    ("TBC", "待定"),
    ("Team Summit", "团队峰会"),
    ("HQ", "总部"),
    ("Architecture Sync", "架构同步会"),
    ("Review gm_core contract", "核对接口约定"),
    ("Room 4B", "4B 会议室"),
    ("Design Review", "设计评审"),
    ("Dentist Follow-up", "牙科复诊"),
    ("Call to confirm", "打电话确认时间"),
    ("Clinic", "诊所"),
    ("Ship gm_core contract tests", "完成接口测试"),
    ("Take vitamins", "吃维生素"),
    ("Project step", "项目步骤"),
    ("Due: Mon, Oct 12", "截止：10月12日 周一"),
    ("In the morning", "上午"),
    ("Every day", "每天"),
    (
        "Reminder trigger: you start the morning briefing before 08:00 (Europe/London)",
        "提醒条件：08:00 前开始早报（Europe/London）",
    ),
    ("October 2026", "2026年10月"),
    ("Oct 5–11", "10月5日–11日"),
    ("This week", "本周"),
    ("Oct 5", "10月5日"),
    ("Oct 6", "10月6日"),
    ("Oct 7", "10月7日"),
    ("Oct 8", "10月8日"),
    ("Oct 9", "10月9日"),
    ("Oct 10", "10月10日"),
    ("Oct 11", "10月11日"),
    ("Mon", "周一"),
    ("Tue", "周二"),
    ("Wed", "周三"),
    ("Thu", "周四"),
    ("Fri", "周五"),
    ("Sat", "周六"),
    ("Sun", "周日"),
];

const DESKTOP: (f32, f32) = (1440.0, 900.0);
const PHONE: (f32, f32) = (390.0, 844.0);
const SMALL_PHONE: (f32, f32) = (360.0, 800.0);

/// Every drawer, modal and status screen that the other suites leave out, plus the night, Pixel
/// and `zh-CN` coverage gaps.
///
/// `--shard=K/N` renders every Nth shot starting at K, so the suite can run in parallel processes.
fn render_overlays(out_dir: &Path, shard: usize, shards: usize) {
    use Locale::{En, ZhCn};
    use StyleKind::{Pixel, Soft};
    type Build = Box<dyn FnOnce() -> GoodMorningAppState>;
    let base = |style, locale, night, tweak: fn(&mut GoodMorningAppState)| -> Build {
        Box::new(move || {
            let mut s = state_overlay_base(style, locale, night);
            tweak(&mut s);
            let _ = s.drain_commands();
            s
        })
    };
    let more_desktop: fn(&mut GoodMorningAppState) = |s| s.open_desktop_more();
    let activity: fn(&mut GoodMorningAppState) = |s| {
        fill_activity(s);
        s.activity.set_collapsed(false);
    };
    let shots: Vec<(&str, (f32, f32), bool, Build)> = vec![
        // More drawers and header breakpoints
        (
            "more-desktop-840-soft-en",
            (840.0, 900.0),
            false,
            base(Soft, En, false, more_desktop),
        ),
        (
            "more-desktop-840-pixel-zh",
            (840.0, 900.0),
            false,
            base(Pixel, ZhCn, false, more_desktop),
        ),
        (
            "header-760-soft-en",
            (760.0, 900.0),
            false,
            base(Soft, En, false, |_| {}),
        ),
        (
            "header-760-pixel-en",
            (760.0, 900.0),
            false,
            base(Pixel, En, false, |_| {}),
        ),
        (
            "header-1019-soft-en",
            (1019.0, 900.0),
            false,
            base(Soft, En, false, |_| {}),
        ),
        (
            "more-phone-soft-en",
            PHONE,
            false,
            base(Soft, En, false, |s| s.open_phone_more()),
        ),
        (
            "more-phone-360-pixel-zh",
            SMALL_PHONE,
            false,
            base(Pixel, ZhCn, false, |s| {
                fill_activity(s);
                set_long_location(s);
                s.open_phone_more();
            }),
        ),
        // Location picker
        (
            "location-phone-360-pixel-en",
            SMALL_PHONE,
            false,
            Box::new(|| state_location_picker(Pixel, En)),
        ),
        (
            "location-phone-soft-zh",
            PHONE,
            false,
            Box::new(|| state_location_picker(Soft, ZhCn)),
        ),
        (
            "location-desktop-soft-en",
            DESKTOP,
            false,
            Box::new(|| state_location_picker(Soft, En)),
        ),
        // Sign-in, password and maintenance
        (
            "auth-401-desktop",
            DESKTOP,
            false,
            base(Soft, En, false, |s| {
                s.auth_required = Some(AuthPromptKind::Unauthorized)
            }),
        ),
        (
            "auth-403-phone-360",
            SMALL_PHONE,
            false,
            base(Soft, En, false, |s| {
                s.auth_required = Some(AuthPromptKind::PasswordChangeRequired);
            }),
        ),
        (
            "maintenance-503-desktop-night",
            DESKTOP,
            true,
            base(Soft, En, true, |s| {
                s.maintenance = Some(MaintenanceOverlay {
                    message: None,
                    retry_after: Some(30),
                });
            }),
        ),
        // Activity and What's new
        (
            "activity-desktop-en",
            DESKTOP,
            false,
            base(Soft, En, false, activity),
        ),
        (
            "activity-phone-en",
            PHONE,
            false,
            base(Soft, En, false, activity),
        ),
        (
            "activity-phone-360-pixel-zh",
            SMALL_PHONE,
            false,
            base(Pixel, ZhCn, false, activity),
        ),
        (
            "patch-notes-desktop-en",
            DESKTOP,
            false,
            Box::new(|| state_patch_notes(En)),
        ),
        (
            "patch-notes-phone-zh",
            PHONE,
            false,
            Box::new(|| state_patch_notes(ZhCn)),
        ),
        // Briefing states
        (
            "briefing-writing-desktop",
            DESKTOP,
            true,
            Box::new(state_waiting_writing),
        ),
        (
            "briefing-queued-phone",
            PHONE,
            false,
            Box::new(|| {
                state_morning_source(BriefingSource::WaitingRoom {
                    kind: EditionKind::Gm,
                    date: "2026-10-13".to_string(),
                    job: None,
                    queued_position: Some(2),
                    queued_depth: Some(3),
                    can_generate: false,
                })
            }),
        ),
        (
            "briefing-error-phone",
            PHONE,
            false,
            Box::new(|| {
                state_morning_source(BriefingSource::Error {
                    kind: EditionKind::Gm,
                    date: Some("2026-10-13".to_string()),
                    message: "Couldn’t reach GoodMorning. Check your connection and try again."
                        .to_string(),
                })
            }),
        ),
        (
            "briefing-empty-desktop",
            DESKTOP,
            false,
            Box::new(|| {
                let mut s = state_overlay_base(Soft, En, false);
                let mut ed = build_cute_morning_en();
                ed.missing = true;
                ed.can_regenerate = false;
                ed.can_generate = true;
                ed.document = None;
                ed.sections.clear();
                ed.greeting.clear();
                ed.opening.clear();
                ed.closing.clear();
                ed.prepared_at = None;
                ed.prepared_time = None;
                s.apply_edition(ed);
                s
            }),
        ),
        (
            "briefing-offline-phone",
            PHONE,
            false,
            base(Soft, En, false, |s| {
                let snap: OfflineSnapshotResponse = serde_json::from_str(OFFLINE_JSON).unwrap();
                s.apply_offline(snap);
            }),
        ),
        (
            "welcome-phone-zh",
            PHONE,
            false,
            base(Soft, ZhCn, false, |s| s.navigate(AppRoute::Initialize)),
        ),
        (
            "section-picker-phone",
            PHONE,
            false,
            base(Soft, En, false, |s| s.morning.section_picker_open = true),
        ),
        // Night, Pixel night and zh-CN coverage
        (
            "settings-night-desktop",
            DESKTOP,
            true,
            base(Soft, En, true, |s| s.open_settings()),
        ),
        (
            "pixel-night-desktop",
            DESKTOP,
            true,
            base(Pixel, En, true, |_| {}),
        ),
        (
            "morning-phone-soft-zh",
            PHONE,
            false,
            base(Soft, ZhCn, false, |_| {}),
        ),
        (
            "morning-phone-360-pixel-zh",
            SMALL_PHONE,
            false,
            base(Pixel, ZhCn, false, |_| {}),
        ),
        (
            "schedule-phone-zh",
            PHONE,
            false,
            Box::new(|| state_schedule(ZhCn)),
        ),
        (
            "settings-account-phone-360-pixel-zh",
            SMALL_PHONE,
            false,
            base(Pixel, ZhCn, false, |s| {
                set_long_location(s);
                s.open_settings();
                s.settings.active_tab = SettingsTab::Account;
            }),
        ),
    ];
    for (i, (name, size, is_night, build)) in shots.into_iter().enumerate() {
        if i % shards == shard {
            render_preview(out_dir, &format!("{name}.png"), size, is_night, build);
        }
    }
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

    if args.iter().any(|a| a == "--checkin") {
        render_checkin_suite(&out_dir);
        return;
    }

    if args.iter().any(|a| a == "--overlays") {
        let (shard, shards) = args
            .iter()
            .find_map(|a| a.strip_prefix("--shard="))
            .and_then(|v| v.split_once('/'))
            .and_then(|(k, n)| Some((k.parse().ok()?, n.parse().ok()?)))
            .unwrap_or((0, 1));
        render_overlays(&out_dir, shard, shards);
        return;
    }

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
