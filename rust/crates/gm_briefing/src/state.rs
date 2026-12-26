//! Pure state, typed action boundary, evening check-in draft state, and `gm_core` ↔ `gm_ui`
//! appearance conversion helpers for `gm_briefing`.

use std::collections::{BTreeMap, BTreeSet};

use gm_core::appearance::{
    AppRoute, Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind,
};
use gm_core::briefing::{
    BriefingJob, BriefingSection, CheckinState, EditionResponse, OfflineSnapshotResponse,
    PreviewPlanItem, PreviewResponse, WeekDayChip,
};
use gm_core::chat::{QuestionField, QuestionOption};
use gm_core::format::TemperatureUnit;
use gm_core::i18n::Translator;
use gm_ui::theme::{
    Appearance as UiAppearance, DayScheme as UiDayScheme, Locale as UiLocale,
    NightScheme as UiNightScheme, StyleKind as UiStyleKind, Theme,
};
use gm_ui::widgets::BadgeTone;
use rune::TextEdit;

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
    /// Recoverable load or network error state.
    Error(String),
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
        note: String,
    },
    Recover {
        job_id: String,
    },
    SubmitCheckin {
        job_id: String,
        request_id: String,
        answers: BTreeMap<String, serde_json::Value>,
    },
    CloseIdea {
        entry_id: String,
    },
    OpenExternalUrl(String),
    Navigate(AppRoute),
    OpenQuickChat {
        prompt: Option<String>,
    },
    ScrollToSection(usize),
}

// ---------------------------------------------------------------------------
// Evening Check-in Draft State
// ---------------------------------------------------------------------------

/// Structured wizard steps for GoodMorning's evening check-in (`browser.js::nightCheckin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckinStep {
    Due,
    Early,
    Tidy,
    Details,
}

/// Local interactive draft state for an active [`CheckinState`] form.
#[derive(Debug, Clone)]
pub struct CheckinDraft {
    pub form_id: String,
    pub step_index: usize,
    pub due_index: usize,
    /// `option.value -> done (true) / not done (false)` for `"completed"` field.
    pub verdicts: BTreeMap<String, bool>,
    /// Selected values for `"completed_longterm"` (early finishes & rest-day extras).
    pub early: BTreeSet<String>,
    /// `field.key -> chosen option.value` for stale-task `tidy == true` fields.
    pub tidy: BTreeMap<String, String>,
    /// Generic single-select answers (`field.key -> option.value`).
    pub single_choices: BTreeMap<String, String>,
    /// Generic multi-select answers (`field.key -> selected values`).
    pub multi_choices: BTreeMap<String, BTreeSet<String>>,
    /// Generic boolean toggles (`field.key -> bool`).
    pub bool_choices: BTreeMap<String, bool>,
    /// Optional validation message shown before submission.
    pub validation_error: Option<String>,
    /// True after user submits while waiting for server refresh.
    pub submitted: bool,
}

impl CheckinDraft {
    /// Initializes a draft from a [`CheckinState`], populating field defaults cleanly.
    pub fn from_checkin(checkin: &CheckinState) -> Self {
        let mut draft = Self {
            form_id: checkin.form_id.clone(),
            step_index: 0,
            due_index: 0,
            verdicts: BTreeMap::new(),
            early: BTreeSet::new(),
            tidy: BTreeMap::new(),
            single_choices: BTreeMap::new(),
            multi_choices: BTreeMap::new(),
            bool_choices: BTreeMap::new(),
            validation_error: None,
            submitted: false,
        };
        for field in &checkin.fields {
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
                    }
                } else if let Some(s) = def.as_str() {
                    draft
                        .single_choices
                        .insert(field.key.clone(), s.to_string());
                }
            }
        }
        draft
    }

    /// Returns whether this check-in uses GoodMorning's structured evening check-in wizard
    /// (`completed`, `completed_longterm`, `tidy`, or `details` fields).
    pub fn is_structured_evening_checkin(checkin: &CheckinState) -> bool {
        checkin.fields.iter().any(|f| {
            f.key == "completed" || f.key == "completed_longterm" || f.key == "details" || f.tidy
        })
    }

    /// Computes the ordered wizard steps present in `checkin`.
    pub fn steps(checkin: &CheckinState) -> Vec<CheckinStep> {
        let due_count = due_options(checkin).len();
        let has_early = checkin.fields.iter().any(|f| {
            f.key == "completed_longterm" && f.options.as_ref().is_some_and(|o| !o.is_empty())
        });
        let has_tidy = checkin.fields.iter().any(|f| f.tidy);
        let mut steps = Vec::new();
        if due_count > 0 {
            steps.push(CheckinStep::Due);
        }
        if has_early {
            steps.push(CheckinStep::Early);
        }
        if has_tidy {
            steps.push(CheckinStep::Tidy);
        }
        steps.push(CheckinStep::Details);
        steps
    }

    /// Builds the serialized JSON answer payload matching `browser.js::nightCheckin` and
    /// `questions.js::secretaryQuestion`.
    pub fn build_answers(
        &self,
        checkin: &CheckinState,
        details_text: &str,
        custom_texts: &BTreeMap<String, TextEdit>,
    ) -> Result<BTreeMap<String, serde_json::Value>, String> {
        let mut answer = BTreeMap::new();

        if Self::is_structured_evening_checkin(checkin) {
            for field in &checkin.fields {
                answer.insert(field.key.clone(), serde_json::Value::String(String::new()));
            }
            if let Some(due_field) = checkin.fields.iter().find(|f| f.key == "completed") {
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
            if let Some(early_field) = checkin
                .fields
                .iter()
                .find(|f| f.key == "completed_longterm")
            {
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
            for field in checkin.fields.iter().filter(|f| f.tidy) {
                let choice = self.tidy.get(&field.key).cloned().unwrap_or_default();
                answer.insert(field.key.clone(), serde_json::Value::String(choice));
            }
            if let Some(details_field) = checkin.fields.iter().find(|f| f.key == "details") {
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

        // Generic QuestionForm encoding & validation
        for field in &checkin.fields {
            if field.hidden || !field_is_visible(field, self, custom_texts) {
                continue;
            }
            let custom_val = custom_texts
                .get(&field.key)
                .map(|e| e.text.trim().to_string())
                .unwrap_or_default();

            if field.options.is_some() {
                let is_multi = field.field_type.as_deref() == Some("multiselect")
                    && field.max_items != Some(1);
                if is_multi {
                    let mut selected: Vec<String> = self
                        .multi_choices
                        .get(&field.key)
                        .map(|s| s.iter().cloned().collect())
                        .unwrap_or_default();
                    if field.custom && !custom_val.is_empty() {
                        selected.push(custom_val);
                    }
                    let min = field.min_items.unwrap_or(usize::from(field.required));
                    if selected.len() < min {
                        return Err("Please answer the required questions.".to_string());
                    }
                    if let Some(max) = field.max_items
                        && selected.len() > max
                    {
                        return Err(format!("Please select at most {max} answers."));
                    }
                    answer.insert(
                        field.key.clone(),
                        serde_json::Value::Array(
                            selected
                                .into_iter()
                                .map(serde_json::Value::String)
                                .collect(),
                        ),
                    );
                } else {
                    let picked = if field.custom && !custom_val.is_empty() {
                        custom_val
                    } else {
                        self.single_choices
                            .get(&field.key)
                            .cloned()
                            .unwrap_or_default()
                    };
                    if field.required && picked.is_empty() {
                        return Err("Please answer the required questions.".to_string());
                    }
                    answer.insert(field.key.clone(), serde_json::Value::String(picked));
                }
            } else if field.field_type.as_deref() == Some("boolean") {
                let val = self.bool_choices.get(&field.key).copied().unwrap_or(false);
                answer.insert(field.key.clone(), serde_json::Value::Bool(val));
            } else {
                if field.required && custom_val.is_empty() {
                    return Err("Please answer the required questions.".to_string());
                }
                answer.insert(field.key.clone(), serde_json::Value::String(custom_val));
            }
        }
        Ok(answer)
    }
}

/// Evaluates `QuestionField::when` conditional visibility rules.
pub fn field_is_visible(
    field: &QuestionField,
    draft: &CheckinDraft,
    custom_texts: &BTreeMap<String, TextEdit>,
) -> bool {
    if field.hidden {
        return false;
    }
    for cond in &field.when {
        let current = if let Some(v) = draft.single_choices.get(&cond.key) {
            serde_json::Value::String(v.clone())
        } else if let Some(b) = draft.bool_choices.get(&cond.key) {
            serde_json::Value::Bool(*b)
        } else if let Some(ed) = custom_texts.get(&cond.key) {
            serde_json::Value::String(ed.text.trim().to_string())
        } else {
            serde_json::Value::String(String::new())
        };
        let eq = current == cond.value;
        let matches = if cond.op == "eq" { eq } else { !eq };
        if !matches {
            return false;
        }
    }
    true
}

/// Extracts non-`"none"` due options from the `"completed"` check-in field.
pub fn due_options(checkin: &CheckinState) -> Vec<&QuestionOption> {
    checkin
        .fields
        .iter()
        .find(|f| f.key == "completed")
        .and_then(|f| f.options.as_deref())
        .map(|opts| opts.iter().filter(|o| o.value != "none").collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// BriefingViewState
// ---------------------------------------------------------------------------

/// Complete UI state for the Morning/Evening/Live/Offline Briefing view.
#[derive(Debug, Clone)]
pub struct BriefingViewState {
    pub source: BriefingSource,
    pub appearance: Appearance,
    pub locale: Locale,
    pub temperature_unit: TemperatureUnit,
    /// Active news category filter (`None` = show all categories).
    pub active_news_category: Option<String>,
    /// Expanded news story keys (defaulting to expanded for the first preview stories).
    pub expanded_news_stories: BTreeMap<String, bool>,
    /// Whether "Show all stories" is expanded for a given news section ID.
    pub expanded_news_sections: BTreeSet<String>,
    /// Explicit open/closed state overrides for collapsible task project groups.
    pub expanded_projects: BTreeMap<String, bool>,
    /// Explicit open/closed state overrides for collapsible task day groups.
    pub expanded_days: BTreeMap<String, bool>,
    /// Idea entry IDs optimistically marked closed by the user.
    pub closed_ideas: BTreeSet<String>,
    /// Scroll/reading progress in `0.0..=1.0`.
    pub reading_progress: f32,
    /// Currently highlighted section index for the section picker.
    pub current_section: usize,
    /// Whether the section jump `DrawerSheet` is open.
    pub section_picker_open: bool,
    /// Whether the regenerate-with-note inline panel is open.
    pub regenerate_panel_open: bool,
    /// Free-text note for regenerating the briefing.
    pub regenerate_note: TextEdit,
    /// Evening check-in draft state (automatically synced when `checkin()` is active).
    pub checkin_draft: Option<CheckinDraft>,
    /// Free-text details editor for evening check-in (kept directly on state for panic-free lenses).
    pub checkin_details_edit: TextEdit,
    /// Per-field text editors for generic `QuestionForm` fields & custom answers.
    pub checkin_field_edits: BTreeMap<String, TextEdit>,
    /// Optional status label for an in-flight async action (e.g., `"Submitting check-in..."`).
    pub pending_action: Option<String>,
    /// Optional dismissible toast banner `(message, tone)`.
    pub toast: Option<(String, BadgeTone)>,
    /// Optional override for `prefers_reduced_motion` (useful in deterministic tests).
    pub reduced_motion_override: Option<bool>,
}

impl BriefingViewState {
    pub fn from_edition(edition: EditionResponse, appearance: Appearance, locale: Locale) -> Self {
        let checkin_draft = edition
            .checkin
            .as_ref()
            .filter(|c| c.active)
            .map(CheckinDraft::from_checkin);
        Self {
            source: BriefingSource::Edition(Box::new(edition)),
            appearance,
            locale,
            temperature_unit: TemperatureUnit::Celsius,
            active_news_category: None,
            expanded_news_stories: BTreeMap::new(),
            expanded_news_sections: BTreeSet::new(),
            expanded_projects: BTreeMap::new(),
            expanded_days: BTreeMap::new(),
            closed_ideas: BTreeSet::new(),
            reading_progress: 0.0,
            current_section: 0,
            section_picker_open: false,
            regenerate_panel_open: false,
            regenerate_note: TextEdit::new(""),
            checkin_draft,
            checkin_details_edit: TextEdit::new(""),
            checkin_field_edits: BTreeMap::new(),
            pending_action: None,
            toast: None,
            reduced_motion_override: None,
        }
    }

    pub fn from_preview(preview: PreviewResponse, appearance: Appearance, locale: Locale) -> Self {
        let checkin_draft = preview
            .checkin
            .as_ref()
            .filter(|c| c.active)
            .map(CheckinDraft::from_checkin);
        Self {
            source: BriefingSource::LivePreview(Box::new(preview)),
            appearance,
            locale,
            temperature_unit: TemperatureUnit::Celsius,
            active_news_category: None,
            expanded_news_stories: BTreeMap::new(),
            expanded_news_sections: BTreeSet::new(),
            expanded_projects: BTreeMap::new(),
            expanded_days: BTreeMap::new(),
            closed_ideas: BTreeSet::new(),
            reading_progress: 0.0,
            current_section: 0,
            section_picker_open: false,
            regenerate_panel_open: false,
            regenerate_note: TextEdit::new(""),
            checkin_draft,
            checkin_details_edit: TextEdit::new(""),
            checkin_field_edits: BTreeMap::new(),
            pending_action: None,
            toast: None,
            reduced_motion_override: None,
        }
    }

    pub fn from_offline(snapshot: OfflineSnapshotResponse, locale: Locale) -> Self {
        let appearance = snapshot.appearance;
        Self {
            source: BriefingSource::Offline(Box::new(snapshot)),
            appearance,
            locale,
            temperature_unit: TemperatureUnit::Celsius,
            active_news_category: None,
            expanded_news_stories: BTreeMap::new(),
            expanded_news_sections: BTreeSet::new(),
            expanded_projects: BTreeMap::new(),
            expanded_days: BTreeMap::new(),
            closed_ideas: BTreeSet::new(),
            reading_progress: 0.0,
            current_section: 0,
            section_picker_open: false,
            regenerate_panel_open: false,
            regenerate_note: TextEdit::new(""),
            checkin_draft: None,
            checkin_details_edit: TextEdit::new(""),
            checkin_field_edits: BTreeMap::new(),
            pending_action: None,
            toast: None,
            reduced_motion_override: None,
        }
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
        Self {
            source: BriefingSource::WaitingRoom {
                kind,
                date: date.into(),
                job: job.map(Box::new),
                queued_position,
                queued_depth,
                can_generate,
            },
            appearance,
            locale,
            temperature_unit: TemperatureUnit::Celsius,
            active_news_category: None,
            expanded_news_stories: BTreeMap::new(),
            expanded_news_sections: BTreeSet::new(),
            expanded_projects: BTreeMap::new(),
            expanded_days: BTreeMap::new(),
            closed_ideas: BTreeSet::new(),
            reading_progress: 0.0,
            current_section: 0,
            section_picker_open: false,
            regenerate_panel_open: false,
            regenerate_note: TextEdit::new(""),
            checkin_draft: None,
            checkin_details_edit: TextEdit::new(""),
            checkin_field_edits: BTreeMap::new(),
            pending_action: None,
            toast: None,
            reduced_motion_override: None,
        }
    }

    pub fn error(message: impl Into<String>, appearance: Appearance, locale: Locale) -> Self {
        Self {
            source: BriefingSource::Error(message.into()),
            appearance,
            locale,
            temperature_unit: TemperatureUnit::Celsius,
            active_news_category: None,
            expanded_news_stories: BTreeMap::new(),
            expanded_news_sections: BTreeSet::new(),
            expanded_projects: BTreeMap::new(),
            expanded_days: BTreeMap::new(),
            closed_ideas: BTreeSet::new(),
            reading_progress: 0.0,
            current_section: 0,
            section_picker_open: false,
            regenerate_panel_open: false,
            regenerate_note: TextEdit::new(""),
            checkin_draft: None,
            checkin_details_edit: TextEdit::new(""),
            checkin_field_edits: BTreeMap::new(),
            pending_action: None,
            toast: None,
            reduced_motion_override: None,
        }
    }

    /// Replaces the active briefing source and re-synchronizes check-in draft state if needed.
    pub fn set_source(&mut self, source: BriefingSource) {
        self.source = source;
        self.sync_checkin_draft();
    }

    /// Ensures `checkin_draft` matches the active [`CheckinState`] (if any).
    pub fn sync_checkin_draft(&mut self) {
        match self.active_checkin() {
            Some(checkin) => {
                let needs_init = self
                    .checkin_draft
                    .as_ref()
                    .is_none_or(|d| d.form_id != checkin.form_id);
                if needs_init {
                    self.checkin_draft = Some(CheckinDraft::from_checkin(checkin));
                    self.checkin_details_edit = TextEdit::new("");
                    self.checkin_field_edits.clear();
                }
            }
            None => {
                self.checkin_draft = None;
            }
        }
    }

    pub fn edition_kind(&self) -> EditionKind {
        match &self.source {
            BriefingSource::Edition(e) => e.kind,
            BriefingSource::LivePreview(p) => p.kind,
            BriefingSource::Offline(o) => o.kind,
            BriefingSource::WaitingRoom { kind, .. } => *kind,
            BriefingSource::Error(_) => EditionKind::Gm,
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
            BriefingSource::Error(_) => "",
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
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error(_) => "",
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
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error(_) => "",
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
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error(_) => "",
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
            BriefingSource::WaitingRoom { .. } | BriefingSource::Error(_) => &[],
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

    pub fn toggle_temperature_unit(&mut self) {
        self.temperature_unit = match self.temperature_unit {
            TemperatureUnit::Celsius => TemperatureUnit::Fahrenheit,
            TemperatureUnit::Fahrenheit => TemperatureUnit::Celsius,
        };
    }

    pub fn set_temperature_unit(&mut self, unit: TemperatureUnit) {
        self.temperature_unit = unit;
    }

    pub fn set_news_category(&mut self, category: Option<String>) {
        self.active_news_category = category;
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

    pub fn set_reading_progress(&mut self, progress: f32) {
        self.reading_progress = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Returns a mutable reference to the text editor for a generic check-in field key.
    pub fn checkin_field_edit_mut(&mut self, key: &str) -> &mut TextEdit {
        if !self.checkin_field_edits.contains_key(key) {
            self.checkin_field_edits
                .insert(key.to_string(), TextEdit::new(""));
        }
        self.checkin_field_edits
            .get_mut(key)
            .expect("inserted above")
    }
}
