//! Dynamic interactive chat cards (`gm_chat::cards`):
//! - [`question_form_card`]: Interactive [`QuestionForm`] with single-choice radio dots,
//!   multi-choice drawn checkmarks, optional custom text input (`custom` / `custom_first`),
//!   `min_items` / date / unsupported-field validation, `tidy` / `Extra` metadata badges, option
//!   groups, and tactile Submit button.
//! - [`permission_request_card`]: Interactive [`PermissionRequest`] with human-readable resource
//!   labels, tactile `Allow once` (primary) and `Decline` (neutral secondary) buttons, and
//!   per-request in-flight lock.
//! - [`setting_claim_card`]: Interactive Chat Setting card faithful to `assets/web/chat-settings.js`
//!   (tap-only button strictly for owned finished `link_phone`/`unlink_phone`/`sign_out`, distinct
//!   `used`/`failed`/`stale` rendering, WCAG AA confirmation copy).

use std::collections::BTreeMap;

use gm_core::chat::{
    ChatActionReceipt, PermissionDecision, PermissionRequest, QuestionField, QuestionForm,
    QuestionOption,
};
use gm_ui::assets::{AssetRegistry, DeskIcon, desk_icon_el};
use gm_ui::theme::{Locale, StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, FilterPill, TactileButton, TactileSwitch, TextInputBox,
    attach_flat_notched_frame, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, LineCap, Shape, TextEdit, canvas_with, col, el, row, text};
use serde_json::Value;

use crate::state::{
    ChatAction, ChatViewState, FormDraft, SettingClaimStatus, is_single_select, is_supported_field,
};
use crate::transcript::{SpeechBubbleStyle, speech_bubble_frame};
use crate::{
    format_iso_date_friendly, special_card_bg, special_card_border, special_icon_bg,
    special_label_ink, tr, tr_args,
};

/// Shared rendering options for dynamic chat cards.
#[derive(Clone, Copy)]
pub struct CardProps<'a> {
    pub key_prefix: &'a str,
    pub compact: bool,
    pub reduced_motion: bool,
    pub locale: Locale,
    pub theme: &'a Theme,
    pub assets: Option<&'a AssetRegistry>,
}

/// Renders a cute pastel-tinted icon tile (`DeskIcon`) matching GoodMorning's `.chat-special-icon`.
pub(crate) fn special_icon_tile(
    assets: Option<&AssetRegistry>,
    icon: DeskIcon,
    special: Color,
    t: &Theme,
    size: f32,
) -> El {
    let bg = special_icon_bg(t, special);
    let border = special_card_border(t, special);
    let inner = if let Some(reg) = assets {
        desk_icon_el(reg, icon, (size * 0.66).round())
    } else {
        el().size((size * 0.34).round(), (size * 0.34).round())
            .fill(special)
            .radius(if t.is_pixel() { 0.0 } else { 999.0 })
    };

    match t.style {
        StyleKind::Soft => el()
            .a11y_hidden()
            .size(size, size)
            .center()
            .fill(bg)
            .border(1.0, border)
            .radius(10.0)
            .child(inner),
        StyleKind::Pixel => attach_flat_notched_frame(
            el().a11y_hidden().size(size, size).center(),
            bg,
            t.outline,
            t.pixel_unit,
        )
        .child(inner),
    }
}

/// Renders GoodMorning's cozy tinted special-card container (`[data-special]` in `chat.css`) with
/// a pastel wash over `theme.chat.bubble` and a crisp left accent stripe in `special`.
pub(crate) fn special_card_frame(
    key: &str,
    special: Color,
    padding: f32,
    t: &Theme,
    body: El,
) -> El {
    let bg = special_card_bg(t, special);
    let border = special_card_border(t, special);
    match t.style {
        StyleKind::Soft => el()
            .key(key)
            .w_full()
            .min_w(0.0)
            .pl(padding + 5.0)
            .pr(padding)
            .py(padding)
            .fill(bg)
            .border(1.25, border)
            .radius(18.0)
            .clip_rounded(18.0)
            .child(
                el().key("special-accent-bar")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(4.0)
                    .fill(special),
            )
            .child(body),
        StyleKind::Pixel => attach_notched_frame(
            el().key(key)
                .w_full()
                .min_w(0.0)
                .pl(padding + t.pixel_unit + 5.0)
                .pr(padding + t.pixel_unit)
                .py(padding + t.pixel_unit),
            bg,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(
            el().key("special-accent-bar")
                .a11y_hidden()
                .pin(
                    Some(t.pixel_unit),
                    Some(t.pixel_unit),
                    None,
                    Some(t.pixel_unit),
                )
                .w(4.0)
                .fill(special),
        )
        .child(body),
    }
}

// ---------------------------------------------------------------------------
// 1. QuestionForm Card
// ---------------------------------------------------------------------------

/// Renders an interactive [`QuestionForm`] card with draft state keyed by `form.id`.
pub fn question_form_card<S, L, E>(
    chat: &ChatViewState,
    detail_chat_id: &str,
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
    let has_unsupported = draft.has_unsupported_visible_field(form);

    let raw_title = form.title.as_deref().unwrap_or("").trim();
    let heading = if raw_title.is_empty() || raw_title == "Questions" {
        tr(l, "A question for you")
    } else {
        raw_title.to_owned()
    };

    let special = t.chat.special_question;
    let special_ink = special_label_ink(t, special);
    let icon = if form.setup.is_some() {
        DeskIcon::Secretary
    } else {
        DeskIcon::Idea
    };

    let mut header = row()
        .key("q-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .child(special_icon_tile(
            props.assets,
            icon,
            special,
            t,
            if props.compact { 28.0 } else { 32.0 },
        ))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(tr(l, "Question for you"))
                        .font(t.font_eyebrow(l))
                        .color(special_ink),
                )
                .child(
                    text(heading)
                        .font(t.font_display(l, if props.compact { 16.5 } else { 18.5 }))
                        .color(t.ink)
                        .wrap(),
                ),
        );

    if form.setup.is_some() {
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
                        .w_full()
                        .min_w(0.0)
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
    let chat_id_owned = detail_chat_id.to_owned();
    let req_id_owned = req_id.to_owned();
    // A pending permission request blocks the turn, so it has to be answered before this form.
    let after_permission = chat.has_pending_permission();
    let submit_btn = TactileButton::new(&submit_key, &submit_label, t, l)
        .kind(if after_permission {
            ButtonKind::Secondary
        } else {
            ButtonKind::Primary
        })
        .enabled(!draft.submitting && !has_unsupported && !after_permission)
        .reduced_motion(props.reduced_motion)
        .build(move |s: &mut S| {
            let st = lens(s);
            if st.has_pending_permission() {
                return;
            }
            let draft_mut = st.form_drafts.entry(req_id_owned.clone()).or_default();
            if draft_mut.submitting {
                return;
            }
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

    let mut footer = row()
        .key("q-footer")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .child(submit_btn);
    if after_permission {
        footer = footer.child(
            text(l.pick("Answer the permission request first", "请先处理权限确认"))
                .font(t.font_caption())
                .color(t.muted)
                .shrink()
                .min_w(0.0)
                .wrap(),
        );
    }
    body = body.child(footer);

    speech_bubble_frame(
        &format!("{prefix}-q-{req_id}"),
        SpeechBubbleStyle {
            fill: t.chat.bubble,
            border: t.chat.bubble_line,
            border_width: 1.25,
            padding: if props.compact { 12.0 } else { 15.0 },
            compact: props.compact,
            fill_width: true,
        },
        t,
        body,
    )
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
            .shrink()
            .min_w(0.0)
            .max_w_full()
            .font(t.font_body_strong())
            .color(t.ink)
            .wrap(),
        );

    if let Some(min_n) = field.min_items
        && min_n > 0
        && field.field_type.as_deref() == Some("multiselect")
    {
        // Include custom text entry (+1 capacity) when capping `max_items`, and always preserve
        // validation's real `min_items` floor instead of silently displaying a smaller minimum.
        let max_capacity = field
            .options
            .as_ref()
            .map(|opts| opts.len().saturating_add(usize::from(field.custom)));
        let eff_max = field.max_items.map(|m| match max_capacity {
            Some(cap) if cap > 0 => m.min(cap),
            _ => m,
        });
        let eff_min = min_n;
        let hint = match eff_max {
            Some(max_n) if max_n <= eff_min => {
                if l == Locale::Zh {
                    format!("选 {eff_min} 项")
                } else {
                    format!("Pick {eff_min}")
                }
            }
            Some(max_n) => {
                if l == Locale::Zh {
                    format!("选 {eff_min}–{max_n} 项")
                } else {
                    format!("Pick {eff_min}–{max_n}")
                }
            }
            None => {
                if l == Locale::Zh {
                    format!("至少选 {eff_min} 项")
                } else {
                    format!("Min {eff_min}")
                }
            }
        };
        title_row = title_row.child(text(hint).font(t.font_caption()).color(t.muted));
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

    if !is_supported_field(field) {
        let unsupported_msg = tr(
            l,
            "This question needs your administrator’s help. Your answers remain unchanged.",
        );
        return field_col.child(
            el().key(format!("{prefix}-q-{req_id}-{}-unsupported", field.key))
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(8.0)
                .fill(t.wash)
                .border(1.0, t.line)
                .radius(if t.is_pixel() { 0.0 } else { 8.0 })
                .child(
                    text(unsupported_msg)
                        .w_full()
                        .min_w(0.0)
                        .font(t.font_caption())
                        .color(t.muted)
                        .wrap(),
                ),
        );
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
                if single && let Some(sel) = draft_mut.selected.get_mut(&field_owned) {
                    sel.clear();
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
                    let selected = draft.is_option_selected(field, &opt.value);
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
            .unwrap_or_else(|| {
                if field.format.as_deref() == Some("date") {
                    "YYYY-MM-DD"
                } else {
                    l.pick("Type your answer…", "请输入你的回答…")
                }
            });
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

/// Draws a crisp multi-choice checkmark (stepped 5-block pixel check in Pixel mode, or clean
/// rotated geometric checkmark in Soft mode) with zero font-glyph dependency.
fn drawn_checkmark(t: &Theme) -> El {
    let fg = t.key_ink;
    if t.is_pixel() {
        let coords: [(f32, f32); 5] = [(1.0, 5.0), (3.0, 7.0), (5.0, 5.0), (7.0, 3.0), (9.0, 1.0)];
        let mut grid = el().key("chk-px").a11y_hidden().size(11.0, 10.0);
        for (i, (x, y)) in coords.into_iter().enumerate() {
            grid = grid.child(
                el().key(format!("ck{i}"))
                    .size(2.0, 2.0)
                    .fill(fg)
                    .absolute(x, y),
            );
        }
        grid
    } else {
        canvas_with(move |_, _| {
            Shape::with_capacity(2).view_box(12.0, 12.0).stroke_svg(
                "M2.4 6.4 L4.9 9.0 L9.8 3.2",
                1.9,
                LineCap::Round,
                fg,
            )
        })
        .key("chk-soft")
        .a11y_hidden()
        .size(12.0, 12.0)
    }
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
    let selected = draft.is_option_selected(field, &opt.value);
    let single = is_single_select(field);
    let opt_key = format!("{prefix}-q-{req_id}-{}-opt-{idx}", field.key);

    let indicator_inner = if !selected {
        el()
    } else if single {
        // Radio button: crisp circular dot
        el().size(6.0, 6.0)
            .fill(t.key_ink)
            .radius(if t.is_pixel() { 0.0 } else { 999.0 })
    } else {
        // Multi-select checkbox: crisp drawn checkmark
        drawn_checkmark(t)
    };

    let indicator = el()
        .key("opt-ind")
        .a11y_hidden()
        .size(18.0, 18.0)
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
            4.5
        })
        .center()
        .child(indicator_inner);

    let mut label_col = col().grow(1.0).min_w(0.0).gap(2.0).child(
        row()
            .w_full()
            .min_w(0.0)
            .flex_wrap()
            .items_center()
            .gap(6.0)
            .child(
                text(opt.label.as_str())
                    .shrink()
                    .min_w(0.0)
                    .max_w_full()
                    .font(t.font_body_strong())
                    .color(t.ink)
                    .wrap(),
            )
            .child(if opt.rest {
                Badge::new(l.pick("Extra", "额外"), t, l)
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

/// Formats technical backend resource identifiers (like `calendar.sqlite · 2026-10-10`) into
/// clear human-readable labels (`Calendar · Sat, Oct 10`) while preserving unknown identifiers.
pub(crate) fn format_permission_resource(raw: &str, locale: Locale) -> (String, bool) {
    let trimmed = raw.trim();
    let (head, tail) = match trimmed.split_once(" · ") {
        Some((h, t)) => (h.trim(), Some(t.trim())),
        None => (trimmed, None),
    };
    let friendly_head = match head {
        "calendar.sqlite" | "calendar" => Some(locale.pick("Calendar", "日历")),
        "tasks.sqlite" | "tasks" => Some(locale.pick("Tasks", "待办任务")),
        "inbox.sqlite" | "inbox" => Some(locale.pick("Tasks & Inbox", "待办与收件箱")),
        "preferences.json" | "settings.json" => Some(locale.pick("Preferences", "偏好设置")),
        "memory.md" => Some(locale.pick("Memory notes", "备忘记忆")),
        _ => None,
    };

    if let Some(h) = friendly_head {
        let formatted = match tail {
            Some(t) => {
                let pretty_tail =
                    format_iso_date_friendly(t, locale).unwrap_or_else(|| t.to_owned());
                format!("{h} · {pretty_tail}")
            }
            None => h.to_owned(),
        };
        (formatted, false)
    } else {
        (trimmed.to_owned(), true)
    }
}

fn permission_icon(resources: &[String]) -> DeskIcon {
    for raw in resources {
        let head = raw.split(" · ").next().unwrap_or(raw).trim();
        match head {
            "calendar.sqlite" | "calendar" => return DeskIcon::Schedule,
            "tasks.sqlite" | "tasks" | "inbox.sqlite" | "inbox" => return DeskIcon::Done,
            "preferences.json" | "settings.json" => return DeskIcon::Appearance,
            "memory.md" => return DeskIcon::Letters,
            _ => {}
        }
    }
    DeskIcon::Secretary
}

/// Renders an interactive [`PermissionRequest`] card with `Allow once` (primary) and `Decline`
/// (neutral secondary) buttons emitting [`ChatAction::SubmitPermissionReply`] with
/// [`PermissionDecision`], disabling both buttons while a reply is in-flight.
pub fn permission_request_card<S, L, E>(
    chat: &ChatViewState,
    detail_chat_id: &str,
    perm: &PermissionRequest,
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
    let req_id = perm.id.as_str();
    let submitting = chat.permission_submitting.contains(req_id);
    let perm_error = chat.permission_errors.get(req_id);
    let special = t.chat.special_answer;
    let special_ink = special_label_ink(t, special);
    let icon = permission_icon(&perm.resources);
    let action_text = perm.action.trim();
    let headline = if !action_text.is_empty() {
        action_text.to_owned()
    } else {
        tr(l, "Permission needed")
    };

    let header = row()
        .key("perm-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .child(special_icon_tile(
            props.assets,
            icon,
            special,
            t,
            if props.compact { 28.0 } else { 32.0 },
        ))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(tr(l, "Permission needed"))
                        .font(t.font_eyebrow(l))
                        .color(special_ink),
                )
                .child(
                    text(headline)
                        .font(t.font_display(l, if props.compact { 16.0 } else { 18.0 }))
                        .color(t.ink)
                        .wrap(),
                ),
        );

    let mut body = col()
        .key("perm-body")
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(header);

    if !perm.resources.is_empty() {
        let mut res_col = col().key("perm-resources").w_full().min_w(0.0).gap(4.0);
        for (idx, res) in perm.resources.iter().enumerate() {
            let (label, is_mono) = format_permission_resource(res, l);
            res_col = res_col.child(
                el().key(format!("res-{idx}"))
                    .w_full()
                    .min_w(0.0)
                    .px(10.0)
                    .py(6.0)
                    .fill(t.wash)
                    .radius(if t.is_pixel() { 0.0 } else { 8.0 })
                    .child(
                        text(label)
                            .w_full()
                            .min_w(0.0)
                            .font(if is_mono {
                                t.font_mono(12.5)
                            } else {
                                t.font_caption()
                            })
                            .color(if is_mono { t.inline_code_ink } else { t.muted })
                            .wrap(),
                    ),
            );
        }
        body = body.child(res_col);
    }

    if let Some(err) = perm_error {
        body = body.child(
            el().key(format!("{prefix}-perm-{req_id}-error"))
                .role("alert")
                .w_full()
                .min_w(0.0)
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

    let make_btn = |suffix: &str, label: &str, kind: ButtonKind, decision: PermissionDecision| {
        let btn_key = format!("{prefix}-perm-{req_id}-{suffix}");
        let chat_id_o = detail_chat_id.to_owned();
        let req_id_o = req_id.to_owned();
        let lens_c = lens.clone();
        let emit_c = emit.clone();
        TactileButton::new(&btn_key, label, t, l)
            .kind(kind)
            .enabled(!submitting)
            .reduced_motion(props.reduced_motion)
            .build(move |s: &mut S| {
                let st = lens_c(s);
                if st.permission_submitting.contains(&req_id_o) {
                    return;
                }
                st.permission_submitting.insert(req_id_o.clone());
                st.permission_errors.remove(&req_id_o);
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
    let decline_lbl = tr(l, "Decline");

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
            PermissionDecision::Once,
        ))
        .child(make_btn(
            "reject",
            &decline_lbl,
            ButtonKind::Secondary,
            PermissionDecision::Reject,
        ));

    body = body.child(actions);

    speech_bubble_frame(
        &format!("{prefix}-perm-{req_id}"),
        SpeechBubbleStyle {
            fill: t.chat.bubble,
            border: t.chat.bubble_line,
            border_width: 1.25,
            padding: if props.compact { 12.0 } else { 15.0 },
            compact: props.compact,
            fill_width: true,
        },
        t,
        body,
    )
}

fn setting_icon(setting: &str) -> DeskIcon {
    match setting {
        "style" | "day_scheme" | "night_scheme" | "widget_theme" => DeskIcon::Appearance,
        "link_phone" | "unlink_phone" => DeskIcon::Phone,
        "language" => DeskIcon::Language,
        "location" | "timezone" => DeskIcon::Location,
        "notifications" | "notifications_here" | "device_notifications_off" => {
            DeskIcon::Notifications
        }
        "avatar" | "avatar_upload" | "sign_out" => DeskIcon::Secretary,
        _ => DeskIcon::Appearance,
    }
}

// ---------------------------------------------------------------------------
// 3. Chat Settings Claim Card
// ---------------------------------------------------------------------------

/// Renders an interactive chat settings card faithful to `assets/web/chat-settings.js`:
/// - Tap confirmation button (`tap: true`) renders ONLY for `link_phone`, `unlink_phone`, and
///   `sign_out` owned by this page once the conversation reply has finished (`Idle`) with a valid
///   non-zero `seq`.
/// - Ordinary settings (`style`, `day_scheme`, `language`, etc.) are claimed automatically with
///   `tap: false` via [`ChatViewState::pending_auto_claims`].
/// - Distinct rendering for `saved`, `used`, `applying`, `failed`, and `stale`/unowned states.
#[allow(clippy::too_many_arguments)]
pub fn setting_claim_card<S, L, E>(
    chat: &ChatViewState,
    detail_chat_id: &str,
    receipt: &ChatActionReceipt,
    from_turn: Option<&str>,
    conversation_finished: bool,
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
    let status =
        chat.resolve_setting_status(detail_chat_id, receipt, from_turn, conversation_finished);
    let title = format_setting_title(receipt, fallback_title, l);

    let (badge_label, badge_tone) = match &status {
        SettingClaimStatus::AwaitingTap => (l.pick("Confirm", "待确认"), BadgeTone::Warning),
        SettingClaimStatus::PendingAutoClaim | SettingClaimStatus::Claiming => {
            (l.pick("Applying…", "应用中…"), BadgeTone::Accent)
        }
        SettingClaimStatus::WaitingForReply => (l.pick("Pending", "等待中"), BadgeTone::Neutral),
        SettingClaimStatus::Claimed(_) => (l.pick("Applied", "已应用"), BadgeTone::Success),
        SettingClaimStatus::UsedElsewhere => (l.pick("Handled", "已处理"), BadgeTone::Neutral),
        SettingClaimStatus::NotChanged => (l.pick("Not changed", "未更改"), BadgeTone::Neutral),
        SettingClaimStatus::Failed(_) => (l.pick("Failed", "失败"), BadgeTone::Danger),
    };

    let special = match &status {
        SettingClaimStatus::Claimed(_) => t.chat.special_added,
        SettingClaimStatus::Failed(_) => t.chat.special_cancelled,
        SettingClaimStatus::AwaitingTap => t.chat.special_question,
        _ => t.chat.special_updated,
    };

    let header = row()
        .key("setting-header")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(9.0)
        .child(special_icon_tile(
            props.assets,
            setting_icon(setting_name),
            special,
            t,
            30.0,
        ))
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
        SettingClaimStatus::AwaitingTap => {
            let btn_label = setting_confirm_button_label(setting_name, receipt.value.as_ref(), l);
            let btn_key = format!("{prefix}-setting-{seq}-claim");
            let chat_id_o = detail_chat_id.to_owned();
            let setting_o = setting_name.to_owned();
            let page_token = chat.page_token.clone();
            let claim_btn = TactileButton::new(&btn_key, &btn_label, t, l)
                .kind(ButtonKind::Primary)
                .reduced_motion(props.reduced_motion)
                .build(move |s: &mut S| {
                    let st = lens(s);
                    let key = (chat_id_o.clone(), seq);
                    if matches!(
                        st.setting_claims.get(&key),
                        Some(SettingClaimStatus::Claiming | SettingClaimStatus::Claimed(_))
                    ) {
                        return;
                    }
                    st.setting_claims.insert(key, SettingClaimStatus::Claiming);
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
        SettingClaimStatus::PendingAutoClaim | SettingClaimStatus::Claiming => {
            body = body.child(
                text(l.pick("Applying this change…", "正在应用更改…"))
                    .font(t.font_caption())
                    .color(t.muted),
            );
        }
        SettingClaimStatus::WaitingForReply => {
            body = body.child(
                text(l.pick(
                    "Will become ready once the reply finishes.",
                    "回复完成后生效。",
                ))
                .font(t.font_caption())
                .color(t.muted)
                .wrap(),
            );
        }
        SettingClaimStatus::Claimed(note) => {
            let trimmed = note.trim();
            let redundant = trimmed.is_empty()
                || trimmed.eq_ignore_ascii_case("Applied on this device.")
                || trimmed.eq_ignore_ascii_case("Done.")
                || trimmed == "已在此设备上应用。"
                || trimmed == "已完成。";
            if !redundant {
                body = body.child(
                    text(tr(l, trimmed))
                        .font(t.font_caption())
                        .color(t.ink)
                        .wrap(),
                );
            }
        }
        SettingClaimStatus::UsedElsewhere => {
            body = body.child(
                text(tr(l, "Handled on the page it was asked from."))
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            );
        }
        SettingClaimStatus::NotChanged => {
            body = body.child(
                text(tr(l, "Not changed. Ask again here, or use the pop-up."))
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            );
        }
        SettingClaimStatus::Failed(err) => {
            body = body.child(
                text(tr(l, err))
                    .font(t.font_caption())
                    .color(t.danger)
                    .wrap(),
            );
        }
    }

    let is_resolved = matches!(
        status,
        SettingClaimStatus::Claimed(_)
            | SettingClaimStatus::UsedElsewhere
            | SettingClaimStatus::NotChanged
    );
    let (card_fill, card_border) = if is_resolved {
        (t.wash.alpha(0.72), t.line)
    } else if matches!(status, SettingClaimStatus::Failed(_)) {
        (t.chat.bubble, t.danger.alpha(0.55))
    } else {
        (t.chat.bubble, t.chat.bubble_line)
    };

    speech_bubble_frame(
        &format!("{prefix}-setting-{seq}"),
        SpeechBubbleStyle {
            fill: card_fill,
            border: card_border,
            border_width: if is_resolved { 1.0 } else { 1.25 },
            padding: if props.compact { 10.0 } else { 12.0 },
            compact: props.compact,
            fill_width: true,
        },
        t,
        body,
    )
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
        format!("{label} → {val_text}")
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
