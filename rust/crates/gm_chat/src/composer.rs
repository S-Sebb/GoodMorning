//! Chat composer bar with CJK-IME-ready `TextInputBox`, attachment picker trigger,
//! removable pending attachment chips, and `Send` control (`gm_chat::composer`).

use gm_ui::assets;
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, ProgressBar, TactileButton, TextInputBox, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, SurfaceFit, col, el, row, text};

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

    // 2. Main input row: Attach button + TextInputBox + Send button (always Send; no dead Stop)
    let attach_key = format!("{prefix}-attach");
    let attach_a11y = tr(l, "Attach files");
    let attach_label = if props.compact {
        "+"
    } else {
        l.pick("+ File", "+ 附件")
    };
    let emit_pick = emit.clone();
    let attach_btn = TactileButton::new(&attach_key, attach_label, t, l)
        .a11y_label(&attach_a11y)
        .kind(if props.compact && !props.touch_friendly {
            ButtonKind::Compact
        } else {
            ButtonKind::Secondary
        })
        .enabled(can_attach)
        .reduced_motion(props.reduced_motion)
        .build(move |s: &mut S| emit_pick(s, ChatAction::RequestFilePicker));
    let attach_btn = if props.touch_friendly {
        attach_btn.min_w(44.0).min_h(44.0)
    } else {
        attach_btn
    };

    let input_key = format!("{prefix}-input");
    let input_a11y = tr(l, "Message");
    let placeholder = if chat.has_pending_permission() {
        l.pick(
            "Respond to the permission request above first…",
            "请先处理上方的权限确认…",
        )
    } else if !chat.list.connected {
        l.pick("Reconnecting to your secretary…", "正在重新连接秘书…")
    } else if matches!(chat.turn_status, ChatTurnStatus::Uncertain { .. }) {
        l.pick("Checking delivery…", "正在确认发送状态…")
    } else if matches!(chat.turn_status, ChatTurnStatus::Unavailable { .. }) {
        l.pick(
            "The secretary is currently unavailable.",
            "秘书暂时不可用。",
        )
    } else if props.compact {
        l.pick("Ask your secretary…", "问问你的秘书…")
    } else {
        l.pick(
            "Message your secretary, add a task, or plan your day…",
            "给秘书发消息、记待办或规划今天…",
        )
    };

    let lens_edit = lens.clone();
    let lens_submit = lens.clone();
    let emit_submit = emit.clone();
    let input_box = el().grow(1.0).min_w(0.0).child(
        TextInputBox::new(&input_key, &input_a11y, placeholder, &chat.composer, t)
            .build_with_submit(
                move |s: &mut S| &mut lens_edit(s).composer,
                move |s: &mut S, _| {
                    if let Some(action) = lens_submit(s).submit_composer() {
                        emit_submit(s, action);
                    }
                },
            ),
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
    let send_btn = TactileButton::new(&send_key, send_label, t, l)
        .a11y_label(&send_a11y)
        .kind(ButtonKind::Primary)
        .enabled(can_send)
        .reduced_motion(props.reduced_motion)
        .build(move |s: &mut S| {
            if let Some(action) = lens_send(s).submit_composer() {
                emit_send(s, action);
            }
        });
    let send_btn = if props.touch_friendly {
        send_btn.min_h(44.0)
    } else {
        send_btn
    };

    let input_row = row()
        .key(format!("{prefix}-input-row"))
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(if props.compact { 6.0 } else { 8.0 })
        .child(attach_btn)
        .child(input_box)
        .child(send_btn);

    let framed_row = match t.style {
        StyleKind::Soft => el()
            .key(format!("{prefix}-input-frame"))
            .w_full()
            .min_w(0.0)
            .padding(if props.compact { 6.0 } else { 8.0 })
            .fill(t.surface_elevated)
            .border(1.0, t.line)
            .radius(t.card_radius)
            .child(input_row),
        StyleKind::Pixel => attach_notched_frame(
            el().key(format!("{prefix}-input-frame"))
                .w_full()
                .min_w(0.0)
                .padding((if props.compact { 6.0 } else { 8.0 }) + t.pixel_unit),
            t.surface_elevated,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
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
