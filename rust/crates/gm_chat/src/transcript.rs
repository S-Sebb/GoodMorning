//! Transcript renderer for Full Secretary Chat and Floating Quick Chat (`gm_chat::transcript`).
//!
//! Renders:
//! - Top `Load older messages` pagination button stepping `limit` up to `MAX_CHAT_LIMIT`,
//! - User bubbles vs Secretary messages with avatar (`ImageFilter::Linear` for custom photos /
//!   `ImageFilter::Nearest` for pixel art, respecting `list.avatar` `f1`/`f2`/`m1`/`m2`),
//! - Rich `rune-kit::Markdown` styled with `Theme::markdown_style()` and strict safe URL policy
//!   (`http:`, `https:`, `mailto:` without embedded credentials),
//! - Collapsible tool & activity status pills,
//! - Attachment preview cards (filename, byte size, optional image thumbnail),
//! - Dynamic interactive `QuestionForm`, `PermissionRequest`, and Chat Setting Claim cards,
//! - Queued HTTP 202 banner, working indicator, calm `Uncertain` status, and empty-state greeting.

use gm_core::chat::{
    ChatActionReceipt, ChatAttachment, ChatMessage, ChatMessageKind, ChatMessagePart, ChatRole,
    ChatRunState,
};
use gm_ui::assets::{self, AssetRegistry, DeskIcon, DeskVariant};
use gm_ui::motion;
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, ButtonKind, SurfaceCard, TactileButton, ThemedScrollPane,
    attach_notched_frame, portrait_avatar,
};
use rune::a11y::Action as A11yAction;
use rune::{
    Color, Cursor, El, ImageFilter, LineCap, ScrollPos, ScrollSource, Shape, SurfaceFit, TextEdit,
    Tx, canvas_with, col, el, row, spacer, text,
};
use rune_kit::{Markdown, MarkdownStyle};

use crate::cards::{
    CardProps, permission_request_card, question_form_card, setting_claim_card, special_card_frame,
    special_icon_tile,
};
use crate::composer::file_extension_tag;
use crate::state::{
    ActivityKind, ActivityPill, ChatAction, ChatTurnStatus, ChatViewState,
    desk_variant_from_avatar_id, secretary_avatar_from_id,
};
use crate::{format_bytes, special_card_bg, special_card_border, special_label_ink, tr, tr_args};

/// Validates a Markdown link URL against GoodMorning's link policy (`assets/web/markdown.js:69`):
/// allows ONLY `http:`, `https:`, and `mailto:` without embedded credentials (`user:pass@`),
/// rejecting `javascript:`, `data:`, control characters, and malformed URLs.
pub fn is_safe_external_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.bytes().any(|b| b <= 0x1F || b == 0x7F)
        || trimmed.contains('\\')
    {
        return false;
    }
    let Some((scheme, rest)) = trimmed.split_once(':') else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("mailto") {
        return !rest.trim().is_empty();
    }
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        let Some(after_slashes) = rest.strip_prefix("//") else {
            return false;
        };
        let authority = after_slashes.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') {
            return false;
        }
        return !authority.chars().any(char::is_whitespace);
    }
    false
}

/// Rendering configuration for [`transcript_view`].
#[derive(Clone, Copy)]
pub struct TranscriptProps<'a> {
    pub key_prefix: &'a str,
    pub compact: bool,
    pub max_h: Option<f32>,
    pub reduced_motion: bool,
    pub overlay_covering: bool,
    pub avatar_ready: bool,
    pub top_clearance: f32,
    pub user_name: Option<&'a str>,
    pub locale: Locale,
    pub theme: &'a Theme,
    pub assets: Option<&'a AssetRegistry>,
}

/// Styling parameters for [`speech_bubble_frame`], rendering a left-pointing secretary speech
/// bubble whose tail aligns cleanly with the center-upper side of the adjacent portrait avatar.
#[derive(Clone, Copy)]
pub(crate) struct SpeechBubbleStyle {
    pub fill: Color,
    pub border: Color,
    pub border_width: f32,
    pub padding: f32,
    pub compact: bool,
    pub fill_width: bool,
}

/// Renders a secretary speech bubble (text message or interactive card) with a crisp left-pointing
/// tail that fuses seamlessly into the left bubble wall:
/// - **Soft style:** Smoothly curved vector speech-bubble tail matching exact `fill` and `border`
///   stroke with zero seam across the left border.
/// - **Pixel style:** Stepped pixel-art RPG dialogue tail aligned to `theme.pixel_unit`, cleanly
///   bridging across `attach_notched_frame`'s left `outline` and `bevel_high`.
pub(crate) fn speech_bubble_frame(key: &str, style: SpeechBubbleStyle, t: &Theme, body: El) -> El {
    let fill = style.fill;
    let border = style.border;
    let bw = style.border_width.max(1.0);

    match t.style {
        StyleKind::Soft => {
            let tail_w: f32 = if style.compact { 7.0 } else { 8.0 };
            let tail_top: f32 = if style.compact { 10.0 } else { 12.0 };
            let corners = if style.compact {
                [10.0, 16.0, 16.0, 12.0]
            } else {
                [12.0, 18.0, 18.0, 14.0]
            };

            let mut body_card = el()
                .key("speech-body")
                .min_w(0.0)
                .padding(style.padding)
                .fill(fill)
                .border(bw, border)
                .corners(corners)
                .child(body);
            if style.fill_width {
                body_card = body_card.w_full();
            }

            let canvas_w = tail_w + bw + 3.5;
            let tail = canvas_with(move |_, _| {
                // `body_card` sits at x = tail_w; its inset border spans [tail_w, tail_w + bw]
                // with centerline at `x_line`. Fill overlaps safely past the inner border edge
                // into the bubble interior so there is zero seam at any DPI scale.
                let x_line = tail_w + bw * 0.5;
                let x_inner = tail_w + bw + 2.0;
                let c1x = tail_w * 0.66;
                let c2x = tail_w * 0.62;
                let tip_top_x = 1.2;
                let tip_apex_x = 0.35;
                let tip_bot_x = 1.3;

                let stroke_d = format!(
                    "M {x_line:.2} 2.0 Q {c1x:.2} 5.2 {tip_top_x:.2} 6.8 Q {tip_apex_x:.2} 7.35 {tip_bot_x:.2} 8.0 Q {c2x:.2} 10.6 {x_line:.2} 13.5"
                );
                let fill_d = format!(
                    "M {x_inner:.2} 2.0 L {x_line:.2} 2.0 Q {c1x:.2} 5.2 {tip_top_x:.2} 6.8 Q {tip_apex_x:.2} 7.35 {tip_bot_x:.2} 8.0 Q {c2x:.2} 10.6 {x_line:.2} 13.5 L {x_inner:.2} 13.5 Z"
                );

                Shape::with_capacity(4)
                    .fill_svg(&fill_d, fill)
                    .stroke_svg(&stroke_d, bw, LineCap::Round, border)
            })
            .key("speech-tail")
            .a11y_hidden()
            .pin(Some(0.0), Some(tail_top), None, None)
            .size(canvas_w, 16.0);

            let mut wrap = el()
                .key(key)
                .min_w(0.0)
                .pl(tail_w)
                .child(body_card)
                .child(tail);
            if style.fill_width {
                wrap = wrap.w_full();
            }
            wrap
        }
        StyleKind::Pixel => {
            let px = t.pixel_unit.max(1.0);
            let steps: f32 = if style.compact { 3.0 } else { 4.0 };
            let tail_w = steps * px;
            let tail_top = 5.0 * px;
            let outline = t.outline;

            let mut body_base = el()
                .key("speech-body")
                .min_w(0.0)
                .padding(style.padding + px);
            if style.fill_width {
                body_base = body_base.w_full();
            }
            let body_card = attach_notched_frame(
                body_base,
                fill,
                t.bevel_high,
                t.bevel_low,
                outline,
                t.drop_shadow,
                px,
                false,
            )
            .child(body);

            let canvas_w = (steps + 3.0) * px;
            let canvas_h = (steps * 2.0 + 1.0) * px;
            let tail = canvas_with(move |_, _| {
                // `body_card` sits at x = steps*px: `px-out-l` is at [steps*px..(steps+1)*px] and
                // `px-hi-l` is at [(steps+1)*px..(steps+2)*px]. Erase both across the mouth rows
                // and step the crisp RPG pixel beak out to the left tip at (0, steps*px).
                let mouth_h = (steps * 2.0 - 1.0) * px;
                let mut s =
                    Shape::with_capacity(14).rect([steps * px, px, 2.5 * px, mouth_h], fill);
                let step_count = steps as i32;
                for i in 1..step_count {
                    let f = i as f32;
                    let col_x = (steps - f) * px;
                    let row_y = (f + 1.0) * px;
                    let col_h = ((step_count - i) * 2 - 1) as f32 * px;
                    s = s.rect([col_x, row_y, px, col_h], fill);
                }
                for i in 0..step_count {
                    let f = i as f32;
                    let col_x = f * px;
                    let top_y = (steps - f) * px;
                    let bot_y = (steps + f) * px;
                    s = s.rect([col_x, top_y, px, px], outline);
                    if i > 0 {
                        s = s.rect([col_x, bot_y, px, px], outline);
                    }
                }
                s
            })
            .key("speech-tail")
            .a11y_hidden()
            .pin(Some(0.0), Some(tail_top), None, None)
            .size(canvas_w, canvas_h);

            let mut wrap = el()
                .key(key)
                .min_w(0.0)
                .pl(tail_w)
                .child(body_card)
                .child(tail);
            if style.fill_width {
                wrap = wrap.w_full();
            }
            wrap
        }
    }
}

/// Renders a tailless continuation secretary bubble used for consecutive messages in a
/// secretary run so the avatar & tail only appear on the first bubble.
fn speech_bubble_grouped_frame(key: &str, style: SpeechBubbleStyle, t: &Theme, body: El) -> El {
    let fill = style.fill;
    let border = style.border;
    let bw = style.border_width.max(1.0);

    match t.style {
        StyleKind::Soft => {
            let corners = if style.compact {
                [12.0, 16.0, 16.0, 12.0]
            } else {
                [14.0, 18.0, 18.0, 14.0]
            };
            let mut body_card = el()
                .key(key)
                .min_w(0.0)
                .padding(style.padding)
                .fill(fill)
                .border(bw, border)
                .corners(corners)
                .child(body);
            if style.fill_width {
                body_card = body_card.w_full();
            }
            body_card
        }
        StyleKind::Pixel => {
            let px = t.pixel_unit.max(1.0);
            let mut body_base = el().key(key).min_w(0.0).padding(style.padding + px);
            if style.fill_width {
                body_base = body_base.w_full();
            }
            attach_notched_frame(
                body_base,
                fill,
                t.bevel_high,
                t.bevel_low,
                t.outline,
                t.drop_shadow,
                px,
                false,
            )
            .child(body)
        }
    }
}

/// Aligns a grouped continuation secretary bubble directly beneath the first bubble's body
/// (without repeating the portrait avatar or left speech-bubble tail).
fn secretary_speech_row_grouped(
    props: TranscriptProps<'_>,
    row_key: String,
    max_w: f32,
    fill_width: bool,
    bubble: El,
) -> El {
    let t = props.theme;
    let avatar_sz = if props.compact { 34.0 } else { 40.0 };
    let tail_w = match t.style {
        StyleKind::Soft => {
            if props.compact {
                7.0
            } else {
                8.0
            }
        }
        StyleKind::Pixel => {
            let steps: f32 = if props.compact { 3.0 } else { 4.0 };
            steps * t.pixel_unit.max(1.0)
        }
    };
    let gap = if t.is_pixel() {
        2.0 * t.pixel_unit.max(1.0)
    } else if props.compact {
        2.0
    } else {
        3.0
    };
    let mut bubble_slot = el().min_w(0.0).max_w(max_w).child(bubble);
    if fill_width {
        bubble_slot = bubble_slot.grow(1.0);
    } else {
        bubble_slot = bubble_slot.shrink();
    }
    row()
        .key(row_key)
        .w_full()
        .min_w(0.0)
        .gap(gap)
        .child(el().a11y_hidden().w(avatar_sz + tail_w))
        .child(bubble_slot)
}

/// Pairs the secretary's smiling portrait avatar on the left with a speech-bubble message or
/// interactive card so the bubble's left-pointing tail emerges directly from the avatar.
fn secretary_speech_row(
    chat: &ChatViewState,
    props: TranscriptProps<'_>,
    row_key: String,
    max_w: f32,
    fill_width: bool,
    bubble: El,
) -> El {
    let t = props.theme;
    let l = props.locale;
    let avatar_sz = if props.compact { 34.0 } else { 40.0 };
    let gap = if t.is_pixel() {
        2.0 * t.pixel_unit.max(1.0)
    } else if props.compact {
        2.0
    } else {
        3.0
    };
    let mut bubble_slot = el().min_w(0.0).max_w(max_w).child(bubble);
    if fill_width {
        bubble_slot = bubble_slot.grow(1.0);
    } else {
        bubble_slot = bubble_slot.shrink();
    }
    row()
        .key(row_key)
        .w_full()
        .min_w(0.0)
        .gap(gap)
        .child(
            el().pt(2.0)
                .child(secretary_avatar(chat, t, l, props.assets, avatar_sz)),
        )
        .child(bubble_slot)
}

/// Renders the secretary's cropped smiling close-up portrait (`desk-secretary-profile.png` /
/// `f2` / `m1` / `m2`) via [`gm_ui::widgets::portrait_avatar`], or the user's custom uploaded
/// photo (`ImageFilter::Linear` / `ImageFilter::Nearest`).
pub fn secretary_avatar(
    chat: &ChatViewState,
    theme: &Theme,
    locale: Locale,
    assets: Option<&AssetRegistry>,
    size: f32,
) -> El {
    if let Some(custom) = &chat.custom_avatar_image {
        let radius = if theme.is_pixel() { 0.0 } else { 999.0 };
        let border_w = if theme.is_pixel() {
            theme.pixel_unit
        } else {
            1.5
        };
        let border_c = if theme.is_pixel() {
            theme.outline
        } else {
            theme.chat.chat_border
        };
        let filter = if chat.custom_avatar_is_photo {
            ImageFilter::Linear
        } else {
            ImageFilter::Nearest
        };
        return el()
            .a11y_hidden()
            .size(size, size)
            .fill(theme.wash)
            .border(border_w, border_c)
            .radius(radius)
            .clip_rounded(radius)
            .child(
                el().w_full()
                    .h_full()
                    .pixels_fit(custom.pixels(), SurfaceFit::Fill)
                    .image_filter(filter),
            );
    }

    if let Some(reg) = assets {
        let avatar = secretary_avatar_from_id(&chat.list.avatar);
        return portrait_avatar(reg, avatar, size, theme).a11y_hidden();
    }

    let radius = if theme.is_pixel() { 0.0 } else { 999.0 };
    let border_w = if theme.is_pixel() {
        theme.pixel_unit
    } else {
        1.5
    };
    let border_c = if theme.is_pixel() {
        theme.outline
    } else {
        theme.chat.chat_border
    };
    let initial = chat
        .secretary_display_name(locale)
        .chars()
        .next()
        .unwrap_or('S')
        .to_string();
    el().a11y_hidden()
        .size(size, size)
        .fill(theme.accent_wash)
        .border(border_w, border_c)
        .radius(radius)
        .clip_rounded(radius)
        .center()
        .child(
            text(initial)
                .font(theme.font_display(locale, (size * 0.46).clamp(12.0, 20.0)))
                .color(theme.accent_badge_ink),
        )
}

/// Builds a GoodMorning chat Markdown style pairing warm editorial serif headings
/// (`Theme::font_display`) in Soft mode / crisp pixel headings in Pixel mode with readable sans
/// body copy.
fn chat_markdown_style(t: &Theme, l: Locale) -> MarkdownStyle {
    let h3 = if t.is_pixel() && l == Locale::Zh {
        rune::tok::TextStyle::new(16.0, 600.0).family(gm_ui::theme::FAMILY_SANS)
    } else {
        t.font_display(l, 16.5)
    };
    t.markdown_style()
        .heading_font(1, t.font_display(l, 21.0))
        .heading_font(2, t.font_display(l, 18.5))
        .heading_font(3, h3)
}

/// Renders the scrollable chat transcript pane including pagination, messages, activity pills,
/// dynamic cards, queued/working/uncertain status banners, and empty-state starter chips.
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
        .px(pad)
        .pt(pad + props.top_clearance)
        .pb(pad)
        .gap(0.0);
    let mut has_prev_item = false;
    let push_spaced = |feed: El, has_prev: &mut bool, gap_pt: f32, child: El| -> El {
        let top = if *has_prev { gap_pt } else { 0.0 };
        *has_prev = true;
        if top > 0.0 {
            feed.child(el().w_full().min_w(0.0).pt(top).child(child))
        } else {
            feed.child(child)
        }
    };

    // 1. Top "Load older messages" button stepping `limit` up to MAX_CHAT_LIMIT
    if chat.has_more
        && let Some(next_limit) = chat.next_history_limit()
        && let Some(detail_chat_id) = chat.detail.as_ref().map(|d| d.chat.clone())
    {
        let load_key = format!("{prefix}-load-older");
        let load_label = if chat.loading_older {
            l.pick("Loading older messages…", "正在加载更早的消息…")
        } else {
            l.pick("Load older messages", "加载更早的消息")
        };
        let lens_old = lens.clone();
        let emit_old = emit.clone();
        feed = push_spaced(
            feed,
            &mut has_prev_item,
            16.0,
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
                            if st.loading_older {
                                return;
                            }
                            st.loading_older = true;
                            st.history_limit = next_limit;
                            emit_old(
                                s,
                                ChatAction::LoadOlderMessages {
                                    chat_id: detail_chat_id.clone(),
                                    limit: next_limit,
                                },
                            );
                        }),
                )
                .child(spacer()),
        );
    }

    let detail = chat.detail.as_ref();
    let messages = detail.map(|d| d.messages.as_slice()).unwrap_or(&[]);
    let forms = detail.map(|d| d.forms.as_slice()).unwrap_or(&[]);
    let permissions = detail.map(|d| d.permissions.as_slice()).unwrap_or(&[]);

    let is_empty = messages.is_empty()
        && forms.is_empty()
        && permissions.is_empty()
        && chat.activities.is_empty()
        && !chat.turn_status.is_busy();

    // 2. Empty-state greeting with secretary desk scene & clickable starter ActionChips
    if is_empty {
        feed = feed.child(empty_greeting(chat, props, lens.clone()));
    } else if let Some(d) = detail {
        // Bind all interactive card emissions strictly to `detail.chat`.
        let detail_chat_id = d.chat.as_str();
        let conversation_finished = d.state == ChatRunState::Idle;
        let card_props = CardProps {
            key_prefix: prefix,
            compact: props.compact,
            reduced_motion: props.reduced_motion,
            locale: l,
            theme: t,
            assets: props.assets,
        };

        // 3. Messages (`6pt` between grouped bubbles from same speaker, `16pt` between speakers)
        let md_style = chat_markdown_style(t, l);
        let mut prev_is_user: Option<bool> = None;
        for msg in messages {
            let is_user = msg.role == ChatRole::User;
            let grouped = !is_user && prev_is_user == Some(false);
            let same_speaker = prev_is_user == Some(is_user);
            let msg_gap = if same_speaker { 6.0 } else { 16.0 };
            feed = push_spaced(
                feed,
                &mut has_prev_item,
                msg_gap,
                render_message_row(
                    chat,
                    detail_chat_id,
                    conversation_finished,
                    msg,
                    grouped,
                    &md_style,
                    props,
                    card_props,
                    lens.clone(),
                    emit.clone(),
                ),
            );
            prev_is_user = Some(is_user);
        }

        // 4. Collapsible / compact tool & activity status pills
        if !chat.activities.is_empty() {
            feed = push_spaced(
                feed,
                &mut has_prev_item,
                16.0,
                render_activity_pills(chat, &chat.activities, props, lens.clone()),
            );
        }

        let card_max_w = if props.compact { 330.0 } else { 640.0 };

        // 5. PermissionRequest cards come first: nothing else can be answered until they are.
        for perm in permissions {
            let card = permission_request_card(
                chat,
                detail_chat_id,
                perm,
                card_props,
                lens.clone(),
                emit.clone(),
            );
            feed = push_spaced(
                feed,
                &mut has_prev_item,
                16.0,
                secretary_speech_row(
                    chat,
                    props,
                    format!("{prefix}-perm-row-{}", perm.id),
                    card_max_w,
                    true,
                    card,
                ),
            );
        }

        // 6. Interactive QuestionForm cards (paired with secretary portrait + speech-bubble tail)
        for form in forms {
            let card = question_form_card(
                chat,
                detail_chat_id,
                form,
                card_props,
                lens.clone(),
                emit.clone(),
            );
            feed = push_spaced(
                feed,
                &mut has_prev_item,
                16.0,
                secretary_speech_row(
                    chat,
                    props,
                    format!("{prefix}-form-row-{}", form.id),
                    card_max_w,
                    true,
                    card,
                ),
            );
        }
    } else if !chat.activities.is_empty() {
        feed = push_spaced(
            feed,
            &mut has_prev_item,
            16.0,
            render_activity_pills(chat, &chat.activities, props, lens.clone()),
        );
    }

    // 7. Queued HTTP 202 banner / Working / Waiting / Uncertain / Unavailable / Error banner
    if let Some(status_el) = render_turn_status(chat, props) {
        feed = push_spaced(feed, &mut has_prev_item, 16.0, status_el);
    }

    let scroll_key = format!("{prefix}-transcript-scroll");
    let mut pane = ThemedScrollPane::new(&scroll_key, t)
        .stick_bottom(true)
        .show_scrollbar(!props.compact)
        .edge_fade(if !t.is_pixel() && !is_empty {
            18.0
        } else {
            0.0
        })
        .reduced_motion(props.reduced_motion);
    if let Some(mh) = props.max_h {
        pane = pane.max_h(mh);
    }

    let mut wrap = col()
        .key(format!("{prefix}-transcript-wrap"))
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .clip_rounded(0.0);
    if let Some(mh) = props.max_h {
        wrap = wrap.max_h(mh).shrink();
    } else {
        wrap = wrap.grow(1.0).shrink();
    }
    let lens_scroll = lens.clone();
    wrap = wrap.child(
        pane.build_observed(feed, move |s: &mut S, pos: ScrollPos, tx: &mut Tx| {
            let hidden = pos.max[1] - pos.offset[1];
            let st = lens_scroll(s);
            let was = st.transcript_scrolled_up;
            // Only the reader can scroll up; following new messages or gliding back never counts.
            let now = if was {
                hidden > 12.0
            } else {
                hidden > 72.0 && matches!(pos.source, ScrollSource::Direct | ScrollSource::Momentum)
            };
            if now == was {
                tx.live_only();
            } else {
                st.transcript_scrolled_up = now;
            }
        }),
    );

    // Floating "Jump to latest" pill when scrolled up (matching assets/readme/secretary-mobile.png)
    if chat.transcript_scrolled_up && !is_empty {
        wrap = wrap.child(render_jump_to_latest_pill(
            &format!("{prefix}-jump-latest"),
            &scroll_key,
            props,
            lens,
        ));
    }

    wrap
}

fn render_jump_to_latest_pill<S, L>(
    key: &str,
    scroll_key: &str,
    props: TranscriptProps<'_>,
    lens: L,
) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let label = tr(l, "Jump to latest");
    let scroll_key_p = scroll_key.to_owned();

    let mut base = el()
        .key(key)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .min_h(36.0)
        .px(16.0)
        .py(7.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, t.focus_ring);

    if props.reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        base = base
            .press_offset(0.0, 1.5)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let pill = match t.style {
        StyleKind::Soft => base
            .fill(t.surface_elevated)
            .border(1.25, t.chat.chat_border)
            .radius(999.0),
        StyleKind::Pixel => attach_notched_frame(
            base,
            t.surface_elevated,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            true,
        ),
    }
    .on_press(move |s: &mut S, tx: &mut Tx| {
        lens(s).transcript_scrolled_up = false;
        tx.scroll_to_bottom(&scroll_key_p);
    })
    .child(text(label).font(t.font_button(l, true)).color(t.ink));

    // Dock in its own row below the scroll viewport so it never obscures message text.
    let mut anchor = row()
        .key(format!("{key}-anchor"))
        .w_full()
        .min_w(0.0)
        .py(6.0)
        .items_center()
        .transition(motion::inline_reveal(props.reduced_motion))
        .child(spacer())
        .child(pill)
        .child(spacer());
    if props.reduced_motion {
        anchor = anchor.mount_whole().instant_changes();
    }
    anchor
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
    let variant = desk_variant_from_avatar_id(&chat.list.avatar);

    let custom_desk = if t.is_night {
        chat.custom_desk_night
            .as_ref()
            .or(chat.custom_desk_day.as_ref())
            .or(chat.custom_avatar_image.as_ref())
    } else {
        chat.custom_desk_day
            .as_ref()
            .or(chat.custom_desk_night.as_ref())
            .or(chat.custom_avatar_image.as_ref())
    };
    let desk_art = if let Some(custom) = custom_desk {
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
    } else if cfg!(all(
        target_arch = "wasm32",
        not(feature = "embedded-assets")
    )) && (!props.avatar_ready || !chat.list_loaded)
    {
        // Hold the exact same-size placeholder box until bootstrap & chats confirm the active
        // avatar and empty state (zero layout shift and zero F1 flash/fetch).
        el().key("chat-desk-placeholder")
            .size(scene_sz, scene_sz)
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(radius)
            .clip_rounded(radius)
    } else if let Some(variant_img) = chat.avatar_variant_images.get(&(variant, t.is_night)) {
        el().key("chat-desk-variant")
            .size(scene_sz, scene_sz)
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(radius)
            .clip_rounded(radius)
            .child(assets::pixel_image_el(
                variant_img.pixels(),
                SurfaceFit::Fill,
            ))
    } else if let Some(reg) = props.assets
        && (cfg!(all(
            target_arch = "wasm32",
            not(feature = "embedded-assets")
        )) || variant == DeskVariant::Default)
        && let Some(desk_el) = reg.desk_scene_el(
            variant,
            t.is_night,
            SurfaceFit::Fill,
            !props.reduced_motion
                && !props.overlay_covering
                && !chat.help_guide_open
                && !chat.mobile_sidebar_open,
        )
    {
        el().key("chat-desk-scene")
            .size(scene_sz, scene_sz)
            .fill(t.wash)
            .border(
                if t.is_pixel() { t.pixel_unit } else { 1.0 },
                if t.is_pixel() { t.outline } else { t.line },
            )
            .radius(radius)
            .clip_rounded(radius)
            .child(desk_el)
    } else {
        secretary_avatar(chat, t, l, props.assets, scene_sz * 0.68)
    };

    let starters = chat.effective_starters(l);

    let welcome = match (props.user_name.map(str::trim).filter(|n| !n.is_empty()), l) {
        (Some(name), Locale::En) => format!("Hi {name}! What shall we sort out together?"),
        (Some(name), Locale::Zh) => format!("嗨，{name}！今天想先一起理什么？"),
        (None, _) => tr(l, "What shall we sort out together?"),
    };
    let subtitle = tr(
        l,
        "Jot down an idea, plan tomorrow, or tidy your list.",
    );

    let mut chips_centered = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .justify_center()
        .gap(8.0);
    for (idx, prompt) in starters.iter().enumerate() {
        let chip_key = format!("{prefix}-starter-{idx}");
        let prompt_owned = prompt.clone();
        let lens_chip = lens.clone();
        chips_centered = chips_centered.child(
            ActionChip::new(&chip_key, prompt, t, l)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    let st = lens_chip(s);
                    st.composer = TextEdit::new(prompt_owned.clone());
                    st.error_banner = None;
                }),
        );
    }

    el().key(format!("{prefix}-empty"))
        .w_full()
        .min_w(0.0)
        .center()
        .child(
            col()
                .w_full()
                .max_w(680.0)
                .min_w(0.0)
                .items_center()
                .py(if props.compact { 12.0 } else { 24.0 })
                .gap(if props.compact { 10.0 } else { 14.0 })
                .child(desk_art)
                .child(
                    text(welcome)
                        .w_full()
                        .align(rune::Align::Center)
                        .font(t.font_display(l, if props.compact { 20.0 } else { 26.0 }))
                        .color(t.ink)
                        .wrap(),
                )
                .child(
                    el().w_full()
                        .min_w(0.0)
                        .max_w(if props.compact { 276.0 } else { 440.0 })
                        .center()
                        .child(
                            text(subtitle)
                                .w_full()
                                .align(rune::Align::Center)
                                .font(t.font_subtitle(l))
                                .color(t.muted)
                                .wrap(),
                        ),
                )
                .child(el().w_full().max_w(660.0).pt(4.0).child(chips_centered)),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_message_row<S, L, E>(
    chat: &ChatViewState,
    detail_chat_id: &str,
    conversation_finished: bool,
    msg: &ChatMessage,
    grouped_secretary: bool,
    md_style: &MarkdownStyle,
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

    // Standalone setting card or action receipt message (`[data-special="action"]` in chat.css)
    if let Some(receipt) = msg.action.as_ref() {
        let title = msg.text.as_str();
        let max_w = if props.compact { 330.0 } else { 460.0 };
        if receipt.target == "setting" {
            let card = setting_claim_card(
                chat,
                detail_chat_id,
                receipt,
                msg.from_turn.as_deref(),
                conversation_finished,
                title,
                card_props,
                lens,
                emit,
            );
            return secretary_speech_row(
                chat,
                props,
                format!("{prefix}-msg-{}", msg.id),
                max_w,
                true,
                card,
            );
        }
        let special = action_receipt_special_color(receipt, t);
        let style = SpeechBubbleStyle {
            fill: special_card_bg(t, special),
            border: special_card_border(t, special),
            border_width: 1.0,
            padding: if props.compact { 10.0 } else { 12.0 },
            compact: props.compact,
            fill_width: true,
        };
        let receipt_body = render_action_receipt(receipt, title, props.assets, t, l);
        return if grouped_secretary {
            let card = speech_bubble_grouped_frame(
                &format!("{prefix}-action-{}", msg.id),
                style,
                t,
                receipt_body,
            );
            secretary_speech_row_grouped(
                props,
                format!("{prefix}-msg-{}", msg.id),
                max_w,
                true,
                card,
            )
        } else {
            let card = speech_bubble_frame(
                &format!("{prefix}-action-{}", msg.id),
                style,
                t,
                receipt_body,
            );
            secretary_speech_row(
                chat,
                props,
                format!("{prefix}-msg-{}", msg.id),
                max_w,
                true,
                card,
            )
        };
    }

    let primary_part = match msg.kind.as_ref() {
        Some(
            kind @ (ChatMessageKind::Expired
            | ChatMessageKind::Skipped
            | ChatMessageKind::Undelivered
            | ChatMessageKind::Note),
        ) => Some(ChatMessagePart::Notice {
            kind,
            text: &msg.text,
            reason: msg.reason.as_deref(),
        }),
        _ if !msg.text.is_empty() => Some(ChatMessagePart::MarkdownText(&msg.text)),
        _ => None,
    };

    // Short ordinary single-part text messages shrink to hug their copy cleanly on desktop up to
    // `max_w`, while compact viewports, multi-part messages, headings, lists, code blocks, and
    // longer replies fill the column so narrow phone viewports wrap with zero overflow.
    let is_short_plain_text = !props.compact
        && msg.kind.is_none()
        && msg.attachments.is_empty()
        && matches!(primary_part, Some(ChatMessagePart::MarkdownText(src))
            if src.chars().count() <= 32
                && !src.contains('\n')
                && !src.contains("```")
                && !src.starts_with('#')
                && !src.starts_with("- ")
                && !src.starts_with("* "));

    let mut content = col().key("msg-content").min_w(0.0).gap(8.0);
    if !is_short_plain_text {
        content = content.w_full();
    }
    let special_accent = msg.kind.as_ref().and_then(|k| match k {
        ChatMessageKind::Outreach => Some(t.chat.special_outreach),
        ChatMessageKind::Question => Some(t.chat.special_question),
        ChatMessageKind::Answer => Some(t.chat.special_answer),
        ChatMessageKind::Undelivered => Some(t.chat.special_cancelled),
        _ => None,
    });

    if let Some(kind) = msg.kind.as_ref()
        && let Some((badge_key, icon, special_c)) = special_kind_style(kind, t)
    {
        content = content.child(
            row()
                .items_center()
                .gap(8.0)
                .child(special_icon_tile(props.assets, icon, special_c, t, 24.0))
                .child(
                    text(tr(l, badge_key))
                        .font(t.font_eyebrow(l))
                        .color(special_label_ink(t, special_c)),
                ),
        );
    }

    let user_plain_ink = if is_user && special_accent.is_none() {
        t.key_ink
    } else {
        t.ink
    };
    if let Some(part) = primary_part {
        match part {
            ChatMessagePart::MarkdownText(src) => {
                if is_user {
                    content =
                        content.child(text(src).font(t.font_body()).color(user_plain_ink).wrap());
                } else {
                    let emit_link = emit.clone();
                    let md_key = format!("{prefix}-md-{}-0", msg.id);
                    content = content.child(
                        Markdown::new(src)
                            .key(md_key)
                            .wrap_anywhere(true)
                            .wrap_code(true)
                            .on_link::<S>(move |s, url| {
                                if is_safe_external_url(url) {
                                    emit_link(s, ChatAction::OpenExternalUrl(url.to_owned()));
                                }
                            })
                            .render(md_style),
                    );
                }
            }
            ChatMessagePart::Notice {
                kind,
                text: body,
                reason,
            } => {
                content = content.child(render_notice_part(kind, body, reason, t, l));
            }
            ChatMessagePart::ActionChip { .. } | ChatMessagePart::Attachment(_) => {}
        }
    }
    for att in &msg.attachments {
        content = content.child(render_attachment_card(chat, att, t, l));
    }

    let bubble_pad = if props.compact { 11.0 } else { 15.0 };
    let (bg, border_c) = if let Some(sp) = special_accent {
        (special_card_bg(t, sp), special_card_border(t, sp))
    } else if is_user {
        (t.key, t.key)
    } else {
        (t.chat.bubble, t.chat.bubble_line)
    };

    if is_user {
        let user_corners = if props.compact {
            [18.0, 18.0, 5.0, 18.0]
        } else {
            [20.0, 20.0, 6.0, 20.0]
        };
        let fill_user = props.compact || !is_short_plain_text;
        let mut base_bubble = el().key("msg-bubble").min_w(0.0);
        if fill_user {
            base_bubble = base_bubble.w_full();
        }
        let bubble = match t.style {
            StyleKind::Soft => base_bubble
                .padding(bubble_pad)
                .fill(bg)
                .border(1.0, border_c)
                .corners(user_corners)
                .child(content),
            StyleKind::Pixel => attach_notched_frame(
                base_bubble.padding(bubble_pad + t.pixel_unit),
                bg,
                if special_accent.is_some() {
                    t.bevel_high
                } else {
                    t.key_high
                },
                if special_accent.is_some() {
                    t.bevel_low
                } else {
                    t.key_low
                },
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                false,
            )
            .child(content),
        };
        row()
            .key(format!("{prefix}-msg-{}", msg.id))
            .w_full()
            .min_w(0.0)
            .child(spacer())
            .child(
                el().max_w(if props.compact { 272.0 } else { 540.0 })
                    .min_w(0.0)
                    .shrink()
                    .child(bubble),
            )
    } else {
        let fill_w = props.compact || !is_short_plain_text;
        let style = SpeechBubbleStyle {
            fill: bg,
            border: border_c,
            border_width: if special_accent.is_some() { 1.25 } else { 1.0 },
            padding: bubble_pad,
            compact: props.compact,
            fill_width: fill_w,
        };
        let max_w = if props.compact { 272.0 } else { 540.0 };
        if grouped_secretary && special_accent.is_none() {
            let bubble = speech_bubble_grouped_frame("msg-bubble", style, t, content);
            secretary_speech_row_grouped(
                props,
                format!("{prefix}-msg-{}", msg.id),
                max_w,
                fill_w,
                bubble,
            )
        } else {
            let bubble = speech_bubble_frame("msg-bubble", style, t, content);
            secretary_speech_row(
                chat,
                props,
                format!("{prefix}-msg-{}", msg.id),
                max_w,
                fill_w,
                bubble,
            )
        }
    }
}

fn special_kind_style(
    kind: &ChatMessageKind,
    t: &Theme,
) -> Option<(&'static str, DeskIcon, rune::Color)> {
    match kind {
        ChatMessageKind::Outreach => Some((
            "Your secretary reached out",
            DeskIcon::Letters,
            t.chat.special_outreach,
        )),
        ChatMessageKind::Question => {
            Some(("Question for you", DeskIcon::Idea, t.chat.special_question))
        }
        ChatMessageKind::Answer => Some(("Your answer", DeskIcon::Done, t.chat.special_answer)),
        _ => None,
    }
}

fn action_receipt_special_color(receipt: &ChatActionReceipt, t: &Theme) -> rune::Color {
    match receipt.operation.as_str() {
        "added" | "completed" | "approved" => t.chat.special_added,
        "cancelled" | "declined" => t.chat.special_cancelled,
        _ => t.chat.special_updated,
    }
}

fn render_action_receipt(
    receipt: &ChatActionReceipt,
    title: &str,
    assets: Option<&AssetRegistry>,
    t: &Theme,
    l: Locale,
) -> El {
    let special = action_receipt_special_color(receipt, t);
    let icon = match receipt.target.as_str() {
        "event" | "draft" | "custom" => DeskIcon::Schedule,
        "idea" => DeskIcon::Idea,
        "memory" => DeskIcon::Letters,
        "task" if receipt.operation == "completed" => DeskIcon::Done,
        "task" => DeskIcon::Tag,
        _ => DeskIcon::Done,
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

    let mut details = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(op_label)
            .font(t.font_eyebrow(l))
            .color(special_label_ink(t, special)),
    );
    if !title.trim().is_empty() {
        details = details.child(text(title).font(t.font_body_strong()).color(t.ink).wrap());
    }
    row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(9.0)
        .child(special_icon_tile(assets, icon, special, t, 28.0))
        .child(details)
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
                    .w_full()
                    .min_w(0.0)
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

fn render_turn_status(chat: &ChatViewState, props: TranscriptProps<'_>) -> Option<El> {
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
            let special = t.chat.special_question;
            Some(special_card_frame(
                &format!("{prefix}-queued-banner"),
                special,
                12.0,
                t,
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(10.0)
                    .child(special_icon_tile(
                        props.assets,
                        DeskIcon::Schedule,
                        special,
                        t,
                        30.0,
                    ))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(3.0)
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
                                            .shrink()
                                            .min_w(0.0)
                                            .max_w_full()
                                            .font(t.font_body_strong())
                                            .color(t.ink)
                                            .wrap(),
                                    ),
                            )
                            .child(text(note).font(t.font_caption()).color(t.muted).wrap()),
                    ),
            ))
        }
        ChatTurnStatus::Running { label } => {
            let status_text = label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| tr(l, "Your secretary is working"));
            let special = t.chat.special_answer;

            let dots = row()
                .a11y_hidden()
                .items_center()
                .gap(4.0)
                .child(el().size(6.0, 6.0).fill(special).radius(if t.is_pixel() {
                    0.0
                } else {
                    999.0
                }))
                .child(
                    el().size(6.0, 6.0)
                        .fill(special.alpha(0.65))
                        .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
                )
                .child(
                    el().size(6.0, 6.0)
                        .fill(special.alpha(0.35))
                        .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
                );

            Some(special_card_frame(
                &format!("{prefix}-streaming-indicator"),
                special,
                11.0,
                t,
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(10.0)
                    .child(special_icon_tile(
                        props.assets,
                        DeskIcon::Secretary,
                        special,
                        t,
                        28.0,
                    ))
                    .child(dots)
                    .child(
                        text(status_text)
                            .font(t.font_body_strong())
                            .color(t.ink)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            ))
        }
        // The composer already names a pending permission request.
        ChatTurnStatus::Waiting { .. } if chat.has_pending_permission() => None,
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
                    .px(4.0)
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
        ChatTurnStatus::Uncertain { label } => {
            let status_text = label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| l.pick("Checking delivery…", "正在确认发送状态…").to_owned());
            Some(
                row()
                    .key(format!("{prefix}-uncertain-status"))
                    .role("status")
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(8.0)
                    .px(10.0)
                    .py(8.0)
                    .fill(t.wash)
                    .border(1.0, t.line)
                    .radius(if t.is_pixel() { 0.0 } else { 10.0 })
                    .child(
                        Badge::new(l.pick("Syncing", "确认中"), t, l)
                            .tone(BadgeTone::Neutral)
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
        ChatTurnStatus::Unavailable { label } => {
            let status_text = label
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| tr(l, "The secretary is unavailable."));
            Some(
                SurfaceCard::new(t)
                    .key(&format!("{prefix}-unavailable-status"))
                    .padding(12.0)
                    .gap(6.0)
                    .shadow(false)
                    .accent_bar(t.warning)
                    .build_with(
                        row()
                            .role("status")
                            .w_full()
                            .min_w(0.0)
                            .items_center()
                            .gap(8.0)
                            .child(
                                Badge::new(l.pick("Unavailable", "暂不可用"), t, l)
                                    .tone(BadgeTone::Warning)
                                    .build(),
                            )
                            .child(
                                text(status_text)
                                    .font(t.font_body())
                                    .color(t.ink)
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .wrap(),
                            ),
                    )
                    .w_full(),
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

#[cfg(test)]
mod tests {
    use super::is_safe_external_url;

    #[test]
    fn external_url_policy_allows_only_safe_http_https_mailto() {
        assert!(is_safe_external_url("https://example.com/path?q=1"));
        assert!(is_safe_external_url("http://localhost:8080/chat"));
        assert!(is_safe_external_url("mailto:secretary@example.com"));
        assert!(is_safe_external_url("HTTPS://GoodMorning.app/help"));

        assert!(!is_safe_external_url("javascript:alert(1)"));
        assert!(!is_safe_external_url("JAVASCRIPT:void(0)"));
        assert!(!is_safe_external_url(
            "data:text/html,<script>alert(1)</script>"
        ));
        assert!(!is_safe_external_url(
            "https://user:pass@example.com/secret"
        ));
        assert!(!is_safe_external_url("http://alice@example.com"));
        assert!(!is_safe_external_url("file:///etc/passwd"));
        assert!(!is_safe_external_url("/relative/path"));
        assert!(!is_safe_external_url("https://evil.com/\r\nX-Test: 1"));
    }
}
