//! Top-level responsive Morning/Evening/Live/Offline Briefing view (`gm_briefing::view`).
//!
//! Authentic GoodMorning personal-secretary layout matching `assets/readme/morning-mobile.png`,
//! `assets/readme/evening.png`, `assets/readme/weather.png`, `assets/readme/tasks.png`,
//! `assets/readme/news.png`, and `assets/readme/stocks.png`:
//! - Full-bleed atmospheric `scene_backdrop` across all 12 Day & Night color schemes,
//! - Floating row of cozy `Saved` day tiles above the hero with perched `Today` pill (compact
//!   1-row 7-col strip on phones),
//! - Open-air scenic Hero directly on the sky/night backdrop: frameless 54-frame desk secretary
//!   APNG with soft lamp/sky vignette, editorial serif greeting, `SpeechBubbleCard` with upward
//!   pointer holding the `Lora` italic opening line, and `HeroSkyEmblem` (sun-behind-cloud /
//!   crescent moon + twinkling stars),
//! - Cute icon section anchor pills (`DeskIcon` in both Soft and Pixel) + subtle secondary
//!   `Regenerate` / `Sections` controls,
//! - Editorial section cards using `EditorialSectionHeader` (`(01)` index badge + warm serif
//!   title + large left icon tile) on plain theme surfaces; only the icon tile carries a section hue,
//! - Floating bottom-right `QuickChatPill` with smiling cropped `SecretaryAvatar` portrait (hidden
//!   when Offline; circular portrait on phones paired with bottom-left `Sections` FAB).

use gm_core::appearance::{EditionKind, Locale};
use gm_core::briefing::{
    BriefingBlock, BriefingJob, BriefingSection, PreviewPlanItem, SectionLayoutHint, WeekDayChip,
};
use gm_ui::assets::{self, AssetRegistry, DeskIcon, GenIcon};
use gm_ui::motion;
use gm_ui::theme::{StyleKind, Theme, rgb_hex};
use gm_ui::widgets::{
    BadgeTone, ButtonKind, CommentaryNote, DrawerSheet, EditorialSectionHeader, EmptyState,
    HeroSkyEmblem, PortraitAvatar, ProgressBar, QUICK_CHAT_FLOAT_INSET,
    QUICK_CHAT_FLOAT_MIN_W, QuickChatPill, SectionHeaderIcon, SectionRailItem, SectionScrollRail,
    SpeechBubbleCard, SpeechTailSide, SurfaceCard, TactileButton, ThemedScrollPane, ToastBanner,
    attach_flat_notched_frame, attach_notched_frame, disclosure_chevron, scene_backdrop,
    scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{
    Color, Cursor, Cx, El, IntersectionEntry, IntersectionSpec, ScrollPos, ScrollSpec, Shape,
    SurfaceFit, canvas_with, col, el, row, spacer, text,
};

use crate::blocks::{render_section_blocks_inner, section_commentary_note};
use crate::checkin::{
    render_checkin_launcher, render_checkin_modal, render_job_form_card, render_permission_card,
};
use crate::state::{
    BriefingAction, BriefingSource, BriefingViewState, section_scope_key, tr, tr_args, tr_or,
};
use crate::weather_chart::WEATHER_GRID_BREAKPOINT;

/// Breakpoint (logical points) separating 2-column desktop bento bands from 1-column mobile layout.
pub const DESKTOP_BREAKPOINT: f32 = 840.0;

/// Localizes section `open_count_label` (e.g. `"1 open"` -> `"1 项待办"` in `zh-CN`).
fn localize_open_count(locale: Locale, open_count: usize, raw_label: &str) -> String {
    if raw_label.trim().is_empty() {
        return String::new();
    }
    if locale == Locale::En {
        return raw_label.to_string();
    }
    if open_count > 0 {
        format!("{open_count} 项待办")
    } else {
        tr(locale, raw_label)
    }
}

/// Splits a week-day chip label like `"Sun, Oct 4"` or `"10月4日 周日"` into compact `(top, bottom)`
/// lines for the 1-row 7-column phone week strip.
fn compact_day_parts(chip: &WeekDayChip) -> (String, String) {
    let day_num = chip
        .date
        .rsplit('-')
        .next()
        .map(|d| d.trim_start_matches('0').to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| chip.label.clone());
    // English: "Sun, Oct 4" -> ("Sun", "4")
    if let Some((weekday, _)) = chip.label.split_once(',') {
        return (weekday.trim().to_string(), day_num);
    }
    // Chinese: "10月4日 周日" -> ("周日", "4")
    if let Some((_, weekday)) = chip.label.rsplit_once(' ') {
        return (weekday.trim().to_string(), day_num);
    }
    (chip.label.clone(), day_num)
}

/// Maps a briefing section to its GoodMorning `(DeskIcon, tint)` tuple — identical in Soft and
/// Pixel modes (matching `assets/web/briefing.css` + `assets/web/pixel.css`).
fn section_icon_spec(section: &BriefingSection, theme: &Theme) -> (DeskIcon, Color) {
    let tints = theme.section_tints;
    match section.section_type.as_str() {
        "weather" => (DeskIcon::Morning, tints.weather),
        "news" => (DeskIcon::Letters, tints.news),
        "schedule" => (DeskIcon::Schedule, tints.schedule),
        "tasks" | "nice-to-do" => (DeskIcon::Done, tints.tasks),
        "stocks" => (DeskIcon::Stocks, tints.stocks),
        "celebration" => (DeskIcon::Gift, tints.coral),
        "letter" | "letters" => (DeskIcon::Letters, tints.other),
        "episodes" | "anime" => (DeskIcon::Tv, tints.episodes),
        "deals" | "games" => (DeskIcon::Tag, tints.deals),
        "attention" | "decisions" | "reminders" => (DeskIcon::Idea, tints.attention),
        "today" => (
            if theme.is_night {
                DeskIcon::Evening
            } else {
                DeskIcon::Morning
            },
            tints.today,
        ),
        _ => match section.icon.as_str() {
            "gift" => (DeskIcon::Gift, tints.coral),
            "morning" => (DeskIcon::Morning, tints.weather),
            "evening" => (DeskIcon::Evening, tints.other),
            "schedule" => (DeskIcon::Schedule, tints.schedule),
            "habit" | "done" => (DeskIcon::Done, tints.tasks),
            "notifications" | "idea" => (DeskIcon::Idea, tints.attention),
            "letters" => (DeskIcon::Letters, tints.other),
            "stocks" => (DeskIcon::Stocks, tints.stocks),
            "tv" => (DeskIcon::Tv, tints.episodes),
            "tag" => (DeskIcon::Tag, tints.deals),
            _ => (DeskIcon::Secretary, tints.other),
        },
    }
}

/// Item states across a section's task-like blocks.
#[derive(Default)]
struct TaskTally {
    done: usize,
    partial: usize,
    blocked: usize,
    open: usize,
}

impl TaskTally {
    fn of(section: &BriefingSection) -> Self {
        let mut tally = Self::default();
        let mut add = |status: &str, done: bool| match status {
            _ if done => tally.done += 1,
            "done" => tally.done += 1,
            "partial" => tally.partial += 1,
            "blocked" => tally.blocked += 1,
            _ => tally.open += 1,
        };
        for block in &section.blocks {
            match block {
                BriefingBlock::Actions(b) => b
                    .days
                    .iter()
                    .flat_map(|d| &d.projects)
                    .flat_map(|p| &p.items)
                    .for_each(|i| add(&i.status, i.done)),
                BriefingBlock::Tasks(b) => b.items.iter().for_each(|i| add(&i.status, i.done)),
                BriefingBlock::Flexible(b) => b
                    .days
                    .iter()
                    .flat_map(|d| &d.items)
                    .for_each(|i| add(&i.status, i.done)),
                _ => {}
            }
        }
        tally
    }

    fn total(&self) -> usize {
        self.done + self.partial + self.blocked + self.open
    }

    /// `"2 done · 1 partial"`, leaving out empty states.
    fn label(&self, locale: Locale) -> String {
        [
            (self.done, "done", "项完成"),
            (self.partial, "partial", "项部分完成"),
            (self.blocked, "blocked", "项受阻"),
            (self.open, "open", "项未完成"),
        ]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, en, zh)| format!("{n} {}", if locale == Locale::En { en } else { zh }))
        .collect::<Vec<_>>()
        .join(" · ")
    }

    /// Slim strip under the recap header: done, then partial, then what is left. The status pill
    /// says the same in words.
    fn progress_strip(&self, theme: &Theme) -> El {
        let soft = !theme.is_pixel();
        let r = if soft { 999.0 } else { 0.0 };
        let left = self.blocked + self.open;
        let mut strip = row()
            .key("recap-progress")
            .a11y_hidden()
            .w_full()
            .h(6.0)
            .gap(3.0);
        for (n, fill) in [
            (self.done, theme.accent),
            (self.partial, theme.surface.mix(theme.accent, 0.45)),
            (left, theme.tint_fill(theme.accent)),
        ] {
            if n > 0 {
                strip = strip.child(el().w(0.0).grow(n as f32).h(6.0).radius(r).fill(fill));
            }
        }
        strip
    }
}

/// Maps a briefing generation stage (`job.scene`, `job.section`, or first pending plan item) to
/// its `gen-*.png` progress illustration (`GenIcon`), matching `assets/web/browser.js`'s
/// `GEN_SCENES`. Used strictly inside the Waiting Room / generation progress card.
fn waiting_room_gen_icon(
    kind: EditionKind,
    job: Option<&BriefingJob>,
    plan: &[PreviewPlanItem],
) -> GenIcon {
    let map_scene = |raw: &str| -> Option<GenIcon> {
        match raw {
            "weather" => Some(GenIcon::Weather),
            "schedule" | "tomorrow" => Some(GenIcon::Schedule),
            "tasks" | "must-do" | "nice-to-do" | "still-open" => Some(GenIcon::Tasks),
            "news" => Some(GenIcon::News),
            "attention" | "reminders" | "notes" | "decisions" => Some(GenIcon::Attention),
            "today" | "celebration" => Some(GenIcon::Today),
            "anime" | "episodes" => Some(GenIcon::Anime),
            "games" | "deals" => Some(GenIcon::Games),
            "stocks" => Some(GenIcon::Stocks),
            "letter" | "letters" => Some(GenIcon::Letter),
            _ => None,
        }
    };

    if let Some(scene) = job.and_then(|j| j.scene.as_deref())
        && let Some(icon) = map_scene(scene)
    {
        return icon;
    }
    if let Some(sec) = job.and_then(|j| j.section.as_deref())
        && let Some(icon) = map_scene(sec)
    {
        return icon;
    }
    if let Some(pending) = plan
        .iter()
        .find(|item| !matches!(item.state.as_str(), "ready" | "skipped"))
        && let Some(icon) = map_scene(&pending.scene).or_else(|| map_scene(&pending.tag))
    {
        return icon;
    }

    if kind.is_night() {
        GenIcon::DeskEvening
    } else {
        GenIcon::DeskMorning
    }
}

/// Returns true when a single weather section forecasts notable rain (`>= 60%` or wet label).
fn section_is_rainy(section: &BriefingSection) -> bool {
    let is_wet_label = |v: &str| {
        let lc = v.to_ascii_lowercase();
        if lc.contains("no rain") || lc.contains("dry") || v.contains("无雨") || v.contains("不雨")
        {
            return false;
        }
        lc.contains("shower")
            || lc.contains("rain")
            || v.contains("阵雨")
            || v.contains("小雨")
            || v.contains("中雨")
            || v.contains("大雨")
            || v.contains("暴雨")
            || v.contains("雷雨")
    };
    section.blocks.iter().any(|b| match b {
        BriefingBlock::Weather(wb) => {
            wb.hourly
                .as_ref()
                .is_some_and(|h| h.points.iter().any(|p| p.precip_prob_pct >= 60.0))
                || wb.cards.iter().any(|c| {
                    c.kind == "precipitation"
                        && c.value.as_deref().is_some_and(is_wet_label)
                })
        }
        BriefingBlock::Outlook(ob) => {
            ob.hourly
                .as_ref()
                .is_some_and(|h| h.points.iter().any(|p| p.precip_prob_pct >= 60.0))
                || ob
                    .rain_summary
                    .as_ref()
                    .is_some_and(|r| is_wet_label(&r.value))
        }
        _ => false,
    })
}

fn rainy_weather_icon(theme: &Theme, size: f32, show_face: bool) -> El {
    let (_, precip_accent) = theme
        .weather_tiles
        .pair(gm_ui::theme::WeatherTileKind::Precipitation);
    let outline = if theme.is_night {
        precip_accent
    } else {
        precip_accent.mix(rgb_hex(0x4E86C6), 0.55)
    };
    let cloud_light = if theme.is_night {
        rgb_hex(0xDCEBFF)
    } else {
        rgb_hex(0xF6FAFF)
    };
    let cloud_shade = if theme.is_night {
        rgb_hex(0xBFD8F7)
    } else {
        rgb_hex(0xD8ECFF)
    };
    let drop_col = if theme.is_night {
        rgb_hex(0x7AB8FF)
    } else {
        rgb_hex(0x4E90DC)
    };
    let face_ink = rgb_hex(0x3B4A62);
    let cheek = rgb_hex(0xF29CAE);
    let is_pixel = theme.is_pixel();
    canvas_with(move |_, _| {
        let mut s = Shape::with_capacity(20).view_box(24.0, 24.0);
        let drop_r = if is_pixel { 0.0 } else { 1.1 };
        // Three bright raindrops tucked cleanly beneath the enlarged cloud.
        for [dx, dy] in [[7.0, 17.3], [12.0, 18.8], [17.0, 17.3]] {
            s = s.rounded_rect([dx - 1.0, dy, 2.0, 3.6], drop_r, drop_col);
        }
        // Full, plump blue-white cloud spanning nearly edge-to-edge (~1.2..22.8) to match the sun.
        let r_big = if is_pixel { 0.0 } else { 5.4 };
        let r_mid = if is_pixel { 0.0 } else { 4.2 };
        let r_base = if is_pixel { 0.0 } else { 4.0 };
        s = s
            // Outer sky-blue silhouette
            .rounded_rect([1.2, 7.6, 21.6, 9.2], r_base, outline)
            .rounded_rect([3.0, 4.6, 9.0, 9.0], r_mid, outline)
            .rounded_rect([7.4, 1.8, 11.4, 11.2], r_big, outline)
            .rounded_rect([14.4, 5.6, 8.2, 8.2], r_mid, outline)
            // Soft blue lower belly shade
            .rounded_rect([2.5, 8.7, 19.0, 6.8], r_base * 0.75, cloud_shade)
            // Bright cloud-white upper puffs
            .rounded_rect([2.6, 8.5, 18.8, 5.4], r_base * 0.7, cloud_light)
            .rounded_rect([4.1, 5.8, 7.0, 7.0], r_mid * 0.85, cloud_light)
            .rounded_rect([8.6, 3.1, 9.0, 8.8], r_big * 0.85, cloud_light)
            .rounded_rect([15.3, 6.7, 6.2, 6.2], r_mid * 0.8, cloud_light);
        if show_face {
            let eye_r = if is_pixel { 0.0 } else { 0.9 };
            let cheek_r = if is_pixel { 0.0 } else { 0.8 };
            s = s
                .rounded_rect([8.2, 9.6, 1.8, 1.8], eye_r, face_ink)
                .rounded_rect([14.0, 9.6, 1.8, 1.8], eye_r, face_ink)
                .rounded_rect([6.7, 11.2, 1.7, 1.2], cheek_r, cheek.alpha(0.75))
                .rounded_rect([15.6, 11.2, 1.7, 1.2], cheek_r, cheek.alpha(0.75))
                .stroke_svg(
                    "M10.3 11.7 Q12.0 13.1 13.7 11.7",
                    1.05,
                    rune::LineCap::Round,
                    face_ink,
                );
        }
        s
    })
    .a11y_hidden()
    .size(size, size)
}

/// Resolves the [`SectionHeaderIcon`] for a section identically in Soft and Pixel modes.
fn resolve_section_header_icon<'a>(
    section: &BriefingSection,
    assets: Option<&'a AssetRegistry>,
    theme: &Theme,
    compact: bool,
) -> (Option<SectionHeaderIcon<'a>>, Color, Option<Color>, Option<Color>) {
    let (desk, tint) = section_icon_spec(section, theme);
    if section.section_type == "weather" && section_is_rainy(section) {
        let (_, precip_accent) = theme
            .weather_tiles
            .pair(gm_ui::theme::WeatherTileKind::Precipitation);
        let fill = if theme.is_night {
            rgb_hex(0x213148)
        } else {
            rgb_hex(0xE6F1FB)
        };
        let border = if theme.is_night {
            precip_accent.alpha(0.35)
        } else {
            rgb_hex(0xBDD9F4)
        };
        return (
            Some(SectionHeaderIcon::Custom(rainy_weather_icon(
                theme,
                if compact { 26.0 } else { 34.0 },
                true,
            ))),
            precip_accent,
            Some(fill),
            Some(border),
        );
    }
    if section.section_type == "news" {
        let ink = theme.tint_ink(tint);
        let is_pixel = theme.is_pixel();
        let art = canvas_with(move |_, _| {
            let rect_path = if is_pixel {
                "M3 4 H18 V20 H3 Z"
            } else {
                "M5.5 4 H15.5 A2.5 2.5 0 0 1 18 6.5 V17.5 A2.5 2.5 0 0 1 15.5 20 H5.5 A2.5 2.5 0 0 1 3 17.5 V6.5 A2.5 2.5 0 0 1 5.5 4 Z"
            };
            Shape::with_capacity(8)
                .view_box(24.0, 24.0)
                .stroke_svg(rect_path, 1.8, rune::LineCap::Round, ink)
                .stroke_svg(
                    "M18 8 H20.5 V18 A2 2 0 0 1 18.5 20 H16",
                    1.8,
                    rune::LineCap::Round,
                    ink,
                )
                .rect([6.5, 7.5, 8.0, 3.0], ink)
                .segment([6.5, 13.5], [14.5, 13.5], 1.6, rune::LineCap::Round, ink)
                .segment([6.5, 16.5], [12.0, 16.5], 1.6, rune::LineCap::Round, ink)
        })
        .a11y_hidden()
        .size(22.0, 22.0);
        return (Some(SectionHeaderIcon::Custom(art)), tint, None, None);
    }
    let icon = assets.map(|reg| SectionHeaderIcon::Desk(reg.desk_icon(desk)));
    (icon, tint, None, None)
}

/// Renders the `16pt` section icon on a small accent-washed dot for the hero anchor pills, which
/// keeps the artwork readable on the selected pill too.
fn render_anchor_pill_icon(
    section: &BriefingSection,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
) -> El {
    let (desk, tint) = section_icon_spec(section, theme);
    let dot = el().a11y_hidden().size(24.0, 24.0).center();
    let (fill, line) = (theme.accent_wash, theme.line);
    let framed = if theme.is_pixel() {
        attach_flat_notched_frame(dot, fill, line, theme.pixel_unit)
    } else {
        dot.fill(fill).border(1.0, line).radius(999.0)
    };
    if section.section_type == "weather" && section_is_rainy(section) {
        return framed.child(rainy_weather_icon(theme, 16.0, false));
    }
    if section.section_type == "news" {
        let ink = theme.tint_ink(tint);
        let is_pixel = theme.is_pixel();
        let art = canvas_with(move |_, _| {
            let rect_path = if is_pixel {
                "M3.5 4.5 H17.5 V19.5 H3.5 Z"
            } else {
                "M5.2 4.5 H15.8 A1.7 1.7 0 0 1 17.5 6.2 V17.8 A1.7 1.7 0 0 1 15.8 19.5 H5.2 A1.7 1.7 0 0 1 3.5 17.8 V6.2 A1.7 1.7 0 0 1 5.2 4.5 Z"
            };
            Shape::with_capacity(5)
                .view_box(24.0, 24.0)
                .stroke_svg(rect_path, 1.35, rune::LineCap::Round, ink)
                .segment([7.0, 9.0], [14.0, 9.0], 1.35, rune::LineCap::Round, ink)
                .segment([7.0, 13.0], [14.0, 13.0], 1.25, rune::LineCap::Round, ink)
                .segment([7.0, 16.5], [11.5, 16.5], 1.25, rune::LineCap::Round, ink)
        })
        .a11y_hidden()
        .size(15.0, 15.0);
        return framed.child(art);
    }
    let Some(reg) = assets else {
        return el()
            .a11y_hidden()
            .size(8.0, 8.0)
            .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
            .fill(theme.accent);
    };
    framed.child(assets::desk_icon_el(reg, desk, 16.0))
}

/// Localizes standard briefing section headings and anchor chip labels to the active `Locale`
/// (`en` vs `zh-CN`), keeping short chips (`"Weather"` / `"天气"`, `"News"` / `"新闻"`) while
/// preserving `"Tomorrow's weather"` / `"明日天气"` on evening forecast card headings and
/// `"Reminders"` / `"提醒"` for reminder sections.
fn localize_section_title(
    section: &BriefingSection,
    edition_kind: EditionKind,
    locale: Locale,
    for_chip: bool,
) -> String {
    let raw_full = section.title.trim();
    let raw_base = if !section.title_base.trim().is_empty() {
        section.title_base.trim()
    } else {
        raw_full
            .split_once(" — ")
            .or_else(|| raw_full.split_once("—"))
            .map_or(raw_full, |(head, _)| head.trim())
    };
    let raw_base_lc = raw_base.to_ascii_lowercase();

    let standard_base: Option<&str> = match section.section_type.as_str() {
        "weather" => Some(if !for_chip && edition_kind.is_night() {
            match locale {
                Locale::En => "Tomorrow's weather",
                Locale::ZhCn => "明日天气",
            }
        } else {
            match locale {
                Locale::En => "Weather",
                Locale::ZhCn => "天气",
            }
        }),
        "news" => Some(match locale {
            Locale::En => "News",
            Locale::ZhCn => "新闻",
        }),
        "schedule" => Some(match locale {
            Locale::En => "Schedule",
            Locale::ZhCn => "日程",
        }),
        "tasks" => Some(match locale {
            Locale::En => "Tasks",
            Locale::ZhCn => "任务",
        }),
        "nice-to-do" => Some(match locale {
            Locale::En => "Nice to do",
            Locale::ZhCn => "有空再做",
        }),
        "stocks" => Some(match locale {
            Locale::En => "Stocks",
            Locale::ZhCn => "行情",
        }),
        "celebration" => Some(match locale {
            Locale::En => "Celebrations",
            Locale::ZhCn => "纪念日",
        }),
        "letter" | "letters" => Some(match locale {
            Locale::En => "Weekly letter",
            Locale::ZhCn => "每周来信",
        }),
        "episodes" | "anime" => Some(match locale {
            Locale::En => "Anime",
            Locale::ZhCn => "追番",
        }),
        "deals" | "games" => Some(match locale {
            Locale::En => "Game deals",
            Locale::ZhCn => "游戏折扣",
        }),
        "attention" => {
            if raw_base_lc == "reminders" || raw_base == "提醒" {
                Some(match locale {
                    Locale::En => "Reminders",
                    Locale::ZhCn => "提醒",
                })
            } else {
                Some(match locale {
                    Locale::En => "Attention",
                    Locale::ZhCn => "留意",
                })
            }
        }
        "decisions" => Some(match locale {
            Locale::En => "Decisions",
            Locale::ZhCn => "待定事项",
        }),
        "reminders" => Some(match locale {
            Locale::En => "Reminders",
            Locale::ZhCn => "提醒",
        }),
        "today" => Some(if edition_kind.is_night() {
            if for_chip {
                match locale {
                    Locale::En => "Recap",
                    Locale::ZhCn => "回顾",
                }
            } else {
                match locale {
                    Locale::En => "Today's recap",
                    Locale::ZhCn => "今日回顾",
                }
            }
        } else {
            match locale {
                Locale::En => "Today",
                Locale::ZhCn => "今日",
            }
        }),
        _ => None,
    };

    let base_localized = standard_base
        .map(str::to_string)
        .unwrap_or_else(|| tr(locale, raw_base));

    let _ = for_chip;
    base_localized
}

/// Binds clock times and standalone dashes to the word before them and a short last word to its
/// neighbor, so a wrapped headline never leaves `15:00`, `—`, or one stray word starting or ending
/// a line alone.
fn bind_headline_tail(raw: &str) -> String {
    let words: Vec<&str> = raw.split(' ').collect();
    let last = words.len() - 1;
    // A lone "A" or "I" stays with the word it introduces.
    let is_single = |w: &str| w.len() == 1 && w.starts_with(|c: char| c.is_ascii_alphabetic());
    let mut out = String::with_capacity(raw.len() + 8);
    for (i, word) in words.iter().enumerate() {
        if i > 0 {
            let is_time = word.contains(':') && word.starts_with(|c: char| c.is_ascii_digit());
            let is_dash = matches!(*word, "—" | "–" | "-");
            let pair_len = words[i - 1].chars().count() + 1 + word.chars().count();
            let short_tail = i == last && last >= 3 && word.chars().count() <= 8 && pair_len <= 14;
            out.push(
                if is_time || is_dash || short_tail || is_single(words[i - 1]) {
                    '\u{a0}'
                } else {
                    ' '
                },
            );
        }
        // Keep intra-word hyphens (e.g. `ST-Morph`, `project-update`) together when wrapping.
        let chars: Vec<char> = word.chars().collect();
        for (ci, &ch) in chars.iter().enumerate() {
            if ch == '-'
                && ci > 0
                && ci + 1 < chars.len()
                && chars[ci - 1].is_alphanumeric()
                && chars[ci + 1].is_alphanumeric()
            {
                out.push('\u{2011}');
            } else {
                out.push(ch);
            }
        }
    }
    out
}

const PHONE_EMBLEM_W: f32 = 62.0;
const PHONE_EMBLEM_SMALL_W: f32 = 54.0;
const PHONE_EMBLEM_H: f32 = 58.0;
const PHONE_EMBLEM_SMALL_H: f32 = 52.0;
const PHONE_HERO_GAP: f32 = 10.0;
const PHONE_HERO_SMALL_GAP: f32 = 8.0;

fn has_cjk(raw: &str) -> bool {
    raw.chars()
        .any(|c| matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}'))
}

/// Formats a phone hero headline and chooses its font size so every visual line stays strictly
/// inside `width` (clearing the adjacent sky emblem), breaking CJK headlines cleanly at spaces
/// (e.g. `"14:00\n组会进展汇报"`) and avoiding 1–2 char CJK orphans.
fn format_phone_headline(
    raw: &str,
    ideal: f32,
    width: f32,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
) -> (String, f32) {
    let bound = bind_headline_tail(raw);
    let backing = if theme.needs_scenic_text_backing() {
        2.0 * (8.0 + theme.pixel_unit)
    } else {
        0.0
    };
    let avail_w = (width - backing).max(80.0);
    let pixel_en_locked = theme.is_pixel() && ui_locale == gm_ui::theme::Locale::En;
    let measure_lines = |s: &str, size: f32| -> (usize, bool, usize) {
        let style = theme.font_display(ui_locale, size);
        let lines = rune::text::measure_line_metrics(s, style, Some(avail_w));
        let fits = lines.iter().all(|m| {
            s.get(m.range.clone())
                .is_none_or(|slice| rune::text::measure(slice, &[], style, None).0 <= avail_w + 0.5)
        });
        let last_chars = lines
            .last()
            .and_then(|m| s.get(m.range.clone()))
            .map(|sl| sl.trim().chars().count())
            .unwrap_or(0);
        (lines.len(), fits, last_chars)
    };

    if has_cjk(raw) {
        let (ideal_lines, ideal_fits, _) = measure_lines(&bound, ideal);
        if ideal_lines <= 1 && ideal_fits {
            return (bound, ideal);
        }
        // Prefer breaking at an existing space (especially time/prefix before CJK).
        let trimmed = raw.trim();
        let mut best_split: Option<(bool, isize, String)> = None;
        for (byte_idx, ch) in trimmed.char_indices() {
            if ch != ' ' {
                continue;
            }
            let left = trimmed[..byte_idx].trim();
            let right = trimmed[byte_idx + 1..].trim();
            if left.chars().count() < 2 || right.chars().count() < 2 {
                continue;
            }
            let time_before_cjk = left.chars().next_back().is_some_and(|c| c.is_ascii_digit())
                && right.chars().next().is_some_and(|c| has_cjk(&c.to_string()));
            let diff = (left.chars().count() as isize - right.chars().count() as isize).abs();
            let candidate = format!("{left}\n{right}");
            let replace = match &best_split {
                None => true,
                Some((prev_time, prev_diff, _)) => {
                    (time_before_cjk && !prev_time)
                        || (time_before_cjk == *prev_time && diff < *prev_diff)
                }
            };
            if replace {
                best_split = Some((time_before_cjk, diff, candidate));
            }
        }
        if let Some((_, _, candidate)) = best_split {
            let start = ideal.floor() as i32;
            for s in (18..=start).rev() {
                let sz = s as f32;
                let (cnt, fits, last_chars) = measure_lines(&candidate, sz);
                if cnt <= 2 && fits && last_chars >= 2 {
                    return (candidate, sz);
                }
            }
            // If the forced space-split still overflows into 3+ lines or strands a 1-char orphan,
            // fall through to the un-split / balanced CJK split search below.
        }
        if !pixel_en_locked && trimmed.chars().count() >= 5 {
            let start = ideal.floor() as i32;
            let mut best_fit: Option<f32> = None;
            for s in (18..=start).rev() {
                let sz = s as f32;
                let (cnt, fits, last_chars) = measure_lines(&bound, sz);
                if fits && best_fit.is_none() {
                    best_fit = Some(sz);
                }
                if cnt <= 2 && fits && (cnt == 1 || last_chars >= 3) {
                    return (bound, sz);
                }
            }
            let fallback_sz = best_fit.unwrap_or(18.0);
            let (base_cnt, _, base_last) = measure_lines(&bound, fallback_sz);
            if base_cnt >= 2 && base_last < 2 {
                let chars: Vec<char> = trimmed.chars().collect();
                let n_chars = chars.len();
                let mid = n_chars / 2;
                let mut best_balanced: Option<(usize, usize, String)> = None;
                for split_at in 2..n_chars.saturating_sub(1) {
                    let prev_ch = chars[split_at - 1];
                    let next_ch = chars[split_at];
                    let is_ascii_tok = |c: char| c.is_ascii_alphanumeric() || c == ':';
                    if is_ascii_tok(prev_ch) && is_ascii_tok(next_ch) {
                        continue;
                    }
                    let left: String = chars[..split_at].iter().collect();
                    let right: String = chars[split_at..].iter().collect();
                    let left = left.trim();
                    let right = right.trim();
                    if left.chars().count() < 2 || right.chars().count() < 2 {
                        continue;
                    }
                    let candidate = format!("{left}\n{right}");
                    let (cnt, fits, last_chars) = measure_lines(&candidate, fallback_sz);
                    if fits && last_chars >= 2 {
                        let dist = split_at.abs_diff(mid);
                        let better = match &best_balanced {
                            None => true,
                            Some((prev_cnt, prev_dist, _)) => {
                                cnt < *prev_cnt || (cnt == *prev_cnt && dist < *prev_dist)
                            }
                        };
                        if better {
                            best_balanced = Some((cnt, dist, candidate));
                        }
                    }
                }
                if let Some((_, _, candidate)) = best_balanced {
                    return (candidate, fallback_sz);
                }
            }
            return (bound, fallback_sz);
        }
    }

    let size = phone_headline_size(&bound, ideal, width, theme, ui_locale);
    (bound, size)
}

/// Shrinks a phone headline so every visual line stays strictly inside `width` (clearing the
/// adjacent sky emblem), preferring `<= 2` lines when possible.
fn phone_headline_size(
    headline: &str,
    ideal: f32,
    width: f32,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
) -> f32 {
    // Pixel English only comes in 20pt and 30pt, and 20pt would read smaller than a card title.
    if theme.is_pixel() && ui_locale == gm_ui::theme::Locale::En {
        return ideal;
    }
    let backing = if theme.needs_scenic_text_backing() {
        2.0 * (8.0 + theme.pixel_unit)
    } else {
        0.0
    };
    let avail_w = (width - backing).max(80.0);
    let check = |size: f32| -> (usize, bool) {
        let style = theme.font_display(ui_locale, size);
        let lines = rune::text::measure_line_metrics(headline, style, Some(avail_w));
        let fits = lines.iter().all(|m| {
            headline
                .get(m.range.clone())
                .is_none_or(|slice| rune::text::measure(slice, &[], style, None).0 <= avail_w + 0.5)
        });
        (lines.len(), fits)
    };
    let (ideal_lines, ideal_fits) = check(ideal);
    if ideal_lines <= 2 && ideal_fits {
        return ideal;
    }
    // First prefer a step-down that fits cleanly in <= 2 lines without overflowing horizontally.
    let mut best_fitting: Option<f32> = ideal_fits.then_some(ideal);
    let start = ideal.floor() as i32 - 1;
    for s in (18..=start).rev() {
        let size = s as f32;
        let (line_count, fits) = check(size);
        if fits && best_fitting.is_none() {
            best_fitting = Some(size);
        }
        if line_count <= 2 && fits {
            return size;
        }
    }
    best_fitting.unwrap_or(18.0)
}

/// Renders the complete Morning, Evening, Live Preview, Waiting Room, or Offline Briefing view.
pub fn briefing_view<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    cx: &mut Cx<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    briefing_view_with_chrome(
        state,
        assets,
        !state.hide_floating_controls,
        cx,
        lens,
        on_action,
    )
}

/// Renders the complete Briefing view with explicit control over whether floating bottom controls
/// (`Sections` / `Ask {name}`) are visible (hidden automatically while overlays or Quick Chat open).
pub fn briefing_view_with_chrome<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    show_floating_controls: bool,
    cx: &mut Cx<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let (vw, vh) = cx.window_size();
    let is_desktop = vw >= DESKTOP_BREAKPOINT;
    let two_col = is_desktop && vw >= 1000.0;
    let floats_chat = vw >= QUICK_CHAT_FLOAT_MIN_W;
    let wide_weather = vw >= WEATHER_GRID_BREAKPOINT;
    let reduced_motion = state
        .reduced_motion_override
        .unwrap_or_else(|| cx.is_reduced_motion());
    let theme = state
        .resolved_theme()
        .with_cpu_painter(gm_ui::theme::is_wasm_cpu_painter(cx));
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let sections = state.sections();
    let bento_gap = if is_desktop { 20.0 } else { 14.0 };
    let bento_plan = plan_bento_sections(sections, two_col, state.is_night());
    let ordered_sections = bento_plan.ordered();
    let show_section_picker = ordered_sections.len() >= 2;
    let show_rail = is_desktop && ordered_sections.len() >= 2;
    let is_offline = state.is_offline();
    let picker_open = !is_desktop && state.section_picker_open && show_section_picker;
    // Inside `gm_app` the app draws the check-in pop-up itself, above its header.
    let checkin_open = state.render_backdrop && !picker_open && state.is_checkin_modal_visible();
    let show_floating_controls = show_floating_controls && !checkin_open;

    // Build rail items whenever `>= 2` sections exist. On desktop (`show_rail == true`),
    // `SectionScrollRail::build` calls `sync_items` once; on phone we sync here so top anchor
    // pills, mobile section drawer, and `section_rail.jump_to` track active sections live.
    let rail_items = if ordered_sections.len() >= 2 {
        let items = build_section_rail_items(
            &ordered_sections,
            state,
            state.edition_kind(),
            locale,
            &theme,
        );
        if !show_rail {
            state
                .section_rail
                .sync_items("briefing-scroll", "briefing-doc", &items);
        }
        state
            .section_rail
            .set_notify_active_rebuild(!is_desktop && show_section_picker);
        items
    } else {
        Vec::new()
    };

    // When embedded inside `gm_app` (`render_backdrop == false`), `GoodMorningAppState::sync_desk_animation`
    // is the single source of truth so opening Quick Chat over a scrolled-off briefing cannot desync playback.
    if state.render_backdrop
        && (reduced_motion || !state.is_desk_hero_visible())
        && let Some(reg) = assets
    {
        reg.desk_anim.pause();
    }

    cx.foreground(theme.ink);
    cx.focus_ring(2.0, 2.0, theme.focus_ring);
    cx.press_on_return();

    // Reserve 48pt side padding whenever the right-edge SectionScrollRail shows (44pt + 4pt inset).
    let page_pad = if show_rail || vw >= 1200.0 {
        48.0
    } else if is_desktop {
        32.0
    } else {
        16.0
    };
    let doc_inner_w = (vw.min(1360.0) - page_pad * 2.0).max(240.0);

    let mut doc = col()
        .key("briefing-doc")
        .w_full()
        .max_w(1360.0)
        .min_w(0.0)
        .px(page_pad)
        .pt(if is_desktop { 16.0 } else { 6.0 })
        .pb(if is_desktop { 24.0 } else { 20.0 })
        .gap(if is_desktop { 10.0 } else { 8.0 });

    // 1. Offline Snapshot Read-Only Banner (zero mutating controls anywhere when offline!)
    if let BriefingSource::Offline(snap) = &state.source {
        doc = doc.child(render_offline_banner(snap, &theme, locale, ui_locale));
    }

    // 2. Pending action / toast feedback strip
    if let Some(pending) = &state.pending_action {
        doc = doc.child(
            ToastBanner::new("briefing-pending-toast", pending, &theme, ui_locale)
                .tone(BadgeTone::Accent)
                .reduced_motion(reduced_motion)
                .build(None::<fn(&mut S)>, None::<fn(&mut S)>),
        );
    } else if let Some((msg, tone)) = &state.toast {
        let l_dismiss = lens.clone();
        doc = doc.child(
            ToastBanner::new("briefing-feedback-toast", msg, &theme, ui_locale)
                .tone(*tone)
                .reduced_motion(reduced_motion)
                .build(
                    None::<fn(&mut S)>,
                    Some(move |s: &mut S| l_dismiss(s).toast = None),
                ),
        );
    }

    // 3. Floating `Saved` Day Tiles Strip ABOVE the Hero (online only)
    let week_days = state.week_days();
    if !week_days.is_empty() && !is_offline {
        doc = doc.child(render_floating_day_tiles(
            week_days,
            state.edition_kind(),
            is_desktop,
            vw >= 1000.0,
            &theme,
            locale,
            ui_locale,
            reduced_motion,
            on_action.clone(),
        ));
    }

    // 4. Open-Air Scenic Hero + Cute Icon Section Anchor Pills (NO white box trapping the hero!)
    let waiting_room_shown = matches!(
        &state.source,
        BriefingSource::WaitingRoom { .. } | BriefingSource::LivePreview(_)
    ) || matches!(&state.source, BriefingSource::Edition(ed) if ed.missing && sections.is_empty());

    // On wasm32, only render the browser-native `<img>` APNG layer when NO overlay/drawer/modal
    // is covering the canvas and reduced-motion is off (since DOM `<img>` sits above `<canvas>`).
    let allow_web_apng = show_floating_controls && !picker_open && !reduced_motion && !is_offline;

    doc = doc.child(render_open_air_hero(
        state,
        &ordered_sections,
        assets,
        &theme,
        is_desktop,
        vw,
        waiting_room_shown,
        reduced_motion,
        allow_web_apng,
        lens.clone(),
        on_action.clone(),
    ));

    // 5. Waiting Room / Live Preview Status Strip / Error Banner
    match &state.source {
        BriefingSource::Error {
            kind,
            date,
            message,
        } => {
            doc = doc.child(render_error_state(
                message,
                *kind,
                date.clone(),
                secretary_portrait(state, assets, &theme, 64.0),
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        BriefingSource::WaitingRoom {
            kind,
            job,
            queued_position,
            queued_depth,
            can_generate,
            ..
        } => {
            doc = doc.child(render_waiting_room(
                *kind,
                job.as_deref(),
                *queued_position,
                *queued_depth,
                *can_generate,
                &[],
                0,
                0,
                assets,
                secretary_portrait(state, assets, &theme, 76.0),
                state.secretary_name.as_deref(),
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        BriefingSource::LivePreview(prev) => {
            doc = doc.child(render_waiting_room(
                prev.kind,
                Some(&prev.job),
                None,
                None,
                false,
                &prev.plan,
                prev.resolved,
                prev.planned,
                assets,
                secretary_portrait(state, assets, &theme, 76.0),
                state.secretary_name.as_deref(),
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        BriefingSource::Edition(ed) if ed.missing && sections.is_empty() => {
            doc = doc.child(render_waiting_room(
                ed.kind,
                ed.status.as_ref(),
                None,
                None,
                ed.can_generate,
                &[],
                0,
                0,
                assets,
                secretary_portrait(state, assets, &theme, 76.0),
                state.secretary_name.as_deref(),
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        _ => {}
    }

    // 6. Evening check-in: a card on the page that opens the pop-up.
    if let Some(checkin) = state.active_checkin() {
        doc = doc.child(
            col()
                .w_full()
                .min_w(0.0)
                .items_center()
                .child(render_checkin_launcher(
                    checkin,
                    state,
                    assets,
                    &theme,
                    is_desktop,
                    reduced_motion,
                    lens.clone(),
                    on_action.clone(),
                )),
        );
    }

    // 7. Generation-time `job.forms` and `job.permissions` (when online)
    if let Some(job) = state.active_job() {
        let job_id = job.id.as_deref().unwrap_or("");
        for perm in &job.permissions {
            doc = doc.child(render_permission_card(
                job_id,
                perm,
                state,
                &theme,
                reduced_motion,
                lens.clone(),
                on_action.clone(),
            ));
        }
        for form in state.pending_job_forms() {
            doc = doc.child(render_job_form_card(
                job_id,
                form,
                state,
                &theme,
                reduced_motion,
                lens.clone(),
                on_action.clone(),
            ));
        }
    }

    // 8. Editorial Briefing Sections Grid
    if !ordered_sections.is_empty() {
        let is_progressive = matches!(state.source, BriefingSource::LivePreview(_));
        doc = doc.child(render_bento_sections(
            &bento_plan,
            state,
            assets,
            &theme,
            is_desktop,
            wide_weather,
            doc_inner_w,
            bento_gap,
            reduced_motion,
            is_progressive,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // 9. Warm Editorial Closing Sign-off (`CommentaryNote` on page width, 20pt above & below)
    let closing = state.closing().trim();
    if !closing.is_empty() {
        let mut closing_wrap = col().key("briefing-closing").w_full().min_w(0.0);
        if !is_desktop {
            closing_wrap = closing_wrap.py(8.0);
        }
        doc = doc.child(
            closing_wrap.child(
                CommentaryNote::new(closing, &theme, ui_locale)
                    .accent(theme.warm)
                    .build(),
            ),
        );
    }

    // Quiet phone footer Regenerate button (keeps the opening phone viewport free of a standalone
    // 44pt button row above Weather while keeping Regenerate one easy tap away!).
    if !is_desktop
        && !is_offline
        && !sections.is_empty()
        && let BriefingSource::Edition(ed) = &state.source
        && ed.can_regenerate
    {
        let date_owned = ed.date.clone();
        let kind = ed.kind;
        let cb = on_action.clone();
        doc = doc.child(
            row()
                .key("briefing-phone-footer-actions")
                .w_full()
                .items_center()
                .pt(2.0)
                .child(
                    TactileButton::new(
                        "briefing-regenerate-btn",
                        &tr_or(locale, "Regenerate", "重新生成"),
                        &theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Compact)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        cb(
                            s,
                            BriefingAction::Regenerate {
                                date: date_owned.clone(),
                                kind,
                            },
                        );
                    })
                    .min_h(44.0),
                ),
        );
    }

    // Bottom clearance so the phone Sections button never covers the last card row, and the last
    // desktop card can scroll well clear of the window edge.
    if is_desktop || show_section_picker {
        doc = doc.child(
            el().h(if is_desktop { 72.0 } else { 88.0 })
                .w_full()
                .a11y_hidden(),
        );
    }

    // Scrollable viewport driving `SectionRailState` and live chrome handles with zero rebuilds.
    // Raw `.scroll(ScrollSpec)` renders no native scrollbar so `SectionScrollRail` replaces it cleanly.
    let l_scroll = lens.clone();
    let centered_doc = col().w_full().min_w(0.0).items_center().child(doc);

    let scroll_pane = col()
        .key("briefing-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_margin(16.0)
        .on_scroll_offset_state(move |s: &mut S, pos: ScrollPos, tx: &mut rune::Tx| {
            let offset_y = pos.offset[1].max(0.0);
            let max_y = pos.max[1];
            let frac = if max_y > 1.0 {
                (offset_y / max_y).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let viewport_w = pos.viewport[0].max(0.0);
            let fill_w = (viewport_w * frac).clamp(0.0, viewport_w);
            let st = l_scroll(s);
            let update = st.section_rail.update_scroll(pos, tx);
            let prev_y = st.last_scroll_y;
            st.last_scroll_y = offset_y;
            let near_bottom = max_y > 1.0 && (max_y - offset_y) <= 10.0;
            if frac <= 0.08 || near_bottom {
                st.mobile_fab_hidden_down = false;
            } else if offset_y > prev_y + 4.0 {
                st.mobile_fab_hidden_down = true;
            } else if offset_y < prev_y - 2.0 {
                st.mobile_fab_hidden_down = false;
            }
            st.reading_progress = frac;
            st.reading_progress_rect_live.set([0.0, 0.0, fill_w, 3.0]);
            st.reading_progress_pct_live.set((frac * 100.0).round());
            st.progress_bar_opacity
                .set(f32::from(u8::from(frac > 0.005)));
            st.mobile_fab_reveal
                .set_past_threshold(frac > 0.08 && !st.mobile_fab_hidden_down);
            st.back_to_top_reveal.set_past_threshold(frac > 0.15);
            let phone_active_changed = !is_desktop && show_section_picker && update.active_changed;
            if !(show_rail && update.needs_rebuild()) && !phone_active_changed {
                tx.live_only();
            }
        })
        .child(centered_doc);

    // Always-mounted borderless hairline reading progress bar driven purely by `Live` handles.
    let progress_bar = {
        let base = el()
            .key("briefing-reading-progress")
            .role("progressbar")
            .label(tr_or(locale, "Reading progress", "阅读进度"))
            .range_value(0.0, 0.0, 100.0)
            .live_range_value(&state.reading_progress_pct_live)
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h(3.0)
            .fill(theme.line.alpha(0.35))
            .child(
                el().absolute(0.0, 0.0)
                    .live_rect(&state.reading_progress_rect_live)
                    .fill(theme.accent),
            );
        if reduced_motion {
            base.live_opacity(&state.progress_bar_opacity)
        } else {
            base.live_opacity(state.progress_bar_opacity.smooth(motion::RAIL_WIDEN))
        }
    };

    let main_shell = col()
        .key("briefing-shell")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .child(scroll_pane)
        .child(progress_bar);

    // Full-bleed atmospheric `scene_backdrop` behind the entire briefing (omitted when embedded
    // inside `gm_app`'s single continuous backdrop to eliminate any horizontal seam).
    let l_layout = lens.clone();
    let mut root =
        el().key("briefing-root")
            .w_full()
            .h_full()
            .on_layout_tx(move |s: &mut S, rect, tx| {
                let w = rect[2];
                let h = rect[3];
                let st = l_layout(s);
                let mut changed = false;
                if h > 1.0 && (st.viewport_height - h).abs() > 1.0 {
                    st.viewport_height = h;
                    changed = true;
                }
                if w >= DESKTOP_BREAKPOINT && st.section_picker_open {
                    st.section_picker_open = false;
                    changed = true;
                }
                if !changed {
                    tx.live_only();
                }
            });
    if state.render_backdrop {
        root = root
            .fill(theme.canvas)
            .child(scene_backdrop(&theme, assets));
    }
    root = root.child(main_shell);

    // Desktop right-edge `SectionScrollRail` mounted directly in `briefing-root` after `main_shell`
    // so it pins to the right edge without clipping and clears both Quick Chat and Back-to-top.
    if show_rail {
        let rail_vh = if state.viewport_height > 1.0 {
            state.viewport_height
        } else if state.render_backdrop {
            vh
        } else {
            (vh - 112.0).max(320.0)
        };
        let rail_handle = state.section_rail.clone();
        let rail_indices: Vec<usize> = ordered_sections.iter().map(|s| s.index).collect();
        let cb_rail = on_action.clone();
        let rail = SectionScrollRail::new(
            "briefing-section-rail",
            "briefing-scroll",
            "briefing-doc",
            &rail_items,
            &state.section_rail,
            &theme,
            ui_locale,
        )
        .assets(assets)
        .viewport_height(rail_vh)
        .right_inset(4.0)
        .bottom_clearance(136.0)
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S, position: usize, tx: &mut rune::Tx| {
            rail_handle.jump_to(position, tx);
            if let Some(&sec_idx) = rail_indices.get(position) {
                cb_rail(s, BriefingAction::ScrollToSection(sec_idx));
            }
        });
        root = root.child(rail);
    }

    // Floating phone section picker pill (honors #453: no opaque full-width bottom strip).
    // Hides while scrolling down, reveals on scroll-up, near the bottom, or keyboard focus.
    if show_floating_controls && show_section_picker && !picker_open && !is_desktop {
        let l_open = lens.clone();
        let fab_reveal = state.mobile_fab_reveal.clone();
        let icon_color = theme.ink;
        let is_pixel = theme.is_pixel();
        let list_icon = canvas_with(move |_, _| {
            if is_pixel {
                Shape::with_capacity(6)
                    .view_box(16.0, 16.0)
                    .rect([2.0, 3.0, 2.0, 2.0], icon_color)
                    .rect([6.0, 3.0, 8.0, 2.0], icon_color)
                    .rect([2.0, 7.0, 2.0, 2.0], icon_color)
                    .rect([6.0, 7.0, 8.0, 2.0], icon_color)
                    .rect([2.0, 11.0, 2.0, 2.0], icon_color)
                    .rect([6.0, 11.0, 8.0, 2.0], icon_color)
            } else {
                Shape::with_capacity(6).view_box(18.0, 18.0).stroke_svg(
                    "M3 4.5 H15 M3 9 H15 M3 13.5 H11",
                    1.8,
                    rune::LineCap::Round,
                    icon_color,
                )
            }
        })
        .a11y_hidden()
        .size(16.0, 16.0);

        let active_pos = state.section_rail.active_index();
        let cur_title = rail_items
            .get(active_pos)
            .map(|it| it.title.clone())
            .unwrap_or_else(|| tr_or(locale, "Sections", "章节"));
        let a11y_lbl = format!(
            "{}: {cur_title}",
            tr_or(locale, "Open section picker", "打开章节目录")
        );

        let mut fab_base = el()
            .key("briefing-mobile-sections-fab")
            .role("button")
            .label(a11y_lbl)
            .focusable(true)
            .h(38.0)
            .px(13.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.05)
            .press_brightness(0.95)
            .focus_ring(2.0, 2.0, theme.focus_ring);
        if reduced_motion {
            fab_base = fab_base
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .live_opacity(&state.mobile_fab_reveal.opacity);
        } else {
            fab_base = fab_base
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP)
                .live_opacity(state.mobile_fab_reveal.opacity.smooth(motion::RAIL_WIDEN));
        }

        let fab_btn = match theme.style {
            StyleKind::Soft => fab_base
                .fill(theme.surface_elevated)
                .border(1.0, theme.line_strong())
                .radius(999.0)
                .box_shadow(theme.popover_shadow()),
            StyleKind::Pixel => attach_notched_frame(
                fab_base,
                theme.surface_elevated,
                theme.bevel_high,
                theme.bevel_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                true,
            ),
        }
        .on_focus_change_any(move |has_focus, tx| {
            tx.live_only();
            fab_reveal.set_focused(has_focus);
        })
        .on_press(move |s: &mut S| {
            l_open(s).section_picker_open = true;
        })
        .child(
            row()
                .items_center()
                .gap(7.0)
                .child(list_icon)
                .child(
                    text(cur_title)
                        .font(theme.font_label(ui_locale))
                        .color(theme.ink),
                )
                .child(disclosure_chevron(true, &theme)),
        );

        root = root.child(
            el().key("briefing-mobile-sections-wrap")
                .pin(Some(14.0), None, None, Some(14.0))
                .transition(rune::Transition::none())
                .child(fab_btn),
        );
    }

    // Subtle floating desktop Back-to-top circular button — always mounted on desktop and driven
    // purely by `live_opacity` (`> 0.15` OR keyboard focus) so Tabbing at top reveals it cleanly
    // with zero view rebuilds.
    if show_floating_controls && is_desktop {
        let top_reveal_focus = state.back_to_top_reveal.clone();
        let top_reveal_press = state.back_to_top_reveal.clone();
        let arrow_col = theme.ink;
        let is_pixel = theme.is_pixel();
        let up_icon = canvas_with(move |_, _| {
            if is_pixel {
                Shape::with_capacity(8)
                    .view_box(16.0, 16.0)
                    .rect([7.0, 3.0, 2.0, 2.0], arrow_col)
                    .rect([5.0, 5.0, 2.0, 2.0], arrow_col)
                    .rect([9.0, 5.0, 2.0, 2.0], arrow_col)
                    .rect([3.0, 7.0, 2.0, 2.0], arrow_col)
                    .rect([11.0, 7.0, 2.0, 2.0], arrow_col)
                    .rect([7.0, 6.0, 2.0, 7.0], arrow_col)
            } else {
                Shape::with_capacity(4)
                    .view_box(18.0, 18.0)
                    .stroke_svg("M9 14 V4", 1.8, rune::LineCap::Round, arrow_col)
                    .stroke_svg(
                        "M4.5 8.5 L9 4 L13.5 8.5",
                        1.8,
                        rune::LineCap::Round,
                        arrow_col,
                    )
            }
        })
        .a11y_hidden()
        .size(18.0, 18.0);

        let top_lbl = tr_or(locale, "Back to top", "回到顶部");
        let mut top_btn_base = el()
            .key("briefing-back-to-top-btn")
            .role("button")
            .label(top_lbl)
            .focusable(true)
            .size(44.0, 44.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, theme.focus_ring);
        if reduced_motion {
            top_btn_base = top_btn_base
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .live_opacity(&state.back_to_top_reveal.opacity);
        } else {
            top_btn_base = top_btn_base
                .hover_scale(1.06)
                .hover_border(theme.accent)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP)
                .live_opacity(state.back_to_top_reveal.opacity.smooth(motion::RAIL_WIDEN));
        }
        let top_btn = match theme.style {
            StyleKind::Soft => top_btn_base
                .fill(theme.surface_elevated)
                .border(1.25, theme.line_strong())
                .radius(999.0)
                .box_shadow(theme.card_shadow()),
            StyleKind::Pixel => attach_notched_frame(
                top_btn_base,
                theme.button_fill,
                theme.button_high,
                theme.button_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                true,
            ),
        }
        .on_focus_change_any(move |has_focus, tx| {
            tx.live_only();
            top_reveal_focus.set_focused(has_focus);
        })
        .on_press(move |_s: &mut S, tx: &mut rune::Tx| {
            tx.live_only();
            top_reveal_press.set_focused(false);
            tx.blur();
            if reduced_motion {
                tx.scroll_to_y("briefing-scroll", 0.0);
            } else {
                tx.scroll_to("briefing-scroll", 0.0, 0.0);
            }
        })
        .child(up_icon);

        // In the 48pt page gutter: above the chat portrait when that floats, else in the corner.
        let (right_offset, bottom_offset) = if floats_chat && !is_offline {
            (QUICK_CHAT_FLOAT_INSET + 4.0, 80.0)
        } else {
            (2.0, 20.0)
        };
        root = root.child(
            el().key("briefing-back-to-top-wrap")
                .pin(None, None, Some(right_offset), Some(bottom_offset))
                .transition(rune::Transition::none())
                .child(top_btn),
        );
    }

    // Floating Quick Chat portrait in the right page gutter. Windows without that gutter get the
    // app's top-bar button instead. Hidden offline and while Quick Chat or another modal is open.
    if show_floating_controls && !is_offline && floats_chat {
        let chat_label = match state.secretary_name.as_deref() {
            Some(name) => tr_args(locale, "Ask {name}", &[("name", name)]),
            None => tr_or(locale, "Ask secretary", "问问秘书"),
        };
        let cb_chat = on_action.clone();
        let qc_widget = if let Some(reg) = assets {
            QuickChatPill::new(
                "briefing-quick-chat-btn",
                reg,
                state.secretary_avatar,
                &chat_label,
                &theme,
                ui_locale,
            )
            .custom_image(state.custom_avatar_profile.as_ref())
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| cb_chat(s, BriefingAction::OpenQuickChat { prompt: None }))
        } else {
            TactileButton::new("briefing-quick-chat-btn", &chat_label, &theme, ui_locale)
                .kind(ButtonKind::Secondary)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| cb_chat(s, BriefingAction::OpenQuickChat { prompt: None }))
        };

        root = root.child(
            el().key("briefing-quick-chat-wrap")
                .pin(None, None, Some(QUICK_CHAT_FLOAT_INSET), Some(12.0))
                .transition(rune::Transition::none())
                .child(qc_widget),
        );
    }

    if checkin_open {
        root = root.children(render_checkin_modal(
            state,
            assets,
            &theme,
            vw,
            reduced_motion,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // Mobile-only Section Picker DrawerSheet (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss!)
    if picker_open {
        root = root.child(render_section_picker_drawer(
            &ordered_sections,
            state,
            &theme,
            vw,
            reduced_motion,
            lens,
            on_action,
        ));
    }

    root
}

// ---------------------------------------------------------------------------
// Offline Banner & Floating Cozy `Saved` Day Tiles
// ---------------------------------------------------------------------------

fn render_offline_banner(
    snap: &gm_core::briefing::OfflineSnapshotResponse,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
) -> El {
    let saved_info = [
        tr_or(locale, "Offline copy", "离线副本"),
        match locale {
            Locale::En => format!("Saved {} {}", snap.saved_day_label, snap.saved_time)
                .trim()
                .to_string(),
            Locale::ZhCn => format!("保存于 {} {}", snap.saved_day_label, snap.saved_time)
                .trim()
                .to_string(),
        },
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    SurfaceCard::new(theme)
        .key("briefing-offline-banner")
        .padding(10.0)
        .shadow(false)
        .build_with(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(9.0)
                .child(
                    el().a11y_hidden()
                        .size(9.0, 9.0)
                        .shrink_by(0.0)
                        .fill(theme.muted)
                        .radius(if theme.is_pixel() { 0.0 } else { 999.0 }),
                )
                .child(
                    text(&saved_info)
                        .font(theme.font_label(ui_locale))
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        )
        .w_full()
}

/// Borderless 7-day strip above the hero: only the selected day is filled, `"Today"` replaces the
/// weekday on today's tile (no perched floating tab, no `"Saved"` repetition or dots), and days
/// without a briefing are subtly dimmed.
#[allow(clippy::too_many_arguments)]
fn render_floating_day_tiles<S: 'static>(
    days: &[WeekDayChip],
    kind: EditionKind,
    is_desktop: bool,
    one_line: bool,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let cols = days.len().clamp(1, 7);
    let today_lbl = tr_or(locale, "Today", "今天");

    let mut strip = el()
        .key("briefing-week-days")
        .w_full()
        .min_w(0.0)
        .pb(if is_desktop { 6.0 } else { 2.0 })
        .equal_columns(cols)
        .gap(if is_desktop { 10.0 } else { 3.0 });
    if days.len() < 7 {
        let gap = if is_desktop { 10.0 } else { 3.0 };
        let cap_each = if is_desktop { 156.0 } else { 66.0 };
        strip = strip.max_w(cols as f32 * cap_each + (cols.saturating_sub(1)) as f32 * gap);
    }

    for (idx, chip) in days.iter().enumerate() {
        let date_press = chip.date.clone();
        let date_a11y = chip.date.clone();
        let cb_press = on_action.clone();
        let cb_a11y = on_action.clone();

        let (weekday_short, day_num) = compact_day_parts(chip);
        let top_txt = if chip.is_today {
            today_lbl.clone()
        } else {
            weekday_short
        };
        let bottom_txt = if is_desktop {
            // Desktop: show concise "Oct 13" (strip weekday prefix when already on top line)
            chip.label
                .split_once(',')
                .map(|(_, rest)| rest.trim().to_string())
                .or_else(|| {
                    chip.label
                        .rsplit_once(' ')
                        .map(|(head, _)| head.trim().to_string())
                })
                .unwrap_or(day_num)
        } else {
            day_num
        };

        let dim_opacity = if !chip.ready && !chip.selected {
            0.46
        } else {
            1.0
        };
        let top_color = if chip.selected {
            theme.key_ink.alpha(0.88)
        } else if chip.is_today {
            theme.accent
        } else {
            theme.muted
        };
        let num_color = if chip.selected {
            theme.key_ink
        } else {
            theme.ink
        };

        // Seven tiles only fit weekday and date side by side on wide windows.
        let tile_inner = if one_line {
            row().gap(7.0)
        } else {
            col().gap(0.0)
        }
        .key("day-tile-body")
        .min_w(0.0)
        .center()
        .child(
            text(&top_txt)
                .font(theme.font_badge(ui_locale))
                .color(top_color),
        )
        .child(
            text(&bottom_txt)
                .font(theme.font_body_strong())
                .color(num_color),
        );

        let py = if is_desktop {
            7.0
        } else if theme.is_pixel() {
            5.0
        } else {
            3.5
        };
        let px = if is_desktop { 6.0 } else { 3.0 };
        let tile_base = el()
            .key(format!("week-day-{idx}"))
            .role("button")
            .label(chip.label.clone())
            .checked(chip.selected)
            .focusable(true)
            .w_full()
            .min_w(0.0)
            .px(px)
            .py(py)
            .opacity(dim_opacity)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.05)
            .press_brightness(0.95)
            .focus_ring(2.0, 1.0, theme.focus_ring);

        let mut tile = match (theme.style, chip.selected) {
            (StyleKind::Soft, true) => tile_base
                .fill(theme.key)
                .border(1.0, theme.key)
                .radius(if is_desktop { 14.0 } else { 10.0 })
                .box_shadow(theme.button_shadow(false)),
            (StyleKind::Soft, false) => {
                let mut t = tile_base
                    .fill(if is_desktop {
                        theme.surface.alpha(0.78)
                    } else if theme.needs_scenic_text_backing() {
                        theme.surface.alpha(0.76)
                    } else {
                        Color::TRANSPARENT
                    })
                    .radius(if is_desktop { 14.0 } else { 10.0 });
                if is_desktop {
                    t = t.border(1.0, theme.line);
                }
                t
            }
            (StyleKind::Pixel, true) => attach_notched_frame(
                tile_base,
                theme.key,
                theme.key_high,
                theme.key_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                false,
            ),
            (StyleKind::Pixel, false) if is_desktop || theme.needs_scenic_text_backing() => {
                attach_flat_notched_frame(
                    tile_base,
                    theme.surface.alpha(0.84),
                    theme.line,
                    theme.pixel_unit,
                )
            }
            (StyleKind::Pixel, false) => tile_base.fill(Color::TRANSPARENT),
        };

        if reduced_motion {
            tile = tile
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            tile = tile
                .hover_scale(1.02)
                .hover_border(theme.accent)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        tile = tile
            .on_press(move |s: &mut S| {
                cb_press(
                    s,
                    BriefingAction::SelectWeekDay {
                        date: date_press.clone(),
                        kind,
                    },
                );
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    cb_a11y(
                        s,
                        BriefingAction::SelectWeekDay {
                            date: date_a11y.clone(),
                            kind,
                        },
                    );
                    true
                } else {
                    false
                }
            })
            .child(tile_inner);

        strip = strip.child(tile);
    }

    strip
}

// ---------------------------------------------------------------------------
// Open-Air Scenic Hero (NO white card box trapping the secretary!)
// ---------------------------------------------------------------------------

/// Renders the frameless 54-frame desk secretary APNG with a soft diffused lamp/sky glow vignette
/// directly on the open-air scene backdrop (matching `morning-mobile.png` and `evening.png`),
/// observing real viewport intersection via Rune's `on_intersection` so playback pauses as soon
/// as the hero scrolls completely out of view.
#[allow(clippy::too_many_arguments)]
fn render_open_air_desk_secretary<S: 'static>(
    assets: Option<&AssetRegistry>,
    custom_desk: Option<&rune::Image>,
    secretary_avatar: gm_ui::assets::SecretaryAvatar,
    avatar_ready: bool,
    is_night: bool,
    size: f32,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
    allow_web_apng: bool,
    control_desk_anim: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let is_pixel = theme.is_pixel();
    let step = theme.pixel_unit.max(2.0) * 3.0;
    let glow_canvas = canvas_with(move |[w, h], _| {
        if w <= 0.0 || h <= 0.0 {
            return Shape::new();
        }
        let center = [w * 0.5, h * 0.5];
        let max_r = w.min(h) * 0.5;
        let glow = if is_night {
            rgb_hex(0xF6D99B)
        } else {
            rgb_hex(0xFFEBC2)
        };
        if !is_pixel {
            // Fades to nothing at the rim, so the glow never shows an edge.
            let peak = if is_night { 0.20 } else { 0.62 };
            let stops = [
                (0.0, glow.alpha(peak)),
                (0.45, glow.alpha(peak * 0.62)),
                (0.75, glow.alpha(peak * 0.20)),
                (1.0, glow.alpha(0.0)),
            ];
            let rect = [
                center[0] - max_r,
                center[1] - max_r,
                max_r * 2.0,
                max_r * 2.0,
            ];
            return Shape::with_capacity(4).rounded_rect_gradient(
                rect,
                max_r,
                rune::ShapeGradient::radial(center, max_r, stops),
            );
        }
        // Pixel: three stepped discs built from whole blocks.
        let alpha = if is_night { 0.05 } else { 0.16 };
        let mut s = Shape::with_capacity(96);
        for scale in [1.0_f32, 0.8, 0.6] {
            let r = max_r * scale;
            let rows = (r / step).floor() as i32;
            for i in -rows..rows {
                let mid = (i as f32 + 0.5) * step;
                let half = ((r * r - mid * mid).max(0.0).sqrt() / step).floor() * step;
                if half > 0.0 {
                    s = s.rect(
                        [
                            center[0] - half,
                            center[1] + i as f32 * step,
                            half * 2.0,
                            step,
                        ],
                        glow.alpha(alpha),
                    );
                }
            }
        }
        s
    })
    .key("desk-glow-vignette")
    .a11y_hidden()
    .pin(Some(-12.0), Some(-12.0), Some(-12.0), Some(-12.0));

    let inner = if let Some(custom_scene) = custom_desk {
        // Uploaded art has no desk of its own: a warm mat gives it the built-in scene's footprint.
        let side = (size * 0.86).round();
        let mat = if theme.is_pixel() {
            attach_flat_notched_frame(
                el().size(side, side).padding(8.0),
                theme.surface_elevated,
                theme.outline,
                theme.pixel_unit,
            )
        } else {
            el().size(side, side)
                .padding(7.0)
                .fill(theme.surface_elevated)
                .border(1.0, theme.line_strong())
                .radius(22.0)
                .box_shadow(theme.card_shadow())
        };
        let r = if theme.is_pixel() { 0.0 } else { 16.0 };
        el().w_full().h_full().center().child(
            mat.child(
                el().key("desk-custom-scene")
                    .w_full()
                    .h_full()
                    .fill(theme.wash)
                    .radius(r)
                    .clip_rounded(r)
                    .child(assets::smooth_image_el(
                        custom_scene.pixels(),
                        SurfaceFit::Fit,
                    )),
            ),
        )
    } else if !avatar_ready {
        // Hold the exact same box behind `glow_canvas` until bootstrap/custom avatar resolves
        // (zero layout shift and zero transient F1 flash or fetch).
        el().key("desk-avatar-placeholder").w_full().h_full()
    } else if let Some(reg) = assets
        && let Some(desk_el) = reg.desk_scene_el(
            gm_ui::assets::DeskVariant::from_avatar(secretary_avatar),
            is_night,
            SurfaceFit::Fit,
            allow_web_apng,
        )
    {
        desk_el
    } else {
        el().w_full().h_full().center().child(
            text(if is_night { "☾" } else { "☀" })
                .font(theme.font_display(ui_locale, 36.0))
                .color(theme.accent),
        )
    };

    let desk_anim = if control_desk_anim {
        assets.map(|reg| reg.desk_anim.clone())
    } else {
        None
    };

    el().key("briefing-desk-scene")
        .size(size, size)
        .on_intersection(
            IntersectionSpec::new(),
            move |s: &mut S, entry: IntersectionEntry, tx: &mut rune::Tx| {
                tx.live_only();
                lens(s).set_desk_hero_visible(entry.is_intersecting);
                if let Some(anim) = &desk_anim {
                    if reduced_motion || !entry.is_intersecting {
                        anim.pause();
                    } else {
                        anim.play();
                    }
                }
            },
        )
        .child(glow_canvas)
        .child(inner)
}

#[allow(clippy::too_many_arguments)]
fn render_open_air_hero<S: 'static>(
    state: &BriefingViewState,
    ordered_sections: &[&BriefingSection],
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    viewport_w: f32,
    waiting_room_shown: bool,
    reduced_motion: bool,
    allow_web_apng: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let kind = state.edition_kind();
    let is_night = kind.is_night();
    let is_offline = state.is_offline();

    let is_stopped = state
        .active_job()
        .is_some_and(|j| matches!(j.state.as_str(), "stopped" | "uncertain"));
    let greeting_text = {
        let g = state.greeting().trim();
        let is_preparing_placeholder =
            g.starts_with("Preparing ") || g.starts_with("正在准备");
        if is_stopped && (g.is_empty() || is_preparing_placeholder) {
            if state
                .active_job()
                .is_some_and(|j| j.state.as_str() == "uncertain")
            {
                tr_or(locale, "Connection interrupted", "连接中断")
            } else {
                tr_or(locale, "Briefing couldn't finish", "这份简报暂时没能完成")
            }
        } else if g.is_empty() {
            match kind {
                EditionKind::Gm => tr(locale, "Morning briefing"),
                EditionKind::Gn => tr(locale, "Evening briefing"),
            }
        } else {
            g.to_string()
        }
    };

    let small_phone = viewport_w < 380.0;
    let greeting_size = match (is_desktop, small_phone) {
        (true, _) if viewport_w < 1000.0 => 34.0,
        (true, _) => 43.0,
        (false, false) => 27.0,
        (false, true) => 24.0,
    };
    let desk_size = match (is_desktop, small_phone) {
        (true, _) => 188.0,
        (false, false) => 92.0,
        (false, true) => 78.0,
    };
    let phone_emblem_w = if small_phone {
        PHONE_EMBLEM_SMALL_W
    } else {
        PHONE_EMBLEM_W
    };
    let phone_emblem_h = if small_phone {
        PHONE_EMBLEM_SMALL_H
    } else {
        PHONE_EMBLEM_H
    };
    let hero_gap = if small_phone {
        PHONE_HERO_SMALL_GAP
    } else {
        PHONE_HERO_GAP
    };
    let (headline, greeting_size) = if is_desktop {
        (bind_headline_tail(&greeting_text), greeting_size)
    } else {
        let headline_w = viewport_w - 32.0 - desk_size - phone_emblem_w - 2.0 * hero_gap;
        format_phone_headline(&greeting_text, greeting_size, headline_w, theme, ui_locale)
    };
    let greeting_el = text(headline)
        .key("briefing-greeting")
        .w_full()
        .min_w(0.0)
        .font(theme.font_display(ui_locale, greeting_size))
        .color(theme.ink)
        .wrap();

    let opening = state.opening().trim();
    // Hide the hero speech bubble when Waiting Room renders its own single status speech bubble
    // so progress text never repeats.
    let speech_bubble_opt = (!opening.is_empty() && !waiting_room_shown).then(|| {
        let mut builder = SpeechBubbleCard::new(theme)
            .key("briefing-opening-bubble")
            .hug(true)
            .padding(if is_desktop { 13.0 } else { 10.0 });
        if is_desktop {
            builder = builder.tail_side(SpeechTailSide::Left).pointer_y(18.0);
        } else {
            builder = builder.tail_side(SpeechTailSide::Top).pointer_x(42.0);
        }
        builder.build(
            text(bind_headline_tail(opening))
                .key("briefing-opening")
                .font(theme.font_commentary(ui_locale))
                .color(theme.ink)
                .wrap(),
        )
    });

    // Open-air scenic hero arrangement: zero bottom padding so the gap from `briefing-anchor-bar`
    // to the first section card stays tight (10pt desktop, 8pt phone).
    let mut hero_stack = col()
        .key("briefing-hero-card")
        .w_full()
        .min_w(0.0)
        .pt(if is_desktop { 2.0 } else { 0.0 })
        .gap(if is_desktop { 12.0 } else { 8.0 });

    if is_desktop {
        let desk_el = render_open_air_desk_secretary(
            assets,
            state.custom_desk_image.as_ref(),
            state.secretary_avatar,
            state.avatar_ready,
            is_night,
            desk_size,
            theme,
            ui_locale,
            allow_web_apng,
            state.render_backdrop,
            reduced_motion,
            lens.clone(),
        );
        let title_block = scenic_header_panel(
            "briefing-hero-backing",
            theme,
            10.0,
            col().w_full().min_w(0.0).child(greeting_el),
        );
        let mut center_col = col().grow(1.0).min_w(0.0).gap(12.0).child(title_block);
        if let Some(bubble) = speech_bubble_opt {
            center_col = center_col.child(el().w_full().max_w(780.0).child(bubble));
        }
        let (emblem_w, emblem_h) = if viewport_w >= 1000.0 {
            (196.0, 162.0)
        } else {
            (148.0, 124.0)
        };
        let is_rainy = briefing_is_rainy(state.sections());
        let emblem = HeroSkyEmblem::new(theme, is_night)
            .rainy(is_rainy)
            .size(emblem_w, emblem_h)
            .build();

        hero_stack = hero_stack.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(22.0)
                .child(desk_el)
                .child(center_col)
                .child(emblem),
        );
    } else {
        // Phone hero: desk illustration, greeting, then the sky emblem in its own column so the
        // headline never runs under it, with the opening bubble below.
        let desk_el = render_open_air_desk_secretary(
            assets,
            state.custom_desk_image.as_ref(),
            state.secretary_avatar,
            state.avatar_ready,
            is_night,
            desk_size,
            theme,
            ui_locale,
            allow_web_apng,
            state.render_backdrop,
            reduced_motion,
            lens.clone(),
        );
        let is_rainy = briefing_is_rainy(state.sections());
        let emblem = HeroSkyEmblem::new(theme, is_night)
            .rainy(is_rainy)
            .size(phone_emblem_w, phone_emblem_h)
            .build()
            .shrink_by(0.0);
        let headline = col().grow(1.0).min_w(0.0).child(scenic_header_panel(
            "briefing-hero-backing",
            theme,
            8.0,
            col().w_full().min_w(0.0).child(greeting_el),
        ));

        hero_stack = hero_stack.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(hero_gap)
                .child(desk_el)
                .child(headline)
                .child(emblem),
        );
        if let Some(bubble) = speech_bubble_opt {
            hero_stack = hero_stack.child(bubble);
        }
    }

    // Below hero: cute icon section anchor pills in shared on-screen order (`DeskIcon` + title).
    // Hide single-item section chip until `>= 2` sections exist!
    let mut section_pills: Vec<El> = Vec::new();
    if ordered_sections.len() >= 2 {
        let labels: Vec<String> = ordered_sections
            .iter()
            .map(|sec| localize_section_title(sec, kind, locale, true))
            .collect();
        let shown = if is_desktop || viewport_w >= 760.0 {
            (0..labels.len()).collect()
        } else {
            phone_shortcut_positions(
                &labels,
                state.section_rail.active_index(),
                viewport_w - 32.0,
                theme,
            )
        };
        for pos in shown.iter().copied() {
            let sec = ordered_sections[pos];
            let pill_lbl = labels[pos].clone();
            let sec_idx = sec.index;
            let active_live = state.section_rail.active_live(pos);
            let rail_jump = state.section_rail.clone();
            let cb_jump = on_action.clone();
            let icon_rest = render_anchor_pill_icon(sec, assets, theme);
            let icon_active = render_anchor_pill_icon(sec, assets, theme);

            section_pills.push(render_section_anchor_pill(
                &format!("briefing-anchor-{sec_idx}"),
                &pill_lbl,
                icon_rest,
                icon_active,
                active_live,
                !is_desktop,
                theme,
                ui_locale,
                reduced_motion,
                move |s: &mut S, tx: &mut rune::Tx| {
                    rail_jump.jump_to(pos, tx);
                    cb_jump(s, BriefingAction::ScrollToSection(sec_idx));
                },
            ));
        }
        if shown.len() < labels.len() {
            let l_all = lens.clone();
            section_pills.push(render_all_sections_pill(
                labels.len(),
                theme,
                locale,
                ui_locale,
                reduced_motion,
                move |s: &mut S| l_all(s).section_picker_open = true,
            ));
        }
    }

    // Subtle secondary controls (Generate / Regenerate / Recover only — desktop `Sections (N)` removed!)
    let mut secondary_controls: Vec<El> = Vec::new();

    if !is_offline && let BriefingSource::Edition(ed) = &state.source {
        if !waiting_room_shown && ed.missing && ed.can_generate {
            let cb = on_action.clone();
            secondary_controls.push(
                TactileButton::new(
                    "briefing-generate-btn",
                    &tr_or(locale, "Generate", "生成简报"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Compact)
                .active(true)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| cb(s, BriefingAction::Generate { kind })),
            );
        }
        if ed.can_regenerate && (is_desktop || ordered_sections.is_empty()) {
            let date_owned = ed.date.clone();
            let cb = on_action.clone();
            secondary_controls.push(
                TactileButton::new(
                    "briefing-regenerate-btn",
                    &tr_or(locale, "Regenerate", "重新生成"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Compact)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    cb(
                        s,
                        BriefingAction::Regenerate {
                            date: date_owned.clone(),
                            kind,
                        },
                    );
                }),
            );
        }
        if !waiting_room_shown
            && let Some(job) = &ed.status
            && let Some(rec) = job.recovery.as_deref().filter(|s| !s.trim().is_empty())
            && let Some(job_id) = job.id.clone()
        {
            let cb = on_action.clone();
            secondary_controls.push(
                TactileButton::new("briefing-recover-btn", &tr(locale, rec), theme, ui_locale)
                    .kind(ButtonKind::Compact)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        cb(
                            s,
                            BriefingAction::Recover {
                                job_id: job_id.clone(),
                            },
                        );
                    }),
            );
        }
    }

    if is_desktop {
        if !section_pills.is_empty() || !secondary_controls.is_empty() {
            let mut nav_bar = row()
                .key("briefing-anchor-bar")
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .items_center()
                .gap(8.0);
            for pill in section_pills {
                nav_bar = nav_bar.child(pill);
            }
            if !secondary_controls.is_empty() {
                nav_bar = nav_bar.child(spacer());
                for ctrl in secondary_controls {
                    nav_bar = nav_bar.child(ctrl);
                }
            }
            hero_stack = hero_stack.child(nav_bar);
        }
    } else {
        if !section_pills.is_empty() {
            // At most two rows: longer briefings end with one "All" pill that opens the picker.
            hero_stack = hero_stack.child(
                row()
                    .key("briefing-anchor-bar")
                    .w_full()
                    .min_w(0.0)
                    .flex_wrap()
                    .items_center()
                    .gap(7.0)
                    .children(section_pills),
            );
        }
        if !secondary_controls.is_empty() {
            let mut sec_row = row()
                .key("briefing-secondary-controls")
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .items_center()
                .gap(6.0);
            for ctrl in secondary_controls {
                sec_row = sec_row.child(ctrl);
            }
            hero_stack = hero_stack.child(sec_row);
        }
    }

    hero_stack
}

/// Which sections get a shortcut pill on phones: all of them up to five; beyond that, as many of
/// the first five as fit two rows beside the "All" pill, always including the active section.
fn phone_shortcut_positions(
    labels: &[String],
    active: usize,
    row_w: f32,
    theme: &Theme,
) -> Vec<usize> {
    const MAX_FULL: usize = 6;
    const GAP: f32 = 7.0;
    const ALL_W: f32 = 82.0;
    let total = labels.len();
    if total <= MAX_FULL {
        return (0..total).collect();
    }
    let em = if theme.is_pixel() { 1.15 } else { 1.0 };
    let pill_w = |pos: usize| -> f32 {
        let letters: f32 = labels[pos]
            .chars()
            .map(|c| if c.is_ascii() { 7.2 } else { 13.5 })
            .sum();
        46.0 + letters * em
    };
    let fits = |picked: &[usize]| {
        let (mut rows, mut x) = (1, 0.0_f32);
        for w in picked.iter().map(|&p| pill_w(p)).chain([ALL_W]) {
            if x > 0.0 && x + GAP + w > row_w {
                rows += 1;
                x = w;
            } else {
                x += w + if x > 0.0 { GAP } else { 0.0 };
            }
        }
        rows <= 2
    };
    let mut picked: Vec<usize> = Vec::new();
    for count in (1..=MAX_FULL).rev() {
        picked = (0..count).collect();
        if active < total && active >= count {
            picked[count - 1] = active;
        }
        if fits(&picked) {
            break;
        }
    }
    picked
}

/// `"All (8) ▾"` pill that ends a shortened phone shortcut row and opens the section picker.
fn render_all_sections_pill<S: 'static>(
    total: usize,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_click: impl Fn(&mut S) + 'static,
) -> El {
    let label = match locale {
        Locale::En => format!("All ({total})"),
        Locale::ZhCn => format!("全部 ({total})"),
    };
    let mut base = el()
        .key("briefing-all-sections-btn")
        .role("button")
        .label(match locale {
            Locale::En => format!("All {total} sections"),
            Locale::ZhCn => format!("全部 {total} 个章节"),
        })
        .focusable(true)
        .min_h(36.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.05)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, theme.focus_ring);
    if reduced_motion {
        base = base.instant_changes();
    }
    let (fill, line) = (theme.accent_wash, theme.tint_line(theme.accent));
    let pill = match theme.style {
        StyleKind::Soft => base.fill(fill).border(1.0, line).radius(999.0),
        StyleKind::Pixel => attach_flat_notched_frame(base, fill, line, theme.pixel_unit),
    };
    pill.on_press(move |s: &mut S| on_click(s)).child(
        row()
            .items_center()
            .gap(5.0)
            .px(11.0)
            .py(6.0)
            .child(
                text(label)
                    .font(theme.font_label(ui_locale))
                    .color(theme.accent_badge_ink),
            )
            .child(disclosure_chevron(true, theme)),
    )
}

/// Cute icon section anchor pill with zero-rebuild live active highlight driven by `SectionRailState`.
#[allow(clippy::too_many_arguments)]
fn render_section_anchor_pill<S: 'static>(
    key: &str,
    label: &str,
    icon_rest: El,
    icon_active: El,
    active_live: rune::Live<f32>,
    compact: bool,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_click: impl Fn(&mut S, &mut rune::Tx) + Clone + 'static,
) -> El {
    let (gap, pad_l, pad_r) = if compact {
        (5.0, 7.0, 10.0)
    } else {
        (7.0, 8.0, 14.0)
    };
    let make_inner = |icon: El, fg: Color, inner_key: &'static str| {
        row()
            .key(inner_key)
            .items_center()
            .gap(gap)
            .pl(pad_l)
            .pr(pad_r)
            .py(6.0)
            .child(icon)
            .child(text(label).font(theme.font_label(ui_locale)).color(fg))
    };

    let rest_inner = make_inner(icon_rest, theme.ink, "anchor-inner");
    let active_inner = make_inner(icon_active, theme.key_ink, "anchor-active-inner");

    // Stacked active-state fill + ink layer fading in via `SectionRailState::active_live` with zero rebuilds.
    let active_overlay_base = el()
        .key(format!("{key}-active-fill"))
        .a11y_hidden()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center();
    let active_overlay = match theme.style {
        StyleKind::Soft => active_overlay_base
            .fill(theme.key)
            .border(1.0, theme.key)
            .radius(999.0)
            .box_shadow(theme.button_shadow(false)),
        StyleKind::Pixel => attach_notched_frame(
            active_overlay_base,
            theme.key,
            theme.key_high,
            theme.key_low,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            true,
        ),
    }
    .child(active_inner);
    let active_overlay = if reduced_motion {
        active_overlay.live_opacity(&active_live)
    } else {
        active_overlay.live_opacity(active_live.smooth(motion::HOVER_SPRING))
    };

    let press_cb = on_click.clone();
    let a11y_cb = on_click;
    let base = el()
        .key(key)
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .min_h(36.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.05)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, theme.focus_ring);

    let mut pill = match theme.style {
        StyleKind::Soft => {
            let fill = if theme.is_night {
                theme.surface.alpha(0.72)
            } else {
                theme.surface.alpha(0.84)
            };
            base.fill(fill)
                .border(1.0, theme.line.alpha(0.85))
                .radius(999.0)
        }
        StyleKind::Pixel => attach_notched_frame(
            base,
            theme.button_fill,
            theme.button_high,
            theme.button_low,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            false,
        ),
    };

    if reduced_motion {
        pill = pill
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        pill = pill
            .hover_scale(1.02)
            .hover_border(theme.accent)
            .hover_motion(motion::SNAP, motion::SNAP)
            .press_offset(0.0, 1.5)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    pill.on_press(move |s: &mut S, tx: &mut rune::Tx| press_cb(s, tx))
        .on_a11y_action(
            move |s: &mut S, _k: &str, action: A11yAction, tx: &mut rune::Tx| {
                if action == A11yAction::Click {
                    a11y_cb(s, tx);
                    true
                } else {
                    false
                }
            },
        )
        .child(rest_inner)
        .child(active_overlay)
}

// ---------------------------------------------------------------------------
// Waiting Room & Progressive Live Preview Banner
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_waiting_room<S: 'static>(
    kind: EditionKind,
    job: Option<&BriefingJob>,
    queued_position: Option<u32>,
    queued_depth: Option<u32>,
    can_generate: bool,
    plan: &[PreviewPlanItem],
    resolved: usize,
    planned: usize,
    assets: Option<&AssetRegistry>,
    portrait: Option<El>,
    secretary_name: Option<&str>,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    if job.is_none() && planned == 0 {
        if let Some(pos) = queued_position {
            return render_queue_card(
                pos,
                queued_depth,
                secretary_name,
                portrait,
                theme,
                locale,
                ui_locale,
                reduced_motion,
            );
        }
        if can_generate {
            let name = secretary_name.unwrap_or(match locale {
                Locale::En => "your secretary",
                Locale::ZhCn => "秘书",
            });
            return render_empty_day_card(
                kind,
                name,
                portrait,
                theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action,
            );
        }
    }

    let is_uncertain = job.is_some_and(|j| j.state == "uncertain");
    let is_stopped = job.is_some_and(|j| matches!(j.state.as_str(), "stopped" | "uncertain"));

    if is_stopped {
        let accent_col = if is_uncertain {
            theme.warning
        } else {
            theme.danger
        };
        let eyebrow_txt = if is_uncertain {
            tr_or(locale, "Connection interrupted", "连接中断")
        } else {
            tr_or(locale, "Couldn't finish", "未能完成")
        };
        let detail_txt = job
            .and_then(|j| j.label.as_deref().or(j.step_label.as_deref()))
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if is_uncertain {
                    tr_or(
                        locale,
                        "The connection was interrupted while preparing your briefing.",
                        "准备简报时连接中断，请稍后再检查。",
                    )
                } else {
                    tr_or(
                        locale,
                        "Preparation stopped before this edition could be saved. Your records are unchanged.",
                        "这份简报在保存前停止了，你的记录没有变化。",
                    )
                }
            });

        let icon_tile = {
            let inner = if let Some(reg) = assets {
                assets::gen_icon_el(reg, GenIcon::Attention, 28.0).a11y_hidden()
            } else {
                text("!")
                    .font(theme.font_body_strong())
                    .color(accent_col)
                    .a11y_hidden()
            };
            let base = el()
                .size(44.0, 44.0)
                .shrink_by(0.0)
                .center()
                .fill(accent_col.alpha(if theme.is_night { 0.22 } else { 0.14 }));
            match theme.style {
                StyleKind::Soft => base.radius(12.0).child(inner),
                StyleKind::Pixel => attach_flat_notched_frame(
                    base,
                    accent_col.alpha(if theme.is_night { 0.22 } else { 0.14 }),
                    accent_col.alpha(0.55),
                    theme.pixel_unit,
                )
                .child(inner),
            }
        };

        let mut actions_row = row().w_full().flex_wrap().items_center().gap(10.0);
        let mut has_actions = false;
        if let Some(j) = job {
            if let Some(rec) = j.recovery.as_deref().filter(|s| !s.trim().is_empty())
                && let Some(job_id) = j.id.clone()
            {
                has_actions = true;
                let cb = on_action.clone();
                actions_row = actions_row.child(
                    TactileButton::new("waiting-recover-btn", &tr(locale, rec), theme, ui_locale)
                        .kind(ButtonKind::Primary)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| {
                            cb(
                                s,
                                BriefingAction::Recover {
                                    job_id: job_id.clone(),
                                },
                            );
                        }),
                );
            }
            if j.regeneratable == Some(true)
                && let Some(regen_date) = j.date.as_deref().filter(|s| !s.is_empty()).map(str::to_string)
            {
                has_actions = true;
                let regen_kind = kind;
                let cb_regen = on_action;
                actions_row = actions_row.child(
                    TactileButton::new(
                        "waiting-regenerate-btn",
                        &tr_or(locale, "Regenerate briefing", "重新生成简报"),
                        theme,
                        ui_locale,
                    )
                    .kind(if j.recovery.is_some() {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    })
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        cb_regen(
                            s,
                            BriefingAction::Regenerate {
                                date: regen_date.clone(),
                                kind: regen_kind,
                            },
                        );
                    }),
                );
            }
        }

        let mut err_body = col().w_full().min_w(0.0).gap(14.0).child(
            row()
                .w_full()
                .min_w(0.0)
                .items_start()
                .gap(14.0)
                .child(icon_tile)
                .child(
                    col()
                        .w(0.0)
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            text(eyebrow_txt)
                                .font(theme.font_eyebrow(ui_locale))
                                .color(accent_col),
                        )
                        .child(
                            text(detail_txt)
                                .key("waiting-error-message")
                                .font(theme.font_body())
                                .color(theme.ink)
                                .w_full()
                                .min_w(0.0)
                                .wrap(),
                        ),
                ),
        );
        if has_actions {
            err_body = err_body.child(actions_row);
        }

        return SurfaceCard::new(theme)
            .key("briefing-waiting-card")
            .padding(20.0)
            .gap(12.0)
            .accent_bar(accent_col)
            .build_with(err_body)
            .w_full();
    }

    let mut body = col().w_full().min_w(0.0).gap(14.0);

    let status_text = job
        .and_then(|j| j.step_label.as_deref().or(j.label.as_deref()))
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if planned > 0 {
                tr_or(locale, "Writing your briefing...", "正在撰写你的简报...")
            } else {
                tr_or(locale, "Preparing your briefing...", "正在准备你的简报...")
            }
        });

    let eyebrow_lbl = if let Some(pos) = queued_position {
        match queued_depth {
            Some(depth) if depth > 1 => {
                let d_str = depth.to_string();
                format!(
                    "{} · #{pos} · {}",
                    tr(locale, "In queue"),
                    tr_args(locale, "{depth} waiting", &[("depth", &d_str)])
                )
            }
            _ => format!("{} · #{pos}", tr(locale, "In queue")),
        }
    } else {
        String::new()
    };

    let icon_badge = {
        let visual = if let Some(reg) = assets
            && (job.is_some() || planned > 0)
        {
            let gen_ic = waiting_room_gen_icon(kind, job, plan);
            assets::gen_icon_el(reg, gen_ic, 28.0).a11y_hidden()
        } else if let Some(p) = portrait {
            p
        } else {
            el().size(18.0, 18.0)
                .fill(theme.accent)
                .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                .a11y_hidden()
        };
        let box_el = el()
            .size(44.0, 44.0)
            .shrink_by(0.0)
            .center()
            .fill(theme.wash);
        match theme.style {
            StyleKind::Soft => box_el.radius(12.0).child(visual),
            StyleKind::Pixel => attach_flat_notched_frame(
                box_el,
                theme.wash,
                theme.line,
                theme.pixel_unit,
            )
            .child(visual),
        }
    };

    let mut head = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(12.0)
        .child(icon_badge)
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .children((!eyebrow_lbl.is_empty()).then(|| {
                    text(eyebrow_lbl)
                        .font(theme.font_eyebrow(ui_locale))
                        .color(theme.muted)
                }))
                .child(
                    text(&status_text)
                        .font(theme.font_body_strong())
                        .color(theme.ink)
                        .w_full()
                        .min_w(0.0)
                        .wrap(),
                ),
        );

    if planned > 0 {
        let mut count_pill = el()
            .shrink_by(0.0)
            .px(10.0)
            .py(4.0)
            .fill(theme.accent_wash)
            .radius(if theme.is_pixel() { 0.0 } else { 999.0 });
        if theme.is_pixel() {
            count_pill = count_pill.border(1.0, theme.accent.alpha(0.45));
        }
        head = head.child(
            count_pill.child(
                text(format!("{resolved} / {planned}"))
                    .font(theme.font_caption())
                    .color(theme.accent),
            ),
        );
    }
    body = body.child(head);

    // Sleek integrated progress bar directly below header (no nested double-bordered box).
    let frac = if planned > 0 {
        (resolved as f32 / planned as f32).clamp(0.06, 1.0)
    } else if let Some(p) = job.and_then(|j| j.progress) {
        ((p as f32) / 100.0).clamp(0.04, 1.0)
    } else if queued_position.is_some() {
        0.12
    } else {
        0.0
    };
    if frac > 0.0 || planned > 0 || queued_position.is_some() {
        body = body.child(
            ProgressBar::flex(frac, theme)
                .key("briefing-gen-progress")
                .label(&tr_or(
                    locale,
                    "Briefing generation progress",
                    "简报生成进度",
                ))
                .height(8.0)
                .build(),
        );
    }

    // Polished section checklist pills with real drawn status indicators (no `· ` text bullets).
    if plan.len() >= 2 {
        let mut plan_row = row().w_full().flex_wrap().items_center().gap(8.0);
        for (idx, item) in plan.iter().enumerate() {
            let is_ready = item.state == "ready";
            let is_failed = matches!(item.state.as_str(), "failed" | "error");
            let is_skipped = item.state == "skipped";
            let is_active = !is_ready && !is_failed && !is_skipped && idx == resolved;
            let (bg, border_opt, fg, indicator) = if is_ready {
                let c = theme.success;
                let check = canvas_with(move |_, _| {
                    Shape::with_capacity(2)
                        .view_box(12.0, 12.0)
                        .stroke_svg("M2.5 6.2 L5 8.8 L9.6 3.5", 1.8, rune::LineCap::Round, c)
                })
                .size(11.0, 11.0)
                .a11y_hidden();
                (
                    c.alpha(if theme.is_night { 0.18 } else { 0.12 }),
                    None,
                    theme.ink,
                    check,
                )
            } else if is_failed {
                let c = theme.danger;
                (
                    c.alpha(if theme.is_night { 0.20 } else { 0.12 }),
                    None,
                    c,
                    text("!").font(theme.font_caption()).color(c).a11y_hidden(),
                )
            } else if is_active {
                let dot = el()
                    .size(7.0, 7.0)
                    .fill(theme.accent)
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                    .a11y_hidden();
                (
                    theme.accent_wash,
                    Some(theme.accent.alpha(0.45)),
                    theme.ink,
                    dot,
                )
            } else {
                let ring = el()
                    .size(7.0, 7.0)
                    .border(1.2, theme.muted.alpha(0.55))
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                    .a11y_hidden();
                (theme.wash, None, theme.muted, ring)
            };
            let mut chip = row()
                .items_center()
                .gap(6.0)
                .px(10.0)
                .py(5.0)
                .fill(bg)
                .radius(if theme.is_pixel() { 0.0 } else { 999.0 });
            if let Some(bc) = border_opt {
                chip = chip.border(1.0, bc);
            } else if theme.is_pixel() {
                chip = chip.border(1.0, theme.line);
            }
            let plan_title = if item.title == "Today review" {
                tr_or(locale, "Today’s recap", "今日回顾")
            } else {
                item.title.clone()
            };
            plan_row = plan_row.child(
                chip.child(indicator).child(
                    text(plan_title)
                        .font(theme.font_caption())
                        .color(fg),
                ),
            );
        }
        body = body.child(plan_row);
    }

    if let Some(j) = job
        && let Some(rec) = j.recovery.as_deref().filter(|s| !s.trim().is_empty())
        && let Some(job_id) = j.id.clone()
    {
        let cb = on_action;
        body = body.child(
            row().w_full().child(
                TactileButton::new("waiting-recover-btn", &tr(locale, rec), theme, ui_locale)
                    .kind(ButtonKind::Primary)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        cb(
                            s,
                            BriefingAction::Recover {
                                job_id: job_id.clone(),
                            },
                        );
                    }),
            ),
        );
    }

    let mut card = SurfaceCard::new(theme)
        .key("briefing-waiting-card")
        .padding(20.0)
        .gap(12.0);
    if theme.is_pixel() {
        card = card.accent_bar(theme.accent);
    }
    card.build_with(body).w_full()
}

/// Narrow centered card shared by the queue and "nothing here yet" states.
fn waiting_card(theme: &Theme, content: El) -> El {
    col().w_full().min_w(0.0).items_center().child(
        SurfaceCard::new(theme)
            .key("briefing-waiting-card")
            .padding(24.0)
            .build_with(content.w_full().min_w(0.0).items_center())
            .w_full()
            .max_w(600.0),
    )
}

fn centered_line(raw: &str, font: rune::tok::TextStyle, color: Color) -> El {
    text(raw)
        .font(font)
        .color(color)
        .align(rune::Align::Center)
        .w_full()
        .min_w(0.0)
        .wrap()
}

/// `"You're #2 in line"` with one dot per waiting request, ours filled in.
#[allow(clippy::too_many_arguments)]
fn render_queue_card(
    position: u32,
    depth: Option<u32>,
    secretary_name: Option<&str>,
    portrait: Option<El>,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
) -> El {
    let ahead = position.saturating_sub(1);
    let waiting = depth.unwrap_or(position).max(position);
    let (heading, helper) = match locale {
        Locale::En => {
            let name = secretary_name.unwrap_or("Your secretary");
            let next = if ahead == 0 {
                format!("{name} will start yours next")
            } else {
                format!("{name} starts yours after {ahead} more")
            };
            (
                format!("You're #{position} in line"),
                format!("{waiting} waiting · {next}"),
            )
        }
        Locale::ZhCn => {
            let name = secretary_name.unwrap_or("秘书");
            let next = if ahead == 0 {
                format!("下一个就轮到你，{name}马上开始")
            } else {
                format!("前面还有 {ahead} 份，写完{name}就开始你的")
            };
            (
                format!("你排在第 {position} 位"),
                format!("共 {waiting} 份在等 · {next}"),
            )
        }
    };

    let radius = if theme.is_pixel() { 0.0 } else { 999.0 };
    let mut dots = row()
        .key("briefing-queue-dots")
        .a11y_hidden()
        .items_center()
        .gap(9.0);
    for i in 1..=waiting.min(7).max(position.min(7)) {
        let mine = i == position.min(7);
        let dot = if mine {
            el().size(13.0, 13.0).fill(theme.accent)
        } else {
            el().size(9.0, 9.0).fill(theme.control_idle())
        };
        dots = dots.child(dot.radius(radius));
    }

    let content = col()
        .gap(10.0)
        .children(portrait)
        .child(centered_line(
            &heading,
            theme.font_heading(ui_locale, 20.0),
            theme.ink,
        ))
        .child(centered_line(&helper, theme.font_body(), theme.muted))
        .child(el().pt(4.0).child(dots));
    let card = waiting_card(theme, content);
    if reduced_motion {
        card.instant_changes()
    } else {
        card
    }
}

/// Cozy invitation shown when a day has no briefing yet.
#[allow(clippy::too_many_arguments)]
fn render_empty_day_card<S: 'static>(
    kind: EditionKind,
    secretary_name: &str,
    portrait: Option<El>,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let copy = match (kind, locale) {
        (EditionKind::Gm, Locale::En) => {
            "Your morning page is still blank — shall I put it together?".to_string()
        }
        (EditionKind::Gn, Locale::En) => {
            "Your evening page is still blank — shall I put it together?".to_string()
        }
        (EditionKind::Gm, Locale::ZhCn) => "早间这一页还是空白的，要不要我帮你整理好？".to_string(),
        (EditionKind::Gn, Locale::ZhCn) => "晚间这一页还是空白的，要不要我帮你整理好？".to_string(),
    };
    let _ = (secretary_name, portrait);
    let content = col()
        .gap(14.0)
        .child(centered_line(
            &copy,
            theme.font_commentary(ui_locale),
            theme.ink,
        ))
        .child(
            TactileButton::new(
                "waiting-generate-btn",
                &tr_or(locale, "Generate briefing", "生成简报"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| on_action(s, BriefingAction::Generate { kind }))
            .min_h(44.0),
        );
    waiting_card(theme, content)
}

/// The secretary's portrait for empty and error states, so they still feel personal.
fn secretary_portrait(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    size: f32,
) -> Option<El> {
    assets.map(|reg| {
        PortraitAvatar::new(reg, state.secretary_avatar, size, theme)
            .custom_image(state.custom_avatar_profile.as_ref())
            .ring(theme.line)
            .build()
            .a11y_hidden()
    })
}

#[allow(clippy::too_many_arguments)]
fn render_error_state<S: 'static>(
    message: &str,
    kind: EditionKind,
    date: Option<String>,
    portrait: Option<El>,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let cb = on_action;
    let _ = portrait;
    let friendly_msg = if message.trim().is_empty() || message.contains("reach GoodMorning") {
        tr_or(
            locale,
            "I can't reach your briefing just now. Check your connection and we'll try again.",
            "我暂时连不上你的简报啦，检查一下网络我们再试一次。",
        )
    } else {
        message.to_string()
    };
    EmptyState::new(
        "briefing-error-state",
        &tr_or(locale, "Hmm, something hiccuped", "呀，暂时没连上"),
        &friendly_msg,
        theme,
        ui_locale,
    )
    .build(
        None,
        Some(
            TactileButton::new(
                "briefing-retry-btn",
                &tr_or(locale, "Try again", "重试"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                cb(
                    s,
                    BriefingAction::Reload {
                        kind,
                        date: date.clone(),
                    },
                );
            }),
        ),
    )
}

// ---------------------------------------------------------------------------
// Editorial Section Cards, Shared On-Screen Order, Smart Slack & Level Bento
// ---------------------------------------------------------------------------

struct BentoPlan<'a> {
    top_bands: Vec<&'a BriefingSection>,
    day_left: Vec<&'a BriefingSection>,
    day_right: Vec<&'a BriefingSection>,
    paired_day_row: bool,
    stocks_bands: Vec<&'a BriefingSection>,
    news_bands: Vec<&'a BriefingSection>,
    extras: Vec<&'a BriefingSection>,
}

impl<'a> BentoPlan<'a> {
    /// Returns all sections in exact on-screen order: top bands, left column, right column,
    /// stocks, news, extras — shared between section headers, top anchor pills, and `SectionScrollRail`.
    fn ordered(&self) -> Vec<&'a BriefingSection> {
        let mut out = Vec::with_capacity(
            self.top_bands.len()
                + self.day_left.len()
                + self.day_right.len()
                + self.stocks_bands.len()
                + self.news_bands.len()
                + self.extras.len(),
        );
        out.extend(self.top_bands.iter().copied());
        out.extend(self.day_left.iter().copied());
        out.extend(self.day_right.iter().copied());
        out.extend(self.stocks_bands.iter().copied());
        out.extend(self.news_bands.iter().copied());
        out.extend(self.extras.iter().copied());
        out
    }
}

/// Cheap content-based height estimate (in logical points) shared by `SectionScrollRail` bar
/// weights (honoring live day/project disclosure state) and smart bento column slack rebalancing.
///
/// `state: None` assumes every group is as the briefing first opened, for decisions (such as the
/// reading order) that must not change when someone folds a group.
fn estimate_section_height(section: &BriefingSection, state: Option<&BriefingViewState>) -> f32 {
    let mut est = 110.0_f32;
    if section_commentary_note(section).is_some() {
        est += 64.0;
    }
    let scope = section_scope_key(section);
    for (b_idx, block) in section.blocks.iter().enumerate() {
        let block_key = format!("sec-{scope}-blk-{b_idx}");
        est += match block {
            BriefingBlock::Weather(_) | BriefingBlock::Outlook(_) => 360.0,
            BriefingBlock::Actions(act) => act
                .days
                .iter()
                .enumerate()
                .map(|(d_idx, d)| {
                    let day_prefix = format!("{block_key}-day-{d_idx}");
                    let day_open = if d.collapsible {
                        state.is_some_and(|st| {
                            st.is_day_open(&format!("{day_prefix}-collapsible"), false)
                        })
                    } else {
                        true
                    };
                    if !day_open {
                        return 44.0;
                    }
                    let projs: f32 = d
                        .projects
                        .iter()
                        .enumerate()
                        .map(|(p_idx, p)| {
                            let proj_key = format!("{day_prefix}-proj-{p_idx}");
                            let proj_open = state.map_or(p.default_open, |st| {
                                st.is_project_open(&proj_key, p.default_open)
                            });
                            let items_h = if proj_open {
                                p.items.len() as f32 * 68.0
                            } else {
                                0.0
                            };
                            56.0 + items_h
                        })
                        .sum();
                    42.0 + projs
                })
                .sum(),
            BriefingBlock::Tasks(t) => t.items.len().max(1) as f32 * 68.0,
            BriefingBlock::Flexible(f) => f
                .days
                .iter()
                .map(|d| 36.0 + d.items.len() as f32 * 68.0)
                .sum(),
            BriefingBlock::Events(ev) => ev
                .days
                .iter()
                .map(|d| 28.0 + d.events.len() as f32 * 82.0)
                .sum(),
            BriefingBlock::Agenda(ag) => ag
                .days
                .iter()
                .map(|d| 28.0 + d.items.len() as f32 * 72.0)
                .sum(),
            BriefingBlock::Decisions(dec) => dec.items.len().max(1) as f32 * 116.0,
            BriefingBlock::Errands(err) => err.items.len().max(1) as f32 * 96.0,
            BriefingBlock::Holdings(h) => h
                .markets
                .iter()
                .map(|m| 150.0 + m.holdings.len() as f32 * 58.0)
                .sum(),
            BriefingBlock::News(nb) => 36.0 + nb.stories.len().div_ceil(2).max(1) as f32 * 130.0,
            BriefingBlock::Episodes(ep) => ep.items.len().max(1) as f32 * 116.0,
            BriefingBlock::Deals(dl) => dl.items.len().max(1) as f32 * 88.0,
            BriefingBlock::Celebration(c) => 60.0 + c.items.len() as f32 * 64.0,
            BriefingBlock::Letter(_) => 140.0,
            BriefingBlock::Paragraph(_) => 64.0,
            BriefingBlock::List(l) => l.items.len().max(1) as f32 * 28.0,
            BriefingBlock::Table(tb) => 42.0 + tb.rows.len() as f32 * 34.0,
            BriefingBlock::Unknown { .. } => 60.0,
        };
    }
    est.max(120.0)
}

fn col_est_height(heights: &[f32], gap: f32) -> f32 {
    if heights.is_empty() {
        return 0.0;
    }
    heights.iter().sum::<f32>() + gap * (heights.len().saturating_sub(1) as f32)
}

fn truncate_excerpt(raw: &str, max_chars: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let mut out: String = collapsed
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    if let Some(pos) = out.rfind(' ')
        && pos > max_chars / 2
    {
        out.truncate(pos);
    }
    out.push('…');
    out
}

/// Plain-text preview excerpt for `SectionScrollRail`: section commentary, otherwise first item title.
fn section_rail_excerpt(section: &BriefingSection) -> String {
    if let Some(note) = section_commentary_note(section) {
        return truncate_excerpt(note, 120);
    }
    for block in &section.blocks {
        let candidate: Option<&str> = match block {
            BriefingBlock::Weather(w) => w
                .cards
                .first()
                .and_then(|c| {
                    if !c.detail.trim().is_empty() {
                        Some(c.detail.as_str())
                    } else {
                        c.sub.as_deref().or(c.value.as_deref())
                    }
                })
                .filter(|s| !s.trim().is_empty()),
            BriefingBlock::Outlook(o) => Some(o.sky_text.as_str()).filter(|s| !s.trim().is_empty()),
            BriefingBlock::Actions(a) => a
                .days
                .iter()
                .flat_map(|d| d.projects.iter())
                .flat_map(|p| p.items.iter())
                .map(|i| i.title.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Tasks(t) => t
                .items
                .iter()
                .map(|i| i.title.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Flexible(f) => f
                .days
                .iter()
                .flat_map(|d| d.items.iter())
                .map(|i| i.title.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Events(e) => e
                .days
                .iter()
                .flat_map(|d| d.events.iter())
                .map(|ev| ev.title.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Agenda(a) => a
                .days
                .iter()
                .flat_map(|d| d.items.iter())
                .map(|i| i.event.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Decisions(d) => d
                .items
                .iter()
                .map(|i| i.title.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Errands(e) => e
                .items
                .iter()
                .map(|i| i.title.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Holdings(h) => h
                .markets
                .iter()
                .flat_map(|m| m.holdings.iter().map(|hl| hl.name.as_str()))
                .chain(h.markets.iter().map(|m| m.label.as_str()))
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::News(n) => n
                .stories
                .iter()
                .map(|st| st.headline.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Episodes(ep) => ep
                .items
                .iter()
                .map(|i| i.title.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Deals(dl) => dl
                .items
                .iter()
                .map(|i| i.name.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Celebration(c) => c
                .items
                .iter()
                .map(|i| i.headline.as_str())
                .find(|s| !s.trim().is_empty()),
            BriefingBlock::Letter(l) => Some(l.week.as_str()).filter(|s| !s.trim().is_empty()),
            BriefingBlock::Paragraph(p) => Some(p.text.as_str()).filter(|s| !s.trim().is_empty()),
            BriefingBlock::List(l) => l.items.first().map(String::as_str),
            BriefingBlock::Table(tb) => tb.columns.first().map(String::as_str),
            BriefingBlock::Unknown { .. } => None,
        };
        if let Some(txt) = candidate {
            return truncate_excerpt(txt, 120);
        }
    }
    String::new()
}

fn build_section_rail_items(
    ordered_sections: &[&BriefingSection],
    state: &BriefingViewState,
    kind: EditionKind,
    locale: Locale,
    theme: &Theme,
) -> Vec<SectionRailItem> {
    ordered_sections
        .iter()
        .enumerate()
        .map(|(pos, sec)| {
            let title = localize_section_title(sec, kind, locale, true);
            let eyebrow = match (locale, kind.is_night()) {
                (Locale::En, false) => "MORNING EDITION",
                (Locale::En, true) => "EVENING EDITION",
                (Locale::ZhCn, false) => "早间版",
                (Locale::ZhCn, true) => "晚间版",
            };
            let (desk_icon, _) = section_icon_spec(sec, theme);
            let excerpt = section_rail_excerpt(sec);
            let mut item =
                SectionRailItem::new(pos, format!("briefing-section-{}", sec.index), title)
                    .eyebrow(eyebrow)
                    .icon(desk_icon)
                    .weight(estimate_section_height(sec, Some(state)));
            item.number_label = String::new();
            if !excerpt.is_empty() {
                item = item.excerpt(excerpt);
            }
            item
        })
        .collect()
}

fn bento_top_order(section: &BriefingSection) -> Option<usize> {
    match section.section_type.as_str() {
        "celebration" => Some(0),
        "weather" => Some(1),
        _ if section.layout_hint == SectionLayoutHint::Band => Some(2),
        _ => None,
    }
}

fn bento_morning_rank(section_type: &str) -> usize {
    match section_type {
        "schedule" | "tomorrow" => 2,
        "attention" | "reminders" | "notes" | "decisions" => 3,
        "today" | "tasks" | "must-do" | "nice-to-do" | "still-open" => 4,
        _ => 6,
    }
}

fn bento_night_left_rank(section_type: &str) -> Option<usize> {
    match section_type {
        "today" => Some(0),
        "schedule" => Some(1),
        "tomorrow" => Some(2),
        _ => None,
    }
}

fn bento_night_right_rank(section_type: &str) -> Option<usize> {
    match section_type {
        "tasks" => Some(0),
        "must-do" => Some(1),
        "nice-to-do" => Some(2),
        "still-open" => Some(3),
        "attention" => Some(4),
        "reminders" => Some(5),
        "notes" => Some(6),
        "decisions" => Some(7),
        _ => None,
    }
}

fn plan_bento_sections<'a>(
    sections: &'a [BriefingSection],
    two_col: bool,
    is_night: bool,
) -> BentoPlan<'a> {
    // One gap for every window size, so phones and desktops always settle on the same order.
    let gap = 20.0;
    let mut top_bands: Vec<(usize, usize, &'a BriefingSection)> = Vec::new();
    let mut day_left_ranked: Vec<(usize, usize, &'a BriefingSection)> = Vec::new();
    let mut day_right_ranked: Vec<(usize, usize, &'a BriefingSection)> = Vec::new();
    let mut stocks_bands: Vec<&'a BriefingSection> = Vec::new();
    let mut news_bands: Vec<&'a BriefingSection> = Vec::new();
    let mut extras: Vec<&'a BriefingSection> = Vec::new();

    for (index, section) in sections.iter().enumerate() {
        let st = section.section_type.as_str();
        if let Some(order) = bento_top_order(section) {
            top_bands.push((order, index, section));
        } else if st == "stocks" {
            stocks_bands.push(section);
        } else if st == "news" {
            news_bands.push(section);
        } else if is_night {
            if let Some(rank) = bento_night_left_rank(st) {
                day_left_ranked.push((rank, index, section));
            } else if let Some(rank) = bento_night_right_rank(st) {
                day_right_ranked.push((rank, index, section));
            } else {
                extras.push(section);
            }
        } else {
            match st {
                "tasks" | "must-do" | "nice-to-do" | "still-open" | "today" => {
                    day_left_ranked.push((bento_morning_rank(st), index, section));
                }
                "schedule" | "tomorrow" | "attention" | "reminders" | "notes" | "decisions" => {
                    day_right_ranked.push((bento_morning_rank(st), index, section));
                }
                _ => extras.push(section),
            }
        }
    }

    top_bands.sort_by_key(|(order, index, _)| (*order, *index));
    day_left_ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
    day_right_ranked.sort_by_key(|(rank, index, _)| (*rank, *index));

    let mut day_left: Vec<&'a BriefingSection> =
        day_left_ranked.into_iter().map(|(_, _, s)| s).collect();
    let mut day_right: Vec<&'a BriefingSection> =
        day_right_ranked.into_iter().map(|(_, _, s)| s).collect();

    // Smart slack rebalancing (§2.4): if one column has a single short card and the other is over
    // 1.6x its estimated height, move the lowest-ranked card from the tall column to the short one.
    // If neither fits without leaving a card more than a third empty, drop to full-width cards.
    let mut paired_day_row = !day_left.is_empty() && !day_right.is_empty();
    if paired_day_row {
        let mut left_heights: Vec<f32> = day_left
            .iter()
            .map(|s| estimate_section_height(s, None))
            .collect();
        let mut right_heights: Vec<f32> = day_right
            .iter()
            .map(|s| estimate_section_height(s, None))
            .collect();
        let lh = col_est_height(&left_heights, gap);
        let rh = col_est_height(&right_heights, gap);
        let left_single_short = day_left.len() == 1 && rh > lh * 1.6;
        let right_single_short = day_right.len() == 1 && lh > rh * 1.6;

        if left_single_short {
            if day_right.len() >= 2 {
                let moved = day_right.pop().expect("len >= 2");
                let moved_h = right_heights.pop().expect("len >= 2");
                day_left.push(moved);
                left_heights.push(moved_h);
                let new_lh = col_est_height(&left_heights, gap);
                let new_rh = col_est_height(&right_heights, gap);
                if new_lh.max(new_rh) > new_lh.min(new_rh) * 1.5 {
                    let back = day_left.pop().expect("just pushed");
                    day_right.push(back);
                    paired_day_row = false;
                }
            } else {
                paired_day_row = false;
            }
        } else if right_single_short {
            if day_left.len() >= 2 {
                let moved = day_left.pop().expect("len >= 2");
                let moved_h = left_heights.pop().expect("len >= 2");
                day_right.push(moved);
                right_heights.push(moved_h);
                let new_lh = col_est_height(&left_heights, gap);
                let new_rh = col_est_height(&right_heights, gap);
                if new_lh.max(new_rh) > new_lh.min(new_rh) * 1.5 {
                    let back = day_right.pop().expect("just pushed");
                    day_left.push(back);
                    paired_day_row = false;
                }
            } else {
                paired_day_row = false;
            }
        }
    }

    // One column reads in the same order as the desktop grid, after any rebalancing above.
    if !two_col {
        let mut ordered: Vec<&'a BriefingSection> =
            top_bands.into_iter().map(|(_, _, s)| s).collect();
        for group in [day_left, day_right, stocks_bands, news_bands, extras] {
            ordered.extend(group);
        }
        return BentoPlan {
            top_bands: ordered,
            day_left: Vec::new(),
            day_right: Vec::new(),
            paired_day_row: false,
            stocks_bands: Vec::new(),
            news_bands: Vec::new(),
            extras: Vec::new(),
        };
    }

    BentoPlan {
        top_bands: top_bands.into_iter().map(|(_, _, s)| s).collect(),
        day_left,
        day_right,
        paired_day_row,
        stocks_bands,
        news_bands,
        extras,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_single_section_card<S: 'static>(
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    paired: bool,
    stretch: bool,
    wide_weather: bool,
    doc_inner_w: f32,
    reduced_motion: bool,
    progressive: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let sec_key = format!("briefing-section-{}", section.index);
    let scope = section_scope_key(section);

    let (header_icon, tint, icon_fill, icon_border) =
        resolve_section_header_icon(section, assets, theme, !is_desktop);

    let mut sub_parts: Vec<String> = Vec::new();
    if let Some(date_human) = section
        .title_date_human
        .as_deref()
        .filter(|d| !d.trim().is_empty())
    {
        sub_parts.push(date_human.to_string());
    }
    let effective_open_count = if section.section_type == "tasks" && state.edition_kind().is_night()
    {
        let visible_open: usize = section
            .blocks
            .iter()
            .map(|b| match b {
                BriefingBlock::Actions(ab) => ab
                    .days
                    .iter()
                    .filter(|d| !d.collapsible)
                    .flat_map(|d| &d.projects)
                    .flat_map(|p| &p.items)
                    .filter(|i| {
                        !i.done
                            && !i.heads_up
                            && matches!(i.status.as_str(), "open" | "partial")
                    })
                    .count(),
                BriefingBlock::Tasks(tb) => tb
                    .items
                    .iter()
                    .filter(|i| {
                        !i.done
                            && !i.heads_up
                            && matches!(i.status.as_str(), "open" | "partial")
                    })
                    .count(),
                _ => 0,
            })
            .sum();
        visible_open.max(section.open_count)
    } else {
        section.open_count
    };
    let effective_open_label = if effective_open_count > section.open_count {
        match locale {
            Locale::En => format!("{effective_open_count} open"),
            Locale::ZhCn => format!("{effective_open_count} 项待办"),
        }
    } else {
        section.open_count_label.clone()
    };
    let badge_lbl = localize_open_count(locale, effective_open_count, &effective_open_label);
    // The evening recap reports what got done; every other section how much is still open.
    let recap = (section.section_type == "today" && state.edition_kind().is_night())
        .then(|| TaskTally::of(section))
        .filter(|tally| tally.total() > 0);
    let status_lbl = recap
        .as_ref()
        .map_or(badge_lbl, |tally| tally.label(locale));
    let sub_joined = sub_parts.join(" · ");

    let display_title = localize_section_title(section, state.edition_kind(), locale, false);
    let mut header_builder =
        EditorialSectionHeader::new("", &display_title, header_icon, theme, ui_locale)
            .tint(tint)
            .compact(!is_desktop);
    if let Some(fill) = icon_fill {
        header_builder = header_builder.icon_fill(fill);
    }
    if let Some(border) = icon_border {
        header_builder = header_builder.icon_border(border);
    }
    if !sub_joined.is_empty() {
        header_builder = header_builder.subtitle(&sub_joined);
    }
    if !status_lbl.is_empty() {
        header_builder = header_builder.status(&status_lbl);
    }

    let card_pad = if !is_desktop {
        16.0
    } else if paired {
        24.0
    } else {
        28.0
    };
    let card_outer_w = if paired {
        ((doc_inner_w - 20.0) * 0.5).max(200.0)
    } else {
        doc_inner_w
    };
    let available_w = (card_outer_w - card_pad * 2.0).max(180.0);

    let body = render_section_blocks_inner(
        section,
        state,
        assets,
        theme,
        is_desktop,
        paired,
        wide_weather,
        available_w,
        false,
        reduced_motion,
        lens,
        on_action,
    );

    let body_wrap = col().key("bento-body").w_full().min_w(0.0).child(body);

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 18.0 } else { 12.0 })
        .child(header_builder.build())
        .children(recap.map(|tally| tally.progress_strip(theme)))
        .child(body_wrap);
    if let Some(note) = section_commentary_note(section) {
        let note_key = format!("sec-{scope}-note");
        let av = assets.map(|reg| {
            PortraitAvatar::new(reg, state.secretary_avatar, 24.0, theme)
                .custom_image(state.custom_avatar_profile.as_ref())
                .ring(theme.line)
                .build()
                .a11y_hidden()
        });
        let mut builder = CommentaryNote::new(note, theme, ui_locale).key(&note_key);
        if let Some(portrait) = av {
            builder = builder.avatar(portrait);
        }
        content = content.child(builder.build());
    }

    let mut card = SurfaceCard::new(theme)
        .key(&sec_key)
        .padding(card_pad)
        .gap(12.0)
        .stretch(stretch)
        .build_with(content)
        .w_full();
    if stretch {
        card = card.grow(1.0);
    }

    if progressive && !theme.cpu_painter {
        card = card.transition(motion::inline_reveal(reduced_motion));
        if !reduced_motion {
            card = card.animated_changes();
        }
    }
    card
}

#[allow(clippy::too_many_arguments)]
fn render_bento_sections<S: 'static>(
    plan: &BentoPlan<'_>,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    wide_weather: bool,
    doc_inner_w: f32,
    gap: f32,
    reduced_motion: bool,
    progressive: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut grid = col()
        .key("briefing-bento-grid")
        .w_full()
        .min_w(0.0)
        .gap(gap);

    let render_card = |section: &BriefingSection, paired: bool, stretch: bool| {
        render_single_section_card(
            section,
            state,
            assets,
            theme,
            is_desktop,
            paired,
            stretch,
            wide_weather,
            doc_inner_w,
            reduced_motion,
            progressive,
            lens.clone(),
            on_action.clone(),
        )
    };

    // Band 1: Full-width weather, celebrations, and explicit Band sections (or all sections on 1-col).
    for section in &plan.top_bands {
        grid = grid.child(render_card(section, false, false));
    }

    // Band 2: Paired 2-column Day Row — stretch the final card of each column so both columns
    // finish flush at the bottom while keeping CommentaryNote snug below body_wrap (zero void).
    if plan.paired_day_row {
        let left_len = plan.day_left.len();
        let mut left_col = col().w(0.0).grow(1.0).min_w(0.0).gap(gap);
        for (idx, section) in plan.day_left.iter().enumerate() {
            left_col = left_col.child(render_card(section, true, idx + 1 == left_len));
        }
        let right_len = plan.day_right.len();
        let mut right_col = col().w(0.0).grow(1.0).min_w(0.0).gap(gap);
        for (idx, section) in plan.day_right.iter().enumerate() {
            right_col = right_col.child(render_card(section, true, idx + 1 == right_len));
        }
        grid = grid.child(
            row()
                .key("briefing-bento-day-row")
                .w_full()
                .min_w(0.0)
                .gap(gap)
                .child(left_col)
                .child(right_col),
        );
    } else {
        for section in plan.day_left.iter().chain(plan.day_right.iter()) {
            grid = grid.child(render_card(section, false, false));
        }
    }

    // Band 3 & 4: Stocks and News each get their own full-width band.
    for section in plan.stocks_bands.iter().chain(plan.news_bands.iter()) {
        grid = grid.child(render_card(section, false, false));
    }

    // Band 5: Extras (episodes/anime, deals/games, letter/letters, custom) full-width.
    for section in &plan.extras {
        grid = grid.child(render_card(section, false, false));
    }

    grid
}

// ---------------------------------------------------------------------------
// Mobile-Only Section Picker DrawerSheet
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_section_picker_drawer<S: 'static>(
    ordered_sections: &[&BriefingSection],
    state: &BriefingViewState,
    theme: &Theme,
    viewport_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let total = ordered_sections.len().max(1);
    let active_pos = state.section_rail.active_index();

    let mut list = col().w_full().min_w(0.0).gap(6.0);
    for (pos, sec) in ordered_sections.iter().enumerate() {
        let is_current = active_pos == pos;
        let sec_idx = sec.index;
        let l_jump = lens.clone();
        let cb_jump = on_action.clone();
        let rail_jump = state.section_rail.clone();
        let frac = if total <= 1 {
            1.0
        } else {
            pos as f32 / (total - 1) as f32
        };

        let sec_title = localize_section_title(sec, state.edition_kind(), locale, true);
        let btn = TactileButton::new(
            &format!("section-picker-item-{sec_idx}"),
            &sec_title,
            theme,
            ui_locale,
        )
        .kind(ButtonKind::Secondary)
        .active(is_current)
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| {
            let st = l_jump(s);
            st.current_section = sec_idx;
            st.section_picker_open = false;
            st.set_scroll_progress(frac, viewport_w);
            cb_jump(s, BriefingAction::CloseSectionPicker);
            cb_jump(s, BriefingAction::ScrollToSection(sec_idx));
        })
        .w_full()
        .checked(is_current)
        .chain_on_press(move |_s: &mut S, tx: &mut rune::Tx| {
            rail_jump.jump_to(pos, tx);
        });

        list = list.child(btn);
    }

    let scroll_list = ThemedScrollPane::new("section-picker-scroll", theme)
        .max_h(360.0)
        .reduced_motion(reduced_motion)
        .build(list);

    let l_close = lens;
    let cb_close = on_action;
    DrawerSheet::new(
        "briefing-section-picker-drawer",
        &tr_or(locale, "Jump to section", "跳转到章节"),
        theme,
        ui_locale,
    )
    // Opened from the "All" pill at the top of the page, otherwise from the floating button.
    .focus_return(if state.reading_progress <= 0.08 && total > 5 {
        "briefing-all-sections-btn"
    } else {
        "briefing-mobile-sections-fab"
    })
    .max_w(440.0)
    .reduced_motion(reduced_motion)
    .build(
        move |s: &mut S| {
            l_close(s).section_picker_open = false;
            cb_close(s, BriefingAction::CloseSectionPicker);
        },
        scroll_list,
    )
}

fn briefing_is_rainy(sections: &[BriefingSection]) -> bool {
    sections.iter().any(|sec| {
        sec.blocks.iter().any(|b| match b {
            BriefingBlock::Weather(wb) => wb.hourly.as_ref().is_some_and(|h| {
                h.points.iter().any(|p| p.precip_prob_pct >= 60.0)
            }),
            BriefingBlock::Outlook(ob) => ob.hourly.as_ref().is_some_and(|h| {
                h.points.iter().any(|p| p.precip_prob_pct >= 60.0)
            }),
            _ => false,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(index: usize, section_type: &str, lines: usize) -> BriefingSection {
        let blocks: Vec<_> = (0..lines)
            .map(|i| serde_json::json!({"type": "paragraph", "v": 1, "text": format!("Line {i}")}))
            .collect();
        serde_json::from_value(serde_json::json!({
            "index": index,
            "number": index + 1,
            "id": format!("section-{index}"),
            "type": section_type,
            "title": section_type,
            "blocks": blocks,
        }))
        .expect("section")
    }

    /// A short Tasks card beside a tall Schedule pulls Reminders into the left column on desktop.
    /// Phones must number and stack the cards in that same order.
    #[test]
    fn phones_and_desktops_order_sections_the_same_way() {
        for (tasks, schedule, reminders) in [(1, 6, 2), (1, 4, 4), (6, 1, 1), (3, 3, 3)] {
            let sections = [
                section(0, "weather", 1),
                section(1, "tasks", tasks),
                section(2, "schedule", schedule),
                section(3, "reminders", reminders),
                section(4, "news", 2),
            ];
            for is_night in [false, true] {
                let order = |two_col| -> Vec<usize> {
                    plan_bento_sections(&sections, two_col, is_night)
                        .ordered()
                        .iter()
                        .map(|s| s.index)
                        .collect()
                };
                assert_eq!(order(true), order(false), "{tasks}/{schedule}/{reminders}");
            }
        }
        let sections = [
            section(0, "tasks", 1),
            section(1, "schedule", 4),
            section(2, "reminders", 2),
        ];
        let order: Vec<usize> = plan_bento_sections(&sections, false, false)
            .ordered()
            .iter()
            .map(|s| s.index)
            .collect();
        assert_eq!(
            order,
            [0, 2, 1],
            "Reminders should move under the short Tasks card"
        );
    }

    #[test]
    fn phone_headline_fits_column_width_with_long_word() {
        let theme = Theme::resolve(
            StyleKind::Soft,
            gm_ui::theme::DayScheme::Warm,
            gm_ui::theme::NightScheme::Starry,
            true,
        );
        let headline = bind_headline_tail("Tomorrow’s 09:30 transcriptomics sync");
        assert!(
            !headline.contains("transcriptomics\u{a0}sync"),
            "long final pair should remain breakable: {headline:?}"
        );
        let headline_w = 390.0 - 32.0 - 92.0 - PHONE_EMBLEM_W - 2.0 * PHONE_HERO_GAP;
        let sz = phone_headline_size(
            &headline,
            27.0,
            headline_w,
            &theme,
            gm_ui::theme::Locale::En,
        );
        let avail_w = headline_w - 2.0 * (8.0 + theme.pixel_unit);
        let style = theme.font_display(gm_ui::theme::Locale::En, sz);
        let lines = rune::text::measure_line_metrics(&headline, style, Some(avail_w));
        for line in &lines {
            let slice = &headline[line.range.clone()];
            let w = rune::text::measure(slice, &[], style, None).0;
            assert!(
                w <= avail_w + 0.5,
                "line {slice:?} width {w} exceeded {avail_w} at {sz}pt"
            );
        }
    }

    #[test]
    fn chinese_phone_headlines_break_at_spaces_without_orphans() {
        for (raw, expected, is_night) in [
            ("14:00 组会进展汇报", "14:00\n组会进展汇报", false),
            ("明早 09:30 细胞实验复盘", "明早 09:30\n细胞实验复盘", true),
        ] {
            let theme = Theme::resolve(
                StyleKind::Pixel,
                gm_ui::theme::DayScheme::Picnic,
                gm_ui::theme::NightScheme::Starry,
                is_night,
            );
            let headline_w = 390.0 - 32.0 - 92.0 - PHONE_EMBLEM_W - 2.0 * PHONE_HERO_GAP;
            let (formatted, sz) = format_phone_headline(
                raw,
                27.0,
                headline_w,
                &theme,
                gm_ui::theme::Locale::Zh,
            );
            assert_eq!(formatted, expected, "unexpected break for {raw:?}");
            let avail_w = headline_w - 2.0 * (8.0 + theme.pixel_unit);
            let style = theme.font_display(gm_ui::theme::Locale::Zh, sz);
            let lines = rune::text::measure_line_metrics(&formatted, style, Some(avail_w));
            assert!(lines.len() <= 2, "{raw:?} wrapped to {} lines at {sz}pt", lines.len());
            for line in &lines {
                let slice = &formatted[line.range.clone()];
                let w = rune::text::measure(slice, &[], style, None).0;
                assert!(
                    w <= avail_w + 0.5,
                    "line {slice:?} width {w} exceeded {avail_w} at {sz}pt"
                );
                assert!(
                    slice.trim().chars().count() >= 2,
                    "orphan line {slice:?} for {raw:?}"
                );
            }
        }
        for (raw, is_night) in [
            ("下午 14:00 要开组会汇报进展", false),
            ("明早 9:30 要开细胞实验复盘会", true),
            ("14:00 开组会进展汇报", false),
            ("明早 9:30 开细胞实验复盘会", false),
        ] {
            let theme = Theme::resolve(
                StyleKind::Pixel,
                gm_ui::theme::DayScheme::Picnic,
                gm_ui::theme::NightScheme::Starry,
                is_night,
            );
            let headline_w = 390.0 - 32.0 - 92.0 - PHONE_EMBLEM_W - 2.0 * PHONE_HERO_GAP;
            let (formatted, sz) = format_phone_headline(
                raw,
                27.0,
                headline_w,
                &theme,
                gm_ui::theme::Locale::Zh,
            );
            let backing = if theme.needs_scenic_text_backing() {
                2.0 * (8.0 + theme.pixel_unit)
            } else {
                0.0
            };
            let avail_w = headline_w - backing;
            let style = theme.font_display(gm_ui::theme::Locale::Zh, sz);
            let lines = rune::text::measure_line_metrics(&formatted, style, Some(avail_w));
            assert!(
                lines.len() <= 2,
                "{raw:?} wrapped to {} lines ({formatted:?}) at {sz}pt",
                lines.len()
            );
            for line in &lines {
                let slice = &formatted[line.range.clone()];
                let w = rune::text::measure(slice, &[], style, None).0;
                assert!(
                    w <= avail_w + 0.5,
                    "line {slice:?} width {w} exceeded {avail_w} at {sz}pt"
                );
                assert!(
                    slice.trim().chars().count() >= 2,
                    "orphan line {slice:?} for {raw:?}"
                );
            }
        }
    }

    #[test]
    fn bind_headline_tail_binds_dash_to_preceding_word() {
        let out = bind_headline_tail("Unhealthy air today — go easy outdoors");
        assert!(
            out.contains("today\u{a0}— "),
            "expected NBSP before em-dash, got {out:?}"
        );
        assert!(
            !out.contains(" —"),
            "unexpected breaking space before em-dash in {out:?}"
        );
    }
}
