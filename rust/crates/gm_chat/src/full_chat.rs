//! Responsive Full Secretary Chat (`/chat`) view (`gm_chat::full_chat`).
//!
//! - On desktop (`viewport.0 >= 840pt`): two-pane layout with a collapsible conversation sidebar
//!   (New Chat button, unread/active indicators, timestamps) and main transcript + composer pane.
//! - On mobile (`viewport.0 < 840pt`, tested at `390x844`): full-width transcript pane with zero
//!   horizontal overflow and a slide-over modal [`DrawerSheet`] conversation list.

use gm_core::chat::{ChatMode, ChatSummary};
use gm_ui::assets::AssetRegistry;
use gm_ui::theme::{Locale, SceneKind, StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, DrawerSheet, SurfaceCard, TactileButton, ThemedScrollPane,
    attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, ImageFilter, SurfaceFit, col, el, row, text};

use crate::composer::{ComposerProps, composer_bar};
use crate::state::{ChatAction, ChatViewState};
use crate::transcript::{TranscriptProps, secretary_avatar, transcript_view};
use crate::{format_epoch_short, tr};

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
            .padding(16.0)
            .gap(16.0)
            .child(sidebar)
            .child(main_pane)
    } else {
        col()
            .key("chat-mobile-layout")
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .padding(8.0)
            .child(main_pane)
    };

    let mut root = el()
        .key("chat-root")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(t.canvas);

    if let Some(bg) = render_scene_backdrop(t, props.assets) {
        root = root.child(bg);
    }

    root = root.child(layout);

    if !is_desktop && chat.mobile_sidebar_open {
        let drawer_title = tr(l, "Conversations");
        let drawer_max_w = (props.viewport.0 - 24.0).clamp(240.0, 360.0);
        let list_max_h = (props.viewport.1 * 0.55).clamp(200.0, 460.0);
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
            .child(secretary_avatar(chat, t, l, props.assets, 36.0))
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
                        lens_new(s).reset_to_new_chat();
                        emit_new(s, ChatAction::StartNewChat);
                    }),
            );
        return SurfaceCard::new(t)
            .key("chat-sidebar")
            .padding(10.0)
            .gap(10.0)
            .build()
            .w(68.0)
            .h_full()
            .min_h(0.0)
            .child(
                col()
                    .key("card-body")
                    .w_full()
                    .grow(1.0)
                    .min_w(0.0)
                    .min_h(0.0)
                    .child(rail),
            );
    }

    let sec_name = chat.secretary_display_name(l);
    let lens_col = lens.clone();
    let identity_header = row()
        .key("chat-sidebar-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .child(secretary_avatar(chat, t, l, props.assets, 42.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(sec_name)
                        .font(t.font_heading(l, 16.0))
                        .color(t.ink)
                        .wrap(),
                )
                .child(
                    text(l.pick("Secretary", "私人秘书"))
                        .font(t.font_caption())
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

    SurfaceCard::new(t)
        .key("chat-sidebar")
        .padding(14.0)
        .gap(10.0)
        .build()
        .w(292.0)
        .h_full()
        .min_h(0.0)
        .child(
            col()
                .key("card-body")
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .child(sidebar_col),
        )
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
            st.reset_to_new_chat();
            if close_mobile_on_select {
                st.mobile_sidebar_open = false;
            }
            emit_new(s, ChatAction::StartNewChat);
        });

    let mut list_items = col()
        .key("chat-history-list")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .pr(14.0);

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
        for summary in &chat.list.chats {
            let is_active = chat.active_chat_id.as_deref() == Some(summary.id.as_str());
            list_items = list_items.child(render_chat_summary_row(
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
    let time_str = format_epoch_short(summary.active, l);

    let mut meta_row = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(6.0);
    if !time_str.is_empty() {
        meta_row = meta_row.child(text(time_str).font(t.font_caption()).color(t.muted));
    }
    if is_active {
        meta_row = meta_row.child(
            Badge::new(l.pick("Current", "当前"), t, l)
                .tone(BadgeTone::Accent)
                .build(),
        );
    }
    if summary.unread {
        meta_row = meta_row.child(
            Badge::new(l.pick("New", "未读"), t, l)
                .tone(BadgeTone::Warning)
                .build(),
        );
    }

    let mut title_row = row().w_full().min_w(0.0).items_center().gap(6.0);
    if summary.unread {
        title_row = title_row.child(
            el().a11y_hidden()
                .size(7.0, 7.0)
                .fill(t.warm)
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

    let inner = col()
        .key("chat-item-inner")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .px(11.0)
        .py(9.0)
        .child(title_row)
        .child(meta_row);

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
            .border(1.0, if is_active { t.accent } else { t.line })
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
            st.active_chat_id = Some(id_press.clone());
            if close_mobile {
                st.mobile_sidebar_open = false;
            }
            emit_p(s, ChatAction::SelectChat(id_press.clone()));
        })
        .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                let st = lens(s);
                st.active_chat_id = Some(id_a11y.clone());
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

    let mut header = row()
        .key("chat-main-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(if is_desktop { 10.0 } else { 8.0 });

    if !is_desktop {
        let lens_open = lens.clone();
        header = header.child(
            TactileButton::new("chat-mobile-sidebar-btn", l.pick("Chats", "对话"), t, l)
                .a11y_label(l.pick("Open conversations list", "打开对话列表"))
                .kind(ButtonKind::Compact)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    lens_open(s).mobile_sidebar_open = true;
                }),
        );
        header = header.child(secretary_avatar(chat, t, l, props.assets, 30.0));
    }

    let mut title_col = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(topic)
            .font(t.font_heading(l, if is_desktop { 18.0 } else { 15.5 }))
            .color(t.ink)
            .wrap(),
    );
    if is_desktop {
        title_col = title_col.child(
            text(chat.secretary_display_name(l))
                .font(t.font_caption())
                .color(t.muted),
        );
    }
    header = header.child(title_col);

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
        header = header.child(
            TactileButton::new("chat-new-btn", l.pick("+ New", "+ 新建"), t, l)
                .kind(ButtonKind::Compact)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    lens_new(s).reset_to_new_chat();
                    emit_new(s, ChatAction::StartNewChat);
                }),
        );
    }

    let transcript_box = col()
        .key("chat-transcript-well")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .fill(t.canvas_alt)
        .border(
            if t.is_pixel() { t.pixel_unit } else { 1.0 },
            if t.is_pixel() { t.outline } else { t.line },
        )
        .radius(if t.is_pixel() { 0.0 } else { 14.0 })
        .child(transcript_view(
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
        ));

    let composer = composer_bar(
        chat,
        ComposerProps {
            key_prefix: "chat",
            compact: !is_desktop,
            reduced_motion: props.reduced_motion,
            locale: l,
            theme: t,
        },
        lens,
        emit,
    );

    let panel_body = col()
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .gap(if is_desktop { 12.0 } else { 8.0 })
        .child(header)
        .child(el().w_full().h(1.0).fill(t.line).a11y_hidden())
        .child(transcript_box)
        .child(composer);

    SurfaceCard::new(t)
        .key("chat-main-pane")
        .padding(if is_desktop { 18.0 } else { 10.0 })
        .gap(10.0)
        .build()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(
            col()
                .key("card-body")
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .child(panel_body),
        )
}

pub(crate) fn render_scene_backdrop(t: &Theme, assets: Option<&AssetRegistry>) -> Option<El> {
    let reg = assets?;
    let bg = match t.scene {
        SceneKind::PicnicDay => el()
            .a11y_hidden()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .pixels_tile(reg.scene_picnic_day.pixels(), [64.0, 64.0])
            .image_filter(ImageFilter::Nearest),
        SceneKind::PicnicNight => el()
            .a11y_hidden()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .pixels_tile(reg.scene_picnic_night.pixels(), [64.0, 64.0])
            .image_filter(ImageFilter::Nearest),
        SceneKind::Starry => el()
            .a11y_hidden()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .opacity(0.60)
            .pixels_fit(reg.scene_starry.pixels(), SurfaceFit::Fill),
        SceneKind::MorningSky => el()
            .a11y_hidden()
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .w_full()
            .h(320.0)
            .opacity(0.42)
            .mask_fade_y(0.0, 140.0)
            .pixels_fit(reg.morning_clouds.pixels(), SurfaceFit::Fill)
            .image_filter(ImageFilter::Linear),
        SceneKind::GrassBlockDay => el()
            .a11y_hidden()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .opacity(0.45)
            .pixels_fit(reg.scene_grass_block_day.pixels(), SurfaceFit::Fill)
            .image_filter(ImageFilter::Nearest),
        SceneKind::GrassBlockNight => el()
            .a11y_hidden()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .opacity(0.55)
            .pixels_fit(reg.scene_grass_block_night.pixels(), SurfaceFit::Fill)
            .image_filter(ImageFilter::Nearest),
        _ => return None,
    };
    Some(bg)
}
