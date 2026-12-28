//! Location search & city/timezone picker modal (`gm_app::views::location`).
//!
//! Renders inside a `DrawerSheet` (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss) with:
//! - `DeskIcon::Location` header & current city/offset badge (`London · UTC+01:00`),
//! - Debounced search `TextInputBox` (`on_query_changed`, `tick_location_debounce(elapsed_ms)`),
//! - Selectable candidate list showing city label & UTC offset / timezone,
//! - Save button emitting `AppCommand::SaveLocation`.

use gm_ui::assets::{self, AssetRegistry, DeskIcon};
use gm_ui::motion;
use gm_ui::theme::{StyleKind, Theme};
use gm_ui::widgets::{
    ButtonKind, DrawerSheet, TactileButton, ThemedScrollPane, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, LineCap, Shape, canvas_with, col, el, row, spacer, text, text_input};

use crate::state::GoodMorningAppState;
use crate::{tr, tr_or};

/// Renders the Location search & picker modal drawer (`DrawerSheet`).
pub fn location_modal(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let max_w = (viewport.0 - 24.0).clamp(280.0, 500.0);
    let results_max_h = (viewport.1 - 300.0).clamp(140.0, 420.0);

    let title = tr_or(locale, "Location & time zone", "位置与时区");
    let current_summary = state.location.current_summary();

    let mut header_row = row().w_full().items_center().gap(8.0);
    if let Some(reg) = assets {
        header_row = header_row.child(assets::desk_icon_el(reg, DeskIcon::Location, 20.0));
    }
    header_row = header_row.child(
        text(if current_summary.is_empty() {
            tr_or(locale, "No city saved yet", "尚未设置所在城市")
        } else {
            super::wrappable_zone(&current_summary)
        })
        .font(theme.font_body_strong())
        .color(theme.ink)
        .grow(1.0)
        .min_w(0.0)
        .wrap(),
    );

    let dirty_edit = state.location.has_unobserved_edit();
    let is_searching = state.location.searching && !dirty_edit;
    let show_no_matches = state.location.no_matches && !dirty_edit;

    let search_lbl = if is_searching {
        tr_or(locale, "Searching…", "搜索中…")
    } else {
        tr(locale, "Search")
    };

    let placeholder = tr_or(
        locale,
        "Search city, e.g. London or Tokyo",
        "搜索城市，例如 London 或 上海",
    );
    let raw_input = text_input(&state.location.query, theme.font_body())
        .key("location-search-input")
        .label(tr_or(locale, "Search city", "搜索城市"))
        .placeholder(placeholder, theme.placeholder)
        .color(if state.location.saving {
            theme.muted
        } else {
            theme.ink
        })
        .no_focus_ring()
        .single_line()
        .w_full()
        .on_edit_opt(|s: &mut GoodMorningAppState| {
            if s.location.saving {
                return None;
            }
            let _ = s.location.sync_query_from_edit();
            Some(&mut s.location.query)
        })
        .on_submit(|s: &mut GoodMorningAppState, _| s.submit_location_search());

    let input_inner = row()
        .key("input-content")
        .w_full()
        .items_center()
        .child(raw_input);
    let search_input = match theme.style {
        StyleKind::Soft => row()
            .w_full()
            .min_h(40.0)
            .items_center()
            .px(12.0)
            .py(8.0)
            .fill(theme.field)
            .border(1.0, theme.line)
            .radius(theme.control_radius)
            .focus_within_ring(2.0, 1.0, theme.focus_ring)
            .child(input_inner),
        StyleKind::Pixel => attach_notched_frame(
            row()
                .w_full()
                .min_h(40.0)
                .items_center()
                .px(12.0 + theme.pixel_unit)
                .py(7.0 + theme.pixel_unit),
            theme.field,
            theme.bevel_low,
            theme.field,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            false,
        )
        .focus_within_ring(2.0, 1.0, theme.focus_ring)
        .child(input_inner),
    };

    let search_row = row()
        .key("location-search-row")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(col().grow(1.0).min_w(0.0).child(search_input))
        .child(
            TactileButton::new("location-search-btn", &search_lbl, theme, ui_locale)
                .kind(ButtonKind::Secondary)
                .enabled(!state.location.saving && !is_searching)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.submit_location_search()),
        );

    let mut body = col()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(header_row)
        .child(search_row);

    // Search results list (selectable rows with checkmark + UTC offset)
    if state.location.results_match_query() {
        let mut results_col = col().key("location-results-list").w_full().gap(4.0);
        for (idx, cand) in state.location.results.iter().enumerate() {
            let selected = state.location.selected_index == Some(idx);
            let name = if !cand.label.is_empty() {
                cand.label.clone()
            } else {
                cand.city.clone()
            };
            let meta = if !cand.offset.is_empty() {
                format!("{} · {}", cand.timezone, cand.offset)
            } else {
                cand.timezone.clone()
            };

            let mut inner = row().w_full().min_w(0.0).items_center().gap(8.0).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(name.clone())
                            .font(if selected {
                                theme.font_body_strong()
                            } else {
                                theme.font_body()
                            })
                            .color(theme.ink)
                            .wrap(),
                    )
                    .child(
                        text(super::wrappable_zone(&meta))
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .wrap(),
                    ),
            );
            if selected {
                let check_c = theme.accent;
                let check_icon = canvas_with(move |_, _| {
                    Shape::with_capacity(2).view_box(16.0, 16.0).stroke_svg(
                        "M3.2 8.4 L6.5 11.7 L12.8 4.4",
                        2.0,
                        LineCap::Round,
                        check_c,
                    )
                })
                .a11y_hidden()
                .size(16.0, 16.0);
                inner = inner.child(check_icon);
            }

            let mut base = el()
                .key(format!("location-candidate-{idx}"))
                .role("button")
                .label(name)
                .checked(selected)
                .focusable(true)
                .w_full()
                .min_h(46.0)
                .px(10.0)
                .py(9.0)
                .hit()
                .cursor(Cursor::Pointer)
                .hover_brightness(1.04)
                .press_brightness(0.95)
                .focus_ring(2.0, 1.0, theme.focus_ring);
            if reduced_motion {
                base = base.instant_changes();
            } else {
                base = base
                    .press_offset(0.0, 1.0)
                    .press_motion(motion::PRESS_DOWN, motion::SNAP);
            }
            if selected {
                base =
                    base.fill(theme.accent_wash)
                        .radius(if theme.is_pixel() { 0.0 } else { 10.0 });
            }

            let item = base
                .on_press(move |s: &mut GoodMorningAppState| {
                    s.location.selected_index = Some(idx);
                })
                .on_a11y_action(
                    move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                        if action == A11yAction::Click {
                            s.location.selected_index = Some(idx);
                            true
                        } else {
                            false
                        }
                    },
                )
                .child(inner);

            results_col = results_col.child(item);
        }

        body = body.child(
            ThemedScrollPane::new("location-results-scroll", theme)
                .max_h(results_max_h)
                .reduced_motion(reduced_motion)
                .build(results_col),
        );
    } else if show_no_matches {
        body = body.child(
            text(tr_or(
                locale,
                "No matching places found. Try adding the country.",
                "未找到匹配的城市，可以尝试加上国家名称。",
            ))
            .font(theme.font_caption())
            .color(theme.muted)
            .wrap(),
        );
    }

    if !dirty_edit && let Some((msg, is_err)) = state.location.notice.as_ref() {
        body = body.child(
            text(msg)
                .key("location-feedback-text")
                .font(theme.font_caption())
                .color(if *is_err {
                    theme.danger
                } else {
                    theme.accent_badge_ink
                })
                .wrap(),
        );
    }

    let can_save = !state.location.saving
        && (state.location.selected_candidate().is_some()
            || !state.location.query.text.trim().is_empty());
    let save_lbl = if state.location.saving {
        tr_or(locale, "Saving location…", "正在保存位置…")
    } else {
        tr_or(locale, "Save location", "保存位置")
    };

    body = body.child(
        row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(spacer())
            .child(
                TactileButton::new("location-save-btn", &save_lbl, theme, ui_locale)
                    .kind(ButtonKind::Primary)
                    .enabled(can_save)
                    .reduced_motion(reduced_motion)
                    .build(|s: &mut GoodMorningAppState| s.save_selected_location()),
            ),
    );

    let mut sheet = DrawerSheet::new("location-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
        .reduced_motion(reduced_motion);
    if let Some(return_focus) = state.location.return_focus.as_deref() {
        let resolved = if viewport.0 < crate::shell::DESKTOP_NAV_BREAKPOINT
            && return_focus == "top-settings-btn"
        {
            "nav-more"
        } else {
            return_focus
        };
        sheet = sheet.focus_return(resolved);
    }
    sheet.build(|s: &mut GoodMorningAppState| s.close_overlay(), body)
}
