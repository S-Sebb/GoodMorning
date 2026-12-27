//! Live Account Activity & Hosted Gateway Queue modal drawer (`gm_app::views::activity`).
//!
//! Renders inside a `DrawerSheet` (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss) with a
//! cute `GenIcon::ActivityDesk` header, showing `/api/activity` items and `/api/queue` positions
//! with jump & refresh actions.

use gm_core::appearance::Locale;
use gm_ui::assets::{self, AssetRegistry, GenIcon};
use gm_ui::theme::Theme;
use gm_ui::widgets::{
    ButtonKind, DrawerSheet, EmptyState, LoadingSkeleton, SurfaceCard, TactileButton,
    ThemedScrollPane,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, col, el, row, spacer, text};

use crate::state::{AppCommand, GoodMorningAppState};
use crate::tr_or;

/// Renders the Activity & Queue modal drawer (`DrawerSheet`).
pub fn activity_drawer(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let max_w = (viewport.0 - 24.0).clamp(280.0, 500.0);
    let list_max_h = (viewport.1 - 210.0).clamp(160.0, 520.0);

    let title = tr_or(locale, "Ongoing activity", "正在进行的动态");
    let chevron = if theme.is_pixel() { ">" } else { "›" };

    let mut list_col = col().w_full().min_w(0.0).gap(8.0);

    if let Some(err) = state.activity.error.as_deref() {
        list_col = list_col.child(
            SurfaceCard::new(theme)
                .key("activity-error")
                .accent_bar(theme.danger)
                .padding(12.0)
                .build_with(
                    row()
                        .w_full()
                        .items_center()
                        .gap(10.0)
                        .child(
                            text(err)
                                .font(theme.font_caption())
                                .color(theme.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                        .child(
                            TactileButton::new(
                                "activity-retry-btn",
                                &tr_or(locale, "Retry", "重试"),
                                theme,
                                ui_locale,
                            )
                            .kind(ButtonKind::Compact)
                            .enabled(!state.activity.loading)
                            .reduced_motion(reduced_motion)
                            .build(|s: &mut GoodMorningAppState| {
                                if s.activity.loading {
                                    return;
                                }
                                s.activity.clear_errors();
                                s.activity.loading = true;
                                s.push_command(AppCommand::FetchActivity);
                                s.push_command(AppCommand::FetchQueue);
                            }),
                        ),
                ),
        );
    }

    if state.activity.loading && state.activity.items.is_empty() && state.activity.queue.is_empty()
    {
        list_col = list_col.child(LoadingSkeleton::new("activity-loading-skel", 3, theme).build());
    } else if state.activity.items.is_empty() && state.activity.queue.is_empty() {
        list_col = list_col.child(
            EmptyState::new(
                "activity-empty",
                &tr_or(locale, "All quiet at the desk", "书桌此刻一片宁静"),
                &tr_or(
                    locale,
                    "No briefings or secretary replies are running right now.",
                    "当前没有正在运行或排队中的任务。",
                ),
                theme,
                ui_locale,
            )
            .build(
                assets.map(|r| assets::gen_icon_el(r, GenIcon::ActivityDesk, 40.0)),
                None,
            ),
        );
    } else {
        // Active `/api/activity` items — clean tappable rows (`Morning briefing · Working ›`)
        for (idx, item) in state.activity.items.iter().enumerate() {
            let mode_lbl = activity_mode_label(&item.mode, locale);
            let state_lbl = activity_state_label(&item.state, locale);
            let is_waiting = item.state == "waiting";
            let is_alert = matches!(item.state.as_str(), "uncertain" | "unavailable");
            let state_color = if is_waiting {
                theme.warning
            } else if is_alert {
                theme.danger
            } else {
                theme.muted
            };
            let state_font = if is_waiting || is_alert {
                theme.font_body_strong()
            } else {
                theme.font_caption()
            };
            let url = item.url.clone();
            let url_a = url.clone();
            let row_label = format!("{mode_lbl} · {state_lbl}");

            let row_btn = el()
                .key(format!("activity-open-{idx}"))
                .role("button")
                .label(row_label.clone())
                .focusable(true)
                .w_full()
                .min_w(0.0)
                .min_h(44.0)
                .px(6.0)
                .py(10.0)
                .hit()
                .cursor(Cursor::Pointer)
                .hover_brightness(1.04)
                .press_brightness(0.95)
                .focus_ring(2.0, 1.0, theme.focus_ring)
                .on_press(move |s: &mut GoodMorningAppState| s.open_activity_url(&url))
                .on_a11y_action(
                    move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                        if action == A11yAction::Click {
                            s.open_activity_url(&url_a);
                            true
                        } else {
                            false
                        }
                    },
                )
                .child(
                    row()
                        .key(format!("activity-item-{idx}"))
                        .w_full()
                        .min_w(0.0)
                        .items_center()
                        .gap(8.0)
                        .child(
                            text(mode_lbl)
                                .font(theme.font_body_strong())
                                .color(theme.ink),
                        )
                        .child(text("·").font(theme.font_caption()).color(theme.muted))
                        .child(
                            text(state_lbl)
                                .font(state_font)
                                .color(state_color)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                        .child(text(chevron).font(theme.font_body()).color(theme.muted)),
                );
            list_col = list_col.child(row_btn);
        }

        // Hosted Gateway `/api/queue` items
        if !state.activity.queue.is_empty() {
            list_col = list_col.child(
                el().pt(10.0).pb(4.0).px(6.0).child(
                    text(tr_or(locale, "QUEUED", "排队中"))
                        .font(theme.font_eyebrow(ui_locale))
                        .color(theme.muted),
                ),
            );
            for (idx, q) in state.activity.queue.iter().enumerate() {
                let work_lbl = activity_mode_label(&q.work, locale);
                let mut meta = vec![match locale {
                    Locale::En => format!("#{} in queue", q.position),
                    Locale::ZhCn => format!("第 {} 位", q.position),
                }];
                if let Some(d) = q.date.as_deref() {
                    meta.push(d.to_string());
                }
                if let Some(ed) = q.edition {
                    meta.push(ed.label().to_string());
                }
                let meta_str = meta.join(" · ");
                let q_owned = q.clone();
                let q_a = q.clone();

                let q_btn = el()
                    .key(format!("queue-open-{idx}"))
                    .role("button")
                    .label(format!("{work_lbl} · {meta_str}"))
                    .focusable(true)
                    .w_full()
                    .min_w(0.0)
                    .min_h(44.0)
                    .px(6.0)
                    .py(10.0)
                    .hit()
                    .cursor(Cursor::Pointer)
                    .hover_brightness(1.04)
                    .press_brightness(0.95)
                    .focus_ring(2.0, 1.0, theme.focus_ring)
                    .on_press(move |s: &mut GoodMorningAppState| s.open_queue_item(&q_owned))
                    .on_a11y_action(
                        move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                            if action == A11yAction::Click {
                                s.open_queue_item(&q_a);
                                true
                            } else {
                                false
                            }
                        },
                    )
                    .child(
                        row()
                            .key(format!("queue-item-{idx}"))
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
                                        text(work_lbl)
                                            .font(theme.font_body_strong())
                                            .color(theme.ink),
                                    )
                                    .child(
                                        text(meta_str)
                                            .font(theme.font_caption())
                                            .color(theme.muted),
                                    ),
                            )
                            .child(text(chevron).font(theme.font_body()).color(theme.muted)),
                    );
                list_col = list_col.child(q_btn);
            }
        }
    }

    let refresh_row = row().w_full().items_center().child(spacer()).child(
        TactileButton::new(
            "activity-refresh-btn",
            &tr_or(locale, "Refresh", "刷新"),
            theme,
            ui_locale,
        )
        .kind(ButtonKind::Compact)
        .enabled(!state.activity.loading)
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| {
            if s.activity.loading {
                return;
            }
            s.activity.clear_errors();
            s.activity.loading = true;
            s.push_command(AppCommand::FetchActivity);
            s.push_command(AppCommand::FetchQueue);
        }),
    );

    let body = col()
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(
            ThemedScrollPane::new("activity-list-scroll", theme)
                .max_h(list_max_h)
                .reduced_motion(reduced_motion)
                .build(list_col),
        )
        .child(refresh_row);

    let focus_return = if viewport.0 < crate::shell::DESKTOP_NAV_BREAKPOINT
        && state.activity_return_focus == "top-activity-btn"
        && state.activity.total_active() == 0
    {
        "nav-more"
    } else {
        state.activity_return_focus
    };

    DrawerSheet::new("activity-drawer", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
        .focus_return(focus_return)
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.close_overlay(), body)
}

fn activity_mode_label(mode: &str, locale: Locale) -> String {
    match mode {
        "gm" => tr_or(locale, "Morning briefing", "早报生成"),
        "gn" => tr_or(locale, "Evening briefing", "晚报生成"),
        "secretary" => tr_or(locale, "Secretary", "私人秘书"),
        "initialize" => tr_or(locale, "Initialize", "初始化设置"),
        "todo" => tr_or(locale, "To-do", "待办事项"),
        "eureka" => tr_or(locale, "Eureka", "灵感记录"),
        other => other.to_string(),
    }
}

fn activity_state_label(state: &str, locale: Locale) -> String {
    match state {
        "working" => tr_or(locale, "Working", "处理中"),
        "waiting" => tr_or(locale, "Needs answer", "等待回复"),
        "queued" => tr_or(locale, "Queued", "排队中"),
        "uncertain" | "unavailable" => tr_or(locale, "Check status", "请检查状态"),
        other => other.to_string(),
    }
}
