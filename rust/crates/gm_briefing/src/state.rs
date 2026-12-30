//! Pure state, typed action boundary, evening check-in & generic form draft state, URL safety
//! validation, and `gm_core` ↔ `gm_ui` appearance conversion helpers for `gm_briefing`.

use std::cell::Cell;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use gm_core::appearance::{
    AppRoute, Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind,
};
use gm_core::briefing::{
    BriefingJob, BriefingSection, CheckinState, EditionResponse, OfflineSnapshotResponse,
    PreviewPlanItem, PreviewResponse, WeekDayChip,
};
use gm_core::chat::{PermissionDecision, QuestionField, QuestionForm, QuestionOption};
use gm_core::format::TemperatureUnit;
use gm_core::i18n::Translator;
use gm_ui::assets::SecretaryAvatar;
use gm_ui::theme::{
    Appearance as UiAppearance, DayScheme as UiDayScheme, Locale as UiLocale,
    NightScheme as UiNightScheme, StyleKind as UiStyleKind, Theme,
};
use gm_ui::widgets::{BadgeTone, SectionRailState};
use rune::{Image, Live, TextEdit};

// ---------------------------------------------------------------------------
// Theme / Locale conversion helpers (`gm_core` <-> `gm_ui`)
// ---------------------------------------------------------------------------

pub const fn to_ui_style(style: StyleKind) -> UiStyleKind {
    match style {
        StyleKind::Soft => UiStyleKind::Soft,
        StyleKind::Pixel => UiStyleKind::Pixel,
    }
}

pub const fn from_ui_style(style: UiStyleKind) -> StyleKind {
    match style {
        UiStyleKind::Soft => StyleKind::Soft,
        UiStyleKind::Pixel => StyleKind::Pixel,
    }
}

pub const fn to_ui_day_scheme(day: DayScheme) -> UiDayScheme {
    match day {
        DayScheme::Classic => UiDayScheme::Classic,
        DayScheme::Warm => UiDayScheme::Warm,
        DayScheme::MorningSky => UiDayScheme::MorningSky,
        DayScheme::FirstLight => UiDayScheme::FirstLight,
        DayScheme::GrassBlock => UiDayScheme::GrassBlock,
        DayScheme::Picnic => UiDayScheme::Picnic,
    }
}

pub const fn from_ui_day_scheme(day: UiDayScheme) -> DayScheme {
    match day {
        UiDayScheme::Classic => DayScheme::Classic,
        UiDayScheme::Warm => DayScheme::Warm,
        UiDayScheme::MorningSky => DayScheme::MorningSky,
        UiDayScheme::FirstLight => DayScheme::FirstLight,
        UiDayScheme::GrassBlock => DayScheme::GrassBlock,
        UiDayScheme::Picnic => DayScheme::Picnic,
    }
}

pub const fn to_ui_night_scheme(night: NightScheme) -> UiNightScheme {
    match night {
        NightScheme::Classic => UiNightScheme::Classic,
        NightScheme::Starry => UiNightScheme::Starry,
        NightScheme::CityLights => UiNightScheme::CityLights,
        NightScheme::MidnightViolet => UiNightScheme::MidnightViolet,
        NightScheme::GrassBlock => UiNightScheme::GrassBlock,
        NightScheme::Picnic => UiNightScheme::Picnic,
    }
}

pub const fn from_ui_night_scheme(night: UiNightScheme) -> NightScheme {
    match night {
        UiNightScheme::Classic => NightScheme::Classic,
        UiNightScheme::Starry => NightScheme::Starry,
        UiNightScheme::CityLights => NightScheme::CityLights,
        UiNightScheme::MidnightViolet => NightScheme::MidnightViolet,
        UiNightScheme::GrassBlock => NightScheme::GrassBlock,
        UiNightScheme::Picnic => NightScheme::Picnic,
    }
}

pub const fn to_ui_locale(locale: Locale) -> UiLocale {
    match locale {
        Locale::En => UiLocale::En,
        Locale::ZhCn => UiLocale::Zh,
    }
}

pub const fn from_ui_locale(locale: UiLocale) -> Locale {
    match locale {
        UiLocale::En => Locale::En,
        UiLocale::Zh => Locale::ZhCn,
    }
}

pub const fn to_ui_appearance(appearance: Appearance) -> UiAppearance {
    UiAppearance {
        style: to_ui_style(appearance.style),
        day: to_ui_day_scheme(appearance.day),
        night: to_ui_night_scheme(appearance.night),
    }
}

pub const fn resolve_theme(appearance: Appearance, kind: EditionKind) -> Theme {
    to_ui_appearance(appearance).resolve(kind.is_night())
}

/// Translates a UI string using GoodMorning's embedded `translations.json` catalog.
pub fn tr(locale: Locale, key: &str) -> String {
    Translator::embedded().t(locale, key)
}

/// Translates `key` via GoodMorning's catalog when present, falling back to `zh_fallback` for
/// `Locale::ZhCn` when the key is specific to the Rust briefing chrome.
pub fn tr_or(locale: Locale, key: &str, zh_fallback: &str) -> String {
    if locale == Locale::En {
        return key.to_string();
    }
    let catalog = Translator::embedded();
    if catalog.contains_key(key) {
        catalog.t(locale, key)
    } else {
        zh_fallback.to_string()
    }
}

/// Translates a UI string with `{name}` placeholder interpolation.
pub fn tr_args(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    Translator::embedded().t_args(locale, key, args)
}

/// Validates an external URL before exposing it as a clickable link or emitting
/// [`BriefingAction::OpenExternalUrl`].
///
/// Allows only `http:`, `https:`, and `mailto:` schemes, rejects control characters/whitespace,
/// and rejects embedded userinfo credentials (`user:pass@host`) in HTTP(S) authorities.
pub fn is_safe_external_url(raw: &str) -> bool {
    let url = raw.trim();
    if url.is_empty()
        || url != raw
        || url
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'<' || b == b'>')
    {
        return false;
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        let Some(after_slashes) = rest.strip_prefix("//") else {
            return false;
        };
        let authority = after_slashes.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') {
            return false;
        }
        // Reject bare port or empty host
        let host = authority.split(':').next().unwrap_or("");
        !host.is_empty()
    } else if scheme.eq_ignore_ascii_case("mailto") {
        let addr = rest.split('?').next().unwrap_or("");
        !addr.is_empty() && addr.contains('@')
    } else {
        false
    }
}

/// Stable section scope key used to namespace news filters and disclosure states per section.
pub fn section_scope_key(section: &BriefingSection) -> String {
    if !section.id.trim().is_empty() {
        section.id.clone()
    } else {
        format!("sec-{}", section.index)
    }
}

/// Extracts the base `preflight_<32-hex>` identifier from an evening check-in form ID
/// (`preflight_<32-hex>` or `preflight_<32-hex>_<digits>`), matching `browser.js::carriedCheckinText`.
pub fn checkin_base_id(form_id: &str) -> Option<&str> {
    let rest = form_id.strip_prefix("preflight_")?;
    if rest.len() < 32 {
        return None;
    }
    let hex_part = &rest[..32];
    if !hex_part
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let tail = &rest[32..];
    if tail.is_empty() {
        return Some(form_id);
    }
    let suffix = tail.strip_prefix('_')?;
    if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
        Some(&form_id[.."preflight_".len() + 32])
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Active Briefing Source & Typed Actions
// ---------------------------------------------------------------------------

/// Active data source rendered by the briefing view.
#[derive(Debug, Clone, PartialEq)]
pub enum BriefingSource {
    /// Complete or missing edition response from `GET /api/edition/<date>/<kind>?format=json`.
    Edition(Box<EditionResponse>),
    /// Streaming progressive preview from `GET /api/jobs/<id>/preview?format=json`.
    LivePreview(Box<PreviewResponse>),
    /// Read-only cached offline snapshot from `GET /api/offline/<gm|gn>`.
    Offline(Box<OfflineSnapshotResponse>),
    /// Waiting room before or during generation (including hosted gateway HTTP 202 queue state).
    WaitingRoom {
        kind: EditionKind,
        date: String,
        job: Option<Box<BriefingJob>>,
        queued_position: Option<u32>,
        queued_depth: Option<u32>,
        can_generate: bool,
    },
    /// Recoverable load or network error state preserving the failed edition kind & optional date.
    Error {
        kind: EditionKind,
        date: Option<String>,
        message: String,
    },
}

/// Typed outbound actions emitted by `gm_briefing` to the host application shell.
#[derive(Debug, Clone, PartialEq)]
pub enum BriefingAction {
    SelectWeekDay {
        date: String,
        kind: EditionKind,
    },
    Generate {
        kind: EditionKind,
    },
    Regenerate {
        date: String,
        kind: EditionKind,
    },
    Reload {
        kind: EditionKind,
        date: Option<String>,
    },
    Recover {
        job_id: String,
    },
    SubmitCheckin {
        job_id: String,
        request_id: String,
        answers: BTreeMap<String, serde_json::Value>,
    },
    SubmitForm {
        job_id: String,
        request_id: String,
        answers: BTreeMap<String, serde_json::Value>,
    },
    SubmitPermissionReply {
        job_id: String,
        request_id: String,
        decision: PermissionDecision,
    },
    CloseIdea {
        entry_id: String,
        revision: i64,
    },
    OpenExternalUrl(String),
    Navigate(AppRoute),
    OpenQuickChat {
        prompt: Option<String>,
    },
    ScrollToSection(usize),
    CloseSectionPicker,
}

// ---------------------------------------------------------------------------
// Evening Check-in & Generic QuestionForm Draft State
// ---------------------------------------------------------------------------

/// Async submission lifecycle for check-in forms and generic job question forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SubmissionStatus {
    #[default]
    Idle,
    Pending,
    Succeeded,
    Failed(String),
}

/// One page of the evening check-in pop-up, in the order they are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckinStep {
    Due,
    Early,
    Tidy,
    Details,
}

/// The pages this check-in needs (matching `browser.js::nightCheckin`); the last is always
/// [`CheckinStep::Details`].
pub fn checkin_steps(fields: &[QuestionField]) -> Vec<CheckinStep> {
    let mut steps = Vec::with_capacity(4);
    if !due_options_from_fields(fields).is_empty() {
        steps.push(CheckinStep::Due);
    }
    if fields.iter().any(|f| {
        f.key == "completed_longterm"
            && f.options.as_deref().is_some_and(|opts| !opts.is_empty())
    }) {
        steps.push(CheckinStep::Early);
    }
    if fields
        .iter()
        .any(|f| f.tidy && f.options.as_deref().is_some_and(|opts| !opts.is_empty()))
    {
        steps.push(CheckinStep::Tidy);
    }
    steps.push(CheckinStep::Details);
    steps
}

/// Local interactive draft state for an active [`CheckinState`] or [`QuestionForm`].
#[derive(Debug, Clone)]
pub struct CheckinDraft {
    pub form_id: String,
    /// `option.value -> done (true) / not done (false)` for `"completed"` field.
    pub verdicts: BTreeMap<String, bool>,
    /// Selected values for `"completed_longterm"` (early finishes & rest-day extras).
    pub early: BTreeSet<String>,
    /// Expanded project group keys on the Step 2 ("Finished early?") accordion.
    pub expanded_early_groups: BTreeSet<String>,
    /// `field.key -> chosen option.value` for stale-task `tidy == true` fields.
    pub tidy: BTreeMap<String, String>,
    /// Generic single-select answers (`field.key -> option.value`).
    pub single_choices: BTreeMap<String, String>,
    /// Generic multi-select answers (`field.key -> selected values`).
    pub multi_choices: BTreeMap<String, BTreeSet<String>>,
    /// Generic boolean toggles (`field.key -> bool`).
    pub bool_choices: BTreeMap<String, bool>,
    /// Client-side validation message shown before submission.
    pub validation_error: Option<String>,
    /// Explicit async lifecycle (`Idle` -> `Pending` -> `Succeeded` / `Failed`).
    pub status: SubmissionStatus,
    /// Current page of the evening check-in pop-up (index into [`checkin_steps`]).
    pub step: usize,
    /// Due item in focus on the `Due today` page.
    pub index: usize,
    /// How much was done today when the answers were sent, for the thank-you page.
    pub sent_total: usize,
}

impl CheckinDraft {
    /// The page to show, safe even if the form changed underneath the draft.
    pub fn current_step(&self, fields: &[QuestionField]) -> CheckinStep {
        let steps = checkin_steps(fields);
        steps[self.step.min(steps.len() - 1)]
    }

    /// Keeps the page and focused item inside a form whose items may have changed.
    pub fn clamp_position(&mut self, fields: &[QuestionField]) {
        self.step = self.step.min(checkin_steps(fields).len() - 1);
        self.index = self
            .index
            .min(due_options_from_fields(fields).len().saturating_sub(1));
    }

    pub fn next_step(&mut self, fields: &[QuestionField]) {
        self.step += 1;
        self.index = 0;
        self.clamp_position(fields);
    }

    pub fn previous_step(&mut self) {
        self.step = self.step.saturating_sub(1);
        self.index = 0;
    }

    /// Records a verdict for the due item in focus, then moves to the next unanswered one, or to
    /// the next page once every item has a verdict.
    pub fn answer_due(&mut self, fields: &[QuestionField], done: bool) {
        self.clamp_position(fields);
        let due = due_options_from_fields(fields);
        let Some(item) = due.get(self.index) else {
            return;
        };
        self.verdicts.insert(item.value.clone(), done);
        self.validation_error = None;
        match self.first_unanswered(fields) {
            Some(next) => self.index = next,
            None => self.next_step(fields),
        }
    }

    pub fn first_unanswered(&self, fields: &[QuestionField]) -> Option<usize> {
        due_options_from_fields(fields)
            .iter()
            .position(|opt| !self.verdicts.contains_key(&opt.value))
    }

    /// Everything marked done today: due items, extras and tidied tasks.
    pub fn done_total(&self, fields: &[QuestionField]) -> usize {
        let due = due_options_from_fields(fields)
            .iter()
            .filter(|opt| self.verdicts.get(&opt.value) == Some(&true))
            .count();
        let early = fields
            .iter()
            .filter(|f| f.key == "completed_longterm")
            .flat_map(|f| f.options.as_deref().unwrap_or(&[]))
            .filter(|opt| self.early.contains(&opt.value))
            .count();
        let tidied = fields
            .iter()
            .filter(|f| f.tidy && self.tidy.get(&f.key).map(String::as_str) == Some("done"))
            .count();
        due + early + tidied
    }

    /// Everything done today, including tasks already ticked earlier on Schedule, chat, or widget.
    pub fn done_total_with_earlier(&self, checkin: &CheckinState) -> usize {
        self.done_total(&checkin.fields) + checkin.already_done.len()
    }

    /// Initializes a draft from a [`CheckinState`], populating field defaults cleanly.
    pub fn from_checkin(checkin: &CheckinState) -> Self {
        Self::from_fields(&checkin.form_id, &checkin.fields)
    }

    /// Initializes a draft from a generic [`QuestionForm`].
    pub fn from_question_form(form: &QuestionForm) -> Self {
        Self::from_fields(&form.id, &form.fields)
    }

    /// Populates initial draft state from `fields` (non-text defaults).
    pub fn from_fields(form_id: &str, fields: &[QuestionField]) -> Self {
        let mut draft = Self {
            form_id: form_id.to_string(),
            verdicts: BTreeMap::new(),
            early: BTreeSet::new(),
            expanded_early_groups: BTreeSet::new(),
            tidy: BTreeMap::new(),
            single_choices: BTreeMap::new(),
            multi_choices: BTreeMap::new(),
            bool_choices: BTreeMap::new(),
            validation_error: None,
            status: SubmissionStatus::Idle,
            step: 0,
            index: 0,
            sent_total: 0,
        };
        for field in fields {
            if let Some(def) = &field.default {
                if field.tidy {
                    if let Some(s) = def.as_str() {
                        draft.tidy.insert(field.key.clone(), s.to_string());
                    }
                } else if field.key == "completed_longterm" {
                    if let Some(arr) = def.as_array() {
                        for v in arr.iter().filter_map(serde_json::Value::as_str) {
                            draft.early.insert(v.to_string());
                        }
                    }
                } else if field.field_type.as_deref() == Some("boolean") {
                    if let Some(b) = def.as_bool() {
                        draft.bool_choices.insert(field.key.clone(), b);
                    }
                } else if field.field_type.as_deref() == Some("multiselect") {
                    let set = draft.multi_choices.entry(field.key.clone()).or_default();
                    if let Some(arr) = def.as_array() {
                        for v in arr.iter().filter_map(serde_json::Value::as_str) {
                            set.insert(v.to_string());
                        }
                    } else if let Some(s) = def.as_str() {
                        set.insert(s.to_string());
                    }
                } else if field.options.is_some()
                    && let Some(s) = def.as_str()
                {
                    draft
                        .single_choices
                        .insert(field.key.clone(), s.to_string());
                }
            }
        }
        draft
    }

    /// Seeds `edits` with string/number/integer default values from `fields` when not yet set.
    pub fn seed_text_defaults(fields: &[QuestionField], edits: &mut BTreeMap<String, TextEdit>) {
        for field in fields {
            if field.options.is_some() {
                continue;
            }
            if !matches!(
                field.field_type.as_deref(),
                Some("string") | Some("number") | Some("integer")
            ) {
                continue;
            }
            if edits.contains_key(&field.key) {
                continue;
            }
            let initial = match &field.default {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(serde_json::Value::Number(n)) => n.to_string(),
                _ => String::new(),
            };
            edits.insert(field.key.clone(), TextEdit::new(initial));
        }
    }

    /// Returns whether these fields represent GoodMorning's structured evening check-in
    /// (`completed`, `completed_longterm`, `tidy`, or `details` fields).
    pub fn is_structured_evening_checkin(fields: &[QuestionField]) -> bool {
        fields.iter().any(|f| {
            f.key == "completed" || f.key == "completed_longterm" || f.key == "details" || f.tidy
        })
    }

    /// Returns whether any visible field has an unsupported type (matching `questions.js`).
    pub fn has_unsupported_field(
        &self,
        fields: &[QuestionField],
        edits: &BTreeMap<String, TextEdit>,
    ) -> bool {
        fields
            .iter()
            .any(|f| field_is_visible(f, fields, self, edits) && !is_supported_question_field(f))
    }

    /// Builds the serialized JSON answer payload matching `browser.js::nightCheckin` (for
    /// structured evening check-ins) and `questions.js::secretaryQuestion` (for generic forms).
    pub fn build_answers(
        &self,
        fields: &[QuestionField],
        details_text: &str,
        edits: &BTreeMap<String, TextEdit>,
        locale: Locale,
    ) -> Result<BTreeMap<String, serde_json::Value>, String> {
        let mut answer = BTreeMap::new();

        if Self::is_structured_evening_checkin(fields) {
            let due_items = due_options_from_fields(fields);
            let missing_due = due_items
                .iter()
                .filter(|opt| !self.verdicts.contains_key(&opt.value))
                .count();
            if missing_due > 0 {
                return Err(tr_or(
                    locale,
                    "Please mark every planned item as Done or Not done before saving.",
                    "保存前请为每一项今日计划选择「已完成」或「未完成」。",
                ));
            }

            for field in fields {
                answer.insert(field.key.clone(), serde_json::Value::String(String::new()));
            }
            if let Some(due_field) = fields.iter().find(|f| f.key == "completed") {
                let done: Vec<serde_json::Value> = due_field
                    .options
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .filter(|opt| {
                        opt.value != "none" && self.verdicts.get(&opt.value) == Some(&true)
                    })
                    .map(|opt| serde_json::Value::String(opt.value.clone()))
                    .collect();
                let payload = if done.is_empty() {
                    vec![serde_json::Value::String("none".to_string())]
                } else {
                    done
                };
                answer.insert("completed".to_string(), serde_json::Value::Array(payload));
            }
            if let Some(early_field) = fields.iter().find(|f| f.key == "completed_longterm") {
                let selected: Vec<serde_json::Value> = early_field
                    .options
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .filter(|opt| self.early.contains(&opt.value))
                    .map(|opt| serde_json::Value::String(opt.value.clone()))
                    .collect();
                answer.insert(
                    "completed_longterm".to_string(),
                    serde_json::Value::Array(selected),
                );
            }
            for field in fields.iter().filter(|f| f.tidy) {
                let choice = self.tidy.get(&field.key).cloned().unwrap_or_default();
                answer.insert(field.key.clone(), serde_json::Value::String(choice));
            }
            if let Some(details_field) = fields.iter().find(|f| f.key == "details") {
                let trimmed = details_text.trim();
                let fallback = details_field
                    .options
                    .as_deref()
                    .and_then(|opts| opts.first())
                    .map(|opt| opt.value.as_str())
                    .unwrap_or("");
                let final_val = if trimmed.is_empty() {
                    fallback
                } else {
                    trimmed
                };
                answer.insert(
                    "details".to_string(),
                    serde_json::Value::String(final_val.to_string()),
                );
            }
            return Ok(answer);
        }

        // Generic QuestionForm encoding & validation (full parity with `assets/web/questions.js`)
        if self.has_unsupported_field(fields, edits) {
            return Err(tr_or(
                locale,
                "This question needs your administrator’s help. Your answers remain unchanged.",
                "此问题需要管理员协助处理，你的回答保持不变。",
            ));
        }

        for field in fields {
            if !field_is_visible(field, fields, self, edits) {
                continue;
            }
            let eff = effective_field_value(field, self, edits);
            let is_multiselect = field.field_type.as_deref() == Some("multiselect");

            if field.options.is_some() {
                if is_multiselect {
                    let arr = match eff {
                        Some(serde_json::Value::Array(items)) => items,
                        _ => Vec::new(),
                    };
                    let min = field.min_items.unwrap_or(usize::from(field.required));
                    if arr.len() < min {
                        return Err(tr_or(
                            locale,
                            "Please answer the required questions.",
                            "请先完成必填问题。",
                        ));
                    }
                    if let Some(max) = field.max_items
                        && arr.len() > max
                    {
                        let min_s = min.to_string();
                        let max_s = max.to_string();
                        return Err(tr_args(
                            locale,
                            "Please select between {min} and {max} answers.",
                            &[("min", &min_s), ("max", &max_s)],
                        ));
                    }
                    answer.insert(field.key.clone(), serde_json::Value::Array(arr));
                } else {
                    let picked = match eff {
                        Some(serde_json::Value::String(s)) => s,
                        _ => String::new(),
                    };
                    if field.required && picked.is_empty() {
                        return Err(tr_or(
                            locale,
                            "Please answer the required questions.",
                            "请先完成必填问题。",
                        ));
                    }
                    answer.insert(field.key.clone(), serde_json::Value::String(picked));
                }
            } else if field.field_type.as_deref() == Some("boolean") {
                let val = eff.and_then(|v| v.as_bool()).unwrap_or(false);
                answer.insert(field.key.clone(), serde_json::Value::Bool(val));
            } else if matches!(
                field.field_type.as_deref(),
                Some("number") | Some("integer")
            ) {
                let raw = edits.get(&field.key).map(|e| e.text.trim()).unwrap_or("");
                if raw.is_empty() {
                    if field.required {
                        return Err(tr_or(
                            locale,
                            "Please answer the required questions.",
                            "请先完成必填问题。",
                        ));
                    }
                    // Omit blank optional numeric fields (matches `questions.js`: `undefined`)
                    continue;
                }
                let parsed_num = if field.field_type.as_deref() == Some("integer") {
                    let iv: i64 = raw.parse().map_err(|_| {
                        tr_or(
                            locale,
                            "Please enter a valid whole number.",
                            "请输入有效的整数。",
                        )
                    })?;
                    let fv = iv as f64;
                    if let Some(min) = field.minimum
                        && fv < min
                    {
                        return Err(tr_or(
                            locale,
                            "Please enter a number within the allowed range.",
                            "请输入允许范围内的数字。",
                        ));
                    }
                    if let Some(max) = field.maximum
                        && fv > max
                    {
                        return Err(tr_or(
                            locale,
                            "Please enter a number within the allowed range.",
                            "请输入允许范围内的数字。",
                        ));
                    }
                    serde_json::Value::Number(serde_json::Number::from(iv))
                } else {
                    let fv: f64 = raw.parse().map_err(|_| {
                        tr_or(locale, "Please enter a valid number.", "请输入有效的数字。")
                    })?;
                    if !fv.is_finite() {
                        return Err(tr_or(
                            locale,
                            "Please enter a valid number.",
                            "请输入有效的数字。",
                        ));
                    }
                    if let Some(min) = field.minimum
                        && fv < min
                    {
                        return Err(tr_or(
                            locale,
                            "Please enter a number within the allowed range.",
                            "请输入允许范围内的数字。",
                        ));
                    }
                    if let Some(max) = field.maximum
                        && fv > max
                    {
                        return Err(tr_or(
                            locale,
                            "Please enter a number within the allowed range.",
                            "请输入允许范围内的数字。",
                        ));
                    }
                    let num = serde_json::Number::from_f64(fv).ok_or_else(|| {
                        tr_or(locale, "Please enter a valid number.", "请输入有效的数字。")
                    })?;
                    serde_json::Value::Number(num)
                };
                answer.insert(field.key.clone(), parsed_num);
            } else {
                let s = match eff {
                    Some(serde_json::Value::String(v)) => v,
                    _ => String::new(),
                };
                if field.required && s.trim().is_empty() {
                    return Err(tr_or(
                        locale,
                        "Please answer the required questions.",
                        "请先完成必填问题。",
                    ));
                }
                if let Some(min_len) = field.min_length
                    && !s.is_empty()
                    && s.chars().count() < min_len
                {
                    return Err(tr_or(locale, "Answer is too short.", "输入内容过短。"));
                }
                if let Some(max_len) = field.max_length
                    && s.chars().count() > max_len
                {
                    return Err(tr_or(locale, "Answer is too long.", "输入内容过长。"));
                }
                answer.insert(field.key.clone(), serde_json::Value::String(s));
            }
        }
        Ok(answer)
    }
}

/// Returns true if [`QuestionField`] is supported by our native form renderer (matching `questions.js`).
pub fn is_supported_question_field(field: &QuestionField) -> bool {
    field.options.is_some()
        || matches!(
            field.field_type.as_deref(),
            Some("string") | Some("number") | Some("integer") | Some("boolean")
        )
}

/// Single source of truth for a field's effective value, shared between `when` conditional
/// visibility evaluation and form submission serialization (`questions.js::value`).
pub fn effective_field_value(
    field: &QuestionField,
    draft: &CheckinDraft,
    edits: &BTreeMap<String, TextEdit>,
) -> Option<serde_json::Value> {
    let custom_val = edits
        .get(&field.key)
        .map(|e| e.text.trim().to_string())
        .unwrap_or_default();

    if field.options.is_some() {
        let is_multiselect = field.field_type.as_deref() == Some("multiselect");
        let single_ui = !is_multiselect || field.max_items == Some(1);

        if is_multiselect {
            let mut selected: Vec<String> = Vec::new();
            if single_ui {
                // Single-choice UI (multiselect with maxItems == 1): custom text and preset are
                // mutually exclusive, but serialized value is ALWAYS a JSON array!
                if field.custom && !custom_val.is_empty() {
                    selected.push(custom_val);
                } else if let Some(first) = draft
                    .multi_choices
                    .get(&field.key)
                    .and_then(|s| s.iter().next())
                {
                    selected.push(first.clone());
                }
            } else {
                if let Some(set) = draft.multi_choices.get(&field.key) {
                    // Preserve schema option ordering
                    for opt in field.options.as_deref().unwrap_or(&[]) {
                        if set.contains(&opt.value) {
                            selected.push(opt.value.clone());
                        }
                    }
                    for extra in set {
                        if !selected.contains(extra) {
                            selected.push(extra.clone());
                        }
                    }
                }
                if field.custom && !custom_val.is_empty() && !selected.contains(&custom_val) {
                    selected.push(custom_val);
                }
            }
            Some(serde_json::Value::Array(
                selected
                    .into_iter()
                    .map(serde_json::Value::String)
                    .collect(),
            ))
        } else {
            let picked = if field.custom && !custom_val.is_empty() {
                custom_val
            } else {
                draft
                    .single_choices
                    .get(&field.key)
                    .cloned()
                    .unwrap_or_default()
            };
            Some(serde_json::Value::String(picked))
        }
    } else if field.field_type.as_deref() == Some("boolean") {
        Some(serde_json::Value::Bool(
            draft.bool_choices.get(&field.key).copied().unwrap_or(false),
        ))
    } else if field.field_type.as_deref() == Some("integer") {
        if custom_val.is_empty() {
            None
        } else {
            custom_val
                .parse::<i64>()
                .ok()
                .map(|n| serde_json::Value::Number(serde_json::Number::from(n)))
        }
    } else if field.field_type.as_deref() == Some("number") {
        if custom_val.is_empty() {
            None
        } else {
            custom_val
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(serde_json::Value::Number)
        }
    } else {
        let raw = edits
            .get(&field.key)
            .map(|e| e.text.clone())
            .unwrap_or_default();
        Some(serde_json::Value::String(raw))
    }
}

/// Evaluates `QuestionField::when` conditional visibility rules using [`effective_field_value`].
pub fn field_is_visible(
    field: &QuestionField,
    all_fields: &[QuestionField],
    draft: &CheckinDraft,
    edits: &BTreeMap<String, TextEdit>,
) -> bool {
    if field.hidden {
        return false;
    }
    for cond in &field.when {
        let current = all_fields
            .iter()
            .find(|f| f.key == cond.key)
            .and_then(|other| effective_field_value(other, draft, edits));
        let eq = current.as_ref() == Some(&cond.value);
        let matches = if cond.op == "eq" { eq } else { !eq };
        if !matches {
            return false;
        }
    }
    true
}

/// Extracts non-`"none"` due options from the `"completed"` check-in field.
pub fn due_options_from_fields(fields: &[QuestionField]) -> Vec<&QuestionOption> {
    fields
        .iter()
        .find(|f| f.key == "completed")
        .and_then(|f| f.options.as_deref())
        .map(|opts| opts.iter().filter(|o| o.value != "none").collect())
        .unwrap_or_default()
}

/// Extracts non-`"none"` due options from [`CheckinState`].
pub fn due_options(checkin: &CheckinState) -> Vec<&QuestionOption> {
    due_options_from_fields(&checkin.fields)
}

// ---------------------------------------------------------------------------
// BriefingViewState
// ---------------------------------------------------------------------------

/// Live opacity handle driven by both a scroll threshold and keyboard focus so a hidden floating
/// button reveals itself when focused via Tab without rebuilding the view.
#[derive(Debug, Clone)]
pub(crate) struct ScrollRevealLive {
    pub opacity: Live<f32>,
    pub past_threshold: Rc<Cell<bool>>,
    pub focused: Rc<Cell<bool>>,
}

impl ScrollRevealLive {
    pub(crate) fn new() -> Self {
        Self {
            opacity: Live::new(0.0),
            past_threshold: Rc::new(Cell::new(false)),
            focused: Rc::new(Cell::new(false)),
        }
    }

    pub(crate) fn sync(&self) {
        let shown = self.past_threshold.get() || self.focused.get();
        self.opacity.set(f32::from(u8::from(shown)));
    }

    pub(crate) fn set_past_threshold(&self, past: bool) {
        self.past_threshold.set(past);
        self.sync();
    }

    pub(crate) fn set_focused(&self, focused: bool) {
        self.focused.set(focused);
        self.sync();
    }

    pub(crate) fn reset(&self) {
        self.past_threshold.set(false);
        self.focused.set(false);
        self.opacity.set(0.0);
    }
}

/// Complete UI state for the Morning/Evening/Live/Offline Briefing view.
#[derive(Debug, Clone)]
pub struct BriefingViewState {
    pub source: BriefingSource,
    pub appearance: Appearance,
    pub locale: Locale,
    pub temperature_unit: TemperatureUnit,
    /// Section-scoped active news category filters (`section_scope_key -> category`).
    pub active_news_categories: BTreeMap<String, String>,
    /// Section-scoped expanded news story keys.
    pub expanded_news_stories: BTreeMap<String, bool>,
    /// Section-scoped explicit open/closed overrides for collapsible task project groups.
    pub expanded_projects: BTreeMap<String, bool>,
    /// Section-scoped explicit open/closed overrides for collapsible task day groups.
    pub expanded_days: BTreeMap<String, bool>,
    /// Idea entry IDs currently awaiting server confirmation for `CloseIdea`.
    pub pending_ideas: BTreeSet<String>,
    /// Idea entry IDs confirmed closed by the server.
    pub closed_ideas: BTreeSet<String>,
    /// Per-idea error messages when `CloseIdea` fails, allowing retry.
    pub failed_ideas: BTreeMap<String, String>,
    /// Live handle shared between the scroll viewport, anchor pills, and desktop `SectionScrollRail`.
    pub section_rail: SectionRailState,
    /// Scroll/reading progress in `0.0..=1.0` (0.0 when at top or non-scrollable).
    pub reading_progress: f32,
    /// Real viewport visibility of the desk secretary hero (`briefing-desk-scene`), driven by
    /// Rune's `on_intersection` observer so the APNG animates whenever any part of the hero is
    /// visible on screen and pauses cleanly once scrolled fully out of view.
    pub desk_hero_visible: bool,
    /// Live rect (`[x, y, width, height]`) driving the 3px hairline reading progress fill without
    /// rebuilding the full briefing view tree on every scroll wheel tick.
    pub reading_progress_rect_live: Live<[f32; 4]>,
    /// Live percentage (`0.0..=100.0`) bound to the reading progress bar's accessible range value.
    pub reading_progress_pct_live: Live<f32>,
    /// Live opacity (`0.0` or `1.0`) for the top hairline reading progress bar.
    pub(crate) progress_bar_opacity: Live<f32>,
    /// Live focus-aware reveal for the phone Sections FAB (`> 0.08` or focused).
    pub(crate) mobile_fab_reveal: ScrollRevealLive,
    /// Last recorded vertical scroll offset for distinguishing downward reading from upward peeks.
    pub(crate) last_scroll_y: f32,
    /// Whether the floating phone Sections pill is tucked away while scrolling downward.
    pub(crate) mobile_fab_hidden_down: bool,
    /// Live focus-aware reveal for the desktop Back-to-top button (`> 0.15` or focused).
    pub(crate) back_to_top_reveal: ScrollRevealLive,
    /// Last measured height of `briefing-root` so `SectionScrollRail` centers accurately whether
    /// standalone or embedded beneath `gm_app`'s masthead.
    pub(crate) viewport_height: f32,
    /// Currently highlighted section index for the section picker.
    pub current_section: usize,
    /// Whether the section jump `DrawerSheet` is open.
    pub section_picker_open: bool,
    /// Whether the evening check-in pop-up is open. It opens by itself once per `form_id`.
    pub checkin_modal_open: bool,
    /// Check-ins that have popped up, and whether each has been closed since (`form_id -> closed`).
    pub checkin_seen_forms: BTreeMap<String, bool>,
    /// Per-form open/closed state so switching directly between forms never leaks visibility.
    pub(crate) checkin_form_open: BTreeMap<String, bool>,
    /// `preflight_<32-hex>` base ID that `checkin_details_edit` belongs to, retained across
    /// transient `None` polls so `preflight_A -> None -> preflight_A_1` keeps the typed note.
    pub(crate) checkin_note_base: Option<String>,
    /// Thank-you page after a check-in was saved (`done today` count). It outlives the check-in
    /// itself, which the server withdraws as soon as it starts writing.
    pub checkin_thanks: Option<usize>,
    /// Evening check-in draft state (automatically synced when `active_checkin()` is present).
    pub checkin_draft: Option<CheckinDraft>,
    /// Free-text details editor for evening check-in (preserved across `preflight_<id>_N` refreshes).
    pub checkin_details_edit: TextEdit,
    /// Per-field text editors for the active evening check-in (when generic).
    pub checkin_field_edits: BTreeMap<String, TextEdit>,
    /// Draft states for non-checkin `job.forms`, keyed by `form.id`.
    pub job_form_drafts: BTreeMap<String, CheckinDraft>,
    /// Per-form text editors for `job.forms`, keyed by `(form.id, field.key)`.
    pub job_form_edits: BTreeMap<String, BTreeMap<String, TextEdit>>,
    /// Pending permission reply request IDs awaiting server confirmation.
    pub pending_permissions: BTreeSet<String>,
    /// Confirmed permission reply request IDs.
    pub resolved_permissions: BTreeSet<String>,
    /// Error messages for failed permission replies (`request_id -> error`).
    pub failed_permissions: BTreeMap<String, String>,
    /// Optional decoded cached images (`src` or `small_src` -> loaded Rune `Image`).
    pub loaded_media: BTreeMap<String, Image>,
    /// Optional status label for an in-flight async action.
    pub pending_action: Option<String>,
    /// Optional dismissible toast banner `(message, tone)`.
    pub toast: Option<(String, BadgeTone)>,
    /// Optional override for `prefers_reduced_motion` (useful in deterministic tests).
    pub reduced_motion_override: Option<bool>,
    /// Whether `briefing_view` paints its own full-bleed `SceneBackdrop` (default `true` for
    /// standalone use; set to `false` when embedded inside `gm_app`'s shared backdrop).
    pub render_backdrop: bool,
    /// Optional secretary display name shown on the floating Quick Chat control (e.g. `"Aria"`).
    pub secretary_name: Option<String>,
    /// Secretary portrait variant shown on the floating Quick Chat control and Evening Check-in.
    pub secretary_avatar: SecretaryAvatar,
    /// Optional user-uploaded custom secretary profile portrait (`avatar == "custom"`).
    pub custom_avatar_profile: Option<Image>,
    /// Optional user-uploaded custom secretary day/night desk scene (`avatar == "custom"`).
    pub custom_desk_image: Option<Image>,
    /// Whether the active desk secretary avatar is confirmed (`true` on native/tests/Android;
    /// on `wasm32` starts `false` until bootstrap confirms the chosen avatar or custom image loads,
    /// preventing a transient default F1 flash/fetch for non-F1 or custom-avatar users).
    pub avatar_ready: bool,
    /// Suppresses floating Quick Chat / Sections pills (e.g. while an overlay drawer is open).
    pub hide_floating_controls: bool,
}

impl BriefingViewState {
    fn new_base(source: BriefingSource, appearance: Appearance, locale: Locale) -> Self {
        let mut state = Self {
            source,
            appearance,
            locale,
            temperature_unit: TemperatureUnit::Celsius,
            active_news_categories: BTreeMap::new(),
            expanded_news_stories: BTreeMap::new(),
            expanded_projects: BTreeMap::new(),
            expanded_days: BTreeMap::new(),
            pending_ideas: BTreeSet::new(),
            closed_ideas: BTreeSet::new(),
            failed_ideas: BTreeMap::new(),
            section_rail: SectionRailState::new(),
            reading_progress: 0.0,
            desk_hero_visible: true,
            reading_progress_rect_live: Live::new([0.0, 0.0, 0.0, 3.0]),
            reading_progress_pct_live: Live::new(0.0),
            progress_bar_opacity: Live::new(0.0),
            mobile_fab_reveal: ScrollRevealLive::new(),
            last_scroll_y: 0.0,
            mobile_fab_hidden_down: false,
            back_to_top_reveal: ScrollRevealLive::new(),
            viewport_height: 0.0,
            current_section: 0,
            section_picker_open: false,
            checkin_modal_open: false,
            checkin_seen_forms: BTreeMap::new(),
            checkin_form_open: BTreeMap::new(),
            checkin_note_base: None,
            checkin_thanks: None,
            checkin_draft: None,
            checkin_details_edit: TextEdit::new(""),
            checkin_field_edits: BTreeMap::new(),
            job_form_drafts: BTreeMap::new(),
            job_form_edits: BTreeMap::new(),
            pending_permissions: BTreeSet::new(),
            resolved_permissions: BTreeSet::new(),
            failed_permissions: BTreeMap::new(),
            loaded_media: BTreeMap::new(),
            pending_action: None,
            toast: None,
            reduced_motion_override: None,
            render_backdrop: true,
            secretary_name: None,
            secretary_avatar: SecretaryAvatar::F1,
            custom_avatar_profile: None,
            custom_desk_image: None,
            avatar_ready: !cfg!(all(
                target_arch = "wasm32",
                not(feature = "embedded-assets")
            )),
            hide_floating_controls: false,
        };
        state.sync_checkin_draft();
        state.sync_job_forms();
        state
    }

    pub fn from_edition(edition: EditionResponse, appearance: Appearance, locale: Locale) -> Self {
        Self::new_base(
            BriefingSource::Edition(Box::new(edition)),
            appearance,
            locale,
        )
    }

    pub fn from_preview(preview: PreviewResponse, appearance: Appearance, locale: Locale) -> Self {
        Self::new_base(
            BriefingSource::LivePreview(Box::new(preview)),
            appearance,
            locale,
        )
    }

    pub fn from_offline(snapshot: OfflineSnapshotResponse, locale: Locale) -> Self {
        let appearance = snapshot.appearance;
        Self::new_base(
            BriefingSource::Offline(Box::new(snapshot)),
            appearance,
            locale,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn waiting_room(
        kind: EditionKind,
        date: impl Into<String>,
        job: Option<BriefingJob>,
        queued_position: Option<u32>,
        queued_depth: Option<u32>,
        can_generate: bool,
        appearance: Appearance,
        locale: Locale,
    ) -> Self {
        Self::new_base(
            BriefingSource::WaitingRoom {
                kind,
                date: date.into(),
                job: job.map(Box::new),
                queued_position,
                queued_depth,
                can_generate,
            },
            appearance,
            locale,
        )
    }

    pub fn error(
        kind: EditionKind,
        date: Option<String>,
        message: impl Into<String>,
        appearance: Appearance,
        locale: Locale,
    ) -> Self {
        Self::new_base(
            BriefingSource::Error {
                kind,
                date,
                message: message.into(),
            },
            appearance,
            locale,
        )
    }

    /// Replaces the active briefing source, clearing section-scoped filters & disclosures when the
    /// edition `date` or `kind` changes, and syncing check-in / job form drafts (preserving the
    /// user's check-in details note across `preflight_<id>_N` task-list refreshes).
    pub fn set_source(&mut self, source: BriefingSource) {
        let prev_identity = (self.edition_kind(), self.date().to_string());
        self.source = source;
        let next_identity = (self.edition_kind(), self.date().to_string());

        if prev_identity != next_identity {
            self.active_news_categories.clear();
            self.expanded_news_stories.clear();
            self.expanded_projects.clear();
            self.expanded_days.clear();
            self.pending_ideas.clear();
            self.closed_ideas.clear();
            self.failed_ideas.clear();
            self.loaded_media.clear();
            self.pending_permissions.clear();
            self.resolved_permissions.clear();
            self.failed_permissions.clear();
            self.section_rail = SectionRailState::new();
            self.reading_progress = 0.0;
            self.desk_hero_visible = true;
            self.reading_progress_rect_live.set([0.0, 0.0, 0.0, 3.0]);
            self.reading_progress_pct_live.set(0.0);
            self.progress_bar_opacity.set(0.0);
            self.mobile_fab_reveal.reset();
            self.last_scroll_y = 0.0;
            self.mobile_fab_hidden_down = false;
            self.back_to_top_reveal.reset();
            self.current_section = 0;
            self.section_picker_open = false;
            self.checkin_thanks = None;
            self.checkin_note_base = None;
            self.checkin_details_edit = TextEdit::new("");
        } else {
            self.section_rail.invalidate_measurements();
        }
        self.sync_checkin_draft();
        self.sync_job_forms();
        let active_form = self.active_checkin().map(|c| c.form_id.clone());
        self.prune_checkin_history(active_form.as_deref());
    }

    fn prune_checkin_history(&mut self, active_form_id: Option<&str>) {
        const MAX_CHECKIN_FORMS: usize = 16;
        let is_protected = |id: &str| active_form_id == Some(id);
        for map in [&mut self.checkin_seen_forms, &mut self.checkin_form_open] {
            if map.len() <= MAX_CHECKIN_FORMS {
                continue;
            }
            let excess = map.len() - MAX_CHECKIN_FORMS;
            let to_remove: Vec<String> = map
                .keys()
                .filter(|k| !is_protected(k))
                .take(excess)
                .cloned()
                .collect();
            for k in to_remove {
                map.remove(&k);
            }
        }
    }

    /// Ensures `checkin_draft` matches the active [`CheckinState`] (if any), preserving the user's
    /// typed details note when a task-list refresh increments `preflight_<id>` -> `preflight_<id>_N`
    /// (even across a transient `None` poll), and restoring each form's own modal visibility.
    pub fn sync_checkin_draft(&mut self) {
        let checkin_opt = self.active_checkin().cloned();
        match checkin_opt {
            Some(checkin) => {
                let prev_form_id = self.checkin_draft.as_ref().map(|d| d.form_id.clone());
                let same_form = prev_form_id.as_deref() == Some(checkin.form_id.as_str());
                if !same_form {
                    let incoming_base = checkin_base_id(&checkin.form_id).map(str::to_string);
                    let prev_base = prev_form_id
                        .as_deref()
                        .and_then(checkin_base_id)
                        .or(self.checkin_note_base.as_deref());
                    let same_base = prev_base
                        .zip(incoming_base.as_deref())
                        .is_some_and(|(a, b)| a == b);

                    self.checkin_draft = Some(CheckinDraft::from_checkin(&checkin));
                    if !same_base {
                        self.checkin_details_edit = TextEdit::new("");
                    }
                    self.checkin_note_base = incoming_base;
                    self.checkin_field_edits.clear();
                    CheckinDraft::seed_text_defaults(
                        &checkin.fields,
                        &mut self.checkin_field_edits,
                    );
                    self.checkin_thanks = None;
                    match self.checkin_seen_forms.entry(checkin.form_id.clone()) {
                        Entry::Vacant(unseen) => {
                            unseen.insert(false);
                            self.checkin_form_open.insert(checkin.form_id.clone(), true);
                            self.checkin_modal_open = true;
                        }
                        Entry::Occupied(_) => {
                            self.checkin_modal_open = self
                                .checkin_form_open
                                .get(&checkin.form_id)
                                .copied()
                                .unwrap_or(false);
                        }
                    }
                } else {
                    if let Some(draft) = self.checkin_draft.as_mut() {
                        draft.clamp_position(&checkin.fields);
                    }
                    if let Entry::Vacant(unseen) =
                        self.checkin_seen_forms.entry(checkin.form_id.clone())
                    {
                        unseen.insert(false);
                        self.checkin_form_open.insert(checkin.form_id, true);
                        self.checkin_thanks = None;
                        self.checkin_modal_open = true;
                    }
                }
            }
            // A poll can withdraw the form just before the reply that saved it comes back.
            None if self
                .checkin_draft
                .as_ref()
                .is_some_and(|d| d.status == SubmissionStatus::Pending) => {}
            None => {
                self.checkin_draft = None;
                self.checkin_modal_open = false;
            }
        }
        let active_form = self.active_checkin().map(|c| c.form_id.clone());
        self.prune_checkin_history(active_form.as_deref());
    }

    pub fn open_checkin_modal(&mut self) {
        if let Some(form_id) = self.active_checkin().map(|c| c.form_id.clone()) {
            self.checkin_modal_open = true;
            self.checkin_form_open.insert(form_id.clone(), true);
            self.prune_checkin_history(Some(&form_id));
        } else {
            self.checkin_modal_open = false;
        }
    }

    /// Closes the check-in pop-up, keeping every answer for later.
    pub fn close_checkin_modal(&mut self) {
        self.checkin_thanks = None;
        self.checkin_modal_open = false;
        if let Some(form_id) = self
            .active_checkin()
            .map(|c| c.form_id.clone())
            .or_else(|| self.checkin_draft.as_ref().map(|d| d.form_id.clone()))
        {
            self.checkin_seen_forms.insert(form_id.clone(), true);
            self.checkin_form_open.insert(form_id.clone(), false);
            self.prune_checkin_history(Some(&form_id));
        }
    }

    /// Whether the check-in pop-up has something to show right now.
    pub fn is_checkin_modal_visible(&self) -> bool {
        self.checkin_thanks.is_some()
            || (self.checkin_modal_open && self.active_checkin().is_some())
    }

    /// Ensures drafts and text defaults exist for any pending non-checkin `job.forms`.
    pub fn sync_job_forms(&mut self) {
        let forms: Vec<QuestionForm> = self.pending_job_forms().into_iter().cloned().collect();
        let active_ids: BTreeSet<String> = forms.iter().map(|f| f.id.clone()).collect();
        self.job_form_drafts.retain(|id, _| active_ids.contains(id));
        self.job_form_edits.retain(|id, _| active_ids.contains(id));

        for form in forms {
            if !self.job_form_drafts.contains_key(&form.id) {
                self.job_form_drafts
                    .insert(form.id.clone(), CheckinDraft::from_question_form(&form));
            }
            let edits = self.job_form_edits.entry(form.id.clone()).or_default();
            CheckinDraft::seed_text_defaults(&form.fields, edits);
        }
    }

    /// Marks the active evening check-in submission as confirmed by the server, ignoring late
    /// callbacks that no longer match the pending draft. Returns `true` when accepted.
    pub fn on_checkin_succeeded(&mut self, form_id: &str) -> bool {
        let Some(d) = self.checkin_draft.as_mut() else {
            return false;
        };
        if d.form_id != form_id || d.status != SubmissionStatus::Pending {
            return false;
        }
        d.validation_error = None;
        d.status = SubmissionStatus::Succeeded;
        self.checkin_form_open.insert(form_id.to_string(), false);
        self.checkin_details_edit = TextEdit::new("");
        self.checkin_note_base = None;
        if self.checkin_modal_open {
            self.checkin_thanks = Some(d.sent_total);
            self.checkin_modal_open = false;
        }
        true
    }

    /// Records a check-in submission failure, re-enabling editing without losing answers and
    /// ignoring late callbacks that no longer match the pending draft. Returns `true` when
    /// accepted.
    pub fn on_checkin_failed(&mut self, form_id: &str, error: impl Into<String>) -> bool {
        let Some(d) = self.checkin_draft.as_mut() else {
            return false;
        };
        if d.form_id != form_id || d.status != SubmissionStatus::Pending {
            return false;
        }
        d.status = SubmissionStatus::Failed(error.into());
        true
    }

    /// Marks a generic job form submission as confirmed by the server.
    pub fn on_job_form_succeeded(&mut self, form_id: &str) {
        if let Some(d) = self.job_form_drafts.get_mut(form_id) {
            d.validation_error = None;
            d.status = SubmissionStatus::Succeeded;
        }
    }

    /// Records a generic job form submission failure, keeping answers editable for retry.
    pub fn on_job_form_failed(&mut self, form_id: &str, error: impl Into<String>) {
        if let Some(d) = self.job_form_drafts.get_mut(form_id) {
            d.status = SubmissionStatus::Failed(error.into());
        }
    }

    /// Marks a `CloseIdea` action as confirmed by the server.
    pub fn on_close_idea_succeeded(&mut self, entry_id: &str) {
        self.pending_ideas.remove(entry_id);
        self.failed_ideas.remove(entry_id);
        self.closed_ideas.insert(entry_id.to_string());
    }

    /// Rolls back a failed `CloseIdea` action and surfaces an inline error for retry.
    pub fn on_close_idea_failed(&mut self, entry_id: &str, error: impl Into<String>) {
        self.pending_ideas.remove(entry_id);
        self.failed_ideas.insert(entry_id.to_string(), error.into());
    }

    /// Marks a permission reply as confirmed by the server.
    pub fn on_permission_succeeded(&mut self, request_id: &str) {
        self.pending_permissions.remove(request_id);
        self.failed_permissions.remove(request_id);
        self.resolved_permissions.insert(request_id.to_string());
    }

    /// Rolls back a failed permission reply so the user can retry.
    pub fn on_permission_failed(&mut self, request_id: &str, error: impl Into<String>) {
        self.pending_permissions.remove(request_id);
        self.failed_permissions
            .insert(request_id.to_string(), error.into());
    }

    pub fn edition_kind(&self) -> EditionKind {
        match &self.source {
            BriefingSource::Edition(e) => e.kind,
            BriefingSource::LivePreview(p) => p.kind,
            BriefingSource::Offline(o) => o.kind,
            BriefingSource::WaitingRoom { kind, .. } | BriefingSource::Error { kind, .. } => *kind,
        }
    }

    pub fn is_night(&self) -> bool {
        self.edition_kind().is_night()
    }

    pub fn is_offline(&self) -> bool {
        matches!(self.source, BriefingSource::Offline(_))
    }

    pub fn resolved_theme(&self) -> Theme {
        resolve_theme(self.appearance, self.edition_kind())
    }

    pub fn ui_locale(&self) -> UiLocale {
        to_ui_locale(self.locale)
    }

    pub fn date(&self) -> &str {
        match &self.source {
            BriefingSource::Edition(e) => &e.date,
            BriefingSource::LivePreview(p) => &p.date,
            BriefingSource::Offline(o) => &o.date,
            BriefingSource::WaitingRoom { date, .. } => date,
            BriefingSource::Error { date, .. } => date.as_deref().unwrap_or(""),
        }
    }

    pub fn greeting(&self) -> &str {
        match &self.source {
            BriefingSource::Edition(e) => e
                .document
                .as_ref()
                .map(|d| d.greeting.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&e.greeting),
            BriefingSource::LivePreview(p) => &p.greeting,
            BriefingSource::Offline(o) => &o.greeting,
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error { .. } => "",
        }
    }

    pub fn opening(&self) -> &str {
        match &self.source {
            BriefingSource::Edition(e) => e
                .document
                .as_ref()
                .map(|d| d.opening.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&e.opening),
            BriefingSource::LivePreview(p) => &p.opening,
            BriefingSource::Offline(o) => &o.opening,
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error { .. } => "",
        }
    }

    pub fn closing(&self) -> &str {
        match &self.source {
            BriefingSource::Edition(e) => e
                .document
                .as_ref()
                .map(|d| d.closing.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&e.closing),
            BriefingSource::LivePreview(p) => &p.closing,
            BriefingSource::Offline(o) => &o.closing,
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error { .. } => "",
        }
    }

    pub fn sections(&self) -> &[BriefingSection] {
        match &self.source {
            BriefingSource::Edition(e) => {
                if let Some(doc) = &e.document
                    && !doc.sections.is_empty()
                {
                    &doc.sections
                } else {
                    &e.sections
                }
            }
            BriefingSource::LivePreview(p) => p.resolved_sections(),
            BriefingSource::Offline(o) => &o.sections,
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error { .. } => &[],
        }
    }

    pub fn week_days(&self) -> &[WeekDayChip] {
        match &self.source {
            BriefingSource::Edition(e) => &e.week_days,
            _ => &[],
        }
    }

    pub fn plan_items(&self) -> &[PreviewPlanItem] {
        match &self.source {
            BriefingSource::LivePreview(p) => &p.plan,
            _ => &[],
        }
    }

    pub fn active_job(&self) -> Option<&BriefingJob> {
        if self.is_offline() {
            return None;
        }
        match &self.source {
            BriefingSource::Edition(e) => e.status.as_ref(),
            BriefingSource::LivePreview(p) => Some(&p.job),
            BriefingSource::WaitingRoom { job, .. } => job.as_deref(),
            _ => None,
        }
    }

    pub fn active_checkin(&self) -> Option<&CheckinState> {
        if self.is_offline() {
            return None;
        }
        match &self.source {
            BriefingSource::Edition(e) => e.checkin.as_ref().filter(|c| c.active),
            BriefingSource::LivePreview(p) => p.checkin.as_ref().filter(|c| c.active),
            _ => None,
        }
    }

    /// Pending non-checkin `job.forms` awaiting user input during generation.
    pub fn pending_job_forms(&self) -> Vec<&QuestionForm> {
        let Some(job) = self.active_job() else {
            return Vec::new();
        };
        let active_checkin_id = self.active_checkin().map(|c| c.form_id.as_str());
        job.forms
            .iter()
            .filter(|f| Some(f.id.as_str()) != active_checkin_id)
            .collect()
    }

    pub fn toggle_temperature_unit(&mut self) {
        self.temperature_unit = match self.temperature_unit {
            TemperatureUnit::Celsius => TemperatureUnit::Fahrenheit,
            TemperatureUnit::Fahrenheit => TemperatureUnit::Celsius,
        };
    }

    pub fn set_temperature_unit(&mut self, unit: TemperatureUnit) {
        self.temperature_unit = unit;
    }

    /// Configures the secretary display name and portrait avatar for the floating Quick Chat
    /// control and Evening Check-in prompt.
    pub fn set_secretary(&mut self, name: Option<String>, avatar: SecretaryAvatar) {
        self.secretary_name = name.filter(|n| !n.trim().is_empty());
        self.secretary_avatar = avatar;
    }

    pub fn active_news_category(&self, section_scope: &str) -> Option<&str> {
        self.active_news_categories
            .get(section_scope)
            .map(String::as_str)
    }

    pub fn set_news_category(
        &mut self,
        section_scope: impl Into<String>,
        category: Option<String>,
    ) {
        let key = section_scope.into();
        match category {
            Some(cat) => {
                self.active_news_categories.insert(key, cat);
            }
            None => {
                self.active_news_categories.remove(&key);
            }
        }
    }

    pub fn is_news_story_expanded(&self, key: &str, default_open: bool) -> bool {
        self.expanded_news_stories
            .get(key)
            .copied()
            .unwrap_or(default_open)
    }

    pub fn toggle_news_story(&mut self, key: String, default_open: bool) {
        let current = self.is_news_story_expanded(&key, default_open);
        self.expanded_news_stories.insert(key, !current);
    }

    pub fn is_project_open(&self, key: &str, default_open: bool) -> bool {
        self.expanded_projects
            .get(key)
            .copied()
            .unwrap_or(default_open)
    }

    pub fn toggle_project(&mut self, key: String, default_open: bool) {
        let current = self.is_project_open(&key, default_open);
        self.expanded_projects.insert(key, !current);
    }

    pub fn is_day_open(&self, key: &str, default_open: bool) -> bool {
        self.expanded_days.get(key).copied().unwrap_or(default_open)
    }

    pub fn toggle_day(&mut self, key: String, default_open: bool) {
        let current = self.is_day_open(&key, default_open);
        self.expanded_days.insert(key, !current);
    }

    /// Updates whether the desk secretary hero (`briefing-desk-scene`) currently intersects the
    /// visible scroll viewport.
    pub fn set_desk_hero_visible(&mut self, visible: bool) {
        self.desk_hero_visible = visible;
    }

    /// Returns `true` when the desk secretary APNG hero is currently visible on screen.
    pub fn is_desk_hero_visible(&self) -> bool {
        self.desk_hero_visible
    }

    pub fn set_reading_progress(&mut self, progress: f32) {
        let clamped = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.reading_progress = clamped;
        self.reading_progress_pct_live
            .set((clamped * 100.0).round());
        self.progress_bar_opacity
            .set(f32::from(u8::from(clamped > 0.005)));
        self.mobile_fab_reveal.set_past_threshold(clamped > 0.08);
        if clamped <= 0.08 {
            self.last_scroll_y = 0.0;
            self.mobile_fab_hidden_down = false;
        }
        self.back_to_top_reveal.set_past_threshold(clamped > 0.15);
    }

    /// Updates normalized reading progress and synchronizes the live hairline progress bar rect.
    pub fn set_scroll_progress(&mut self, progress: f32, viewport_w: f32) {
        self.set_reading_progress(progress);
        let fill_w = if viewport_w.is_finite() && viewport_w > 0.0 {
            (viewport_w * self.reading_progress).clamp(0.0, viewport_w)
        } else {
            0.0
        };
        self.reading_progress_rect_live.set([0.0, 0.0, fill_w, 3.0]);
    }

    /// Returns a mutable reference to the text editor for a check-in field key.
    pub fn checkin_field_edit_mut(&mut self, key: &str) -> &mut TextEdit {
        if !self.checkin_field_edits.contains_key(key) {
            self.checkin_field_edits
                .insert(key.to_string(), TextEdit::new(""));
        }
        self.checkin_field_edits
            .get_mut(key)
            .expect("inserted above")
    }

    /// Returns a mutable reference to the text editor for a generic `job.forms` field.
    pub fn job_form_edit_mut(&mut self, form_id: &str, field_key: &str) -> &mut TextEdit {
        let map = self.job_form_edits.entry(form_id.to_string()).or_default();
        if !map.contains_key(field_key) {
            map.insert(field_key.to_string(), TextEdit::new(""));
        }
        map.get_mut(field_key).expect("inserted above")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkin_history_cap_bounds_repeated_revisions_of_same_base_id() {
        let mut st = BriefingViewState::waiting_room(
            EditionKind::Gn,
            "2026-10-10".to_string(),
            None,
            None,
            None,
            false,
            Appearance::default(),
            Locale::En,
        );
        for rev in 1..=25 {
            let fid = format!("preflight_abc123_{rev}");
            st.checkin_seen_forms.insert(fid.clone(), true);
            st.checkin_form_open.insert(fid.clone(), false);
            st.prune_checkin_history(Some(&fid));
        }
        assert!(st.checkin_seen_forms.len() <= 16);
        assert!(st.checkin_form_open.len() <= 16);
        assert!(st.checkin_seen_forms.contains_key("preflight_abc123_25"));
        assert!(st.checkin_form_open.contains_key("preflight_abc123_25"));
    }
}
