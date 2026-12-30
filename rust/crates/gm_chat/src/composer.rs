//! Chat composer bar with cozy rounded pill frame (Soft) / crisp notched Pixel frame,
//! drawn paperclip attachment button, CJK-IME-ready text input, removable pending attachment
//! chips, and tactile rounded `Send` control (`gm_chat::composer`).

use gm_ui::assets;
use gm_ui::motion;
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{Badge, BadgeTone, ProgressBar, attach_notched_frame};
use rune::a11y::Action as A11yAction;
use rune::{
    Color, Cursor, El, LineCap, Shape, SurfaceFit, canvas_with, col, el, row, text, text_input,
};

use crate::state::{
    AttachmentUploadState, ChatAction, ChatTurnStatus, ChatViewState, PendingAttachment,
};
use crate::{format_bytes, success_text_color, tr, tr_args};

/// Shared view options passed to [`composer_bar`].
#[derive(Clone, Copy)]
pub struct ComposerProps<'a> {
    pub key_prefix: &'a str,
    pub compact: bool,
    pub touch_friendly: bool,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

/// Renders the complete chat composer: optional pending attachment chips strip, main input row
/// (`Attach` + `TextInputBox` + `Send`), optional upload/blocking hint, and optional error alert.
pub fn composer_bar<S, L, E>(chat: &ChatViewState, props: ComposerProps<'_>, lens: L, emit: E) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
    E: Fn(&mut S, ChatAction) + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let prefix = props.key_prefix;
    let is_blocked =
        !chat.list.connected || chat.has_pending_permission() || chat.turn_status.blocks_send();
    let can_attach = !chat.sending && !is_blocked;
    let can_send = chat.can_send();

    let mut stack = col()
        .key(format!("{prefix}-composer"))
        .w_full()
        .min_w(0.0)
        .gap(8.0);

    // 1. Removable pending attachment chips strip
    if !chat.pending_attachments.is_empty() {
        let mut chips = row()
            .key(format!("{prefix}-pending-attachments"))
            .w_full()
            .min_w(0.0)
            .flex_wrap()
            .gap(6.0);
        for att in &chat.pending_attachments {
            chips = chips.child(pending_attachment_chip(
                att,
                prefix,
                props,
                !chat.sending,
                lens.clone(),
                emit.clone(),
            ));
        }
        stack = stack.child(chips);
    }

    // 2. Main input row: Paperclip attach button + unified text input + tactile Send button
    // (always Send; no dead Stop)
    let attach_key = format!("{prefix}-attach");
    let attach_a11y = tr(l, "Attach files");
    let emit_pick = emit.clone();
    let attach_btn = paperclip_button(
        &attach_key,
        &attach_a11y,
        can_attach,
        props.touch_friendly,
        props.reduced_motion,
        t,
        move |s: &mut S| emit_pick(s, ChatAction::RequestFilePicker),
    );

    let input_key = format!("{prefix}-input");
    let input_a11y = tr(l, "Message");
    let placeholder = if chat.has_pending_permission() {
        if props.compact {
            l.pick("Reply to request above…", "请先回应上方请求…")
                .to_owned()
        } else {
            l.pick(
                "Respond to the permission request above first…",
                "请先处理上方的权限确认…",
            )
            .to_owned()
        }
    } else if !chat.list.connected {
        l.pick("Reconnecting to your secretary…", "正在重新连接秘书…")
            .to_owned()
    } else if matches!(chat.turn_status, ChatTurnStatus::Uncertain { .. }) {
        l.pick("Checking delivery…", "正在确认发送状态…").to_owned()
    } else if matches!(chat.turn_status, ChatTurnStatus::Unavailable { .. }) {
        l.pick(
            "The secretary is currently unavailable.",
            "秘书暂时不可用。",
        )
        .to_owned()
    } else {
        tr(l, "Your message…")
    };

    let lens_edit = lens.clone();
    let lens_submit = lens.clone();
    let emit_submit = emit.clone();
    let input_box = row()
        .grow(1.0)
        .min_w(0.0)
        .min_h(if props.touch_friendly { 34.0 } else { 26.0 })
        .items_center()
        .px(4.0)
        .child(
            text_input(&chat.composer, t.font_body())
                .key(&input_key)
                .label(input_a11y)
                .placeholder(placeholder, t.placeholder)
                .color(t.ink)
                .no_focus_ring()
                .single_line()
                .w_full()
                .on_edit(move |s: &mut S| &mut lens_edit(s).composer)
                .on_submit(move |s: &mut S, _| {
                    if let Some(action) = lens_submit(s).submit_composer() {
                        emit_submit(s, action);
                    }
                }),
        );

    let send_key = format!("{prefix}-send");
    let send_label = if chat.sending {
        l.pick("Sending…", "发送中…")
    } else {
        l.pick("Send", "发送")
    };
    let send_a11y = tr(
        l,
        if chat.active_chat_id.is_some() {
            "Send reply"
        } else {
            "Send message"
        },
    );
    let lens_send = lens.clone();
    let emit_send = emit.clone();
    let send_btn = send_pill_button(
        &send_key,
        send_label,
        &send_a11y,
        !props.compact,
        can_send,
        props.touch_friendly,
        props.reduced_motion,
        t,
        l,
        move |s: &mut S| {
            if let Some(action) = lens_send(s).submit_composer() {
                emit_send(s, action);
            }
        },
    );

    let input_row = row()
        .key(format!("{prefix}-input-row"))
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(if props.compact { 6.0 } else { 8.0 })
        .child(attach_btn)
        .child(input_box)
        .child(send_btn);

    let pill_radius = 18.0;
    let framed_row = match t.style {
        StyleKind::Soft => el()
            .key(format!("{prefix}-input-frame"))
            .w_full()
            .min_w(0.0)
            .px(if props.compact { 7.0 } else { 9.0 })
            .py(if props.compact { 6.0 } else { 7.0 })
            .fill(t.surface_elevated)
            .border(1.0, t.line_strong())
            .radius(pill_radius)
            .box_shadow(t.card_shadow())
            .focus_within_ring(1.5, 0.0, t.focus_ring)
            .child(input_row),
        StyleKind::Pixel => attach_notched_frame(
            el().key(format!("{prefix}-input-frame"))
                .w_full()
                .min_w(0.0)
                .px((if props.compact { 7.0 } else { 9.0 }) + t.pixel_unit)
                .py((if props.compact { 6.0 } else { 7.0 }) + t.pixel_unit),
            t.surface_elevated,
            t.bevel_low,
            t.bevel_high,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .focus_within_ring(1.5, 0.0, t.focus_ring)
        .child(input_row),
    };

    stack = stack.child(framed_row);

    // 3. Clear blocking hint when Send is waiting on an active upload
    if chat.has_uploading_attachment() {
        stack = stack.child(
            el().key(format!("{prefix}-upload-hint"))
                .w_full()
                .min_w(0.0)
                .px(8.0)
                .child(
                    text(l.pick(
                        "Uploading attachment… Send will unlock once ready.",
                        "附件上传中，上传完成后即可发送。",
                    ))
                    .w_full()
                    .min_w(0.0)
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
                ),
        );
    }

    // 4. Optional inline composer error banner
    if let Some(err) = &chat.error_banner
        && !err.trim().is_empty()
    {
        stack = stack.child(
            el().key(format!("{prefix}-composer-error"))
                .role("alert")
                .w_full()
                .min_w(0.0)
                .px(8.0)
                .child(
                    text(err.as_str())
                        .w_full()
                        .min_w(0.0)
                        .font(t.font_caption())
                        .color(t.danger)
                        .wrap(),
                ),
        );
    }

    stack
}

fn pending_attachment_chip<S, L, E>(
    att: &PendingAttachment,
    prefix: &str,
    props: ComposerProps<'_>,
    removable: bool,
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
    let size_str = format_bytes(att.size);
    let ready_color = success_text_color(t);

    let mut body = row()
        .key("att-chip-inner")
        .items_center()
        .gap(8.0)
        .pl(10.0)
        .pr(4.0)
        .py(5.0);

    if let Some(img) = &att.preview {
        body = body.child(
            el().size(28.0, 28.0)
                .fill(t.field)
                .radius(if t.is_pixel() { 0.0 } else { 6.0 })
                .clip_rounded(if t.is_pixel() { 0.0 } else { 6.0 })
                .child(assets::smooth_image_el(img.pixels(), SurfaceFit::Fill)),
        );
    } else {
        let ext_tag = file_extension_tag(&att.name, att.mime.as_deref());
        body = body.child(Badge::new(&ext_tag, t, l).tone(BadgeTone::Accent).build());
    }

    let mut meta = col().gap(2.0).min_w(0.0).child(
        row()
            .items_center()
            .gap(6.0)
            .child(text(att.name.as_str()).font(t.font_caption()).color(t.ink))
            .child(text(size_str).font(t.font_caption()).color(t.muted)),
    );

    match &att.state {
        AttachmentUploadState::Uploading { progress } => {
            let pct = (progress.clamp(0.0, 1.0) * 100.0).round() as u32;
            meta = meta.child(
                row()
                    .items_center()
                    .gap(6.0)
                    .child(ProgressBar::fixed(*progress, 64.0, t).height(6.0).build())
                    .child(text(format!("{pct}%")).font(t.font_badge(l)).color(t.muted)),
            );
        }
        AttachmentUploadState::Uploaded => {
            meta = meta.child(
                text(l.pick("Ready", "已就绪"))
                    .font(t.font_caption())
                    .color(ready_color),
            );
        }
        AttachmentUploadState::Failed(msg) => {
            let err_label = if msg.is_empty() {
                l.pick("Upload failed", "上传失败").to_owned()
            } else {
                msg.clone()
            };
            meta = meta.child(text(err_label).font(t.font_caption()).color(t.danger));
        }
    }

    body = body.child(meta);

    // Crisp 14pt close glyph inside a comfortable 28pt (desktop) / 44pt (phone) hit area
    let remove_key = format!("{prefix}-att-remove-{}", att.id);
    let remove_a11y = tr_args(l, "Remove {name}", &[("name", att.name.as_str())]);
    let hit_sz = if props.touch_friendly { 44.0 } else { 28.0 };
    let att_id_p = att.id.clone();
    let att_id_a = att.id.clone();
    let lens_p = lens.clone();
    let emit_p = emit.clone();
    let remove_btn = el()
        .key(remove_key)
        .role("button")
        .label(remove_a11y)
        .focusable(removable)
        .disabled(!removable)
        .min_w(hit_sz)
        .min_h(hit_sz)
        .center()
        .radius(if t.is_pixel() { 0.0 } else { 8.0 })
        .opacity(if removable { 1.0 } else { 0.45 })
        .hit()
        .cursor(if removable {
            Cursor::Pointer
        } else {
            Cursor::Default
        })
        .hover_brightness(1.08)
        .press_brightness(0.92)
        .focus_ring(2.0, 1.0, t.focus_ring)
        .on_press(move |s: &mut S| {
            if removable {
                lens_p(s).remove_pending_attachment(&att_id_p);
                emit_p(s, ChatAction::RemoveAttachment(att_id_p.clone()));
            }
        })
        .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
            if removable && action == A11yAction::Click {
                lens(s).remove_pending_attachment(&att_id_a);
                emit(s, ChatAction::RemoveAttachment(att_id_a.clone()));
                true
            } else {
                false
            }
        })
        .child(
            text("×")
                .font(rune::tok::TextStyle::new(15.0, 600.0).family(gm_ui::theme::FAMILY_SANS))
                .color(t.muted),
        );
    body = body.child(remove_btn);

    let chip_key = format!("{prefix}-att-chip-{}", att.id);
    match t.style {
        StyleKind::Soft => el()
            .key(chip_key)
            .fill(t.wash)
            .border(1.0, t.line)
            .radius(t.control_radius)
            .child(body),
        StyleKind::Pixel => attach_notched_frame(
            el().key(chip_key).padding(t.pixel_unit),
            t.wash,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(body),
    }
}

pub(crate) fn file_extension_tag(name: &str, mime: Option<&str>) -> String {
    if let Some(m) = mime
        && m.starts_with("image/")
    {
        return "IMG".to_owned();
    }
    if let Some((_, ext)) = name.rsplit_once('.') {
        let clean: String = ext
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(4)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if !clean.is_empty() {
            return clean;
        }
    }
    "FILE".to_owned()
}

fn paperclip_icon(color: Color, is_pixel: bool) -> El {
    let icon_sz = if is_pixel { 16.0 } else { 19.0 };
    canvas_with(move |_, _| {
        if is_pixel {
            // Crisp pixel-grid "+" attachment icon — stays razor-sharp at 16×16 without blobbing.
            Shape::with_capacity(4)
                .view_box(16.0, 16.0)
                .rect([7.0, 3.0, 2.0, 10.0], color)
                .rect([3.0, 7.0, 10.0, 2.0], color)
        } else {
            Shape::with_capacity(2)
                .view_box(24.0, 24.0)
                .stroke_svg(
                    "M16.5 6.8 9.2 14.1a2.4 2.4 0 0 0 3.4 3.4l8.1-8.1a4.2 4.2 0 0 0-5.9-5.9L6.4 11.9a6 6 0 0 0 8.5 8.5l7.2-7.2",
                    1.9,
                    LineCap::Round,
                    color,
                )
        }
    })
    .a11y_hidden()
    .size(icon_sz, icon_sz)
}

fn send_plane_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            let mut s = Shape::with_capacity(12).view_box(16.0, 16.0);
            for (x, y, w, h) in [
                (2.0, 7.0, 10.0, 2.0),
                (8.0, 3.0, 2.0, 2.0),
                (10.0, 5.0, 2.0, 2.0),
                (12.0, 7.0, 2.0, 2.0),
                (10.0, 9.0, 2.0, 2.0),
                (8.0, 11.0, 2.0, 2.0),
            ] {
                s = s.rect([x, y, w, h], color);
            }
            s
        } else {
            Shape::with_capacity(4).view_box(24.0, 24.0).stroke_svg(
                "M21 3 10 14M21 3 14.5 21 10 14 3 9.5 21 3Z",
                1.9,
                LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(18.0, 18.0)
}

fn paperclip_button<S: 'static>(
    key: &str,
    a11y_label: &str,
    enabled: bool,
    touch_friendly: bool,
    reduced_motion: bool,
    t: &Theme,
    on_click: impl Fn(&mut S) + Clone + 'static,
) -> El {
    let sz = if touch_friendly { 44.0 } else { 38.0 };
    let base = el()
        .key(key)
        .role("button")
        .label(a11y_label.to_owned())
        .focusable(enabled)
        .disabled(!enabled)
        .min_w(sz)
        .min_h(sz)
        .center()
        .opacity(if enabled { 1.0 } else { 0.45 })
        .hit()
        .cursor(if enabled {
            Cursor::Pointer
        } else {
            Cursor::Default
        });

    let mut btn = match t.style {
        StyleKind::Soft => base
            .fill(t.wash.alpha(0.65))
            .border(1.0, t.chat.bubble_line)
            .radius(13.0),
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

    if enabled {
        btn = btn
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, t.focus_ring);
        if reduced_motion {
            btn = btn
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            btn = btn
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
    }

    let press_cb = on_click.clone();
    btn.on_press(move |s: &mut S| {
        if enabled {
            press_cb(s);
        }
    })
    .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
        if enabled && action == A11yAction::Click {
            on_click(s);
            true
        } else {
            false
        }
    })
    .child(paperclip_icon(t.muted, t.is_pixel()))
}

#[allow(clippy::too_many_arguments)]
fn send_pill_button<S: 'static>(
    key: &str,
    label: &str,
    a11y_label: &str,
    show_label: bool,
    enabled: bool,
    touch_friendly: bool,
    reduced_motion: bool,
    t: &Theme,
    l: Locale,
    on_click: impl Fn(&mut S) + Clone + 'static,
) -> El {
    let min_h = if touch_friendly { 44.0 } else { 40.0 };
    let min_w = if show_label { 76.0 } else { min_h };
    let fg = if enabled { t.key_ink } else { t.muted };

    let mut content = row()
        .key("send-content")
        .center()
        .items_center()
        .gap(6.0)
        .px(if show_label { 14.0 } else { 10.0 })
        .py(8.0)
        .child(send_plane_icon(fg, t.is_pixel()));
    if show_label && !label.is_empty() {
        content = content.child(text(label).font(t.font_button(l, true)).color(fg));
    }

    let base = el()
        .key(key)
        .role("button")
        .label(a11y_label.to_owned())
        .focusable(enabled)
        .disabled(!enabled)
        .min_w(min_w)
        .min_h(min_h)
        .center()
        .hit()
        .cursor(if enabled {
            Cursor::Pointer
        } else {
            Cursor::Default
        });

    let mut btn = match t.style {
        StyleKind::Soft => {
            if enabled {
                base.fill(t.key)
                    .border(1.0, t.key)
                    .radius(14.0)
                    .box_shadow(t.button_shadow(false))
            } else {
                base.fill(t.wash).border(1.0, t.line).radius(14.0)
            }
        }
        StyleKind::Pixel => attach_notched_frame(
            base,
            if enabled { t.key } else { t.wash },
            if enabled { t.key_high } else { t.bevel_high },
            if enabled { t.key_low } else { t.bevel_low },
            if enabled { t.outline } else { t.line },
            t.drop_shadow,
            t.pixel_unit,
            enabled,
        ),
    };

    if enabled {
        btn = btn
            .hover_brightness(1.08)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, t.focus_ring);
        if reduced_motion {
            btn = btn
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            btn = btn
                .press_offset(0.0, 2.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
    }

    let press_cb = on_click.clone();
    btn.on_press(move |s: &mut S| {
        if enabled {
            press_cb(s);
        }
    })
    .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
        if enabled && action == A11yAction::Click {
            on_click(s);
            true
        } else {
            false
        }
    })
    .child(content)
}
