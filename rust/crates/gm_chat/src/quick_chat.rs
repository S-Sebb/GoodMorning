//! Floating Quick Chat launcher & upward-popping `DrawerSheet` (`gm_chat::quick_chat`).
//!
//! Designed to overlay cleanly on top of Briefing, Schedule, Letters, or About Me screens so users
//! can ask their secretary, answer questions/permissions, or send quick updates without leaving
//! their current screen.

use gm_ui::assets::AssetRegistry;
use gm_ui::motion;
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, ButtonKind, DrawerSheet, TactileButton, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, TextEdit, col, el, row, text};

use crate::composer::{ComposerProps, composer_bar};
use crate::state::{ChatAction, ChatViewState};
use crate::transcript::{TranscriptProps, secretary_avatar, transcript_view};
use crate::{tr, tr_args};

/// Configuration for rendering the Floating Quick Chat launcher and modal drawer.
#[derive(Clone, Copy)]
pub struct QuickChatView<'a> {
    pub theme: &'a Theme,
    pub locale: Locale,
    pub assets: Option<&'a AssetRegistry>,
    pub reduced_motion: bool,
    pub viewport: (f32, f32),
}

impl<'a> QuickChatView<'a> {
    pub fn new(theme: &'a Theme, locale: Locale, viewport: (f32, f32)) -> Self {
        Self {
            theme,
            locale,
            assets: None,
            reduced_motion: false,
            viewport,
        }
    }

    pub fn assets(mut self, assets: Option<&'a AssetRegistry>) -> Self {
        self.assets = assets;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn build_overlay<S, L, E>(self, chat: &ChatViewState, lens: L, emit: E) -> El
    where
        S: 'static,
        L: for<'b> Fn(&'b mut S) -> &'b mut ChatViewState + Clone + 'static,
        E: Fn(&mut S, ChatAction) + Clone + 'static,
    {
        quick_chat_overlay(chat, self, lens, emit)
    }
}

/// Renders the floating Quick Chat launcher button pinned to the bottom-right corner with
/// secretary avatar badge and unread/active indicator dot.
pub fn quick_chat_launcher<S, L>(chat: &ChatViewState, props: QuickChatView<'_>, lens: L) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let narrow = props.viewport.0 < 520.0;

    let ask_label = match chat
        .detail
        .as_ref()
        .and_then(|d| d.secretary_name.as_deref())
        .or(chat.list.secretary_name.as_deref())
        .filter(|s| !s.trim().is_empty())
    {
        Some(name) => tr_args(l, "Ask {name}", &[("name", name)]),
        None => tr(l, "Ask your secretary"),
    };

    let dot_color = if chat.turn_status.is_waiting() {
        Some(t.warm)
    } else if chat.turn_status.is_busy() {
        Some(t.accent)
    } else if chat.quick_chat_unread {
        Some(t.warning)
    } else {
        None
    };

    let mut avatar_slot = el()
        .key("qc-avatar-slot")
        .size(38.0, 38.0)
        .child(secretary_avatar(chat, t, l, props.assets, 38.0));

    if let Some(dot_c) = dot_color {
        avatar_slot = avatar_slot.child(
            el().key("quick-chat-dot")
                .a11y_hidden()
                .size(11.0, 11.0)
                .fill(dot_c)
                .border(2.0, t.surface_elevated)
                .radius(if t.is_pixel() { 0.0 } else { 999.0 })
                .pin(None, Some(-1.0), Some(-1.0), None),
        );
    }

    let mut content = row()
        .key("qc-launcher-content")
        .items_center()
        .gap(9.0)
        .px(if narrow { 8.0 } else { 12.0 })
        .py(7.0)
        .child(avatar_slot);

    if !narrow {
        content = content.child(
            text(ask_label.clone())
                .font(t.font_button(l, true))
                .color(t.ink),
        );
    }

    let mut base = el()
        .key("quick-chat-launcher")
        .role("button")
        .label(ask_label)
        .focusable(true)
        .min_h(52.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.06)
        .press_brightness(0.94)
        .focus_ring(2.0, 2.0, t.focus_ring);

    if props.reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        base = base
            .press_offset(0.0, 2.0)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let framed = match t.style {
        StyleKind::Soft => base
            .fill(t.surface_elevated)
            .border(1.0, t.line)
            .radius(t.pill_radius)
            .box_shadow(t.card_shadow()),
        StyleKind::Pixel => attach_notched_frame(
            base.padding(t.pixel_unit),
            t.surface_elevated,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            true,
        ),
    };

    let lens_p = lens.clone();
    let button = framed
        .on_press(move |s: &mut S| {
            let st = lens_p(s);
            st.quick_chat_open = true;
            st.quick_chat_unread = false;
        })
        .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                let st = lens(s);
                st.quick_chat_open = true;
                st.quick_chat_unread = false;
                true
            } else {
                false
            }
        })
        .child(content);

    el().key("quick-chat-launcher-anchor")
        .pin(None, None, Some(16.0), Some(16.0))
        .child(button)
}

/// Renders the open Floating Quick Chat [`DrawerSheet`] (`modal(true, ...)` + `drawer_rise`
/// upward spring-pop) containing compact transcript, action chips, interactive question &
/// permission cards, and composer bar.
pub fn quick_chat_drawer<S, L, E>(
    chat: &ChatViewState,
    props: QuickChatView<'_>,
    lens: L,
    emit: E,
) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
    E: Fn(&mut S, ChatAction) + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let (vw, vh) = props.viewport;
    let drawer_max_w = (vw - 32.0).clamp(260.0, 460.0);
    let has_messages = chat.detail.as_ref().is_some_and(|d| {
        !d.messages.is_empty() || !d.forms.is_empty() || !d.permissions.is_empty()
    });

    // Reserve clean vertical budget for DrawerSheet chrome, subheader, action chips, and composer.
    let transcript_max_h = (vh * 0.44).clamp(160.0, 360.0);

    let sec_name = chat.secretary_display_name(l);
    let title = chat.active_title(l);

    let lens_new = lens.clone();
    let emit_new = emit.clone();
    let subheader = row()
        .key("qc-subheader")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(secretary_avatar(chat, t, l, props.assets, 30.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(sec_name)
                        .font(t.font_body_strong())
                        .color(t.ink)
                        .wrap(),
                )
                .child(
                    text(if chat.turn_status.is_busy() {
                        l.pick("Working…", "正在处理…")
                    } else if chat.turn_status.is_waiting() {
                        l.pick("Waiting for your answer", "等待你的回复")
                    } else {
                        l.pick("Quick chat", "快捷对话")
                    })
                    .font(t.font_caption())
                    .color(t.muted),
                ),
        )
        .child(if !chat.list.connected {
            Badge::new(l.pick("Offline", "离线"), t, l)
                .tone(BadgeTone::Danger)
                .build()
        } else {
            el()
        })
        .child(
            TactileButton::new("qc-new-btn", l.pick("New", "新建"), t, l)
                .kind(ButtonKind::Compact)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    lens_new(s).reset_to_new_chat();
                    emit_new(s, ChatAction::StartNewChat);
                }),
        );

    let transcript_well = col()
        .key("qc-transcript-well")
        .w_full()
        .min_w(0.0)
        .fill(t.canvas_alt)
        .border(
            if t.is_pixel() { t.pixel_unit } else { 1.0 },
            if t.is_pixel() { t.outline } else { t.line },
        )
        .radius(if t.is_pixel() { 0.0 } else { 12.0 })
        .child(transcript_view(
            chat,
            TranscriptProps {
                key_prefix: "qc",
                compact: true,
                max_h: Some(transcript_max_h),
                reduced_motion: props.reduced_motion,
                locale: l,
                theme: t,
                assets: props.assets,
            },
            lens.clone(),
            emit.clone(),
        ));

    let mut body = col()
        .key("qc-drawer-body")
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(subheader)
        .child(transcript_well);

    // Show quick suggested ActionChips above composer when a conversation is active
    // (empty conversations already display starter chips inside the empty-state greeting).
    if has_messages {
        let starters = chat.effective_starters(l);
        if !starters.is_empty() {
            let mut chip_row = row()
                .key("qc-quick-chips")
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .gap(6.0);
            for (idx, prompt) in starters.iter().take(3).enumerate() {
                let chip_key = format!("qc-chip-{idx}");
                let prompt_owned = prompt.clone();
                let lens_chip = lens.clone();
                chip_row = chip_row.child(
                    ActionChip::new(&chip_key, prompt, t, l)
                        .reduced_motion(props.reduced_motion)
                        .build(move |s: &mut S| {
                            let st = lens_chip(s);
                            st.composer = TextEdit::new(prompt_owned.clone());
                            st.error_banner = None;
                        }),
                );
            }
            body = body.child(chip_row);
        }
    }

    body = body.child(composer_bar(
        chat,
        ComposerProps {
            key_prefix: "qc",
            compact: true,
            reduced_motion: props.reduced_motion,
            locale: l,
            theme: t,
        },
        lens.clone(),
        emit.clone(),
    ));

    let lens_close = lens;
    let emit_close = emit;
    DrawerSheet::new("quick-chat-drawer", &title, t, l)
        .focus_return("quick-chat-launcher")
        .max_w(drawer_max_w)
        .reduced_motion(props.reduced_motion)
        .build(
            move |s: &mut S| {
                lens_close(s).quick_chat_open = false;
                emit_close(s, ChatAction::CloseQuickChat);
            },
            body,
        )
}

/// Renders the complete Floating Quick Chat overlay layer: always pins the floating launcher in
/// the bottom-right corner and mounts the modal [`DrawerSheet`] above it when `quick_chat_open`
/// is true (preserving focus return to the launcher on Escape or outside click).
pub fn quick_chat_overlay<S, L, E>(
    chat: &ChatViewState,
    props: QuickChatView<'_>,
    lens: L,
    emit: E,
) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
    E: Fn(&mut S, ChatAction) + Clone + 'static,
{
    let mut layer = el()
        .key("quick-chat-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(quick_chat_launcher(chat, props, lens.clone()));

    if chat.quick_chat_open {
        layer = layer.child(quick_chat_drawer(chat, props, lens, emit));
    }

    layer
}
