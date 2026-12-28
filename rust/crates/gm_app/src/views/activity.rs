//! Live Floating Account Activity & Hosted Gateway Queue window (`gm_app::views::activity`).
//!
//! Matches GoodMorning's authentic floating `#account-activity` widget (`assets/web/activity.js`
//! & `assets/web/activity.css`):
//! - Completely hidden when idle (`state.activity.total_active() == 0`),
//! - Defaults to expanded on desktop (`>= 760pt`) and collapsed pill on phone (`< 760pt`),
//! - Pinned cleanly without colliding with Quick Chat, chat composer, or mobile floating controls,
//! - Shows cozy localized desk-secretary cards for `/api/activity` items and compact queue rows
//!   for `/api/queue`, with one-click in-app navigation and minimize/restore toggle.

use gm_core::appearance::{AppRoute, EditionKind, Locale};
use gm_ui::assets::{self, AssetRegistry, GenIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    QUICK_CHAT_FLOAT_MIN_W, SurfaceCard, ThemedScrollPane, attach_flat_notched_frame,
    attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, Shape, canvas_with, col, el, row, spacer, text};

use crate::shell::DESKTOP_NAV_BREAKPOINT;
use crate::state::GoodMorningAppState;
use crate::tr_or;

/// Renders the floating Activity window (expanded card or minimized restore pill) pinned in a
/// collision-free screen corner. Callers must only mount this when `state.activity.total_active() > 0`
/// and no modal/overlay/Quick Chat/offline route is covering the screen.
pub fn floating_activity_window(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_desktop = viewport.0 >= DESKTOP_NAV_BREAKPOINT;
    let collapsed = state.activity.is_collapsed(is_desktop);

    let (pin_left, pin_right, pin_bottom) = if state.route == AppRoute::Chat {
        if is_desktop {
            (Some(24.0), None, Some(24.0))
        } else {
            (None, Some(16.0), Some(84.0))
        }
    } else if viewport.0 >= QUICK_CHAT_FLOAT_MIN_W {
        (None, Some(24.0), Some(96.0))
    } else if is_desktop {
        (None, Some(24.0), Some(24.0))
    } else {
        (None, Some(16.0), Some(72.0))
    };

    let content = if collapsed {
        render_minimized_pill(state, theme, locale, ui_locale, viewport, reduced_motion)
    } else {
        render_expanded_card(
            state,
            theme,
            locale,
            ui_locale,
            assets,
            viewport,
            reduced_motion,
        )
    };

    el().key("floating-activity-pin")
        .pin(pin_left, None, pin_right, pin_bottom)
        .transition(rune::Transition::none())
        .child(content)
}

fn render_minimized_pill(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let total = state.activity.total_active();
    let dot_color = if state.activity.has_waiting() {
        theme.warning
    } else if state
        .activity
        .items
        .first()
        .is_some_and(|i| matches!(i.state.as_str(), "uncertain" | "unavailable"))
    {
        theme.danger
    } else {
        theme.accent
    };

    let base_summary = if state.activity.has_waiting() {
        tr_or(locale, "Needs your answer", "等你回复")
    } else if let Some(first) = state.activity.items.first() {
        match first.state.as_str() {
            "working" => tr_or(locale, "Your secretary is working", "秘书正在处理"),
            "waiting" => tr_or(locale, "Needs your answer", "等你回复"),
            "queued" => tr_or(locale, "Queued", "排队中"),
            _ => tr_or(locale, "Check status", "请查看状态"),
        }
    } else {
        tr_or(locale, "Queued", "排队中")
    };
    let summary = if total > 1 {
        format!("{base_summary} ({total})")
    } else {
        base_summary
    };

    let a11y_label = format!(
        "{}: {summary}",
        tr_or(locale, "Expand ongoing activity", "展开进行中的动态")
    );
    let max_w = (viewport.0 - 32.0).clamp(200.0, 316.0);

    let dot = el()
        .key("floating-activity-dot")
        .a11y_hidden()
        .size(8.0, 8.0)
        .fill(dot_color)
        .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
        .shrink_by(0.0);

    let inner = row()
        .items_center()
        .gap(10.0)
        .min_w(0.0)
        .child(dot)
        .child(
            text(summary)
                .font(theme.font_button(ui_locale, true))
                .color(theme.ink)
                .min_w(0.0)
                .wrap(),
        );

    let mut base = el()
        .key("floating-activity-restore")
        .role("button")
        .label(a11y_label)
        .expanded(false)
        .focusable(true)
        .min_h(44.0)
        .max_w(max_w)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, theme.focus_ring);

    if reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        base = base
            .hover_scale(1.02)
            .hover_border(theme.accent)
            .hover_motion(motion::SNAP, motion::SNAP)
            .press_offset(0.0, 1.5)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let pill = match theme.style {
        StyleKind::Soft => base
            .px(16.0)
            .py(10.0)
            .fill(theme.surface_elevated)
            .border(1.0, theme.line)
            .radius(999.0)
            .box_shadow(theme.card_shadow()),
        StyleKind::Pixel => attach_notched_frame(
            base.px(14.0 + theme.pixel_unit).py(9.0 + theme.pixel_unit),
            theme.surface_elevated,
            theme.bevel_high,
            theme.bevel_low,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            true,
        ),
    };

    pill.on_press(|s: &mut GoodMorningAppState| s.activity.set_collapsed(false))
        .on_a11y_action(|s: &mut GoodMorningAppState, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                s.activity.set_collapsed(false);
                true
            } else {
                false
            }
        })
        .child(inner)
}

#[allow(clippy::too_many_arguments)]
fn render_expanded_card(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let card_w = (viewport.0 - 32.0).clamp(260.0, 316.0);
    let list_max_h = (viewport.1 - 240.0).clamp(110.0, 340.0);

    let eyebrow = text(tr_or(locale, "Your secretary", "你的秘书"))
        .font(theme.font_eyebrow(ui_locale))
        .color(theme.muted);

    let mut min_btn = el()
        .key("activity-minimize-btn")
        .role("button")
        .label(tr_or(locale, "Minimize activity", "收起动态"))
        .focusable(true)
        .size(30.0, 28.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.wash)
        .press_brightness(0.94)
        .focus_ring(2.0, 1.0, theme.focus_ring)
        .radius(if theme.is_pixel() { 0.0 } else { 8.0 });

    if reduced_motion {
        min_btn = min_btn
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    }

    let min_btn = min_btn
        .on_press(|s: &mut GoodMorningAppState| s.activity.set_collapsed(true))
        .on_a11y_action(|s: &mut GoodMorningAppState, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                s.activity.set_collapsed(true);
                true
            } else {
                false
            }
        })
        .child(minimize_dash_icon(theme.muted, theme.is_pixel()));

    let header = row()
        .key("floating-activity-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(eyebrow)
        .child(spacer())
        .child(min_btn);

    let mut list_col = col().w_full().min_w(0.0).gap(0.0);
    let mut rendered_any = false;

    for (idx, item) in state.activity.items.iter().enumerate() {
        if rendered_any {
            list_col = list_col.child(
                el().a11y_hidden()
                    .w_full()
                    .h(1.0)
                    .my(10.0)
                    .fill(theme.line),
            );
        }
        rendered_any = true;

        let is_waiting = item.state == "waiting";
        let is_alert = matches!(item.state.as_str(), "uncertain" | "unavailable");
        let state_color = if is_waiting {
            theme.warning
        } else if is_alert {
            theme.danger
        } else {
            theme.accent
        };

        let cozy_title = activity_cozy_title(&item.state, locale);
        let detail = activity_detail_label(&item.state, locale);
        let mode_lbl = activity_mode_label(&item.mode, locale);

        let mut desk_tile = el()
            .size(52.0, 48.0)
            .center()
            .shrink_by(0.0)
            .fill(theme.wash);
        desk_tile = if theme.is_pixel() {
            desk_tile.border(theme.pixel_unit, theme.outline)
        } else {
            desk_tile.radius(12.0)
        };
        if let Some(reg) = assets {
            desk_tile = desk_tile.child(assets::gen_icon_el(reg, GenIcon::ActivityDesk, 40.0));
        }
        if is_waiting {
            let badge_ink = if theme.is_night {
                theme.canvas
            } else {
                theme.ink
            };
            desk_tile = desk_tile.child(
                el().key(format!("activity-waiting-badge-{idx}"))
                    .a11y_hidden()
                    .size(20.0, 20.0)
                    .center()
                    .fill(theme.warm)
                    .border(2.0, theme.surface_elevated)
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                    .pin(None, None, Some(-4.0), Some(-4.0))
                    .child(text("?").font(theme.font_badge(ui_locale)).color(badge_ink)),
            );
        }

        let copy = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(cozy_title)
                    .font(theme.font_heading(ui_locale, 14.0))
                    .color(theme.ink)
                    .w_full()
                    .wrap(),
            )
            .child(
                text(detail.clone())
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .w_full()
                    .wrap(),
            );

        let body_row = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(10.0)
            .child(desk_tile)
            .child(copy);

        let url = item.url.clone();
        let url_a = url.clone();
        let open_a11y = format!(
            "{}: {mode_lbl} · {detail}",
            tr_or(locale, "Open activity", "打开动态")
        );
        let open_btn = render_open_button(
            format!("activity-open-{idx}"),
            open_a11y,
            theme,
            locale,
            ui_locale,
            reduced_motion,
            move |s: &mut GoodMorningAppState| s.open_activity_url(&url),
            move |s: &mut GoodMorningAppState| s.open_activity_url(&url_a),
        );

        let mode_chip = row()
            .grow(1.0)
            .min_w(0.0)
            .items_center()
            .gap(6.0)
            .child(
                el().a11y_hidden()
                    .size(7.0, 7.0)
                    .fill(state_color)
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                    .shrink_by(0.0),
            )
            .child(
                text(mode_lbl)
                    .font(theme.font_meta())
                    .color(state_color)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );

        let footer_row = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(8.0)
            .pt(7.0)
            .child(mode_chip)
            .child(open_btn);

        let item_card = col()
            .key(format!("activity-item-{idx}"))
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(body_row)
            .child(
                el().a11y_hidden()
                    .w_full()
                    .h(1.0)
                    .fill(theme.line.alpha(0.7)),
            )
            .child(footer_row);

        list_col = list_col.child(item_card);
    }

    for (idx, q) in state.activity.queue.iter().enumerate() {
        if rendered_any {
            list_col = list_col.child(
                el().a11y_hidden()
                    .w_full()
                    .h(1.0)
                    .my(10.0)
                    .fill(theme.line),
            );
        }
        rendered_any = true;

        let pos_lbl = match locale {
            Locale::En => format!("#{} in queue", q.position),
            Locale::ZhCn => format!("第 {} 位排队", q.position),
        };
        let work_lbl = activity_mode_label(&q.work, locale);
        let mut meta = vec![work_lbl.clone()];
        if let Some(d) = q.date.as_deref() {
            meta.push(short_date(d, locale));
        }
        if let Some(ed) = q.edition
            && !matches!(q.work.as_str(), "gm" | "gn")
        {
            meta.push(match ed {
                EditionKind::Gm => tr_or(locale, "Morning", "早报"),
                EditionKind::Gn => tr_or(locale, "Evening", "晚报"),
            });
        }
        let meta_str = meta.join(" · ");

        let q_owned = q.clone();
        let q_a = q.clone();
        let open_a11y = format!(
            "{}: {pos_lbl} · {meta_str}",
            tr_or(locale, "Open queued item", "打开排队任务")
        );
        let open_btn = render_open_button(
            format!("queue-open-{idx}"),
            open_a11y,
            theme,
            locale,
            ui_locale,
            reduced_motion,
            move |s: &mut GoodMorningAppState| s.open_queue_item(&q_owned),
            move |s: &mut GoodMorningAppState| s.open_queue_item(&q_a),
        );

        let queue_row = row()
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
                        row()
                            .items_center()
                            .gap(6.0)
                            .child(
                                el().a11y_hidden()
                                    .size(7.0, 7.0)
                                    .fill(theme.accent)
                                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                                    .shrink_by(0.0),
                            )
                            .child(
                                text(pos_lbl)
                                    .font(theme.font_body_strong())
                                    .color(theme.ink)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .wrap(),
                            ),
                    )
                    .child(
                        text(meta_str)
                            .font(theme.font_meta())
                            .color(theme.muted)
                            .w_full()
                            .wrap(),
                    ),
            )
            .child(open_btn);

        list_col = list_col.child(queue_row);
    }

    let scroll = ThemedScrollPane::new("activity-list-scroll", theme)
        .max_h(list_max_h)
        .reduced_motion(reduced_motion)
        .build(list_col);

    let card_body = col()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(header)
        .child(scroll);

    SurfaceCard::new(theme)
        .key("floating-activity-window")
        .elevated(true)
        .padding(12.0)
        .gap(6.0)
        .build_with(card_body)
        .role("region")
        .label(tr_or(locale, "Ongoing activity", "正在进行的动态"))
        .w(card_w)
        .max_w(card_w)
}

#[allow(clippy::too_many_arguments)]
fn render_open_button(
    key: String,
    a11y_label: String,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_press_fn: impl Fn(&mut GoodMorningAppState) + 'static,
    on_a11y_fn: impl Fn(&mut GoodMorningAppState) + 'static,
) -> El {
    let mut btn = el()
        .key(key)
        .role("button")
        .label(a11y_label)
        .focusable(true)
        .min_h(32.0)
        .center()
        .shrink_by(0.0)
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 1.0, theme.focus_ring);

    if reduced_motion {
        btn = btn
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    }

    let styled = match theme.style {
        StyleKind::Soft => btn
            .px(10.0)
            .py(4.0)
            .fill(theme.surface)
            .hover_fill(theme.wash)
            .border(1.0, theme.line)
            .hover_border(theme.accent)
            .radius(9.0),
        StyleKind::Pixel => attach_flat_notched_frame(
            btn.px(9.0 + theme.pixel_unit).py(4.0 + theme.pixel_unit),
            theme.field,
            theme.outline,
            theme.pixel_unit,
        ),
    };

    let content = row()
        .items_center()
        .gap(5.0)
        .child(
            text(tr_or(locale, "Open", "打开"))
                .font(theme.font_button(ui_locale, true))
                .color(theme.ink),
        )
        .child(open_arrow_icon(theme.accent, theme.is_pixel()));

    styled
        .on_press(on_press_fn)
        .on_a11y_action(move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                on_a11y_fn(s);
                true
            } else {
                false
            }
        })
        .child(content)
}

/// Crisp horizontal dash (`—`) glyph for the minimize button (never relies on font glyphs that
/// might render tofu in Pixel fonts).
fn minimize_dash_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(2)
                .view_box(14.0, 14.0)
                .rect([2.0, 6.0, 10.0, 2.0], color)
        } else {
            Shape::with_capacity(2).view_box(14.0, 14.0).stroke_svg(
                "M2.5 7 H11.5",
                1.6,
                rune::LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(14.0, 14.0)
}

/// Crisp right arrow (`→`) glyph for the `"Open →"` button (zero font-glyph dependency in Pixel).
fn open_arrow_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(6)
                .view_box(12.0, 12.0)
                .rect([1.0, 5.0, 10.0, 2.0], color)
                .rect([7.0, 3.0, 2.0, 2.0], color)
                .rect([5.0, 1.0, 2.0, 2.0], color)
                .rect([7.0, 7.0, 2.0, 2.0], color)
                .rect([5.0, 9.0, 2.0, 2.0], color)
        } else {
            Shape::with_capacity(4)
                .view_box(12.0, 12.0)
                .stroke_svg("M2 6 H10", 1.5, rune::LineCap::Round, color)
                .stroke_svg("M6.5 2.5 L10 6 L6.5 9.5", 1.5, rune::LineCap::Round, color)
        }
    })
    .a11y_hidden()
    .size(12.0, 12.0)
}

/// `2026-10-13` as `Oct 13` / `10月13日`; anything else is shown unchanged.
fn short_date(iso: &str, locale: Locale) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = iso.splitn(3, '-').skip(1).map(str::parse::<usize>);
    match (parts.next(), parts.next()) {
        (Some(Ok(m @ 1..=12)), Some(Ok(d))) => match locale {
            Locale::En => format!("{} {d}", MONTHS[m - 1]),
            Locale::ZhCn => format!("{m}月{d}日"),
        },
        _ => iso.to_string(),
    }
}

fn activity_cozy_title(state: &str, locale: Locale) -> String {
    match state {
        "working" => tr_or(locale, "Busy hands, cozy desk.", "忙忙碌碌的小书桌。"),
        "waiting" => tr_or(locale, "A little question for you.", "有个小问题想问你。"),
        "queued" => tr_or(locale, "Your request is in line.", "请求正在排队中。"),
        _ => tr_or(locale, "Let's check on this.", "请查看状态。"),
    }
}

fn activity_detail_label(state: &str, locale: Locale) -> String {
    match state {
        "working" => tr_or(locale, "Your secretary is working", "秘书正在处理"),
        "waiting" => tr_or(locale, "Your secretary needs your answer", "秘书正等你回复"),
        "queued" => tr_or(locale, "Your request is queued.", "请求正在排队中。"),
        "uncertain" => tr_or(
            locale,
            "Couldn’t tell whether this went through. Open it to check before trying again.",
            "暂时无法确认是否生效，请打开查看后再试。",
        ),
        _ => tr_or(
            locale,
            "Activity status is unavailable. Open it to check.",
            "暂时无法获取状态，请打开查看。",
        ),
    }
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
