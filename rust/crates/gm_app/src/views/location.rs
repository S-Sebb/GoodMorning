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
    Badge, BadgeTone, ButtonKind, DrawerSheet, TactileButton, ThemedScrollPane,
    attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, col, el, row, spacer, text, text_input};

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
    let results_max_h = (viewport.1 * 0.42).clamp(140.0, 320.0);

    let title = tr_or(locale, "Location & time zone", "位置与时区");
    let current_summary = state.location.current_summary();

    let mut header_row = row().w_full().items_center().gap(10.0);
    if let Some(reg) = assets {
        header_row = header_row.child(assets::desk_icon_el(reg, DeskIcon::Location, 24.0));
    }
    header_row = header_row.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(if current_summary.is_empty() {
                    tr_or(locale, "No city saved yet", "尚未设置所在城市")
                } else {
                    current_summary
                })
                .font(theme.font_body_strong())
                .color(theme.ink),
            )
            .child(
                text(tr_or(
                    locale,
                    "Updates weather, air quality, and local time across all pages.",
                    "同步更新天气、空气质量数据源与本地时区。",
                ))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
            ),
    );

    let search_lbl = if state.location.searching {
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
        .min_h(20.0)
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
                .enabled(!state.location.saving && !state.location.searching)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.submit_location_search()),
        );

    let mut body = col()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(header_row)
        .child(search_row);

    // Search results list (only shown when matching the active input query)
    if state.location.results_match_query() {
        let mut results_col = col().key("location-results-list").w_full().gap(6.0);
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
            let title_ink = if selected { theme.key_ink } else { theme.ink };
            let sub_ink = if selected {
                theme.key_ink.alpha(0.85)
            } else {
                theme.muted
            };

            let pick_lbl = if selected {
                tr_or(locale, "Selected", "已选")
            } else {
                tr_or(locale, "Pick", "选择")
            };
            let inner = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(name.clone())
                                .font(theme.font_body_strong())
                                .color(title_ink)
                                .wrap(),
                        )
                        .child(text(meta).font(theme.font_caption()).color(sub_ink).wrap()),
                )
                .child(
                    Badge::new(&pick_lbl, theme, ui_locale)
                        .tone(if selected {
                            BadgeTone::Neutral
                        } else {
                            BadgeTone::Accent
                        })
                        .build(),
                );

            let mut base = el()
                .key(format!("location-candidate-{idx}"))
                .role("button")
                .label(name)
                .checked(selected)
                .focusable(true)
                .w_full()
                .min_h(46.0)
                .hit()
                .cursor(Cursor::Pointer)
                .hover_brightness(1.04)
                .press_brightness(0.95)
                .focus_ring(2.0, 2.0, theme.focus_ring);
            if reduced_motion {
                base = base.instant_changes();
            } else {
                base = base
                    .press_offset(0.0, 1.0)
                    .press_motion(motion::PRESS_DOWN, motion::SNAP);
            }

            let row_btn = match (theme.style, selected) {
                (StyleKind::Soft, true) => base.px(12.0).py(10.0).fill(theme.key).radius(12.0),
                (StyleKind::Soft, false) => base
                    .px(12.0)
                    .py(10.0)
                    .fill(theme.field)
                    .border(1.0, theme.line)
                    .radius(12.0),
                (StyleKind::Pixel, true) => attach_notched_frame(
                    base.px(10.0 + theme.pixel_unit).py(9.0 + theme.pixel_unit),
                    theme.key,
                    theme.key_high,
                    theme.key_low,
                    theme.outline,
                    theme.drop_shadow,
                    theme.pixel_unit,
                    true,
                ),
                (StyleKind::Pixel, false) => attach_notched_frame(
                    base.px(10.0 + theme.pixel_unit).py(9.0 + theme.pixel_unit),
                    theme.field,
                    theme.bevel_high,
                    theme.bevel_low,
                    theme.outline,
                    theme.drop_shadow,
                    theme.pixel_unit,
                    false,
                ),
            };

            let item = row_btn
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
                .build(results_col),
        );
    } else if state.location.no_matches {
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

    if let Some((msg, is_err)) = state.location.notice.as_ref() {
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

    DrawerSheet::new("location-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
        .focus_return("top-settings-btn")
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.close_overlay(), body)
}
