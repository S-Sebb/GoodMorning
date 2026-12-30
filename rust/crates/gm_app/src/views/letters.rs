//! Cozy Weekly Letters archive & warm parchment stationery reader (`gm_app::views::letters`).
//!
//! Renders GoodMorning's `/letters` view directly over the shared scenic `SceneBackdrop`:
//! - `EditorialSectionHeader` with `DeskIcon::Letters`,
//! - Responsive weekly archive selector (`LetterWeekSummary` localized in EN & `zh-CN` without reload),
//! - Warm stationery letter card featuring italic `Lora` opening, 3 pastel summary count tiles
//!   (`Finished`, `Habits`, `Ideas`), project-grouped finished tasks with `TaskCheckMarker::Done`,
//!   habits streak cards, saved ideas, next-week schedule/deadlines preview, and warm italic
//!   `signoff` + smiling `PortraitAvatar` signature!

use gm_core::appearance::Locale;
use gm_core::secondary::{LetterWeekSummary, WeeklyLetter};
use gm_ui::assets::{self, AssetRegistry, DeskIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    ButtonKind, EditorialSectionHeader, EmptyState, LoadingSkeleton, PortraitAvatar,
    QUICK_CHAT_FLOAT_MIN_W, SectionHeaderIcon, SpeechBubbleCard, SpeechTailSide, SurfaceCard,
    TactileButton, TaskCheckMarker, TaskMarkerStatus, ThemedScrollPane, attach_flat_notched_frame,
    attach_notched_frame, scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, col, el, row, text};

use crate::shell::DESKTOP_NAV_BREAKPOINT;
use crate::state::{AppCommand, GoodMorningAppState};
use crate::{tr, tr_or};

/// Renders the full Weekly Letters route inside the unified GoodMorning shell.
pub fn letters_view(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_desktop = viewport.0 >= DESKTOP_NAV_BREAKPOINT;
    let pad_x = if viewport.0 >= 1200.0 {
        48.0
    } else if is_desktop {
        32.0
    } else {
        16.0
    };
    let show_qc_pill = !state.is_offline_route() && viewport.0 >= QUICK_CHAT_FLOAT_MIN_W;
    let pad_bottom = state.letters_bottom_pad();

    let header_icon = assets.map(|reg| SectionHeaderIcon::Desk(reg.desk_icon(DeskIcon::Letters)));

    // Archive (280) + gap (24) + reading column (720), centered as one spread.
    let mut spread = col()
        .key("letters-spread")
        .w_full()
        .max_w(1024.0)
        .min_w(0.0)
        .gap(if is_desktop { 22.0 } else { 14.0 });

    spread = spread.child(scenic_header_panel(
        "letters-header-backing",
        theme,
        if is_desktop { 10.0 } else { 8.0 },
        EditorialSectionHeader::new(
            "",
            &tr_or(locale, "Weekly letters", "每周来信"),
            header_icon,
            theme,
            ui_locale,
        )
        .compact(!is_desktop)
        .tint(theme.section_tints.other)
        .build(),
    ));

    if let Some(err) = state.letters.error.as_deref() {
        spread = spread.child(
            SurfaceCard::new(theme)
                .key("letters-error-card")
                .accent_bar(theme.danger)
                .padding(if is_desktop { 24.0 } else { 16.0 })
                .build_with(
                    row()
                        .w_full()
                        .items_center()
                        .gap(12.0)
                        .child(
                            text(err)
                                .font(theme.font_body())
                                .color(theme.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                        .child(
                            TactileButton::new(
                                "letters-retry-btn",
                                &tr_or(locale, "Retry", "重试"),
                                theme,
                                ui_locale,
                            )
                            .kind(ButtonKind::Secondary)
                            .reduced_motion(reduced_motion)
                            .build(|s: &mut GoodMorningAppState| {
                                s.letters.loading = true;
                                s.letters.error = None;
                                if let Some(week) = s.letters.selected_week.clone() {
                                    s.push_command(AppCommand::FetchLetter { week });
                                } else {
                                    s.push_command(AppCommand::FetchLetters);
                                }
                            }),
                        ),
                ),
        );
    }

    if state.letters.loading && state.letters.data.is_none() {
        spread = spread.child(
            SurfaceCard::new(theme)
                .key("letters-loading")
                .padding(if is_desktop { 26.0 } else { 20.0 })
                .build_with(LoadingSkeleton::new("letters-skel", 5, theme).build()),
        );
    } else if let Some(data) = state.letters.data.as_ref() {
        if !data.enabled {
            spread = spread.child(
                EmptyState::new(
                    "letters-disabled",
                    &tr_or(locale, "Weekly letters are turned off", "每周来信尚未开启"),
                    &tr_or(
                        locale,
                        "You can turn Weekly letters on anytime in About me.",
                        "你可以随时在「关于我」中开启每周来信。",
                    ),
                    theme,
                    ui_locale,
                )
                .build(
                    assets.map(|reg| assets::desk_icon_el(reg, DeskIcon::Letters, 36.0)),
                    Some(
                        TactileButton::new(
                            "letters-open-about-btn",
                            &tr_or(locale, "Open About me", "前往「关于我」"),
                            theme,
                            ui_locale,
                        )
                        .kind(ButtonKind::Primary)
                        .reduced_motion(reduced_motion)
                        .build(|s: &mut GoodMorningAppState| {
                            s.navigate(gm_core::appearance::AppRoute::AboutMe);
                        }),
                    ),
                ),
            );
        } else if data.weeks.is_empty() && data.letter.is_none() {
            spread = spread.child(
                EmptyState::new(
                    "letters-empty",
                    &tr_or(locale, "Your first letter is on its way", "第一封来信正在准备中"),
                    &tr_or(
                        locale,
                        "After your first full week together, your secretary will leave a cozy summary letter here.",
                        "度过完整的第一周后，你的私人秘书会在这里为你留下一封温柔的周记来信。",
                    ),
                    theme,
                    ui_locale,
                )
                .build(
                    assets.map(|reg| assets::desk_icon_el(reg, DeskIcon::Letters, 36.0)),
                    None,
                ),
            );
        } else {
            let active_week = state
                .letters
                .selected_week
                .as_deref()
                .or(data.letter.as_ref().map(|l| l.week.as_str()));

            let selector = render_week_selector(
                &data.weeks,
                active_week,
                theme,
                locale,
                ui_locale,
                is_desktop,
                reduced_motion,
            );

            let letter_sheet = if let Some(letter) = data.letter.as_ref() {
                render_letter_sheet(
                    letter,
                    state,
                    theme,
                    locale,
                    ui_locale,
                    assets,
                    is_desktop,
                    reduced_motion,
                    data.weeks.is_empty(),
                )
            } else {
                SurfaceCard::new(theme)
                    .key("letters-sheet-loading")
                    .padding(if is_desktop { 28.0 } else { 22.0 })
                    .build_with(LoadingSkeleton::new("letter-body-skel", 4, theme).build())
            };

            if is_desktop && !data.weeks.is_empty() {
                spread = spread.child(
                    row()
                        .key("letters-desktop-split")
                        .w_full()
                        .min_w(0.0)
                        .gap(24.0)
                        .child(
                            col()
                                .key("letters-archive-rail")
                                .w(280.0)
                                .min_w(240.0)
                                .gap(12.0)
                                .child(scenic_header_panel(
                                    "letters-archive-heading-backing",
                                    theme,
                                    8.0,
                                    text(tr_or(locale, "Past letters", "往期来信"))
                                        .font(theme.font_eyebrow(ui_locale))
                                        .color(theme.muted),
                                ))
                                .child(selector),
                        )
                        .child(
                            col()
                                .key("letters-reader-pane")
                                .grow(1.0)
                                .min_w(0.0)
                                .max_w(720.0)
                                .child(letter_sheet),
                        ),
                );
            } else {
                if !data.weeks.is_empty() {
                    spread = spread.child(selector);
                }
                spread = spread.child(
                    col()
                        .key("letters-reader-pane")
                        .w_full()
                        .min_w(0.0)
                        .max_w(720.0)
                        .child(letter_sheet),
                );
            }
        }
    } else {
        spread = spread.child(
            EmptyState::new(
                "letters-unloaded",
                &tr_or(locale, "Weekly letters", "每周来信"),
                &tr_or(
                    locale,
                    "Load your saved Sunday letters to read back over recent weeks.",
                    "加载已保存的每周来信，回看近期的点滴进展。",
                ),
                theme,
                ui_locale,
            )
            .build(
                assets.map(|reg| assets::desk_icon_el(reg, DeskIcon::Letters, 36.0)),
                Some(
                    TactileButton::new(
                        "letters-load-btn",
                        &tr_or(locale, "Load letters", "加载来信"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Primary)
                    .reduced_motion(reduced_motion)
                    .build(|s: &mut GoodMorningAppState| {
                        s.letters.loading = true;
                        s.push_command(AppCommand::FetchLetters);
                    }),
                ),
            ),
        );
    }

    let page = col()
        .key("letters-page")
        .w_full()
        .max_w(1360.0)
        .min_w(0.0)
        .px(pad_x)
        .items_center()
        .pt(if is_desktop { 16.0 } else { 10.0 })
        .on_layout_tx(move |s: &mut GoodMorningAppState, rect, tx| {
            if !s.record_letters_layout(None, Some(rect[3]), show_qc_pill) {
                tx.live_only();
            }
        })
        .child(spread);

    let centered = col()
        .key("letters-center")
        .w_full()
        .min_w(0.0)
        .items_center()
        .pb(pad_bottom)
        .child(page);

    col()
        .key("letters-scroll-host")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .on_layout_tx(move |s: &mut GoodMorningAppState, rect, tx| {
            if !s.record_letters_layout(Some(rect[3]), None, show_qc_pill) {
                tx.live_only();
            }
        })
        .child(
            ThemedScrollPane::new("letters-scroll", theme)
                .show_scrollbar(is_desktop)
                .reduced_motion(reduced_motion)
                .build(centered),
        )
}

fn render_week_selector(
    weeks: &[LetterWeekSummary],
    active_week: Option<&str>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    vertical: bool,
    reduced_motion: bool,
) -> El {
    let mut container = if vertical {
        col().key("letters-week-list").w_full().gap(8.0)
    } else {
        row()
            .key("letters-week-list")
            .items_center()
            .py(2.0)
            .gap(8.0)
    };

    for summary in weeks {
        let selected = active_week == Some(summary.week.as_str());
        let name = summary.names.for_locale(locale);
        let range = summary.ranges.for_locale(locale);
        let key = format!("letter-week-{}", summary.week);
        let week_id = summary.week.clone();

        let title_ink = if selected { theme.key_ink } else { theme.ink };
        let sub_ink = if selected {
            theme.key_ink.alpha(0.85)
        } else {
            theme.muted
        };

        let inner = if vertical {
            col()
                .w_full()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(name)
                        .font(if selected {
                            theme.font_body_strong()
                        } else {
                            theme.font_body()
                        })
                        .color(title_ink)
                        .wrap(),
                )
                .child(text(range).font(theme.font_caption()).color(sub_ink))
        } else {
            // Compact single-line phone archive chip (`Oct 5–11`).
            el().center().child(
                text(range)
                    .font(theme.font_label(ui_locale))
                    .color(title_ink),
            )
        };

        let mut base = el()
            .key(key)
            .role("button")
            .label(format!("{name} · {range}"))
            .checked(selected)
            .focusable(true)
            .min_h(if vertical { 42.0 } else { 36.0 })
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 2.0, theme.focus_ring);

        if vertical {
            base = base.w_full();
        }
        if reduced_motion {
            base = base
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            base = base
                .hover_scale(1.01)
                .hover_motion(motion::HOVER_SPRING, motion::HOVER_SPRING)
                .press_offset(0.0, 1.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        let card = if vertical {
            match (theme.style, selected) {
                (StyleKind::Soft, true) => base.padding(16.0).fill(theme.key).radius(12.0),
                (StyleKind::Soft, false) => base
                    .padding(16.0)
                    .fill(theme.field)
                    .border(1.0, theme.line)
                    .radius(12.0),
                (StyleKind::Pixel, true) => attach_notched_frame(
                    base.padding(14.0 + theme.pixel_unit),
                    theme.key,
                    theme.key_high,
                    theme.key_low,
                    theme.outline,
                    theme.drop_shadow,
                    theme.pixel_unit,
                    true,
                ),
                (StyleKind::Pixel, false) => attach_flat_notched_frame(
                    base.padding(14.0 + theme.pixel_unit),
                    theme.field,
                    theme.line,
                    theme.pixel_unit,
                ),
            }
        } else {
            match (theme.style, selected) {
                (StyleKind::Soft, true) => base
                    .px(13.0)
                    .py(7.0)
                    .fill(theme.key)
                    .radius(theme.pill_radius),
                (StyleKind::Soft, false) => base
                    .px(13.0)
                    .py(7.0)
                    .fill(theme.field)
                    .border(1.0, theme.line)
                    .radius(theme.pill_radius),
                (StyleKind::Pixel, true) => attach_notched_frame(
                    base.px(11.0 + theme.pixel_unit).py(6.0 + theme.pixel_unit),
                    theme.key,
                    theme.key_high,
                    theme.key_low,
                    theme.outline,
                    theme.drop_shadow,
                    theme.pixel_unit,
                    true,
                ),
                (StyleKind::Pixel, false) => attach_flat_notched_frame(
                    base.px(11.0 + theme.pixel_unit).py(6.0 + theme.pixel_unit),
                    theme.field,
                    theme.line,
                    theme.pixel_unit,
                ),
            }
        };

        let week_press = week_id.clone();
        let pill = card
            .on_press(move |s: &mut GoodMorningAppState| s.select_letter_week(week_press.clone()))
            .on_a11y_action(
                move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        s.select_letter_week(week_id.clone());
                        true
                    } else {
                        false
                    }
                },
            )
            .child(inner);

        container = container.child(pill);
    }

    if vertical {
        container
    } else {
        el().key("letters-week-scroll")
            .w_full()
            .min_w(0.0)
            .scroll_x()
            .scroll_edge_fade(14.0)
            .child(container)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_letter_sheet(
    letter: &WeeklyLetter,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_desktop: bool,
    reduced_motion: bool,
    show_range_in_sheet: bool,
) -> El {
    let name = letter.names.for_locale(locale);
    let range = letter.ranges.for_locale(locale);

    let mut body = col()
        .key("weekly-letter-sheet-body")
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 22.0 } else { 16.0 });

    // Stationery masthead: title (+ muted date range only when archive selector isn't already showing it)
    let mut masthead = col().w_full().gap(3.0).child(
        text(name)
            .font(theme.font_display(ui_locale, if is_desktop { 26.0 } else { 21.0 }))
            .color(theme.ink)
            .wrap(),
    );
    if show_range_in_sheet {
        masthead = masthead.child(text(range).font(theme.font_caption()).color(theme.muted));
    }
    let mut masthead_row = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(12.0)
        .child(masthead.grow(1.0).min_w(0.0));
    if let Some(reg) = assets {
        // Postage-stamp corner, like the top of a real letter.
        let stamp = el()
            .a11y_hidden()
            .shrink_by(0.0)
            .size(
                if is_desktop { 52.0 } else { 42.0 },
                if is_desktop { 58.0 } else { 46.0 },
            )
            .center();
        let stamp = match theme.style {
            StyleKind::Soft => stamp
                .fill(theme.accent_wash)
                .border(1.5, theme.tint_line(theme.accent))
                .radius(6.0),
            StyleKind::Pixel => {
                attach_flat_notched_frame(stamp, theme.accent_wash, theme.outline, theme.pixel_unit)
            }
        };
        masthead_row = masthead_row.child(stamp.child(assets::desk_icon_el(
            reg,
            DeskIcon::Letters,
            if is_desktop { 30.0 } else { 24.0 },
        )));
    }
    body = body.child(masthead_row);

    // Aria portrait + tailed speech bubble for the opening note
    if !letter.opening.trim().is_empty() {
        let mut opening_row = row().w_full().min_w(0.0).items_start().gap(10.0);
        if let Some(reg) = assets {
            opening_row = opening_row.child(
                PortraitAvatar::new(
                    reg,
                    state.secretary_avatar(),
                    if is_desktop { 48.0 } else { 38.0 },
                    theme,
                )
                .custom_image(state.active_custom_avatar_profile())
                .ring(theme.line)
                .build(),
            );
        }
        opening_row = opening_row.child(
            SpeechBubbleCard::new(theme)
                .key("letter-opening-note")
                .tail_side(SpeechTailSide::Left)
                .pointer_y(14.0)
                .padding(12.0)
                .build(
                    text(&letter.opening)
                        .font(theme.font_commentary(ui_locale))
                        .color(theme.ink)
                        .w_full()
                        .min_w(0.0)
                        .wrap(),
                )
                .grow(1.0)
                .min_w(0.0),
        );
        body = body.child(opening_row);
    }

    // Chips only for non-zero categories so quiet weeks stay warm and celebratory.
    let mut counts_line = row()
        .key("letter-counts-row")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .gap(if is_desktop { 10.0 } else { 6.0 });
    let mut count_items: Vec<(DeskIcon, String)> = Vec::new();
    if letter.counts.finished > 0 {
        count_items.push((
            DeskIcon::Done,
            match locale {
                Locale::En => format!("{} finished", letter.counts.finished),
                Locale::ZhCn => format!("完成 {} 项", letter.counts.finished),
            },
        ));
    }
    if letter.counts.habits > 0 {
        count_items.push((
            DeskIcon::Habit,
            match locale {
                Locale::En => {
                    let n = letter.counts.habits;
                    format!("{n} {}", if n == 1 { "habit" } else { "habits" })
                }
                Locale::ZhCn => format!("{} 个习惯", letter.counts.habits),
            },
        ));
    }
    if letter.counts.ideas > 0 {
        count_items.push((
            DeskIcon::Idea,
            match locale {
                Locale::En => {
                    let n = letter.counts.ideas;
                    format!("{n} {}", if n == 1 { "idea" } else { "ideas" })
                }
                Locale::ZhCn => format!("{} 条灵感", letter.counts.ideas),
            },
        ));
    }
    if count_items.len() > 1 {
        for (icon_kind, label) in count_items {
            let chip = row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .justify_center()
                .gap(5.0)
                .px(4.0 + theme.pixel_unit)
                .py(8.0 + theme.pixel_unit);
            let mut chip = match theme.style {
                StyleKind::Soft => chip.fill(theme.wash).border(1.0, theme.line).radius(12.0),
                StyleKind::Pixel => {
                    attach_flat_notched_frame(chip, theme.wash, theme.line, theme.pixel_unit)
                }
            };
            if let Some(reg) = assets {
                chip = chip.child(assets::desk_icon_el(reg, icon_kind, 15.0).shrink_by(0.0));
            }
            counts_line = counts_line.child(
                chip.child(
                    text(label)
                        .font(if is_desktop {
                            theme.font_body_strong()
                        } else {
                            theme.font_meta()
                        })
                        .color(theme.ink)
                        .min_w(0.0)
                        .wrap(),
                ),
            );
        }
        body = body.child(counts_line);
    }

    // Finished tasks grouped by project (rounded bordered item cards)
    if !letter.finished.is_empty() {
        let mut finished_col = col()
            .key("letter-finished-section")
            .w_full()
            .gap(12.0)
            .child(render_letter_subhead(
                &tr_or(locale, "Finished this week", "本周完成"),
                assets.map(|r| assets::desk_icon_el(r, DeskIcon::Done, 17.0)),
                theme,
                ui_locale,
            ));

        for group in &letter.finished {
            let group_label = if group.label.is_empty() {
                tr_or(locale, "Other tasks", "其他任务")
            } else {
                tr(locale, &group.label)
            };
            let mut g_col = col().w_full().min_w(0.0).gap(10.0).child(
                el().pt(4.0).pb(2.0).child(
                    text(group_label)
                        .font(theme.font_eyebrow(ui_locale))
                        .color(theme.muted),
                ),
            );
            for item in &group.items {
                let mut item_row = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(10.0)
                    .child(
                        TaskCheckMarker::new(TaskMarkerStatus::Done, theme)
                            .size(16.0)
                            .build(),
                    )
                    .child(
                        text(&item.title)
                            .font(theme.font_body())
                            .color(theme.ink)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    );
                if item.count > 1 {
                    item_row = item_row.child(
                        text(format!("×{}", item.count))
                            .font(theme.font_caption())
                            .color(theme.muted),
                    );
                }
                g_col = g_col.child(letter_item_card(theme, reduced_motion, item_row));
            }
            finished_col = finished_col.child(g_col);
        }
        body = body.child(finished_col);
    }

    // Habits (rounded bordered item cards)
    if !letter.habits.is_empty() {
        let mut habits_col =
            col()
                .key("letter-habits-section")
                .w_full()
                .gap(10.0)
                .child(render_letter_subhead(
                    &tr_or(locale, "Habits kept", "坚持的习惯"),
                    assets.map(|r| assets::desk_icon_el(r, DeskIcon::Habit, 17.0)),
                    theme,
                    ui_locale,
                ));
        for habit in &letter.habits {
            let meta = if habit.streak_weeks > 0 {
                match locale {
                    Locale::En => format!("{}× · {}-week streak", habit.times, habit.streak_weeks),
                    Locale::ZhCn => format!("{}次 · 连续 {} 周", habit.times, habit.streak_weeks),
                }
            } else {
                match locale {
                    Locale::En => format!("{}×", habit.times),
                    Locale::ZhCn => format!("{}次", habit.times),
                }
            };
            let h_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(12.0)
                .child(
                    text(&habit.title)
                        .font(theme.font_body_strong())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(text(meta).font(theme.font_caption()).color(theme.muted));
            habits_col = habits_col.child(letter_item_card(theme, reduced_motion, h_row));
        }
        body = body.child(habits_col);
    }

    // Saved Ideas (rounded bordered item cards)
    if !letter.ideas.is_empty() {
        let mut ideas_col =
            col()
                .key("letter-ideas-section")
                .w_full()
                .gap(10.0)
                .child(render_letter_subhead(
                    &tr_or(locale, "Ideas noted", "记下的灵感"),
                    assets.map(|r| assets::desk_icon_el(r, DeskIcon::Idea, 17.0)),
                    theme,
                    ui_locale,
                ));
        for idea in &letter.ideas {
            let i_row = row()
                .w_full()
                .min_w(0.0)
                .gap(10.0)
                .child(text("•").font(theme.font_body_strong()).color(theme.accent))
                .child(
                    text(idea)
                        .font(theme.font_body())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                );
            ideas_col = ideas_col.child(letter_item_card(theme, reduced_motion, i_row));
        }
        body = body.child(ideas_col);
    }

    // Looking ahead (`letter.next`, rounded bordered item cards; exclude canceled events)
    let upcoming_items: Vec<_> = letter
        .next
        .items
        .iter()
        .filter(|it| {
            let low = it.title.trim().to_ascii_lowercase();
            !(low.starts_with("canceled:")
                || low.starts_with("cancelled:")
                || it.title.trim().starts_with("已取消:")
                || it.title.trim().starts_with("已取消："))
        })
        .collect();
    if !upcoming_items.is_empty() {
        let mut next_col =
            col()
                .key("letter-next-section")
                .w_full()
                .gap(10.0)
                .child(render_letter_subhead(
                    &tr_or(locale, "Looking ahead", "下周预告"),
                    assets.map(|r| assets::desk_icon_el(r, DeskIcon::Schedule, 17.0)),
                    theme,
                    ui_locale,
                ));
        for item in upcoming_items {
            let time_lbl = tr(locale, &item.time_label);
            let when = if time_lbl.trim().is_empty() {
                item.day_text.clone()
            } else {
                format!("{} · {time_lbl}", item.day_text)
            };
            let row_el = if is_desktop {
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(12.0)
                    .child(
                        text(&item.title)
                            .font(theme.font_body())
                            .color(theme.ink)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(text(when).font(theme.font_caption()).color(theme.muted))
            } else {
                col()
                    .w_full()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        text(&item.title)
                            .font(theme.font_body())
                            .color(theme.ink)
                            .w_full()
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(
                        text(when)
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .w_full()
                            .min_w(0.0)
                            .wrap(),
                    )
            };
            next_col = next_col.child(letter_item_card(theme, reduced_motion, row_el));
        }
        body = body.child(next_col);
    }

    // Warm italic signoff
    let sig_name = if !letter.signature.name.trim().is_empty() {
        letter.signature.name.clone()
    } else if let Some(sec) = state.secretary_name() {
        sec.to_string()
    } else {
        tr_or(locale, "Your secretary", "你的私人秘书")
    };

    let sig_text = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(&letter.signoff)
                .font(theme.font_commentary(ui_locale))
                .color(theme.ink)
                .wrap(),
        )
        .child(
            text(format!("— {sig_name}"))
                .font(theme.font_caption())
                .color(theme.muted),
        );
    let mut sig_row = row()
        .key("letter-signature")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(12.0)
        .pt(8.0);
    // The opening bubble already shows the portrait; sign with it only when there is no opening.
    if let Some(reg) = assets
        && letter.opening.trim().is_empty()
    {
        sig_row = sig_row.child(
            PortraitAvatar::new(reg, state.secretary_avatar(), 40.0, theme)
                .custom_image(state.active_custom_avatar_profile())
                .ring(theme.line)
                .build(),
        );
    }
    body = body.child(sig_row.child(sig_text));

    SurfaceCard::new(theme)
        .key("weekly-letter-card")
        .padding(if is_desktop { 28.0 } else { 18.0 })
        .build_with(body)
        .w_full()
}

fn letter_item_card(theme: &Theme, reduced_motion: bool, content: El) -> El {
    let base = el().w_full().min_w(0.0).padding(14.0);
    let mut card = match theme.style {
        StyleKind::Soft => base
            .fill(theme.surface_elevated)
            .border(1.0, theme.line)
            .radius(12.0),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.padding(14.0 + theme.pixel_unit),
            theme.surface_elevated,
            theme.line,
            theme.pixel_unit,
        ),
    };
    if reduced_motion {
        card = card
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        card = card
            .hover_brightness(1.02)
            .hover_scale(1.008)
            .hover_motion(motion::HOVER_SPRING, motion::HOVER_SPRING);
    }
    card.child(content)
}

fn render_letter_subhead(title: &str, icon: Option<El>, theme: &Theme, ui_locale: UiLocale) -> El {
    let mut r = row().w_full().items_center().gap(7.0);
    if let Some(ic) = icon {
        r = r.child(ic);
    }
    r.child(
        text(title)
            .font(theme.font_heading(ui_locale, 16.0))
            .color(theme.ink),
    )
}
