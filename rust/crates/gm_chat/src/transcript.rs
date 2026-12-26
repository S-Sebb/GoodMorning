//! Transcript renderer for Full Secretary Chat and Floating Quick Chat (`gm_chat::transcript`).
//!
//! Renders:
//! - Top `Load older messages` pagination button when `has_more == true`,
//! - User bubbles vs Secretary messages with avatar (`ImageFilter::Linear` for custom photos /
//!   `ImageFilter::Nearest` for pixel art),
//! - Rich `rune-kit::Markdown` styled with `Theme::markdown_style()` (zero HTML injection surface),
//! - Collapsible tool & activity status pills,
//! - Attachment preview cards (filename, byte size, optional image thumbnail),
//! - Dynamic interactive `QuestionForm`, `PermissionRequest`, and Chat Setting Claim cards,
//! - Queued HTTP 202 banner (`Queued (#1 of 2)...`) and active streaming indicator with `Stop`,
//! - Friendly empty-state greeting with secretary desk scene & clickable starter `ActionChip`s.

use gm_core::chat::{
    ChatActionReceipt, ChatAttachment, ChatMessage, ChatMessageKind, ChatMessagePart, ChatRole,
};
use gm_ui::assets::{self, AssetRegistry, PixelIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, ButtonKind, SurfaceCard, TactileButton, ThemedScrollPane,
    attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, ImageFilter, SurfaceFit, TextEdit, col, el, row, spacer, text};
use rune_kit::Markdown;

use crate::cards::{CardProps, permission_request_card, question_form_card, setting_claim_card};
use crate::composer::file_extension_tag;
use crate::state::{ActivityKind, ActivityPill, ChatAction, ChatTurnStatus, ChatViewState};
use crate::{format_bytes, tr, tr_args};

/// Rendering configuration for [`transcript_view`].
#[derive(Clone, Copy)]
pub struct TranscriptProps<'a> {
    pub key_prefix: &'a str,
    pub compact: bool,
    pub max_h: Option<f32>,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
    pub assets: Option<&'a AssetRegistry>,
}

/// Renders the secretary avatar cleanly with `ImageFilter::Linear` for custom photos and
/// `ImageFilter::Nearest` for built-in pixel art.
pub fn secretary_avatar(
    chat: &ChatViewState,
    theme: &Theme,
    locale: Locale,
    assets: Option<&AssetRegistry>,
    size: f32,
) -> El {
    let radius = if theme.is_pixel() { 0.0 } else { 999.0 };
    let border_w = if theme.is_pixel() {
        theme.pixel_unit
    } else {
        1.0
    };
    let border_c = if theme.is_pixel() {
        theme.outline
    } else {
        theme.line
    };

    let content = if let Some(custom) = &chat.custom_avatar_image {
        let filter = if chat.custom_avatar_is_photo {
            ImageFilter::Linear
        } else {
            ImageFilter::Nearest
        };
        el().w_full()
            .h_full()
            .pixels_fit(custom.pixels(), SurfaceFit::Fill)
            .image_filter(filter)
    } else if let Some(reg) = assets {
        if let Some(apng) = reg.desk_apng(theme.is_night) {
            assets::animated_apng_el(apng, &reg.desk_anim, SurfaceFit::Fill)
        } else {
            assets::pixel_image_el(
                reg.pixel_icon(PixelIcon::PersonWoman).pixels(),
                SurfaceFit::Fit,
            )
        }
    } else {
        let initial = chat
            .secretary_display_name(locale)
            .chars()
            .next()
            .unwrap_or('S')
            .to_string();
        el().w_full().h_full().center().child(
            text(initial)
                .font(theme.font_heading(locale, (size * 0.45).clamp(11.0, 18.0)))
                .color(theme.accent_badge_ink),
        )
    };

    el().a11y_hidden()
        .size(size, size)
        .fill(theme.accent_wash)
        .border(border_w, border_c)
        .radius(radius)
        .clip_rounded(radius)
        .child(content)
}

/// Renders the scrollable chat transcript pane including pagination, messages, activity pills,
/// dynamic cards, queued/streaming status banners, and empty-state greeting with starter chips.
pub fn transcript_view<S, L, E>(
    chat: &ChatViewState,
    props: TranscriptProps<'_>,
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
    let prefix = props.key_prefix;
    let pad = if props.compact { 10.0 } else { 16.0 };

    let mut feed = col()
        .key(format!("{prefix}-transcript-feed"))
        .w_full()
        .min_w(0.0)
        .pl(pad)
        .pr(pad + 8.0)
        .py(pad)
        .gap(if props.compact { 10.0 } else { 14.0 });

    // 1. Top "Load older messages" button when `has_more == true`
    if chat.has_more {
        let load_key = format!("{prefix}-load-older");
        let load_label = if chat.loading_older {
            l.pick("Loading older messages…", "正在加载更早的消息…")
        } else {
            l.pick("Load older messages", "加载更早的消息")
        };
        let lens_old = lens.clone();
        let emit_old = emit.clone();
        feed = feed.child(
            row()
                .key(format!("{prefix}-older-row"))
                .w_full()
                .items_center()
                .child(spacer())
                .child(
                    TactileButton::new(&load_key, load_label, t, l)
                        .kind(ButtonKind::Compact)
                        .enabled(!chat.loading_older)
                        .reduced_motion(props.reduced_motion)
                        .build(move |s: &mut S| {
                            let st = lens_old(s);
                            st.loading_older = true;
                            let chat_id = st.active_chat_id.clone().unwrap_or_default();
                            let before = st.earliest_message_id();
                            emit_old(s, ChatAction::LoadOlderMessages { chat_id, before });
                        }),
                )
                .child(spacer()),
        );
    }

    let messages = chat
        .detail
        .as_ref()
        .map(|d| d.messages.as_slice())
        .unwrap_or(&[]);
    let forms = chat
        .detail
        .as_ref()
        .map(|d| d.forms.as_slice())
        .unwrap_or(&[]);
    let permissions = chat
        .detail
        .as_ref()
        .map(|d| d.permissions.as_slice())
        .unwrap_or(&[]);

    let is_empty = messages.is_empty()
        && forms.is_empty()
        && permissions.is_empty()
        && chat.activities.is_empty()
        && !chat.turn_status.is_busy();

    // 2. Empty-state greeting with secretary desk scene & clickable starter ActionChips
    if is_empty {
        feed = feed.child(empty_greeting(chat, props, lens.clone()));
    } else {
        let active_chat_id = chat.active_chat_id.as_deref().unwrap_or("");
        let card_props = CardProps {
            key_prefix: prefix,
            compact: props.compact,
            reduced_motion: props.reduced_motion,
            locale: l,
            theme: t,
        };

        // 3. Messages
        for msg in messages {
            feed = feed.child(render_message_row(
                chat,
                active_chat_id,
                msg,
                props,
                card_props,
                lens.clone(),
                emit.clone(),
            ));
        }

        // 4. Collapsible / compact tool & activity status pills
        if !chat.activities.is_empty() {
            feed = feed.child(render_activity_pills(
                chat,
                &chat.activities,
                props,
                lens.clone(),
            ));
        }

        // 5. Interactive QuestionForm cards
        for form in forms {
            feed = feed.child(question_form_card(
                chat,
                active_chat_id,
                form,
                card_props,
                lens.clone(),
                emit.clone(),
            ));
        }

        // 6. Interactive PermissionRequest cards
        for perm in permissions {
            feed = feed.child(permission_request_card(
                active_chat_id,
                perm,
                card_props,
                emit.clone(),
            ));
        }
    }

    // 7. Queued HTTP 202 banner / Streaming indicator / Waiting / Error banner
    if let Some(status_el) = render_turn_status(chat, props, lens, emit) {
        feed = feed.child(status_el);
    }

    let scroll_key = format!("{prefix}-transcript-scroll");
    let mut pane = ThemedScrollPane::new(&scroll_key, t).stick_bottom(true);
    if let Some(mh) = props.max_h {
        pane = pane.max_h(mh);
    }
    pane.build(feed)
}

fn empty_greeting<S, L>(chat: &ChatViewState, props: TranscriptProps<'_>, lens: L) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let prefix = props.key_prefix;
    let scene_sz = if props.compact { 84.0 } else { 124.0 };
    let radius = if t.is_pixel() { 0.0 } else { 18.0 };

    let desk_art = if let Some(custom) = &chat.custom_avatar_image {
        let filter = if chat.custom_avatar_is_photo {
            ImageFilter::Linear
        } else {
            ImageFilter::Nearest
        };
        el().size(scene_sz, scene_sz)
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(radius)
            .clip_rounded(radius)
            .child(
                el().w_full()
                    .h_full()
                    .pixels_fit(custom.pixels(), SurfaceFit::Fill)
                    .image_filter(filter),
            )
    } else if let Some(reg) = props.assets
        && let Some(apng) = reg.desk_apng(t.is_night)
    {
        el().size(scene_sz, scene_sz)
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(radius)
            .clip_rounded(radius)
            .child(assets::animated_apng_el(
                apng,
                &reg.desk_anim,
                SurfaceFit::Fill,
            ))
    } else {
        secretary_avatar(chat, t, l, props.assets, scene_sz * 0.68)
    };

    let starters = chat.effective_starters(l);
    let mut chips = row()
        .key(format!("{prefix}-starters"))
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .gap(8.0);
    for (idx, prompt) in starters.iter().enumerate() {
        let chip_key = format!("{prefix}-starter-{idx}");
        let prompt_owned = prompt.clone();
        let lens_chip = lens.clone();
        chips = chips.child(
            ActionChip::new(&chip_key, prompt, t, l)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    let st = lens_chip(s);
                    st.composer = TextEdit::new(prompt_owned.clone());
                    st.error_banner = None;
                }),
        );
    }

    let welcome = tr(l, "A little space to plan.");
    let subtitle = tr(
        l,
        "Save a to-do, jot down an idea, plan your week or change a preference, all in one place.",
    );

    col()
        .key(format!("{prefix}-empty"))
        .w_full()
        .min_w(0.0)
        .items_center()
        .py(if props.compact { 12.0 } else { 24.0 })
        .gap(if props.compact { 10.0 } else { 14.0 })
        .child(desk_art)
        .child(
            text(welcome)
                .font(t.font_heading(l, if props.compact { 17.0 } else { 20.0 }))
                .color(t.ink)
                .wrap(),
        )
        .child(
            el().max_w(420.0)
                .child(text(subtitle).font(t.font_body()).color(t.muted).wrap()),
        )
        .child(el().w_full().max_w(520.0).pt(4.0).child(chips))
}

#[allow(clippy::too_many_arguments)]
fn render_message_row<S, L, E>(
    chat: &ChatViewState,
    chat_id: &str,
    msg: &ChatMessage,
    props: TranscriptProps<'_>,
    card_props: CardProps<'_>,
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
    let prefix = props.key_prefix;
    let is_user = msg.role == ChatRole::User;
    let parts = msg.parts();

    // Check if this message is a standalone setting claim card.
    if let [ChatMessagePart::ActionChip { receipt, title }] = parts.as_slice()
        && receipt.target == "setting"
    {
        return row()
            .key(format!("{prefix}-msg-{}", msg.id))
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(secretary_avatar(
                chat,
                t,
                l,
                props.assets,
                if props.compact { 28.0 } else { 34.0 },
            ))
            .child(
                el().grow(1.0)
                    .min_w(0.0)
                    .max_w(460.0)
                    .child(setting_claim_card(
                        chat, chat_id, receipt, title, card_props, lens, emit,
                    )),
            );
    }

    let mut content = col().key("msg-content").w_full().min_w(0.0).gap(8.0);

    // Optional semantic label pill for outreach / question / answer messages
    if let Some(kind) = msg.kind.as_ref()
        && let Some((badge_key, tone)) = special_kind_badge(kind)
    {
        content = content.child(
            row()
                .items_center()
                .gap(6.0)
                .child(Badge::new(&tr(l, badge_key), t, l).tone(tone).build()),
        );
    }

    for (p_idx, part) in parts.iter().enumerate() {
        match part {
            ChatMessagePart::MarkdownText(src) => {
                if is_user {
                    content = content.child(text(*src).font(t.font_body()).color(t.ink).wrap());
                } else {
                    let emit_link = emit.clone();
                    let md_key = format!("{prefix}-md-{}-{p_idx}", msg.id);
                    content = content.child(
                        Markdown::new(*src)
                            .key(md_key)
                            .wrap_anywhere(true)
                            .wrap_code(true)
                            .on_link::<S>(move |s, url| {
                                emit_link(s, ChatAction::OpenExternalUrl(url.to_owned()));
                            })
                            .render(&t.markdown_style()),
                    );
                }
            }
            ChatMessagePart::ActionChip { receipt, title } => {
                content = content.child(render_action_receipt(receipt, title, t, l));
            }
            ChatMessagePart::Notice {
                kind,
                text: body,
                reason,
            } => {
                content = content.child(render_notice_part(kind, body, *reason, t, l));
            }
            ChatMessagePart::Attachment(att) => {
                content = content.child(render_attachment_card(chat, att, t, l));
            }
        }
    }

    let bubble_pad = if props.compact { 10.0 } else { 13.0 };
    let (bg, border_c) = if is_user {
        (t.your_bubble, t.your_line)
    } else {
        (t.surface, t.line)
    };

    let bubble = match t.style {
        StyleKind::Soft => el()
            .key("msg-bubble")
            .w_full()
            .min_w(0.0)
            .padding(bubble_pad)
            .fill(bg)
            .border(1.0, border_c)
            .radius(if props.compact { 14.0 } else { t.card_radius })
            .child(content),
        StyleKind::Pixel => attach_notched_frame(
            el().key("msg-bubble")
                .w_full()
                .min_w(0.0)
                .padding(bubble_pad + t.pixel_unit),
            bg,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(content),
    };

    if is_user {
        row()
            .key(format!("{prefix}-msg-{}", msg.id))
            .w_full()
            .min_w(0.0)
            .child(spacer())
            .child(
                el().max_w(if props.compact { 290.0 } else { 540.0 })
                    .min_w(0.0)
                    .shrink()
                    .child(bubble),
            )
    } else {
        let avatar_sz = if props.compact { 28.0 } else { 34.0 };
        row()
            .key(format!("{prefix}-msg-{}", msg.id))
            .w_full()
            .min_w(0.0)
            .gap(if props.compact { 8.0 } else { 10.0 })
            .child(secretary_avatar(chat, t, l, props.assets, avatar_sz))
            .child(
                el().grow(1.0)
                    .min_w(0.0)
                    .max_w(if props.compact { 330.0 } else { 640.0 })
                    .child(bubble),
            )
    }
}

fn special_kind_badge(kind: &ChatMessageKind) -> Option<(&'static str, BadgeTone)> {
    match kind {
        ChatMessageKind::Outreach => Some(("Your secretary reached out", BadgeTone::Accent)),
        ChatMessageKind::Question => Some(("Question for you", BadgeTone::Warning)),
        ChatMessageKind::Answer => Some(("Your answer", BadgeTone::Success)),
        _ => None,
    }
}

fn render_action_receipt(receipt: &ChatActionReceipt, title: &str, t: &Theme, l: Locale) -> El {
    let tone = match receipt.operation.as_str() {
        "added" | "completed" | "approved" => BadgeTone::Success,
        "cancelled" | "declined" => BadgeTone::Danger,
        _ => BadgeTone::Accent,
    };

    let op_label = if receipt.target == "memory" {
        tr(l, "Jotted down a little note about you")
    } else {
        let target_key = match receipt.target.as_str() {
            "task" => "Task",
            "event" => "Event",
            "draft" => "Event draft",
            "idea" => "Idea",
            "custom" => "Custom schedule",
            _ => "Record",
        };
        let op_key = match receipt.operation.as_str() {
            "added" => "{target} added",
            "updated" => "{target} updated",
            "cancelled" => "{target} cancelled",
            "completed" => "{target} completed",
            "approved" => "{target} approved",
            "declined" => "{target} declined",
            _ => "{target} updated",
        };
        let target_t = tr(l, target_key);
        tr_args(l, op_key, &[("target", &target_t)])
    };

    let mut box_el = col().w_full().min_w(0.0).gap(4.0).child(
        row()
            .items_center()
            .gap(6.0)
            .child(Badge::new(&op_label, t, l).tone(tone).build()),
    );
    if !title.trim().is_empty() {
        box_el = box_el.child(text(title).font(t.font_body_strong()).color(t.ink).wrap());
    }
    box_el
}

fn render_notice_part(
    kind: &ChatMessageKind,
    body: &str,
    reason: Option<&str>,
    t: &Theme,
    l: Locale,
) -> El {
    let (heading_key, tone) = match kind {
        ChatMessageKind::Expired => ("Question expired", BadgeTone::Neutral),
        ChatMessageKind::Skipped => ("Question skipped", BadgeTone::Neutral),
        ChatMessageKind::Undelivered => ("Not sent", BadgeTone::Danger),
        ChatMessageKind::Note => ("Note", BadgeTone::Accent),
        _ => ("Note", BadgeTone::Neutral),
    };
    let footnote_key = if reason == Some("expired") {
        Some(
            "This message waited in line for more than a day, so it wasn’t sent and nothing in it was saved or done.",
        )
    } else {
        match kind {
            ChatMessageKind::Expired => Some(
                "This question closed before it could be saved. Send a message to continue where you left off.",
            ),
            ChatMessageKind::Undelivered => Some(
                "This message didn’t reach your secretary, so nothing in it was saved or done.",
            ),
            _ => None,
        }
    };

    let mut stack = col().w_full().min_w(0.0).gap(4.0).child(
        row()
            .items_center()
            .gap(6.0)
            .child(Badge::new(&tr(l, heading_key), t, l).tone(tone).build()),
    );
    if !body.trim().is_empty() {
        stack = stack.child(text(body).font(t.font_body()).color(t.ink).wrap());
    }
    if let Some(foot) = footnote_key {
        stack = stack.child(
            text(tr(l, foot))
                .font(t.font_caption())
                .color(t.muted)
                .wrap(),
        );
    }
    stack
}

fn render_attachment_card(chat: &ChatViewState, att: &ChatAttachment, t: &Theme, l: Locale) -> El {
    if att.removed {
        let removed_msg = tr_args(
            l,
            "{name} · deleted (files are kept 30 days)",
            &[("name", att.name.as_str())],
        );
        return el()
            .w_full()
            .min_w(0.0)
            .px(10.0)
            .py(6.0)
            .fill(t.wash)
            .border(1.0, t.line)
            .radius(if t.is_pixel() { 0.0 } else { 10.0 })
            .child(
                text(removed_msg)
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            );
    }

    let size_label = format_bytes(att.size);
    let ext_tag = file_extension_tag(&att.name, att.mime.as_deref());

    let mut card_row = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .px(10.0)
        .py(8.0);

    if let Some(thumb) = chat.attachment_thumbnail(att) {
        card_row = card_row.child(
            el().size(48.0, 40.0)
                .fill(t.field)
                .border(1.0, t.line)
                .radius(if t.is_pixel() { 0.0 } else { 8.0 })
                .clip_rounded(if t.is_pixel() { 0.0 } else { 8.0 })
                .child(assets::smooth_image_el(thumb.pixels(), SurfaceFit::Fill)),
        );
    } else {
        card_row = card_row.child(Badge::new(&ext_tag, t, l).tone(BadgeTone::Accent).build());
    }

    card_row = card_row.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(
                text(att.name.as_str())
                    .font(t.font_body_strong())
                    .color(t.ink)
                    .wrap(),
            )
            .child(text(size_label).font(t.font_caption()).color(t.muted)),
    );

    match t.style {
        StyleKind::Soft => el()
            .w_full()
            .min_w(0.0)
            .fill(t.field)
            .border(1.0, t.line)
            .radius(10.0)
            .child(card_row),
        StyleKind::Pixel => attach_notched_frame(
            el().w_full().min_w(0.0).padding(t.pixel_unit),
            t.field,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(card_row),
    }
}

fn render_activity_pills<S, L>(
    chat: &ChatViewState,
    activities: &[ActivityPill],
    props: TranscriptProps<'_>,
    lens: L,
) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let prefix = props.key_prefix;

    let mut list = col()
        .key(format!("{prefix}-activities"))
        .w_full()
        .min_w(0.0)
        .gap(6.0);

    let mut pill_strip = row().w_full().min_w(0.0).flex_wrap().gap(6.0);
    let mut expanded_details = Vec::new();

    for act in activities {
        let expanded = chat.expanded_activities.contains(&act.id);
        let has_detail = act.detail.as_deref().is_some_and(|d| !d.trim().is_empty());
        let dot_color = if act.active {
            t.accent
        } else {
            match act.kind {
                ActivityKind::Thinking => t.muted,
                ActivityKind::Searching => t.rain,
                ActivityKind::Calendar | ActivityKind::Tasks => t.success,
                ActivityKind::Settings => t.warm,
                ActivityKind::Tool => t.accent,
            }
        };

        let pill_key = format!("{prefix}-activity-{}", act.id);
        let act_id_p = act.id.clone();
        let act_id_a = act.id.clone();
        let lens_p = lens.clone();
        let lens_a = lens.clone();

        let inner = row()
            .key("act-pill-inner")
            .items_center()
            .gap(6.0)
            .px(10.0)
            .py(5.0)
            .child(
                el().a11y_hidden()
                    .size(7.0, 7.0)
                    .fill(dot_color)
                    .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
            )
            .child(text(act.label.as_str()).font(t.font_badge(l)).color(t.ink))
            .child(if has_detail {
                text(if expanded { "-" } else { "+" })
                    .font(t.font_badge(l))
                    .color(t.muted)
            } else {
                el()
            });

        let base = el()
            .key(pill_key)
            .role("button")
            .label(act.label.clone())
            .expanded(expanded)
            .focusable(has_detail)
            .hit()
            .cursor(if has_detail {
                Cursor::Pointer
            } else {
                Cursor::Default
            })
            .hover_brightness(if has_detail { 1.05 } else { 1.0 })
            .focus_ring(2.0, 1.0, t.focus_ring);

        let pill = match t.style {
            StyleKind::Soft => base
                .fill(t.wash)
                .border(1.0, if expanded { t.accent } else { t.line })
                .radius(t.pill_radius),
            StyleKind::Pixel => attach_notched_frame(
                base.padding(t.pixel_unit),
                t.wash,
                t.bevel_high,
                t.bevel_low,
                if expanded { t.accent } else { t.outline },
                t.drop_shadow,
                t.pixel_unit,
                false,
            ),
        };

        let pill = if has_detail {
            pill.on_press(move |s: &mut S| {
                let set = &mut lens_p(s).expanded_activities;
                if !set.remove(&act_id_p) {
                    set.insert(act_id_p.clone());
                }
            })
            .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
                if action == A11yAction::Click {
                    let set = &mut lens_a(s).expanded_activities;
                    if !set.remove(&act_id_a) {
                        set.insert(act_id_a.clone());
                    }
                    true
                } else {
                    false
                }
            })
        } else {
            pill
        };

        pill_strip = pill_strip.child(pill.child(inner));

        if expanded && let Some(detail) = act.detail.as_deref() {
            expanded_details.push((act.id.clone(), act.label.clone(), detail.to_owned()));
        }
    }

    list = list.child(pill_strip);

    for (id, label, detail) in expanded_details {
        let mut detail_box = el()
            .key(format!("{prefix}-activity-detail-{id}"))
            .w_full()
            .min_w(0.0)
            .px(12.0)
            .py(8.0)
            .fill(t.field)
            .border(1.0, t.line)
            .radius(if t.is_pixel() { 0.0 } else { 10.0 })
            .transition(motion::inline_reveal(props.reduced_motion))
            .child(
                col()
                    .w_full()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(label).font(t.font_eyebrow(l)).color(t.muted))
                    .child(text(detail).font(t.font_caption()).color(t.ink).wrap()),
            );
        if props.reduced_motion {
            detail_box = detail_box.mount_whole().instant_changes();
        }
        list = list.child(detail_box);
    }

    list
}

fn render_turn_status<S, L, E>(
    chat: &ChatViewState,
    props: TranscriptProps<'_>,
    lens: L,
    emit: E,
) -> Option<El>
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
    E: Fn(&mut S, ChatAction) + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let prefix = props.key_prefix;

    match &chat.turn_status {
        ChatTurnStatus::Idle => None,
        ChatTurnStatus::Queued { position, depth } => {
            let banner_text = match l {
                Locale::En => format!("Queued (#{position} of {depth})..."),
                Locale::Zh => format!("排队中（第 {position} 位，共 {depth} 项）…"),
            };
            let note = match l {
                Locale::En => {
                    "Your message is safely queued and will start as soon as the current task finishes."
                }
                Locale::Zh => "你的消息已安全进入队列，当前任务完成后会自动开始处理。",
            };
            Some(
                SurfaceCard::new(t)
                    .key(&format!("{prefix}-queued-banner"))
                    .padding(12.0)
                    .gap(6.0)
                    .shadow(false)
                    .accent_bar(t.warning)
                    .build_with(
                        col()
                            .w_full()
                            .min_w(0.0)
                            .gap(4.0)
                            .child(
                                row()
                                    .w_full()
                                    .min_w(0.0)
                                    .flex_wrap()
                                    .items_center()
                                    .gap(8.0)
                                    .child(
                                        Badge::new(l.pick("Queued", "排队中"), t, l)
                                            .tone(BadgeTone::Warning)
                                            .build(),
                                    )
                                    .child(
                                        text(banner_text)
                                            .font(t.font_body_strong())
                                            .color(t.ink)
                                            .wrap(),
                                    ),
                            )
                            .child(text(note).font(t.font_caption()).color(t.muted).wrap()),
                    )
                    .w_full(),
            )
        }
        ChatTurnStatus::Running { label } => {
            let status_text = label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| tr(l, "Your secretary is working"));
            let stop_key = format!("{prefix}-inline-stop");
            let stop_label = l.pick("Stop", "停止");
            let stop_btn = TactileButton::new(&stop_key, stop_label, t, l)
                .kind(ButtonKind::Compact)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    let chat_id = lens(s).active_chat_id.clone().unwrap_or_default();
                    emit(s, ChatAction::AbortTurn { chat_id });
                });

            let dots = row()
                .a11y_hidden()
                .items_center()
                .gap(4.0)
                .child(el().size(6.0, 6.0).fill(t.accent).radius(if t.is_pixel() {
                    0.0
                } else {
                    999.0
                }))
                .child(
                    el().size(6.0, 6.0)
                        .fill(t.accent.alpha(0.65))
                        .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
                )
                .child(
                    el().size(6.0, 6.0)
                        .fill(t.accent.alpha(0.35))
                        .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
                );

            Some(
                SurfaceCard::new(t)
                    .key(&format!("{prefix}-streaming-indicator"))
                    .padding(11.0)
                    .gap(8.0)
                    .shadow(false)
                    .accent_bar(t.accent)
                    .build_with(
                        row()
                            .w_full()
                            .min_w(0.0)
                            .items_center()
                            .gap(10.0)
                            .child(dots)
                            .child(
                                text(status_text)
                                    .font(t.font_body_strong())
                                    .color(t.ink)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .wrap(),
                            )
                            .child(stop_btn),
                    )
                    .w_full(),
            )
        }
        ChatTurnStatus::Waiting { label } => {
            let status_text = label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| tr(l, "Your secretary needs your answer"));
            Some(
                row()
                    .key(format!("{prefix}-waiting-status"))
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(8.0)
                    .px(4.0)
                    .child(
                        Badge::new(l.pick("Waiting", "等待回复"), t, l)
                            .tone(BadgeTone::Warning)
                            .build(),
                    )
                    .child(
                        text(status_text)
                            .font(t.font_caption())
                            .color(t.muted)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            )
        }
        ChatTurnStatus::Error(err) => Some(
            SurfaceCard::new(t)
                .key(&format!("{prefix}-turn-error"))
                .padding(12.0)
                .gap(6.0)
                .shadow(false)
                .accent_bar(t.danger)
                .build_with(
                    row()
                        .role("alert")
                        .w_full()
                        .min_w(0.0)
                        .items_center()
                        .gap(8.0)
                        .child(
                            Badge::new(l.pick("Error", "错误"), t, l)
                                .tone(BadgeTone::Danger)
                                .build(),
                        )
                        .child(
                            text(err.as_str())
                                .font(t.font_body())
                                .color(t.danger)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                )
                .w_full(),
        ),
    }
}
