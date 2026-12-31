//! v0.22-authentic rounded bordered cards for Schedule Events, Agenda,
//! Decisions/Reminders, Errands, Anime Episodes (2-col), and Game Deals (2-col).

use std::collections::BTreeSet;

use gm_core::appearance::{EditionKind, Locale};
use gm_core::briefing::{
    AgendaBlock, BriefingSection, DealsBlock, DecisionsBlock, EpisodesBlock, ErrandsBlock,
    EventsBlock, SourceLink,
};
use gm_ui::assets;
use gm_ui::motion;
use gm_ui::theme::{FAMILY_SANS, Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, ButtonKind, TactileButton, attach_flat_notched_frame,
};
use rune::tok::TextStyle;
use rune::{Color, El, LineCap, Shape, SurfaceFit, canvas_with, col, el, row, text};

use crate::state::{BriefingAction, BriefingViewState, is_safe_external_url, tr, tr_or};

// ---------------------------------------------------------------------------
// Local self-contained helpers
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

fn render_source_links<S: 'static>(
    key_prefix: &str,
    sources: &[SourceLink],
    theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut wrap = row().w_full().flex_wrap().items_center().gap(6.0);
    for (idx, src) in sources.iter().enumerate() {
        if is_safe_external_url(&src.url) {
            let url = src.url.clone();
            let cb = on_action.clone();
            let label = format!("{} ↗", src.label);
            wrap = wrap.child(
                ActionChip::new(&format!("{key_prefix}-{idx}"), &label, theme, ui_locale)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| cb(s, BriefingAction::OpenExternalUrl(url.clone()))),
            );
        } else if !src.label.trim().is_empty() {
            wrap = wrap.child(Badge::new(&src.label, theme, ui_locale).build());
        }
    }
    wrap
}

/// Wraps `inner` in a rounded bordered nested card with a 3pt left vertical accent rail.
/// Adapts to a flat notched frame in `StyleKind::Pixel` (frame attached before children).
#[allow(clippy::too_many_arguments)]
fn accent_rail_card(
    key: String,
    inner: El,
    fill: Color,
    border: Color,
    rail_color: Color,
    theme: &Theme,
    pad_x: f32,
    pad_y: f32,
    min_h: f32,
    reduced_motion: bool,
) -> El {
    let mut base = col().key(key).w_full().min_w(0.0);
    if min_h > 0.0 {
        base = base.min_h(min_h);
    }
    let mut card = match theme.style {
        StyleKind::Soft => base
            .pl(pad_x + 3.0)
            .pr(pad_x)
            .py(pad_y)
            .fill(fill)
            .border(1.0, border)
            .radius(12.0)
            .clip_rounded(12.0)
            .child(
                el().a11y_hidden()
                    .pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(3.0)
                    .fill(rail_color),
            )
            .child(inner),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.pl(pad_x + 3.0 + theme.pixel_unit)
                .pr(pad_x + theme.pixel_unit)
                .py(pad_y + theme.pixel_unit),
            fill,
            border,
            theme.pixel_unit,
        )
        .child(
            el().a11y_hidden()
                .pin(
                    Some(theme.pixel_unit),
                    Some(theme.pixel_unit),
                    None,
                    Some(theme.pixel_unit),
                )
                .w(3.0)
                .fill(rail_color),
        )
        .child(inner),
    };
    if !reduced_motion {
        card = card
            .hover_brightness(1.02)
            .hover_motion(motion::SNAP, motion::SNAP);
    }
    card
}

/// One list item (holding, episode, deal) as its own bordered row card.
pub(crate) fn bordered_item_row(key: &str, is_desktop: bool, theme: &Theme) -> El {
    let (px, py) = (if is_desktop { 16.0 } else { 12.0 }, 10.0);
    let base = row().key(key).w_full().min_w(0.0).items_center();
    match theme.style {
        StyleKind::Soft => base
            .px(px)
            .py(py)
            .fill(theme.surface_elevated)
            .border(1.0, theme.line)
            .radius(14.0),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.px(px + theme.pixel_unit).py(py + theme.pixel_unit),
            theme.surface_elevated,
            theme.line,
            theme.pixel_unit,
        ),
    }
}

/// Returns the next ISO calendar date (`YYYY-MM-DD`) when valid.
fn next_iso_day(iso: &str) -> Option<String> {
    let mut parts = iso.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || d == 0 {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    let (ny, nm, nd) = if d < dim {
        (y, m, d + 1)
    } else if m < 12 {
        (y, m + 1, 1)
    } else {
        (y + 1, 1, 1)
    };
    Some(format!("{ny:04}-{nm:02}-{nd:02}"))
}

/// Returns true when a day group header matches the edition's main day (`Today` for Morning,
/// `Tomorrow` for Evening) and should be hidden in single-day schedules.
fn is_edition_main_day(
    day_date: &str,
    day_label: &str,
    briefing_date: &str,
    edition_kind: EditionKind,
) -> bool {
    let expected_date = match edition_kind {
        EditionKind::Gm => (!briefing_date.is_empty()).then(|| briefing_date.to_string()),
        EditionKind::Gn => next_iso_day(briefing_date),
    };
    if let Some(exp) = expected_date
        && !day_date.trim().is_empty()
        && day_date.trim() == exp
    {
        return true;
    }
    let norm = day_label.trim();
    match edition_kind {
        EditionKind::Gm => {
            norm.eq_ignore_ascii_case("today") || norm == "今天" || norm == "今日"
        }
        EditionKind::Gn => {
            norm.eq_ignore_ascii_case("tomorrow") || norm == "明天" || norm == "明日"
        }
    }
}

/// Renders a quiet rounded timeline day pill (`Coming up — Thursday, Oct 15`).
fn render_timeline_day_pill(label: &str, theme: &Theme, _ui_locale: UiLocale) -> El {
    let radius = if theme.is_pixel() { 0.0 } else { 999.0 };
    let mut pill = el()
        .shrink_by(0.0)
        .max_w_full()
        .px(12.0)
        .py(4.0)
        .fill(theme.wash)
        .radius(radius);
    if theme.is_pixel() {
        pill = pill.border(1.0, theme.line);
    }
    row().w_full().min_w(0.0).pt(4.0).pb(2.0).child(
        pill.child(
            text(label)
                .shrink()
                .min_w(0.0)
                .max_w_full()
                .font(theme.font_caption())
                .color(theme.tint_ink(theme.accent))
                .wrap(),
        ),
    )
}

/// Renders a tiny drawn map-pin icon (`13×13pt`) matching `briefing_layout.py`.
fn render_map_pin_icon(color: Color) -> El {
    el().a11y_hidden()
        .shrink_by(0.0)
        .size(13.0, 13.0)
        .child(
            canvas_with(move |[w, h], _| {
                let s = w.min(h) / 24.0;
                let mut shape = Shape::with_capacity(8);
                shape = shape
                    .rounded_rect([6.5 * s, 3.0 * s, 11.0 * s, 11.0 * s], 5.5 * s, color)
                    .fill(
                        vec![
                            [7.8 * s, 12.2 * s],
                            [16.2 * s, 12.2 * s],
                            [12.0 * s, 21.0 * s],
                        ],
                        color,
                    )
                    .rounded_rect(
                        [9.5 * s, 6.0 * s, 5.0 * s, 5.0 * s],
                        2.5 * s,
                        Color::srgba_u8(255, 255, 255, 225),
                    );
                shape
            })
            .size(13.0, 13.0),
        )
}

fn strip_canceled_prefix(title: &str) -> Option<&str> {
    let trimmed = title.trim();
    for prefix in [
        "canceled:",
        "cancelled:",
        "canceled：",
        "cancelled：",
        "已取消:",
        "已取消：",
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some(rest.trim());
        }
        if trimmed.len() >= prefix.len()
            && trimmed
                .get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        {
            return trimmed.get(prefix.len()..).map(str::trim);
        }
    }
    None
}

/// Draws the middle vertical timeline track with connecting line segments and a crisp hollow node.
fn render_timeline_track(
    node_color: Color,
    theme: &Theme,
    connect_top: bool,
    connect_bottom: bool,
    dashed_node: bool,
    is_rain: bool,
    node_y_offset: f32,
) -> El {
    let line_color = theme.accent.alpha(0.28);
    let surface_fill = theme.surface_elevated;
    let is_pixel = theme.is_pixel();
    el().a11y_hidden()
        .shrink_by(0.0)
        .w(24.0)
        .min_h(26.0)
        .child(
            canvas_with(move |[w, h], _| {
                let cx = w * 0.5;
                let cy = node_y_offset.min((h - 6.0).max(6.0));
                let mut shape = Shape::with_capacity(8);
                if connect_top && cy > 1.0 {
                    shape = shape.segment([cx, 0.0], [cx, cy - 6.0], 2.0, LineCap::Butt, line_color);
                }
                if connect_bottom && h > cy + 6.0 {
                    shape = shape.segment([cx, cy + 6.0], [cx, h], 2.0, LineCap::Butt, line_color);
                }
                let sz = if is_rain { 10.0 } else { 12.0 };
                let r = if is_pixel { 0.0 } else { sz * 0.5 };
                if is_rain {
                    shape = shape.rounded_rect(
                        [cx - sz * 0.5, cy - sz * 0.5, sz, sz],
                        r,
                        node_color,
                    );
                } else {
                    shape = shape.rounded_rect(
                        [cx - sz * 0.5, cy - sz * 0.5, sz, sz],
                        r,
                        node_color,
                    );
                    let inner = (sz - (if dashed_node { 3.5 } else { 4.8 })).max(4.0);
                    let ir = if is_pixel { 0.0 } else { inner * 0.5 };
                    shape = shape.rounded_rect(
                        [cx - inner * 0.5, cy - inner * 0.5, inner, inner],
                        ir,
                        surface_fill,
                    );
                }
                shape
            })
            .w_full()
            .h_full(),
        )
}

/// One chronological row on the briefing Schedule / Agenda vertical timeline.
#[allow(clippy::too_many_arguments)]
fn render_timeline_row(
    key: String,
    start_lbl: &str,
    end_lbl: &str,
    time_color: Color,
    is_word_time: bool,
    node_color: Color,
    connect_top: bool,
    connect_bottom: bool,
    show_divider: bool,
    dashed_node: bool,
    body: El,
    theme: &Theme,
) -> El {
    let time_col = if is_word_time {
        col()
            .w(54.0)
            .shrink_by(0.0)
            .items_end()
            .pt(2.0)
            .child(
                text(start_lbl)
                    .max_w_full()
                    .font(TextStyle::new(12.0, 600.0).family(FAMILY_SANS))
                    .color(time_color)
                    .wrap(),
            )
    } else {
        let mut tc = col().w(54.0).shrink_by(0.0).items_end().gap(1.0).pt(1.0);
        if !start_lbl.is_empty() {
            tc = tc.child(
                text(start_lbl)
                    .font(TextStyle::new(14.5, 650.0).family(FAMILY_SANS))
                    .color(time_color),
            );
        }
        if !end_lbl.is_empty() {
            tc = tc.child(
                text(end_lbl)
                    .font(TextStyle::new(11.5, 400.0).family(FAMILY_SANS))
                    .color(theme.muted),
            );
        }
        tc
    };

    let node_y = if show_divider { 21.0 } else { 11.0 };
    let track = render_timeline_track(
        node_color,
        theme,
        connect_top,
        connect_bottom,
        dashed_node,
        false,
        node_y,
    );

    let mut content = col().w(0.0).grow(1.0).min_w(0.0).pb(10.0);
    if show_divider {
        content = content
            .pt(10.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], theme.line.alpha(0.55));
    }
    content = content.child(body);

    row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .items_stretch()
        .gap(4.0)
        .child(if show_divider {
            time_col.pt(10.0)
        } else {
            time_col
        })
        .child(track)
        .child(content)
}

fn render_rain_timeline_row(
    key: String,
    rain_time: &str,
    connect_top: bool,
    connect_bottom: bool,
    theme: &Theme,
    locale: Locale,
) -> El {
    let time_col = col().w(54.0).shrink_by(0.0).items_end().pt(5.0).child(
        text(rain_time)
            .font(TextStyle::new(12.5, 600.0).family(FAMILY_SANS))
            .color(theme.rain),
    );
    let track = render_timeline_track(
        theme.rain,
        theme,
        connect_top,
        connect_bottom,
        false,
        true,
        11.0,
    );
    let radius = if theme.is_pixel() { 0.0 } else { 10.0 };
    let pill = row()
        .shrink_by(0.0)
        .max_w_full()
        .items_center()
        .gap(6.0)
        .px(10.0)
        .py(5.0)
        .fill(theme.rain.alpha(0.10))
        .border(1.0, theme.rain.alpha(0.38))
        .radius(radius)
        .child(
            text(tr_or(locale, "Rain likely", "预计降雨"))
                .shrink()
                .min_w(0.0)
                .font(TextStyle::new(12.5, 600.0).family(FAMILY_SANS))
                .color(theme.rain)
                .wrap(),
        );
    row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .items_stretch()
        .gap(4.0)
        .child(time_col)
        .child(track)
        .child(col().w(0.0).grow(1.0).min_w(0.0).pb(8.0).child(pill))
}

// ---------------------------------------------------------------------------
// Events & Agenda (v0.22 vertical timeline with hollow accent nodes)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_events_block(
    key_prefix: &str,
    block: &EventsBlock,
    section: &BriefingSection,
    briefing_date: &str,
    edition_kind: EditionKind,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    _is_desktop: bool,
    _reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
    let note_font = TextStyle::new(13.0, 400.0).family(FAMILY_SANS);
    let place_font = TextStyle::new(13.0, 400.0).family(FAMILY_SANS);
    let note_radius = if theme.is_pixel() { 0.0 } else { 10.0 };

    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0).gap(4.0);
        let hide_day_head = day.label.trim().is_empty()
            || day_banner_duplicates_section(&day.label, section)
            || (block.days.len() == 1
                && is_edition_main_day(&day.date, &day.label, briefing_date, edition_kind));
        if !hide_day_head {
            day_col = day_col.child(render_timeline_day_pill(
                &localize_day_label(locale, &day.label),
                theme,
                ui_locale,
            ));
        }

        let rain_for_day = block
            .rain_marker
            .as_ref()
            .filter(|r| !day.date.is_empty() && r.date == day.date);
        let mut rain_placed = rain_for_day.is_none();

        // Build chronological timeline slots (events + optional inline rain marker).
        enum Slot {
            Event(usize),
            Rain,
        }
        let mut slots: Vec<Slot> = Vec::with_capacity(day.events.len() + 1);
        for (e_idx, ev) in day.events.iter().enumerate() {
            if !rain_placed
                && let Some(rain) = rain_for_day
                && ev.timed
                && ev.start.as_str() >= rain.time.as_str()
            {
                slots.push(Slot::Rain);
                rain_placed = true;
            }
            slots.push(Slot::Event(e_idx));
        }
        if !rain_placed {
            slots.push(Slot::Rain);
        }

        // Show overlap warning once per conflicting pair instead of repeating on both events.
        let mut shown_pairs: BTreeSet<(String, String)> = BTreeSet::new();
        let total_slots = slots.len();
        let mut prev_was_event = false;
        for (slot_idx, slot) in slots.into_iter().enumerate() {
            let connect_top = slot_idx > 0;
            let connect_bottom = slot_idx + 1 < total_slots;
            match slot {
                Slot::Rain => {
                    if let Some(rain) = rain_for_day {
                        day_col = day_col.child(render_rain_timeline_row(
                            format!("{key_prefix}-d{d_idx}-rain"),
                            &rain.time,
                            connect_top,
                            connect_bottom,
                            theme,
                            locale,
                        ));
                    }
                    prev_was_event = false;
                }
                Slot::Event(e_idx) => {
                    let ev = &day.events[e_idx];
                    let (start_lbl, end_lbl, is_word) = if ev.all_day {
                        (tr(locale, "All day"), String::new(), true)
                    } else if ev.unknown_time {
                        (tr(locale, "TBC"), String::new(), true)
                    } else if !ev.start.trim().is_empty() {
                        (ev.start.trim().to_string(), ev.end.trim().to_string(), false)
                    } else {
                        (ev.time.trim().to_string(), String::new(), true)
                    };

                    let canceled_title = strip_canceled_prefix(&ev.title);
                    let is_canceled = canceled_title.is_some();
                    let display_title = canceled_title.unwrap_or(ev.title.as_str());
                    let title_color = if is_canceled { theme.muted } else { theme.ink };
                    let mut title_row = row().w_full().min_w(0.0).flex_wrap().items_center().gap(6.0);
                    title_row = title_row.child(
                        text(display_title)
                            .shrink()
                            .min_w(0.0)
                            .max_w_full()
                            .font(TextStyle::new(15.5, 620.0).family(FAMILY_SANS))
                            .color(title_color)
                            .wrap(),
                    );
                    let has_replacement =
                        is_canceled && gm_core::format::has_replacement_invite(&ev.preparation);
                    if is_canceled {
                        title_row = title_row.child(
                            Badge::new(
                                &tr_or(locale, "Canceled", "已取消"),
                                theme,
                                ui_locale,
                            )
                            .tone(BadgeTone::Neutral)
                            .build(),
                        );
                    }
                    if has_replacement {
                        title_row = title_row.child(
                            Badge::new(
                                &tr_or(locale, "New invite sent", "已发新邀请"),
                                theme,
                                ui_locale,
                            )
                            .tone(BadgeTone::Warning)
                            .build(),
                        );
                    }
                    let mut body = col().w_full().min_w(0.0).gap(4.0).child(title_row);

                    let fresh_overlaps: Vec<&str> = if is_canceled {
                        Vec::new()
                    } else {
                        ev.overlaps
                            .iter()
                            .filter_map(|other| {
                                let a = ev.title.trim().to_ascii_lowercase();
                                let b = other.trim().to_ascii_lowercase();
                                let pair = if a <= b { (a, b) } else { (b, a) };
                                if shown_pairs.insert(pair) {
                                    Some(other.as_str())
                                } else {
                                    None
                                }
                            })
                            .collect()
                    };
                    if !fresh_overlaps.is_empty() {
                        let prefix = if theme.is_pixel() { "! " } else { "⚠ " };
                        let overlap_lbl = format!(
                            "{prefix}{}",
                            tr_or(locale, "Time overlap", "时间冲突")
                        );
                        body = body.child(
                            row().w_full().min_w(0.0).child(
                                el().max_w_full()
                                    .px(8.0)
                                    .py(2.0)
                                    .fill(theme.warning.alpha(0.12))
                                    .border(1.0, theme.warning.alpha(0.45))
                                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                                    .child(
                                        text(overlap_lbl)
                                            .shrink()
                                            .min_w(0.0)
                                            .max_w_full()
                                            .font(theme.font_caption())
                                            .color(theme.warning),
                                    ),
                            ),
                        );
                    }

                    if !ev.place.trim().is_empty() {
                        body = body.child(
                            row()
                                .w_full()
                                .min_w(0.0)
                                .items_center()
                                .gap(5.0)
                                .child(render_map_pin_icon(theme.accent))
                                .child(
                                    text(ev.place.trim())
                                        .shrink()
                                        .min_w(0.0)
                                        .font(place_font)
                                        .color(theme.muted)
                                        .wrap(),
                                ),
                        );
                    }

                    if !ev.preparation.trim().is_empty() {
                        let mut note_box = col()
                            .w_full()
                            .min_w(0.0)
                            .px(10.0)
                            .py(6.0)
                            .fill(theme.wash)
                            .radius(note_radius);
                        if theme.is_pixel() {
                            note_box = note_box.border(1.0, theme.line);
                        }
                        let mut prep_el = text(ev.preparation.trim())
                            .w_full()
                            .min_w(0.0)
                            .font(note_font)
                            .color(theme.muted)
                            .wrap();
                        if !has_replacement {
                            prep_el = prep_el.max_lines(4);
                        }
                        body = body.child(note_box.child(prep_el));
                    }

                    let node_color = if is_canceled {
                        theme.line_strong()
                    } else if !ev.overlaps.is_empty() {
                        theme.warning
                    } else {
                        theme.accent
                    };
                    let time_color = if is_canceled {
                        theme.muted
                    } else if ev.unknown_time {
                        theme.warning
                    } else {
                        theme.tint_ink(theme.accent)
                    };
                    day_col = day_col.child(render_timeline_row(
                        format!("{key_prefix}-d{d_idx}-e{e_idx}"),
                        &start_lbl,
                        &end_lbl,
                        time_color,
                        is_word,
                        node_color,
                        connect_top,
                        connect_bottom,
                        prev_was_event,
                        !ev.timed,
                        body,
                        theme,
                    ));
                    prev_was_event = true;
                }
            }
        }
        stack = stack.child(day_col);
    }

    stack
}

pub(crate) fn render_agenda_block(
    key_prefix: &str,
    block: &AgendaBlock,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    _is_desktop: bool,
    _reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
    let note_font = TextStyle::new(13.0, 400.0).family(FAMILY_SANS);
    let place_font = TextStyle::new(13.0, 400.0).family(FAMILY_SANS);
    let note_radius = if theme.is_pixel() { 0.0 } else { 10.0 };

    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0).gap(4.0);
        if !day.label.trim().is_empty() {
            day_col = day_col.child(render_timeline_day_pill(
                &localize_day_label(locale, &day.label),
                theme,
                ui_locale,
            ));
        }
        let total = day.items.len();
        for (i_idx, item) in day.items.iter().enumerate() {
            let trimmed_time = item.time.trim();
            let (start_lbl, end_lbl, is_word) = if let Some((s, e)) = trimmed_time
                .split_once('–')
                .or_else(|| trimmed_time.split_once('-'))
            {
                (s.trim().to_string(), e.trim().to_string(), false)
            } else {
                (trimmed_time.to_string(), String::new(), true)
            };

            let mut body = col().w_full().min_w(0.0).gap(4.0).child(
                text(&item.event)
                    .w_full()
                    .min_w(0.0)
                    .font(TextStyle::new(15.0, 620.0).family(FAMILY_SANS))
                    .color(theme.ink)
                    .wrap(),
            );
            if !item.place.trim().is_empty() {
                body = body.child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .items_center()
                        .gap(5.0)
                        .child(render_map_pin_icon(theme.accent))
                        .child(
                            text(item.place.trim())
                                .shrink()
                                .min_w(0.0)
                                .font(place_font)
                                .color(theme.muted)
                                .wrap(),
                        ),
                );
            }
            if !item.preparation.trim().is_empty() {
                let mut note_box = col()
                    .w_full()
                    .min_w(0.0)
                    .px(10.0)
                    .py(6.0)
                    .fill(theme.wash)
                    .radius(note_radius);
                if theme.is_pixel() {
                    note_box = note_box.border(1.0, theme.line);
                }
                body = body.child(
                    note_box.child(
                        text(item.preparation.trim())
                            .w_full()
                            .min_w(0.0)
                            .font(note_font)
                            .color(theme.muted)
                            .wrap()
                            .max_lines(4),
                    ),
                );
            }
            let _ = locale;
            day_col = day_col.child(render_timeline_row(
                format!("{key_prefix}-d{d_idx}-i{i_idx}"),
                &start_lbl,
                &end_lbl,
                theme.tint_ink(theme.accent),
                is_word,
                theme.accent,
                i_idx > 0,
                i_idx + 1 < total,
                i_idx > 0,
                is_word,
                body,
                theme,
            ));
        }
        stack = stack.child(day_col);
    }
    stack
}

// ---------------------------------------------------------------------------
// Decisions & Errands (`.decision-card` with 3pt left accent bar & CloseIdea)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_decisions_block<S: 'static>(
    key_prefix: &str,
    block: &DecisionsBlock,
    state: &BriefingViewState,
    theme: &Theme,
    is_offline: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);

    for (idx, item) in block.items.iter().enumerate() {
        let is_closed = item
            .idea_entry_id
            .as_ref()
            .is_some_and(|id| state.closed_ideas.contains(id));
        let has_error = item
            .idea_entry_id
            .as_ref()
            .is_some_and(|id| state.failed_ideas.contains_key(id));

        let mut inner = col().w_full().min_w(0.0).gap(6.0);

        // Full-width title first so narrow phones never squeeze titles beside date/location pills.
        let (title_display, reminder_canceled) = if let Some(rest) = item
            .title
            .strip_prefix("New: ")
            .or_else(|| item.title.strip_prefix("新增："))
            .or_else(|| item.title.strip_prefix("新增:"))
            .and_then(strip_canceled_prefix)
        {
            (rest.to_string(), true)
        } else if let Some(rest) = strip_canceled_prefix(&item.title) {
            (rest.to_string(), true)
        } else {
            (item.title.clone(), false)
        };
        inner = inner.child(
            text(&title_display)
                .w_full()
                .min_w(0.0)
                .font(theme.font_body_strong())
                .color(if is_closed || reminder_canceled {
                    theme.muted
                } else {
                    theme.ink
                })
                .wrap(),
        );
        let mut meta_row = row().w_full().min_w(0.0).flex_wrap().items_center().gap(6.0);
        let mut has_meta = false;
        if reminder_canceled {
            has_meta = true;
            meta_row = meta_row.child(
                Badge::new(&tr_or(locale, "Canceled", "已取消"), theme, ui_locale)
                    .tone(BadgeTone::Neutral)
                    .build(),
            );
            if gm_core::format::has_replacement_invite(&item.detail) {
                meta_row = meta_row.child(
                    Badge::new(
                        &tr_or(locale, "New invite sent", "已发新邀请"),
                        theme,
                        ui_locale,
                    )
                    .tone(BadgeTone::Warning)
                    .build(),
                );
            }
        }
        for tag in &item.meta {
            if !tag.trim().is_empty() {
                has_meta = true;
                meta_row = meta_row.child(
                    Badge::new(&tr(locale, tag), theme, ui_locale)
                        .tone(if is_closed {
                            BadgeTone::Neutral
                        } else {
                            BadgeTone::Accent
                        })
                        .build(),
                );
            }
        }
        if has_meta {
            inner = inner.child(meta_row);
        }

        if !item.notes.is_empty() {
            for note in &item.notes {
                inner = inner.child(text(note).font(theme.font_body()).color(theme.muted).wrap());
            }
        } else if !item.detail.trim().is_empty() {
            let extra_only: Vec<&str> = item
                .detail
                .split(" · ")
                .map(str::trim)
                .filter(|seg| !seg.is_empty() && !item.meta.iter().any(|m| m.trim() == *seg))
                .collect();
            if !extra_only.is_empty() {
                inner = inner.child(
                    text(extra_only.join(" · "))
                        .font(theme.font_body())
                        .color(theme.muted)
                        .wrap(),
                );
            }
        }

        if let Some(entry_id) = &item.idea_entry_id {
            if is_closed {
                inner = inner.child(
                    row().w_full().child(
                        Badge::new(&tr_or(locale, "Closed", "已处理"), theme, ui_locale)
                            .tone(BadgeTone::Success)
                            .build(),
                    ),
                );
            } else if !is_offline {
                let is_pending = state.pending_ideas.contains(entry_id);
                let eid = entry_id.clone();
                let rev = item.revision;
                let l = lens.clone();
                let cb = on_action.clone();
                let btn_label = if is_pending {
                    tr_or(locale, "Saving...", "保存中...")
                } else {
                    tr_or(locale, "Mark resolved", "标记已处理")
                };
                inner = inner.child(
                    row().w_full().flex_wrap().items_center().gap(6.0).child(
                        TactileButton::new(
                            &format!("{key_prefix}-close-{idx}"),
                            &btn_label,
                            theme,
                            ui_locale,
                        )
                        .kind(ButtonKind::Compact)
                        .enabled(!is_pending)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| {
                            let st = l(s);
                            st.failed_ideas.remove(&eid);
                            st.pending_ideas.insert(eid.clone());
                            cb(
                                s,
                                BriefingAction::CloseIdea {
                                    entry_id: eid.clone(),
                                    revision: rev,
                                },
                            );
                        }),
                    ),
                );
                if let Some(err) = state.failed_ideas.get(entry_id) {
                    inner = inner.child(
                        row().w_full().child(
                            Badge::new(err, theme, ui_locale)
                                .tone(BadgeTone::Danger)
                                .build(),
                        ),
                    );
                }
            }
        }

        let rail_color = if is_closed {
            theme.line
        } else if has_error {
            theme.warning
        } else {
            theme.accent
        };

        stack = stack.child(accent_rail_card(
            format!("{key_prefix}-{idx}"),
            inner,
            theme.surface_elevated,
            theme.line,
            rail_color,
            theme,
            14.0,
            12.0,
            44.0,
            reduced_motion,
        ));
    }

    stack
}

pub(crate) fn render_errands_block<S: 'static>(
    key_prefix: &str,
    block: &ErrandsBlock,
    theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);
    for (idx, item) in block.items.iter().enumerate() {
        let mut inner = col()
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .child(
                text(&item.title)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .wrap(),
            )
            .child(
                text(&item.finding)
                    .font(theme.font_body())
                    .color(theme.muted)
                    .wrap(),
            );
        if !item.sources.is_empty() {
            inner = inner.child(render_source_links(
                &format!("{key_prefix}-{idx}-src"),
                &item.sources,
                theme,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        stack = stack.child(accent_rail_card(
            format!("{key_prefix}-{idx}"),
            inner,
            theme.surface_elevated,
            theme.line,
            theme.accent,
            theme,
            14.0,
            12.0,
            44.0,
            reduced_motion,
        ));
    }
    stack
}

// ---------------------------------------------------------------------------
// Episodes & Deals (individual bordered rows like Holdings; artwork radius 10)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_episodes_block(
    key_prefix: &str,
    block: &EpisodesBlock,
    state: &BriefingViewState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    _paired: bool,
) -> El {
    let cover_r = if theme.is_pixel() { 0.0 } else { 10.0 };
    let (cover_w, cover_h) = if is_desktop {
        (68.0, 96.0)
    } else {
        (56.0, 80.0)
    };
    let mut list = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);

    for (idx, ep) in block.items.iter().enumerate() {
        let ep_badge = format!("{} {}", tr_or(locale, "Ep", "第"), ep.episode);
        let aired = if !ep.aired_label.is_empty() {
            ep.aired_label.as_str()
        } else {
            ep.aired.as_str()
        };

        let mut info = col().w(0.0).grow(1.0).min_w(0.0).gap(4.0).child(
            text(&ep.title)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .wrap(),
        );
        if !ep.local_title.is_empty() && ep.local_title != ep.title {
            info = info.child(
                text(&ep.local_title)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
        }

        let mut ep_line = row().w_full().flex_wrap().items_center().gap(6.0).child(
            Badge::new(&ep_badge, theme, ui_locale)
                .tone(BadgeTone::Accent)
                .build(),
        );
        if !ep.episode_title.is_empty() {
            ep_line = ep_line.child(
                text(&ep.episode_title)
                    .font(theme.font_body())
                    .color(theme.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
        }
        info = info.child(ep_line);

        if !ep.episode_local_title.is_empty() && ep.episode_local_title != ep.episode_title {
            info = info.child(
                text(&ep.episode_local_title)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
        }
        if !aired.is_empty() {
            info = info.child(text(aired).font(theme.font_caption()).color(theme.muted));
        }

        let loaded_cover = ep.image.as_ref().and_then(|img| {
            img.small_src
                .as_deref()
                .and_then(|s| state.loaded_media.get(s))
                .filter(|i| i.error().is_none() && i.is_ready())
                .or_else(|| {
                    state
                        .loaded_media
                        .get(&img.src)
                        .filter(|i| i.error().is_none() && i.is_ready())
                })
        });
        let cover = if let Some(handle) = loaded_cover {
            el().size(cover_w, cover_h)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(cover_r)
                .clip_rounded(cover_r)
                .child(assets::smooth_image_el(handle.pixels(), SurfaceFit::Fill))
        } else {
            el().size(cover_w, cover_h)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(cover_r)
                .center()
                .child(
                    text(ep.title.chars().next().unwrap_or('★').to_string())
                        .font(theme.font_heading(ui_locale, 22.0))
                        .color(theme.accent),
                )
        };

        let item_row = bordered_item_row(&format!("{key_prefix}-{idx}"), is_desktop, theme)
            .gap(14.0)
            .child(cover)
            .child(info);

        list = list.child(item_row);
    }

    list
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_deals_block(
    key_prefix: &str,
    block: &DealsBlock,
    state: &BriefingViewState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    _paired: bool,
) -> El {
    let art_r = if theme.is_pixel() { 0.0 } else { 10.0 };
    let (art_w, art_h) = if is_desktop {
        (112.0, 64.0)
    } else {
        (84.0, 52.0)
    };
    let mut list = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);

    for (idx, deal) in block.items.iter().enumerate() {
        let disc = format!("-{}%", deal.discount_percent);
        let ends = if !deal.sale_ends_label.is_empty() {
            deal.sale_ends_label.as_str()
        } else {
            deal.sale_ends.as_str()
        };

        let loaded_cover = deal.image.as_ref().and_then(|img| {
            img.small_src
                .as_deref()
                .and_then(|s| state.loaded_media.get(s))
                .filter(|i| i.error().is_none() && i.is_ready())
                .or_else(|| {
                    state
                        .loaded_media
                        .get(&img.src)
                        .filter(|i| i.error().is_none() && i.is_ready())
                })
        });
        let artwork = if let Some(handle) = loaded_cover {
            el().size(art_w, art_h)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(art_r)
                .clip_rounded(art_r)
                .child(assets::smooth_image_el(handle.pixels(), SurfaceFit::Fill))
        } else {
            el().size(art_w, art_h)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(art_r)
                .center()
                .child(
                    text(deal.name.chars().next().unwrap_or('★').to_string())
                        .font(theme.font_heading(ui_locale, 20.0))
                        .color(theme.accent),
                )
        };

        let mut copy = if is_desktop {
            col().w(0.0).grow(1.0).min_w(0.0).gap(3.0)
        } else {
            col().w_full().min_w(0.0).gap(3.0)
        }
        .child(
            text(&deal.name)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .wrap(),
        );
        if !ends.is_empty() {
            let trimmed_ends = ends.trim();
            let already_prefixed = trimmed_ends.starts_with("Ends")
                || trimmed_ends.starts_with("ends")
                || trimmed_ends.starts_with("截止");
            let ends_text = if already_prefixed {
                trimmed_ends.to_string()
            } else {
                format!("{}: {trimmed_ends}", tr_or(locale, "Ends", "截止"))
            };
            copy = copy.child(
                text(ends_text)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
        }

        let mut price_col = col().gap(3.0);
        if is_desktop {
            price_col = price_col.items_end();
        } else {
            price_col = price_col.w_full().min_w(0.0).items_start();
        }
        price_col = price_col.child(
            row()
                .flex_wrap()
                .items_center()
                .gap(6.0)
                .child(
                    Badge::new(&disc, theme, ui_locale)
                        .tone(BadgeTone::Accent)
                        .build(),
                )
                .child(
                    text(&deal.price)
                        .font(theme.font_body_strong())
                        .color(theme.gain_loss(true, ui_locale)),
                ),
        );
        if !deal.original_price.is_empty() {
            price_col = price_col.child(
                text(format!(
                    "{} {}",
                    tr_or(locale, "was", "原价"),
                    deal.original_price
                ))
                .font(theme.font_caption())
                .color(theme.muted),
            );
        }

        let item_row = if is_desktop {
            bordered_item_row(&format!("{key_prefix}-{idx}"), is_desktop, theme)
                .gap(14.0)
                .child(artwork)
                .child(copy)
                .child(price_col)
        } else {
            let stacked = col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .child(copy)
                .child(price_col);
            bordered_item_row(&format!("{key_prefix}-{idx}"), is_desktop, theme)
                .gap(12.0)
                .child(artwork)
                .child(stacked)
        };

        list = list.child(item_row);
    }

    list
}
