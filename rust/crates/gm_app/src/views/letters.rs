//! Cozy Weekly Letters archive & warm parchment stationery reader (`gm_app::views::letters`).
//!
//! Renders GoodMorning's `/letters` view directly over the shared scenic `SceneBackdrop`:
//! - `EditorialSectionHeader` with `DeskIcon::Letters` / `GenIcon::Letter`,
//! - Responsive weekly archive selector (`LetterWeekSummary` localized in EN & `zh-CN` without reload),
//! - Warm stationery letter card featuring italic `Lora` opening, 3 pastel summary count tiles
//!   (`Finished`, `Habits`, `Ideas`), project-grouped finished tasks with `TaskCheckMarker::Done`,
//!   habits streak cards, saved ideas, next-week schedule/deadlines preview, and warm italic
//!   `signoff` + smiling `PortraitAvatar` signature!

use gm_core::appearance::Locale;
use gm_core::secondary::{LetterWeekSummary, WeeklyLetter};
use gm_ui::assets::{self, AssetRegistry, DeskIcon, GenIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, CommentaryNote, EditorialSectionHeader, EmptyState,
    LoadingSkeleton, PortraitAvatar, SectionHeaderIcon, SurfaceCard, TactileButton,
    TaskCheckMarker, TaskMarkerStatus, ThemedScrollPane, attach_flat_notched_frame,
    attach_notched_frame, scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, col, el, row, spacer, text};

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
    let pad_x = if is_desktop { 28.0 } else { 14.0 };

    let header_icon = assets.map(|reg| {
        if theme.is_pixel() {
            SectionHeaderIcon::Gen(reg.gen_icon(GenIcon::Letter))
        } else {
            SectionHeaderIcon::Desk(reg.desk_icon(DeskIcon::Letters))
        }
    });

    let mut page = col()
        .key("letters-page")
        .w_full()
        .max_w(1180.0)
        .min_w(0.0)
        .pl(pad_x)
        .pr(pad_x + 14.0)
        .pt(if is_desktop { 14.0 } else { 10.0 })
        .pb(108.0)
        .gap(if is_desktop { 18.0 } else { 14.0 });

    page = page.child(scenic_header_panel(
        "letters-header-backing",
        theme,
        12.0,
        EditorialSectionHeader::new(
            "01",
            &tr_or(locale, "Weekly letters", "每周来信"),
            header_icon,
            theme,
            ui_locale,
        )
        .subtitle(&tr_or(
            locale,
            "A quiet Sunday note looking back on finished tasks, habits, ideas, and the week ahead.",
            "每周日为你写下的温暖回顾：已完成的事、坚持的习惯、记下的灵感与下周安排。",
        ))
        .tint(theme.section_tints.other)
        .build(),
    ));

    if let Some(err) = state.letters.error.as_deref() {
        page = page.child(
            SurfaceCard::new(theme)
                .key("letters-error-card")
                .accent_bar(theme.danger)
                .padding(16.0)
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
                                s.push_command(AppCommand::FetchLetters);
                            }),
                        ),
                ),
        );
    }

    if state.letters.loading && state.letters.data.is_none() {
        page = page.child(
            SurfaceCard::new(theme)
                .key("letters-loading")
                .padding(22.0)
                .build_with(LoadingSkeleton::new("letters-skel", 5, theme).build()),
        );
    } else if let Some(data) = state.letters.data.as_ref() {
        if !data.enabled {
            page = page.child(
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
            page = page.child(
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
                render_letter_sheet(letter, state, theme, locale, ui_locale, assets, is_desktop)
            } else {
                SurfaceCard::new(theme)
                    .key("letters-sheet-loading")
                    .padding(24.0)
                    .build_with(LoadingSkeleton::new("letter-body-skel", 4, theme).build())
            };

            if is_desktop && !data.weeks.is_empty() {
                page = page.child(
                    row()
                        .key("letters-desktop-split")
                        .w_full()
                        .min_w(0.0)
                        .gap(20.0)
                        .child(
                            col()
                                .key("letters-archive-rail")
                                .w(250.0)
                                .min_w(220.0)
                                .gap(10.0)
                                .child(scenic_header_panel(
                                    "letters-archive-heading-backing",
                                    theme,
                                    8.0,
                                    text(tr_or(locale, "ARCHIVE", "往期来信"))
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
                                .child(letter_sheet),
                        ),
                );
            } else {
                if !data.weeks.is_empty() {
                    page = page.child(selector);
                }
                page = page.child(letter_sheet);
            }
        }
    } else {
        page = page.child(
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

    let centered = col()
        .key("letters-center")
        .w_full()
        .min_w(0.0)
        .items_center()
        .child(page);

    ThemedScrollPane::new("letters-scroll", theme).build(centered)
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
            .items_stretch()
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

        let mut header_row = row().w_full().items_center().gap(6.0).child(
            text(name)
                .font(theme.font_button(ui_locale, false))
                .color(title_ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
        if summary.latest {
            header_row = header_row.child(
                Badge::new(&tr_or(locale, "Latest", "最新"), theme, ui_locale)
                    .tone(if selected {
                        BadgeTone::Neutral
                    } else {
                        BadgeTone::Accent
                    })
                    .build(),
            );
        }

        let inner = col()
            .w_full()
            .min_w(0.0)
            .gap(3.0)
            .child(header_row)
            .child(text(range).font(theme.font_caption()).color(sub_ink));

        let mut base = el()
            .key(key)
            .role("button")
            .label(format!("{name} · {range}"))
            .checked(selected)
            .focusable(true)
            .min_h(46.0)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 2.0, theme.focus_ring);

        if vertical {
            base = base.w_full();
        } else {
            // Equal-width cards in a clean horizontal strip on phone (zero ragged wrapped rows).
            base = base.w(188.0);
        }
        if reduced_motion {
            base = base.instant_changes();
        } else {
            base = base
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        let card = match (theme.style, selected) {
            (StyleKind::Soft, true) => base
                .px(14.0)
                .py(11.0)
                .fill(theme.key)
                .radius(theme.control_radius + 4.0)
                .box_shadow(theme.button_shadow(false)),
            (StyleKind::Soft, false) => base
                .px(14.0)
                .py(11.0)
                .fill(theme.surface)
                .border(1.0, theme.line)
                .radius(theme.control_radius + 4.0),
            (StyleKind::Pixel, true) => attach_notched_frame(
                base.px(12.0 + theme.pixel_unit).py(10.0 + theme.pixel_unit),
                theme.key,
                theme.key_high,
                theme.key_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                true,
            ),
            (StyleKind::Pixel, false) => attach_notched_frame(
                base.px(12.0 + theme.pixel_unit).py(10.0 + theme.pixel_unit),
                theme.surface,
                theme.bevel_high,
                theme.bevel_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                false,
            ),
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
            .scroll_edge_fade(16.0)
            .child(container)
    }
}

fn render_letter_sheet(
    letter: &WeeklyLetter,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_desktop: bool,
) -> El {
    let name = letter.names.for_locale(locale);
    let range = letter.ranges.for_locale(locale);
    let issue_label = match locale {
        Locale::En => format!("LETTER NO. {:02} · {range}", letter.number),
        Locale::ZhCn => format!("第 {:02} 封来信 · {range}", letter.number),
    };

    let mut body = col()
        .key("weekly-letter-sheet-body")
        .w_full()
        .min_w(0.0)
        .gap(18.0);

    // Stationery masthead
    body = body.child(
        col()
            .w_full()
            .gap(6.0)
            .child(
                text(issue_label)
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.accent_badge_ink),
            )
            .child(
                text(name)
                    .font(theme.font_display(ui_locale, if is_desktop { 28.0 } else { 23.0 }))
                    .color(theme.ink)
                    .wrap(),
            ),
    );

    // Warm italic opening prose
    if !letter.opening.trim().is_empty() {
        body = body.child(
            CommentaryNote::new(&letter.opening, theme, ui_locale)
                .key("letter-opening-note")
                .accent(theme.warm)
                .build(),
        );
    }

    // 3 Cozy Pastel Summary Count Tiles (Finished / Habits / Ideas)
    let counts_row = row()
        .key("letter-counts-row")
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(render_count_tile(
            "letter-count-finished",
            &tr_or(locale, "Finished", "已完成"),
            letter.counts.finished,
            theme.section_tints.tasks,
            assets.map(|r| {
                if theme.is_pixel() {
                    assets::gen_icon_el(r, GenIcon::Tasks, 18.0)
                } else {
                    assets::desk_icon_el(r, DeskIcon::Done, 18.0)
                }
            }),
            theme,
            ui_locale,
        ))
        .child(render_count_tile(
            "letter-count-habits",
            &tr_or(locale, "Habits", "习惯"),
            letter.counts.habits,
            theme.section_tints.weather,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Habit, 18.0)),
            theme,
            ui_locale,
        ))
        .child(render_count_tile(
            "letter-count-ideas",
            &tr_or(locale, "Ideas", "灵感"),
            letter.counts.ideas,
            theme.section_tints.attention,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Idea, 18.0)),
            theme,
            ui_locale,
        ));
    body = body.child(counts_row);

    // Finished tasks grouped by project
    if !letter.finished.is_empty() {
        let mut finished_col = col()
            .key("letter-finished-section")
            .w_full()
            .gap(10.0)
            .child(render_letter_subhead(
                &tr_or(locale, "Finished this week", "本周完成"),
                assets.map(|r| assets::desk_icon_el(r, DeskIcon::Done, 18.0)),
                theme,
                ui_locale,
            ));

        for group in &letter.finished {
            let group_label = if group.label.is_empty() {
                tr_or(locale, "Other tasks", "其他任务")
            } else {
                tr(locale, &group.label)
            };
            let mut g_col = col()
                .w_full()
                .min_w(0.0)
                .gap(6.0)
                .padding(12.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
                .child(
                    text(group_label)
                        .font(theme.font_eyebrow(ui_locale))
                        .color(theme.muted),
                );
            for item in &group.items {
                let mut item_row = row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(8.0)
                    .child(
                        TaskCheckMarker::new(TaskMarkerStatus::Done, theme)
                            .size(18.0)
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
                        Badge::new(&format!("×{}", item.count), theme, ui_locale)
                            .tone(BadgeTone::Success)
                            .build(),
                    );
                }
                g_col = g_col.child(item_row);
            }
            finished_col = finished_col.child(g_col);
        }
        body = body.child(finished_col);
    }

    // Habits
    if !letter.habits.is_empty() {
        let mut habits_col =
            col()
                .key("letter-habits-section")
                .w_full()
                .gap(8.0)
                .child(render_letter_subhead(
                    &tr_or(locale, "Habits kept", "坚持的习惯"),
                    assets.map(|r| assets::desk_icon_el(r, DeskIcon::Habit, 18.0)),
                    theme,
                    ui_locale,
                ));
        for habit in &letter.habits {
            let times_lbl = match locale {
                Locale::En => format!("{}× this week", habit.times),
                Locale::ZhCn => format!("本周 {} 次", habit.times),
            };
            let streak_lbl = match locale {
                Locale::En => format!("{} wk streak", habit.streak_weeks),
                Locale::ZhCn => format!("连续 {} 周", habit.streak_weeks),
            };
            let mut h_row = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .px(12.0)
                .py(10.0)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
                .child(
                    text(&habit.title)
                        .font(theme.font_body_strong())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    Badge::new(&times_lbl, theme, ui_locale)
                        .tone(BadgeTone::Accent)
                        .build(),
                );
            if habit.streak_weeks > 0 {
                h_row = h_row.child(
                    Badge::new(&streak_lbl, theme, ui_locale)
                        .tone(BadgeTone::Success)
                        .build(),
                );
            }
            habits_col = habits_col.child(h_row);
        }
        body = body.child(habits_col);
    }

    // Saved Ideas
    if !letter.ideas.is_empty() {
        let mut ideas_col =
            col()
                .key("letter-ideas-section")
                .w_full()
                .gap(8.0)
                .child(render_letter_subhead(
                    &tr_or(locale, "Ideas noted", "记下的灵感"),
                    assets.map(|r| assets::desk_icon_el(r, DeskIcon::Idea, 18.0)),
                    theme,
                    ui_locale,
                ));
        let mut chips = row().w_full().min_w(0.0).flex_wrap().gap(8.0);
        for idea in &letter.ideas {
            chips = chips.child(
                el().px(12.0)
                    .py(8.0)
                    .fill(theme.field)
                    .border(1.0, theme.line)
                    .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
                    .child(text(idea).font(theme.font_body()).color(theme.ink).wrap()),
            );
        }
        ideas_col = ideas_col.child(chips);
        body = body.child(ideas_col);
    }

    // Looking ahead (`letter.next`)
    if !letter.next.items.is_empty() {
        let mut next_col =
            col()
                .key("letter-next-section")
                .w_full()
                .gap(8.0)
                .child(render_letter_subhead(
                    &tr_or(locale, "Looking ahead", "下周预告"),
                    assets.map(|r| assets::desk_icon_el(r, DeskIcon::Schedule, 18.0)),
                    theme,
                    ui_locale,
                ));
        for item in &letter.next.items {
            let tone = if item.kind == "deadline" {
                BadgeTone::Warning
            } else if item.tbc {
                BadgeTone::Neutral
            } else {
                BadgeTone::Accent
            };
            let time_lbl = tr(locale, &item.time_label);
            let row_el = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .px(12.0)
                .py(9.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
                .child(
                    text(&item.day_text)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .min_w(86.0),
                )
                .child(Badge::new(&time_lbl, theme, ui_locale).tone(tone).build())
                .child(
                    text(&item.title)
                        .font(theme.font_body())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                );
            next_col = next_col.child(row_el);
        }
        body = body.child(next_col);
    }

    // Warm italic signoff & smiling portrait signature
    let sig_name = if !letter.signature.name.trim().is_empty() {
        letter.signature.name.clone()
    } else if let Some(sec) = state.secretary_name() {
        sec.to_string()
    } else {
        tr_or(locale, "Your secretary", "你的私人秘书")
    };

    let mut sig_row = row()
        .key("letter-signature")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(12.0)
        .pt(8.0);
    if let Some(reg) = assets {
        sig_row = sig_row.child(
            PortraitAvatar::new(reg, state.secretary_avatar(), 42.0, theme)
                .ring(theme.line)
                .build(),
        );
    }
    sig_row = sig_row.child(
        col()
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
            ),
    );

    body = body
        .child(el().w_full().h(1.0).fill(theme.line).a11y_hidden())
        .child(sig_row);

    SurfaceCard::new(theme)
        .key("weekly-letter-card")
        .padding(if is_desktop { 26.0 } else { 18.0 })
        .elevated(true)
        .build_with(body)
        .w_full()
}

fn render_count_tile(
    key: &str,
    label: &str,
    value: usize,
    tint: Color,
    icon: Option<El>,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let fill = if theme.is_night {
        tint.alpha(0.18)
    } else {
        tint.alpha(0.13)
    };
    let mut top = row().w_full().items_center().gap(6.0).child(
        text(label)
            .font(theme.font_eyebrow(ui_locale))
            .color(theme.muted),
    );
    top = top.child(spacer());
    if let Some(ic) = icon {
        top = top.child(ic);
    }

    let inner = col().w_full().gap(4.0).child(top).child(
        text(value.to_string())
            .font(theme.font_display(ui_locale, 26.0))
            .color(theme.ink),
    );

    let tile = col()
        .key(key)
        .grow(1.0)
        .min_w(0.0)
        .padding(12.0)
        .child(inner);

    match theme.style {
        StyleKind::Soft => tile.fill(fill).border(1.0, tint.alpha(0.32)).radius(14.0),
        StyleKind::Pixel => attach_flat_notched_frame(tile, fill, theme.outline, theme.pixel_unit),
    }
}

fn render_letter_subhead(title: &str, icon: Option<El>, theme: &Theme, ui_locale: UiLocale) -> El {
    let mut r = row().w_full().items_center().gap(8.0);
    if let Some(ic) = icon {
        r = r.child(ic);
    }
    r.child(
        text(title)
            .font(theme.font_heading(ui_locale, 16.5))
            .color(theme.ink),
    )
}
