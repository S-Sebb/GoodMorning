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
    TaskCheckMarker, TaskMarkerStatus, attach_flat_notched_frame, disclosure_chevron, tint_pill,
};
use rune::a11y::Action as A11yAction;
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, col, el, row, text};

use crate::state::{BriefingViewState, tr, tr_args, tr_or};
use crate::view::section_tint;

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
    let mut start = 0;
    while let Some(rel) = hay_lc[start..].find(&ndl_lc) {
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
    let text = haystack.trim();
    let due = due_date.trim();
    if text.is_empty() || due.is_empty() {
        return false;
    }
    if contains_bounded_token(text, due) {
        return true;
    }
    let parts: Vec<&str> = due.split('-').collect();
    if parts.len() == 3 {
        let month_padded = parts[1];
        let day_padded = parts[2];
        let month_num = month_padded.trim_start_matches('0');
        let day_num = day_padded.trim_start_matches('0');
        let (month_abbr, month_full) = match month_padded {
            "01" => ("Jan", "January"),
            "02" => ("Feb", "February"),
            "03" => ("Mar", "March"),
            "04" => ("Apr", "April"),
            "05" => ("May", "May"),
            "06" => ("Jun", "June"),
            "07" => ("Jul", "July"),
            "08" => ("Aug", "August"),
            "09" => ("Sep", "September"),
            "10" => ("Oct", "October"),
            "11" => ("Nov", "November"),
            "12" => ("Dec", "December"),
            _ => ("", ""),
        };
        if !month_abbr.is_empty() && !day_num.is_empty() {
            let candidates = [
                format!("{month_abbr} {day_num}"),
                format!("{month_abbr} {day_padded}"),
                format!("{month_abbr}. {day_num}"),
                format!("{month_abbr}. {day_padded}"),
                format!("{month_full} {day_num}"),
                format!("{month_full} {day_padded}"),
                format!("{day_num} {month_abbr}"),
                format!("{day_padded} {month_abbr}"),
                format!("{day_num} {month_full}"),
                format!("{day_padded} {month_full}"),
                format!("{month_num}/{day_num}"),
                format!("{month_padded}/{day_padded}"),
            ];
            if candidates
                .iter()
                .any(|tok| contains_bounded_token(text, tok))
            {
                return true;
            }
        }
        if !month_num.is_empty() && !day_num.is_empty() {
            let zh_tokens = [
                format!("{month_num}月{day_num}日"),
                format!("{month_padded}月{day_padded}日"),
                format!("{month_num}月{day_num}号"),
                format!("{month_padded}月{day_padded}号"),
            ];
            if zh_tokens.iter().any(|tok| text.contains(tok)) {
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
    let is_today_day =
        day_norm.eq_ignore_ascii_case("today") || day_norm == "今天" || day_norm == "今日";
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
        let is_dup_optional =
            optional && (s.eq_ignore_ascii_case("optional") || s == "可选");
        let is_dup_flexible =
            flexible && (s.eq_ignore_ascii_case("flexible") || s == "灵活");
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
    let pill = el()
        .px(8.0)
        .py(2.0)
        .fill(theme.wash)
        .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
        .child(
            text(label)
                .font(theme.font_caption())
                .color(theme.muted),
        );
    if theme.is_pixel() {
        pill.border(1.0, theme.line)
    } else {
        pill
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

/// Renders a calm rounded day banner in the section's tint (`Today — Tuesday, October 13`).
fn render_day_banner(label: &str, tint: Color, theme: &Theme) -> El {
    let base = el().w_full().min_w(0.0).px(16.0).py(10.0);
    let container = match theme.style {
        StyleKind::Soft => base
            .fill(theme.tint_wash(theme.surface, tint))
            .radius(10.0),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.px(16.0 + theme.pixel_unit)
                .py(10.0 + theme.pixel_unit),
            theme.tint_wash(theme.surface, tint),
            theme.tint_line(tint),
            theme.pixel_unit,
        ),
    };
    container.child(
        text(label)
            .font(theme.font_body_strong())
            .color(theme.ink)
            .wrap(),
    )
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
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(14.0);
    for (d_idx, day) in block.days.iter().enumerate() {
        stack = stack.child(render_action_day(
            &format!("{key_prefix}-day-{d_idx}"),
            day,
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

#[allow(clippy::too_many_arguments)]
fn render_action_day<S: 'static>(
    key_prefix: &str,
    day: &ActionDayGroup,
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
    let day_title = localize_day_label(locale, &day.label);
    let tint = section_tint(section, theme);

    let build_projects_col = || {
        let mut projects_col = col().w_full().min_w(0.0).gap(12.0);
        for (p_idx, proj) in day.projects.iter().enumerate() {
            projects_col = projects_col.child(render_action_project(
                &format!("{key_prefix}-proj-{p_idx}"),
                proj,
                tint,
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
        let item_count = day.projects.iter().map(|p| p.items.len()).sum::<usize>();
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
            StyleKind::Soft => toggle_base
                .fill(theme.tint_wash(theme.surface, tint))
                .radius(10.0),
            StyleKind::Pixel => attach_flat_notched_frame(
                toggle_base,
                theme.tint_wash(theme.surface, tint),
                theme.tint_line(tint),
                theme.pixel_unit,
            ),
        }
        .child(
            text(day_title)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .min_w(0.0)
                .wrap(),
        )
        .child(tint_pill(&item_count.to_string(), tint, theme, ui_locale))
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
    } else {
        col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .child(render_day_banner(&day_title, tint, theme))
            .child(build_projects_col())
    }
}

#[allow(clippy::too_many_arguments)]
fn render_action_project<S: 'static>(
    proj_key: &str,
    proj: &ActionProjectGroup,
    tint: Color,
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
                .fill(tint)
                .radius(if theme.is_pixel() { 0.0 } else { 2.0 }),
        )
        .child(
            text(heading)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .wrap(),
        );

    if !shared_due_loc.trim().is_empty() {
        header_row = header_row.child(
            text(shared_due_loc)
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    header_row = header_row
        .child(tint_pill(
            &proj.items.len().to_string(),
            tint,
            theme,
            ui_locale,
        ))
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
        theme.line.mix(tint, 0.30),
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
                tint,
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
    tint: Color,
    group_shared_due: &str,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let show_due = item.due_date.as_deref().filter(|d| {
        !text_already_mentions_date(group_shared_due, d)
            && !text_already_mentions_date(&item.detail, d)
    });
    render_task_like_card(
        key,
        tint,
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
    tint: Color,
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

    // Strip any duplicate `· Optional` / `· Flexible` / `· Heads-up` segment from the detail text
    // so each flag appears AT MOST ONCE (as a quiet pill beside the title, never duplicated below).
    let cleaned_detail = strip_duplicate_flag_segments(&tr(locale, detail), optional, flexible, heads_up);

    // Build title row with optional quiet flag pills beside the title.
    let mut title_row = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .flex_wrap()
        .gap(8.0)
        .child(
            text(title)
                .font(theme.font_body_strong())
                .color(if is_done { theme.muted } else { theme.ink })
                .wrap(),
        );

    if optional && !detail_mentions_flag(&cleaned_detail, "optional", "可选") {
        title_row = title_row.child(render_quiet_pill(&tr_or(locale, "Optional", "可选"), theme));
    }
    if flexible && !detail_mentions_flag(&cleaned_detail, "flexible", "灵活") {
        title_row = title_row.child(render_quiet_pill(&tr_or(locale, "Flexible", "灵活"), theme));
    }
    if heads_up && !detail_mentions_flag(&cleaned_detail, "heads-up", "提前提醒") {
        title_row = title_row.child(render_quiet_pill(&tr_or(locale, "Heads-up", "提前提醒"), theme));
    }

    let mut text_col = col().grow(1.0).min_w(0.0).gap(4.0).child(title_row);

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
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    if !cleaned_detail.is_empty() {
        text_col = text_col.child(
            text(cleaned_detail)
                .font(detail_font)
                .color(theme.muted)
                .wrap(),
        );
    }

    let marker = TaskCheckMarker::new(marker_status, theme)
        .tint(tint)
        .build();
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
    // Finished items settle into the section's color; open ones stay on the plain raised surface.
    let (card_fill, card_line) = if is_done {
        (
            theme.tint_wash(theme.surface_elevated, tint),
            theme.line.mix(tint, 0.30),
        )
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
    tint: Color,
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
            tint,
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
    let tint = section_tint(section, theme);
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0).gap(8.0);
        if !day.label.trim().is_empty() && !day_banner_duplicates_section(&day.label, section) {
            day_col = day_col.child(render_day_banner(
                &localize_day_label(locale, &day.label),
                tint,
                theme,
            ));
        }
        for (i_idx, item) in day.items.iter().enumerate() {
            day_col = day_col.child(render_task_like_card(
                &format!("{key_prefix}-d{d_idx}-i{i_idx}"),
                tint,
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
