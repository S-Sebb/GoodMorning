//! Native Rune Evening Check-in, generation-time `job.forms`, and `job.permissions` cards
//! (`gm_briefing::checkin`).
//!
//! Full parity with `assets/web/browser.js::nightCheckin` and `assets/web/questions.js`:
//! - A launcher card on the page opens a step-by-step pop-up (it also opens itself once per form),
//! - Requires explicit Done/Not done verdicts for every planned due item before saving,
//! - Preserves user-typed details notes across `preflight_<id>_N` refreshes,
//! - Labels the recovery action with `checkin.recovery` (never internal `"refresh"`),
//! - Displays option `description` text across due, early/rest-day, tidy-up, and generic options,
//! - Enforces `Pending` / `Succeeded` / `Failed` submission lifecycle without discarding edits,
//! - Serializes `multiselect` (even with `maxItems == 1`) as JSON arrays and numeric fields as
//!   JSON numbers (omitting blank optional numbers), with mutually-exclusive single-choice + custom
//!   text sharing one effective-value helper with `when` conditional visibility.

use std::collections::BTreeMap;
use std::rc::Rc;

use gm_core::appearance::Locale;
use gm_core::briefing::CheckinState;
use gm_core::chat::{
    PermissionDecision, PermissionRequest, QuestionField, QuestionForm, QuestionOption,
};
use gm_ui::assets::AssetRegistry;
use gm_ui::theme::{StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, BentoCard, ButtonKind, DrawerSheet, FilterPill, PortraitAvatar,
    TactileButton, TactileSwitch, TaskCheckMarker, TaskMarkerStatus, TextInputBox,
    attach_flat_notched_frame, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{
    Color, Cursor, El, Key, KeyEvent, Shape, TextStyle, Tx, canvas_with, col, el, row, text,
};

use crate::state::{
    BriefingAction, BriefingViewState, CheckinDraft, CheckinStep, SubmissionStatus, checkin_steps,
    due_options, field_is_visible, is_supported_question_field, tr, tr_args, tr_or,
};
use crate::view::DESKTOP_BREAKPOINT;

/// Reading width of the launcher card and the pop-up.
const CHECKIN_MAX_W: f32 = 640.0;
const CHECKIN_MODAL_MAX_H: f32 = 820.0;

/// Page card that says the secretary is waiting and (re)opens the check-in pop-up.
#[allow(clippy::too_many_arguments)]
pub fn render_checkin_launcher<S: 'static>(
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
    let status = state.checkin_draft.as_ref().map(|d| &d.status);
    let saved = status == Some(&SubmissionStatus::Succeeded);
    let (heading, lead) = if saved {
        (
            tr_or(locale, "Thanks for checking in", "谢谢你的回顾"),
            tr(locale, "Your secretary is writing tonight’s briefing now."),
        )
    } else {
        (
            tr_or(locale, "Your secretary is waiting for you", "秘书正在等你"),
            tr(
                locale,
                "Answer a few quick questions about today, then your secretary writes your briefing.",
            ),
        )
    };

    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(
            text(heading)
                .font(theme.font_display(ui_locale, if is_desktop { 23.0 } else { 20.0 }))
                .color(theme.ink)
                .wrap(),
        )
        .child(text(lead).font(theme.font_body()).color(theme.muted).wrap());
    let mut intro = row().w_full().min_w(0.0).items_center().gap(14.0);
    if let Some(reg) = assets {
        intro = intro.child(checkin_portrait(state, reg, 52.0, theme));
    }
    let mut body = col()
        .w_full()
        .min_w(0.0)
        .gap(14.0)
        .child(intro.child(words));

    if !saved {
        if let Some(SubmissionStatus::Failed(message)) = status {
            body = body.child(checkin_error(message, theme));
        }
        let closed_before = state
            .checkin_seen_forms
            .get(&checkin.form_id)
            .copied()
            .unwrap_or(false);
        let label = if closed_before {
            tr(locale, "Continue check-in")
        } else {
            tr(locale, "Start check-in")
        };
        let l_open = lens;
        let open = TactileButton::new("checkin-open-modal", &label, theme, ui_locale)
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| l_open(s).open_checkin_modal())
            .min_h(46.0);
        body = body.child(if is_desktop {
            row().w_full().child(open)
        } else {
            row().w_full().child(open.grow(1.0))
        });
        if let Some(refresh) = checkin_refresh_button(
            "checkin-recover",
            checkin,
            state,
            theme,
            reduced_motion,
            on_action,
        ) {
            let words = text(tr_or(
                locale,
                "Changed your tasks since this opened? Refresh the list first.",
                "之后又改过任务？先刷新一下列表。",
            ))
            .font(theme.font_caption())
            .color(theme.ink)
            .wrap();
            let notice = if is_desktop {
                row()
                    .items_center()
                    .gap(12.0)
                    .child(words.grow(1.0).min_w(0.0))
                    .child(refresh.shrink_by(0.0))
            } else {
                // A row keeps the button at its own width, lined up with the words.
                col()
                    .gap(9.0)
                    .child(words.w_full().min_w(0.0))
                    .child(row().w_full().child(refresh.min_h(44.0)))
            };
            body = body.child(
                checkin_panel(notice, theme.wash, theme.wash, 13.0, 10.0, theme)
                    .key("checkin-recover-notice"),
            );
        }
    }

    // Under the open pop-up the bright edge would read as a second outline around it.
    let edge = if state.is_checkin_modal_visible() {
        theme.line
    } else {
        theme.accent
    };
    let pad = if is_desktop { 22.0 } else { 16.0 };
    let card = match theme.style {
        StyleKind::Soft => col()
            .padding(pad)
            .fill(theme.surface_elevated)
            .border(1.5, edge)
            .radius(theme.card_radius)
            .box_shadow(theme.card_shadow()),
        StyleKind::Pixel => attach_notched_frame(
            col().padding(pad + theme.pixel_unit),
            theme.surface_elevated,
            edge,
            edge,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            true,
        ),
    };
    card.key("checkin-launcher")
        .w_full()
        .min_w(0.0)
        .max_w(CHECKIN_MAX_W)
        .child(body)
}

/// The evening check-in pop-up over a dimmed page, or `None` when there is nothing to show.
fn checkin_modal_title(locale: Locale, checkin: Option<&CheckinState>) -> String {
    let raw = checkin.map(|c| c.title.trim()).unwrap_or("");
    if raw.is_empty() || raw.eq_ignore_ascii_case("Evening check-in") {
        tr_or(locale, "Evening check-in", "晚间回顾")
    } else {
        tr(locale, raw)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_checkin_modal<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    viewport_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> Option<El> {
    if !state.is_checkin_modal_visible() {
        return None;
    }
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_desktop = viewport_w >= DESKTOP_BREAKPOINT;
    let checkin = state.active_checkin();
    let title = checkin_modal_title(locale, checkin);

    let page = match (state.checkin_thanks, checkin) {
        (None, Some(checkin)) => {
            let default_draft;
            let draft = match &state.checkin_draft {
                Some(d) if d.form_id == checkin.form_id => d,
                _ => {
                    default_draft = CheckinDraft::from_checkin(checkin);
                    &default_draft
                }
            };
            if CheckinDraft::is_structured_evening_checkin(&checkin.fields) {
                CheckinPages {
                    checkin: Rc::new(checkin.clone()),
                    draft,
                    state,
                    theme,
                    is_desktop,
                    reduced_motion,
                    lens: lens.clone(),
                    on_action,
                }
                .build()
            } else {
                CheckinPage {
                    key: "checkin-page-form",
                    body: render_generic_form_body(
                        col().w_full().min_w(0.0).gap(14.0),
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
                        on_action,
                    ),
                    footer: None,
                }
            }
        }
        (total, _) => {
            let l_done = lens.clone();
            CheckinPage {
                key: "checkin-page-thanks",
                body: render_checkin_thanks(
                    total.unwrap_or(0),
                    state,
                    theme,
                    reduced_motion,
                    move |s: &mut S| l_done(s).close_checkin_modal(),
                ),
                footer: None,
            }
        }
    };

    // Room for focus rings, which the scrolling body would otherwise clip.
    let body = el().w_full().min_w(0.0).padding(3.0).child(page.body);
    let mut sheet = DrawerSheet::new("checkin-modal", &title, theme, ui_locale)
        .max_w(CHECKIN_MAX_W)
        .max_h(CHECKIN_MODAL_MAX_H)
        .centered(is_desktop)
        .close_key("checkin-close-modal")
        .body_key(page.key)
        .edge_fade(18.0)
        .focus_return("checkin-open-modal")
        .reduced_motion(reduced_motion);
    if let Some(reg) = assets {
        sheet = sheet.leading(checkin_portrait(state, reg, 44.0, theme));
    }
    if let Some(footer) = page.footer {
        sheet = sheet.footer(footer);
    }
    Some(sheet.build(move |s: &mut S| lens(s).close_checkin_modal(), body))
}

/// One page of the pop-up; the footer stays in view while the body scrolls.
struct CheckinPage {
    key: &'static str,
    body: El,
    footer: Option<El>,
}

/// Builds the pages of the structured check-in (`browser.js::nightCheckin`).
struct CheckinPages<'a, L, A> {
    checkin: Rc<CheckinState>,
    draft: &'a CheckinDraft,
    state: &'a BriefingViewState,
    theme: &'a Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: L,
    on_action: A,
}

impl<L, A> CheckinPages<'_, L, A> {
    fn build<S: 'static>(self) -> CheckinPage
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
        A: Fn(&mut S, BriefingAction) + Clone + 'static,
    {
        let step = self.draft.current_step(&self.checkin.fields);
        let (key, content, footer) = match step {
            CheckinStep::Due => {
                let (content, footer) = self.due_page::<S>();
                ("checkin-page-due", content, footer)
            }
            CheckinStep::Early => {
                let (content, footer) = self.early_page::<S>();
                ("checkin-page-early", content, Some(footer))
            }
            CheckinStep::Tidy => {
                let (content, footer) = self.tidy_page::<S>();
                ("checkin-page-tidy", content, Some(footer))
            }
            CheckinStep::Details => {
                let (content, footer) = self.details_page::<S>();
                ("checkin-page-details", content, Some(footer))
            }
        };
        CheckinPage {
            key,
            body: col()
                .w_full()
                .min_w(0.0)
                .gap(16.0)
                .children(self.step_tabs(step))
                .child(content.w_full().min_w(0.0)),
            footer,
        }
    }

    fn field(&self, key: &str) -> Option<&QuestionField> {
        self.checkin.fields.iter().find(|f| f.key == key)
    }

    fn early_options(&self) -> &[QuestionOption] {
        self.field("completed_longterm")
            .and_then(|f| f.options.as_deref())
            .unwrap_or(&[])
    }

    /// Custom schedules on a rest day join the optional list, which then covers more than early
    /// finishes.
    fn has_extras(&self) -> bool {
        self.early_options().iter().any(|o| o.rest)
    }

    fn is_pending(&self) -> bool {
        self.draft.status == SubmissionStatus::Pending
    }

    /// Click handler that edits the draft, unless its answers are already on their way.
    fn edit<S: 'static>(
        &self,
        change: impl Fn(&mut CheckinDraft, &CheckinState) + Clone + 'static,
    ) -> impl Fn(&mut S) + Clone + 'static
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        let lens = self.lens.clone();
        let checkin = self.checkin.clone();
        move |s: &mut S| {
            let draft = ensure_checkin_draft(lens(s), &checkin);
            if draft.status != SubmissionStatus::Pending {
                change(draft, &checkin);
            }
        }
    }

    fn lead(&self, words: String) -> El {
        text(words)
            .font(self.theme.font_body())
            .color(self.theme.muted)
            .wrap()
    }

    fn title_and_lead(&self, title: String, lead: Option<String>) -> El {
        col()
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(
                text(title)
                    .font(self.theme.font_heading(self.state.ui_locale(), 18.0))
                    .color(self.theme.ink)
                    .wrap(),
            )
            .children(lead.map(|l| self.lead(l)))
    }

    /// `1 · Due today`, `2 · Extras`, ... with a colored edge on the pages reached so far.
    fn step_tabs(&self, current: CheckinStep) -> Option<El> {
        let theme = self.theme;
        let locale = self.state.locale;
        let steps = checkin_steps(&self.checkin.fields);
        if steps.len() < 2 {
            return None;
        }
        let at = steps.iter().position(|s| *s == current).unwrap_or(0);
        let mut tabs = el()
            .key("checkin-steps")
            .role("list")
            .label(tr_or(locale, "Check-in progress", "回顾进度"))
            .w_full()
            .min_w(0.0)
            .equal_columns(steps.len())
            .gap(6.0);
        let mut current_name = None;
        for (idx, step) in steps.into_iter().enumerate() {
            let name = tr(
                locale,
                match step {
                    CheckinStep::Due => "Due today",
                    CheckinStep::Early if self.has_extras() => "Extras",
                    CheckinStep::Early => "Finished early?",
                    CheckinStep::Tidy => "Tidy-up",
                    CheckinStep::Details => "Anything else",
                },
            );
            let (bar, ink, font) = match idx.cmp(&at) {
                std::cmp::Ordering::Less => (
                    theme.line.mix(theme.accent, 0.55),
                    theme.muted,
                    theme.font_caption(),
                ),
                std::cmp::Ordering::Equal => (
                    theme.accent,
                    theme.ink,
                    TextStyle {
                        weight: 650.0,
                        ..theme.font_caption()
                    },
                ),
                std::cmp::Ordering::Greater => (theme.line, theme.muted, theme.font_caption()),
            };
            let mut tab = col()
                .key(format!("checkin-step-{idx}"))
                .role("listitem")
                .min_w(0.0)
                .gap(7.0)
                .child(
                    el().a11y_hidden()
                        .w_full()
                        .h(3.0)
                        .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                        .fill(bar),
                );
            let name = format!("{} · {name}", idx + 1);
            if self.is_desktop {
                tab = tab.child(text(name).font(font).color(ink).wrap());
            } else {
                // Four names side by side would break into three lines each on a phone, so only
                // the current one is written out, below the bars.
                tab = tab.label(name.clone());
                if idx == at {
                    current_name = Some(text(name).font(font).color(ink).wrap());
                }
            }
            if idx == at {
                tab = tab.a11y_selected(true);
            }
            tabs = tabs.child(tab);
        }
        Some(
            col()
                .w_full()
                .min_w(0.0)
                .gap(7.0)
                .child(tabs)
                .children(current_name.map(El::a11y_hidden)),
        )
    }

    fn back_button<S: 'static>(&self) -> El
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        if self.draft.step == 0 {
            return el().a11y_hidden();
        }
        TactileButton::new(
            "checkin-back",
            &tr(self.state.locale, "Back"),
            self.theme,
            self.state.ui_locale(),
        )
        .kind(ButtonKind::Secondary)
        .enabled(!self.is_pending())
        .reduced_motion(self.reduced_motion)
        .build(self.edit::<S>(|d, _| d.previous_step()))
        .min_h(44.0)
    }

    fn next_button<S: 'static>(&self) -> El
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        self.next_button_labeled(&tr(self.state.locale, "Next"))
    }

    fn next_button_labeled<S: 'static>(&self, label: &str) -> El
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        TactileButton::new("checkin-next", label, self.theme, self.state.ui_locale())
            .kind(ButtonKind::Primary)
            .reduced_motion(self.reduced_motion)
            .build(self.edit::<S>(|d, c| d.next_step(&c.fields)))
            .min_h(44.0)
            .min_w(96.0)
    }

    fn footer(&self, back: El, middle: Option<String>, forward: El) -> El {
        let middle = middle.map(|words| {
            el().center().min_w(0.0).child(
                text(words)
                    .key("checkin-count")
                    .shrink()
                    .min_w(0.0)
                    .font(self.theme.font_caption())
                    .color(self.theme.muted)
                    .wrap(),
            )
        });
        // A phone has no room for the words between the buttons, so they go above.
        let (above, between) = if self.is_desktop {
            (None, middle)
        } else {
            (middle, None)
        };
        let buttons = row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(12.0)
            .child(back.shrink_by(0.0))
            .child(
                between
                    .unwrap_or_else(|| el().a11y_hidden())
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(forward);
        col()
            .key("checkin-footer")
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .pt(2.0)
            .children(above.map(|words| words.w_full().min_w(0.0)))
            .child(buttons)
    }

    // -- Due today: one task at a time ------------------------------------------------------

    fn due_page<S: 'static>(&self) -> (El, Option<El>)
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        let theme = self.theme;
        let locale = self.state.locale;
        let ui_locale = self.state.ui_locale();
        let items = due_options(&self.checkin);
        let index = self.draft.index.min(items.len().saturating_sub(1));
        let item = items[index];
        let verdict = self.draft.verdicts.get(&item.value).copied();
        let total = items.len().to_string();

        let has_earlier = !self.checkin.already_done.is_empty();
        let lead = match (items.len(), has_earlier) {
            (1, true) => tr(
                locale,
                "One thing left to check for today. Did you get it done?",
            ),
            (_, true) => tr_args(
                locale,
                "{count} things left to check for today. Did you get each one done?",
                &[("count", &total)],
            ),
            (1, false) => tr(
                locale,
                "One thing was planned for today. Did you get it done?",
            ),
            (_, false) => tr_args(
                locale,
                "{count} things were planned for today. Did you get each one done?",
                &[("count", &total)],
            ),
        };

        let mut card = col().w_full().min_w(0.0).gap(4.0);
        if items.len() > 1 {
            card = card.child(
                text(tr_args(
                    locale,
                    "{index} of {total}",
                    &[("index", &(index + 1).to_string()), ("total", &total)],
                ))
                .font(theme.font_eyebrow(ui_locale))
                .color(theme.muted),
            );
        }
        card = card.child(
            text(&item.label)
                .key("checkin-due-title")
                .font(theme.font_heading(ui_locale, if self.is_desktop { 22.0 } else { 19.0 }))
                .color(theme.ink)
                .wrap(),
        );
        if let Some(desc) = item.description.as_deref().filter(|d| !d.trim().is_empty()) {
            card = card.child(self.lead(desc.to_string()));
        }
        card = card.child(
            row()
                .w_full()
                .min_w(0.0)
                .pt(12.0)
                .gap(10.0)
                .child(self.verdict_button::<S>(index, verdict, false))
                .child(self.verdict_button::<S>(index, verdict, true)),
        );

        let mut page = col()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(self.lead(lead));
        if !self.checkin.already_done.is_empty() {
            let count_str = self.checkin.already_done.len().to_string();
            let pill = row()
                .key("checkin-already-done")
                .items_center()
                .gap(6.0)
                .px(12.0)
                .py(5.0)
                .fill(theme.wash)
                .border(1.0, theme.line.mix(theme.accent, 0.30))
                .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                .child(text("✓").font(theme.font_caption()).color(theme.accent))
                .child(
                    text(tr_args(
                        locale,
                        "{count} already done today",
                        &[("count", &count_str)],
                    ))
                    .shrink()
                    .min_w(0.0)
                    .font(theme.font_caption())
                    .color(theme.ink)
                    .wrap(),
                );
            page = page.child(row().w_full().min_w(0.0).child(pill));
        }
        page = page.child(
            checkin_panel(
                card,
                theme.wash,
                theme.wash.mix(theme.accent, 0.35),
                20.0,
                18.0,
                theme,
            )
            .key("checkin-due-card"),
        );
        if let Some(message) = self.draft.validation_error.as_deref() {
            page = page.child(checkin_error(message, theme));
        }

        let mut answered = col().w_full().min_w(0.0).gap(6.0);
        for (idx, other) in items.iter().enumerate() {
            let Some(done) = self.draft.verdicts.get(&other.value).copied() else {
                continue;
            };
            if idx == index {
                continue;
            }
            let state_words = tr(locale, if done { "Done" } else { "Not done" });
            let chip = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .child(
                    el().w(16.0).center().child(
                        text(if done { "✓" } else { "–" })
                            .font(theme.font_body_strong())
                            .color(if done { theme.accent } else { theme.muted }),
                    ),
                )
                .child(
                    text(&other.label)
                        .font(theme.font_body())
                        .color(if done { theme.ink } else { theme.muted })
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                );
            answered = answered.child(pressable(
                checkin_panel(chip, theme.wash, theme.wash, 12.0, 8.0, theme)
                    .key(format!("checkin-answered-{idx}"))
                    .role("button")
                    .label(format!("{} · {state_words}", other.label)),
                theme,
                self.edit::<S>(move |d, _| d.index = idx),
            ));
        }
        page = page.child(answered);

        // Y / N answer from anywhere on this page (there is no text field on it).
        let keys = self.lens.clone();
        let checkin = self.checkin.clone();
        let page = page.key_layer(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let Key::Text(typed) = &ev.key else {
                return false;
            };
            if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd {
                return false;
            }
            let done = match typed.as_str() {
                "y" | "Y" => true,
                "n" | "N" => false,
                _ => return false,
            };
            // Holding the key must not answer the tasks behind this one.
            if !tx.key_repeat() {
                let draft = ensure_checkin_draft(keys(s), &checkin);
                if draft.status != SubmissionStatus::Pending {
                    draft.answer_due(&checkin.fields, done);
                }
            }
            true
        });

        // Answers move the page along; Next only helps when coming back to look again.
        let all_answered = self.draft.first_unanswered(&self.checkin.fields).is_none();
        let footer = all_answered
            .then(|| self.footer(self.back_button::<S>(), None, self.next_button::<S>()));
        (page, footer)
    }

    fn verdict_button<S: 'static>(&self, index: usize, verdict: Option<bool>, done: bool) -> El
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        let theme = self.theme;
        let chosen = verdict == Some(done);
        let label = tr(self.state.locale, if done { "Done" } else { "Not done" });
        let shown = match (chosen, done) {
            (true, true) => format!("✓ {label}"),
            (true, false) => format!("– {label}"),
            _ => label.clone(),
        };
        let prominent = if verdict.is_some() { chosen } else { done };
        let answer = self.edit::<S>(move |d, c| d.answer_due(&c.fields, done));
        let press = answer.clone();
        let button = TactileButton::new(
            if done {
                "checkin-due-done"
            } else {
                "checkin-due-not-done"
            },
            &shown,
            theme,
            self.state.ui_locale(),
        )
        .a11y_label(&label)
        .kind(if prominent {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        })
        .reduced_motion(self.reduced_motion)
        .build(answer)
        // The next task takes this one's place at once, so the second half of a double-click
        // must not answer it too.
        .on_press(move |s: &mut S, tx: &mut Tx| {
            if index == 0 || tx.press_clicks() <= 1 {
                press(s);
            }
        })
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .min_h(50.0);
        let button = if done { button.autofocus() } else { button };
        if !self.is_desktop {
            return button;
        }
        let ink = if prominent {
            theme.key_ink
        } else {
            theme.button_ink
        };
        button.child(
            row()
                .a11y_hidden()
                .pin(None, Some(0.0), Some(12.0), Some(0.0))
                .items_center()
                .child(
                    el().px(6.0)
                        .py(1.0)
                        .border(1.0, ink.alpha(0.45))
                        .radius(if theme.is_pixel() { 0.0 } else { 5.0 })
                        .child(
                            text(if done { "Y" } else { "N" })
                                .font(theme.font_mono(11.0))
                                .color(ink.alpha(0.8)),
                        ),
                ),
        )
    }

    // -- Finished early / extras ------------------------------------------------------------

    fn early_page<S: 'static>(&self) -> (El, El)
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        let theme = self.theme;
        let locale = self.state.locale;
        let ui_locale = self.state.ui_locale();
        let extras = self.has_extras();
        let (title, lead) = if extras {
            (
                "Anything extra today?",
                "Tap a group if you did something extra—otherwise skip.",
            )
        } else {
            (
                "Anything finished early?",
                "Tap a group if you got ahead—otherwise skip straight past.",
            )
        };

        let options = self.early_options();
        let mut groups: Vec<(&str, Vec<(usize, &QuestionOption)>)> = Vec::new();
        for (idx, opt) in options.iter().enumerate() {
            let name = opt.group.as_deref().map(str::trim).unwrap_or("");
            match groups.iter_mut().find(|(g, _)| *g == name) {
                Some((_, members)) => members.push((idx, opt)),
                None => groups.push((name, vec![(idx, opt)])),
            }
        }
        let mut list = col().w_full().min_w(0.0).gap(8.0);
        for (g_idx, (raw_name, members)) in groups.into_iter().enumerate() {
            let is_open = self.draft.expanded_early_groups.contains(raw_name);
            let picked = members
                .iter()
                .filter(|(_, o)| self.draft.early.contains(&o.value))
                .count();
            let total = members.len();
            let name = if raw_name.is_empty() {
                tr(locale, "Other tasks")
            } else {
                tr(locale, raw_name)
            };
            let badge = if picked > 0 {
                let done_s = picked.to_string();
                let total_s = total.to_string();
                el().px(9.0)
                    .py(3.0)
                    .shrink_by(0.0)
                    .fill(theme.surface.mix(theme.accent, 0.18))
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                    .child(
                        text(format!(
                            "✓ {}",
                            tr_args(
                                locale,
                                "{done} of {total} done",
                                &[("done", &done_s), ("total", &total_s)],
                            )
                        ))
                        .font(theme.font_caption())
                        .color(theme.ink),
                    )
            } else {
                text(total.to_string())
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .shrink_by(0.0)
            };
            let toggle_key = raw_name.to_string();
            let header = pressable(
                row()
                    .key(format!("checkin-early-group-{g_idx}"))
                    .role("button")
                    .label(name.clone())
                    .expanded(is_open)
                    .w_full()
                    .min_w(0.0)
                    .min_h(44.0)
                    .items_center()
                    .gap(10.0)
                    .px(12.0)
                    .py(10.0)
                    .child(
                        el().w(14.0)
                            .shrink_by(0.0)
                            .a11y_hidden()
                            .child(
                                text(if is_open { "▾" } else { "▸" })
                                    .font(theme.font_caption())
                                    .color(theme.muted),
                            ),
                    )
                    .child(
                        text(name)
                            .font(theme.font_body_strong())
                            .color(theme.ink)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(badge),
                theme,
                self.edit::<S>(move |d, _| {
                    if !d.expanded_early_groups.remove(&toggle_key) {
                        d.expanded_early_groups.insert(toggle_key.clone());
                    }
                }),
            );
            let mut panel_body = col().w_full().min_w(0.0).child(header);
            if is_open {
                let rows = members.into_iter().map(|(idx, opt)| {
                    let value = opt.value.clone();
                    self.choice_row::<S>(
                        format!("checkin-early-{idx}"),
                        "checkbox",
                        self.draft.early.contains(&opt.value),
                        opt,
                        self.edit::<S>(move |d, _| {
                            if !d.early.remove(&value) {
                                d.early.insert(value.clone());
                            }
                        }),
                    )
                });
                panel_body = panel_body
                    .child(el().w_full().h(1.0).fill(theme.line))
                    .child(
                        col()
                            .w_full()
                            .min_w(0.0)
                            .px(6.0)
                            .py(6.0)
                            .gap(2.0)
                            .children(rows),
                    );
            }
            let border = if picked > 0 {
                theme.line.mix(theme.accent, 0.45)
            } else {
                theme.line
            };
            list = list.child(checkin_panel(panel_body, theme.wash, border, 0.0, 0.0, theme));
        }

        let count = options
            .iter()
            .filter(|o| self.draft.early.contains(&o.value))
            .count();
        let count_words = match (count, extras) {
            (0, _) => None,
            (n, true) => Some(tr_args(
                locale,
                "{count} extra today",
                &[("count", &n.to_string())],
            )),
            (n, false) => Some(tr_args(
                locale,
                "{count} finished early",
                &[("count", &n.to_string())],
            )),
        };
        let forward_label = if count == 0 {
            tr_or(locale, "Skip", "跳过")
        } else {
            tr(locale, "Next")
        };
        let _ = ui_locale;
        (
            col()
                .w_full()
                .min_w(0.0)
                .gap(14.0)
                .child(self.title_and_lead(tr(locale, title), Some(tr(locale, lead))))
                .child(list),
            self.footer(
                self.back_button::<S>(),
                count_words,
                self.next_button_labeled::<S>(&forward_label),
            ),
        )
    }

    // -- Tidy-up ----------------------------------------------------------------------------

    fn tidy_page<S: 'static>(&self) -> (El, El)
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
    {
        let locale = self.state.locale;
        let cards = self
            .checkin
            .fields
            .iter()
            .filter(|f| f.tidy && f.options.as_deref().is_some_and(|opts| !opts.is_empty()))
            .enumerate()
            .map(|(t_idx, field)| {
                let heading = text(field.title.as_deref().unwrap_or(&field.key))
                    .font(self.theme.font_body_strong())
                    .color(self.theme.ink)
                    .wrap();
                let rows = field
                    .options
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .enumerate()
                    .map(|(o_idx, opt)| {
                        let picked = self.draft.tidy.get(&field.key) == Some(&opt.value);
                        let key = field.key.clone();
                        let value = opt.value.clone();
                        self.choice_row::<S>(
                            format!("checkin-tidy-{t_idx}-{o_idx}"),
                            "radio",
                            picked,
                            opt,
                            // Choosing the same answer again clears it: this page is optional.
                            self.edit::<S>(move |d, _| {
                                if d.tidy.get(&key) == Some(&value) {
                                    d.tidy.remove(&key);
                                } else {
                                    d.tidy.insert(key.clone(), value.clone());
                                }
                            }),
                        )
                    });
                self.group_card(heading, field.description.as_deref(), rows)
            })
            .collect();
        (
            col()
                .w_full()
                .min_w(0.0)
                .gap(14.0)
                .child(self.title_and_lead(
                    tr(locale, "A quick tidy-up (optional)"),
                    Some(tr(
                        locale,
                        "These have been open a while. Choose what to do with each, or skip—nothing changes unless you pick.",
                    )),
                ))
                .child(self.board(cards)),
            self.footer(self.back_button::<S>(), None, self.next_button::<S>()),
        )
    }

    /// Cards in two level columns on desktop, one on phones.
    fn board(&self, cards: Vec<El>) -> El {
        let columns = if self.is_desktop {
            cards.len().clamp(1, 2)
        } else {
            1
        };
        el().w_full()
            .min_w(0.0)
            .equal_columns(columns)
            .gap(10.0)
            .children(cards)
    }

    fn group_card(
        &self,
        heading: El,
        description: Option<&str>,
        rows: impl Iterator<Item = El>,
    ) -> El {
        let mut head = col().w_full().min_w(0.0).px(6.0).gap(2.0).child(heading);
        if let Some(desc) = description.filter(|d| !d.trim().is_empty()) {
            head = head.child(
                text(desc)
                    .font(self.theme.font_caption())
                    .color(self.theme.muted)
                    .wrap(),
            );
        }
        let content = col()
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(head)
            .children(rows);
        checkin_panel(
            content,
            self.theme.wash,
            self.theme.wash,
            10.0,
            11.0,
            self.theme,
        )
    }

    fn choice_row<S: 'static>(
        &self,
        key: String,
        role: &'static str,
        checked: bool,
        option: &QuestionOption,
        on_press: impl Fn(&mut S) + Clone + 'static,
    ) -> El {
        let theme = self.theme;
        let marker = if role == "radio" {
            radio_marker(checked, theme)
        } else {
            TaskCheckMarker::new(
                if checked {
                    TaskMarkerStatus::Done
                } else {
                    TaskMarkerStatus::Open
                },
                theme,
            )
            .size(18.0)
            .build()
        };
        let mut words = col().grow(1.0).min_w(0.0).gap(1.0).child(
            text(&option.label)
                .font(theme.font_body())
                .color(theme.ink)
                .wrap(),
        );
        if let Some(desc) = option
            .description
            .as_deref()
            .filter(|d| !d.trim().is_empty())
        {
            words = words.child(
                text(desc)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
        }
        pressable(
            row()
                .key(key)
                .role(role)
                .label(option.label.clone())
                .checked(checked)
                .w_full()
                .min_w(0.0)
                .min_h(if self.is_desktop { 36.0 } else { 44.0 })
                .gap(10.0)
                .px(6.0)
                .py(7.0)
                .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
                .fill(if checked {
                    theme.wash.mix(theme.accent, 0.16)
                } else {
                    Color::TRANSPARENT
                })
                .child(el().pt(3.0).shrink_by(0.0).child(marker))
                .child(words),
            theme,
            on_press,
        )
    }

    // -- Anything else: note, summary and save ----------------------------------------------

    fn details_page<S: 'static>(&self) -> (El, El)
    where
        L: for<'b> Fn(&'b mut S) -> &'b mut BriefingViewState + Clone + 'static,
        A: Fn(&mut S, BriefingAction) + Clone + 'static,
    {
        let theme = self.theme;
        let locale = self.state.locale;
        let ui_locale = self.state.ui_locale();
        let field = self.field("details");
        let words = |value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| tr(locale, s))
        };
        let title = words(field.and_then(|f| f.title.as_deref()))
            .unwrap_or_else(|| tr(locale, "Anything else"));
        let placeholder =
            words(field.and_then(|f| f.placeholder.as_deref())).unwrap_or_else(|| {
                tr_or(
                    locale,
                    "Add a quick note for tonight’s briefing...",
                    "给今晚的简报留一句补充说明...",
                )
            });
        let l_note = self.lens.clone();
        let note = TextInputBox::new(
            "checkin-details-input",
            &title,
            &placeholder,
            &self.state.checkin_details_edit,
            theme,
        )
        .multiline()
        .build(move |s: &mut S| &mut l_note(s).checkin_details_edit);

        let mut page = col()
            .w_full()
            .min_w(0.0)
            .gap(14.0)
            .child(self.title_and_lead(
                title.clone(),
                words(field.and_then(|f| f.description.as_deref())),
            ))
            .child(note);
        if checkin_steps(&self.checkin.fields).len() > 1 || !self.checkin.already_done.is_empty() {
            page = page.child(self.summary());
        }
        if let Some(message) = self
            .draft
            .validation_error
            .as_deref()
            .or(match &self.draft.status {
                SubmissionStatus::Failed(message) => Some(message.as_str()),
                _ => None,
            })
        {
            page = page.child(checkin_error(message, theme));
            // The server refuses answers to an outdated list, so offer the way out right here.
            if let Some(refresh) = checkin_refresh_button(
                "checkin-modal-recover",
                &self.checkin,
                self.state,
                theme,
                self.reduced_motion,
                self.on_action.clone(),
            ) {
                page = page.child(row().w_full().child(refresh));
            }
        }

        let checkin = self.checkin.clone();
        let lens = self.lens.clone();
        let on_action = self.on_action.clone();
        let save_label = if self.is_pending() {
            tr_or(locale, "Saving...", "保存中...")
        } else {
            tr(locale, "Save and write my briefing")
        };
        let save = TactileButton::new("checkin-submit", &save_label, theme, ui_locale)
            .kind(ButtonKind::Primary)
            .enabled(!self.is_pending())
            .reduced_motion(self.reduced_motion)
            .build(move |s: &mut S| {
                let st = lens(s);
                let locale = st.locale;
                let note = st.checkin_details_edit.text.clone();
                let edits = st.checkin_field_edits.clone();
                let draft = ensure_checkin_draft(st, &checkin);
                match draft.build_answers(&checkin.fields, &note, &edits, locale) {
                    Ok(answers) => {
                        draft.validation_error = None;
                        draft.sent_total = draft.done_total_with_earlier(&checkin);
                        draft.status = SubmissionStatus::Pending;
                        on_action(
                            s,
                            BriefingAction::SubmitCheckin {
                                job_id: checkin.job_id.clone(),
                                request_id: checkin.form_id.clone(),
                                answers,
                            },
                        );
                    }
                    Err(message) => {
                        draft.validation_error = Some(message);
                        // Go to the task that still needs an answer.
                        if let Some(index) = draft.first_unanswered(&checkin.fields) {
                            draft.step = 0;
                            draft.index = index;
                        }
                    }
                }
            })
            .min_h(44.0);
        (page, self.footer(self.back_button::<S>(), None, save))
    }

    /// What will be saved: done, extra and still-open tasks.
    fn summary(&self) -> El {
        let theme = self.theme;
        let locale = self.state.locale;
        let draft = self.draft;
        let due = due_options(&self.checkin);
        let verdict = |done: bool| {
            due.iter()
                .filter(move |o| draft.verdicts.get(&o.value) == Some(&done))
        };
        let mut lines: Vec<(&str, String, Color)> = Vec::new();
        let ticked_earlier = tr_or(locale, "ticked earlier", "稍早已勾");
        lines.extend(
            self.checkin
                .already_done
                .iter()
                .map(|title| ("✓", format!("{title} · {ticked_earlier}"), theme.ink)),
        );
        lines.extend(verdict(true).map(|o| ("✓", o.label.clone(), theme.ink)));
        lines.extend(
            self.early_options()
                .iter()
                .filter(|o| draft.early.contains(&o.value))
                .map(|o| ("★", o.label.clone(), theme.ink)),
        );
        lines.extend(
            self.checkin
                .fields
                .iter()
                .filter(|f| f.tidy && draft.tidy.get(&f.key).map(String::as_str) == Some("done"))
                .map(|f| {
                    (
                        "✓",
                        f.title
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&f.key)
                            .to_string(),
                        theme.ink,
                    )
                }),
        );
        let stays_open = tr(locale, "stays open");
        lines.extend(
            verdict(false).map(|o| ("–", format!("{} · {stays_open}", o.label), theme.muted)),
        );

        let total = draft.done_total_with_earlier(&self.checkin);
        let headline = if total > 0 {
            tr_args(
                locale,
                "{count} done today",
                &[("count", &total.to_string())],
            )
        } else {
            tr(locale, "A quiet day. Thanks for checking in.")
        };
        let mut content = col().w_full().min_w(0.0).gap(5.0).child(
            text(headline)
                .font(theme.font_heading(self.state.ui_locale(), 17.0))
                .color(theme.ink)
                .wrap(),
        );
        for (mark, words, ink) in lines {
            let mark_ink = if mark == "–" {
                theme.muted
            } else {
                theme.accent
            };
            content = content.child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_start()
                    .gap(8.0)
                    .child(
                        el().w(16.0)
                            .center()
                            .child(text(mark).font(theme.font_body_strong()).color(mark_ink)),
                    )
                    .child(
                        text(words)
                            .font(theme.font_body())
                            .color(ink)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            );
        }
        checkin_panel(content, theme.wash, theme.wash, 16.0, 13.0, theme).key("checkin-summary")
    }
}

/// Thank-you page once the answers are saved.
fn render_checkin_thanks<S: 'static>(
    total: usize,
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    on_close: impl Fn(&mut S) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let headline = if total > 0 {
        tr_args(
            locale,
            "{count} done today",
            &[("count", &total.to_string())],
        )
    } else {
        tr_or(locale, "Thanks for checking in", "谢谢你的回顾")
    };
    col()
        .key("checkin-thanks")
        .role("status")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .pt(10.0)
        .pb(12.0)
        .child(celebration_icon(total > 0, theme))
        .child(
            text(headline)
                .font(theme.font_display(ui_locale, 25.0))
                .color(theme.ink)
                .wrap(),
        )
        .child(
            text(tr(
                locale,
                "Your secretary is writing tonight’s briefing now.",
            ))
            .font(theme.font_body())
            .color(theme.muted)
            .wrap(),
        )
        .child(
            el().pt(10.0).child(
                TactileButton::new(
                    "checkin-thanks-close",
                    &tr(locale, "Close"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Primary)
                .reduced_motion(reduced_motion)
                .build(on_close)
                .min_h(44.0)
                .min_w(120.0),
            ),
        )
}

/// Sparkles for a day with something done, a moon for a quiet one.
fn celebration_icon(sparkles: bool, theme: &Theme) -> El {
    let color = theme.warm;
    let is_pixel = theme.is_pixel();
    canvas_with(move |_, _| {
        let shape = Shape::with_capacity(10).view_box(24.0, 24.0);
        match (is_pixel, sparkles) {
            (true, true) => shape
                .rect([9.0, 3.0, 2.0, 16.0], color)
                .rect([2.0, 10.0, 16.0, 2.0], color)
                .rect([7.0, 8.0, 6.0, 6.0], color)
                .rect([19.0, 2.0, 2.0, 6.0], color)
                .rect([17.0, 4.0, 6.0, 2.0], color)
                .rect([19.0, 17.0, 2.0, 2.0], color),
            (true, false) => shape
                .rect([8.0, 2.0, 6.0, 2.0], color)
                .rect([6.0, 4.0, 6.0, 2.0], color)
                .rect([4.0, 6.0, 6.0, 10.0], color)
                .rect([6.0, 16.0, 8.0, 2.0], color)
                .rect([8.0, 18.0, 10.0, 2.0], color)
                .rect([14.0, 16.0, 6.0, 2.0], color)
                .rect([10.0, 14.0, 2.0, 2.0], color),
            (false, true) => shape
                .fill_svg(
                    "M10 3 Q11.4 10.6 18.5 12 Q11.4 13.4 10 21 Q8.6 13.4 1.5 12 Q8.6 10.6 10 3 Z",
                    color,
                )
                .fill_svg(
                    "M19 1.5 Q19.5 5 22.5 5.5 Q19.5 6 19 9.5 Q18.5 6 15.5 5.5 Q18.5 5 19 1.5 Z",
                    color,
                )
                .fill_svg(
                    "M19.5 16 Q19.8 18.2 22 18.5 Q19.8 18.8 19.5 21 Q19.2 18.8 17 18.5 Q19.2 18.2 19.5 16 Z",
                    color,
                ),
            (false, false) => shape.fill_svg(
                "M20.5 14.5 A9 9 0 1 1 10 3 A7.2 7.2 0 0 0 20.5 14.5 Z",
                color,
            ),
        }
    })
    .a11y_hidden()
    .size(48.0, 48.0)
}

/// Secretary portrait beside the launcher and the pop-up's title.
fn checkin_portrait(
    state: &BriefingViewState,
    assets: &AssetRegistry,
    size: f32,
    theme: &Theme,
) -> El {
    PortraitAvatar::new(assets, state.secretary_avatar, size, theme)
        .custom_image(state.custom_avatar_profile.as_ref())
        .ring(theme.line)
        .build()
        .shrink_by(0.0)
        .a11y_hidden()
}

fn checkin_error(message: &str, theme: &Theme) -> El {
    text(message)
        .key("checkin-error")
        .role("alert")
        .font(theme.font_body())
        .color(theme.danger)
        .wrap()
}

/// `Refresh task list`, when the server offers it.
fn checkin_refresh_button<S: 'static>(
    key: &str,
    checkin: &CheckinState,
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> Option<El> {
    let label = checkin
        .recovery
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let job_id = checkin.job_id.clone();
    Some(
        TactileButton::new(key, &tr(state.locale, label), theme, state.ui_locale())
            .kind(ButtonKind::Compact)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                on_action(
                    s,
                    BriefingAction::Recover {
                        job_id: job_id.clone(),
                    },
                );
            }),
    )
}

/// Softly tinted box inside the check-in, rounded (Soft) or notched (Pixel).
fn checkin_panel(content: El, fill: Color, line: Color, px: f32, py: f32, theme: &Theme) -> El {
    let base = el().w_full().min_w(0.0);
    match theme.style {
        StyleKind::Soft => base
            .px(px)
            .py(py)
            .fill(fill)
            .border(1.0, line)
            .radius(14.0)
            .child(content.w_full().min_w(0.0)),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.px(px + theme.pixel_unit).py(py + theme.pixel_unit),
            fill,
            line,
            theme.pixel_unit,
        )
        .child(content.w_full().min_w(0.0)),
    }
}

fn radio_marker(checked: bool, theme: &Theme) -> El {
    let round = if theme.is_pixel() { 0.0 } else { 999.0 };
    let ring = el()
        .a11y_hidden()
        .size(18.0, 18.0)
        .center()
        .radius(round)
        .border(
            2.0,
            if checked {
                theme.accent
            } else {
                theme.open_marker_stroke()
            },
        );
    if checked {
        ring.child(el().size(8.0, 8.0).radius(round).fill(theme.accent))
    } else {
        ring
    }
}

/// Makes a whole row or chip act as one control.
fn pressable<S: 'static>(
    control: El,
    theme: &Theme,
    on_press: impl Fn(&mut S) + Clone + 'static,
) -> El {
    let press = on_press.clone();
    control
        .focusable(true)
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 1.0, theme.focus_ring)
        .instant_changes()
        .on_press(move |s: &mut S| press(s))
        .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
            if action == A11yAction::Click {
                on_press(s);
                true
            } else {
                false
            }
        })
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
                        .w_full()
                        .min_w(0.0)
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
                let already_done_len = if is_checkin {
                    st.active_checkin().map_or(0, |c| c.already_done.len())
                } else {
                    0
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
                        if is_checkin {
                            d.sent_total = already_done_len;
                        }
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
