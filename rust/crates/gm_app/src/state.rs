//! Unified GoodMorning Rune application state, secondary view states, and typed [`AppCommand`]
//! boundary (`gm_app::state`).
//!
//! Platform hosts (Web WASM, Android `RuneActivity`, Desktop native, and headless tests) interact
//! with [`GoodMorningAppState`] exclusively by:
//! 1. Feeding typed JSON API responses into `apply_*` methods, and
//! 2. Draining outbound [`AppCommand`]s via [`GoodMorningAppState::drain_commands`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use gm_briefing::{BriefingAction, BriefingSource, BriefingViewState};
use gm_chat::{ChatAction, ChatViewState, state::secretary_avatar_from_id};
use gm_core::appearance::{AppRoute, Appearance, EditionKind, Locale};
use gm_core::bootstrap::{BootstrapResponse, ReleaseStatus};
use gm_core::briefing::{EditionResponse, OfflineSnapshotResponse, PreviewResponse};
use gm_core::chat::{ChatDetailResponse, ChatListResponse};
use gm_core::client::ApiError;
use gm_core::format::TemperatureUnit;
use gm_core::i18n::Translator;
use gm_core::schedule::{
    ScheduleMode, ScheduleResponse, ScheduleTickRequest, ScheduleTickResponse,
};
use gm_core::secondary::{
    AboutMePatchRequest, AboutMePatchResponse, AboutMeResponse, ActivityItem, ActivityResponse,
    LettersResponse, LocationSaveRequest, LocationSaveResponse, LocationSearchResponse,
    LocationSearchResult, LocationSettings, PatchNotesDocument, QueueItem, QueueStatusResponse,
    ReleaseInfoResponse, ReleaseSeenResponse,
};
use gm_schedule::{ScheduleAction, ScheduleViewState};
use gm_ui::assets::{AssetRegistry, SecretaryAvatar};
use gm_ui::motion::SlideDirection;
use gm_ui::theme::{Locale as UiLocale, Theme};
use rune::TextEdit;

use crate::{EMBEDDED_PATCH_NOTES_JSON, resolve_theme, to_ui_locale, tr, tr_or};

/// Location search debounce delay (milliseconds), matching `assets/web/location.js`.
pub const LOCATION_DEBOUNCE_MS: u32 = 350;

/// Validates an external URL before emitting [`AppCommand::OpenExternalUrl`].
///
/// Permits only credential-free `http:`, `https:`, and `mailto:` URLs, rejecting whitespace,
/// control characters, backslashes, angle brackets, `javascript:`/`data:`/`file:`, and embedded
/// userinfo (`user:pass@host`).
pub fn is_safe_external_url(raw: &str) -> bool {
    gm_briefing::is_safe_external_url(raw)
}

/// Validates a same-origin authentication route before emitting [`AppCommand::OpenAuthRoute`].
pub fn is_safe_auth_route(path: &str) -> bool {
    matches!(path, "/login" | "/change-password" | "/logout")
}

/// Parses GoodMorning's bundled `assets/web/patch-notes.json` once and caches it.
pub fn bundled_patch_notes() -> &'static PatchNotesDocument {
    static DOC: OnceLock<PatchNotesDocument> = OnceLock::new();
    DOC.get_or_init(|| serde_json::from_str(EMBEDDED_PATCH_NOTES_JSON).unwrap_or_default())
}

// ---------------------------------------------------------------------------
// Typed Outbound Command Boundary
// ---------------------------------------------------------------------------

/// Typed commands emitted by [`GoodMorningAppState`] to its platform host (Web WASM / Android /
/// Desktop / headless tests).
#[derive(Debug, Clone, PartialEq)]
pub enum AppCommand {
    Navigate(AppRoute),
    FetchBootstrap {
        page: Option<String>,
    },
    FetchEdition {
        date: Option<String>,
        kind: EditionKind,
    },
    FetchPreview {
        job_id: String,
        after: Option<usize>,
    },
    FetchOffline(EditionKind),
    FetchSchedule {
        mode: ScheduleMode,
        offset: i32,
    },
    SubmitScheduleTick(ScheduleTickRequest),
    FetchLetters,
    FetchLetter {
        week: String,
    },
    FetchAboutMe,
    SaveAboutMe(AboutMePatchRequest),
    FetchActivity,
    FetchQueue,
    SearchLocation {
        query: String,
    },
    SaveLocation(LocationSaveRequest),
    SaveAppearance(Appearance),
    SaveLanguage(Locale),
    SaveTemperatureUnit(TemperatureUnit),
    MarkReleaseSeen {
        version: String,
    },
    OpenExternalUrl(String),
    OpenAuthRoute(String),
    SignOut,
    TogglePushNotifications(bool),
    Briefing(BriefingAction),
    Schedule(ScheduleAction),
    Chat(ChatAction),
}

// ---------------------------------------------------------------------------
// Global Overlays & Modal States
// ---------------------------------------------------------------------------

/// Active full-app modal overlay drawer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ActiveOverlay {
    #[default]
    None,
    Settings,
    Activity,
    Location,
    PatchNotes,
}

/// Global authentication prompt triggered by HTTP 401 or HTTP 403 (`Password change required`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthPromptKind {
    /// HTTP 401 — sign-in required (`/login`).
    Unauthorized,
    /// HTTP 403 — temporary password must be replaced (`/change-password`).
    PasswordChangeRequired,
}

/// Global HTTP 503 maintenance notice overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaintenanceOverlay {
    pub message: Option<String>,
    pub retry_after: Option<u64>,
}

/// Weekly Letters route state (`GET /api/letters`, `GET /api/letters/<week>`).
#[derive(Debug, Clone, Default)]
pub struct LettersViewState {
    pub data: Option<LettersResponse>,
    pub selected_week: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
}

impl LettersViewState {
    pub fn apply_response(&mut self, resp: LettersResponse) {
        let active_week = resp
            .letter
            .as_ref()
            .map(|l| l.week.clone())
            .or_else(|| resp.latest_week.clone())
            .or_else(|| resp.weeks.first().map(|w| w.week.clone()));
        self.selected_week = active_week;
        self.data = Some(resp);
        self.loading = false;
        self.error = None;
    }

    pub fn set_error(&mut self, msg: impl Into<String>) {
        self.loading = false;
        self.error = Some(msg.into());
    }
}

/// Per-field save feedback for the About Me editor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum AboutMeFieldStatus {
    #[default]
    Idle,
    Pending,
    Saved(String),
    Failed(String),
}

/// Active in-place editor session on `/about-me` (preserved across failed saves so unsaved edits
/// are never lost).
#[derive(Clone)]
pub struct AboutMeEditSession {
    pub field: String,
    pub text: TextEdit,
    pub multiline: bool,
    pub max_length: Option<usize>,
    pub requires_revision: bool,
    pub selected_choice: String,
    pub selected_codes: BTreeSet<String>,
    pub birthday_month: String,
    pub birthday_day: String,
    pub status: AboutMeFieldStatus,
}

impl std::fmt::Debug for AboutMeEditSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AboutMeEditSession")
            .field("field", &self.field)
            .field("text", &self.text.text)
            .field("multiline", &self.multiline)
            .field("requires_revision", &self.requires_revision)
            .field("selected_choice", &self.selected_choice)
            .field("selected_codes", &self.selected_codes)
            .field("status", &self.status)
            .finish()
    }
}

/// About Me route state (`GET /api/about-me`, `POST /api/about-me`).
#[derive(Debug, Clone, Default)]
pub struct AboutMeViewState {
    pub data: Option<AboutMeResponse>,
    pub loading: bool,
    pub error: Option<String>,
    pub active_edit: Option<AboutMeEditSession>,
    pub field_feedback: BTreeMap<String, AboutMeFieldStatus>,
    pub extras_pending: BTreeSet<String>,
}

impl AboutMeViewState {
    pub fn apply_response(&mut self, resp: AboutMeResponse) {
        self.data = Some(resp);
        self.loading = false;
        self.error = None;
    }

    /// Starts editing a field in place without clobbering unrelated state.
    pub fn begin_edit(
        &mut self,
        field: &str,
        current_value: &str,
        multiline: bool,
        max_length: Option<usize>,
        requires_revision: bool,
    ) {
        let mut selected_codes = BTreeSet::new();
        let mut birthday_month = String::new();
        let mut birthday_day = String::new();
        if field == "holiday_countries" {
            for code in current_value
                .split(',')
                .map(str::trim)
                .filter(|c| !c.is_empty() && *c != "none")
            {
                selected_codes.insert(code.to_string());
            }
        } else if field == "birthday"
            && let Some((m, d)) = current_value.split_once('-')
        {
            birthday_month = m.trim().to_string();
            birthday_day = d.trim().to_string();
        }
        self.field_feedback.remove(field);
        self.active_edit = Some(AboutMeEditSession {
            field: field.to_string(),
            text: TextEdit::new(current_value),
            multiline,
            max_length,
            requires_revision,
            selected_choice: current_value.to_string(),
            selected_codes,
            birthday_month,
            birthday_day,
            status: AboutMeFieldStatus::Idle,
        });
    }

    pub fn cancel_edit(&mut self) {
        self.active_edit = None;
    }

    /// Builds a [`AboutMePatchRequest`] from the current `active_edit` session and marks it
    /// `Pending`.
    pub fn build_active_patch(&mut self) -> Option<AboutMePatchRequest> {
        let memory_rev = self.data.as_ref().map(|d| d.memory.revision);
        let edit = self.active_edit.as_mut()?;
        if matches!(edit.status, AboutMeFieldStatus::Pending) {
            return None;
        }
        let value = match edit.field.as_str() {
            "holiday_countries" => {
                if edit.selected_codes.is_empty() {
                    "none".to_string()
                } else {
                    edit.selected_codes
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            }
            "gender" => edit.selected_choice.clone(),
            "birthday" => {
                if !edit.birthday_month.is_empty() && !edit.birthday_day.is_empty() {
                    format!("{}-{}", edit.birthday_month, edit.birthday_day)
                } else {
                    edit.text.text.trim().to_string()
                }
            }
            _ => edit.text.text.trim().to_string(),
        };
        let revision = if edit.requires_revision {
            memory_rev
        } else {
            None
        };
        edit.status = AboutMeFieldStatus::Pending;
        let field = edit.field.clone();
        self.field_feedback
            .insert(field.clone(), AboutMeFieldStatus::Pending);
        Some(AboutMePatchRequest {
            field,
            value,
            revision,
        })
    }

    /// Applies a confirmed `POST /api/about-me` response, updating the underlying profile/memory
    /// snapshot, clearing the active editor for that field, and showing warm save feedback.
    pub fn apply_saved(&mut self, resp: &AboutMePatchResponse, locale: Locale) {
        self.extras_pending.remove(&resp.field);
        if let Some(data) = self.data.as_mut() {
            if let Some(rev) = resp.revision {
                data.memory.revision = rev;
            }
            apply_field_value_to_about_me(data, &resp.field, &resp.value);
        }
        if self
            .active_edit
            .as_ref()
            .is_some_and(|e| e.field == resp.field)
        {
            self.active_edit = None;
        }
        let sec_name = self
            .data
            .as_ref()
            .map(|d| d.secretary.name.trim())
            .filter(|n| !n.is_empty());
        let msg = match sec_name {
            Some(name) => Translator::embedded().t_args(
                locale,
                "Saved! {name} will remember this.",
                &[("name", name)],
            ),
            None => tr(locale, "Saved! Your secretary will remember this."),
        };
        self.field_feedback
            .insert(resp.field.clone(), AboutMeFieldStatus::Saved(msg));
    }

    /// Applies a failed `POST /api/about-me` response while **preserving** the user's unsaved
    /// draft inside `active_edit` so they can retry or refine it without retyping!
    pub fn apply_failed(&mut self, field: &str, error: impl Into<String>) {
        let msg = error.into();
        self.extras_pending.remove(field);
        if let Some(edit) = self.active_edit.as_mut()
            && edit.field == field
        {
            edit.status = AboutMeFieldStatus::Failed(msg.clone());
        }
        self.field_feedback
            .insert(field.to_string(), AboutMeFieldStatus::Failed(msg));
    }
}

fn apply_field_value_to_about_me(data: &mut AboutMeResponse, field: &str, value: &str) {
    match field {
        "secretary_name" => {
            data.profile.secretary_name = value.to_string();
            data.secretary.name = value.to_string();
        }
        "user_name" => {
            data.profile.user_name = value.to_string();
            data.secretary.user_name = value.to_string();
        }
        "birthday" => {
            data.profile.birthday.value = value.to_string();
            data.profile.birthday.raw = value.to_string();
            data.profile.birthday.label = value.to_string();
        }
        "gender" => {
            data.profile.gender.value = value.to_string();
            data.profile.gender.person_icon = match value {
                "woman" => "woman".to_string(),
                "man" => "man".to_string(),
                _ => "neutral".to_string(),
            };
            if let Some(opt) = data
                .profile
                .gender
                .options
                .iter()
                .find(|o| o.value == value)
            {
                data.profile.gender.label = opt.label.clone();
            }
        }
        "city" => data.profile.city = value.to_string(),
        "timezone" => data.profile.timezone = value.to_string(),
        "work_days" => data.profile.work_days = value.to_string(),
        "work_hours" => data.profile.work_hours = value.to_string(),
        "sleep_time" => data.profile.sleep_time = value.to_string(),
        "secretary_tone" => data.profile.secretary_tone = value.to_string(),
        "special_needs" => data.profile.special_needs = value.to_string(),
        "occupations" => data.profile.occupations = value.to_string(),
        "expertise_fields" => data.profile.expertise_fields = value.to_string(),
        "industry" => data.profile.industry = value.to_string(),
        "project_scope" => data.profile.project_scope = value.to_string(),
        "knowledge_area" => data.profile.knowledge_area = value.to_string(),
        "anime_updates" => data.extras.anime_updates.enabled = value == "on" || value == "true",
        "game_sales" => data.extras.game_sales.enabled = value == "on" || value == "true",
        "stock_report" => data.extras.stock_report.enabled = value == "on" || value == "true",
        "weekly_letter" => data.extras.weekly_letter.enabled = value == "on" || value == "true",
        "holiday_countries" => {
            if value == "none" || value.trim().is_empty() {
                data.calendar.holiday_countries.codes.clear();
                data.calendar.holiday_countries.labels.clear();
                data.calendar.holiday_countries.declined = value == "none";
                data.calendar.holiday_countries.raw = value.to_string();
            } else {
                let codes: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .collect();
                data.calendar.holiday_countries.codes = codes;
                data.calendar.holiday_countries.declined = false;
                data.calendar.holiday_countries.raw = value.to_string();
            }
        }
        _ => {
            for part in &mut data.memory.parts {
                if part.field == field {
                    part.value = value.to_string();
                }
            }
            for project in &mut data.memory.projects {
                if project.field == field {
                    project.note = value.to_string();
                }
            }
        }
    }
    for def in &mut data.fields {
        if def.field == field {
            def.value = value.to_string();
        }
    }
}

/// Live Activity & Hosted Gateway Queue drawer state (`/api/activity`, `/api/queue`).
#[derive(Debug, Clone, Default)]
pub struct ActivityDrawerState {
    pub items: Vec<ActivityItem>,
    pub queue: Vec<QueueItem>,
    pub queue_depth: u32,
    pub loading: bool,
    pub error: Option<String>,
}

impl ActivityDrawerState {
    pub fn total_active(&self) -> usize {
        self.items.len() + self.queue.len()
    }

    pub fn has_waiting(&self) -> bool {
        self.items.iter().any(|it| it.state == "waiting")
    }

    pub fn apply_activity(&mut self, resp: ActivityResponse) {
        self.items = resp.activity;
        self.loading = false;
        self.error = None;
    }

    pub fn apply_queue(&mut self, resp: QueueStatusResponse) {
        self.queue = resp.queue;
        self.queue_depth = resp.depth;
        self.loading = false;
    }
}

/// Location search & picker modal state (`/api/location/search`, `/api/location`).
#[derive(Clone)]
pub struct LocationModalState {
    pub current: LocationSettings,
    pub query: TextEdit,
    pub pending_debounce_query: Option<String>,
    pub debounce_remaining_ms: u32,
    pub results: Vec<LocationSearchResult>,
    pub selected_index: Option<usize>,
    pub searching: bool,
    pub saving: bool,
    pub no_matches: bool,
    pub notice: Option<(String, bool)>,
}

impl Default for LocationModalState {
    fn default() -> Self {
        Self {
            current: LocationSettings::default(),
            query: TextEdit::new(""),
            pending_debounce_query: None,
            debounce_remaining_ms: 0,
            results: Vec::new(),
            selected_index: None,
            searching: false,
            saving: false,
            no_matches: false,
            notice: None,
        }
    }
}

impl std::fmt::Debug for LocationModalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocationModalState")
            .field("current", &self.current)
            .field("query", &self.query.text)
            .field("pending_debounce_query", &self.pending_debounce_query)
            .field("debounce_remaining_ms", &self.debounce_remaining_ms)
            .field("results_len", &self.results.len())
            .field("selected_index", &self.selected_index)
            .field("searching", &self.searching)
            .field("saving", &self.saving)
            .field("no_matches", &self.no_matches)
            .field("notice", &self.notice)
            .finish()
    }
}

impl LocationModalState {
    /// Called whenever the location search text changes; arms the 350ms debounce timer when the
    /// trimmed query has at least 2 characters (matching `assets/web/location.js`).
    pub fn on_query_changed(&mut self) {
        let trimmed = self.query.text.trim();
        self.notice = None;
        if trimmed.is_empty() {
            self.pending_debounce_query = None;
            self.debounce_remaining_ms = 0;
            self.results.clear();
            self.selected_index = None;
            self.searching = false;
            self.no_matches = false;
        } else if trimmed.chars().count() >= 2 {
            self.pending_debounce_query = Some(trimmed.to_string());
            self.debounce_remaining_ms = LOCATION_DEBOUNCE_MS;
        } else {
            self.pending_debounce_query = None;
            self.debounce_remaining_ms = 0;
        }
    }

    /// Advances the debounce countdown by `elapsed_ms`. Returns `Some(query)` when the timer
    /// expires so the caller emits [`AppCommand::SearchLocation`].
    pub fn tick_debounce(&mut self, elapsed_ms: u32) -> Option<String> {
        let pending = self.pending_debounce_query.as_ref()?;
        if elapsed_ms >= self.debounce_remaining_ms {
            let query = pending.clone();
            self.pending_debounce_query = None;
            self.debounce_remaining_ms = 0;
            self.searching = true;
            self.no_matches = false;
            self.notice = None;
            Some(query)
        } else {
            self.debounce_remaining_ms -= elapsed_ms;
            None
        }
    }

    /// Immediately dispatches a search for the current query, cancelling any pending debounce.
    pub fn trigger_search_now(&mut self) -> Option<String> {
        self.pending_debounce_query = None;
        self.debounce_remaining_ms = 0;
        let q = self.query.text.trim().to_string();
        if q.is_empty() {
            self.results.clear();
            self.selected_index = None;
            self.searching = false;
            self.no_matches = false;
            return None;
        }
        self.searching = true;
        self.no_matches = false;
        self.notice = None;
        Some(q)
    }

    pub fn apply_search_results(&mut self, resp: LocationSearchResponse) {
        self.searching = false;
        self.results = resp.results;
        self.selected_index = if self.results.is_empty() {
            None
        } else {
            Some(0)
        };
        self.no_matches = self.results.is_empty();
        self.notice = None;
    }

    pub fn apply_search_error(&mut self, error: impl Into<String>) {
        self.searching = false;
        self.results.clear();
        self.selected_index = None;
        self.no_matches = false;
        self.notice = Some((error.into(), true));
    }

    pub fn selected_candidate(&self) -> Option<&LocationSearchResult> {
        let idx = self.selected_index?;
        self.results.get(idx)
    }

    pub fn current_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(city) = self.current.city.as_deref() {
            let short = city.split(',').next().unwrap_or(city).trim();
            if !short.is_empty() {
                parts.push(short.to_string());
            }
        }
        if let Some(zone) = self
            .current
            .offset
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(self.current.timezone.as_deref().filter(|s| !s.is_empty()))
        {
            parts.push(zone.to_string());
        }
        parts.join(" · ")
    }
}

/// Patch Notes / What's New modal state (`assets/web/patch-notes.json`, `/api/release`).
#[derive(Debug, Clone)]
pub struct PatchNotesModalState {
    pub document: PatchNotesDocument,
    pub selected_version: Option<String>,
    pub release_status: ReleaseStatus,
    pub loading: bool,
    pub error: Option<String>,
}

impl Default for PatchNotesModalState {
    fn default() -> Self {
        let document = bundled_patch_notes().clone();
        let selected_version = document.notes.first().map(|n| n.version.clone());
        let latest = selected_version.clone();
        Self {
            document,
            selected_version,
            release_status: ReleaseStatus {
                version: String::new(),
                latest,
                seen: None,
                seen_enabled: true,
                has_unseen: false,
            },
            loading: false,
            error: None,
        }
    }
}

impl PatchNotesModalState {
    pub fn latest_version(&self) -> Option<&str> {
        self.release_status
            .latest
            .as_deref()
            .filter(|v| !v.is_empty())
            .or_else(|| self.document.notes.first().map(|n| n.version.as_str()))
    }

    pub fn selected_note(&self) -> Option<&gm_core::secondary::PatchNoteEntry> {
        if let Some(ver) = self.selected_version.as_deref()
            && let Some(found) = self.document.notes.iter().find(|n| n.version == ver)
        {
            return Some(found);
        }
        self.document.notes.first()
    }
}

/// Settings & Appearance modal state.
#[derive(Debug, Clone, Default)]
pub struct SettingsModalState {
    pub push_enabled: bool,
    pub appearance_feedback: Option<(String, bool)>,
    pub language_feedback: Option<(String, bool)>,
}

// ---------------------------------------------------------------------------
// Unified GoodMorning Application State
// ---------------------------------------------------------------------------

/// Root state container for the complete unified GoodMorning Rune application.
pub struct GoodMorningAppState {
    pub bootstrap: Option<BootstrapResponse>,
    pub appearance: Appearance,
    pub locale: Locale,
    pub temp_unit: TemperatureUnit,
    pub is_night: bool,
    pub prefers_reduced_motion: bool,
    pub route: AppRoute,
    pub transition_dir: SlideDirection,
    pub morning: BriefingViewState,
    pub evening: BriefingViewState,
    pub offline: BriefingViewState,
    pub schedule: ScheduleViewState,
    pub chat: ChatViewState,
    pub letters: LettersViewState,
    pub about_me: AboutMeViewState,
    pub activity: ActivityDrawerState,
    pub location: LocationModalState,
    pub patch_notes: PatchNotesModalState,
    pub settings: SettingsModalState,
    pub overlay: ActiveOverlay,
    pub maintenance: Option<MaintenanceOverlay>,
    pub auth_required: Option<AuthPromptKind>,
    pub assets: Option<AssetRegistry>,
    pending_commands: Vec<AppCommand>,
}

impl Default for GoodMorningAppState {
    fn default() -> Self {
        Self::new(AppRoute::Morning, Appearance::default(), Locale::En)
    }
}

impl GoodMorningAppState {
    /// Creates a clean unified application state starting at `route`.
    pub fn new(route: AppRoute, appearance: Appearance, locale: Locale) -> Self {
        let is_night = matches!(
            route,
            AppRoute::Evening | AppRoute::Offline(EditionKind::Gn)
        );
        let morning = BriefingViewState::waiting_room(
            EditionKind::Gm,
            String::new(),
            None,
            None,
            None,
            true,
            appearance,
            locale,
        );
        let evening = BriefingViewState::waiting_room(
            EditionKind::Gn,
            String::new(),
            None,
            None,
            None,
            true,
            appearance,
            locale,
        );
        let offline = BriefingViewState::waiting_room(
            EditionKind::Gm,
            String::new(),
            None,
            None,
            None,
            false,
            appearance,
            locale,
        );
        let schedule = ScheduleViewState::new(None, locale, appearance);
        let chat = ChatViewState::new();

        Self {
            bootstrap: None,
            appearance,
            locale,
            temp_unit: TemperatureUnit::Celsius,
            is_night,
            prefers_reduced_motion: false,
            route,
            transition_dir: SlideDirection::None,
            morning,
            evening,
            offline,
            schedule,
            chat,
            letters: LettersViewState::default(),
            about_me: AboutMeViewState::default(),
            activity: ActivityDrawerState::default(),
            location: LocationModalState::default(),
            patch_notes: PatchNotesModalState::default(),
            settings: SettingsModalState::default(),
            overlay: ActiveOverlay::None,
            maintenance: None,
            auth_required: None,
            assets: None,
            pending_commands: Vec::new(),
        }
    }

    /// Returns a reference to GoodMorning's embedded [`Translator`].
    pub fn translator(&self) -> &'static Translator {
        Translator::embedded()
    }

    /// Returns the active UI [`UiLocale`] (`Locale::En` / `Locale::Zh`).
    pub const fn ui_locale(&self) -> UiLocale {
        to_ui_locale(self.locale)
    }

    /// Returns whether the current route is an offline read-only snapshot.
    pub const fn is_offline_route(&self) -> bool {
        matches!(self.route, AppRoute::Offline(_))
    }

    /// Returns the effective night flag for the active route:
    /// - `Morning` & `Offline(Gm)` always resolve Day themes,
    /// - `Evening` & `Offline(Gn)` always resolve Night themes,
    /// - All other routes follow `self.is_night` (synced from bootstrap / clock / live preview).
    pub const fn effective_is_night(&self) -> bool {
        match self.route {
            AppRoute::Morning | AppRoute::Offline(EditionKind::Gm) => false,
            AppRoute::Evening | AppRoute::Offline(EditionKind::Gn) => true,
            _ => self.is_night,
        }
    }

    /// Resolves the active [`Theme`] for the unified shell and secondary views.
    pub const fn resolved_theme(&self) -> Theme {
        resolve_theme(self.appearance, self.effective_is_night())
    }

    /// Returns the secretary's display name if configured on bootstrap, chat, or about-me.
    pub fn secretary_name(&self) -> Option<&str> {
        self.bootstrap
            .as_ref()
            .and_then(|b| b.secretary.name.as_deref())
            .or(self.chat.list.secretary_name.as_deref())
            .or_else(|| {
                self.about_me
                    .data
                    .as_ref()
                    .map(|a| a.secretary.name.as_str())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Returns the secretary's avatar variant (`F1`/`F2`/`M1`/`M2`).
    pub fn secretary_avatar(&self) -> SecretaryAvatar {
        let id = self
            .bootstrap
            .as_ref()
            .map(|b| b.secretary.avatar.as_str())
            .unwrap_or(&self.chat.list.avatar);
        secretary_avatar_from_id(id)
    }

    /// Returns whether Quick Chat is currently open (including an immediately clicked Schedule
    /// pill that queued [`ScheduleAction::OpenQuickChat`] in the current frame).
    pub fn is_quick_chat_open(&self) -> bool {
        if self.is_offline_route() || self.route == AppRoute::Chat {
            return false;
        }
        self.chat.quick_chat_open
            || self
                .schedule
                .pending_actions()
                .iter()
                .any(|a| matches!(a, ScheduleAction::OpenQuickChat { .. }))
    }

    /// Opens the shared Floating Quick Chat drawer, optionally prefilling the composer prompt.
    pub fn open_quick_chat(&mut self, prompt: Option<String>) {
        if self.is_offline_route() {
            return;
        }
        self.overlay = ActiveOverlay::None;
        self.chat.quick_chat_open = true;
        self.chat.quick_chat_unread = false;
        if let Some(p) = prompt.filter(|s| !s.trim().is_empty()) {
            self.chat.composer = TextEdit::new(p);
        }
    }

    /// Closes the shared Floating Quick Chat drawer (and clears any pending Schedule open trigger).
    pub fn close_quick_chat(&mut self) {
        self.chat.quick_chat_open = false;
        let drained = self.schedule.drain_actions();
        for action in drained {
            if !matches!(action, ScheduleAction::OpenQuickChat { .. }) {
                self.pending_commands.push(AppCommand::Schedule(action));
            }
        }
    }

    /// Pushes a typed [`AppCommand`] onto the outbound host queue.
    pub fn push_command(&mut self, cmd: AppCommand) {
        self.pending_commands.push(cmd);
    }

    /// Returns a slice of pending commands without draining them (useful for read-only inspection).
    pub fn peek_commands(&self) -> &[AppCommand] {
        &self.pending_commands
    }

    /// Drains all queued [`AppCommand`]s (including any pending actions from `schedule` and `chat`)
    /// in emission order.
    pub fn drain_commands(&mut self) -> Vec<AppCommand> {
        let sched_actions = self.schedule.drain_actions();
        for action in sched_actions {
            match action {
                ScheduleAction::OpenQuickChat { prompt } => {
                    self.open_quick_chat(prompt);
                }
                ScheduleAction::SubmitTick(req) => {
                    self.pending_commands
                        .push(AppCommand::SubmitScheduleTick(req.clone()));
                    self.pending_commands
                        .push(AppCommand::Schedule(ScheduleAction::SubmitTick(req)));
                }
                ScheduleAction::SetMode(mode) => {
                    let offset = self.schedule.schedule.as_ref().map_or(0, |s| s.offset);
                    self.pending_commands
                        .push(AppCommand::FetchSchedule { mode, offset });
                    self.pending_commands
                        .push(AppCommand::Schedule(ScheduleAction::SetMode(mode)));
                }
                ScheduleAction::NavigateOffset(offset) => {
                    let mode = self.schedule.requested_mode();
                    self.pending_commands
                        .push(AppCommand::FetchSchedule { mode, offset });
                    self.pending_commands
                        .push(AppCommand::Schedule(ScheduleAction::NavigateOffset(offset)));
                }
                ScheduleAction::JumpToday => {
                    let mode = self.schedule.requested_mode();
                    self.pending_commands
                        .push(AppCommand::FetchSchedule { mode, offset: 0 });
                    self.pending_commands
                        .push(AppCommand::Schedule(ScheduleAction::JumpToday));
                }
                ScheduleAction::Refresh => {
                    let mode = self.schedule.requested_mode();
                    let offset = self.schedule.schedule.as_ref().map_or(0, |s| s.offset);
                    self.pending_commands
                        .push(AppCommand::FetchSchedule { mode, offset });
                    self.pending_commands
                        .push(AppCommand::Schedule(ScheduleAction::Refresh));
                }
            }
        }

        let chat_actions = self.chat.take_actions();
        for action in chat_actions {
            if let ChatAction::OpenExternalUrl(ref url) = action {
                if is_safe_external_url(url) {
                    self.pending_commands
                        .push(AppCommand::OpenExternalUrl(url.clone()));
                }
                continue;
            }
            self.pending_commands.push(AppCommand::Chat(action));
        }

        std::mem::take(&mut self.pending_commands)
    }

    /// Handles a [`BriefingAction`] emitted by `gm_briefing`, coordinating navigation, Quick Chat,
    /// external URL validation, and forwarding to the host command queue.
    pub fn handle_briefing_action(&mut self, action: BriefingAction) {
        match action {
            BriefingAction::OpenQuickChat { prompt } => {
                self.open_quick_chat(prompt);
            }
            BriefingAction::Navigate(route) => {
                self.navigate(route);
            }
            BriefingAction::OpenExternalUrl(url) => {
                let _ = self.open_external_url(&url);
            }
            BriefingAction::SelectWeekDay { date, kind } => {
                self.pending_commands.push(AppCommand::FetchEdition {
                    date: Some(date.clone()),
                    kind,
                });
                self.pending_commands
                    .push(AppCommand::Briefing(BriefingAction::SelectWeekDay {
                        date,
                        kind,
                    }));
            }
            BriefingAction::Reload { kind, date } => {
                self.pending_commands.push(AppCommand::FetchEdition {
                    date: date.clone(),
                    kind,
                });
                self.pending_commands
                    .push(AppCommand::Briefing(BriefingAction::Reload { kind, date }));
            }
            other => {
                self.pending_commands.push(AppCommand::Briefing(other));
            }
        }
    }

    /// Handles a [`ChatAction`] emitted by `gm_chat`.
    pub fn handle_chat_action(&mut self, action: ChatAction) {
        match action {
            ChatAction::OpenExternalUrl(url) => {
                let _ = self.open_external_url(&url);
            }
            ChatAction::CloseQuickChat => {
                self.close_quick_chat();
                self.pending_commands
                    .push(AppCommand::Chat(ChatAction::CloseQuickChat));
            }
            other => {
                self.pending_commands.push(AppCommand::Chat(other));
            }
        }
    }

    // -----------------------------------------------------------------------
    // Navigation & Live Appearance / Language Updates
    // -----------------------------------------------------------------------

    /// Switches to `route` with directional [`SlideDirection`] computed from route order so
    /// [`gm_ui::motion::screen_enter`] slides solidly without ghosting.
    pub fn navigate(&mut self, route: AppRoute) {
        if self.route == route {
            self.overlay = ActiveOverlay::None;
            return;
        }
        let prev_rank = route_order(self.route);
        let next_rank = route_order(route);
        self.transition_dir = if next_rank > prev_rank {
            SlideDirection::Left
        } else if next_rank < prev_rank {
            SlideDirection::Right
        } else {
            SlideDirection::Up
        };
        self.route = route;
        self.overlay = ActiveOverlay::None;

        if matches!(route, AppRoute::Chat | AppRoute::Offline(_)) {
            self.chat.quick_chat_open = false;
        }

        // Keep night flag aligned when switching explicitly to Morning or Evening.
        match route {
            AppRoute::Morning | AppRoute::Offline(EditionKind::Gm) => {
                self.is_night = false;
            }
            AppRoute::Evening | AppRoute::Offline(EditionKind::Gn) => {
                self.is_night = true;
            }
            _ => {}
        }

        self.pending_commands.push(AppCommand::Navigate(route));
        match route {
            AppRoute::Morning => {
                if matches!(self.morning.source, BriefingSource::WaitingRoom { .. }) {
                    self.pending_commands.push(AppCommand::FetchEdition {
                        date: None,
                        kind: EditionKind::Gm,
                    });
                }
            }
            AppRoute::Evening => {
                if matches!(self.evening.source, BriefingSource::WaitingRoom { .. }) {
                    self.pending_commands.push(AppCommand::FetchEdition {
                        date: None,
                        kind: EditionKind::Gn,
                    });
                }
            }
            AppRoute::Offline(kind) => {
                self.pending_commands.push(AppCommand::FetchOffline(kind));
            }
            AppRoute::Schedule => {
                if self.schedule.schedule.is_none() {
                    self.pending_commands.push(AppCommand::FetchSchedule {
                        mode: self.schedule.requested_mode(),
                        offset: 0,
                    });
                }
            }
            AppRoute::Letters => {
                if self.letters.data.is_none() {
                    self.letters.loading = true;
                    self.pending_commands.push(AppCommand::FetchLetters);
                }
            }
            AppRoute::AboutMe => {
                if self.about_me.data.is_none() {
                    self.about_me.loading = true;
                    self.pending_commands.push(AppCommand::FetchAboutMe);
                }
            }
            AppRoute::Chat | AppRoute::Initialize => {}
        }
    }

    /// Updates `appearance` (Soft/Pixel + Day/Night schemes) live across every sub-view without
    /// reloading, optionally emitting [`AppCommand::SaveAppearance`].
    pub fn set_appearance(&mut self, appearance: Appearance, emit_save: bool) {
        self.appearance = appearance;
        self.morning.appearance = appearance;
        self.evening.appearance = appearance;
        self.offline.appearance = appearance;
        self.schedule.set_appearance(appearance);
        if let Some(bs) = self.bootstrap.as_mut() {
            bs.appearance.style = appearance.style;
            bs.appearance.day = appearance.day;
            bs.appearance.night = appearance.night;
        }
        if emit_save {
            self.settings.appearance_feedback = Some((
                tr_or(self.locale, "Color schemes saved.", "外观配色已即时应用。"),
                false,
            ));
            self.pending_commands
                .push(AppCommand::SaveAppearance(appearance));
        }
    }

    /// Updates the display `locale` (`en` ↔ `zh-CN`) live across every sub-view without reloading,
    /// optionally emitting [`AppCommand::SaveLanguage`].
    pub fn set_locale(&mut self, locale: Locale, emit_save: bool) {
        self.locale = locale;
        self.morning.locale = locale;
        self.evening.locale = locale;
        self.offline.locale = locale;
        self.schedule.set_locale(locale);
        if let Some(bs) = self.bootstrap.as_mut() {
            bs.language = locale;
        }
        if emit_save {
            self.settings.language_feedback = Some((
                tr_or(locale, "Language updated.", "界面语言已切换。"),
                false,
            ));
            self.pending_commands.push(AppCommand::SaveLanguage(locale));
        }
    }

    /// Updates the temperature display unit (`°C` / `°F`) live across Morning, Evening, and
    /// Offline briefings, optionally emitting [`AppCommand::SaveTemperatureUnit`].
    pub fn set_temperature_unit(&mut self, unit: TemperatureUnit, emit_save: bool) {
        self.temp_unit = unit;
        self.morning.set_temperature_unit(unit);
        self.evening.set_temperature_unit(unit);
        self.offline.set_temperature_unit(unit);
        if emit_save {
            self.pending_commands
                .push(AppCommand::SaveTemperatureUnit(unit));
        }
    }

    /// Updates the active day/night backdrop mode for shared routes (`Schedule`, `Chat`, `Letters`,
    /// `AboutMe`, `Initialize`).
    pub fn set_is_night(&mut self, is_night: bool) {
        self.is_night = is_night;
        let kind = if is_night {
            EditionKind::Gn
        } else {
            EditionKind::Gm
        };
        self.schedule.clock_theme = kind;
    }

    /// Updates `prefers_reduced_motion` across the shell and briefing sub-views.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.prefers_reduced_motion = reduced;
        self.morning.reduced_motion_override = Some(reduced);
        self.evening.reduced_motion_override = Some(reduced);
        self.offline.reduced_motion_override = Some(reduced);
    }

    // -----------------------------------------------------------------------
    // Modal & Overlay Actions
    // -----------------------------------------------------------------------

    pub fn open_settings(&mut self) {
        if self.is_offline_route() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.overlay = ActiveOverlay::Settings;
    }

    pub fn open_activity(&mut self) {
        if self.is_offline_route() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.overlay = ActiveOverlay::Activity;
        self.pending_commands.push(AppCommand::FetchActivity);
        self.pending_commands.push(AppCommand::FetchQueue);
    }

    pub fn open_location(&mut self) {
        if self.is_offline_route() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.location.notice = None;
        self.overlay = ActiveOverlay::Location;
    }

    pub fn open_patch_notes(&mut self) {
        self.chat.quick_chat_open = false;
        if let Some(latest) = self.patch_notes.latest_version().map(str::to_string) {
            self.patch_notes.selected_version = Some(latest.clone());
            if self.patch_notes.release_status.has_unseen
                && self.patch_notes.release_status.seen_enabled
            {
                self.patch_notes.release_status.has_unseen = false;
                self.patch_notes.release_status.seen = Some(latest.clone());
                self.pending_commands
                    .push(AppCommand::MarkReleaseSeen { version: latest });
            }
        }
        self.overlay = ActiveOverlay::PatchNotes;
    }

    pub fn close_overlay(&mut self) {
        self.overlay = ActiveOverlay::None;
    }

    /// Advances the Location search debounce timer by `elapsed_ms`, emitting
    /// [`AppCommand::SearchLocation`] when it fires.
    pub fn tick_location_debounce(&mut self, elapsed_ms: u32) {
        if let Some(query) = self.location.tick_debounce(elapsed_ms) {
            self.pending_commands
                .push(AppCommand::SearchLocation { query });
        }
    }

    /// Triggers an immediate location search for the current query.
    pub fn submit_location_search(&mut self) {
        if let Some(query) = self.location.trigger_search_now() {
            self.pending_commands
                .push(AppCommand::SearchLocation { query });
        }
    }

    /// Saves the currently selected location candidate (or free-text query if none selected).
    pub fn save_selected_location(&mut self) {
        if self.location.saving {
            return;
        }
        let req = if let Some(cand) = self.location.selected_candidate() {
            LocationSaveRequest::from_candidate(cand)
        } else {
            let trimmed = self.location.query.text.trim();
            if trimmed.is_empty() {
                return;
            }
            LocationSaveRequest::from_query(trimmed)
        };
        self.location.saving = true;
        self.location.notice = None;
        self.pending_commands.push(AppCommand::SaveLocation(req));
    }

    /// Saves a specific location candidate directly when clicked from search results.
    pub fn save_location_candidate(&mut self, idx: usize) {
        if self.location.saving {
            return;
        }
        let Some(cand) = self.location.results.get(idx).cloned() else {
            return;
        };
        self.location.selected_index = Some(idx);
        self.location.saving = true;
        self.location.notice = None;
        self.pending_commands.push(AppCommand::SaveLocation(
            LocationSaveRequest::from_candidate(&cand),
        ));
    }

    /// Requests a specific weekly letter by ISO week Monday date (`YYYY-MM-DD`).
    pub fn select_letter_week(&mut self, week: impl Into<String>) {
        let week = week.into();
        self.letters.selected_week = Some(week.clone());
        self.letters.loading = true;
        self.letters.error = None;
        self.pending_commands.push(AppCommand::FetchLetter { week });
    }

    /// Submits the currently active About Me in-place editor as [`AppCommand::SaveAboutMe`].
    pub fn submit_about_me_edit(&mut self) {
        if let Some(req) = self.about_me.build_active_patch() {
            self.pending_commands.push(AppCommand::SaveAboutMe(req));
        }
    }

    /// Toggles one of the 4 About Me extras switches (`anime_updates`, `game_sales`,
    /// `stock_report`, `weekly_letter`).
    pub fn toggle_about_me_extra(&mut self, field: &str, next_enabled: bool) {
        if self
            .about_me
            .data
            .as_ref()
            .is_none_or(|d| d.readonly || !d.ready)
        {
            return;
        }
        if self.about_me.extras_pending.contains(field) {
            return;
        }
        self.about_me.extras_pending.insert(field.to_string());
        self.pending_commands
            .push(AppCommand::SaveAboutMe(AboutMePatchRequest {
                field: field.to_string(),
                value: if next_enabled {
                    "on".to_string()
                } else {
                    "off".to_string()
                },
                revision: None,
            }));
    }

    /// Validates `url` strictly (credential-free `http:`/`https:`/`mailto:` only) and emits
    /// [`AppCommand::OpenExternalUrl`] if safe. Returns `true` when accepted.
    pub fn open_external_url(&mut self, url: &str) -> bool {
        if !is_safe_external_url(url) {
            return false;
        }
        self.pending_commands
            .push(AppCommand::OpenExternalUrl(url.to_string()));
        true
    }

    /// Opens a validated same-origin auth route (`/login`, `/change-password`, `/logout`).
    pub fn open_auth_route(&mut self, route: &str) -> bool {
        if !is_safe_auth_route(route) {
            return false;
        }
        self.pending_commands
            .push(AppCommand::OpenAuthRoute(route.to_string()));
        true
    }

    /// Emits [`AppCommand::SignOut`].
    pub fn sign_out(&mut self) {
        self.overlay = ActiveOverlay::None;
        self.pending_commands.push(AppCommand::SignOut);
    }

    /// Toggles push notification subscription state and emits [`AppCommand::TogglePushNotifications`].
    pub fn toggle_push_notifications(&mut self) {
        self.settings.push_enabled = !self.settings.push_enabled;
        self.pending_commands
            .push(AppCommand::TogglePushNotifications(
                self.settings.push_enabled,
            ));
    }

    // -----------------------------------------------------------------------
    // Response Application Methods (Host -> State)
    // -----------------------------------------------------------------------

    /// Applies `GET /api/ui/bootstrap` to synchronize appearance, locale, secretary identity,
    /// location, release badge, push capability, and initial route readiness.
    pub fn apply_bootstrap(&mut self, resp: BootstrapResponse) {
        let appearance = resp.appearance.current();
        self.set_appearance(appearance, false);
        self.set_locale(resp.language, false);

        if !matches!(
            self.route,
            AppRoute::Morning
                | AppRoute::Evening
                | AppRoute::Offline(EditionKind::Gm)
                | AppRoute::Offline(EditionKind::Gn)
        ) {
            self.is_night = resp.secretary.theme.is_night();
            self.schedule.clock_theme = resp.secretary.theme;
        }

        let avatar = secretary_avatar_from_id(&resp.secretary.avatar);
        self.schedule
            .set_secretary(resp.secretary.name.clone(), avatar);
        self.chat.list.secretary_name = resp.secretary.name.clone();
        self.chat.list.avatar = resp.secretary.avatar.clone();
        self.chat.list.avatars = resp.secretary.avatars.clone();
        self.chat.list.connected = resp.connected;
        self.chat.list.timezone = resp.timezone.clone();
        self.chat.list.theme = resp.secretary.theme;

        self.location.current = resp.location.clone();
        self.patch_notes.release_status = resp.release.clone();
        if let Some(latest) = resp.release.latest.clone() {
            self.patch_notes.selected_version = Some(latest);
        }
        self.settings.push_enabled = resp.gateway.push.enabled;

        // If the account is not yet initialized and the user is on a standard route, show Initialize
        if !resp.initialized && !self.is_offline_route() {
            self.route = AppRoute::Initialize;
        }

        self.maintenance = None;
        self.auth_required = None;
        self.bootstrap = Some(resp);
    }

    /// Applies a fetched `EditionResponse` to either `morning` or `evening` based on `resp.kind`.
    pub fn apply_edition(&mut self, resp: EditionResponse) {
        let target = match resp.kind {
            EditionKind::Gm => &mut self.morning,
            EditionKind::Gn => &mut self.evening,
        };
        target.appearance = self.appearance;
        target.locale = self.locale;
        target.set_temperature_unit(self.temp_unit);
        target.set_source(BriefingSource::Edition(Box::new(resp)));
    }

    /// Applies a live progressive `PreviewResponse` to `morning` or `evening`.
    pub fn apply_preview(&mut self, resp: PreviewResponse) {
        let target = match resp.kind {
            EditionKind::Gm => &mut self.morning,
            EditionKind::Gn => &mut self.evening,
        };
        target.appearance = self.appearance;
        target.locale = self.locale;
        target.set_temperature_unit(self.temp_unit);
        target.set_source(BriefingSource::LivePreview(Box::new(resp)));
    }

    /// Applies a read-only `OfflineSnapshotResponse` to `offline` and switches to `Offline(kind)`.
    pub fn apply_offline(&mut self, resp: OfflineSnapshotResponse) {
        let kind = resp.kind;
        self.offline = BriefingViewState::from_offline(resp, self.locale);
        self.offline.appearance = self.appearance;
        self.offline.set_temperature_unit(self.temp_unit);
        self.offline.reduced_motion_override = Some(self.prefers_reduced_motion);
        self.route = AppRoute::Offline(kind);
        self.is_night = kind.is_night();
        self.overlay = ActiveOverlay::None;
        self.chat.quick_chat_open = false;
    }

    /// Applies a fetched `ScheduleResponse`.
    pub fn apply_schedule(&mut self, resp: ScheduleResponse) {
        self.schedule.set_schedule(resp);
    }

    /// Applies a confirmed schedule tick response.
    pub fn apply_schedule_tick_confirmed(&mut self, resp: &ScheduleTickResponse) {
        self.schedule.apply_tick_confirmed(resp);
    }

    /// Applies a schedule tick HTTP 409 conflict rollback.
    pub fn apply_schedule_tick_conflict(&mut self, date: &str, id: &str) {
        self.schedule.apply_tick_conflict(date, id);
    }

    /// Applies a schedule tick failure rollback.
    pub fn apply_schedule_tick_failed(&mut self, date: &str, id: &str, message: Option<String>) {
        self.schedule.apply_tick_failed(date, id, message);
    }

    /// Applies `GET /api/chats`.
    pub fn apply_chat_list(&mut self, resp: ChatListResponse) {
        self.chat.apply_list(resp);
    }

    /// Applies `GET /api/chats/<id>`.
    pub fn apply_chat_detail(&mut self, resp: ChatDetailResponse) {
        self.chat.apply_detail(resp);
    }

    /// Applies `GET /api/letters` or `GET /api/letters/<week>`.
    pub fn apply_letters(&mut self, resp: LettersResponse) {
        self.letters.apply_response(resp);
    }

    /// Applies `GET /api/about-me`.
    pub fn apply_about_me(&mut self, resp: AboutMeResponse) {
        self.about_me.apply_response(resp);
    }

    /// Applies a confirmed `POST /api/about-me` response.
    pub fn apply_about_me_saved(&mut self, resp: AboutMePatchResponse) {
        if resp.field == "secretary_name" {
            let trimmed = resp.value.trim();
            let opt = (!trimmed.is_empty()).then(|| trimmed.to_string());
            if let Some(bs) = self.bootstrap.as_mut() {
                bs.secretary.name = opt.clone();
            }
            self.chat.list.secretary_name = opt.clone();
            self.schedule.set_secretary(opt, self.secretary_avatar());
        }
        self.about_me.apply_saved(&resp, self.locale);
    }

    /// Applies a failed `POST /api/about-me` response, preserving any unsaved edits in place.
    pub fn apply_about_me_failed(&mut self, field: &str, error: impl Into<String>) {
        self.about_me.apply_failed(field, error);
    }

    /// Applies `GET /api/activity`.
    pub fn apply_activity(&mut self, resp: ActivityResponse) {
        self.activity.apply_activity(resp);
    }

    /// Applies `GET /api/queue`.
    pub fn apply_queue(&mut self, resp: QueueStatusResponse) {
        self.activity.apply_queue(resp);
    }

    /// Applies `GET /api/location/search`.
    pub fn apply_location_search(&mut self, resp: LocationSearchResponse) {
        self.location.apply_search_results(resp);
    }

    /// Applies a location search error.
    pub fn apply_location_search_error(&mut self, error: impl Into<String>) {
        self.location.apply_search_error(error);
    }

    /// Applies a confirmed `POST /api/location` response across bootstrap, location modal,
    /// About Me, and active Day/Night clock theme.
    pub fn apply_location_saved(&mut self, resp: LocationSaveResponse) {
        self.location.saving = false;
        self.location.current = LocationSettings {
            initialized: true,
            city: Some(resp.city.clone()),
            region: Some(resp.region.clone()),
            timezone: Some(resp.timezone.clone()),
            offset: Some(resp.offset.clone()),
        };
        self.location.results.clear();
        self.location.selected_index = None;
        self.location.query = TextEdit::new("");
        self.location.notice = Some((tr(self.locale, "Location saved."), false));

        if let Some(bs) = self.bootstrap.as_mut() {
            bs.location = self.location.current.clone();
            bs.timezone = Some(resp.timezone.clone());
            bs.today = Some(resp.date.clone());
        }
        if let Some(about) = self.about_me.data.as_mut() {
            about.profile.city = resp.city.clone();
            about.profile.timezone = resp.timezone.clone();
        }
        if !matches!(
            self.route,
            AppRoute::Morning | AppRoute::Evening | AppRoute::Offline(_)
        ) {
            self.set_is_night(resp.theme.is_night());
        }
    }

    /// Applies a failed `POST /api/location` response.
    pub fn apply_location_save_error(&mut self, error: impl Into<String>) {
        self.location.saving = false;
        self.location.notice = Some((error.into(), true));
    }

    /// Applies `GET /api/release`.
    pub fn apply_release_info(&mut self, resp: ReleaseInfoResponse) {
        if !resp.notes.is_empty() {
            self.patch_notes.document = PatchNotesDocument { notes: resp.notes };
        }
        self.patch_notes.release_status.version = resp.version;
        if let Some(rel) = resp.release {
            self.patch_notes.release_status.latest = Some(rel.clone());
            if self.patch_notes.selected_version.is_none() {
                self.patch_notes.selected_version = Some(rel);
            }
        }
        self.patch_notes.loading = false;
        self.patch_notes.error = None;
    }

    /// Applies `GET /api/release/seen` or `POST /api/release/seen`.
    pub fn apply_release_seen(&mut self, resp: ReleaseSeenResponse) {
        self.patch_notes.release_status.seen = resp.version.clone();
        self.patch_notes.release_status.seen_enabled = resp.enabled;
        if let (Some(seen), Some(latest)) =
            (resp.version.as_deref(), self.patch_notes.latest_version())
        {
            self.patch_notes.release_status.has_unseen = seen != latest;
        }
    }

    /// Applies a global [`ApiError`] to surface HTTP 401/403 authentication prompts or HTTP 503
    /// maintenance overlays cleanly.
    pub fn apply_api_error(&mut self, err: &ApiError) {
        match err {
            ApiError::Unauthorized => {
                self.auth_required = Some(AuthPromptKind::Unauthorized);
            }
            ApiError::PasswordChangeRequired => {
                self.auth_required = Some(AuthPromptKind::PasswordChangeRequired);
            }
            ApiError::Maintenance {
                retry_after,
                message,
            } => {
                self.maintenance = Some(MaintenanceOverlay {
                    message: message.clone(),
                    retry_after: *retry_after,
                });
            }
            _ => {}
        }
    }

    /// Clears the global HTTP 503 maintenance notice and triggers a fresh bootstrap request.
    pub fn retry_from_maintenance(&mut self) {
        self.maintenance = None;
        self.pending_commands.push(AppCommand::FetchBootstrap {
            page: self.route.bootstrap_page().map(str::to_string),
        });
    }
}

const fn route_order(route: AppRoute) -> u8 {
    match route {
        AppRoute::Morning | AppRoute::Offline(EditionKind::Gm) => 0,
        AppRoute::Evening | AppRoute::Offline(EditionKind::Gn) => 1,
        AppRoute::Schedule => 2,
        AppRoute::Chat | AppRoute::Initialize => 3,
        AppRoute::Letters => 4,
        AppRoute::AboutMe => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validation_rejects_unsafe_and_credentialed_urls() {
        assert!(is_safe_external_url("https://example.com/briefing?x=1"));
        assert!(is_safe_external_url("http://localhost:8080/health"));
        assert!(is_safe_external_url("mailto:aria@example.com"));

        assert!(!is_safe_external_url("javascript:alert(1)"));
        assert!(!is_safe_external_url("data:text/html,<b>hi</b>"));
        assert!(!is_safe_external_url("file:///etc/passwd"));
        assert!(!is_safe_external_url("https://user:pass@example.com/"));
        assert!(!is_safe_external_url("https://example.com/bad url"));
        assert!(!is_safe_external_url(""));

        let mut app = GoodMorningAppState::default();
        assert!(!app.open_external_url("javascript:void(0)"));
        assert!(!app.open_external_url("https://secret:pw@evil.test/"));
        assert!(app.drain_commands().is_empty());

        assert!(app.open_external_url("https://goodmorning.example/docs"));
        assert_eq!(
            app.drain_commands(),
            vec![AppCommand::OpenExternalUrl(
                "https://goodmorning.example/docs".to_string()
            )]
        );
    }

    #[test]
    fn location_debounce_fires_after_350ms_and_resets_on_empty() {
        let mut app = GoodMorningAppState::default();
        app.location.query = TextEdit::new("Ed");
        app.location.on_query_changed();
        app.tick_location_debounce(200);
        assert!(app.drain_commands().is_empty());
        assert_eq!(app.location.debounce_remaining_ms, 150);

        app.tick_location_debounce(150);
        assert_eq!(
            app.drain_commands(),
            vec![AppCommand::SearchLocation {
                query: "Ed".to_string()
            }]
        );
        assert!(app.location.searching);
    }

    #[test]
    fn api_error_maps_401_403_and_503_overlays() {
        let mut app = GoodMorningAppState::default();
        app.apply_api_error(&ApiError::Unauthorized);
        assert_eq!(app.auth_required, Some(AuthPromptKind::Unauthorized));

        app.apply_api_error(&ApiError::PasswordChangeRequired);
        assert_eq!(
            app.auth_required,
            Some(AuthPromptKind::PasswordChangeRequired)
        );

        app.apply_api_error(&ApiError::Maintenance {
            retry_after: Some(45),
            message: Some("Updating secretary models".to_string()),
        });
        assert_eq!(
            app.maintenance,
            Some(MaintenanceOverlay {
                message: Some("Updating secretary models".to_string()),
                retry_after: Some(45),
            })
        );
    }
}
