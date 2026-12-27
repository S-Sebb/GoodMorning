//! v0.22-authentic rounded bordered cards for Schedule Events, Agenda,
//! Decisions/Reminders, Errands, Anime Episodes (2-col), and Game Deals (2-col).

use std::collections::BTreeSet;

use gm_core::appearance::Locale;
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
use rune::{Color, El, SurfaceFit, col, el, row, text};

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

/// Renders a clean borderless day subheading (`Today — Tuesday, October 13`).
fn render_day_banner(label: &str, theme: &Theme, ui_locale: UiLocale) -> El {
    el().w_full().pt(4.0).pb(2.0).child(
        text(label)
            .font(theme.font_eyebrow(ui_locale))
            .color(theme.muted)
            .wrap(),
    )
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

/// Wraps `inner` in a v0.22 rounded bordered surface card with a 3pt left vertical accent rail.
/// Adapts to a flat notched frame in `StyleKind::Pixel`.
fn accent_rail_card(
    key: String,
    inner: El,
    rail_color: Color,
    theme: &Theme,
    pad_x: f32,
    pad_y: f32,
    reduced_motion: bool,
) -> El {
    let mut card = match theme.style {
        StyleKind::Soft => col()
            .key(key)
            .w_full()
            .min_w(0.0)
            .pl(pad_x + 3.0)
            .pr(pad_x)
            .py(pad_y)
            .fill(theme.surface)
            .border(1.0, theme.line)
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
            col()
                .key(key)
                .w_full()
                .min_w(0.0)
                .pl(pad_x + 3.0 + theme.pixel_unit)
                .pr(pad_x + theme.pixel_unit)
                .py(pad_y + theme.pixel_unit),
            theme.surface,
            theme.outline,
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

/// Wraps two cards into a balanced 2-column row (`>= 2` items) or leaves a lone card full-width.
fn layout_two_col(key_prefix: &str, mut cards: Vec<El>, gap: f32) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(gap);
    let mut iter = cards.drain(..);
    while let Some(first) = iter.next() {
        if let Some(second) = iter.next() {
            stack = stack.child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(gap)
                    .child(first.w(0.0).grow(1.0).min_w(0.0))
                    .child(second.w(0.0).grow(1.0).min_w(0.0)),
            );
        } else {
            stack = stack.child(first.w_full().min_w(0.0));
        }
    }
    stack
}

// ---------------------------------------------------------------------------
// Events & Agenda (`.agenda-event` rounded bordered cards with 3pt left rail)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_events_block(
    key_prefix: &str,
    block: &EventsBlock,
    section: &BriefingSection,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
    let detail_font = TextStyle::new(14.5, 400.0).family(FAMILY_SANS);
    let pad_x = if is_desktop { 16.0 } else { 14.0 };
    let pad_y = if is_desktop { 14.0 } else { 12.0 };

    if let Some(rain) = &block.rain_marker {
        let lbl = format!(
            "{} · {}",
            tr_or(locale, "Rain expected", "预计降雨"),
            rain.time
        );
        stack = stack.child(text(lbl).font(theme.font_caption()).color(theme.rain));
    }

    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0).gap(10.0);
        if !day.label.trim().is_empty() && !day_banner_duplicates_section(&day.label, section) {
            day_col = day_col.child(render_day_banner(
                &localize_day_label(locale, &day.label),
                theme,
                ui_locale,
            ));
        }
        // Show overlap warning once per conflicting pair instead of repeating on both events!
        let mut shown_pairs: BTreeSet<(String, String)> = BTreeSet::new();
        for (e_idx, ev) in day.events.iter().enumerate() {
            let time_label = if ev.all_day {
                tr(locale, "All day")
            } else if ev.unknown_time {
                tr(locale, "TBC")
            } else {
                ev.time.clone()
            };

            let mut head_line = row().w_full().flex_wrap().items_center().gap(8.0);
            if !time_label.is_empty() {
                head_line = head_line.child(text(&time_label).font(theme.font_caption()).color(
                    if ev.unknown_time {
                        theme.warning
                    } else {
                        theme.accent
                    },
                ));
            }
            head_line = head_line.child(
                text(&ev.title)
                    .font(theme.font_card_title())
                    .color(theme.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );

            let mut detail_col = col().w_full().min_w(0.0).gap(6.0).child(head_line);

            let mut meta_parts = Vec::new();
            if !ev.place.trim().is_empty() {
                meta_parts.push(ev.place.trim().to_string());
            }
            if !ev.preparation.trim().is_empty() {
                meta_parts.push(ev.preparation.trim().to_string());
            }
            if !meta_parts.is_empty() {
                detail_col = detail_col.child(
                    text(meta_parts.join(" · "))
                        .font(detail_font)
                        .color(theme.muted)
                        .wrap(),
                );
            }

            let fresh_overlaps: Vec<&str> = ev
                .overlaps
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
                .collect();
            if !fresh_overlaps.is_empty() {
                let prefix = if theme.is_pixel() { "! " } else { "⚠ " };
                let overlap_lbl = format!(
                    "{prefix}{} {}",
                    tr_or(locale, "Overlaps", "时间冲突"),
                    fresh_overlaps.join(", ")
                );
                detail_col = detail_col.child(
                    text(overlap_lbl)
                        .font(theme.font_caption())
                        .color(theme.warning)
                        .wrap(),
                );
            }

            let rail_color = if !ev.overlaps.is_empty() {
                theme.warning
            } else if ev.all_day {
                theme.accent
            } else {
                theme.key
            };

            let ev_card = accent_rail_card(
                format!("{key_prefix}-d{d_idx}-e{e_idx}"),
                detail_col,
                rail_color,
                theme,
                pad_x,
                pad_y,
                reduced_motion,
            );
            day_col = day_col.child(ev_card);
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
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
    let detail_font = TextStyle::new(14.5, 400.0).family(FAMILY_SANS);
    let pad_x = if is_desktop { 16.0 } else { 14.0 };
    let pad_y = if is_desktop { 14.0 } else { 12.0 };

    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0).gap(10.0);
        if !day.label.trim().is_empty() {
            day_col = day_col.child(render_day_banner(
                &localize_day_label(locale, &day.label),
                theme,
                ui_locale,
            ));
        }
        for (i_idx, item) in day.items.iter().enumerate() {
            let mut head = row().w_full().flex_wrap().items_center().gap(8.0);
            if !item.time.trim().is_empty() {
                head = head.child(
                    text(&item.time)
                        .font(theme.font_caption())
                        .color(theme.accent),
                );
            }
            head = head.child(
                text(&item.event)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
            let mut body = col().w_full().min_w(0.0).gap(4.0).child(head);
            let mut sub = Vec::new();
            if !item.place.trim().is_empty() {
                sub.push(item.place.trim());
            }
            if !item.preparation.trim().is_empty() {
                sub.push(item.preparation.trim());
            }
            if !sub.is_empty() {
                body = body.child(
                    text(sub.join(" · "))
                        .font(detail_font)
                        .color(theme.muted)
                        .wrap(),
                );
            }
            let agenda_card = accent_rail_card(
                format!("{key_prefix}-d{d_idx}-i{i_idx}"),
                body,
                theme.accent,
                theme,
                pad_x,
                pad_y,
                reduced_motion,
            );
            day_col = day_col.child(agenda_card);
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
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);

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

        let mut head = row().w_full().flex_wrap().items_center().gap(6.0);
        head = head.child(
            text(&item.title)
                .font(theme.font_body_strong())
                .color(if is_closed { theme.muted } else { theme.ink })
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
        for tag in &item.meta {
            if !tag.trim().is_empty() {
                head = head.child(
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
        inner = inner.child(head);

        if !item.notes.is_empty() {
            for note in &item.notes {
                inner = inner.child(text(note).font(theme.font_body()).color(theme.muted).wrap());
            }
        } else if !item.detail.trim().is_empty() {
            inner = inner.child(
                text(&item.detail)
                    .font(theme.font_body())
                    .color(theme.muted)
                    .wrap(),
            );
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
            rail_color,
            theme,
            16.0,
            14.0,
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
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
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
            theme.accent,
            theme,
            16.0,
            14.0,
            reduced_motion,
        ));
    }
    stack
}

// ---------------------------------------------------------------------------
// Episodes & Deals (2-col rounded bordered cards; lone item spans full width)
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
    paired: bool,
) -> El {
    let cover_r = if theme.is_pixel() { 0.0 } else { 10.0 };
    let card_r = if theme.is_pixel() { 0.0 } else { 14.0 };
    let (cover_w, cover_h) = if is_desktop {
        (84.0, 118.0)
    } else {
        (64.0, 90.0)
    };
    let mut cards = Vec::with_capacity(block.items.len());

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
                .or_else(|| state.loaded_media.get(&img.src))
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
                        .font(theme.font_heading(ui_locale, 24.0))
                        .color(theme.accent),
                )
        };

        let inner = row()
            .w_full()
            .min_w(0.0)
            .items_start()
            .gap(16.0)
            .child(cover)
            .child(info);

        let card = match theme.style {
            StyleKind::Soft => col()
                .key(format!("{key_prefix}-{idx}"))
                .w_full()
                .min_w(0.0)
                .padding(16.0)
                .fill(theme.surface)
                .border(1.0, theme.line)
                .radius(card_r)
                .child(inner),
            StyleKind::Pixel => attach_flat_notched_frame(
                col()
                    .key(format!("{key_prefix}-{idx}"))
                    .w_full()
                    .min_w(0.0)
                    .padding(14.0 + theme.pixel_unit),
                theme.surface,
                theme.outline,
                theme.pixel_unit,
            )
            .child(inner),
        };
        cards.push(card);
    }

    if is_desktop && !paired {
        layout_two_col(key_prefix, cards, 16.0)
    } else {
        let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
        for card in cards {
            stack = stack.child(card);
        }
        stack
    }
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
    paired: bool,
) -> El {
    let card_r = if theme.is_pixel() { 0.0 } else { 14.0 };
    let use_two_col = is_desktop && !paired;
    let banner_h = if block.items.len() == 1 || !use_two_col {
        160.0
    } else {
        112.0
    };
    let mut cards = Vec::with_capacity(block.items.len());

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
                .or_else(|| state.loaded_media.get(&img.src))
        });
        let banner = if let Some(handle) = loaded_cover {
            el().w_full()
                .h(banner_h)
                .fill(theme.wash)
                .clip_rounded(card_r)
                .child(assets::smooth_image_el(handle.pixels(), SurfaceFit::Fill))
        } else {
            el().w_full().h(banner_h).fill(theme.wash).center().child(
                text(deal.name.chars().next().unwrap_or('★').to_string())
                    .font(theme.font_heading(ui_locale, 28.0))
                    .color(theme.accent),
            )
        };

        let mut price_row = row()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(8.0)
            .child(
                Badge::new(&disc, theme, ui_locale)
                    .tone(BadgeTone::Accent)
                    .build(),
            )
            .child(
                text(&deal.price)
                    .font(theme.font_body_strong())
                    .color(theme.success),
            );
        if !deal.original_price.is_empty() {
            price_row = price_row.child(
                text(format!(
                    "({} {})",
                    tr_or(locale, "was", "原价"),
                    deal.original_price
                ))
                .font(theme.font_caption())
                .color(theme.muted),
            );
        }

        let mut copy = col()
            .w_full()
            .min_w(0.0)
            .px(16.0)
            .py(14.0)
            .gap(8.0)
            .child(
                text(&deal.name)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .wrap(),
            )
            .child(price_row);
        if !ends.is_empty() {
            copy = copy.child(
                text(format!("{}: {ends}", tr_or(locale, "Ends", "截止")))
                    .font(theme.font_caption())
                    .color(theme.muted),
            );
        }

        let card = match theme.style {
            StyleKind::Soft => col()
                .key(format!("{key_prefix}-{idx}"))
                .w_full()
                .min_w(0.0)
                .fill(theme.surface)
                .border(1.0, theme.line)
                .radius(card_r)
                .clip_rounded(card_r)
                .child(banner)
                .child(copy),
            StyleKind::Pixel => attach_flat_notched_frame(
                col()
                    .key(format!("{key_prefix}-{idx}"))
                    .w_full()
                    .min_w(0.0),
                theme.surface,
                theme.outline,
                theme.pixel_unit,
            )
            .child(banner)
            .child(copy),
        };
        cards.push(card);
    }

    if use_two_col {
        layout_two_col(key_prefix, cards, 16.0)
    } else {
        let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
        for card in cards {
            stack = stack.child(card);
        }
        stack
    }
}
