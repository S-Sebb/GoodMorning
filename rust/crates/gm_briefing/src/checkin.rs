//! Native Rune Evening Check-in & QuestionForm interactive card (`gm_briefing::checkin`).
//!
//! Matches `assets/web/browser.js::nightCheckin` (due verdicts, early/rest-day extras,
//! stale-task `tidy` cleanup step, free-text details) and `assets/web/questions.js`
//! (generic single-select, multi-select, custom free-text, boolean switch, and `when` rules).

use std::collections::BTreeMap;

use gm_core::briefing::CheckinState;
use gm_core::chat::{QuestionField, QuestionOption};
use gm_ui::theme::Theme;
use gm_ui::widgets::{
    Badge, BadgeTone, BentoCard, ButtonKind, FilterPill, SurfaceCard, TactileButton, TactileSwitch,
    TextInputBox,
};
use rune::{El, col, row, text};

use crate::state::{
    BriefingAction, BriefingViewState, CheckinDraft, due_options, field_is_visible, tr, tr_args,
};

/// Renders the interactive Evening Check-in (or generic `QuestionForm`) card.
pub fn render_checkin_card<S: 'static>(
    checkin: &CheckinState,
    state: &BriefingViewState,
    theme: &Theme,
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
        tr(locale, "Evening check-in")
    } else {
        checkin.title.clone()
    };

    let mut stack = col()
        .key("briefing-checkin-card-body")
        .w_full()
        .min_w(0.0)
        .gap(14.0);

    // Optional recovery notice + button
    if let Some(rec_msg) = checkin.recovery.as_deref().filter(|s| !s.trim().is_empty()) {
        let job_id = checkin.job_id.clone();
        let cb = on_action.clone();
        let rec_label = checkin
            .recovery_action
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| tr(locale, "Recover"));
        stack = stack.child(
            SurfaceCard::new(theme)
                .padding(10.0)
                .shadow(false)
                .accent_bar(theme.warning)
                .build_with(
                    row()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(8.0)
                        .child(
                            text(rec_msg)
                                .font(theme.font_body())
                                .color(theme.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                        .child(
                            TactileButton::new("checkin-recover", &rec_label, theme, ui_locale)
                                .kind(ButtonKind::Compact)
                                .reduced_motion(reduced_motion)
                                .build(move |s: &mut S| {
                                    cb(
                                        s,
                                        BriefingAction::Recover {
                                            job_id: job_id.clone(),
                                        },
                                    );
                                }),
                        ),
                )
                .w_full(),
        );
    }

    if draft.submitted {
        stack = stack.child(
            SurfaceCard::new(theme)
                .padding(14.0)
                .shadow(false)
                .accent_bar(theme.success)
                .build_with(
                    col()
                        .w_full()
                        .gap(4.0)
                        .child(
                            text(tr(locale, "Thanks for checking in"))
                                .font(theme.font_heading(ui_locale, 16.0))
                                .color(theme.ink),
                        )
                        .child(
                            text(tr(
                                locale,
                                "Your secretary is writing tonight’s briefing now.",
                            ))
                            .font(theme.font_body())
                            .color(theme.muted)
                            .wrap(),
                        ),
                )
                .w_full(),
        );
    } else if CheckinDraft::is_structured_evening_checkin(checkin) {
        stack = render_structured_evening_body(
            stack,
            checkin,
            draft,
            state,
            theme,
            reduced_motion,
            lens.clone(),
            on_action.clone(),
        );
    } else {
        stack = render_generic_form_body(
            stack,
            checkin,
            draft,
            state,
            theme,
            reduced_motion,
            lens.clone(),
            on_action.clone(),
        );
    }

    BentoCard::new(&title, theme, ui_locale)
        .key("briefing-checkin-card")
        .eyebrow(&tr(locale, "CHECK-IN"))
        .badge(
            if draft.submitted {
                tr(locale, "Saved")
            } else {
                tr(locale, "Waiting for you")
            }
            .as_str(),
            if draft.submitted {
                BadgeTone::Success
            } else {
                BadgeTone::Accent
            },
        )
        .accent_bar(theme.accent)
        .build(stack)
        .w_full()
}

fn ensure_draft<'a>(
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

#[allow(clippy::too_many_arguments)]
fn render_structured_evening_body<S: 'static>(
    mut stack: El,
    checkin: &CheckinState,
    draft: &CheckinDraft,
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let due_items = due_options(checkin);
    let early_field = checkin
        .fields
        .iter()
        .find(|f| f.key == "completed_longterm");
    let tidy_fields: Vec<&QuestionField> = checkin.fields.iter().filter(|f| f.tidy).collect();
    let details_field = checkin.fields.iter().find(|f| f.key == "details");

    // 1. Due today verdicts
    if !due_items.is_empty() {
        let mut due_col = col().w_full().min_w(0.0).gap(8.0).child(
            text(tr(locale, "Due today"))
                .font(theme.font_eyebrow(ui_locale))
                .color(theme.muted),
        );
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

            let buttons = row()
                .items_center()
                .gap(6.0)
                .child(
                    TactileButton::new(
                        &format!("checkin-due-{idx}-done"),
                        &tr(locale, "Done"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Compact)
                    .active(verdict == Some(true))
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let d = ensure_draft(l_yes(s), &ci_yes);
                        d.verdicts.insert(val_yes.clone(), true);
                    }),
                )
                .child(
                    TactileButton::new(
                        &format!("checkin-due-{idx}-not-done"),
                        &tr(locale, "Not done"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Compact)
                    .active(verdict == Some(false))
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let d = ensure_draft(l_no(s), &ci_no);
                        d.verdicts.insert(val_no.clone(), false);
                    }),
                );

            due_col = due_col.child(
                row()
                    .key(format!("checkin-due-row-{idx}"))
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(8.0)
                    .px(10.0)
                    .py(8.0)
                    .fill(theme.field)
                    .border(1.0, theme.line)
                    .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
                    .child(item_info)
                    .child(buttons),
            );
        }
        stack = stack.child(due_col);
    }

    // 2. Early finishes & Rest-day extras (`completed_longterm`)
    if let Some(early) = early_field
        && let Some(opts) = early.options.as_deref()
        && !opts.is_empty()
    {
        let has_rest = opts.iter().any(|o| o.rest);
        let heading = if has_rest {
            tr(locale, "Anything extra today?")
        } else {
            tr(locale, "Anything finished early?")
        };
        let mut early_col = col().w_full().min_w(0.0).gap(8.0).child(
            text(&heading)
                .font(theme.font_eyebrow(ui_locale))
                .color(theme.muted),
        );

        // Group options by `option.group` while preserving order
        let mut group_order: Vec<String> = Vec::new();
        let mut grouped: BTreeMap<String, Vec<(usize, &QuestionOption)>> = BTreeMap::new();
        let fallback_group = tr(locale, "Other tasks");
        for (idx, opt) in opts.iter().enumerate() {
            let gname = opt
                .group
                .as_deref()
                .filter(|g| !g.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| fallback_group.clone());
            if !grouped.contains_key(&gname) {
                group_order.push(gname.clone());
            }
            grouped.entry(gname).or_default().push((idx, opt));
        }

        for gname in group_order {
            let group_items = grouped.remove(&gname).unwrap_or_default();
            let mut pills = row().w_full().flex_wrap().items_center().gap(6.0);
            for (idx, opt) in group_items {
                let checked = draft.early.contains(&opt.value);
                let val = opt.value.clone();
                let ci = checkin.clone();
                let l = lens.clone();
                let pill_el = FilterPill::new(
                    &format!("checkin-early-{idx}"),
                    &opt.label,
                    checked,
                    theme,
                    ui_locale,
                )
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    let d = ensure_draft(l(s), &ci);
                    if !d.early.remove(&val) {
                        d.early.insert(val.clone());
                    }
                });

                if opt.rest {
                    pills = pills.child(
                        row().items_center().gap(4.0).child(pill_el).child(
                            Badge::new(&tr(locale, "Rest day"), theme, ui_locale)
                                .tone(BadgeTone::Accent)
                                .build(),
                        ),
                    );
                } else {
                    pills = pills.child(pill_el);
                }
            }
            early_col = early_col.child(
                col()
                    .w_full()
                    .gap(5.0)
                    .child(text(&gname).font(theme.font_caption()).color(theme.muted))
                    .child(pills),
            );
        }

        stack = stack.child(early_col);
    }

    // 3. Stale-task Tidy-up (`field.tidy == true`)
    if !tidy_fields.is_empty() {
        let mut tidy_col = col()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(
                text(tr(locale, "A quick tidy-up (optional)"))
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted),
            )
            .child(
                text(tr(
                    locale,
                    "These have been open a while. Choose what to do with each, or skip—nothing changes unless you pick.",
                ))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
            );

        for (t_idx, field) in tidy_fields.iter().enumerate() {
            let current = draft.tidy.get(&field.key).map(String::as_str);
            let mut choices = row().w_full().flex_wrap().items_center().gap(6.0);
            for (o_idx, opt) in field.options.as_deref().unwrap_or(&[]).iter().enumerate() {
                let selected = current == Some(opt.value.as_str());
                let fkey = field.key.clone();
                let oval = opt.value.clone();
                let ci = checkin.clone();
                let l = lens.clone();
                choices = choices.child(
                    FilterPill::new(
                        &format!("checkin-tidy-{t_idx}-{o_idx}"),
                        &opt.label,
                        selected,
                        theme,
                        ui_locale,
                    )
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let d = ensure_draft(l(s), &ci);
                        if d.tidy.get(&fkey).map(String::as_str) == Some(oval.as_str()) {
                            d.tidy.remove(&fkey);
                        } else {
                            d.tidy.insert(fkey.clone(), oval.clone());
                        }
                    }),
                );
            }

            let mut item_box = col().w_full().min_w(0.0).gap(6.0).child(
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
            item_box = item_box.child(choices);

            tidy_col = tidy_col.child(
                SurfaceCard::new(theme)
                    .key(&format!("checkin-tidy-card-{t_idx}"))
                    .padding(10.0)
                    .shadow(false)
                    .build_with(item_box)
                    .w_full(),
            );
        }
        stack = stack.child(tidy_col);
    }

    // 4. Free-text details + live summary + Submit button
    let details_title = details_field
        .and_then(|f| f.title.as_deref())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| tr(locale, "Anything else"));
    let details_placeholder = details_field
        .and_then(|f| f.placeholder.as_deref())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| tr(locale, "Add a quick note for tonight’s briefing..."));

    let l_details = lens.clone();
    stack = stack.child(
        TextInputBox::new(
            "checkin-details-input",
            &details_title,
            &details_placeholder,
            &state.checkin_details_edit,
            theme,
        )
        .field_label(&details_title)
        .multiline()
        .build(move |s: &mut S| &mut l_details(s).checkin_details_edit),
    );

    // Live completion summary badge
    let done_count = due_items
        .iter()
        .filter(|o| draft.verdicts.get(&o.value) == Some(&true))
        .count()
        + draft.early.len()
        + tidy_fields
            .iter()
            .filter(|f| draft.tidy.get(&f.key).map(String::as_str) == Some("done"))
            .count();
    let count_str = done_count.to_string();
    let summary_lbl = if done_count > 0 {
        tr_args(locale, "{count} done today", &[("count", &count_str)])
    } else {
        tr(locale, "A quiet day. Thanks for checking in.")
    };

    if let Some(err) = &draft.validation_error {
        stack = stack.child(
            Badge::new(err, theme, ui_locale)
                .tone(BadgeTone::Danger)
                .build(),
        );
    }

    let ci_submit = checkin.clone();
    let l_submit = lens;
    let cb_submit = on_action;
    let submit_row = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(10.0)
        .child(
            text(&summary_lbl)
                .font(theme.font_caption())
                .color(theme.muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            TactileButton::new(
                "checkin-submit",
                &tr(locale, "Save and write my briefing"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                let st = l_submit(s);
                let details_txt = st.checkin_details_edit.text.clone();
                let field_edits = st.checkin_field_edits.clone();
                let d = ensure_draft(st, &ci_submit);
                match d.build_answers(&ci_submit, &details_txt, &field_edits) {
                    Ok(answers) => {
                        d.validation_error = None;
                        d.submitted = true;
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
    checkin: &CheckinState,
    draft: &CheckinDraft,
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();

    for (f_idx, field) in checkin.fields.iter().enumerate() {
        if !field_is_visible(field, draft, &state.checkin_field_edits) {
            continue;
        }
        let field_title = field
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| tr(locale, "Your answer"));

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
            let is_multi =
                field.field_type.as_deref() == Some("multiselect") && field.max_items != Some(1);
            let mut pills = row().w_full().flex_wrap().items_center().gap(6.0);
            for (o_idx, opt) in opts.iter().enumerate() {
                let selected = if is_multi {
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
                let ci = checkin.clone();
                let l = lens.clone();
                pills = pills.child(
                    FilterPill::new(
                        &format!("checkin-field-{f_idx}-opt-{o_idx}"),
                        &opt.label,
                        selected,
                        theme,
                        ui_locale,
                    )
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let d = ensure_draft(l(s), &ci);
                        if is_multi {
                            let set = d.multi_choices.entry(fkey.clone()).or_default();
                            if !set.remove(&oval) {
                                set.insert(oval.clone());
                            }
                        } else {
                            d.single_choices.insert(fkey.clone(), oval.clone());
                        }
                    }),
                );
            }
            field_col = field_col.child(pills);

            if field.custom {
                let placeholder = field
                    .placeholder
                    .as_deref()
                    .unwrap_or("Or write your own answer");
                let empty_edit = rune::TextEdit::new("");
                let edit_ref = state
                    .checkin_field_edits
                    .get(&field.key)
                    .unwrap_or(&empty_edit);
                let fkey = field.key.clone();
                let l = lens.clone();
                field_col = field_col.child(
                    TextInputBox::new(
                        &format!("checkin-custom-{f_idx}"),
                        &field_title,
                        &tr(locale, placeholder),
                        edit_ref,
                        theme,
                    )
                    .build(move |s: &mut S| l(s).checkin_field_edit_mut(&fkey)),
                );
            }
        } else if field.field_type.as_deref() == Some("boolean") {
            let on = draft.bool_choices.get(&field.key).copied().unwrap_or(false);
            let fkey = field.key.clone();
            let ci = checkin.clone();
            let l = lens.clone();
            field_col = field_col.child(
                TactileSwitch::new(&format!("checkin-bool-{f_idx}"), &field_title, on, theme)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let d = ensure_draft(l(s), &ci);
                        let cur = d.bool_choices.get(&fkey).copied().unwrap_or(false);
                        d.bool_choices.insert(fkey.clone(), !cur);
                    }),
            );
        } else {
            let placeholder = field.placeholder.as_deref().unwrap_or("");
            let empty_edit = rune::TextEdit::new("");
            let edit_ref = state
                .checkin_field_edits
                .get(&field.key)
                .unwrap_or(&empty_edit);
            let fkey = field.key.clone();
            let l = lens.clone();
            field_col = field_col.child(
                TextInputBox::new(
                    &format!("checkin-input-{f_idx}"),
                    &field_title,
                    placeholder,
                    edit_ref,
                    theme,
                )
                .build(move |s: &mut S| l(s).checkin_field_edit_mut(&fkey)),
            );
        }

        stack = stack.child(field_col);
    }

    if let Some(err) = &draft.validation_error {
        stack = stack.child(
            Badge::new(err, theme, ui_locale)
                .tone(BadgeTone::Danger)
                .build(),
        );
    }

    let ci_submit = checkin.clone();
    let l_submit = lens;
    let cb_submit = on_action;
    stack.child(
        TactileButton::new(
            "checkin-submit",
            &tr(locale, "Send answer"),
            theme,
            ui_locale,
        )
        .kind(ButtonKind::Primary)
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| {
            let st = l_submit(s);
            let details_txt = st.checkin_details_edit.text.clone();
            let field_edits = st.checkin_field_edits.clone();
            let d = ensure_draft(st, &ci_submit);
            match d.build_answers(&ci_submit, &details_txt, &field_edits) {
                Ok(answers) => {
                    d.validation_error = None;
                    d.submitted = true;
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
    )
}
