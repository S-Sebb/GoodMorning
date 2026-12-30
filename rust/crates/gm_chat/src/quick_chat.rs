//! Floating Quick Chat launcher & upward-popping modal drawer (`gm_chat::quick_chat`).
//!
//! Designed to overlay cleanly on top of Briefing, Schedule, Letters, or About Me screens so users
//! can ask their secretary, answer questions/permissions, or send quick updates without leaving
//! their current screen. Features:
//! - Single merged compact header row (avatar + title + New + Close),
//! - `>= 44pt` touch targets on phone viewports (`vw < 600pt`),
//! - Short-viewport safe layout (`844x390` landscape and `390x480` keyboard-open) keeping the
//!   composer inside the viewport at all times,
//! - True Rune `modal(true, ...)` focus trap, Escape/outside-click dismiss, `focus_return`, and
//!   `motion::drawer_rise` spring animation.

use gm_ui::assets::AssetRegistry;
use gm_ui::motion;
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{Badge, BadgeTone, QuickChatPill, attach_notched_frame};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, LineCap, Shape, canvas_with, col, el, row, spacer, text};

use crate::composer::{ComposerProps, composer_bar};
use crate::state::{ChatAction, ChatViewState, secretary_avatar_from_id};
use crate::transcript::{TranscriptProps, secretary_avatar, transcript_view};
use crate::{tr, tr_args};

/// Configuration for rendering the Floating Quick Chat launcher and modal drawer.
#[derive(Clone, Copy)]
pub struct QuickChatView<'a> {
    pub theme: &'a Theme,
    pub locale: Locale,
    pub assets: Option<&'a AssetRegistry>,
    pub reduced_motion: bool,
    pub overlay_covering: bool,
    pub avatar_ready: bool,
    pub viewport: (f32, f32),
    pub launcher_key: &'static str,
    pub user_name: Option<&'a str>,
}

impl<'a> QuickChatView<'a> {
    pub fn new(theme: &'a Theme, locale: Locale, viewport: (f32, f32)) -> Self {
        Self {
            theme,
            locale,
            assets: None,
            reduced_motion: false,
            overlay_covering: false,
            avatar_ready: true,
            viewport,
            launcher_key: "quick-chat-launcher",
            user_name: None,
        }
    }

    pub fn user_name(mut self, name: Option<&'a str>) -> Self {
        self.user_name = name;
        self
    }

    pub fn assets(mut self, assets: Option<&'a AssetRegistry>) -> Self {
        self.assets = assets;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn overlay_covering(mut self, covering: bool) -> Self {
        self.overlay_covering = covering;
        self
    }

    pub fn avatar_ready(mut self, ready: bool) -> Self {
        self.avatar_ready = ready;
        self
    }

    /// Key of the button that opened the drawer, which gets keyboard focus back on close.
    pub fn launcher_key(mut self, key: &'static str) -> Self {
        self.launcher_key = key;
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

/// `"Ask Aria"` (or `"Ask secretary"` before a name is known).
pub fn quick_chat_label(chat: &ChatViewState, locale: Locale) -> String {
    match chat
        .detail
        .as_ref()
        .and_then(|d| d.secretary_name.as_deref())
        .or(chat.list.secretary_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => tr_args(locale, "Ask {name}", &[("name", name)]),
        None => locale.pick("Ask secretary", "问问秘书").to_owned(),
    }
}

/// Status dot on the Quick Chat button: waiting for the user, working, or unread.
pub fn quick_chat_dot_color(chat: &ChatViewState, theme: &Theme) -> Option<Color> {
    if chat.turn_status.is_waiting() {
        Some(theme.warm)
    } else if chat.turn_status.is_busy() {
        Some(theme.accent)
    } else if chat.quick_chat_unread {
        Some(theme.chat.special_outreach)
    } else {
        None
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
    let narrow = props.viewport.0 < 840.0;

    let ask_label = quick_chat_label(chat, l);
    let dot_color = quick_chat_dot_color(chat, t);

    // Use `gm_ui::widgets::QuickChatPill` on both desktop (avatar + "Ask {name}") and phone
    // (`compact_orb(true)` circular avatar orb) when bundled portrait assets are active.
    let button = if chat.custom_avatar_image.is_none()
        && let Some(reg) = props.assets
    {
        let avatar = secretary_avatar_from_id(&chat.list.avatar);
        let lens_p = lens.clone();
        let mut pill = QuickChatPill::new("quick-chat-launcher", reg, avatar, &ask_label, t, l)
            .compact_orb(narrow)
            .unread(false)
            .reduced_motion(props.reduced_motion)
            .build(move |s: &mut S| {
                let st = lens_p(s);
                st.quick_chat_open = true;
                st.quick_chat_unread = false;
            });
        if let Some(dot_c) = dot_color {
            pill = pill.child(
                el().key("quick-chat-dot")
                    .a11y_hidden()
                    .size(11.0, 11.0)
                    .fill(dot_c)
                    .border(2.0, t.surface_elevated)
                    .radius(if t.is_pixel() { 0.0 } else { 999.0 })
                    .pin(None, Some(4.0), Some(4.0), None),
            );
        }
        pill
    } else {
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
            .pl(7.0)
            .pr(if narrow { 7.0 } else { 16.0 })
            .py(6.0)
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
            .min_h(50.0)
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
                .border(1.25, t.chat.chat_border)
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

        // Omit `.on_a11y_action` so Rune emits a native `<button>` in `[data-rune-a11y]`.
        framed
            .on_press(move |s: &mut S| {
                let st = lens(s);
                st.quick_chat_open = true;
                st.quick_chat_unread = false;
            })
            .child(content)
    };

    el().key("quick-chat-launcher-anchor")
        .pin(None, None, Some(16.0), Some(16.0))
        .child(button)
}

fn qc_icon_button<S: 'static>(
    key: &str,
    a11y_label: String,
    touch_friendly: bool,
    reduced_motion: bool,
    t: &Theme,
    icon: El,
    on_click: impl Fn(&mut S) + Clone + 'static,
) -> El {
    let sz = if touch_friendly { 44.0 } else { 34.0 };
    let mut base = el()
        .key(key)
        .role("button")
        .label(a11y_label)
        .focusable(true)
        .size(sz, sz)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.06)
        .press_brightness(0.94)
        .focus_ring(2.0, 2.0, t.focus_ring);
    if reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    }
    let framed = match t.style {
        StyleKind::Soft => base.fill(t.wash).border(1.0, t.line).radius(12.0),
        StyleKind::Pixel => attach_notched_frame(
            base,
            t.button_fill,
            t.button_high,
            t.button_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        ),
    };
    let press_cb = on_click.clone();
    framed
        .on_press(move |s: &mut S| press_cb(s))
        .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                on_click(s);
                true
            } else {
                false
            }
        })
        .child(icon)
}

fn qc_plus_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(2)
                .view_box(16.0, 16.0)
                .rect([7.0, 3.0, 2.0, 10.0], color)
                .rect([3.0, 7.0, 10.0, 2.0], color)
        } else {
            Shape::with_capacity(2).view_box(24.0, 24.0).stroke_svg(
                "M12 5v14M5 12h14",
                2.0,
                LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(16.0, 16.0)
}

fn qc_close_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            let mut s = Shape::with_capacity(10).view_box(16.0, 16.0);
            for i in 0..5 {
                let f = 3.0 + i as f32 * 2.0;
                let r = 11.0 - i as f32 * 2.0;
                s = s
                    .rect([f, f, 2.0, 2.0], color)
                    .rect([r, f, 2.0, 2.0], color);
            }
            s
        } else {
            Shape::with_capacity(2).view_box(24.0, 24.0).stroke_svg(
                "M6 6l12 12M18 6 6 18",
                2.0,
                LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(16.0, 16.0)
}

/// Renders the open Floating Quick Chat modal drawer (`modal(true, ...)` + `drawer_rise`) with a
/// single compact 1-line header row (avatar + title + `+` + `×`), `>= 44pt` phone touch targets,
/// short-viewport safe transcript sizing, action chips, interactive cards, and composer bar.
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
    let is_phone = vw < 600.0;
    let is_short = vh < 560.0;

    let outer_pad = if is_short { 8.0 } else { 14.0 };
    let panel_pad = if is_short { 12.0 } else { 14.0 };
    let drawer_max_w = (vw - outer_pad * 2.0).clamp(260.0, 460.0);
    let drawer_max_h = (vh - outer_pad * 2.0).max(200.0);

    // Reserve vertical space for merged header + composer (+ wrapped attachment chips, upload
    // hint, and inline error banner) AND allow the transcript well to shrink cleanly inside
    // `max_h(drawer_max_h)` so the composer/error never overflow off-screen on short viewports.
    let header_h = if is_phone { 46.0 } else { 36.0 };
    let att_count = chat.pending_attachments.len();
    let att_rows = if att_count == 0 {
        0
    } else if drawer_max_w < 360.0 {
        att_count
    } else {
        att_count.div_ceil(2)
    };
    let attachments_h = if att_rows > 0 {
        (att_rows as f32 * 44.0 + 10.0).min(140.0)
    } else {
        0.0
    };
    let upload_hint_h = if chat.has_uploading_attachment() {
        26.0
    } else {
        0.0
    };
    let error_banner_h = if chat
        .error_banner
        .as_deref()
        .is_some_and(|e| !e.trim().is_empty())
    {
        36.0
    } else {
        0.0
    };
    let composer_h =
        (if is_phone { 62.0 } else { 58.0 }) + attachments_h + upload_hint_h + error_banner_h;
    let chrome_overhead = outer_pad * 2.0 + panel_pad * 2.0 + header_h + composer_h + 44.0;
    let transcript_max_h = (vh - chrome_overhead).clamp(56.0, 380.0);

    let title = chat.active_title(l);

    let lens_new = lens.clone();
    let emit_new = emit.clone();
    let new_btn = qc_icon_button(
        "qc-new-btn",
        tr(l, "New conversation"),
        is_phone,
        props.reduced_motion,
        t,
        qc_plus_icon(t.ink, t.is_pixel()),
        move |s: &mut S| {
            lens_new(s).start_new_chat();
            emit_new(s, ChatAction::StartNewChat);
        },
    );

    let lens_close_btn = lens.clone();
    let emit_close_btn = emit.clone();
    let close_btn = qc_icon_button(
        "quick-chat-drawer-close",
        l.pick("Close", "关闭").to_owned(),
        is_phone,
        props.reduced_motion,
        t,
        qc_close_icon(t.muted, t.is_pixel()),
        move |s: &mut S| {
            lens_close_btn(s).quick_chat_open = false;
            emit_close_btn(s, ChatAction::CloseQuickChat);
        },
    );

    // Compact 1-line header row: portrait + title + optional Offline badge + `+` + `×` (no subtitle).
    let mut header = row()
        .key("qc-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(secretary_avatar(chat, t, l, props.assets, 32.0))
        .child(
            text(title.clone())
                .font(t.font_display(l, 17.0))
                .color(t.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );

    if !chat.list.connected {
        header = header.child(
            Badge::new(l.pick("Offline", "离线"), t, l)
                .tone(BadgeTone::Danger)
                .build(),
        );
    }

    header = header.child(new_btn).child(close_btn);

    let qc_transcript = transcript_view(
        chat,
        TranscriptProps {
            key_prefix: "qc",
            compact: true,
            max_h: Some(transcript_max_h),
            reduced_motion: props.reduced_motion,
            overlay_covering: props.overlay_covering,
            avatar_ready: props.avatar_ready,
            top_clearance: 0.0,
            user_name: props.user_name,
            locale: l,
            theme: t,
            assets: props.assets,
        },
        lens.clone(),
        emit.clone(),
    );
    // Flat borderless transcript well inside the drawer (two surface levels max).
    let transcript_well = col()
        .key("qc-transcript-well")
        .w_full()
        .min_w(0.0)
        .shrink()
        .min_h(0.0)
        .fill(t.chat.chat_paper)
        .radius(if t.is_pixel() { 0.0 } else { 12.0 })
        .clip_rounded(if t.is_pixel() { 0.0 } else { 12.0 })
        .child(qc_transcript);

    let panel_inner = col()
        .key("drawer-content")
        .w_full()
        .min_w(0.0)
        .shrink()
        .min_h(0.0)
        .gap(if is_short { 8.0 } else { 10.0 })
        .mount_whole()
        .instant_changes()
        .child(header)
        .child(transcript_well)
        .child(composer_bar(
            chat,
            ComposerProps {
                key_prefix: "qc",
                compact: true,
                touch_friendly: is_phone,
                reduced_motion: props.reduced_motion,
                locale: l,
                theme: t,
            },
            lens.clone(),
            emit.clone(),
        ));

    let lens_modal = lens;
    let emit_modal = emit;
    let mut panel_base = col()
        .key("quick-chat-drawer")
        .role("dialog")
        .label(title)
        .modal(true, move |s: &mut S| {
            lens_modal(s).quick_chat_open = false;
            emit_modal(s, ChatAction::CloseQuickChat);
        })
        .focus_return(props.launcher_key)
        .w_full()
        .max_w(drawer_max_w)
        .max_h(drawer_max_h)
        .shrink()
        .min_h(0.0);
    if props.reduced_motion {
        panel_base = panel_base.mount_whole().instant_changes();
    }

    let panel = match t.style {
        StyleKind::Soft => panel_base
            .padding(panel_pad)
            .fill(t.surface_elevated)
            .border(1.0, t.line_strong())
            .radius(24.0)
            .box_shadow(t.popover_shadow())
            .child(panel_inner),
        StyleKind::Pixel => attach_notched_frame(
            panel_base.padding(panel_pad + t.pixel_unit),
            t.surface_elevated,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            true,
        )
        .child(panel_inner),
    };

    let mut overlay = el()
        .key("quick-chat-drawer-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(motion::drawer_rise(props.reduced_motion));
    if props.reduced_motion {
        overlay = overlay.mount_whole().instant_changes();
    } else {
        overlay = overlay
            .animated_changes()
            .transition_motion(motion::POP, rune::Anim::from(motion::EXIT_TWEEN));
    }

    overlay
        .child(
            el().key("quick-chat-drawer-scrim")
                .a11y_hidden()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(t.scrim)
                .mount_whole()
                .instant_changes(),
        )
        .child(
            col()
                .w_full()
                .h_full()
                .padding(outer_pad)
                .items_center()
                .mount_whole()
                .instant_changes()
                .child(spacer())
                .child(panel),
        )
}

/// Renders the complete Floating Quick Chat overlay layer: always pins the floating launcher in
/// the bottom-right corner and mounts the modal drawer above it when `quick_chat_open` is true
/// (preserving focus return to the launcher on Escape or outside click).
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
