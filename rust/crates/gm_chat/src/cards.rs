//! Dynamic interactive chat cards (`gm_chat::cards`):
//! - [`question_form_card`]: Interactive [`QuestionForm`] with single-choice pills, multi-choice
//!   toggles, optional custom text input (`custom` / `custom_first`), `min_items` validation,
//!   `tidy` / `rest` metadata badges, option groups, and tactile Submit button.
//! - [`permission_request_card`]: Interactive [`PermissionRequest`] with action description,
//!   resource blocks, and tactile `Allow once` / `Always allow` / `Deny` buttons.
//! - [`setting_claim_card`]: Interactive Chat Setting Claim card emitting
//!   [`ChatAction::ClaimSetting`] with `Pending` / `Applying` / `Claimed` state badges.

use std::collections::BTreeMap;

use gm_core::chat::{
    ChatActionReceipt, PermissionRequest, QuestionField, QuestionForm, QuestionOption,
};
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, FilterPill, SurfaceCard, TactileButton, TactileSwitch,
    TextInputBox, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, TextEdit, col, el, row, text};
use serde_json::Value;

use crate::state::{
    ChatAction, ChatViewState, FormDraft, PermissionReplyDecision, SettingClaimStatus,
    is_single_select,
};
use crate::{tr, tr_args};

/// Shared rendering options for dynamic chat cards.
#[derive(Clone, Copy)]
pub struct CardProps<'a> {
    pub key_prefix: &'a str,
    pub compact: bool,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
}

// ---------------------------------------------------------------------------
// 1. QuestionForm Card
// ---------------------------------------------------------------------------

/// Renders an interactive [`QuestionForm`] card with draft state keyed by `form.id`.
pub fn question_form_card<S, L, E>(
    chat: &ChatViewState,
    chat_id: &str,
    form: &QuestionForm,
    props: CardProps<'_>,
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
    let req_id = form.id.as_str();
    let default_draft = FormDraft::default();
    let draft = chat.form_drafts.get(req_id).unwrap_or(&default_draft);

    let raw_title = form.title.as_deref().unwrap_or("").trim();
    let heading = if raw_title.is_empty() || raw_title == "Questions" {
        tr(l, "A question for you")
    } else {
        raw_title.to_owned()
    };

    let mut header = row()
        .key("q-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            Badge::new(l.pick("Question", "问答"), t, l)
                .tone(BadgeTone::Accent)
                .build(),
        )
        .child(
            text(heading)
                .font(t.font_heading(l, if props.compact { 15.0 } else { 16.5 }))
                .color(t.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );

    if form.checkin {
        header = header.child(
            Badge::new(l.pick("Check-in", "晚间回顾"), t, l)
                .tone(BadgeTone::Warning)
                .build(),
        );
    } else if form.setup.is_some() {
        header = header.child(
            Badge::new(l.pick("Setup", "初始化"), t, l)
                .tone(BadgeTone::Neutral)
                .build(),
        );
    }

    let mut body = col()
        .key("q-body")
        .w_full()
        .min_w(0.0)
        .gap(if props.compact { 10.0 } else { 12.0 })
        .child(header);

    for field in &form.fields {
        if !draft.is_field_visible(form, field) {
            continue;
        }
        body = body.child(render_question_field(
            chat,
            draft,
            req_id,
            field,
            props,
            lens.clone(),
        ));
    }

    if let Some(err) = &draft.validation_error {
        body = body.child(
            el().key(format!("{prefix}-q-{req_id}-error"))
                .role("alert")
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(6.0)
                .fill(t.danger.alpha(0.12))
                .border(1.0, t.danger)
                .radius(if t.is_pixel() { 0.0 } else { 8.0 })
                .child(
                    text(err.as_str())
                        .font(t.font_caption())
                        .color(t.danger)
                        .wrap(),
                ),
        );
    }

    let submit_key = format!("{prefix}-q-{req_id}-submit");
    let submit_label = if draft.submitting {
        l.pick("Sending…", "正在提交…").to_owned()
    } else {
        tr(l, "Send answer")
    };
    let form_clone = form.clone();
    let chat_id_owned = chat_id.to_owned();
    let req_id_owned = req_id.to_owned();
    let submit_btn = TactileButton::new(&submit_key, &submit_label, t, l)
        .kind(ButtonKind::Primary)
        .enabled(!draft.submitting)
        .reduced_motion(props.reduced_motion)
        .build(move |s: &mut S| {
            let st = lens(s);
            let draft_mut = st.form_drafts.entry(req_id_owned.clone()).or_default();
            match draft_mut.validate_and_build(&form_clone, l) {
                Ok(answers) => {
                    draft_mut.validation_error = None;
                    draft_mut.submitting = true;
                    emit(
                        s,
                        ChatAction::SubmitFormReply {
                            chat_id: chat_id_owned.clone(),
                            request_id: req_id_owned.clone(),
                            answers,
                        },
                    );
                }
                Err(msg) => {
                    draft_mut.validation_error = Some(msg);
                }
            }
        });

    body = body.child(
        row()
            .key("q-footer")
            .w_full()
            .items_center()
            .gap(8.0)
            .child(submit_btn),
    );

    SurfaceCard::new(t)
        .key(&format!("{prefix}-q-{req_id}"))
        .padding(if props.compact { 12.0 } else { 15.0 })
        .gap(10.0)
        .accent_bar(t.warm)
        .build_with(body)
        .w_full()
}

fn render_question_field<S, L>(
    chat: &ChatViewState,
    draft: &FormDraft,
    req_id: &str,
    field: &QuestionField,
    props: CardProps<'_>,
    lens: L,
) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let prefix = props.key_prefix;
    let field_title = field
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| tr(l, "Your answer"));

    let mut title_row = row()
        .key(format!("qf-head-{}", field.key))
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(6.0)
        .child(
            text(if field.required {
                format!("{field_title} *")
            } else {
                field_title.clone()
            })
            .font(t.font_body_strong())
            .color(t.ink)
            .wrap(),
        );

    if field.tidy {
        title_row = title_row.child(
            Badge::new(l.pick("Tidy up", "整理清理"), t, l)
                .tone(BadgeTone::Warning)
                .build(),
        );
    }

    if let Some(min_n) = field.min_items
        && min_n > 0
        && field.field_type.as_deref() == Some("multiselect")
    {
        let hint = match field.max_items {
            Some(max_n) if max_n == min_n => {
                if l == Locale::Zh {
                    format!("选 {min_n} 项")
                } else {
                    format!("Pick {min_n}")
                }
            }
            Some(max_n) => {
                if l == Locale::Zh {
                    format!("选 {min_n}–{max_n} 项")
                } else {
                    format!("Pick {min_n}–{max_n}")
                }
            }
            None => {
                if l == Locale::Zh {
                    format!("至少选 {min_n} 项")
                } else {
                    format!("Min {min_n}")
                }
            }
        };
        title_row = title_row.child(Badge::new(&hint, t, l).tone(BadgeTone::Neutral).build());
    }

    let mut field_col = col()
        .key(format!("{prefix}-q-{req_id}-field-{}", field.key))
        .w_full()
        .min_w(0.0)
        .gap(7.0)
        .child(title_row);

    if let Some(desc) = field
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
    {
        field_col = field_col.child(text(desc).font(t.font_caption()).color(t.muted).wrap());
    }

    if let Some(options) = &field.options {
        let custom_input = field.custom.then(|| {
            let input_key = format!("{prefix}-q-{req_id}-{}-custom", field.key);
            let placeholder = field
                .placeholder
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| tr(l, "Or write your own answer"));
            let a11y = tr(l, "Your own answer");
            let edit = chat.form_text_edit(req_id, &field.key);
            let req_owned = req_id.to_owned();
            let field_owned = field.key.clone();
            let single = is_single_select(field);
            let lens_c = lens.clone();
            TextInputBox::new(&input_key, &a11y, &placeholder, edit, t).build(move |s: &mut S| {
                let draft_mut = lens_c(s).form_drafts.entry(req_owned.clone()).or_default();
                draft_mut.validation_error = None;
                if single {
                    // Typing a custom value takes precedence over radio selection.
                    if let Some(sel) = draft_mut.selected.get_mut(&field_owned)
                        && let Some(ed) = draft_mut.custom_text.get(&field_owned)
                        && !ed.text.is_empty()
                    {
                        sel.clear();
                    }
                }
                draft_mut
                    .custom_text
                    .entry(field_owned.clone())
                    .or_insert_with(|| TextEdit::new(""))
            })
        });

        if field.custom_first
            && let Some(custom_el) = custom_input.as_ref()
        {
            field_col = field_col.child(custom_el.clone());
        }

        // Partition options by optional `option.group`, preserving source order.
        let mut group_order: Vec<Option<String>> = Vec::new();
        let mut grouped: BTreeMap<Option<String>, Vec<(usize, &QuestionOption)>> = BTreeMap::new();
        for (idx, opt) in options.iter().enumerate() {
            let g = opt
                .group
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            if !grouped.contains_key(&g) {
                group_order.push(g.clone());
            }
            grouped.entry(g).or_default().push((idx, opt));
        }

        for grp in group_order {
            let Some(entries) = grouped.get(&grp) else {
                continue;
            };
            if let Some(group_name) = &grp {
                field_col = field_col.child(
                    text(group_name.as_str())
                        .font(t.font_eyebrow(l))
                        .color(t.muted)
                        .wrap(),
                );
            }
            let has_rich_option = entries
                .iter()
                .any(|(_, o)| o.description.is_some() || o.rest);
            if has_rich_option {
                let mut rows = col().w_full().min_w(0.0).gap(6.0);
                for &(idx, opt) in entries {
                    rows = rows.child(render_rich_option(
                        draft,
                        req_id,
                        field,
                        idx,
                        opt,
                        props,
                        lens.clone(),
                    ));
                }
                field_col = field_col.child(rows);
            } else {
                let mut pills = row().w_full().min_w(0.0).flex_wrap().gap(6.0);
                for &(idx, opt) in entries {
                    let selected = draft.is_selected(&field.key, &opt.value);
                    let opt_key = format!("{prefix}-q-{req_id}-{}-opt-{idx}", field.key);
                    let req_owned = req_id.to_owned();
                    let field_clone = field.clone();
                    let val_owned = opt.value.clone();
                    let lens_opt = lens.clone();
                    pills = pills.child(
                        FilterPill::new(&opt_key, &opt.label, selected, t, l)
                            .reduced_motion(props.reduced_motion)
                            .build(move |s: &mut S| {
                                lens_opt(s)
                                    .form_drafts
                                    .entry(req_owned.clone())
                                    .or_default()
                                    .toggle_option(&field_clone, &val_owned);
                            }),
                    );
                }
                field_col = field_col.child(pills);
            }
        }

        if !field.custom_first
            && let Some(custom_el) = custom_input
        {
            field_col = field_col.child(custom_el);
        }
    } else if field.field_type.as_deref() == Some("boolean") {
        let on = draft.booleans.get(&field.key).copied().unwrap_or(false);
        let sw_key = format!("{prefix}-q-{req_id}-{}-switch", field.key);
        let req_owned = req_id.to_owned();
        let field_owned = field.key.clone();
        let lens_sw = lens.clone();
        field_col = field_col.child(
            row()
                .items_center()
                .gap(8.0)
                .child(
                    TactileSwitch::new(&sw_key, &field_title, on, t)
                        .reduced_motion(props.reduced_motion)
                        .build(move |s: &mut S| {
                            let d = lens_sw(s).form_drafts.entry(req_owned.clone()).or_default();
                            d.validation_error = None;
                            let cur = d.booleans.get(&field_owned).copied().unwrap_or(false);
                            d.booleans.insert(field_owned.clone(), !cur);
                        }),
                )
                .child(
                    text(if on {
                        l.pick("Yes", "是")
                    } else {
                        l.pick("No", "否")
                    })
                    .font(t.font_caption())
                    .color(t.muted),
                ),
        );
    } else {
        let input_key = format!("{prefix}-q-{req_id}-{}-input", field.key);
        let placeholder = field
            .placeholder
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| l.pick("Type your answer…", "请输入你的回答…"));
        let edit = chat.form_text_edit(req_id, &field.key);
        let req_owned = req_id.to_owned();
        let field_owned = field.key.clone();
        let lens_in = lens.clone();
        let mut box_builder = TextInputBox::new(&input_key, &field_title, placeholder, edit, t);
        if field.field_type.as_deref() == Some("string") && field.format.is_none() {
            box_builder = box_builder.multiline();
        }
        field_col = field_col.child(box_builder.build(move |s: &mut S| {
            let d = lens_in(s).form_drafts.entry(req_owned.clone()).or_default();
            d.validation_error = None;
            d.custom_text
                .entry(field_owned.clone())
                .or_insert_with(|| TextEdit::new(""))
        }));
    }

    field_col
}

fn render_rich_option<S, L>(
    draft: &FormDraft,
    req_id: &str,
    field: &QuestionField,
    idx: usize,
    opt: &QuestionOption,
    props: CardProps<'_>,
    lens: L,
) -> El
where
    S: 'static,
    L: for<'a> Fn(&'a mut S) -> &'a mut ChatViewState + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let prefix = props.key_prefix;
    let selected = draft.is_selected(&field.key, &opt.value);
    let single = is_single_select(field);
    let opt_key = format!("{prefix}-q-{req_id}-{}-opt-{idx}", field.key);

    let indicator = el()
        .key("opt-ind")
        .a11y_hidden()
        .size(16.0, 16.0)
        .fill(if selected { t.key } else { t.field })
        .border(
            if t.is_pixel() { t.pixel_unit } else { 1.5 },
            if selected { t.key } else { t.switch_off_border },
        )
        .radius(if t.is_pixel() {
            0.0
        } else if single {
            999.0
        } else {
            4.0
        })
        .center()
        .child(if selected {
            el().size(6.0, 6.0)
                .fill(t.key_ink)
                .radius(if t.is_pixel() { 0.0 } else { 999.0 })
        } else {
            el()
        });

    let mut label_col = col().grow(1.0).min_w(0.0).gap(2.0).child(
        row()
            .w_full()
            .min_w(0.0)
            .flex_wrap()
            .items_center()
            .gap(6.0)
            .child(
                text(opt.label.as_str())
                    .font(t.font_body_strong())
                    .color(t.ink)
                    .wrap(),
            )
            .child(if opt.rest {
                Badge::new(l.pick("Rest day", "休息日"), t, l)
                    .tone(BadgeTone::Accent)
                    .build()
            } else {
                el()
            }),
    );

    if let Some(desc) = opt.description.as_deref().filter(|s| !s.trim().is_empty()) {
        label_col = label_col.child(text(desc).font(t.font_caption()).color(t.muted).wrap());
    }

    let inner = row()
        .key("opt-row-inner")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .px(10.0)
        .py(8.0)
        .child(indicator)
        .child(label_col);

    let fill = if selected { t.accent_wash } else { t.field };
    let base = el()
        .key(opt_key)
        .role("button")
        .label(opt.label.clone())
        .checked(selected)
        .focusable(true)
        .w_full()
        .min_w(0.0)
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.96)
        .focus_ring(2.0, 2.0, t.focus_ring);

    let framed = match t.style {
        StyleKind::Soft => base
            .fill(fill)
            .border(1.0, if selected { t.accent } else { t.line })
            .radius(t.control_radius),
        StyleKind::Pixel => attach_notched_frame(
            base.padding(t.pixel_unit),
            fill,
            if selected { t.bevel_high } else { t.field },
            t.bevel_low,
            if selected { t.accent } else { t.outline },
            t.drop_shadow,
            t.pixel_unit,
            false,
        ),
    };

    let req_owned = req_id.to_owned();
    let field_clone = field.clone();
    let val_owned = opt.value.clone();
    let lens_p = lens.clone();
    let req_a11y = req_id.to_owned();
    let field_a11y = field.clone();
    let val_a11y = opt.value.clone();

    framed
        .on_press(move |s: &mut S| {
            lens_p(s)
                .form_drafts
                .entry(req_owned.clone())
                .or_default()
                .toggle_option(&field_clone, &val_owned);
        })
        .on_a11y_action(move |s: &mut S, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                lens(s)
                    .form_drafts
                    .entry(req_a11y.clone())
                    .or_default()
                    .toggle_option(&field_a11y, &val_a11y);
                true
            } else {
                false
            }
        })
        .child(inner)
}

// ---------------------------------------------------------------------------
// 2. PermissionRequest Card
// ---------------------------------------------------------------------------

/// Renders an interactive [`PermissionRequest`] card with `Allow once`, `Always allow`, and
/// `Deny` tactile buttons emitting [`ChatAction::SubmitPermissionReply`].
pub fn permission_request_card<S, E>(
    chat_id: &str,
    perm: &PermissionRequest,
    props: CardProps<'_>,
    emit: E,
) -> El
where
    S: 'static,
    E: Fn(&mut S, ChatAction) + Clone + 'static,
{
    let t = props.theme;
    let l = props.locale;
    let prefix = props.key_prefix;
    let req_id = perm.id.as_str();

    let header = row()
        .key("perm-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            Badge::new(l.pick("Permission", "权限"), t, l)
                .tone(BadgeTone::Warning)
                .build(),
        )
        .child(
            text(tr(l, "Permission needed"))
                .font(t.font_heading(l, if props.compact { 15.0 } else { 16.5 }))
                .color(t.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );

    let mut body = col()
        .key("perm-body")
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(header)
        .child(
            text(perm.action.as_str())
                .font(t.font_body())
                .color(t.ink)
                .wrap(),
        );

    if !perm.resources.is_empty() {
        let mut res_col = col().key("perm-resources").w_full().min_w(0.0).gap(4.0);
        for (idx, res) in perm.resources.iter().enumerate() {
            res_col = res_col.child(
                el().key(format!("res-{idx}"))
                    .w_full()
                    .min_w(0.0)
                    .px(10.0)
                    .py(6.0)
                    .fill(t.wash)
                    .border(1.0, t.line)
                    .radius(if t.is_pixel() { 0.0 } else { 8.0 })
                    .child(
                        text(res.as_str())
                            .font(t.font_mono(12.5))
                            .color(t.inline_code_ink)
                            .wrap(),
                    ),
            );
        }
        body = body.child(res_col);
    }

    let make_btn =
        |suffix: &str, label: &str, kind: ButtonKind, decision: PermissionReplyDecision| {
            let btn_key = format!("{prefix}-perm-{req_id}-{suffix}");
            let chat_id_o = chat_id.to_owned();
            let req_id_o = req_id.to_owned();
            let emit_c = emit.clone();
            TactileButton::new(&btn_key, label, t, l)
                .kind(kind)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    emit_c(
                        s,
                        ChatAction::SubmitPermissionReply {
                            chat_id: chat_id_o.clone(),
                            request_id: req_id_o.clone(),
                            decision,
                        },
                    );
                })
        };

    let allow_once_lbl = tr(l, "Allow once");
    let always_allow_lbl = l.pick("Always allow", "始终允许");
    let deny_lbl = l.pick("Deny", "拒绝");

    let actions = row()
        .key("perm-actions")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .gap(8.0)
        .child(make_btn(
            "once",
            &allow_once_lbl,
            ButtonKind::Primary,
            PermissionReplyDecision::Once,
        ))
        .child(make_btn(
            "always",
            always_allow_lbl,
            ButtonKind::Secondary,
            PermissionReplyDecision::Always,
        ))
        .child(make_btn(
            "deny",
            deny_lbl,
            ButtonKind::Danger,
            PermissionReplyDecision::Deny,
        ));

    body = body.child(actions);

    SurfaceCard::new(t)
        .key(&format!("{prefix}-perm-{req_id}"))
        .padding(if props.compact { 12.0 } else { 15.0 })
        .gap(10.0)
        .accent_bar(t.warning)
        .build_with(body)
        .w_full()
}

// ---------------------------------------------------------------------------
// 3. Chat Settings Claim Card
// ---------------------------------------------------------------------------

/// Renders an interactive chat settings confirmation card for an action receipt whose
/// `target == "setting"`, showing Claimed/Pending/Applying badges and emitting
/// [`ChatAction::ClaimSetting`] (`/api/chats/<id>/settings/<seq>/claim`).
pub fn setting_claim_card<S, L, E>(
    chat: &ChatViewState,
    chat_id: &str,
    receipt: &ChatActionReceipt,
    fallback_title: &str,
    props: CardProps<'_>,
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
    let seq = receipt.seq.unwrap_or(0);
    let setting_name = receipt.setting.as_deref().unwrap_or("setting");
    let status = chat.setting_claim_status(chat_id, seq, receipt.state.as_deref());
    let title = format_setting_title(receipt, fallback_title, l);

    let (badge_label, badge_tone) = match &status {
        SettingClaimStatus::Pending => (l.pick("Pending", "待确认"), BadgeTone::Warning),
        SettingClaimStatus::Claiming => (l.pick("Applying…", "应用中…"), BadgeTone::Accent),
        SettingClaimStatus::Claimed(_) => (l.pick("Claimed", "已应用"), BadgeTone::Success),
        SettingClaimStatus::Error(_) => (l.pick("Not changed", "未更改"), BadgeTone::Danger),
    };

    let header = row()
        .key("setting-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            text(title)
                .font(t.font_body_strong())
                .color(t.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(Badge::new(badge_label, t, l).tone(badge_tone).build());

    let mut body = col()
        .key("setting-body")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(header);

    match &status {
        SettingClaimStatus::Pending => {
            let btn_label = setting_confirm_button_label(setting_name, receipt.value.as_ref(), l);
            let btn_key = format!("{prefix}-setting-{seq}-claim");
            let chat_id_o = chat_id.to_owned();
            let setting_o = setting_name.to_owned();
            let page_token = chat.page_token.clone();
            let claim_btn = TactileButton::new(&btn_key, &btn_label, t, l)
                .kind(ButtonKind::Compact)
                .active(true)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    lens(s)
                        .setting_claims
                        .insert((chat_id_o.clone(), seq), SettingClaimStatus::Claiming);
                    emit(
                        s,
                        ChatAction::ClaimSetting {
                            chat_id: chat_id_o.clone(),
                            seq,
                            setting: setting_o.clone(),
                            page: page_token.clone(),
                            tap: true,
                        },
                    );
                });
            body = body.child(row().w_full().items_center().gap(8.0).child(claim_btn));
        }
        SettingClaimStatus::Claiming => {
            body = body.child(
                text(l.pick("Applying this change…", "正在应用更改…"))
                    .font(t.font_caption())
                    .color(t.muted),
            );
        }
        SettingClaimStatus::Claimed(note) => {
            let display = if note.trim().is_empty() {
                tr(l, "Done.")
            } else {
                tr(l, note)
            };
            body = body.child(text(display).font(t.font_caption()).color(t.success).wrap());
        }
        SettingClaimStatus::Error(err) => {
            body = body.child(
                text(err.as_str())
                    .font(t.font_caption())
                    .color(t.danger)
                    .wrap(),
            );
        }
    }

    let accent = match &status {
        SettingClaimStatus::Claimed(_) => t.success,
        SettingClaimStatus::Error(_) => t.danger,
        _ => t.accent,
    };

    SurfaceCard::new(t)
        .key(&format!("{prefix}-setting-{seq}"))
        .padding(12.0)
        .gap(8.0)
        .shadow(false)
        .accent_bar(accent)
        .build_with(body)
        .w_full()
}

fn format_setting_title(receipt: &ChatActionReceipt, fallback: &str, locale: Locale) -> String {
    let Some(setting) = receipt.setting.as_deref() else {
        return if fallback.is_empty() {
            tr(locale, "Website setting")
        } else {
            fallback.to_owned()
        };
    };
    let name_key = match setting {
        "style" => "Style",
        "day_scheme" => "Day color scheme",
        "night_scheme" => "Night color scheme",
        "language" => "Website language",
        "widget_theme" => "Widget theme",
        "notifications" => "Notification choices",
        "notifications_here" => "Notifications on this device",
        "device_notifications_off" => "Turn off notifications",
        "link_phone" => "Link a phone",
        "unlink_phone" => "Unlink a phone",
        "sign_out" => "Sign out",
        "open" => "Open",
        "avatar" | "avatar_upload" => "Secretary avatar",
        "location" => "Location",
        "timezone" => "Time zone",
        _ => "Website setting",
    };
    let val_text = format_setting_value(setting, receipt.value.as_ref(), locale);
    let label = tr(locale, name_key);
    if val_text.is_empty() {
        label
    } else {
        format!("{label} -> {val_text}")
    }
}

fn format_setting_value(setting: &str, value: Option<&Value>, locale: Locale) -> String {
    let Some(val) = value else {
        return String::new();
    };
    if setting == "language" {
        return match val.as_str() {
            Some("en") => "English".to_owned(),
            Some("zh-CN") => "简体中文".to_owned(),
            Some(other) => other.to_owned(),
            None => String::new(),
        };
    }
    if setting == "location"
        && let Some(obj) = val.as_object()
    {
        let city = obj
            .get("city")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split(',')
            .next()
            .unwrap_or("")
            .trim();
        return city.to_owned();
    }
    if setting == "sign_out" {
        return tr(locale, "This browser");
    }
    if let Some(s) = val.as_str() {
        let mapped = match s {
            "soft" => "Soft",
            "pixel" => "Pixel",
            "classic" => "Classic",
            "warm" => "Warm",
            "morning-sky" => "Morning Sky",
            "first-light" => "First Light",
            "grass-block" => "Grass Block",
            "picnic" => "Picnic",
            "starry" => "Starry",
            "city-lights" => "City Lights",
            "midnight-violet" => "Midnight Violet",
            "off" => "Off",
            other => return tr(locale, other),
        };
        return tr(locale, mapped);
    }
    String::new()
}

fn setting_confirm_button_label(setting: &str, value: Option<&Value>, locale: Locale) -> String {
    let val_str = value.and_then(Value::as_str).unwrap_or("");
    match setting {
        "link_phone" if !val_str.is_empty() => {
            tr_args(locale, "Link this phone ({code})", &[("code", val_str)])
        }
        "unlink_phone" if !val_str.is_empty() => {
            tr_args(locale, "Unlink {name}", &[("name", val_str)])
        }
        "sign_out" => tr(locale, "Sign out of this browser"),
        _ => locale.pick("Apply setting", "确认更改").to_owned(),
    }
}
