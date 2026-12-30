//! Bordered project containers and individual rounded task cards matching `v0.22` (`assets/readme/tasks.png`).

use gm_core::appearance::Locale;
use gm_core::briefing::{
    ActionDayGroup, ActionItem, ActionProjectGroup, ActionsBlock, BriefingSection, FlexibleBlock,
    TaskBlockItem, TasksBlock,
};
use gm_ui::assets::AssetRegistry;
use gm_ui::motion;
use gm_ui::theme::{FAMILY_SANS, Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    TaskCheckMarker, TaskMarkerStatus, accent_pill, attach_flat_notched_frame, disclosure_chevron,
};
use rune::a11y::Action as A11yAction;
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, col, el, row, text};

use crate::state::{BriefingViewState, tr, tr_args, tr_or};

// ---------------------------------------------------------------------------
// Localization & deduplication helpers (self-contained)
// ---------------------------------------------------------------------------

/// Localizes common server-emitted day headers (`"Today"`, `"Tomorrow"`, `"To be scheduled"`).
fn localize_day_label(locale: Locale, raw: &str) -> String {
    match raw.trim() {
        "Today" => tr_or(locale, "Today", "今天"),
        "Tomorrow" => tr_or(locale, "Tomorrow", "明天"),
        "To be scheduled" => tr_or(locale, "To be scheduled", "待安排"),
        "Upcoming" => tr_or(locale, "Upcoming", "即将到来"),
        other => tr(locale, other),
    }
}

/// Localizes group `shared_due` labels like `"Due: Mon, Oct 12"` in `zh-CN`.
fn localize_due_label(locale: Locale, raw: &str) -> String {
    if locale == Locale::En {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("Due: ") {
        tr_args(locale, "Due: {date}", &[("date", rest)])
    } else if let Some(rest) = raw.strip_prefix("Soft target: ") {
        tr_args(locale, "Soft target: {date}", &[("date", rest)])
    } else {
        tr(locale, raw)
    }
}

/// Case-insensitive whole-token substring search ensuring neither boundary joins another ASCII
/// alphanumeric character (so `"Oct 1"` does NOT match `"Oct 12"`).
fn contains_bounded_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let hay_lc = haystack.to_ascii_lowercase();
    let ndl_lc = needle.to_ascii_lowercase();
    contains_bounded_token_lc(&hay_lc, &ndl_lc)
}

/// Whole-token substring search over already-lowercased strings ensuring neither boundary joins
/// another ASCII alphanumeric character (so `"oct 1"` does NOT match `"oct 12"`).
fn contains_bounded_token_lc(hay_lc: &str, ndl_lc: &str) -> bool {
    if ndl_lc.is_empty() || hay_lc.len() < ndl_lc.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = hay_lc[start..].find(ndl_lc) {
        let idx = start + rel;
        let end = idx + ndl_lc.len();
        let before_ok = hay_lc[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let after_ok = hay_lc[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// Returns true if `haystack` (e.g. `shared_due` or `item.detail`) already displays `due_date`
/// (`"2026-10-12"` in ISO, `"Oct 12"`, or `"10月12日"` form).
pub(crate) fn text_already_mentions_date(haystack: &str, due_date: &str) -> bool {
    use std::fmt::Write;

    let text = haystack.trim();
    let due = due_date.trim();
    if text.is_empty() || due.is_empty() {
        return false;
    }
    let hay_lc = text.to_ascii_lowercase();
    let mut buf = String::with_capacity(24);
    buf.push_str(due);
    buf.make_ascii_lowercase();
    if contains_bounded_token_lc(&hay_lc, &buf) {
        return true;
    }
    let mut parts = due.split('-');
    if let (Some(_year), Some(month_padded), Some(day_padded), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    {
        let month_num = month_padded.trim_start_matches('0');
        let day_num = day_padded.trim_start_matches('0');
        let (month_abbr, month_full) = match month_padded {
            "01" => ("jan", "january"),
            "02" => ("feb", "february"),
            "03" => ("mar", "march"),
            "04" => ("apr", "april"),
            "05" => ("may", "may"),
            "06" => ("jun", "june"),
            "07" => ("jul", "july"),
            "08" => ("aug", "august"),
            "09" => ("sep", "september"),
            "10" => ("oct", "october"),
            "11" => ("nov", "november"),
            "12" => ("dec", "december"),
            _ => ("", ""),
        };
        let mut check_en = |a: &str, sep: &str, b: &str| -> bool {
            buf.clear();
            let _ = write!(buf, "{a}{sep}{b}");
            contains_bounded_token_lc(&hay_lc, &buf)
        };
        if !month_abbr.is_empty() && !day_num.is_empty() {
            let same_day = day_num == day_padded;
            if check_en(month_abbr, " ", day_num)
                || (!same_day && check_en(month_abbr, " ", day_padded))
                || check_en(month_abbr, ". ", day_num)
                || (!same_day && check_en(month_abbr, ". ", day_padded))
                || check_en(month_full, " ", day_num)
                || (!same_day && check_en(month_full, " ", day_padded))
                || check_en(day_num, " ", month_abbr)
                || (!same_day && check_en(day_padded, " ", month_abbr))
                || check_en(day_num, " ", month_full)
                || (!same_day && check_en(day_padded, " ", month_full))
                || check_en(month_num, "/", day_num)
                || ((month_num != month_padded || !same_day)
                    && check_en(month_padded, "/", day_padded))
            {
                return true;
            }
        }
        if !month_num.is_empty() && !day_num.is_empty() {
            let mut check_zh = |m: &str, d: &str, suffix: &str| -> bool {
                buf.clear();
                let _ = write!(buf, "{m}月{d}{suffix}");
                text.contains(buf.as_str())
            };
            let padded_diff = month_num != month_padded || day_num != day_padded;
            if check_zh(month_num, day_num, "日")
                || (padded_diff && check_zh(month_padded, day_padded, "日"))
                || check_zh(month_num, day_num, "号")
                || (padded_diff && check_zh(month_padded, day_padded, "号"))
            {
                return true;
            }
        }
    }
    false
}

/// Returns true when an internal day banner (e.g. `"Today"` / `"今天"`) duplicates the enclosing
/// section heading (e.g. section `"Today"` / `"今日"`).
fn day_banner_duplicates_section(day_label: &str, section: &BriefingSection) -> bool {
    let day_norm = day_label.trim();
    if day_norm.is_empty() {
        return false;
    }
    let is_today_day = is_today_label(day_norm);
    let is_today_sec = section.section_type == "today"
        || section.title_base.trim().eq_ignore_ascii_case("today")
        || section.title.trim().eq_ignore_ascii_case("today")
        || section.title_base.trim() == "今天"
        || section.title_base.trim() == "今日";
    if is_today_day && is_today_sec {
        return true;
    }
    day_norm.eq_ignore_ascii_case(section.title_base.trim())
        || day_norm.eq_ignore_ascii_case(section.title.trim())
}

fn task_marker_status(status: &str, done: bool) -> (TaskMarkerStatus, bool) {
    if done || status == "done" {
        (TaskMarkerStatus::Done, true)
    } else if status == "partial" {
        (TaskMarkerStatus::Partial, false)
    } else if status == "blocked" {
        (TaskMarkerStatus::Blocked, false)
    } else {
        (TaskMarkerStatus::Open, false)
    }
}

/// Strips trailing or standalone `· Optional` / `· Flexible` / `· Heads-up` tags (EN & zh-CN)
/// from a detail string when they are already displayed as quiet pills on the task header row,
/// preventing duplicate labels like `"Optional"` + `"A short walk. · Optional"`.
fn strip_duplicate_flag_segments(
    detail: &str,
    optional: bool,
    flexible: bool,
    heads_up: bool,
) -> String {
    let trimmed = detail.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in trimmed.split('·') {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        let is_dup_optional = optional && (s.eq_ignore_ascii_case("optional") || s == "可选");
        let is_dup_flexible = flexible && (s.eq_ignore_ascii_case("flexible") || s == "灵活");
        let is_dup_heads_up = heads_up
            && (s.eq_ignore_ascii_case("heads-up")
                || s.eq_ignore_ascii_case("heads up")
                || s == "提前提醒");
        if is_dup_optional || is_dup_flexible || is_dup_heads_up {
            continue;
        }
        parts.push(s);
    }
    parts.join(" · ")
}

/// Returns true if `detail` already contains the tag text outside a `·`-delimited flag segment
/// (for instance inside prose like `"This walk is optional."`).
fn detail_mentions_flag(detail: &str, en_token: &str, zh_token: &str) -> bool {
    contains_bounded_token(detail, en_token) || detail.contains(zh_token)
}

/// Renders a quiet rounded pill tag (used for project count, `Optional`, `Flexible`, `Heads-up`).
fn render_quiet_pill(label: &str, theme: &Theme) -> El {
    let ink = if theme.is_night {
        theme.ink.alpha(0.78)
    } else {
        theme.muted
    };
    let pill = el()
        .px(8.0)
        .py(2.0)
        .fill(theme.wash)
        .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
        .child(text(label).font(theme.font_caption()).color(ink));
    if theme.is_pixel() {
        pill.border(1.0, theme.line)
    } else {
        pill.border(1.0, theme.line_strong())
    }
}

/// Styles an empty container as either a Soft bordered rounded card or a Pixel flat notched frame.
/// Always attach the frame BEFORE adding children because Pixel frame layers paint in child order.
fn framed_box(base: El, fill: Color, line: Color, radius: f32, theme: &Theme) -> El {
    match theme.style {
        StyleKind::Soft => base.fill(fill).border(1.0, line).radius(radius),
        StyleKind::Pixel => attach_flat_notched_frame(base, fill, line, theme.pixel_unit),
    }
}

// ---------------------------------------------------------------------------
// Public renderers (signatures match `blocks.rs`)
// ---------------------------------------------------------------------------

/// Renders a calm rounded day banner (`Today — Tuesday, October 13`).
fn render_day_banner(label: &str, theme: &Theme) -> El {
    let base = el().w_full().min_w(0.0).px(16.0).py(10.0);
    let container = match theme.style {
        StyleKind::Soft => base.fill(theme.wash).radius(10.0),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.px(16.0 + theme.pixel_unit).py(10.0 + theme.pixel_unit),
            theme.wash,
            theme.line,
            theme.pixel_unit,
        ),
    };
    container.child(
        text(label)
            .w_full()
            .min_w(0.0)
            .font(theme.font_body_strong())
            .color(theme.ink)
            .wrap(),
    )
}

fn is_today_label(label: &str) -> bool {
    let norm = label.trim();
    norm.eq_ignore_ascii_case("today") || norm == "今天" || norm == "今日"
}

fn is_tomorrow_label(label: &str) -> bool {
    let norm = label.trim();
    norm.eq_ignore_ascii_case("tomorrow") || norm == "明天"
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 30,
    }
}

/// Advances an ISO `YYYY-MM-DD` date string by one calendar day.
fn next_iso_date(raw: &str) -> Option<String> {
    let mut parts = raw.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    let (ny, nm, nd) = if d < days_in_month(y, m) {
        (y, m, d + 1)
    } else if m < 12 {
        (y, m + 1, 1)
    } else {
        (y + 1, 1, 1)
    };
    Some(format!("{ny:04}-{nm:02}-{nd:02}"))
}

fn is_overdue_label(label: &str) -> bool {
    let norm = label.trim();
    norm.get(..10)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("still open"))
        || norm.starts_with("尚未完成")
}

fn day_priority(day: &ActionDayGroup, state_date: &str, tomorrow_date: Option<&str>) -> u8 {
    let d = day.date.trim();
    if is_today_label(&day.label) || (!state_date.is_empty() && !d.is_empty() && d == state_date) {
        0
    } else if (!state_date.is_empty() && !d.is_empty() && d < state_date)
        || is_overdue_label(&day.label)
    {
        1
    } else if is_tomorrow_label(&day.label)
        || tomorrow_date.is_some_and(|t| !d.is_empty() && d == t)
    {
        2
    } else if !d.is_empty() {
        3
    } else {
        4
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_actions_block<S: 'static>(
    key_prefix: &str,
    block: &ActionsBlock,
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let state_date = state.date().trim();
    let tomorrow_date = next_iso_date(state_date);
    let mut ordered: Vec<(usize, u8, &ActionDayGroup)> = block
        .days
        .iter()
        .enumerate()
        .map(|(orig_idx, day)| {
            let prio = day_priority(day, state_date, tomorrow_date.as_deref());
            (orig_idx, prio, day)
        })
        .collect();
    ordered.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.2.date.trim().cmp(b.2.date.trim()))
            .then_with(|| a.0.cmp(&b.0))
    });

    let multi_day = ordered.len() >= 2;
    let mut stack =
        col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .gap(if multi_day { 16.0 } else { 14.0 });
    for (orig_idx, prio, day) in ordered {
        stack = stack.child(render_action_day(
            &format!("{key_prefix}-day-{orig_idx}"),
            day,
            prio,
            multi_day,
            section,
            state,
            assets,
            theme,
            is_desktop,
            reduced_motion,
            lens.clone(),
        ));
    }
    stack
}

/// Renders a quiet semantic pill inside a multi-day Tasks header band (e.g. `Still open`,
/// `Up next`, or item count). Uses `theme.surface` fill so it reads crisply on tinted bands.
fn render_day_header_pill(label: &str, ink: Color, border: Color, theme: &Theme) -> El {
    el().px(8.0)
        .py(2.0)
        .fill(theme.surface)
        .border(1.0, border)
        .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
        .child(text(label).font(theme.font_caption()).color(ink))
}

#[allow(clippy::too_many_arguments)]
fn render_action_day<S: 'static>(
    key_prefix: &str,
    day: &ActionDayGroup,
    priority: u8,
    multi_day: bool,
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_night = state.edition_kind().is_night();
    let day_title = localize_day_label(locale, &day.label);
    let item_count = day.projects.iter().map(|p| p.items.len()).sum::<usize>();

    let build_projects_col = || {
        let mut projects_col = col().w_full().min_w(0.0).gap(12.0);
        for (p_idx, proj) in day.projects.iter().enumerate() {
            projects_col = projects_col.child(render_action_project(
                &format!("{key_prefix}-proj-{p_idx}"),
                proj,
                state,
                assets,
                theme,
                is_desktop,
                reduced_motion,
                lens.clone(),
            ));
        }
        projects_col
    };

    if day.collapsible {
        let day_key = format!("{key_prefix}-collapsible");
        let open = state.is_day_open(&day_key, false);
        let key_p = day_key.clone();
        let key_a = day_key.clone();
        let l_p = lens.clone();
        let l_a = lens.clone();

        let toggle_base = row()
            .key(format!("{day_key}-toggle"))
            .role("button")
            .label(day_title.clone())
            .expanded(open)
            .focusable(true)
            .w_full()
            .min_h(40.0)
            .items_center()
            .gap(8.0)
            .px(if theme.is_pixel() {
                16.0 + theme.pixel_unit
            } else {
                16.0
            })
            .py(if theme.is_pixel() {
                10.0 + theme.pixel_unit
            } else {
                10.0
            })
            .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.02)
            .focus_ring(2.0, 1.0, theme.focus_ring)
            .on_press(move |s: &mut S| l_p(s).toggle_day(key_p.clone(), false))
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    l_a(s).toggle_day(key_a.clone(), false);
                    true
                } else {
                    false
                }
            });

        let toggle = match theme.style {
            StyleKind::Soft => toggle_base.fill(theme.wash).radius(10.0),
            StyleKind::Pixel => {
                attach_flat_notched_frame(toggle_base, theme.wash, theme.line, theme.pixel_unit)
            }
        }
        .child(
            text(day_title)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .min_w(0.0)
                .wrap(),
        )
        .child(accent_pill(&item_count.to_string(), theme, ui_locale))
        .child(el().grow(1.0))
        .child(disclosure_chevron(open, theme));

        let mut out = col()
            .key(day_key)
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .child(toggle);
        if open {
            out = out.child(build_projects_col());
        }
        out
    } else if day_banner_duplicates_section(&day.label, section) {
        col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(build_projects_col())
    } else if multi_day || (is_night && priority == 2) {
        let (rail_color, header_bg, body_bg, border_color, pill_ink, semantic_pill) = match priority
        {
            0 => {
                // Today uses warm amber on both Morning and Evening for strong cream contrast.
                let accent = theme.warm;
                let pill = is_night.then(|| {
                    match locale {
                        Locale::En => "Still open",
                        Locale::ZhCn => "今日未完",
                    }
                    .to_string()
                });
                (
                    accent,
                    theme.tint_fill(accent),
                    theme.tint_wash(theme.surface, accent),
                    theme.tint_line(accent),
                    theme.tint_ink(accent),
                    pill,
                )
            }
            1 => {
                // Overdue items stand out cleanly with a warm/warning tint below Today.
                let accent = theme.warning;
                (
                    accent,
                    theme.tint_fill(accent),
                    theme.tint_wash(theme.surface, accent),
                    theme.tint_line(accent),
                    theme.tint_ink(accent),
                    None,
                )
            }
            2 => {
                let accent = theme.weather_tiles.cool_accent;
                let pill = is_night.then(|| {
                    match locale {
                        Locale::En => "Up next",
                        Locale::ZhCn => "明日计划",
                    }
                    .to_string()
                });
                (
                    accent,
                    theme.tint_fill(accent),
                    theme.tint_wash(theme.surface, accent),
                    theme.tint_line(accent),
                    theme.tint_ink(accent),
                    pill,
                )
            }
            _ => (
                theme.line_strong(),
                theme.wash,
                theme.surface_elevated,
                theme.line,
                theme.muted,
                None,
            ),
        };

        let rail_w = 4.0_f32;
        let px_unit = if theme.is_pixel() {
            theme.pixel_unit
        } else {
            0.0
        };
        let mut header_bar = row()
            .key(format!("{key_prefix}-header"))
            .w_full()
            .min_w(0.0)
            .flex_wrap()
            .items_center()
            .gap(8.0)
            .px(14.0)
            .py(10.0)
            .fill(header_bg)
            .border_sides([0.0, 0.0, 1.0, 0.0], border_color)
            .child(
                text(day_title)
                    .shrink()
                    .min_w(0.0)
                    .max_w_full()
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .wrap(),
            );
        if let Some(pill_label) = semantic_pill {
            header_bar = header_bar.child(
                render_day_header_pill(&pill_label, pill_ink, border_color, theme)
                    .key(format!("{key_prefix}-pill")),
            );
        }
        header_bar = header_bar.child(el().grow(1.0)).child(
            render_day_header_pill(&item_count.to_string(), pill_ink, border_color, theme)
                .key(format!("{key_prefix}-count")),
        );

        let inner = col()
            .w_full()
            .min_w(0.0)
            .pl(rail_w + px_unit)
            .pr(px_unit)
            .pt(px_unit)
            .pb(px_unit)
            .child(header_bar)
            .child(
                col()
                    .w_full()
                    .min_w(0.0)
                    .padding(12.0)
                    .child(build_projects_col()),
            );

        let left_rail = el()
            .a11y_hidden()
            .pin(Some(px_unit), Some(px_unit), None, Some(px_unit))
            .w(rail_w)
            .fill(rail_color);

        let base = col().key(key_prefix).w_full().min_w(0.0);
        match theme.style {
            StyleKind::Soft => base
                .fill(body_bg)
                .border(1.0, border_color)
                .radius(14.0)
                .clip_rounded(14.0)
                .child(left_rail)
                .child(inner),
            StyleKind::Pixel => {
                attach_flat_notched_frame(base, body_bg, border_color, theme.pixel_unit)
                    .child(left_rail)
                    .child(inner)
            }
        }
    } else {
        col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .child(render_day_banner(&day_title, theme))
            .child(build_projects_col())
    }
}

#[allow(clippy::too_many_arguments)]
fn render_action_project<S: 'static>(
    proj_key: &str,
    proj: &ActionProjectGroup,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let default_open = proj.default_open;
    let open = state.is_project_open(proj_key, default_open);
    let heading = if proj.label.trim().is_empty() {
        tr_or(locale, "General", "通用")
    } else {
        proj.label.clone()
    };

    let shared_due_loc = localize_due_label(locale, &proj.shared_due);

    let key_p = proj_key.to_string();
    let key_a = proj_key.to_string();
    let l_p = lens.clone();
    let l_a = lens;

    let mut header_row = row()
        .key(format!("{proj_key}-toggle"))
        .role("button")
        .label(heading.clone())
        .expanded(open)
        .controls(format!("{proj_key}-body"))
        .focusable(true)
        .w_full()
        .min_h(32.0)
        .items_center()
        .flex_wrap()
        .gap(8.0)
        .radius(if theme.is_pixel() { 0.0 } else { 8.0 })
        .hover_brightness(1.02)
        .focus_ring(2.0, 1.0, theme.focus_ring)
        .hit()
        .cursor(Cursor::Pointer);
    if reduced_motion {
        header_row = header_row
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    }
    header_row = header_row
        .on_press(move |s: &mut S| l_p(s).toggle_project(key_p.clone(), default_open))
        .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
            if action == A11yAction::Click {
                l_a(s).toggle_project(key_a.clone(), default_open);
                true
            } else {
                false
            }
        })
        .child(
            el().a11y_hidden()
                .size(4.0, 16.0)
                .fill(theme.accent)
                .radius(if theme.is_pixel() { 0.0 } else { 2.0 }),
        )
        .child(
            text(heading)
                .shrink()
                .min_w(0.0)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .wrap(),
        );

    if !shared_due_loc.trim().is_empty() {
        header_row = header_row.child(
            text(shared_due_loc)
                .shrink()
                .min_w(0.0)
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    header_row = header_row
        .child(accent_pill(&proj.items.len().to_string(), theme, ui_locale))
        .child(el().grow(1.0))
        .child(disclosure_chevron(open, theme));

    let proj_pad = if theme.is_pixel() {
        12.0 + theme.pixel_unit
    } else {
        12.0
    };
    let mut card = framed_box(
        col()
            .key(proj_key)
            .w_full()
            .min_w(0.0)
            .padding(proj_pad)
            .gap(8.0),
        theme.field,
        theme.line,
        14.0,
        theme,
    )
    .child(header_row);

    if open {
        let mut list = col()
            .key(format!("{proj_key}-body"))
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .transition(motion::inline_reveal(reduced_motion));
        if reduced_motion {
            list = list.mount_whole().instant_changes();
        }
        for (idx, item) in proj.items.iter().enumerate() {
            list = list.child(render_action_item_row(
                &format!("{proj_key}-item-{idx}"),
                item,
                &proj.shared_due,
                assets,
                theme,
                locale,
                ui_locale,
                is_desktop,
                reduced_motion,
            ));
        }
        card = card.child(list);
    }

    card
}

#[allow(clippy::too_many_arguments)]
fn render_action_item_row(
    key: &str,
    item: &ActionItem,
    group_shared_due: &str,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let show_due = item.due_date.as_deref().filter(|d| {
        d.trim() != item.date.trim()
            && !text_already_mentions_date(group_shared_due, d)
            && !text_already_mentions_date(&item.detail, d)
    });
    render_task_like_card(
        key,
        &item.status,
        item.done,
        &item.title,
        &item.detail,
        show_due,
        item.due_soft,
        item.optional,
        item.flexible,
        item.heads_up,
        None,
        assets,
        theme,
        locale,
        ui_locale,
        is_desktop,
        reduced_motion,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_task_like_card(
    key: &str,
    status: &str,
    done: bool,
    title: &str,
    detail: &str,
    due_date: Option<&str>,
    due_soft: bool,
    optional: bool,
    flexible: bool,
    heads_up: bool,
    project: Option<&str>,
    _assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    _ui_locale: UiLocale,
    _is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let (marker_status, is_done) = task_marker_status(status, done);
    let detail_font = TextStyle::new(14.0, 400.0).family(FAMILY_SANS);

    // Extract "Priority: high" into a clean pill and pluralize "1 day(s) before".
    let raw_cleaned =
        strip_duplicate_flag_segments(&tr(locale, detail), optional, flexible, heads_up)
            .replace("1 day(s) before", "1 day before")
            .replace("day(s) before", "days before");
    let mut high_priority = false;
    let cleaned_parts: Vec<&str> = raw_cleaned
        .split(" · ")
        .map(str::trim)
        .filter(|seg| {
            let low = seg.to_ascii_lowercase();
            if low == "priority: high" || low == "优先级：高" || low == "优先级: 高" {
                high_priority = true;
                false
            } else {
                !seg.is_empty()
            }
        })
        .collect();
    let cleaned_detail = cleaned_parts.join("\n");

    // Build title row with optional quiet flag pills beside the title.
    let mut title_row = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .flex_wrap()
        .gap(8.0)
        .child(
            text(title)
                .shrink()
                .min_w(0.0)
                .max_w_full()
                .font(theme.font_body_strong())
                .color(if is_done { theme.muted } else { theme.ink })
                .wrap(),
        );

    if high_priority {
        title_row = title_row.child(render_quiet_pill(
            &tr_or(locale, "High priority", "高优先"),
            theme,
        ));
    }

    if optional && !detail_mentions_flag(&cleaned_detail, "optional", "可选") {
        title_row = title_row.child(render_quiet_pill(&tr_or(locale, "Optional", "可选"), theme));
    }
    if flexible && !detail_mentions_flag(&cleaned_detail, "flexible", "灵活") {
        title_row = title_row.child(render_quiet_pill(&tr_or(locale, "Flexible", "灵活"), theme));
    }
    if heads_up && !detail_mentions_flag(&cleaned_detail, "heads-up", "提前提醒") {
        title_row = title_row.child(render_quiet_pill(
            &tr_or(locale, "Heads-up", "提前提醒"),
            theme,
        ));
    }

    let mut text_col = col().grow(1.0).min_w(0.0).gap(6.0).child(title_row);

    // Secondary muted metadata line for project / due date only (flags already shown once above).
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(proj) = project.filter(|p| !p.trim().is_empty()) {
        meta_parts.push(proj.trim().to_string());
    }
    if let Some(due) =
        due_date.filter(|d| !d.trim().is_empty() && !text_already_mentions_date(&cleaned_detail, d))
    {
        if due_soft {
            meta_parts.push(tr_args(locale, "Soft target: {date}", &[("date", due)]));
        } else {
            meta_parts.push(due.trim().to_string());
        }
    }
    if !meta_parts.is_empty() {
        text_col = text_col.child(
            text(meta_parts.join(" · "))
                .w_full()
                .min_w(0.0)
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    if !cleaned_detail.is_empty() {
        text_col = text_col.child(
            text(cleaned_detail)
                .w_full()
                .min_w(0.0)
                .font(detail_font)
                .color(theme.muted)
                .wrap(),
        );
    }

    let marker = TaskCheckMarker::new(marker_status, theme).build();
    let marker_wrap = match marker_status {
        TaskMarkerStatus::Partial => el()
            .pt(2.0)
            .role("img")
            .label(tr_or(locale, "In progress", "部分完成"))
            .child(marker),
        TaskMarkerStatus::Blocked => el()
            .pt(2.0)
            .role("img")
            .label(tr_or(locale, "Blocked", "已阻塞"))
            .child(marker),
        _ => el().pt(2.0).child(marker),
    };

    let pad_x = if theme.is_pixel() {
        14.0 + theme.pixel_unit
    } else {
        14.0
    };
    let pad_y = if theme.is_pixel() {
        12.0 + theme.pixel_unit
    } else {
        12.0
    };
    // Finished items settle into the theme's quiet wash; open ones stay on the plain raised surface.
    let (card_fill, card_line) = if is_done {
        (theme.wash, theme.line)
    } else {
        (theme.surface_elevated, theme.line)
    };
    let mut card = framed_box(
        row()
            .key(key)
            .w_full()
            .min_w(0.0)
            .min_h(44.0)
            .items_start()
            .gap(12.0)
            .px(pad_x)
            .py(pad_y),
        card_fill,
        card_line,
        12.0,
        theme,
    );
    if !reduced_motion {
        card = card
            .hover_brightness(1.02)
            .hover_border(theme.line_strong())
            .hover_motion(motion::SNAP, motion::SNAP);
    }
    card.child(marker_wrap).child(text_col)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_tasks_block(
    key_prefix: &str,
    block: &TasksBlock,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);
    for (idx, item) in block.items.iter().enumerate() {
        let TaskBlockItem {
            status,
            done,
            title,
            detail,
            project,
            due_date,
            due_soft,
            optional,
            flexible,
            heads_up,
        } = item;
        stack = stack.child(render_task_like_card(
            &format!("{key_prefix}-{idx}"),
            status,
            *done,
            title,
            detail,
            due_date.as_deref(),
            *due_soft,
            *optional,
            *flexible,
            *heads_up,
            Some(project.as_str()),
            assets,
            theme,
            locale,
            ui_locale,
            is_desktop,
            reduced_motion,
        ));
    }
    stack
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_flexible_block(
    key_prefix: &str,
    block: &FlexibleBlock,
    section: &BriefingSection,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0).gap(8.0);
        if !day.label.trim().is_empty() && !day_banner_duplicates_section(&day.label, section) {
            day_col = day_col.child(render_day_banner(
                &localize_day_label(locale, &day.label),
                theme,
            ));
        }
        for (i_idx, item) in day.items.iter().enumerate() {
            day_col = day_col.child(render_task_like_card(
                &format!("{key_prefix}-d{d_idx}-i{i_idx}"),
                &item.status,
                item.done,
                &item.title,
                &item.detail,
                item.due_date.as_deref(),
                item.due_soft,
                item.optional,
                item.flexible,
                item.heads_up,
                Some(item.project.as_str()),
                assets,
                theme,
                locale,
                ui_locale,
                is_desktop,
                reduced_motion,
            ));
        }
        stack = stack.child(day_col);
    }
    stack
}

#[cfg(test)]
mod tests {
    use super::is_overdue_label;

    #[test]
    fn is_overdue_label_handles_utf8_and_prefixes() {
        assert!(is_overdue_label("Still open — Mon, Oct 12"));
        assert!(is_overdue_label("STILL OPEN"));
        assert!(is_overdue_label("  尚未完成"));
        assert!(is_overdue_label("尚未完成 — 10月12日"));
        assert!(!is_overdue_label("明天"));
        assert!(!is_overdue_label("中文字段测试不崩溃"));
    }
}
