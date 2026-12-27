//! Native Rune Evening Check-in, generation-time `job.forms`, and `job.permissions` cards
//! (`gm_briefing::checkin`).
//!
//! Full parity with `assets/web/browser.js::nightCheckin` and `assets/web/questions.js`:
//! - Requires explicit Done/Not done verdicts for every planned due item before saving,
//! - Preserves user-typed details notes across `preflight_<id>_N` refreshes,
//! - Labels the recovery action with `checkin.recovery` (never internal `"refresh"`),
//! - Displays option `description` text across due, early/rest-day, tidy-up, and generic options,
//! - Enforces `Pending` / `Succeeded` / `Failed` submission lifecycle without discarding edits,
//! - Serializes `multiselect` (even with `maxItems == 1`) as JSON arrays and numeric fields as
//!   JSON numbers (omitting blank optional numbers), with mutually-exclusive single-choice + custom
//!   text sharing one effective-value helper with `when` conditional visibility.

use std::collections::BTreeMap;

use gm_core::briefing::CheckinState;
use gm_core::chat::{PermissionDecision, PermissionRequest, QuestionField, QuestionForm};
use gm_ui::assets::AssetRegistry;
use gm_ui::theme::{StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, BentoCard, ButtonKind, FilterPill, PortraitAvatar, ProgressBar,
    SpeechBubbleCard, SpeechTailSide, SurfaceCard, TactileButton, TactileSwitch, TextInputBox,
    attach_flat_notched_frame, attach_notched_frame, disclosure_chevron,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, col, el, row, text, text_input};

use crate::state::{
    BriefingAction, BriefingViewState, CheckinDraft, SubmissionStatus, due_options,
    field_is_visible, is_supported_question_field, tr, tr_args, tr_or,
};

/// Renders the interactive Evening Check-in card (structured or generic).
#[allow(clippy::too_many_arguments)]
pub fn render_checkin_card<S: 'static>(
    checkin: &CheckinState,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();

    let default_draft;
    let draft = match &state.checkin_draft {
        Some(d) if d.form_id == checkin.form_id => d,
        _ => {
            default_draft = CheckinDraft::from_checkin(checkin);
            &default_draft
        }
    };

    let title = if checkin.title.trim().is_empty() {
        tr_or(locale, "Evening check-in", "晚间回顾")
    } else {
        checkin.title.clone()
    };

    let mut stack = col()
        .key("briefing-checkin-card-body")
        .w_full()
        .min_w(0.0)
        .gap(11.0);

    // Cozy opening speech bubble paired with the smiling secretary avatar
    if !matches!(draft.status, SubmissionStatus::Succeeded) {
        let prompt_copy = tr_or(
            locale,
            "How did today feel? Tick off what you finished and I’ll weave it into tonight’s note.",
            "今天过得怎么样？勾一下完成的事项，我来帮你写进今晚的晚报里。",
        );
        let prompt = text(prompt_copy)
            .font(theme.font_commentary(ui_locale))
            .color(theme.ink)
            .wrap();
        if let Some(reg) = assets {
            let bubble = SpeechBubbleCard::new(theme)
                .key("checkin-secretary-bubble")
                .tail_side(SpeechTailSide::Left)
                .pointer_y(14.0)
                .padding(10.0)
                .hug(true)
                .build(prompt);
            let avatar = PortraitAvatar::new(
                reg,
                state.secretary_avatar,
                if is_desktop { 44.0 } else { 38.0 },
                theme,
            )
            .custom_image(state.custom_avatar_profile.as_ref())
            .ring(theme.line)
            .build()
            .a11y_hidden();
            stack = stack.child(
                row()
                    .key("checkin-secretary-intro")
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(10.0)
                    .child(avatar)
                    .child(col().grow(1.0).min_w(0.0).child(bubble)),
            );
        } else {
            stack = stack.child(prompt.w_full().min_w(0.0));
        }
    }

    // Show the task-changed notice only when the server explicitly supplies `checkin.recovery`.
    if let Some(rec_label) = checkin
        .recovery
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let job_id = checkin.job_id.clone();
        let cb = on_action.clone();
        let translated_btn = tr(locale, rec_label);
        let words = text(tr_or(
            locale,
            "Your task list changed since this check-in started.",
            "你的任务列表已更新，可以刷新后再继续。",
        ))
        .font(theme.font_caption())
        .color(theme.ink)
        .wrap();
        let refresh = TactileButton::new("checkin-recover", &translated_btn, theme, ui_locale)
            .kind(ButtonKind::Compact)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                cb(
                    s,
                    BriefingAction::Recover {
                        job_id: job_id.clone(),
                    },
                );
            });
        // A lighter wash than `tint_fill`: this is a hint, not a warning.
        let wash = if theme.is_night { 0.05 } else { 0.12 };
        let (fill, line) = (
            theme.surface.mix(theme.warm, wash),
            theme.surface.mix(theme.warm, wash * 3.0),
        );
        let notice = if is_desktop {
            row().items_center().gap(12.0)
        } else {
            col().gap(9.0)
        }
        .key("checkin-recover-notice")
        .w_full()
        .min_w(0.0);
        let notice = match theme.style {
            StyleKind::Soft => notice
                .px(13.0)
                .py(10.0)
                .fill(fill)
                .border(1.0, line)
                .radius(12.0),
            StyleKind::Pixel => attach_flat_notched_frame(
                notice
                    .px(13.0 + theme.pixel_unit)
                    .py(10.0 + theme.pixel_unit),
                fill,
                line,
                theme.pixel_unit,
            ),
        };
        stack = stack.child(if is_desktop {
            notice
                .child(words.grow(1.0).min_w(0.0))
                .child(refresh.shrink_by(0.0))
        } else {
            // A row keeps the button at its own width, lined up with the words.
            notice
                .child(words.w_full().min_w(0.0))
                .child(row().w_full().child(refresh.min_h(44.0)))
        });
    }

    match &draft.status {
        SubmissionStatus::Succeeded => {
            stack = stack.child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(
                        text(tr_or(locale, "Thanks for checking in", "感谢完成今日回顾"))
                            .font(theme.font_heading(ui_locale, 16.0))
                            .color(theme.ink),
                    )
                    .child(
                        text(tr_or(
                            locale,
                            "Your secretary is writing tonight’s briefing now.",
                            "秘书正在为你撰写今晚的简报。",
                        ))
                        .font(theme.font_body())
                        .color(theme.muted)
                        .wrap(),
                    ),
            );
        }
        _ => {
            if CheckinDraft::is_structured_evening_checkin(&checkin.fields) {
                stack = render_structured_evening_body(
                    stack,
                    checkin,
                    draft,
                    state,
                    theme,
                    is_desktop,
                    reduced_motion,
                    lens.clone(),
                    on_action.clone(),
                );
            } else {
                stack = render_generic_form_body(
                    stack,
                    "checkin",
                    &checkin.job_id,
                    &checkin.form_id,
                    &checkin.fields,
                    draft,
                    &state.checkin_field_edits,
                    true,
                    state,
                    theme,
                    reduced_motion,
                    lens.clone(),
                    on_action.clone(),
                );
            }
        }
    }

    // Cut "Waiting for you" badge and left accent bar! Only show active status badges.
    let status_badge: Option<(String, BadgeTone)> = match &draft.status {
        SubmissionStatus::Succeeded => Some((tr_or(locale, "Saved", "已保存"), BadgeTone::Success)),
        SubmissionStatus::Pending => {
            Some((tr_or(locale, "Saving...", "保存中..."), BadgeTone::Accent))
        }
        SubmissionStatus::Failed(_) => {
            Some((tr_or(locale, "Retry needed", "请重试"), BadgeTone::Danger))
        }
        SubmissionStatus::Idle => None,
    };

    let mut head_row = row().w_full().items_center().gap(8.0).child(
        text(&title)
            .font(theme.font_display(ui_locale, 21.0))
            .color(theme.ink)
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
    );
    if let Some((b_txt, b_tone)) = status_badge {
        head_row = head_row.child(Badge::new(&b_txt, theme, ui_locale).tone(b_tone).build());
    }

    let card_body = col()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(head_row)
        .child(stack);

    SurfaceCard::new(theme)
        .key("briefing-checkin-card")
        .padding(if is_desktop { 20.0 } else { 14.0 })
        .gap(12.0)
        .build_with(card_body)
        .w_full()
}

/// Renders a pending generation-time non-checkin [`QuestionForm`] from `job.forms`.
#[allow(clippy::too_many_arguments)]
pub fn render_job_form_card<S: 'static>(
    job_id: &str,
    form: &QuestionForm,
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let default_draft;
    let draft = match state.job_form_drafts.get(&form.id) {
        Some(d) => d,
        None => {
            default_draft = CheckinDraft::from_question_form(form);
            &default_draft
        }
    };
    let empty_edits = BTreeMap::new();
    let edits = state.job_form_edits.get(&form.id).unwrap_or(&empty_edits);

    let title = form
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty() && *t != "Questions")
        .map(str::to_string)
        .unwrap_or_else(|| tr_or(locale, "A question for you", "有个问题需要你确认"));

    let key_prefix = format!("job-form-{}", form.id);
    let mut stack = col()
        .key(format!("{key_prefix}-body"))
        .w_full()
        .min_w(0.0)
        .gap(12.0);

    if matches!(draft.status, SubmissionStatus::Succeeded) {
        stack = stack.child(
            text(tr_or(
                locale,
                "Answer sent. Your secretary is continuing.",
                "回答已提交，秘书正在继续准备简报。",
            ))
            .font(theme.font_body())
            .color(theme.muted)
            .wrap(),
        );
    } else {
        stack = render_generic_form_body(
            stack,
            &key_prefix,
            job_id,
            &form.id,
            &form.fields,
            draft,
            edits,
            false,
            state,
            theme,
            reduced_motion,
            lens,
            on_action,
        );
    }

    let (badge_txt, badge_tone) = match &draft.status {
        SubmissionStatus::Succeeded => (tr_or(locale, "Sent", "已发送"), BadgeTone::Success),
        SubmissionStatus::Pending => (tr_or(locale, "Sending...", "发送中..."), BadgeTone::Accent),
        SubmissionStatus::Failed(_) => (tr_or(locale, "Failed", "失败"), BadgeTone::Danger),
        SubmissionStatus::Idle => (tr_or(locale, "Question", "问题"), BadgeTone::Accent),
    };

    BentoCard::new(&title, theme, ui_locale)
        .key(&key_prefix)
        .badge(&badge_txt, badge_tone)
        .accent_bar(theme.accent)
        .build(stack)
        .w_full()
}

/// Renders a pending generation-time [`PermissionRequest`] from `job.permissions`.
#[allow(clippy::too_many_arguments)]
pub fn render_permission_card<S: 'static>(
    job_id: &str,
    perm: &PermissionRequest,
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_pending = state.pending_permissions.contains(&perm.id);
    let is_resolved = state.resolved_permissions.contains(&perm.id);

    let key_prefix = format!("job-perm-{}", perm.id);
    let mut body = col()
        .key(format!("{key_prefix}-body"))
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(
            text(&perm.action)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .wrap(),
        );

    for (r_idx, res) in perm.resources.iter().enumerate() {
        body = body.child(
            el().key(format!("{key_prefix}-res-{r_idx}"))
                .w_full()
                .px(10.0)
                .py(7.0)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 8.0 })
                .child(
                    text(res)
                        .font(theme.font_mono(12.5))
                        .color(theme.inline_code_ink)
                        .wrap(),
                ),
        );
    }

    if let Some(err) = state.failed_permissions.get(&perm.id) {
        body = body.child(
            row().w_full().child(
                Badge::new(err, theme, ui_locale)
                    .tone(BadgeTone::Danger)
                    .build(),
            ),
        );
    }

    if is_resolved {
        body = body.child(
            row().w_full().child(
                Badge::new(&tr_or(locale, "Sent", "已处理"), theme, ui_locale)
                    .tone(BadgeTone::Success)
                    .build(),
            ),
        );
    } else {
        let jid_once = job_id.to_string();
        let pid_once = perm.id.clone();
        let l_once = lens.clone();
        let cb_once = on_action.clone();

        let jid_rej = job_id.to_string();
        let pid_rej = perm.id.clone();
        let l_rej = lens;
        let cb_rej = on_action;

        let actions = row()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(8.0)
            .child(
                TactileButton::new(
                    &format!("{key_prefix}-allow"),
                    &tr_or(locale, "Allow once", "允许一次"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Primary)
                .enabled(!is_pending)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    let st = l_once(s);
                    st.failed_permissions.remove(&pid_once);
                    st.pending_permissions.insert(pid_once.clone());
                    cb_once(
                        s,
                        BriefingAction::SubmitPermissionReply {
                            job_id: jid_once.clone(),
                            request_id: pid_once.clone(),
                            decision: PermissionDecision::Once,
                        },
                    );
                }),
            )
            .child(
                TactileButton::new(
                    &format!("{key_prefix}-decline"),
                    &tr_or(locale, "Decline", "拒绝"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Secondary)
                .enabled(!is_pending)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    let st = l_rej(s);
                    st.failed_permissions.remove(&pid_rej);
                    st.pending_permissions.insert(pid_rej.clone());
                    cb_rej(
                        s,
                        BriefingAction::SubmitPermissionReply {
                            job_id: jid_rej.clone(),
                            request_id: pid_rej.clone(),
                            decision: PermissionDecision::Reject,
                        },
                    );
                }),
            );
        body = body.child(actions);
    }

    BentoCard::new(
        &tr_or(locale, "Permission needed", "需要权限确认"),
        theme,
        ui_locale,
    )
    .key(&key_prefix)
    .badge(
        if is_pending {
            tr_or(locale, "Sending...", "发送中...")
        } else {
            tr_or(locale, "Action required", "待确认")
        }
        .as_str(),
        BadgeTone::Warning,
    )
    .accent_bar(theme.warning)
    .build(body)
    .w_full()
}

fn ensure_checkin_draft<'a>(
    state: &'a mut BriefingViewState,
    checkin: &CheckinState,
) -> &'a mut CheckinDraft {
    let needs_init = state
        .checkin_draft
        .as_ref()
        .is_none_or(|d| d.form_id != checkin.form_id);
    if needs_init {
        state.checkin_draft = Some(CheckinDraft::from_checkin(checkin));
    }
    state.checkin_draft.as_mut().expect("initialized above")
}

fn ensure_job_form_draft<'a>(
    state: &'a mut BriefingViewState,
    form_id: &str,
    fields: &[QuestionField],
) -> &'a mut CheckinDraft {
    if !state.job_form_drafts.contains_key(form_id) {
        state.job_form_drafts.insert(
            form_id.to_string(),
            CheckinDraft::from_fields(form_id, fields),
        );
    }
    state
        .job_form_drafts
        .get_mut(form_id)
        .expect("inserted above")
}

#[allow(clippy::too_many_arguments)]
fn render_structured_evening_body<S: 'static>(
    mut stack: El,
    checkin: &CheckinState,
    draft: &CheckinDraft,
    state: &BriefingViewState,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_pending = matches!(draft.status, SubmissionStatus::Pending);
    let due_items = due_options(checkin);
    let early_field = checkin
        .fields
        .iter()
        .find(|f| f.key == "completed_longterm");
    let tidy_fields: Vec<&QuestionField> = checkin.fields.iter().filter(|f| f.tidy).collect();
    let details_field = checkin.fields.iter().find(|f| f.key == "details");

    // 1. Due today verdicts: heading with a gentle progress strip, then one card per task.
    let due_field = checkin.fields.iter().find(|f| f.key == "completed");
    if !due_items.is_empty() {
        let answered_due = due_items
            .iter()
            .filter(|o| draft.verdicts.contains_key(&o.value))
            .count();
        let due_title = due_field
            .and_then(|f| f.title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|t| tr(locale, t))
            .unwrap_or_else(|| tr_or(locale, "Due today", "今日到期"));
        let total = due_items.len();
        let count_txt = match locale {
            gm_core::appearance::Locale::En => format!("{answered_due} of {total} reviewed"),
            gm_core::appearance::Locale::ZhCn => format!("已回顾 {answered_due} / {total}"),
        };
        let progress_lbl = tr_or(locale, "Check-in progress", "回顾进度");
        let mut due_col = col().w_full().min_w(0.0).gap(9.0).child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .child(
                    text(&due_title)
                        .font(theme.font_body_strong())
                        .color(theme.ink),
                )
                .child(
                    ProgressBar::fixed(answered_due as f32 / total as f32, 72.0, theme)
                        .key("checkin-due-progress")
                        .label(&progress_lbl)
                        .height(6.0)
                        .build(),
                )
                .child(
                    text(&count_txt)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .shrink()
                        .min_w(0.0)
                        .wrap(),
                ),
        );
        if let Some(desc) = due_field
            .and_then(|f| f.description.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            due_col = due_col.child(
                text(tr(locale, desc))
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
        }

        for (idx, opt) in due_items.iter().enumerate() {
            let verdict = draft.verdicts.get(&opt.value).copied();
            let val_yes = opt.value.clone();
            let val_no = opt.value.clone();
            let ci_yes = checkin.clone();
            let ci_no = checkin.clone();
            let l_yes = lens.clone();
            let l_no = lens.clone();

            let mut item_info = col().grow(1.0).min_w(0.0).gap(2.0).child(
                text(&opt.label)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .wrap(),
            );
            if let Some(desc) = opt.description.as_deref().filter(|d| !d.trim().is_empty()) {
                item_info = item_info.child(
                    text(desc)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .wrap(),
                );
            }

            let done_lbl = tr_or(locale, "Done", "已完成");
            let done_btn = TactileButton::new(
                &format!("checkin-due-{idx}-done"),
                &if verdict == Some(true) {
                    format!("✓ {done_lbl}")
                } else {
                    done_lbl.clone()
                },
                theme,
                ui_locale,
            )
            .a11y_label(&done_lbl)
            .kind(ButtonKind::Compact)
            .active(verdict == Some(true))
            .enabled(!is_pending)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                let d = ensure_checkin_draft(l_yes(s), &ci_yes);
                d.verdicts.insert(val_yes.clone(), true);
                d.validation_error = None;
            });

            let not_done_btn = TactileButton::new(
                &format!("checkin-due-{idx}-not-done"),
                &tr_or(locale, "Not done", "未完成"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Compact)
            .active(verdict == Some(false))
            .enabled(!is_pending)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                let d = ensure_checkin_draft(l_no(s), &ci_no);
                d.verdicts.insert(val_no.clone(), false);
                d.validation_error = None;
            });

            // Identical until answered; the choice then fills solid and tints its card.
            let (card_fill, card_line) = match verdict {
                Some(true) => (theme.tint_fill(theme.accent), theme.tint_line(theme.accent)),
                Some(false) => (theme.wash, theme.line),
                None => (theme.surface_elevated, theme.line),
            };
            let card = if is_desktop { row() } else { col().min_w(0.0) }
                .key(format!("checkin-due-row-{idx}"))
                .w_full();
            let card = match theme.style {
                StyleKind::Soft => card
                    .px(14.0)
                    .py(11.0)
                    .fill(card_fill)
                    .border(1.0, card_line)
                    .radius(12.0),
                StyleKind::Pixel => attach_flat_notched_frame(
                    card.px(14.0 + theme.pixel_unit).py(11.0 + theme.pixel_unit),
                    card_fill,
                    card_line,
                    theme.pixel_unit,
                ),
            };
            let due_row = if is_desktop {
                card.items_center().gap(12.0).child(item_info).child(
                    row()
                        .items_center()
                        .gap(8.0)
                        .child(done_btn.min_w(86.0))
                        .child(not_done_btn.min_w(86.0)),
                )
            } else {
                card.gap(10.0).child(item_info).child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(done_btn.w(0.0).grow(1.0).min_h(44.0))
                        .child(not_done_btn.w(0.0).grow(1.0).min_h(44.0)),
                )
            };
            due_col = due_col.child(due_row);
        }
        stack = stack.child(due_col);
    }

    // 2. Compact tappable extras chips/rows preserving server field title/description, project
    //    grouping, and option descriptions.
    if let Some(early) = early_field
        && let Some(opts) = early.options.as_deref()
        && !opts.is_empty()
    {
        let heading = early
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|t| tr(locale, t))
            .unwrap_or_else(|| tr_or(locale, "Anything extra?", "有额外完成的内容吗？"));
        let mut early_col = col().w_full().min_w(0.0).gap(6.0).child(
            text(&heading)
                .font(theme.font_eyebrow(ui_locale))
                .color(theme.muted),
        );
        if let Some(desc) = early
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            early_col = early_col.child(
                text(tr(locale, desc))
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
        }

        // Partition by optional project `group`, preserving server order.
        let mut group_order: Vec<Option<&str>> = Vec::new();
        for opt in opts {
            let g = opt
                .group
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if !group_order.contains(&g) {
                group_order.push(g);
            }
        }
        let has_groups = group_order.iter().any(Option::is_some);

        for grp in group_order {
            if has_groups && let Some(g_name) = grp {
                early_col = early_col.child(
                    text(tr(locale, g_name))
                        .font(theme.font_caption())
                        .color(theme.muted),
                );
            }
            let mut chips = row().w_full().min_w(0.0).flex_wrap().gap(6.0);
            let mut extra_descs: Vec<String> = Vec::new();
            for (idx, opt) in opts.iter().enumerate() {
                let opt_grp = opt
                    .group
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if opt_grp != grp {
                    continue;
                }
                let checked = draft.early.contains(&opt.value);
                let val = opt.value.clone();
                let ci = checkin.clone();
                let l = lens.clone();
                let chip_lbl = if opt.rest {
                    format!("{} · {}", opt.label, tr_or(locale, "Rest day", "休息日"))
                } else {
                    opt.label.clone()
                };
                if let Some(d) = opt
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    extra_descs.push(format!("{} — {d}", opt.label));
                }
                chips = chips.child(
                    FilterPill::new(
                        &format!("checkin-early-{idx}"),
                        &chip_lbl,
                        checked,
                        theme,
                        ui_locale,
                    )
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let d = ensure_checkin_draft(l(s), &ci);
                        if !matches!(d.status, SubmissionStatus::Pending) && !d.early.remove(&val) {
                            d.early.insert(val.clone());
                        }
                    }),
                );
            }
            early_col = early_col.child(chips);
            for d in extra_descs {
                early_col =
                    early_col.child(text(d).font(theme.font_caption()).color(theme.muted).wrap());
            }
        }
        stack = stack.child(early_col);
    }

    // 3. Stale-task Tidy-up collapsed behind `"N older task(s) to tidy up ›"` by default!
    if !tidy_fields.is_empty() {
        let count = tidy_fields.len();
        let toggle_lbl = match locale {
            gm_core::appearance::Locale::En => {
                if count == 1 {
                    "1 older task to tidy up".to_string()
                } else {
                    format!("{count} older tasks to tidy up")
                }
            }
            gm_core::appearance::Locale::ZhCn => {
                format!("{count} 项较早任务待整理")
            }
        };
        let open = state.checkin_tidy_open;
        let l_p = lens.clone();
        let l_a = lens.clone();
        let tidy_toggle = row()
            .key("checkin-tidy-toggle")
            .role("button")
            .label(toggle_lbl.clone())
            .expanded(open)
            .focusable(true)
            .w_full()
            .min_h(if is_desktop { 34.0 } else { 44.0 })
            .items_center()
            .gap(6.0)
            .py(4.0)
            .fill(rune::Color::TRANSPARENT)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .focus_ring(2.0, 1.0, theme.focus_ring)
            .on_press(move |s: &mut S| {
                let st = l_p(s);
                st.checkin_tidy_open = !st.checkin_tidy_open;
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    let st = l_a(s);
                    st.checkin_tidy_open = !st.checkin_tidy_open;
                    true
                } else {
                    false
                }
            })
            .child(
                text(&toggle_lbl)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(disclosure_chevron(open, theme));

        let mut tidy_col = col().w_full().min_w(0.0).gap(6.0).child(tidy_toggle);

        if open {
            for (t_idx, field) in tidy_fields.iter().enumerate() {
                let current = draft.tidy.get(&field.key).map(String::as_str);
                let mut choices_row = row().w_full().flex_wrap().items_center().gap(6.0);
                for (o_idx, opt) in field.options.as_deref().unwrap_or(&[]).iter().enumerate() {
                    let selected = current == Some(opt.value.as_str());
                    let fkey = field.key.clone();
                    let oval = opt.value.clone();
                    let ci = checkin.clone();
                    let l = lens.clone();
                    choices_row = choices_row.child(
                        FilterPill::new(
                            &format!("checkin-tidy-{t_idx}-{o_idx}"),
                            &opt.label,
                            selected,
                            theme,
                            ui_locale,
                        )
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| {
                            let d = ensure_checkin_draft(l(s), &ci);
                            if matches!(d.status, SubmissionStatus::Pending) {
                                return;
                            }
                            if d.tidy.get(&fkey).map(String::as_str) == Some(oval.as_str()) {
                                d.tidy.remove(&fkey);
                            } else {
                                d.tidy.insert(fkey.clone(), oval.clone());
                            }
                        }),
                    );
                }

                let mut item_box = col()
                    .key(format!("checkin-tidy-card-{t_idx}"))
                    .w_full()
                    .min_w(0.0)
                    .py(8.0)
                    .gap(5.0)
                    .child(
                        text(field.title.as_deref().unwrap_or(&field.key))
                            .font(theme.font_body_strong())
                            .color(theme.ink)
                            .wrap(),
                    );
                if let Some(desc) = field
                    .description
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                {
                    item_box = item_box.child(
                        text(desc)
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .wrap(),
                    );
                }
                item_box = item_box.child(choices_row);
                for opt in field.options.as_deref().unwrap_or(&[]) {
                    if let Some(opt_desc) = opt
                        .description
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        item_box = item_box.child(
                            text(opt_desc)
                                .font(theme.font_caption())
                                .color(theme.muted)
                                .wrap(),
                        );
                    }
                }
                tidy_col = tidy_col.child(item_box);
            }
        }
        stack = stack.child(tidy_col);
    }

    // 4. Compact 2-line note field (preserving server title & description when present)
    let details_label = details_field
        .and_then(|f| f.title.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|t| tr(locale, t))
        .unwrap_or_else(|| {
            tr_or(
                locale,
                "Note for tonight (optional)",
                "给今晚晚报的补充说明（可选）",
            )
        });
    let details_desc = details_field
        .and_then(|f| f.description.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|d| tr(locale, d));
    let details_placeholder = details_field
        .and_then(|f| f.placeholder.as_deref())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            tr_or(
                locale,
                "Add a quick note for tonight’s briefing...",
                "给今晚的简报留一句补充说明...",
            )
        });

    let l_details = lens.clone();
    let note_input = text_input(&state.checkin_details_edit, theme.font_body())
        .key("checkin-details-input")
        .label(details_label.clone())
        .placeholder(details_placeholder, theme.placeholder)
        .color(theme.ink)
        .no_focus_ring()
        .w_full()
        .min_h(44.0)
        .on_edit(move |s: &mut S| &mut l_details(s).checkin_details_edit);
    let note_frame = match theme.style {
        StyleKind::Soft => row()
            .w_full()
            .min_h(56.0)
            .px(12.0)
            .py(8.0)
            .fill(theme.field)
            .border(1.0, theme.line)
            .radius(theme.control_radius)
            .focus_within_ring(2.0, 1.0, theme.focus_ring)
            .child(note_input),
        StyleKind::Pixel => attach_notched_frame(
            row()
                .w_full()
                .min_h(56.0)
                .px(12.0 + theme.pixel_unit)
                .py(7.0 + theme.pixel_unit),
            theme.field,
            theme.bevel_low,
            theme.field,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            false,
        )
        .focus_within_ring(2.0, 1.0, theme.focus_ring)
        .child(note_input),
    };
    let mut details_block = col().w_full().min_w(0.0).gap(4.0).child(
        text(&details_label)
            .font(theme.font_caption())
            .color(theme.muted),
    );
    if let Some(desc) = details_desc {
        details_block = details_block.child(
            text(desc)
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }
    stack = stack.child(details_block.child(note_frame));

    // Live completion summary — omit premature "A quiet day. Thanks for checking in."!
    let done_count = due_items
        .iter()
        .filter(|o| draft.verdicts.get(&o.value) == Some(&true))
        .count()
        + draft.early.len()
        + tidy_fields
            .iter()
            .filter(|f| draft.tidy.get(&f.key).map(String::as_str) == Some("done"))
            .count();

    if let Some(err) = draft.validation_error.as_deref().or(match &draft.status {
        SubmissionStatus::Failed(msg) => Some(msg.as_str()),
        _ => None,
    }) {
        stack = stack.child(
            text(err)
                .font(theme.font_caption())
                .color(theme.danger)
                .wrap(),
        );
    }

    let ci_submit = checkin.clone();
    let l_submit = lens;
    let cb_submit = on_action;
    let submit_label = if is_pending {
        tr_or(locale, "Saving...", "保存中...")
    } else {
        tr(locale, "Save and write my briefing")
    };
    let mut submit_row = row().w_full().flex_wrap().items_center().gap(10.0);
    if done_count > 0 {
        let count_str = done_count.to_string();
        let summary_lbl = tr_args(locale, "{count} done today", &[("count", &count_str)]);
        submit_row = submit_row.child(
            text(&summary_lbl)
                .font(theme.font_caption())
                .color(theme.muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    }
    submit_row = submit_row.child(
        TactileButton::new("checkin-submit", &submit_label, theme, ui_locale)
            .kind(ButtonKind::Primary)
            .enabled(!is_pending)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                let st = l_submit(s);
                let loc = st.locale;
                let details_txt = st.checkin_details_edit.text.clone();
                let field_edits = st.checkin_field_edits.clone();
                let d = ensure_checkin_draft(st, &ci_submit);
                match d.build_answers(&ci_submit.fields, &details_txt, &field_edits, loc) {
                    Ok(answers) => {
                        d.validation_error = None;
                        d.status = SubmissionStatus::Pending;
                        cb_submit(
                            s,
                            BriefingAction::SubmitCheckin {
                                job_id: ci_submit.job_id.clone(),
                                request_id: ci_submit.form_id.clone(),
                                answers,
                            },
                        );
                    }
                    Err(msg) => {
                        d.validation_error = Some(msg);
                    }
                }
            }),
    );

    stack.child(submit_row)
}

#[allow(clippy::too_many_arguments)]
fn render_generic_form_body<S: 'static>(
    mut stack: El,
    key_prefix: &str,
    job_id: &str,
    form_id: &str,
    fields: &[QuestionField],
    draft: &CheckinDraft,
    edits: &BTreeMap<String, rune::TextEdit>,
    is_checkin: bool,
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_pending = matches!(draft.status, SubmissionStatus::Pending);
    let has_unsupported = draft.has_unsupported_field(fields, edits);

    for (f_idx, field) in fields.iter().enumerate() {
        if !field_is_visible(field, fields, draft, edits) {
            continue;
        }
        let field_title = field
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| tr_or(locale, "Your answer", "你的回答"));

        let mut field_col = col().w_full().min_w(0.0).gap(6.0).child(
            text(&field_title)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .wrap(),
        );
        if let Some(desc) = field
            .description
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            field_col = field_col.child(
                text(desc)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
        }

        if let Some(opts) = field.options.as_deref() {
            let is_multiselect = field.field_type.as_deref() == Some("multiselect");
            let single_ui = !is_multiselect || field.max_items == Some(1);
            let custom_non_empty = field.custom
                && edits
                    .get(&field.key)
                    .is_some_and(|e| !e.text.trim().is_empty());

            let build_custom_box = || {
                let placeholder = field
                    .placeholder
                    .as_deref()
                    .unwrap_or("Or write your own answer");
                let empty_edit = rune::TextEdit::new("");
                let edit_ref = edits.get(&field.key).unwrap_or(&empty_edit);
                let fkey = field.key.clone();
                let fid = form_id.to_string();
                let flds = fields.to_vec();
                let l = lens.clone();
                TextInputBox::new(
                    &format!("{key_prefix}-custom-{f_idx}"),
                    &field_title,
                    &tr_or(locale, placeholder, "或输入你自己的回答"),
                    edit_ref,
                    theme,
                )
                .build(move |s: &mut S| {
                    let st = l(s);
                    // When editing custom text in single-choice UI, clear preset selection
                    // unless submission is already in flight.
                    if single_ui {
                        if is_checkin {
                            if let Some(d) = st.checkin_draft.as_mut()
                                && !matches!(d.status, SubmissionStatus::Pending)
                            {
                                d.single_choices.remove(&fkey);
                                d.multi_choices.remove(&fkey);
                            }
                        } else {
                            let d = ensure_job_form_draft(st, &fid, &flds);
                            if !matches!(d.status, SubmissionStatus::Pending) {
                                d.single_choices.remove(&fkey);
                                d.multi_choices.remove(&fkey);
                            }
                        }
                    }
                    if is_checkin {
                        st.checkin_field_edit_mut(&fkey)
                    } else {
                        st.job_form_edit_mut(&fid, &fkey)
                    }
                })
            };

            if field.custom && field.custom_first {
                field_col = field_col.child(build_custom_box());
            }

            let mut pills_col = col().w_full().min_w(0.0).gap(6.0);
            for (o_idx, opt) in opts.iter().enumerate() {
                let selected = if single_ui && custom_non_empty {
                    false
                } else if is_multiselect {
                    draft
                        .multi_choices
                        .get(&field.key)
                        .is_some_and(|set| set.contains(&opt.value))
                } else {
                    draft.single_choices.get(&field.key).map(String::as_str)
                        == Some(opt.value.as_str())
                };
                let fkey = field.key.clone();
                let oval = opt.value.clone();
                let fid = form_id.to_string();
                let flds = fields.to_vec();
                let l = lens.clone();

                let mut opt_row = row().w_full().flex_wrap().items_center().gap(8.0).child(
                    FilterPill::new(
                        &format!("{key_prefix}-field-{f_idx}-opt-{o_idx}"),
                        &opt.label,
                        selected,
                        theme,
                        ui_locale,
                    )
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let st = l(s);
                        let is_pending = if is_checkin {
                            st.checkin_draft
                                .as_ref()
                                .is_some_and(|d| matches!(d.status, SubmissionStatus::Pending))
                        } else {
                            st.job_form_drafts
                                .get(&fid)
                                .is_some_and(|d| matches!(d.status, SubmissionStatus::Pending))
                        };
                        if is_pending {
                            return;
                        }
                        // In single-choice UI, selecting a preset clears any custom text
                        if single_ui {
                            if is_checkin {
                                if let Some(ed) = st.checkin_field_edits.get_mut(&fkey) {
                                    *ed = rune::TextEdit::new("");
                                }
                            } else if let Some(map) = st.job_form_edits.get_mut(&fid)
                                && let Some(ed) = map.get_mut(&fkey)
                            {
                                *ed = rune::TextEdit::new("");
                            }
                        }
                        let d = if is_checkin {
                            if st.checkin_draft.is_none() {
                                st.checkin_draft = Some(CheckinDraft::from_fields(&fid, &flds));
                            }
                            st.checkin_draft.as_mut().expect("initialized")
                        } else {
                            ensure_job_form_draft(st, &fid, &flds)
                        };
                        if is_multiselect {
                            let set = d.multi_choices.entry(fkey.clone()).or_default();
                            if single_ui {
                                let was = set.contains(&oval);
                                set.clear();
                                if !was {
                                    set.insert(oval.clone());
                                }
                            } else if !set.remove(&oval) {
                                set.insert(oval.clone());
                            }
                        } else {
                            d.single_choices.insert(fkey.clone(), oval.clone());
                        }
                        d.validation_error = None;
                    }),
                );
                if let Some(desc) = opt.description.as_deref().filter(|d| !d.trim().is_empty()) {
                    opt_row = opt_row.child(
                        text(desc)
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    );
                }
                pills_col = pills_col.child(opt_row);
            }
            field_col = field_col.child(pills_col);

            if field.custom && !field.custom_first {
                field_col = field_col.child(build_custom_box());
            }
        } else if field.field_type.as_deref() == Some("boolean") {
            let on = draft.bool_choices.get(&field.key).copied().unwrap_or(false);
            let fkey = field.key.clone();
            let fid = form_id.to_string();
            let flds = fields.to_vec();
            let l = lens.clone();
            field_col = field_col.child(
                TactileSwitch::new(
                    &format!("{key_prefix}-bool-{f_idx}"),
                    &field_title,
                    on,
                    theme,
                )
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    let st = l(s);
                    let d = if is_checkin {
                        if st.checkin_draft.is_none() {
                            st.checkin_draft = Some(CheckinDraft::from_fields(&fid, &flds));
                        }
                        st.checkin_draft.as_mut().expect("initialized")
                    } else {
                        ensure_job_form_draft(st, &fid, &flds)
                    };
                    if !matches!(d.status, SubmissionStatus::Pending) {
                        let cur = d.bool_choices.get(&fkey).copied().unwrap_or(false);
                        d.bool_choices.insert(fkey.clone(), !cur);
                    }
                }),
            );
        } else if is_supported_question_field(field) {
            let placeholder = field.placeholder.as_deref().unwrap_or("");
            let empty_edit = rune::TextEdit::new("");
            let edit_ref = edits.get(&field.key).unwrap_or(&empty_edit);
            let fkey = field.key.clone();
            let fid = form_id.to_string();
            let l = lens.clone();
            let input_key = format!("{key_prefix}-input-{f_idx}");
            let mut input_box =
                TextInputBox::new(&input_key, &field_title, placeholder, edit_ref, theme);
            if field.field_type.as_deref() == Some("string") && field.format.is_none() {
                input_box = input_box.multiline();
            }
            field_col = field_col.child(input_box.build(move |s: &mut S| {
                if is_checkin {
                    l(s).checkin_field_edit_mut(&fkey)
                } else {
                    l(s).job_form_edit_mut(&fid, &fkey)
                }
            }));
        } else {
            field_col = field_col.child(
                row().w_full().child(
                    Badge::new(
                        &tr_or(
                            locale,
                            "This question needs your administrator’s help. Your answers remain unchanged.",
                            "此问题需要管理员协助处理，你的回答保持不变。",
                        ),
                        theme,
                        ui_locale,
                    )
                    .tone(BadgeTone::Warning)
                    .build(),
                ),
            );
        }

        stack = stack.child(field_col);
    }

    if let Some(err) = draft.validation_error.as_deref().or(match &draft.status {
        SubmissionStatus::Failed(msg) => Some(msg.as_str()),
        _ => None,
    }) {
        stack = stack.child(
            row().w_full().child(
                Badge::new(err, theme, ui_locale)
                    .tone(BadgeTone::Danger)
                    .build(),
            ),
        );
    }

    let jid = job_id.to_string();
    let fid = form_id.to_string();
    let flds = fields.to_vec();
    let l_submit = lens;
    let cb_submit = on_action;
    let submit_lbl = if is_pending {
        tr_or(locale, "Sending...", "发送中...")
    } else {
        tr_or(locale, "Send answer", "提交回答")
    };

    stack.child(
        row().w_full().child(
            TactileButton::new(
                &format!("{key_prefix}-submit"),
                &submit_lbl,
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .enabled(!is_pending && !has_unsupported)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                let st = l_submit(s);
                let loc = st.locale;
                let details_txt = st.checkin_details_edit.text.clone();
                let edits_snapshot = if is_checkin {
                    st.checkin_field_edits.clone()
                } else {
                    st.job_form_edits.get(&fid).cloned().unwrap_or_default()
                };
                let d = if is_checkin {
                    if st.checkin_draft.is_none() {
                        st.checkin_draft = Some(CheckinDraft::from_fields(&fid, &flds));
                    }
                    st.checkin_draft.as_mut().expect("initialized")
                } else {
                    ensure_job_form_draft(st, &fid, &flds)
                };
                match d.build_answers(&flds, &details_txt, &edits_snapshot, loc) {
                    Ok(answers) => {
                        d.validation_error = None;
                        d.status = SubmissionStatus::Pending;
                        let action = if is_checkin {
                            BriefingAction::SubmitCheckin {
                                job_id: jid.clone(),
                                request_id: fid.clone(),
                                answers,
                            }
                        } else {
                            BriefingAction::SubmitForm {
                                job_id: jid.clone(),
                                request_id: fid.clone(),
                                answers,
                            }
                        };
                        cb_submit(s, action);
                    }
                    Err(msg) => {
                        d.validation_error = Some(msg);
                    }
                }
            }),
        ),
    )
}
