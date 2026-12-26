//! Responsive Full Secretary Chat (`/chat`) view (`gm_chat::full_chat`).
//!
//! - On desktop (`viewport.0 >= 840pt`): two-pane layout with a collapsible conversation sidebar
//!   (New Chat button, clean active/unread styling, timezone-aware timestamps) and main transcript
//!   + composer pane.
//! - On mobile (`viewport.0 < 840pt`, tested at `390x844`): full-width transcript pane with zero
//!   horizontal overflow and a slide-over modal [`DrawerSheet`] conversation list.

use gm_core::chat::{ChatMode, ChatSummary};
use gm_ui::assets::{AssetRegistry, DeskIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, ButtonKind, DrawerSheet, TactileButton, ThemedScrollPane,
    attach_notched_frame, scene_backdrop, scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, TextEdit, col, el, row, spacer, text};

use crate::cards::special_icon_tile;
use crate::composer::{ComposerProps, composer_bar};
use crate::state::{ChatAction, ChatViewState};
use crate::transcript::{TranscriptProps, secretary_avatar, transcript_view};
use crate::{format_epoch_short, special_card_bg, special_card_border, tr};

/// Horizontal viewport threshold (logical points) separating desktop two-pane and mobile drawer.
pub const DESKTOP_SIDEBAR_BREAKPOINT: f32 = 840.0;

/// Builder for rendering the full Secretary Chat (`/chat`) screen.
#[derive(Clone, Copy)]
pub struct FullChatView<'a> {
    pub theme: &'a Theme,
    pub locale: Locale,
    pub assets: Option<&'a AssetRegistry>,
    pub reduced_motion: bool,
    pub viewport: (f32, f32),
}

impl<'a> FullChatView<'a> {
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

    pub fn build<S, L, E>(self, chat: &ChatViewState, lens: L, emit: E) -> El
    where
        S: 'static,
        L: for<'b> Fn(&'b mut S) -> &'b mut ChatViewState + Clone + 'static,
        E: Fn(&mut S, ChatAction) + Clone + 'static,
    {
        full_chat_view(chat, self, lens, emit)
    }
}

/// Renders the responsive Full Secretary Chat (`/chat`) view.
pub fn full_chat_view<S, L, E>(
    chat: &ChatViewState,
    props: FullChatView<'_>,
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
    let is_desktop = props.viewport.0 >= DESKTOP_SIDEBAR_BREAKPOINT;

    let main_pane = render_main_pane(chat, props, is_desktop, lens.clone(), emit.clone());

    let layout = if is_desktop {
        let sidebar = render_desktop_sidebar(chat, props, lens.clone(), emit.clone());
        row()
            .key("chat-desktop-layout")
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .padding(18.0)
            .gap(18.0)
            .child(sidebar)
            .child(main_pane)
    } else {
        let phone_identity = render_phone_identity_bar(chat, props, lens.clone());
        col()
            .key("chat-mobile-layout")
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .px(10.0)
            .py(10.0)
            .gap(10.0)
            .child(phone_identity)
            .child(main_pane)
    };

    let mut root = el()
        .key("chat-root")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0);
    if chat.render_backdrop {
        root = root.fill(t.canvas).child(scene_backdrop(t, props.assets));
    }
    root = root.child(layout);

    if !is_desktop && chat.mobile_sidebar_open {
        let drawer_title = tr(l, "Conversations");
        let drawer_max_w = (props.viewport.0 - 24.0).clamp(240.0, 360.0);
        let list_max_h = (props.viewport.1 * 0.55).clamp(180.0, 460.0);
        let lens_close = lens.clone();
        let drawer_body = render_sidebar_contents(
            chat,
            props,
            true,
            Some(list_max_h),
            lens.clone(),
            emit.clone(),
        );
        let drawer = DrawerSheet::new("chat-mobile-sidebar-drawer", &drawer_title, t, l)
            .focus_return("chat-mobile-sidebar-btn")
            .max_w(drawer_max_w)
            .reduced_motion(props.reduced_motion)
            .build(
                move |s: &mut S| {
                    lens_close(s).mobile_sidebar_open = false;
                },
                drawer_body,
            );
        root = root.child(drawer);
    }

    root
}

/// Cozy conversation/sidebar card matching GoodMorning's `2px var(--chat-border)` rounded frame
/// (`24–28pt` Soft / notched 3D bevel Pixel).
fn cozy_panel_frame(key: &str, t: &Theme, radius: f32, padding: f32, body: El) -> El {
    match t.style {
        StyleKind::Soft => col()
            .key(key)
            .padding(padding)
            .fill(t.surface)
            .border(2.0, t.chat.chat_border)
            .radius(radius)
            .box_shadow(t.card_shadow())
            .child(
                col()
                    .key("card-body")
                    .w_full()
                    .grow(1.0)
                    .min_w(0.0)
                    .min_h(0.0)
                    .child(body),
            ),
        StyleKind::Pixel => attach_notched_frame(
            col().key(key).padding(padding + t.pixel_unit),
            t.surface,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            true,
        )
        .child(
            col()
                .key("card-body")
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .child(body),
        ),
    }
}

/// Warm phone identity header sitting directly above the cozy conversation panel (matching
/// `assets/readme/secretary-mobile.png`: smiling circular portrait + serif secretary name + Chats).
fn render_phone_identity_bar<S, L>(chat: &ChatViewState, props: FullChatView<'_>, lens: L) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let sec_name = chat.secretary_display_name(l);

    let bar = row()
        .key("chat-phone-identity")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .px(4.0)
        .child(secretary_avatar(chat, t, l, props.assets, 42.0))
        .child(
            text(sec_name)
                .font(t.font_display(l, 22.0))
                .color(t.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            TactileButton::new("chat-mobile-sidebar-btn", l.pick("Chats", "对话"), t, l)
                .a11y_label(l.pick("Open conversations list", "打开对话列表"))
                .kind(ButtonKind::Compact)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    lens(s).mobile_sidebar_open = true;
                })
                .min_h(44.0),
        );
    scenic_header_panel("chat-phone-identity-backing", t, 8.0, bar)
}

fn render_desktop_sidebar<S, L, E>(
    chat: &ChatViewState,
    props: FullChatView<'_>,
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

    if chat.desktop_sidebar_collapsed {
        let lens_exp = lens.clone();
        let lens_new = lens.clone();
        let emit_new = emit.clone();
        let rail = col()
            .key("chat-sidebar-rail")
            .w_full()
            .h_full()
            .items_center()
            .gap(10.0)
            .child(secretary_avatar(chat, t, l, props.assets, 40.0))
            .child(
                TactileButton::new("chat-sidebar-toggle", ">", t, l)
                    .a11y_label(l.pick("Expand sidebar", "展开对话列表"))
                    .kind(ButtonKind::Compact)
                    .reduced_motion(props.reduced_motion)
                    .build(move |s: &mut S| {
                        lens_exp(s).desktop_sidebar_collapsed = false;
                    }),
            )
            .child(
                TactileButton::new("chat-new-btn", "+", t, l)
                    .a11y_label(&tr(l, "New conversation"))
                    .kind(ButtonKind::Primary)
                    .reduced_motion(props.reduced_motion)
                    .build(move |s: &mut S| {
                        lens_new(s).start_new_chat();
                        emit_new(s, ChatAction::StartNewChat);
                    }),
            );
        return cozy_panel_frame("chat-sidebar", t, 24.0, 10.0, rail)
            .w(72.0)
            .h_full()
            .min_h(0.0);
    }

    let sec_name = chat.secretary_display_name(l);
    let lens_col = lens.clone();
    let identity_header = row()
        .key("chat-sidebar-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(12.0)
        .child(secretary_avatar(chat, t, l, props.assets, 48.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(sec_name)
                        .font(t.font_display(l, 23.0))
                        .color(t.ink)
                        .wrap(),
                )
                .child(
                    text(tr(l, "Your personal secretary"))
                        .font(t.font_subtitle(l))
                        .color(t.muted),
                ),
        )
        .child(
            TactileButton::new("chat-sidebar-toggle", "<", t, l)
                .a11y_label(l.pick("Collapse sidebar", "收起对话列表"))
                .kind(ButtonKind::Compact)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    lens_col(s).desktop_sidebar_collapsed = true;
                }),
        );

    let list_body = render_sidebar_contents(chat, props, false, None, lens, emit);
    let sidebar_col = col()
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(12.0)
        .child(identity_header)
        .child(el().w_full().h(1.0).fill(t.line).a11y_hidden())
        .child(list_body);

    cozy_panel_frame("chat-sidebar", t, 26.0, 16.0, sidebar_col)
        .w(300.0)
        .h_full()
        .min_h(0.0)
}

fn render_sidebar_contents<S, L, E>(
    chat: &ChatViewState,
    props: FullChatView<'_>,
    close_mobile_on_select: bool,
    max_h: Option<f32>,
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

    let new_label = l.pick("+ New chat", "+ 新对话");
    let new_key = if close_mobile_on_select {
        "chat-mobile-new-btn"
    } else {
        "chat-new-btn"
    };
    let lens_new = lens.clone();
    let emit_new = emit.clone();
    let new_btn = TactileButton::new(new_key, new_label, t, l)
        .kind(ButtonKind::Primary)
        .reduced_motion(props.reduced_motion)
        .build(move |s: &mut S| {
            let st = lens_new(s);
            st.start_new_chat();
            if close_mobile_on_select {
                st.mobile_sidebar_open = false;
            }
            emit_new(s, ChatAction::StartNewChat);
        });

    // Reserve scrollbar gutter only when many chats exist so short lists align flush with New chat.
    let list_pr = if chat.list.chats.len() > 7 { 14.0 } else { 0.0 };
    let mut list_items = col()
        .key("chat-history-list")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .pr(list_pr);

    if chat.list.chats.is_empty() {
        list_items = list_items.child(
            el().w_full().py(14.0).child(
                text(tr(l, "Your conversations will appear here."))
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            ),
        );
    } else {
        let mut ordered: Vec<&ChatSummary> = chat.list.chats.iter().collect();
        ordered.sort_by(|a, b| b.active.total_cmp(&a.active));
        for summary in ordered {
            let is_active = chat.active_chat_id.as_deref() == Some(summary.id.as_str());
            list_items = list_items.child(render_chat_summary_row(
                chat,
                summary,
                is_active,
                close_mobile_on_select,
                props,
                lens.clone(),
                emit.clone(),
            ));
        }
    }

    let scroll_key = if close_mobile_on_select {
        "chat-mobile-sidebar-scroll"
    } else {
        "chat-sidebar-scroll"
    };
    let mut scroll = ThemedScrollPane::new(scroll_key, t);
    if let Some(mh) = max_h {
        scroll = scroll.max_h(mh);
    }

    col()
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .gap(10.0)
        .child(new_btn.w_full())
        .child(scroll.build(list_items))
}

fn render_chat_summary_row<S, L, E>(
    chat: &ChatViewState,
    summary: &ChatSummary,
    is_active: bool,
    close_mobile: bool,
    props: FullChatView<'_>,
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
    let row_key = if close_mobile {
        format!("chat-mobile-item-{}", summary.id)
    } else {
        format!("chat-item-{}", summary.id)
    };
    let display_title = if summary.title.trim().is_empty() {
        tr(l, "Conversation")
    } else {
        summary.title.clone()
    };
    let time_str = format_epoch_short(summary.active, chat.list.timezone.as_deref(), l);

    // Clean single unread dot (no duplicate "New" badge) and no redundant "Current" badge.
    let mut title_row = row().w_full().min_w(0.0).items_center().gap(7.0);
    if summary.unread {
        title_row = title_row.child(
            el().a11y_hidden()
                .size(8.0, 8.0)
                .fill(t.chat.special_outreach)
                .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
        );
    }
    title_row = title_row.child(
        text(display_title.clone())
            .font(if is_active || summary.unread {
                t.font_body_strong()
            } else {
                t.font_body()
            })
            .color(t.ink)
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
    );

    let mut inner = col()
        .key("chat-item-inner")
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .px(11.0)
        .py(9.0)
        .child(title_row);

    if !time_str.is_empty() {
        inner = inner.child(text(time_str).font(t.font_caption()).color(t.muted));
    }

    let fill = if is_active { t.accent_wash } else { t.field };
    let base = el()
        .key(row_key)
        .role("button")
        .label(display_title)
        .checked(is_active)
        .focusable(true)
        .w_full()
        .min_w(0.0)
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.96)
        .focus_ring(2.0, 1.0, t.focus_ring);

    let framed = match t.style {
        StyleKind::Soft => base
            .fill(fill)
            .border(
                if is_active { 1.5 } else { 1.0 },
                if is_active { t.accent } else { t.line },
            )
            .radius(t.control_radius),
        StyleKind::Pixel => attach_notched_frame(
            base.padding(t.pixel_unit),
            fill,
            if is_active { t.bevel_high } else { t.field },
            t.bevel_low,
            if is_active { t.accent } else { t.outline },
            t.drop_shadow,
            t.pixel_unit,
            false,
        ),
    };

    let id_press = summary.id.clone();
    let id_a11y = summary.id.clone();
    let lens_p = lens.clone();
    let emit_p = emit.clone();

    framed
        .on_press(move |s: &mut S| {
            let st = lens_p(s);
            st.select_chat(id_press.clone());
            if close_mobile {
                st.mobile_sidebar_open = false;
            }
            emit_p(s, ChatAction::SelectChat(id_press.clone()));
        })
        .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                let st = lens(s);
                st.select_chat(id_a11y.clone());
                if close_mobile {
                    st.mobile_sidebar_open = false;
                }
                emit(s, ChatAction::SelectChat(id_a11y.clone()));
                true
            } else {
                false
            }
        })
        .child(inner)
}

fn render_help_pill<S, L>(chat: &ChatViewState, props: FullChatView<'_>, lens: L) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let open = chat.help_guide_open;
    let label = tr(l, "What can I ask?");
    let fg = if open { t.accent } else { t.muted };
    let border = if open { t.accent } else { t.line };
    let fill = if open { t.wash } else { t.surface };

    let mark = el()
        .a11y_hidden()
        .size(22.0, 22.0)
        .center()
        .border(1.25, fg)
        .radius(if t.is_pixel() { 0.0 } else { 999.0 })
        .child(text("?").font(t.font_badge(l)).color(fg));

    let inner = row()
        .key("help-pill-inner")
        .items_center()
        .gap(8.0)
        .pl(6.0)
        .pr(14.0)
        .py(5.0)
        .child(mark)
        .child(text(label.clone()).font(t.font_caption()).color(fg));

    let mut base = el()
        .key("chat-help-btn")
        .role("button")
        .label(label)
        .expanded(open)
        .focusable(true)
        .min_h(34.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.96)
        .focus_ring(2.0, 2.0, t.focus_ring);

    if props.reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    }

    let framed = match t.style {
        StyleKind::Soft => base.fill(fill).border(1.0, border).radius(999.0),
        StyleKind::Pixel => attach_notched_frame(
            base,
            fill,
            t.bevel_high,
            t.bevel_low,
            if open { t.accent } else { t.outline },
            t.drop_shadow,
            t.pixel_unit,
            false,
        ),
    };

    let lens_p = lens.clone();
    framed
        .on_press(move |s: &mut S| {
            let st = lens_p(s);
            st.help_guide_open = !st.help_guide_open;
        })
        .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                let st = lens(s);
                st.help_guide_open = !st.help_guide_open;
                true
            } else {
                false
            }
        })
        .child(inner)
}

fn render_help_guide_card<S, L>(chat: &ChatViewState, props: FullChatView<'_>, lens: L) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let special = t.chat.special_question;
    let bg = special_card_bg(t, special);
    let border = special_card_border(t, special);

    let starters = chat.effective_starters(l);
    let mut chips = row().w_full().min_w(0.0).flex_wrap().gap(6.0);
    for (idx, prompt) in starters.iter().take(4).enumerate() {
        let chip_key = format!("chat-guide-starter-{idx}");
        let prompt_owned = prompt.clone();
        let lens_chip = lens.clone();
        chips = chips.child(
            ActionChip::new(&chip_key, prompt, t, l)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    let st = lens_chip(s);
                    st.composer = TextEdit::new(prompt_owned.clone());
                    st.help_guide_open = false;
                    st.error_banner = None;
                }),
        );
    }

    let body = col()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(special_icon_tile(
                    props.assets,
                    DeskIcon::Idea,
                    special,
                    t,
                    26.0,
                ))
                .child(
                    text(tr(
                        l,
                        "Write naturally; no commands are needed. Enter sends your message; Shift+Enter adds a new line.",
                    ))
                    .font(t.font_caption())
                    .color(t.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
                ),
        )
        .child(chips);

    let mut card = match t.style {
        StyleKind::Soft => el()
            .key("chat-help-guide")
            .w_full()
            .min_w(0.0)
            .padding(12.0)
            .fill(bg)
            .border(1.0, border)
            .radius(16.0)
            .transition(motion::inline_reveal(props.reduced_motion))
            .child(body),
        StyleKind::Pixel => attach_notched_frame(
            el().key("chat-help-guide")
                .w_full()
                .min_w(0.0)
                .padding(12.0 + t.pixel_unit),
            bg,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(body),
    };
    if props.reduced_motion {
        card = card.mount_whole().instant_changes();
    }
    card
}

fn render_main_pane<S, L, E>(
    chat: &ChatViewState,
    props: FullChatView<'_>,
    is_desktop: bool,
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
    let topic = chat.active_title(l);
    let mode = chat
        .detail
        .as_ref()
        .map(|d| d.mode.clone())
        .unwrap_or(ChatMode::Secretary);

    let eyebrow = match mode {
        ChatMode::Initialize => l.pick("INITIALIZE", "初始化"),
        ChatMode::Todo => l.pick("TO-DO", "待办"),
        ChatMode::Eureka => l.pick("EUREKA", "灵感"),
        _ => l.pick("SECRETARY", "私人秘书"),
    };

    let title_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(text(eyebrow).font(t.font_eyebrow(l)).color(t.muted))
        .child(
            text(topic)
                .font(t.font_display(l, if is_desktop { 22.0 } else { 18.0 }))
                .color(t.ink)
                .wrap(),
        );

    let mut header = row()
        .key("chat-main-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(if is_desktop { 12.0 } else { 8.0 })
        .child(title_col);

    if mode != ChatMode::Secretary {
        let mode_label = match mode {
            ChatMode::Initialize => l.pick("Initialize", "初始化"),
            ChatMode::Todo => l.pick("To-do", "待办"),
            ChatMode::Eureka => l.pick("Eureka", "灵感"),
            _ => l.pick("Secretary", "秘书"),
        };
        header = header.child(Badge::new(mode_label, t, l).tone(BadgeTone::Accent).build());
    }

    if !chat.list.connected {
        header = header.child(
            Badge::new(l.pick("Offline", "离线"), t, l)
                .tone(BadgeTone::Danger)
                .build(),
        );
    }

    if !is_desktop {
        let lens_new = lens.clone();
        let emit_new = emit.clone();
        let new_label = l.pick("+ New", "+ 新对话");
        header = header.child(
            TactileButton::new("chat-new-btn", new_label, t, l)
                .a11y_label(&tr(l, "New conversation"))
                .kind(ButtonKind::Primary)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    lens_new(s).start_new_chat();
                    emit_new(s, ChatAction::StartNewChat);
                })
                .min_h(44.0),
        );
    }

    let topic_hint = text(l.pick(
        "Continue this topic, or start a new conversation for something different.",
        "继续当前话题，或新建对话聊点别的。",
    ))
    .font(if is_desktop {
        t.font_subtitle(l)
    } else {
        t.font_caption()
    })
    .color(t.muted)
    .wrap();

    let help_row = row()
        .key("chat-help-row")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(render_help_pill(chat, props, lens.clone()))
        .child(spacer());

    let is_busy = chat.turn_status.is_busy();
    let well_border = if is_busy {
        t.accent
    } else if t.is_pixel() {
        t.outline
    } else {
        t.chat.chat_border
    };
    let inner_transcript = transcript_view(
        chat,
        TranscriptProps {
            key_prefix: "chat",
            compact: !is_desktop,
            max_h: None,
            reduced_motion: props.reduced_motion,
            locale: l,
            theme: t,
            assets: props.assets,
        },
        lens.clone(),
        emit.clone(),
    );
    let transcript_box = match t.style {
        StyleKind::Soft => col()
            .key("chat-transcript-well")
            .w_full()
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .fill(t.chat.chat_paper)
            .border(2.0, well_border)
            .radius(20.0)
            .clip_rounded(20.0)
            .child(inner_transcript),
        StyleKind::Pixel => attach_notched_frame(
            col()
                .key("chat-transcript-well")
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .padding(t.pixel_unit),
            t.chat.chat_paper,
            t.bevel_low,
            t.bevel_high,
            well_border,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(inner_transcript),
    };

    let composer = composer_bar(
        chat,
        ComposerProps {
            key_prefix: "chat",
            compact: !is_desktop,
            touch_friendly: !is_desktop,
            reduced_motion: props.reduced_motion,
            locale: l,
            theme: t,
        },
        lens.clone(),
        emit,
    );

    let has_messages = chat.detail.as_ref().is_some_and(|d| {
        !d.messages.is_empty() || !d.forms.is_empty() || !d.permissions.is_empty()
    });
    let show_intro_chrome = is_desktop || !has_messages;

    let mut panel_body = col()
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(if is_desktop { 10.0 } else { 8.0 })
        .child(header);

    if show_intro_chrome {
        panel_body = panel_body.child(topic_hint).child(help_row);
    }

    if chat.help_guide_open && show_intro_chrome {
        panel_body = panel_body.child(render_help_guide_card(chat, props, lens));
    }

    panel_body = panel_body.child(transcript_box).child(composer);

    cozy_panel_frame(
        "chat-main-pane",
        t,
        if is_desktop { 26.0 } else { 22.0 },
        if is_desktop { 22.0 } else { 12.0 },
        panel_body,
    )
    .grow(1.0)
    .min_w(0.0)
    .h_full()
    .min_h(0.0)
}
