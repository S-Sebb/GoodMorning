//! Live Account Activity & Hosted Gateway Queue modal drawer (`gm_app::views::activity`).
//!
//! Renders inside a `DrawerSheet` (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss) with a
//! cute `GenIcon::ActivityDesk` header, showing `/api/activity` items and `/api/queue` positions
//! with jump & refresh actions.

use gm_core::appearance::Locale;
use gm_ui::assets::{self, AssetRegistry, GenIcon};
use gm_ui::theme::Theme;
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, DrawerSheet, EmptyState, TactileButton, ThemedScrollPane,
};
use rune::{El, col, row, spacer, text};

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
    let list_max_h = (viewport.1 * 0.56).clamp(180.0, 440.0);

    let title = tr_or(locale, "Ongoing activity", "正在进行的动态");

    let mut header_bar = row().w_full().items_center().gap(10.0);
    if let Some(reg) = assets {
        header_bar = header_bar.child(assets::gen_icon_el(reg, GenIcon::ActivityDesk, 32.0));
    }
    header_bar = header_bar
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(tr_or(locale, "Your secretary's desk", "秘书书桌动态"))
                        .font(theme.font_body_strong())
                        .color(theme.ink),
                )
                .child(
                    text(tr_or(
                        locale,
                        "Active briefings, conversations, and queued requests.",
                        "查看正在生成的简报、对话任务与排队状态。",
                    ))
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
                ),
        )
        .child(
            TactileButton::new(
                "activity-refresh-btn",
                &tr_or(locale, "Refresh", "刷新"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Compact)
            .reduced_motion(reduced_motion)
            .build(|s: &mut GoodMorningAppState| {
                s.activity.loading = true;
                s.push_command(AppCommand::FetchActivity);
                s.push_command(AppCommand::FetchQueue);
            }),
        );

    let mut list_col = col().w_full().min_w(0.0).gap(10.0);

    if state.activity.items.is_empty() && state.activity.queue.is_empty() {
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
        // Active `/api/activity` items
        for (idx, item) in state.activity.items.iter().enumerate() {
            let mode_lbl = activity_mode_label(&item.mode, locale);
            let (state_lbl, tone) = activity_state_badge(&item.state, locale);
            let url = item.url.clone();

            let card = col()
                .key(format!("activity-item-{idx}"))
                .w_full()
                .min_w(0.0)
                .padding(12.0)
                .gap(8.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(
                            text(mode_lbl)
                                .font(theme.font_body_strong())
                                .color(theme.ink),
                        )
                        .child(Badge::new(&state_lbl, theme, ui_locale).tone(tone).build())
                        .child(spacer())
                        .child(
                            TactileButton::new(
                                &format!("activity-open-{idx}"),
                                &tr_or(locale, "Open", "打开"),
                                theme,
                                ui_locale,
                            )
                            .kind(ButtonKind::Compact)
                            .reduced_motion(reduced_motion)
                            .build(
                                move |s: &mut GoodMorningAppState| {
                                    s.open_activity_url(&url);
                                },
                            ),
                        ),
                );
            list_col = list_col.child(card);
        }

        // Hosted Gateway `/api/queue` items
        if !state.activity.queue.is_empty() {
            list_col = list_col.child(
                text(tr_or(locale, "QUEUED WORK", "排队中的任务"))
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted),
            );
            for (idx, q) in state.activity.queue.iter().enumerate() {
                let pos_badge = match locale {
                    Locale::En => format!("#{} in queue", q.position),
                    Locale::ZhCn => format!("第 {} 位排队", q.position),
                };
                let work_lbl = activity_mode_label(&q.work, locale);
                let mut meta = Vec::new();
                if let Some(d) = q.date.as_deref() {
                    meta.push(d.to_string());
                }
                if let Some(ed) = q.edition {
                    meta.push(ed.label().to_string());
                }
                let q_owned = q.clone();
                let q_row = row()
                    .key(format!("queue-item-{idx}"))
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(8.0)
                    .px(12.0)
                    .py(10.0)
                    .fill(theme.wash)
                    .border(1.0, theme.line)
                    .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
                    .child(
                        Badge::new(&pos_badge, theme, ui_locale)
                            .tone(BadgeTone::Warning)
                            .build(),
                    )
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
                                text(meta.join(" · "))
                                    .font(theme.font_caption())
                                    .color(theme.muted),
                            ),
                    )
                    .child(
                        TactileButton::new(
                            &format!("queue-open-{idx}"),
                            &tr_or(locale, "Open", "打开"),
                            theme,
                            ui_locale,
                        )
                        .kind(ButtonKind::Compact)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut GoodMorningAppState| {
                            s.open_queue_item(&q_owned);
                        }),
                    );
                list_col = list_col.child(q_row);
            }
        }
    }

    let body = col().w_full().min_w(0.0).gap(12.0).child(header_bar).child(
        ThemedScrollPane::new("activity-list-scroll", theme)
            .max_h(list_max_h)
            .build(list_col),
    );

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

fn activity_state_badge(state: &str, locale: Locale) -> (String, BadgeTone) {
    match state {
        "working" => (tr_or(locale, "Working", "处理中"), BadgeTone::Accent),
        "waiting" => (
            tr_or(locale, "Needs answer", "等待回复"),
            BadgeTone::Warning,
        ),
        "queued" => (tr_or(locale, "Queued", "排队中"), BadgeTone::Neutral),
        "uncertain" | "unavailable" => (
            tr_or(locale, "Check status", "请检查状态"),
            BadgeTone::Danger,
        ),
        other => (other.to_string(), BadgeTone::Neutral),
    }
}
