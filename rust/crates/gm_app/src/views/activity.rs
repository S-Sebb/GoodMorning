//! Live Floating Account Activity window (`gm_app::views::activity`).
//!
//! Driven exclusively by `/api/activity` (which already includes hosted queued items with
//! `state: "queued"`), matching GoodMorning's authentic `#account-activity` widget
//! (`assets/web/activity.js` & `assets/web/activity.css`):
//! - Completely hidden when idle (`state.activity.total_active() == 0`),
//! - Defaults to expanded on desktop (`>= 760pt`) and collapsed pill on phone (`< 760pt`),
//! - Collision-free pinning across Briefing (clearing scroll rail, Back-to-top, Quick Chat),
//!   Schedule, and Chat (clearing sidebar open/collapsed, header, and multi-line composer),
//! - Transfers keyboard focus cleanly between minimize and restore controls via `tx.focus(...)`.

use gm_chat::full_chat::DESKTOP_SIDEBAR_BREAKPOINT;
use gm_core::appearance::{AppRoute, Locale};
use gm_ui::assets::{self, AssetRegistry, GenIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    QUICK_CHAT_FLOAT_MIN_W, SurfaceCard, ThemedScrollPane, attach_flat_notched_frame,
    attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, Shape, Tx, canvas_with, col, el, row, spacer, text};

use crate::shell::DESKTOP_NAV_BREAKPOINT;
use crate::state::GoodMorningAppState;
use crate::tr_or;

/// Cozy working titles matching `assets/web/activity.js`'s `workingTitles`, assigned distinctly
/// per active working item so concurrent tasks stay visually distinguishable.
const WORKING_TITLES: [(&str, &str); 10] = [
    ("Busy hands, cozy desk.", "忙忙碌碌的小书桌。"),
    ("Little desk, big bustle.", "小小书桌，热火朝天。"),
    ("Pens out, sleeves rolled up.", "挽起袖子，提笔开忙。"),
    ("Lamp on, pen dancing.", "台灯亮起，笔尖飞舞。"),
    ("Sticky notes fluttering about.", "便利贴在桌边翻飞。"),
    ("Scribbling away at the notes.", "正在沙沙地记笔记。"),
    ("Scribbling between coffee sips.", "边喝咖啡边刷刷记录。"),
    ("Doodling stars in the margins.", "还在页边画了几颗小星星。"),
    ("Circling the important bits.", "正在把重点圈出来。"),
    ("Fresh page, pen sprinting.", "翻开新页，奋笔疾书。"),
];

fn chat_layout_metrics(viewport: (f32, f32)) -> (f32, f32, f32) {
    let chat_pin_top = if viewport.0 >= DESKTOP_SIDEBAR_BREAKPOINT {
        200.0
    } else {
        184.0
    };
    const CHAT_COMPOSER_RESERVE: f32 = 224.0;
    const CHAT_CARD_CHROME: f32 = 76.0;
    let chat_pill_space = viewport.1 - chat_pin_top - CHAT_COMPOSER_RESERVE;
    let chat_avail_list_h = chat_pill_space - CHAT_CARD_CHROME;
    (chat_pin_top, chat_pill_space, chat_avail_list_h)
}

fn visible_activity_items(
    state: &GoodMorningAppState,
    is_chat: bool,
) -> Vec<&gm_core::secondary::ActivityItem> {
    let active_chat_id = is_chat
        .then_some(state.chat.active_chat_id.as_deref())
        .flatten();
    let open_chat_has_prompt = is_chat
        && state
            .chat
            .detail
            .as_ref()
            .is_some_and(|d| !d.forms.is_empty() || !d.permissions.is_empty());
    state
        .activity
        .items
        .iter()
        .filter(|item| match (active_chat_id, state.parse_in_app_activity_target(&item.url)) {
            (
                Some(open_id),
                Some(crate::state::InAppActivityTarget::OpenChat { chat_id }),
            ) => chat_id != open_id,
            (_, Some(crate::state::InAppActivityTarget::Route(AppRoute::Chat)))
                if open_chat_has_prompt && item.state == "waiting" =>
            {
                false
            }
            _ => true,
        })
        .collect()
}

/// Renders the non-overlapping collapsed Activity pill docked cleanly inside `FullChatView`'s
/// header area when `state.route == AppRoute::Chat` and the Activity window is collapsed.
pub fn chat_docked_activity_pill(
    state: &GoodMorningAppState,
    theme: &Theme,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> Option<El> {
    if state.route != AppRoute::Chat || state.activity.total_active() == 0 {
        return None;
    }
    const MIN_CHAT_LIST_H: f32 = 96.0;
    const MIN_CHAT_PILL_SPACE: f32 = 52.0;
    let (_, chat_pill_space, chat_avail_list_h) = chat_layout_metrics(viewport);
    if chat_pill_space < MIN_CHAT_PILL_SPACE {
        return None;
    }
    let can_expand = chat_avail_list_h >= MIN_CHAT_LIST_H;
    let collapsed = state.activity.collapsed.unwrap_or(true) || !can_expand;
    if !collapsed {
        return None;
    }
    let visible_items = visible_activity_items(state, true);
    if visible_items.is_empty() {
        return None;
    }
    Some(render_minimized_pill(
        state,
        &visible_items,
        theme,
        state.locale,
        state.ui_locale(),
        viewport,
        can_expand,
        true,
        reduced_motion,
    ))
}

/// Renders the floating Activity window (expanded card or minimized restore pill) pinned in a
/// collision-free screen corner. Callers must only mount this when `state.activity.total_active() > 0`
/// and no modal/overlay/Quick Chat/sidebar drawer/offline route is covering the screen.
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
    let is_chat = state.route == AppRoute::Chat;
    const MIN_CHAT_LIST_H: f32 = 96.0;
    const MIN_CHAT_PILL_SPACE: f32 = 52.0;

    let (chat_pin_top, chat_pill_space, chat_avail_list_h) = chat_layout_metrics(viewport);
    if is_chat && chat_pill_space < MIN_CHAT_PILL_SPACE {
        return el().key("floating-activity-hidden").a11y_hidden();
    }
    let can_expand = !is_chat || chat_avail_list_h >= MIN_CHAT_LIST_H;
    // Omit any activity item pointing at the exact chat currently open so we never say
    // "A little question for you" while that very question is already on screen.
    let visible_items = visible_activity_items(state, is_chat);
    if visible_items.is_empty() {
        return el().key("floating-activity-hidden").a11y_hidden();
    }
    // Never cover an active Secretary Chat conversation by default; when collapsed on Chat,
    // `chat_docked_activity_pill` renders the pill in a dedicated non-overlapping row above scroll.
    let collapsed = state.activity.collapsed.unwrap_or(!is_desktop || is_chat) || !can_expand;
    if is_chat && collapsed {
        return el().key("floating-activity-hidden").a11y_hidden();
    }

    // Collision-free pinning per route & breakpoint:
    // - Chat: pinned top-right cleanly below the top chrome + chat header so it never collides
    //   with the conversation sidebar (open or collapsed at >= 840pt), mobile header actions
    //   (< 840pt), or a tall multi-line draft in the bottom composer.
    // - Briefing/other routes >= 1400pt: right: 76pt clears SectionScrollRail (right 4..48),
    //   Back-to-top (right 16..60), and Quick Chat pill (right 12..64 / 16..68).
    // - Briefing 760..1399pt: right: 64pt clears SectionScrollRail (right 4..48) and
    //   Back-to-top (right 2..46).
    // - Other desktop routes 760..1399pt: right: 24pt, bottom: 24pt.
    // - Phone (< 760pt, non-Chat): right: 16pt, bottom: 72pt (clear of mobile floating FAB).
    let (pin_left, pin_top, pin_right, pin_bottom) = if is_chat {
        if viewport.0 >= DESKTOP_SIDEBAR_BREAKPOINT {
            (None, Some(chat_pin_top), Some(36.0), None)
        } else {
            (None, Some(chat_pin_top), Some(16.0), None)
        }
    } else if viewport.0 >= QUICK_CHAT_FLOAT_MIN_W {
        (None, None, Some(76.0), Some(24.0))
    } else if is_desktop {
        let right = if matches!(state.route, AppRoute::Morning | AppRoute::Evening) {
            64.0
        } else {
            24.0
        };
        (None, None, Some(right), Some(24.0))
    } else {
        (None, None, Some(14.0), Some(16.0))
    };

    let content = if collapsed {
        render_minimized_pill(
            state,
            &visible_items,
            theme,
            locale,
            ui_locale,
            viewport,
            can_expand,
            false,
            reduced_motion,
        )
    } else {
        render_expanded_card(
            state,
            &visible_items,
            theme,
            locale,
            ui_locale,
            assets,
            viewport,
            is_desktop,
            is_chat.then_some(chat_avail_list_h),
            reduced_motion,
        )
    };

    el().key("floating-activity-pin")
        .pin(pin_left, pin_top, pin_right, pin_bottom)
        .transition(rune::Transition::none())
        .child(content)
}

#[allow(clippy::too_many_arguments)]
fn render_minimized_pill(
    state: &GoodMorningAppState,
    items: &[&gm_core::secondary::ActivityItem],
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    viewport: (f32, f32),
    can_expand: bool,
    docked: bool,
    reduced_motion: bool,
) -> El {
    let total = items.len();
    let has_waiting = items.iter().any(|i| i.state == "waiting");
    let dot_color = if has_waiting {
        theme.warning
    } else if items
        .first()
        .is_some_and(|i| matches!(i.state.as_str(), "uncertain" | "unavailable"))
    {
        theme.danger
    } else {
        theme.accent
    };

    let sec_name = state
        .bootstrap
        .as_ref()
        .and_then(|b| b.secretary.name.as_deref())
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let base_summary = if has_waiting {
        match (sec_name, locale) {
            (Some(n), Locale::En) => format!("{n} has a question"),
            (Some(n), Locale::ZhCn) => format!("{n}在等你回复"),
            (None, Locale::En) => "Needs your answer".to_string(),
            (None, Locale::ZhCn) => "等待回复".to_string(),
        }
    } else if let Some(first) = items.first() {
        match (first.state.as_str(), first.mode.as_str()) {
            ("working", "gm") => tr_or(locale, "Writing morning briefing", "正在写早间简报"),
            ("working", "gn") => tr_or(locale, "Writing evening briefing", "正在写晚间简报"),
            ("working", _) => match (sec_name, locale) {
                (Some(n), Locale::En) => format!("{n} is working"),
                (Some(n), Locale::ZhCn) => format!("{n}正在处理"),
                (None, Locale::En) => "Working in background".to_string(),
                (None, Locale::ZhCn) => "正在处理".to_string(),
            },
            ("waiting", _) => tr_or(locale, "Needs your answer", "等待回复"),
            ("queued", _) => tr_or(locale, "Queued", "排队中"),
            _ => tr_or(locale, "Check status", "请查看状态"),
        }
    } else {
        tr_or(locale, "Queued", "排队中")
    };
    let summary = if total > 1 {
        match locale {
            Locale::En => format!("{base_summary} · {total} active"),
            Locale::ZhCn => format!("{base_summary} · 共 {total} 项"),
        }
    } else {
        base_summary
    };

    let action_prefix = if can_expand {
        tr_or(locale, "Expand ongoing activity", "展开进行中的动态")
    } else {
        tr_or(locale, "Open ongoing activity", "查看进行中的动态")
    };
    let a11y_label = format!("{action_prefix}: {summary}");
    let max_w = (viewport.0 - 32.0).clamp(200.0, 316.0);

    let dot = el()
        .key("floating-activity-dot")
        .a11y_hidden()
        .size(8.0, 8.0)
        .fill(dot_color)
        .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
        .shrink_by(0.0);

    let inner = row().items_center().gap(10.0).min_w(0.0).child(dot).child(
        text(summary)
            .shrink()
            .min_w(0.0)
            .font(theme.font_button(ui_locale, true))
            .color(theme.ink)
            .wrap(),
    );

    let mut base = el()
        .key("floating-activity-restore")
        .role("button")
        .label(a11y_label)
        .focusable(true)
        .min_h(if docked { 38.0 } else { 44.0 })
        .max_w(max_w)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, theme.focus_ring);
    if can_expand {
        base = base.expanded(false);
    }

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
        StyleKind::Soft if docked => base
            .px(14.0)
            .py(8.0)
            .fill(theme.surface_elevated)
            .border(1.0, theme.line)
            .radius(999.0),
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

    pill.on_press(move |s: &mut GoodMorningAppState, tx: &mut Tx| {
        if can_expand {
            s.activity.set_collapsed(false);
            tx.focus("activity-minimize-btn", tx.by_keys());
        } else if let Some(url) = s.activity.items.first().map(|i| i.url.clone()) {
            s.open_activity_url(&url);
        }
    })
    .on_a11y_action(
        move |s: &mut GoodMorningAppState, _, action: A11yAction, tx: &mut Tx| {
            if action == A11yAction::Click {
                if can_expand {
                    s.activity.set_collapsed(false);
                    tx.focus("activity-minimize-btn", true);
                } else if let Some(url) = s.activity.items.first().map(|i| i.url.clone()) {
                    s.open_activity_url(&url);
                }
                true
            } else {
                false
            }
        },
    )
    .child(inner)
}

#[allow(clippy::too_many_arguments)]
fn render_expanded_card(
    state: &GoodMorningAppState,
    items: &[&gm_core::secondary::ActivityItem],
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    is_desktop: bool,
    chat_avail_list_h: Option<f32>,
    reduced_motion: bool,
) -> El {
    let card_w = (viewport.0 - 32.0).clamp(260.0, 316.0);
    // On Chat routes, size the list strictly from the room left above the multiline composer
    // reserve (`can_expand` already guarantees `avail >= 96.0`).
    let list_max_h = if let Some(avail) = chat_avail_list_h {
        avail.clamp(96.0, 260.0)
    } else {
        (viewport.1 - 240.0).clamp(110.0, 340.0)
    };
    let min_btn_sz = if is_desktop { 40.0 } else { 44.0 };

    let sec_name = state
        .bootstrap
        .as_ref()
        .and_then(|b| b.secretary.name.as_deref())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(match locale {
            Locale::En => "Your secretary",
            Locale::ZhCn => "你的秘书",
        });
    let eyebrow = text(sec_name)
        .font(theme.font_eyebrow(ui_locale))
        .color(theme.muted);

    let mut min_btn = el()
        .key("activity-minimize-btn")
        .role("button")
        .label(tr_or(locale, "Minimize activity", "收起动态"))
        .focusable(true)
        .size(min_btn_sz, min_btn_sz)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .fill(Color::TRANSPARENT)
        .hover_fill(theme.wash)
        .press_brightness(0.94)
        .focus_ring(2.0, 1.0, theme.focus_ring)
        .radius(if theme.is_pixel() { 0.0 } else { 10.0 });

    if reduced_motion {
        min_btn = min_btn
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    }

    let min_btn = min_btn
        .on_press(|s: &mut GoodMorningAppState, tx: &mut Tx| {
            s.activity.set_collapsed(true);
            tx.focus("floating-activity-restore", tx.by_keys());
        })
        .on_a11y_action(
            |s: &mut GoodMorningAppState, _, action: A11yAction, tx: &mut Tx| {
                if action == A11yAction::Click {
                    s.activity.set_collapsed(true);
                    tx.focus("floating-activity-restore", true);
                    true
                } else {
                    false
                }
            },
        )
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

    // Reserve a scrollbar gutter whenever 3+ items may scroll inside the floating card so the
    // vertical scrollbar never overlaps item text or the right-aligned "Open →" button.
    let list_pr = if items.len() > 2 && (chat_avail_list_h.is_some() || items.len() > 3) {
        12.0
    } else {
        0.0
    };
    let mut list_col = col().w_full().min_w(0.0).gap(0.0).pr(list_pr);
    let mut working_slot = 0usize;

    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            list_col = list_col.child(el().a11y_hidden().w_full().h(1.0).my(10.0).fill(theme.line));
        }

        let is_waiting = item.state == "waiting";
        let is_alert = matches!(item.state.as_str(), "uncertain" | "unavailable");
        let state_color = if is_waiting {
            theme.warning
        } else if is_alert {
            theme.danger
        } else {
            theme.accent
        };

        let cozy_title = if item.state == "working" {
            let title = working_title_for_slot(working_slot, locale);
            working_slot += 1;
            title
        } else {
            activity_cozy_title(&item.state, locale)
        };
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
                    .font(theme.font_heading(ui_locale, 15.0))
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
        let open_label = match item.state.as_str() {
            "waiting" => tr_or(locale, "Answer", "去回复"),
            "working" | "queued" => tr_or(locale, "View", "查看"),
            _ => tr_or(locale, "Open", "打开"),
        };
        let open_btn = render_open_button(
            format!("activity-open-{idx}"),
            open_a11y,
            open_label,
            theme,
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
            .pt(2.0)
            .child(mode_chip)
            .child(open_btn);

        let item_card = col()
            .key(format!("activity-item-{idx}"))
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .child(body_row)
            .child(footer_row);

        list_col = list_col.child(item_card);
    }

    let scroll = ThemedScrollPane::new("activity-list-scroll", theme)
        .max_h(list_max_h)
        .reduced_motion(reduced_motion)
        .build(list_col);

    let card_body = col()
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(header)
        .child(scroll);

    SurfaceCard::new(theme)
        .key("floating-activity-window")
        .elevated(true)
        .padding(12.0)
        .gap(4.0)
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
    label_text: String,
    theme: &Theme,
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
            text(label_text)
                .font(theme.font_button(ui_locale, true))
                .color(theme.ink),
        )
        .child(open_arrow_icon(theme.accent, theme.is_pixel()));

    styled
        .on_press(on_press_fn)
        .on_a11y_action(
            move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                if action == A11yAction::Click {
                    on_a11y_fn(s);
                    true
                } else {
                    false
                }
            },
        )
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

fn working_title_for_slot(slot: usize, locale: Locale) -> String {
    let (en, zh) = WORKING_TITLES[slot % WORKING_TITLES.len()];
    tr_or(locale, en, zh)
}

fn activity_cozy_title(state: &str, locale: Locale) -> String {
    match state {
        "working" => working_title_for_slot(0, locale),
        "waiting" => tr_or(locale, "A little question for you.", "有个小问题想问你。"),
        "queued" => tr_or(locale, "Your request is in line.", "请求正在排队中。"),
        _ => tr_or(locale, "Let's check on this.", "请查看状态。"),
    }
}

fn activity_detail_label(state: &str, locale: Locale) -> String {
    match state {
        "working" => tr_or(locale, "Putting your briefing together", "正在为你整理简报"),
        "waiting" => tr_or(locale, "Waiting for your reply", "等你回复中"),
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
