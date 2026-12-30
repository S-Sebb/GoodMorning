//! Unified GoodMorning Rune application state, secondary view states, and typed [`AppCommand`]
//! boundary (`gm_app::state`).
//!
//! Platform hosts (Web WASM, Android `RuneActivity`, Desktop native, and headless tests) interact
//! with [`GoodMorningAppState`] exclusively by:
//! 1. Feeding typed JSON API responses into `apply_*` methods, and
//! 2. Draining outbound [`AppCommand`]s via [`GoodMorningAppState::drain_commands`].

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use gm_briefing::{BriefingAction, BriefingSource, BriefingViewState};
use gm_chat::{ChatAction, ChatViewState, state::secretary_avatar_from_id};
use gm_core::appearance::{AppRoute, Appearance, EditionKind, Locale};
use gm_core::bootstrap::{BootstrapResponse, ReleaseStatus};
use gm_core::briefing::{EditionResponse, OfflineSnapshotResponse, PreviewResponse};
use gm_core::chat::{AvatarOption, ChatDetailResponse, ChatListResponse};
use gm_core::client::ApiError;
use gm_core::format::{TemperatureUnit, validate_hex32_id, validate_iso_date};
use gm_core::i18n::Translator;
use gm_core::schedule::{
    ScheduleMode, ScheduleResponse, ScheduleTickRequest, ScheduleTickResponse,
};
use gm_core::secondary::{
    AboutMePatchRequest, AboutMePatchResponse, AboutMeResponse, ActivityItem, ActivityResponse,
    AppLinkItem, AvatarSettingsResponse, AvatarUploadVariant, LettersResponse, LinkPhoneResponse,
    LocationSaveRequest, LocationSaveResponse, LocationSearchResponse, LocationSearchResult,
    LocationSettings, PatchNotesDocument, PushDeviceItem, PushNotificationSettings,
    PushOverviewResponse, PushTarget, ReleaseInfoResponse, ReleaseSeenResponse, WidgetTheme,
    format_phone_link_code, is_valid_reminder_time,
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
    matches!(
        path,
        "/login" | "/password" | "/change-password" | "/logout"
    )
}

/// Parses GoodMorning's bundled `assets/web/patch-notes.json` once and caches it.
pub fn bundled_patch_notes() -> &'static PatchNotesDocument {
    static DOC: OnceLock<PatchNotesDocument> = OnceLock::new();
    DOC.get_or_init(|| serde_json::from_str(EMBEDDED_PATCH_NOTES_JSON).unwrap_or_default())
}

// ---------------------------------------------------------------------------
// Typed Outbound Command Boundary & In-App Activity Targets
// ---------------------------------------------------------------------------

/// Typed in-app destination parsed from `/api/activity` URLs or `/api/queue` items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InAppActivityTarget {
    OpenChat {
        chat_id: String,
    },
    OpenEdition {
        date: Option<String>,
        kind: EditionKind,
    },
    StartInitialize,
    Route(AppRoute),
}

/// Typed commands emitted by [`GoodMorningAppState`] to its platform host (Web WASM / Android /
/// Desktop / headless tests). Every user action maps 1:1 to a single authoritative command.
#[derive(Debug, Clone, PartialEq)]
pub enum AppCommand {
    Navigate(AppRoute),
    StartInitializeChat,
    OpenChat {
        chat_id: String,
    },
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
    SearchLocation {
        query: String,
    },
    SaveLocation(LocationSaveRequest),
    SaveAppearance(Appearance),
    SaveLanguage(Locale),
    SaveTemperatureUnit(TemperatureUnit),
    FetchReleaseInfo,
    MarkReleaseSeen {
        version: String,
    },
    OpenExternalUrl(String),
    OpenAuthRoute(String),
    SignOut,
    TogglePushNotifications(bool),
    FetchSettingsOverview,
    SelectAvatar(String),
    PickAvatarUpload {
        variant: AvatarUploadVariant,
    },
    SavePushSettings {
        target: PushTarget,
        settings: PushNotificationSettings,
    },
    RemovePushDevice {
        target: PushTarget,
        is_current: bool,
    },
    LinkPhone {
        code: String,
    },
    UnlinkPhone {
        id: String,
    },
    SaveWidgetTheme {
        link_id: String,
        theme: WidgetTheme,
    },
    Briefing(BriefingAction),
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
/// are never lost, and capturing `base_revision` at edit start for optimistic 409 safety).
#[derive(Clone)]
pub struct AboutMeEditSession {
    pub field: String,
    pub original_value: String,
    pub text: TextEdit,
    pub multiline: bool,
    pub max_length: Option<usize>,
    pub requires_revision: bool,
    /// Snapshot of `about_me.memory.revision` captured when this edit began so a background
    /// refresh cannot silently advance the revision sent on Save.
    pub base_revision: Option<i64>,
    pub selected_choice: String,
    pub selected_codes: BTreeSet<String>,
    pub status: AboutMeFieldStatus,
}

impl std::fmt::Debug for AboutMeEditSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AboutMeEditSession")
            .field("field", &self.field)
            .field("text", &self.text.text)
            .field("multiline", &self.multiline)
            .field("requires_revision", &self.requires_revision)
            .field("base_revision", &self.base_revision)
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
    /// Unsaved drafts stashed when switching between fields before saving (`field -> draft`).
    pub saved_drafts: BTreeMap<String, String>,
    pub field_feedback: BTreeMap<String, AboutMeFieldStatus>,
    pub extras_pending: BTreeSet<String>,
}

impl AboutMeViewState {
    pub fn apply_response(&mut self, resp: AboutMeResponse) {
        self.data = Some(resp);
        self.loading = false;
        self.error = None;
    }

    /// Returns `true` when an in-place field save is currently in flight.
    pub fn is_saving_edit(&self) -> bool {
        self.active_edit
            .as_ref()
            .is_some_and(|e| matches!(e.status, AboutMeFieldStatus::Pending))
    }

    /// Starts editing a field in place without clobbering unrelated state or an in-flight save.
    /// Captures `memory.revision` when `requires_revision` is true, and stashes any unsaved draft
    /// from the previously open field so switching fields never loses user typing.
    pub fn begin_edit(
        &mut self,
        field: &str,
        current_value: &str,
        multiline: bool,
        max_length: Option<usize>,
        requires_revision: bool,
    ) {
        if self.is_saving_edit() {
            return;
        }
        // Preserve any unsaved text edit from the previously active field before switching.
        if let Some(prev) = self.active_edit.take()
            && prev.field != field
            && prev.field != "gender"
            && prev.field != "holiday_countries"
            && prev.text.text != prev.original_value
        {
            self.saved_drafts.insert(prev.field, prev.text.text.clone());
        }

        let initial_text = self
            .saved_drafts
            .get(field)
            .cloned()
            .unwrap_or_else(|| current_value.to_string());

        let mut selected_codes = BTreeSet::new();
        if field == "holiday_countries" {
            for code in current_value
                .split(',')
                .map(str::trim)
                .filter(|c| !c.is_empty() && *c != "none")
            {
                selected_codes.insert(code.to_string());
            }
        }
        let base_revision = if requires_revision {
            self.data.as_ref().map(|d| d.memory.revision)
        } else {
            None
        };
        self.field_feedback.remove(field);
        self.active_edit = Some(AboutMeEditSession {
            field: field.to_string(),
            original_value: current_value.to_string(),
            text: TextEdit::new(initial_text),
            multiline,
            max_length,
            requires_revision,
            base_revision,
            selected_choice: current_value.to_string(),
            selected_codes,
            status: AboutMeFieldStatus::Idle,
        });
    }

    pub fn cancel_edit(&mut self) {
        if self.is_saving_edit() {
            return;
        }
        if let Some(prev) = self.active_edit.take() {
            self.saved_drafts.remove(&prev.field);
        }
    }

    /// Builds an [`AboutMePatchRequest`] from the current `active_edit` session and marks it
    /// `Pending`. Uses `edit.text` as the single source of truth for text/birthday fields and
    /// sends the `base_revision` captured when editing began.
    pub fn build_active_patch(&mut self) -> Option<AboutMePatchRequest> {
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
            _ => edit.text.text.trim().to_string(),
        };
        let revision = if edit.requires_revision {
            edit.base_revision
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
        self.saved_drafts.remove(&resp.field);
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
    /// draft inside `active_edit` (and `saved_drafts`) so they can retry without retyping.
    pub fn apply_failed(&mut self, field: &str, error: impl Into<String>) {
        let msg = error.into();
        self.extras_pending.remove(field);
        if let Some(edit) = self.active_edit.as_mut()
            && edit.field == field
        {
            edit.status = AboutMeFieldStatus::Failed(msg.clone());
            self.saved_drafts
                .insert(field.to_string(), edit.text.text.clone());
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
        "anime_updates" => data.extras.anime_updates.enabled = value == "true",
        "game_sales" => data.extras.game_sales.enabled = value == "true",
        "stock_report" => data.extras.stock_report.enabled = value == "true",
        "weekly_letter" => data.extras.weekly_letter.enabled = value == "true",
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

/// Live Floating Activity state (`/api/activity`, including queued work items).
#[derive(Debug, Clone, Default)]
pub struct ActivityDrawerState {
    pub items: Vec<ActivityItem>,
    pub loading: bool,
    pub error: Option<String>,
    /// User-selected collapsed state for the floating Activity window.
    /// `None` uses the responsive default: expanded on desktop (`>= 760pt`), collapsed pill on phone.
    pub collapsed: Option<bool>,
}

impl ActivityDrawerState {
    pub fn total_active(&self) -> usize {
        self.items.len()
    }

    pub fn has_waiting(&self) -> bool {
        self.items.iter().any(|it| it.state == "waiting")
    }

    /// Returns whether the floating Activity window should render collapsed as its compact pill.
    pub fn is_collapsed(&self, is_desktop: bool) -> bool {
        self.collapsed.unwrap_or(!is_desktop)
    }

    /// Sets the floating Activity window's collapsed/expanded state explicitly.
    pub fn set_collapsed(&mut self, collapsed: bool) {
        self.collapsed = Some(collapsed);
    }

    pub fn clear_errors(&mut self) {
        self.error = None;
    }

    pub fn apply_activity(&mut self, resp: ActivityResponse) {
        self.items = resp.activity;
        self.loading = false;
        self.error = None;
    }

    pub fn apply_activity_error(&mut self, error: impl Into<String>) {
        self.loading = false;
        self.error = Some(error.into());
    }

    /// Marks any known active items as `"unavailable"` while preserving their URLs and modes
    /// (matching `assets/web/activity.js`) so transient outages do not leave stale `"working"` copy.
    /// Returns `true` when at least one item's state changed.
    pub fn mark_items_unavailable(&mut self) -> bool {
        let mut changed = false;
        for item in &mut self.items {
            if item.state != "unavailable" {
                item.state = "unavailable".to_string();
                changed = true;
            }
        }
        changed
    }

    pub fn apply_error(&mut self, error: impl Into<String>) {
        self.apply_activity_error(error);
    }
}

/// Location search & picker modal state (`/api/location/search`, `/api/location`).
#[derive(Clone)]
pub struct LocationModalState {
    pub current: LocationSettings,
    pub query: TextEdit,
    /// Last `query.text` observed by `sync_query_from_edit`, used to detect live typing through
    /// Rune's `text_input` and immediately invalidate stale candidates/selections.
    last_observed_query: String,
    /// Trimmed query string that produced `self.results`.
    results_for_query: Option<String>,
    /// Monotonic revision bumped on every query change or explicit search to drop stale responses.
    pub search_revision: u64,
    /// Active in-flight `(revision, trimmed_query)` pair awaiting search results.
    in_flight_search: Option<(u64, String)>,
    pub pending_debounce_query: Option<String>,
    pub debounce_remaining_ms: u32,
    pub results: Vec<LocationSearchResult>,
    pub selected_index: Option<usize>,
    pub searching: bool,
    pub saving: bool,
    pub no_matches: bool,
    pub notice: Option<(String, bool)>,
    /// Key of the button that opened the Location modal, if any, so closing returns focus cleanly.
    pub return_focus: Option<String>,
}

impl Default for LocationModalState {
    fn default() -> Self {
        Self {
            current: LocationSettings::default(),
            query: TextEdit::new(""),
            last_observed_query: String::new(),
            results_for_query: None,
            search_revision: 0,
            in_flight_search: None,
            pending_debounce_query: None,
            debounce_remaining_ms: 0,
            results: Vec::new(),
            selected_index: None,
            searching: false,
            saving: false,
            no_matches: false,
            notice: None,
            return_focus: None,
        }
    }
}

impl std::fmt::Debug for LocationModalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocationModalState")
            .field("current", &self.current)
            .field("query", &self.query.text)
            .field("search_revision", &self.search_revision)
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
    /// Returns `true` when Rune has mutated `self.query.text` since the last [`Self::sync_query_from_edit`]
    /// call (because `on_edit_opt` runs before the character edit is applied).
    pub fn has_unobserved_edit(&self) -> bool {
        self.query.text != self.last_observed_query
    }

    /// Detects any live edit applied to `self.query.text` by Rune's `text_input`, immediately
    /// invalidating stale search results & candidate selection and re-arming the 350ms debounce.
    pub fn sync_query_from_edit(&mut self) -> bool {
        if self.query.text == self.last_observed_query {
            return false;
        }
        self.on_query_changed();
        true
    }

    /// Marks the current `self.query.text` as edited: clears stale results & selection, bumps
    /// `search_revision` (invalidating any in-flight search), and arms the 350ms debounce when the
    /// trimmed query has at least 2 characters (matching `assets/web/location.js`).
    pub fn on_query_changed(&mut self) {
        self.last_observed_query = self.query.text.clone();
        let trimmed = self.query.text.trim().to_string();
        self.notice = None;
        self.no_matches = false;
        self.search_revision = self.search_revision.wrapping_add(1);
        self.in_flight_search = None;
        self.searching = false;

        if self.results_for_query.as_deref() != Some(trimmed.as_str()) {
            self.results.clear();
            self.selected_index = None;
            self.results_for_query = None;
        }

        if trimmed.is_empty() {
            self.pending_debounce_query = None;
            self.debounce_remaining_ms = 0;
        } else if trimmed.chars().count() >= 2 {
            self.pending_debounce_query = Some(trimmed);
            self.debounce_remaining_ms = LOCATION_DEBOUNCE_MS;
        } else {
            self.pending_debounce_query = None;
            self.debounce_remaining_ms = 0;
        }
    }

    /// Advances the debounce countdown by `elapsed_ms` (first syncing any pending live edit from
    /// `self.query.text`). Returns `Some(query)` when the timer expires so the caller emits
    /// [`AppCommand::SearchLocation`].
    pub fn tick_debounce(&mut self, elapsed_ms: u32) -> Option<String> {
        let _ = self.sync_query_from_edit();
        let pending = self.pending_debounce_query.as_ref()?;
        if elapsed_ms >= self.debounce_remaining_ms {
            let query = pending.clone();
            self.pending_debounce_query = None;
            self.debounce_remaining_ms = 0;
            self.search_revision = self.search_revision.wrapping_add(1);
            self.in_flight_search = Some((self.search_revision, query.clone()));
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
        let _ = self.sync_query_from_edit();
        self.pending_debounce_query = None;
        self.debounce_remaining_ms = 0;
        let q = self.query.text.trim().to_string();
        if q.is_empty() {
            self.results.clear();
            self.selected_index = None;
            self.results_for_query = None;
            self.in_flight_search = None;
            self.searching = false;
            self.no_matches = false;
            return None;
        }
        self.search_revision = self.search_revision.wrapping_add(1);
        self.in_flight_search = Some((self.search_revision, q.clone()));
        self.searching = true;
        self.no_matches = false;
        self.notice = None;
        Some(q)
    }

    /// Returns `true` when `self.results` belong to the current trimmed `self.query.text`.
    pub fn results_match_query(&self) -> bool {
        !self.results.is_empty()
            && self.results_for_query.as_deref() == Some(self.query.text.trim())
    }

    /// Applies search results only if they match the active in-flight search revision & query.
    pub fn apply_search_results(&mut self, resp: LocationSearchResponse) {
        let _ = self.sync_query_from_edit();
        let Some((rev, expected_query)) = self.in_flight_search.clone() else {
            return;
        };
        if rev != self.search_revision || expected_query != self.query.text.trim() {
            return;
        }
        self.in_flight_search = None;
        self.searching = false;
        self.results_for_query = Some(expected_query);
        self.results = resp.results;
        self.selected_index = if self.results.is_empty() {
            None
        } else {
            Some(0)
        };
        self.no_matches = self.results.is_empty();
        self.notice = None;
    }

    /// Applies search results tagged with the originating `query`, dropping stale responses whose
    /// query no longer matches the active input or in-flight search.
    pub fn apply_search_results_for(&mut self, query: &str, resp: LocationSearchResponse) {
        let _ = self.sync_query_from_edit();
        let trimmed = query.trim();
        if trimmed != self.query.text.trim() {
            return;
        }
        let Some((rev, expected_query)) = self.in_flight_search.as_ref() else {
            return;
        };
        if *rev != self.search_revision || expected_query != trimmed {
            return;
        }
        self.in_flight_search = None;
        self.searching = false;
        self.results_for_query = Some(trimmed.to_string());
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
        let _ = self.sync_query_from_edit();
        let Some((rev, expected_query)) = self.in_flight_search.clone() else {
            return;
        };
        if rev != self.search_revision || expected_query != self.query.text.trim() {
            return;
        }
        self.in_flight_search = None;
        self.searching = false;
        self.results.clear();
        self.selected_index = None;
        self.results_for_query = None;
        self.no_matches = false;
        self.notice = Some((error.into(), true));
    }

    pub fn selected_candidate(&self) -> Option<&LocationSearchResult> {
        if !self.results_match_query() {
            return None;
        }
        let idx = self.selected_index?;
        self.results.get(idx)
    }

    /// Friendly one-line place, e.g. `"Comodoro Rivadavia · UTC−03:00"`. The raw IANA zone only
    /// appears when nothing friendlier is saved; the Location Picker shows it in full.
    pub fn current_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(city) = self.current.city.as_deref() {
            let short = city.split(',').next().unwrap_or(city).trim();
            if !short.is_empty() {
                parts.push(short.to_string());
            }
        }
        if let Some(offset) = self.current.offset.as_deref().filter(|s| !s.is_empty()) {
            parts.push(offset.replace("UTC-", "UTC\u{2212}"));
        } else if parts.is_empty()
            && let Some(zone) = self.current.timezone.as_deref().filter(|s| !s.is_empty())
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
    pub version_menu_open: bool,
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
            version_menu_open: false,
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

/// Active tab inside the 4-tab Settings modal (`Appearance · Notifications · Phones · Account`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    #[default]
    Appearance,
    Notifications,
    Phones,
    Account,
}

impl SettingsTab {
    pub const fn key_suffix(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Notifications => "notifications",
            Self::Phones => "phones",
            Self::Account => "account",
        }
    }
}

/// Settings & Appearance modal state tracking pending/confirmed/error states across all 4 tabs
/// (`Appearance`, `Notifications`, `Phones`, `Account`).
#[derive(Clone)]
pub struct SettingsModalState {
    pub active_tab: SettingsTab,
    pub loading_overview: bool,
    /// `true` on the native Android host where system notifications exist even in standalone mode.
    pub is_android_host: bool,
    /// Linked phone identifier (`GoodMorningLink/<16-hex>` from Android `Sync.cached`, browser UA,
    /// or `bootstrap.gateway.app_link_id`).
    pub device_id: Option<String>,
    /// Current browser Web Push subscription device id (16-hex SHA-256 of endpoint).
    pub current_push_device_id: Option<String>,

    // --- Appearance & Android Widget Theme ---
    pub appearance_pending: bool,
    pub appearance_feedback: Option<(String, bool)>,
    pub widget_theme: WidgetTheme,
    pub confirmed_widget_theme: WidgetTheme,
    pub widget_theme_pending: bool,
    pub widget_theme_feedback: Option<(String, bool)>,

    // --- Notifications & Push Devices ---
    pub push_enabled: bool,
    pub confirmed_push_enabled: bool,
    pub push_pending: bool,
    pub push_feedback: Option<(String, bool)>,
    pub push_devices: Vec<PushDeviceItem>,
    pub app_links: Vec<AppLinkItem>,
    pub push_settings: PushNotificationSettings,
    pub confirmed_push_settings: PushNotificationSettings,
    pub gm_time_edit: TextEdit,
    pub gn_time_edit: TextEdit,
    pub last_synced_gm_time: String,
    pub last_synced_gn_time: String,
    pub push_settings_pending: bool,
    pub push_settings_feedback: Option<(String, bool)>,
    pub removing_push_id: Option<String>,
    pub push_devices_feedback: Option<(String, bool)>,

    // --- Linked Phones ---
    pub phone_code_edit: TextEdit,
    /// Deferred `?link=CODE` deep-link code waiting for hosted bootstrap before opening Settings.
    pub pending_link_code: Option<String>,
    pub link_phone_pending: bool,
    pub unlinking_phone_id: Option<String>,
    pub phones_feedback: Option<(String, bool)>,

    // --- Account (Language & Secretary Avatar) ---
    pub language_pending: bool,
    pub language_feedback: Option<(String, bool)>,
    pub avatar_id: String,
    pub confirmed_avatar_id: String,
    pub avatars: Vec<AvatarOption>,
    pub avatar_pending: bool,
    /// Latest avatar tapped while an earlier `SelectAvatar` request is still in flight.
    pub queued_avatar_selection: Option<String>,
    pub avatar_uploading: bool,
    pub avatar_feedback: Option<(String, bool)>,
    pub custom_avatar_day: Option<rune::Image>,
    pub custom_avatar_night: Option<rune::Image>,
    pub custom_avatar_profile: Option<rune::Image>,
    /// Last fetched `(day, night, profile)` URLs for the custom avatar slot to avoid redundant loads.
    pub custom_avatar_urls: (Option<String>, Option<String>, Option<String>),
}

impl Default for SettingsModalState {
    fn default() -> Self {
        let push_settings = PushNotificationSettings::default();
        Self {
            active_tab: SettingsTab::Appearance,
            loading_overview: false,
            is_android_host: false,
            device_id: None,
            current_push_device_id: None,
            appearance_pending: false,
            appearance_feedback: None,
            widget_theme: WidgetTheme::Clock,
            confirmed_widget_theme: WidgetTheme::Clock,
            widget_theme_pending: false,
            widget_theme_feedback: None,
            push_enabled: false,
            confirmed_push_enabled: false,
            push_pending: false,
            push_feedback: None,
            push_devices: Vec::new(),
            app_links: Vec::new(),
            gm_time_edit: TextEdit::new(&push_settings.gm_time),
            gn_time_edit: TextEdit::new(&push_settings.gn_time),
            last_synced_gm_time: push_settings.gm_time.clone(),
            last_synced_gn_time: push_settings.gn_time.clone(),
            confirmed_push_settings: push_settings.clone(),
            push_settings,
            push_settings_pending: false,
            push_settings_feedback: None,
            removing_push_id: None,
            push_devices_feedback: None,
            phone_code_edit: TextEdit::new(""),
            pending_link_code: None,
            link_phone_pending: false,
            unlinking_phone_id: None,
            phones_feedback: None,
            language_pending: false,
            language_feedback: None,
            avatar_id: "f1".to_string(),
            confirmed_avatar_id: "f1".to_string(),
            avatars: Vec::new(),
            avatar_pending: false,
            queued_avatar_selection: None,
            avatar_uploading: false,
            avatar_feedback: None,
            custom_avatar_day: None,
            custom_avatar_night: None,
            custom_avatar_profile: None,
            custom_avatar_urls: (None, None, None),
        }
    }
}

impl SettingsModalState {
    /// Returns `true` when the morning reminder time input has unsaved edits.
    pub fn is_gm_time_dirty(&self) -> bool {
        self.gm_time_edit.text.trim() != self.last_synced_gm_time
    }

    /// Returns `true` when the evening reminder time input has unsaved edits.
    pub fn is_gn_time_dirty(&self) -> bool {
        self.gn_time_edit.text.trim() != self.last_synced_gn_time
    }

    /// Returns `true` when either reminder time input has unsaved edits.
    pub fn has_unsaved_reminder_times(&self) -> bool {
        self.is_gm_time_dirty() || self.is_gn_time_dirty()
    }

    /// Returns the best custom avatar thumbnail image for the `"custom"` card in Settings → Account.
    pub fn custom_avatar_preview(&self) -> Option<&rune::Image> {
        self.custom_avatar_profile
            .as_ref()
            .or(self.custom_avatar_day.as_ref())
            .or(self.custom_avatar_night.as_ref())
    }
}

impl std::fmt::Debug for SettingsModalState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsModalState")
            .field("active_tab", &self.active_tab)
            .field("loading_overview", &self.loading_overview)
            .field("is_android_host", &self.is_android_host)
            .field("device_id", &self.device_id)
            .field("current_push_device_id", &self.current_push_device_id)
            .field("widget_theme", &self.widget_theme)
            .field("push_enabled", &self.push_enabled)
            .field("push_devices_len", &self.push_devices.len())
            .field("app_links_len", &self.app_links.len())
            .field("avatar_id", &self.avatar_id)
            .field("avatars_len", &self.avatars.len())
            .finish()
    }
}

// ---------------------------------------------------------------------------
// Unified GoodMorning Application State
// ---------------------------------------------------------------------------

/// Root state container for the complete unified GoodMorning Rune application.
pub struct GoodMorningAppState {
    pub bootstrap: Option<BootstrapResponse>,
    pub appearance: Appearance,
    confirmed_appearance: Appearance,
    pub locale: Locale,
    confirmed_locale: Locale,
    pub temp_unit: TemperatureUnit,
    /// Account/clock day-vs-night theme (from bootstrap, schedule clock, or location save), kept
    /// distinct from route-forced Morning (Day) / Evening (Night) briefing themes.
    pub clock_is_night: bool,
    pub prefers_reduced_motion: bool,
    /// Latest OS/browser reduced-motion signal observed from `Cx::is_reduced_motion()` so `poll`
    /// and `visibilitychange` hooks never unpause animations when system reduced motion is active.
    system_reduced_motion: Cell<bool>,
    /// Tracks the last `(asset_registry_ptr, playing)` state sent to `desk_anim` so
    /// `sync_desk_animation` only acquires the animation mutex on actual state transitions.
    last_desk_anim_playing: Cell<Option<(usize, bool)>>,
    /// Whether the host window/tab is currently visible (`!document.hidden` on web).
    pub host_visible: bool,
    pub route: AppRoute,
    pub transition_dir: SlideDirection,
    /// Smoothly animated local rect `[x, y, w, h]` of the floating active pill behind the
    /// desktop navigation bar (`Morning · Evening · Schedule · Secretary · Letters · About me`).
    pub nav_pill_rect: rune::Live<[f32; 4]>,
    /// Whether [`Self::nav_pill_rect`] has been initialized from a real layout measurement yet
    /// so the first frame snaps cleanly without gliding in from `[0, 0, 0, 0]`.
    pub nav_pill_ready: Cell<bool>,
    /// Route index (`0..6`) last applied to [`Self::nav_pill_rect`].
    nav_pill_route_idx: Cell<Option<usize>>,
    /// Last target local rect published to [`Self::nav_pill_rect`] so unchanged relayouts
    /// never fire spurious `Live::snap` wakes or interrupt an active glide spring.
    nav_pill_target: Cell<Option<[f32; 4]>>,
    /// Cached window-space `[x, y, w, h]` of `gm-desktop-nav-pills`.
    nav_bar_rect: Cell<Option<[f32; 4]>>,
    /// Cached window-space `[x, y, w, h]` of each desktop nav tab indexed by `route_order` (`0..6`).
    nav_tab_rects: Cell<[Option<[f32; 4]>; 6]>,
    /// Scroll-pane and natural content heights for `Letters` / `About Me` bottom clearance.
    letters_pane_h: Cell<f32>,
    letters_content_h: Cell<f32>,
    letters_needs_clearance: Cell<bool>,
    about_me_pane_h: Cell<f32>,
    about_me_content_h: Cell<f32>,
    about_me_needs_clearance: Cell<bool>,
    /// `true` while the user is actively completing first-time setup in `/chat?mode=initialize`
    /// so mid-setup bootstrap refreshes do not kick them back to the Initialize welcome card.
    pub initialize_chat_active: bool,
    pub morning: BriefingViewState,
    pub evening: BriefingViewState,
    pub offline_morning: BriefingViewState,
    pub offline_evening: BriefingViewState,
    requested_offline_edition: Option<EditionKind>,
    pub schedule: ScheduleViewState,
    pub chat: ChatViewState,
    pub letters: LettersViewState,
    pub about_me: AboutMeViewState,
    pub activity: ActivityDrawerState,
    pub location: LocationModalState,
    pub patch_notes: PatchNotesModalState,
    pub settings: SettingsModalState,
    pub overlay: ActiveOverlay,
    /// Compact mobile "More" navigation drawer (`Letters`, `About me`, `Location`).
    pub phone_more_open: bool,
    /// Compact mid-width desktop (`760..1020pt`) "More" drawer (`Letters`, `About me`).
    pub desktop_more_open: bool,
    /// Monotonic host timestamp (`ms`) updated by `gm_web::host::poll_app`.
    pub host_now_ms: f64,
    /// Epoch seconds when the user last left Secretary Chat / Quick Chat (or backgrounded while
    /// viewing it), used for the 15-minute idle fresh-chat reset.
    pub chat_away_since_secs: Option<f64>,
    /// Deadline (`ms`) during which an overlay/drawer is smoothly animating closed so browser-native
    /// APNG `<img>` stays suppressed underneath the closing sheet (`~220ms`).
    pub overlay_closing_until_ms: f64,
    pub maintenance: Option<MaintenanceOverlay>,
    pub auth_required: Option<AuthPromptKind>,
    /// Monotonic session generation incremented on HTTP 401 / sign-out so late responses captured
    /// before an auth reset cannot repopulate private data or clear `auth_required`.
    session_gen: u64,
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
        let clock_is_night = matches!(
            route,
            AppRoute::Evening | AppRoute::Offline(EditionKind::Gn)
        );
        let mut morning = BriefingViewState::waiting_room(
            EditionKind::Gm,
            String::new(),
            None,
            None,
            None,
            true,
            appearance,
            locale,
        );
        morning.render_backdrop = false;

        let mut evening = BriefingViewState::waiting_room(
            EditionKind::Gn,
            String::new(),
            None,
            None,
            None,
            true,
            appearance,
            locale,
        );
        evening.render_backdrop = false;

        let mut offline_morning = BriefingViewState::waiting_room(
            EditionKind::Gm,
            String::new(),
            None,
            None,
            None,
            false,
            appearance,
            locale,
        );
        offline_morning.render_backdrop = false;

        let mut offline_evening = BriefingViewState::waiting_room(
            EditionKind::Gn,
            String::new(),
            None,
            None,
            None,
            false,
            appearance,
            locale,
        );
        offline_evening.render_backdrop = false;

        let mut schedule = ScheduleViewState::new(None, locale, appearance);
        schedule.render_backdrop = false;
        schedule.clock_theme = if clock_is_night {
            EditionKind::Gn
        } else {
            EditionKind::Gm
        };

        let mut chat = ChatViewState::new();
        chat.render_backdrop = false;

        Self {
            bootstrap: None,
            appearance,
            confirmed_appearance: appearance,
            locale,
            confirmed_locale: locale,
            temp_unit: TemperatureUnit::Celsius,
            clock_is_night,
            prefers_reduced_motion: false,
            system_reduced_motion: Cell::new(false),
            last_desk_anim_playing: Cell::new(None),
            host_visible: true,
            route,
            transition_dir: SlideDirection::None,
            nav_pill_rect: rune::Live::new([0.0; 4]),
            nav_pill_ready: Cell::new(false),
            nav_pill_route_idx: Cell::new(None),
            nav_pill_target: Cell::new(None),
            nav_bar_rect: Cell::new(None),
            nav_tab_rects: Cell::new([None; 6]),
            letters_pane_h: Cell::new(0.0),
            letters_content_h: Cell::new(0.0),
            letters_needs_clearance: Cell::new(false),
            about_me_pane_h: Cell::new(0.0),
            about_me_content_h: Cell::new(0.0),
            about_me_needs_clearance: Cell::new(false),
            initialize_chat_active: false,
            morning,
            evening,
            offline_morning,
            offline_evening,
            requested_offline_edition: match route {
                AppRoute::Offline(k) => Some(k),
                _ => None,
            },
            schedule,
            chat,
            letters: LettersViewState::default(),
            about_me: AboutMeViewState::default(),
            activity: ActivityDrawerState::default(),
            location: LocationModalState::default(),
            patch_notes: PatchNotesModalState::default(),
            settings: SettingsModalState::default(),
            overlay: ActiveOverlay::None,
            phone_more_open: false,
            desktop_more_open: false,
            host_now_ms: 0.0,
            chat_away_since_secs: None,
            overlay_closing_until_ms: 0.0,
            maintenance: None,
            auth_required: None,
            session_gen: 0,
            assets: None,
            pending_commands: Vec::new(),
        }
    }

    /// Returns `true` when `/api/activity` currently lists `chat_id` as working/waiting/queued.
    pub fn is_chat_active_in_activity(&self, chat_id: &str) -> bool {
        self.activity.items.iter().any(|item| {
            item.url.contains(&format!("id={chat_id}"))
                || item.url.ends_with(&format!("/{chat_id}"))
        })
    }

    /// Returns `true` when account setup has not yet completed.
    pub fn is_setup_incomplete(&self) -> bool {
        self.bootstrap.as_ref().is_some_and(|b| !b.initialized)
    }

    /// Records the start of an absence from Secretary Chat / Quick Chat without overwriting an
    /// earlier departure timestamp.
    pub fn mark_chat_away(&mut self, now_epoch_secs: f64) {
        if now_epoch_secs > 0.0 && self.chat_away_since_secs.is_none() {
            self.chat_away_since_secs = Some(now_epoch_secs);
        }
    }

    /// Resets a settled, read active chat to a fresh empty conversation when returning after at
    /// least `RESUME_INACTIVITY_SECONDS` away. Always clears `chat_away_since_secs`.
    pub fn maybe_reset_idle_chat_on_enter(&mut self, now_epoch_secs: f64) -> bool {
        let away = self.chat_away_since_secs.take();
        let active_in_activity = self
            .chat
            .active_chat_id
            .as_deref()
            .is_some_and(|cid| self.is_chat_active_in_activity(cid));
        let setup_incomplete = self.is_setup_incomplete();
        if self.chat.should_reset_to_fresh_after_idle(
            now_epoch_secs,
            away,
            active_in_activity,
            setup_incomplete,
        ) {
            self.chat.start_new_chat();
            return true;
        }
        false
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

    /// Returns the offline [`BriefingViewState`] for `kind`.
    pub const fn offline_for(&self, kind: EditionKind) -> &BriefingViewState {
        match kind {
            EditionKind::Gm => &self.offline_morning,
            EditionKind::Gn => &self.offline_evening,
        }
    }

    /// Returns a mutable reference to the offline [`BriefingViewState`] for `kind`.
    pub fn offline_for_mut(&mut self, kind: EditionKind) -> &mut BriefingViewState {
        match kind {
            EditionKind::Gm => &mut self.offline_morning,
            EditionKind::Gn => &mut self.offline_evening,
        }
    }

    /// Returns whether a global blocking modal (Maintenance 503 or Auth 401/403) is active.
    pub const fn has_blocking_overlay(&self) -> bool {
        self.maintenance.is_some() || self.auth_required.is_some()
    }

    /// Returns the effective night flag for the active route:
    /// - `Morning` & `Offline(Gm)` always resolve Day themes,
    /// - `Evening` & `Offline(Gn)` always resolve Night themes,
    /// - All other routes (`Schedule`, `Chat`, `Letters`, `AboutMe`, `Initialize`) follow
    ///   `self.clock_is_night` consistently without being clobbered by visiting Morning/Evening.
    pub const fn effective_is_night(&self) -> bool {
        match self.route {
            AppRoute::Morning | AppRoute::Offline(EditionKind::Gm) => false,
            AppRoute::Evening | AppRoute::Offline(EditionKind::Gn) => true,
            _ => self.clock_is_night,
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
        if self.is_offline_route() || self.route == AppRoute::Chat || self.has_blocking_overlay() {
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
        if self.is_offline_route() || self.has_blocking_overlay() {
            return;
        }
        self.overlay = ActiveOverlay::None;
        self.phone_more_open = false;
        self.desktop_more_open = false;
        self.chat.quick_chat_open = true;
        self.chat.quick_chat_unread = false;
        if let Some(p) = prompt.filter(|s| !s.trim().is_empty()) {
            self.chat.composer = TextEdit::new(p);
        }
    }

    /// Closes the shared Floating Quick Chat drawer (and converts any non-QuickChat pending
    /// schedule actions cleanly into authoritative commands).
    pub fn close_quick_chat(&mut self) {
        if self.chat.quick_chat_open {
            self.note_overlay_closed();
        }
        self.chat.quick_chat_open = false;
        let drained = self.schedule.drain_actions();
        for action in drained {
            if !matches!(action, ScheduleAction::OpenQuickChat { .. }) {
                self.push_schedule_action_command(action);
            }
        }
    }

    /// Marks the start of a ~220ms overlay close window so browser-native APNG overlays stay
    /// suppressed underneath a smoothly animating-out drawer on `wasm32`.
    pub fn note_overlay_closed(&mut self) {
        if !self.effective_reduced_motion() && self.host_now_ms > 0.0 {
            self.overlay_closing_until_ms = self.host_now_ms + 220.0;
        }
    }

    /// Returns `true` while an overlay/drawer is within its smooth closing transition window.
    pub fn is_overlay_closing(&self) -> bool {
        !self.effective_reduced_motion() && self.overlay_closing_until_ms > self.host_now_ms
    }

    /// Returns whether the active briefing route's Sections picker drawer is currently open.
    pub const fn is_section_picker_open(&self) -> bool {
        match self.route {
            AppRoute::Morning => self.morning.section_picker_open,
            AppRoute::Evening => self.evening.section_picker_open,
            AppRoute::Offline(EditionKind::Gm) => self.offline_morning.section_picker_open,
            AppRoute::Offline(EditionKind::Gn) => self.offline_evening.section_picker_open,
            _ => false,
        }
    }

    /// The Morning or Evening page on screen, if that is the current route.
    fn routed_briefing(&self) -> Option<&BriefingViewState> {
        match self.route {
            AppRoute::Morning => Some(&self.morning),
            AppRoute::Evening => Some(&self.evening),
            _ => None,
        }
    }

    /// Returns whether the evening check-in pop-up is on screen. Drawers, Quick Chat and blocking
    /// overlays take its place while they are open; it returns once they close.
    pub fn is_checkin_modal_visible(&self) -> bool {
        self.overlay == ActiveOverlay::None
            && !self.phone_more_open
            && !self.desktop_more_open
            && !self.has_blocking_overlay()
            && !self.is_quick_chat_open()
            && self
                .routed_briefing()
                .is_some_and(|b| b.is_checkin_modal_visible() && !b.section_picker_open)
    }

    /// Closes the evening check-in pop-up on the current page, keeping its answers.
    pub fn close_checkin_modal(&mut self) {
        match self.route {
            AppRoute::Morning => self.morning.close_checkin_modal(),
            AppRoute::Evening => self.evening.close_checkin_modal(),
            _ => {}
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

    /// Maps a single [`ScheduleAction`] to its ONE authoritative [`AppCommand`] (never emitting
    /// duplicate commands).
    fn push_schedule_action_command(&mut self, action: ScheduleAction) {
        match action {
            ScheduleAction::OpenQuickChat { prompt } => {
                self.open_quick_chat(prompt);
            }
            ScheduleAction::SubmitTick(req) => {
                self.pending_commands
                    .push(AppCommand::SubmitScheduleTick(req));
            }
            ScheduleAction::SetMode(mode) => {
                let offset = self.schedule.schedule.as_ref().map_or(0, |s| s.offset);
                self.pending_commands
                    .push(AppCommand::FetchSchedule { mode, offset });
            }
            ScheduleAction::NavigateOffset(offset) => {
                let mode = self.schedule.requested_mode();
                self.pending_commands
                    .push(AppCommand::FetchSchedule { mode, offset });
            }
            ScheduleAction::JumpToday => {
                let mode = self.schedule.requested_mode();
                self.pending_commands
                    .push(AppCommand::FetchSchedule { mode, offset: 0 });
            }
            ScheduleAction::Refresh => {
                let mode = self.schedule.requested_mode();
                let offset = self.schedule.schedule.as_ref().map_or(0, |s| s.offset);
                self.pending_commands
                    .push(AppCommand::FetchSchedule { mode, offset });
            }
        }
    }

    /// Drains all queued [`AppCommand`]s (including any pending actions from `schedule` and `chat`)
    /// in emission order. Every user operation emits strictly ONE authoritative command.
    pub fn drain_commands(&mut self) -> Vec<AppCommand> {
        let sched_actions = self.schedule.drain_actions();
        for action in sched_actions {
            self.push_schedule_action_command(action);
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
            let fetch_activity = matches!(action, ChatAction::SendMessage { .. });
            self.pending_commands.push(AppCommand::Chat(action));
            if fetch_activity {
                self.pending_commands.push(AppCommand::FetchActivity);
            }
        }

        std::mem::take(&mut self.pending_commands)
    }

    /// Handles a [`BriefingAction`] emitted by `gm_briefing`, coordinating navigation, Quick Chat,
    /// external URL validation, and single-command forwarding to the host queue.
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
                    date: Some(date),
                    kind,
                });
            }
            BriefingAction::Reload { kind, date } => {
                self.pending_commands
                    .push(AppCommand::FetchEdition { date, kind });
            }
            BriefingAction::CloseSectionPicker => {
                self.note_overlay_closed();
            }
            other => {
                let fetch_activity = matches!(
                    other,
                    BriefingAction::Generate { .. } | BriefingAction::Regenerate { .. }
                );
                self.pending_commands.push(AppCommand::Briefing(other));
                if fetch_activity {
                    self.pending_commands.push(AppCommand::FetchActivity);
                }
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
                let fetch_activity = matches!(other, ChatAction::SendMessage { .. });
                self.pending_commands.push(AppCommand::Chat(other));
                if fetch_activity {
                    self.pending_commands.push(AppCommand::FetchActivity);
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Activity & Queue In-App Link Parsing & Navigation
    // -----------------------------------------------------------------------

    /// Parses an activity URL (root-relative or matching a hosted origin in
    /// `bootstrap.gateway.hosts`, rejecting embedded credentials) into a typed in-app target.
    pub fn parse_in_app_activity_target(&self, raw_url: &str) -> Option<InAppActivityTarget> {
        let trimmed = raw_url.trim();
        if trimmed.is_empty()
            || trimmed
                .bytes()
                .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'<' || b == b'>')
        {
            return None;
        }

        let path_and_query = if trimmed.starts_with('/') {
            // Reject protocol-relative `//host/...` URLs.
            if trimmed.starts_with("//") {
                return None;
            }
            trimmed
        } else {
            // Accept absolute http(s) URLs ONLY when their origin matches `bootstrap.gateway.hosts`
            // (and with zero embedded credentials).
            let rest = trimmed
                .strip_prefix("https://")
                .or_else(|| trimmed.strip_prefix("http://"))?;
            let (authority, tail) = match rest.find(['/', '?', '#']) {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, "/"),
            };
            if authority.is_empty() || authority.contains('@') {
                return None;
            }
            let scheme = if trimmed.starts_with("https://") {
                "https"
            } else {
                "http"
            };
            let full_origin = format!("{scheme}://{authority}");
            let host_only = authority.split(':').next().unwrap_or("");
            let known_host = self.bootstrap.as_ref().is_some_and(|bs| {
                bs.gateway.hosts.iter().any(|h| {
                    let h = h.trim().trim_end_matches('/');
                    h.eq_ignore_ascii_case(&full_origin)
                        || h.eq_ignore_ascii_case(authority)
                        || h.eq_ignore_ascii_case(host_only)
                })
            });
            if !known_host {
                return None;
            }
            if tail.starts_with('/') { tail } else { "/" }
        };

        // Strip any `#fragment`
        let path_and_query = path_and_query
            .split_once('#')
            .map_or(path_and_query, |(p, _)| p);
        let (path, query) = match path_and_query.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (path_and_query, None),
        };
        let clean = path.strip_suffix(".html").unwrap_or(path);

        if clean == "/chat" {
            if let Some(q) = query {
                for pair in q.split('&') {
                    if pair == "mode=initialize" {
                        return Some(InAppActivityTarget::StartInitialize);
                    }
                    if let Some(id) = pair.strip_prefix("id=")
                        && validate_hex32_id(id, "chat_id").is_ok()
                    {
                        return Some(InAppActivityTarget::OpenChat {
                            chat_id: id.to_string(),
                        });
                    }
                }
            }
            return Some(InAppActivityTarget::Route(AppRoute::Chat));
        }

        if let Some(rest) = clean.strip_prefix("/d/")
            && let Some((date, edition_str)) = rest.split_once('/')
            && validate_iso_date(date).is_ok()
        {
            let kind = match edition_str {
                "gm" => Some(EditionKind::Gm),
                "gn" => Some(EditionKind::Gn),
                _ => None,
            };
            if let Some(kind) = kind {
                return Some(InAppActivityTarget::OpenEdition {
                    date: Some(date.to_string()),
                    kind,
                });
            }
        }

        AppRoute::from_path(path_and_query).map(InAppActivityTarget::Route)
    }

    /// Jumps to an activity item's target inside the app, never downgrading GoodMorning's own
    /// origins or relative paths to `OpenExternalUrl`.
    pub fn open_activity_url(&mut self, raw_url: &str) {
        self.close_overlay();
        if let Some(target) = self.parse_in_app_activity_target(raw_url) {
            self.apply_activity_target(target);
        }
    }

    fn apply_activity_target(&mut self, target: InAppActivityTarget) {
        match target {
            InAppActivityTarget::OpenChat { chat_id } => {
                self.set_route_internal(AppRoute::Chat);
                self.chat.select_chat(&chat_id);
                self.pending_commands.push(AppCommand::OpenChat { chat_id });
            }
            InAppActivityTarget::OpenEdition { date, kind } => {
                let route = match kind {
                    EditionKind::Gm => AppRoute::Morning,
                    EditionKind::Gn => AppRoute::Evening,
                };
                self.set_route_internal(route);
                self.pending_commands
                    .push(AppCommand::FetchEdition { date, kind });
            }
            InAppActivityTarget::StartInitialize => {
                self.start_initialize_chat();
            }
            InAppActivityTarget::Route(route) => {
                self.navigate(route);
            }
        }
    }

    /// Starts the first-time setup conversation (`/chat?mode=initialize`), preserving the open
    /// setup chat across mid-setup bootstrap refreshes until `bootstrap.initialized == true`.
    pub fn start_initialize_chat(&mut self) {
        self.initialize_chat_active = true;
        self.set_route_internal(AppRoute::Chat);
        self.pending_commands.push(AppCommand::StartInitializeChat);
    }

    // -----------------------------------------------------------------------
    // Navigation & Live Appearance / Language / Temperature Updates
    // -----------------------------------------------------------------------

    fn sync_nav_pill_rect(&self, force_snap: bool) {
        let Some(bar) = self.nav_bar_rect.get() else {
            return;
        };
        let Some(idx) = active_nav_index(self.route) else {
            return;
        };
        let Some(tab) = self.nav_tab_rects.get()[idx] else {
            return;
        };
        let local = [tab[0] - bar[0], tab[1] - bar[1], tab[2], tab[3]];
        if local[2] <= 0.0 || local[3] <= 0.0 {
            return;
        }
        let was_ready = self.nav_pill_ready.get();
        let route_changed = self.nav_pill_route_idx.get() != Some(idx);
        if was_ready
            && !route_changed
            && self
                .nav_pill_target
                .get()
                .is_some_and(|prev| rect_approx_eq(prev, local))
        {
            return;
        }
        self.nav_pill_route_idx.set(Some(idx));
        self.nav_pill_ready.set(true);
        self.nav_pill_target.set(Some(local));
        if force_snap || !was_ready || !route_changed {
            self.nav_pill_rect.snap(local);
        } else {
            self.nav_pill_rect.set(local);
        }
    }

    /// Records the window-space rect of the desktop nav pill container (`gm-desktop-nav-pills`).
    /// Returns `true` when no view rebuild is needed (so callers can mark `tx.live_only()`).
    pub fn record_nav_bar_rect(&self, rect: [f32; 4], reduced_motion: bool) -> bool {
        if self
            .nav_bar_rect
            .get()
            .is_some_and(|prev| rect_approx_eq(prev, rect))
        {
            return true;
        }
        let was_ready = self.nav_pill_ready.get();
        self.nav_bar_rect.set(Some(rect));
        let _ = reduced_motion;
        // Snap on container resize/relayout so the pill stays glued to the active tab.
        self.sync_nav_pill_rect(true);
        was_ready == self.nav_pill_ready.get()
    }

    /// Records the window-space rect of a desktop nav tab button and updates the gliding pill.
    /// Returns `true` when no view rebuild is needed (so callers can mark `tx.live_only()`).
    pub fn record_nav_tab_rect(
        &self,
        route: AppRoute,
        rect: [f32; 4],
        reduced_motion: bool,
    ) -> bool {
        let Some(idx) = active_nav_index(route) else {
            return true;
        };
        let mut rects = self.nav_tab_rects.get();
        if rects[idx].is_some_and(|prev| rect_approx_eq(prev, rect)) {
            return true;
        }
        let was_ready = self.nav_pill_ready.get();
        rects[idx] = Some(rect);
        self.nav_tab_rects.set(rects);
        if active_nav_index(self.route) == Some(idx) {
            self.sync_nav_pill_rect(reduced_motion);
        }
        was_ready == self.nav_pill_ready.get()
    }

    /// Returns the bottom padding for `letters-page` (`24.0` when content fits without being
    /// covered by the floating Quick Chat pill, otherwise `136.0`).
    pub(crate) fn letters_bottom_pad(&self) -> f32 {
        if self.letters_needs_clearance.get() {
            136.0
        } else {
            24.0
        }
    }

    /// Records the `Letters` scroll pane or natural content height (excluding bottom padding).
    /// Returns `true` when the page needs a rebuild because the clearance decision flipped.
    pub(crate) fn record_letters_layout(
        &self,
        pane_h: Option<f32>,
        content_h: Option<f32>,
        show_quick_chat_pill: bool,
    ) -> bool {
        update_scroll_clearance(
            &self.letters_pane_h,
            &self.letters_content_h,
            &self.letters_needs_clearance,
            pane_h,
            content_h,
            show_quick_chat_pill,
        )
    }

    /// Returns the bottom padding for `about-me-page` (`24.0` when content fits without being
    /// covered by the floating Quick Chat pill, otherwise `136.0`).
    pub(crate) fn about_me_bottom_pad(&self) -> f32 {
        if self.about_me_needs_clearance.get() {
            136.0
        } else {
            24.0
        }
    }

    /// Records the `About Me` scroll pane or natural content height (excluding bottom padding).
    /// Returns `true` when the page needs a rebuild because the clearance decision flipped.
    pub(crate) fn record_about_me_layout(
        &self,
        pane_h: Option<f32>,
        content_h: Option<f32>,
        show_quick_chat_pill: bool,
    ) -> bool {
        update_scroll_clearance(
            &self.about_me_pane_h,
            &self.about_me_content_h,
            &self.about_me_needs_clearance,
            pane_h,
            content_h,
            show_quick_chat_pill,
        )
    }

    fn set_route_internal(&mut self, route: AppRoute) {
        if self.route != route {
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
            self.sync_nav_pill_rect(self.effective_reduced_motion());
        }
        self.overlay = ActiveOverlay::None;
        self.phone_more_open = false;
        self.desktop_more_open = false;
        if matches!(route, AppRoute::Chat | AppRoute::Offline(_)) {
            self.chat.quick_chat_open = false;
        }
        if let AppRoute::Offline(kind) = route {
            self.requested_offline_edition = Some(kind);
        }
    }

    /// Switches to `route` with directional [`SlideDirection`] computed from route order so
    /// [`gm_ui::motion::screen_enter`] slides solidly without ghosting. Does NOT overwrite
    /// `self.clock_is_night` when visiting Morning or Evening briefings.
    pub fn navigate(&mut self, route: AppRoute) {
        if self.route == route {
            self.overlay = ActiveOverlay::None;
            self.phone_more_open = false;
            self.desktop_more_open = false;
            return;
        }
        self.set_route_internal(route);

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
                self.requested_offline_edition = Some(kind);
                self.pending_commands.push(AppCommand::FetchOffline(kind));
            }
            AppRoute::Schedule => {
                if self.schedule.schedule.is_none() {
                    self.schedule.loading = true;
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

    fn apply_appearance_local(&mut self, appearance: Appearance) {
        self.appearance = appearance;
        self.morning.appearance = appearance;
        self.evening.appearance = appearance;
        self.offline_morning.appearance = appearance;
        self.offline_evening.appearance = appearance;
        self.schedule.set_appearance(appearance);
        if let Some(bs) = self.bootstrap.as_mut() {
            bs.appearance.style = appearance.style;
            bs.appearance.day = appearance.day;
            bs.appearance.night = appearance.night;
        }
    }

    /// Updates `appearance` (Soft/Pixel + Day/Night schemes) live across every sub-view without
    /// reloading, optionally emitting [`AppCommand::SaveAppearance`] and marking saving pending
    /// until [`Self::apply_appearance_saved`] or [`Self::apply_appearance_failed`] is called.
    pub fn set_appearance(&mut self, appearance: Appearance, emit_save: bool) {
        self.apply_appearance_local(appearance);
        if emit_save {
            self.settings.appearance_pending = true;
            self.settings.appearance_feedback =
                Some((tr_or(self.locale, "Saving…", "正在保存…"), false));
            self.pending_commands
                .push(AppCommand::SaveAppearance(appearance));
        } else {
            self.confirmed_appearance = appearance;
            self.settings.appearance_pending = false;
        }
    }

    /// Confirms a persisted `POST /api/color-schemes` response.
    pub fn apply_appearance_saved(&mut self, appearance: Appearance) {
        self.confirmed_appearance = appearance;
        self.apply_appearance_local(appearance);
        self.settings.appearance_pending = false;
        self.settings.appearance_feedback = Some((
            tr_or(self.locale, "Color schemes saved.", "外观配色已保存。"),
            false,
        ));
    }

    /// Rolls back an unconfirmed appearance change after a server/network error.
    pub fn apply_appearance_failed(&mut self, error: impl Into<String>) {
        let prev = self.confirmed_appearance;
        self.apply_appearance_local(prev);
        self.settings.appearance_pending = false;
        self.settings.appearance_feedback = Some((error.into(), true));
    }

    fn apply_locale_local(&mut self, locale: Locale) {
        self.locale = locale;
        self.morning.locale = locale;
        self.evening.locale = locale;
        self.offline_morning.locale = locale;
        self.offline_evening.locale = locale;
        self.schedule.set_locale(locale);
        if let Some(bs) = self.bootstrap.as_mut() {
            bs.language = locale;
        }
    }

    /// Updates the display `locale` (`en` ↔ `zh-CN`) live across every sub-view without reloading,
    /// optionally emitting [`AppCommand::SaveLanguage`] with pending status until confirmed.
    pub fn set_locale(&mut self, locale: Locale, emit_save: bool) {
        self.apply_locale_local(locale);
        if emit_save {
            self.settings.language_pending = true;
            self.settings.language_feedback = Some((tr_or(locale, "Saving…", "正在保存…"), false));
            self.pending_commands.push(AppCommand::SaveLanguage(locale));
        } else {
            self.confirmed_locale = locale;
            self.settings.language_pending = false;
        }
    }

    /// Confirms a persisted `POST /api/language` response.
    pub fn apply_language_saved(&mut self, locale: Locale) {
        self.confirmed_locale = locale;
        self.apply_locale_local(locale);
        self.settings.language_pending = false;
        self.settings.language_feedback =
            Some((tr_or(locale, "Language saved.", "界面语言已保存。"), false));
    }

    /// Rolls back an unconfirmed language change after a server/network error.
    pub fn apply_language_failed(&mut self, error: impl Into<String>) {
        let prev = self.confirmed_locale;
        self.apply_locale_local(prev);
        self.settings.language_pending = false;
        self.settings.language_feedback = Some((error.into(), true));
    }

    /// Updates the temperature display unit (`°C` / `°F`) live across Morning, Evening, and
    /// Offline briefings, optionally emitting [`AppCommand::SaveTemperatureUnit`].
    pub fn set_temperature_unit(&mut self, unit: TemperatureUnit, emit_save: bool) {
        self.temp_unit = unit;
        self.morning.set_temperature_unit(unit);
        self.evening.set_temperature_unit(unit);
        self.offline_morning.set_temperature_unit(unit);
        self.offline_evening.set_temperature_unit(unit);
        if emit_save {
            self.pending_commands
                .push(AppCommand::SaveTemperatureUnit(unit));
        }
    }

    /// Updates the account/clock day-vs-night theme for shared routes (`Schedule`, `Chat`,
    /// `Letters`, `AboutMe`, `Initialize`) and keeps `schedule.clock_theme` synchronized.
    pub fn set_clock_is_night(&mut self, is_night: bool) {
        self.clock_is_night = is_night;
        let kind = if is_night {
            EditionKind::Gn
        } else {
            EditionKind::Gm
        };
        self.schedule.clock_theme = kind;
    }

    /// Alias for [`Self::set_clock_is_night`].
    pub fn set_is_night(&mut self, is_night: bool) {
        self.set_clock_is_night(is_night);
    }

    /// Updates `prefers_reduced_motion` across the shell and briefing sub-views without overriding
    /// an active OS/browser `prefers-reduced-motion: reduce` preference with `Some(false)`.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.prefers_reduced_motion = reduced;
        let override_val = reduced.then_some(true);
        self.morning.reduced_motion_override = override_val;
        self.evening.reduced_motion_override = override_val;
        self.offline_morning.reduced_motion_override = override_val;
        self.offline_evening.reduced_motion_override = override_val;
    }

    /// Records the latest OS/browser reduced-motion signal from `Cx::is_reduced_motion()`.
    pub fn sync_system_reduced_motion(&self, reduced: bool) {
        self.system_reduced_motion.set(reduced);
    }

    /// Synchronizes responsive navigation drawer flags whenever the viewport width crosses
    /// desktop/secondary nav breakpoints, preventing leaked mobile drawers across resizes.
    pub fn sync_viewport_width(&mut self, width: f32) -> bool {
        let mut changed = false;
        if width >= crate::shell::DESKTOP_NAV_BREAKPOINT && self.phone_more_open {
            self.phone_more_open = false;
            changed = true;
        }
        if (width < crate::shell::DESKTOP_NAV_BREAKPOINT
            || width >= crate::shell::SECONDARY_NAV_BREAKPOINT)
            && self.desktop_more_open
        {
            self.desktop_more_open = false;
            changed = true;
        }
        changed
    }

    /// Returns the unified reduced-motion flag combining explicit app preference and OS/browser
    /// `prefers-reduced-motion: reduce`.
    pub fn effective_reduced_motion(&self) -> bool {
        self.prefers_reduced_motion || self.system_reduced_motion.get()
    }

    /// Returns `true` when a desk secretary APNG is currently visible on the active route (or in
    /// an open empty Quick Chat drawer) and allowed to animate — paused when scrolled off-screen,
    /// on non-desk routes, behind modal overlays, when the tab is hidden, or under reduced motion.
    pub fn should_play_desk_animation(&self, reduced_motion: bool) -> bool {
        if !self.host_visible
            || reduced_motion
            || self.effective_reduced_motion()
            || self.overlay != ActiveOverlay::None
            || self.phone_more_open
            || self.desktop_more_open
            || self.has_blocking_overlay()
            || self.is_checkin_modal_visible()
        {
            return false;
        }
        let chat_is_empty = self
            .chat
            .detail
            .as_ref()
            .is_none_or(|d| d.messages.is_empty());
        if self.is_quick_chat_open() {
            return chat_is_empty;
        }
        match self.route {
            AppRoute::Morning => self.morning.is_desk_hero_visible(),
            AppRoute::Evening => self.evening.is_desk_hero_visible(),
            AppRoute::Offline(EditionKind::Gm) => self.offline_morning.is_desk_hero_visible(),
            AppRoute::Offline(EditionKind::Gn) => self.offline_evening.is_desk_hero_visible(),
            AppRoute::Initialize => true,
            AppRoute::Chat => chat_is_empty,
            AppRoute::Schedule | AppRoute::Letters | AppRoute::AboutMe => false,
        }
    }

    /// Synchronizes `AssetRegistry::desk_anim` playback state on state transitions only
    /// (zero mutex locking on steady-state frames). On non-embedded `wasm32`, desk scenes render
    /// via browser-native `El::web_image_fit` so `desk_anim` stays permanently paused.
    pub fn sync_desk_animation(&self, reduced_motion: bool) {
        let Some(reg) = self.assets.as_ref() else {
            self.last_desk_anim_playing.set(None);
            return;
        };
        let should_play = if cfg!(all(
            target_arch = "wasm32",
            not(feature = "embedded-assets")
        )) {
            false
        } else {
            self.should_play_desk_animation(reduced_motion)
        };
        let key = (reg as *const AssetRegistry as usize, should_play);
        if self.last_desk_anim_playing.get() == Some(key) {
            return;
        }
        self.last_desk_anim_playing.set(Some(key));
        if should_play {
            reg.desk_anim.play();
        } else {
            reg.desk_anim.pause();
        }
    }

    // -----------------------------------------------------------------------
    // Modal & Overlay Actions
    // -----------------------------------------------------------------------

    pub fn open_settings(&mut self) {
        if self.is_offline_route() || self.has_blocking_overlay() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.phone_more_open = false;
        self.desktop_more_open = false;
        let tabs = self.visible_settings_tabs();
        if !tabs.contains(&self.settings.active_tab) {
            self.settings.active_tab = SettingsTab::Appearance;
        }
        self.settings.loading_overview = true;
        self.overlay = ActiveOverlay::Settings;
        self.pending_commands
            .push(AppCommand::FetchSettingsOverview);
    }

    /// Returns `true` when running behind GoodMorning's hosted multi-account gateway.
    pub fn is_hosted(&self) -> bool {
        self.bootstrap.as_ref().is_some_and(|b| b.gateway.hosted)
    }

    /// Returns the linked Android phone identifier (16-hex) if available from the host
    /// (`Sync.cached`, `GoodMorningLink/<16-hex>` User-Agent, or `bootstrap.gateway.app_link_id`).
    pub fn effective_device_id(&self) -> Option<&str> {
        self.settings
            .device_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.bootstrap
                    .as_ref()
                    .and_then(|b| b.gateway.app_link_id.as_deref())
                    .filter(|s| !s.trim().is_empty())
            })
    }

    /// Sets the linked phone identifier (16-hex) supplied by Android or the WebView User-Agent.
    pub fn set_device_id(&mut self, device_id: Option<String>) {
        self.settings.device_id = device_id.filter(|s| !s.trim().is_empty());
        self.sync_active_push_and_widget_from_overview();
    }

    /// Sets the current browser's 16-hex Web Push device identifier (SHA-256 prefix of endpoint).
    pub fn set_current_push_device_id(&mut self, device_id: Option<String>) {
        self.settings.current_push_device_id = device_id.filter(|s| !s.trim().is_empty());
        self.sync_active_push_and_widget_from_overview();
    }

    /// Returns the ordered Settings tabs visible for the current host mode:
    /// - Hosted: `Appearance · Notifications · Phones · Account`
    /// - Standalone Android: `Appearance · Notifications · Account`
    /// - Standalone Web/Desktop: `Appearance · Account`
    pub fn visible_settings_tabs(&self) -> Vec<SettingsTab> {
        if self.is_hosted() {
            vec![
                SettingsTab::Appearance,
                SettingsTab::Notifications,
                SettingsTab::Phones,
                SettingsTab::Account,
            ]
        } else if self.settings.is_android_host {
            vec![
                SettingsTab::Appearance,
                SettingsTab::Notifications,
                SettingsTab::Account,
            ]
        } else {
            vec![SettingsTab::Appearance, SettingsTab::Account]
        }
    }

    /// Switches the active tab inside the Settings modal.
    pub fn select_settings_tab(&mut self, tab: SettingsTab) {
        if self.visible_settings_tabs().contains(&tab) {
            self.settings.active_tab = tab;
        }
    }

    /// Returns the linked Android phone entry matching [`Self::effective_device_id`] strictly when
    /// it is present in the account's refreshed `app_links` list.
    pub fn active_linked_phone(&self) -> Option<&AppLinkItem> {
        let id = self.effective_device_id()?;
        self.settings.app_links.iter().find(|l| l.id == id)
    }

    /// Opens Settings → Phones with a pairing code prefilled (from `?link=CODE`), waiting for the
    /// user to explicitly tap "Link phone" to confirm. If hosted bootstrap hasn't arrived yet,
    /// stores the code in `pending_link_code` and opens once hosted bootstrap completes.
    pub fn open_phone_link_code(&mut self, raw_code: &str) {
        let formatted = format_phone_link_code(raw_code);
        if formatted.is_empty() {
            return;
        }
        self.settings.phone_code_edit = TextEdit::new(&formatted);
        if self.is_hosted() && !self.is_offline_route() && !self.has_blocking_overlay() {
            self.settings.pending_link_code = None;
            self.settings.active_tab = SettingsTab::Phones;
            self.settings.phones_feedback = Some((
                tr(
                    self.locale,
                    "Check that this code matches the app, then tap Link phone.",
                ),
                false,
            ));
            self.open_settings();
        } else {
            self.settings.pending_link_code = Some(formatted);
        }
    }

    /// Resolves which notification target (`PushTarget::Device` or `PushTarget::Link`) the current
    /// browser or linked Android phone controls in Settings → Notifications.
    ///
    /// Strictly requires an exact match against either the current browser subscription device id
    /// or the current linked phone id; never falls back to an unrelated device.
    pub fn current_push_target(&self) -> Option<PushTarget> {
        if let Some(dev_id) = self.settings.current_push_device_id.as_deref()
            && self.settings.push_devices.iter().any(|d| d.id == dev_id)
        {
            return Some(PushTarget::Device(dev_id.to_string()));
        }
        if let Some(link) = self.active_linked_phone() {
            return Some(PushTarget::Link(link.id.clone()));
        }
        None
    }

    fn sync_active_push_and_widget_from_overview(&mut self) {
        if let Some(link) = self.active_linked_phone().cloned() {
            self.settings.widget_theme = link.widgets;
            self.settings.confirmed_widget_theme = link.widgets;
        }
        if let Some(target) = self.current_push_target() {
            let chosen = match &target {
                PushTarget::Device(id) => self
                    .settings
                    .push_devices
                    .iter()
                    .find(|d| &d.id == id)
                    .map(|d| d.settings.clone()),
                PushTarget::Link(id) => self
                    .settings
                    .app_links
                    .iter()
                    .find(|l| &l.id == id)
                    .map(|l| l.settings.clone()),
            };
            if let Some(settings) = chosen {
                if !self.settings.is_gm_time_dirty() {
                    self.settings.gm_time_edit = TextEdit::new(&settings.gm_time);
                }
                if !self.settings.is_gn_time_dirty() {
                    self.settings.gn_time_edit = TextEdit::new(&settings.gn_time);
                }
                self.settings.last_synced_gm_time = settings.gm_time.clone();
                self.settings.last_synced_gn_time = settings.gn_time.clone();
                self.settings.confirmed_push_settings = settings.clone();
                self.settings.push_settings = settings;
            }
        }
    }

    /// Returns the active custom secretary profile portrait when `avatar_id == "custom"`.
    pub fn active_custom_avatar_profile(&self) -> Option<&rune::Image> {
        if self.settings.avatar_id == "custom" {
            self.settings.custom_avatar_preview()
        } else {
            None
        }
    }

    /// Returns the active custom secretary day/night desk scene when `avatar_id == "custom"`.
    pub fn active_custom_desk_image(&self, is_night: bool) -> Option<&rune::Image> {
        if self.settings.avatar_id != "custom" {
            return None;
        }
        if is_night {
            self.settings
                .custom_avatar_night
                .as_ref()
                .or(self.settings.custom_avatar_day.as_ref())
                .or(self.settings.custom_avatar_profile.as_ref())
        } else {
            self.settings
                .custom_avatar_day
                .as_ref()
                .or(self.settings.custom_avatar_night.as_ref())
                .or(self.settings.custom_avatar_profile.as_ref())
        }
    }

    /// Installs decoded custom avatar images (`day`, `night`, `profile`) and propagates them to
    /// Chat, Briefings, Schedule, and Shell views whenever `avatar_id == "custom"`.
    pub fn set_custom_avatar_images(
        &mut self,
        day: Option<rune::Image>,
        night: Option<rune::Image>,
        profile: Option<rune::Image>,
        urls: (Option<String>, Option<String>, Option<String>),
    ) {
        self.settings.custom_avatar_day = day;
        self.settings.custom_avatar_night = night;
        self.settings.custom_avatar_profile = profile;
        self.settings.custom_avatar_urls = urls;
        self.sync_custom_avatar_to_views();
    }

    /// Returns whether the active desk secretary avatar is confirmed for `is_night`.
    ///
    /// On native/headless/Android builds this is always `true`. On `wasm32` (non-embedded), waits
    /// until bootstrap (or an offline snapshot) resolves — and, when `avatar_id == "custom"`,
    /// waits until the custom desk image finishes loading — so non-F1 and custom-avatar users
    /// never flash or fetch the default F1 desk art.
    pub fn is_desk_avatar_ready(&self, is_night: bool) -> bool {
        if !cfg!(all(
            target_arch = "wasm32",
            not(feature = "embedded-assets")
        )) {
            return true;
        }
        if !self.is_offline_route() && self.bootstrap.is_none() {
            return false;
        }
        if self.settings.avatar_id == "custom" {
            return self.active_custom_desk_image(is_night).is_some();
        }
        true
    }

    /// Propagates (or clears) custom uploaded avatar images and avatar-readiness across Chat,
    /// Briefings, and Schedule based on whether `avatar_id == "custom"`.
    pub fn sync_custom_avatar_to_views(&mut self) {
        let is_custom = self.settings.avatar_id == "custom";
        let profile = if is_custom {
            self.settings.custom_avatar_preview().cloned()
        } else {
            None
        };
        let day_scene = if is_custom {
            self.settings
                .custom_avatar_day
                .clone()
                .or_else(|| self.settings.custom_avatar_night.clone())
                .or_else(|| self.settings.custom_avatar_profile.clone())
        } else {
            None
        };
        let night_scene = if is_custom {
            self.settings
                .custom_avatar_night
                .clone()
                .or_else(|| self.settings.custom_avatar_day.clone())
                .or_else(|| self.settings.custom_avatar_profile.clone())
        } else {
            None
        };

        let day_ready = self.is_desk_avatar_ready(false);
        let night_ready = self.is_desk_avatar_ready(true);

        self.chat.custom_avatar_is_photo = is_custom;
        self.chat.custom_avatar_image = profile.clone();
        self.chat.custom_desk_day = day_scene.clone();
        self.chat.custom_desk_night = night_scene.clone();

        self.morning.custom_avatar_profile = profile.clone();
        self.morning.custom_desk_image = day_scene.clone();
        self.morning.avatar_ready = day_ready;
        self.evening.custom_avatar_profile = profile.clone();
        self.evening.custom_desk_image = night_scene.clone();
        self.evening.avatar_ready = night_ready;
        self.offline_morning.custom_avatar_profile = profile.clone();
        self.offline_morning.custom_desk_image = day_scene;
        self.offline_morning.avatar_ready = day_ready;
        self.offline_evening.custom_avatar_profile = profile.clone();
        self.offline_evening.custom_desk_image = night_scene;
        self.offline_evening.avatar_ready = night_ready;
        self.schedule.custom_avatar_profile = profile;
    }

    /// Clears all account-scoped state (bootstrap, briefings, schedule, chat, letters, about me,
    /// activity, location, devices, links, custom avatars, pending codes) on sign-out or HTTP 401
    /// and bumps [`Self::session_gen`] so late pre-401 responses cannot leak back in.
    pub fn clear_account_session_state(&mut self) {
        self.session_gen = self.session_gen.wrapping_add(1);
        self.bootstrap = None;
        self.initialize_chat_active = false;
        self.chat_away_since_secs = None;
        let rm_override = self.prefers_reduced_motion.then_some(true);

        let mut morning = BriefingViewState::waiting_room(
            EditionKind::Gm,
            String::new(),
            None,
            None,
            None,
            false,
            self.appearance,
            self.locale,
        );
        morning.set_temperature_unit(self.temp_unit);
        morning.reduced_motion_override = rm_override;
        morning.render_backdrop = false;
        self.morning = morning;

        let mut evening = BriefingViewState::waiting_room(
            EditionKind::Gn,
            String::new(),
            None,
            None,
            None,
            false,
            self.appearance,
            self.locale,
        );
        evening.set_temperature_unit(self.temp_unit);
        evening.reduced_motion_override = rm_override;
        evening.render_backdrop = false;
        self.evening = evening;

        let mut offline_morning = BriefingViewState::waiting_room(
            EditionKind::Gm,
            String::new(),
            None,
            None,
            None,
            false,
            self.appearance,
            self.locale,
        );
        offline_morning.set_temperature_unit(self.temp_unit);
        offline_morning.reduced_motion_override = rm_override;
        offline_morning.render_backdrop = false;
        self.offline_morning = offline_morning;

        let mut offline_evening = BriefingViewState::waiting_room(
            EditionKind::Gn,
            String::new(),
            None,
            None,
            None,
            false,
            self.appearance,
            self.locale,
        );
        offline_evening.set_temperature_unit(self.temp_unit);
        offline_evening.reduced_motion_override = rm_override;
        offline_evening.render_backdrop = false;
        self.offline_evening = offline_evening;

        let mut schedule = ScheduleViewState::new(None, self.locale, self.appearance);
        schedule.render_backdrop = false;
        schedule.clock_theme = if self.clock_is_night {
            EditionKind::Gn
        } else {
            EditionKind::Gm
        };
        self.schedule = schedule;

        let mut chat = ChatViewState::new();
        chat.render_backdrop = false;
        self.chat = chat;

        self.letters = LettersViewState::default();
        self.about_me = AboutMeViewState::default();
        self.activity = ActivityDrawerState::default();
        self.location = LocationModalState::default();

        let is_android_host = self.settings.is_android_host;
        self.settings = SettingsModalState {
            is_android_host,
            ..SettingsModalState::default()
        };
        self.sync_custom_avatar_to_views();
    }

    fn apply_avatar_id_locally(&mut self, avatar_id: &str) {
        self.settings.avatar_id = avatar_id.to_string();
        let portrait = secretary_avatar_from_id(avatar_id);
        let name = self.secretary_name().map(str::to_string);
        self.schedule.set_secretary(name.clone(), portrait);
        self.morning.set_secretary(name.clone(), portrait);
        self.evening.set_secretary(name.clone(), portrait);
        self.offline_morning.set_secretary(name.clone(), portrait);
        self.offline_evening.set_secretary(name, portrait);
        self.chat.list.avatar = avatar_id.to_string();
        if let Some(bs) = self.bootstrap.as_mut() {
            bs.secretary.avatar = avatar_id.to_string();
        }
        self.sync_custom_avatar_to_views();
    }

    /// Selects a secretary avatar (`f1`, `f2`, `m1`, `m2`, `custom`) optimistically and serializes
    /// [`AppCommand::SelectAvatar`] requests so rapid taps send one request at a time and the last
    /// tapped choice always wins.
    pub fn select_avatar(&mut self, avatar_id: &str) {
        if self.settings.avatar_uploading || avatar_id.trim().is_empty() {
            return;
        }
        let id = avatar_id.trim().to_string();
        self.apply_avatar_id_locally(&id);
        self.settings.avatar_feedback = Some((tr(self.locale, "Saving avatar…"), false));
        if self.settings.avatar_pending {
            self.settings.queued_avatar_selection = Some(id);
            return;
        }
        self.settings.avatar_pending = true;
        self.settings.queued_avatar_selection = None;
        self.pending_commands.push(AppCommand::SelectAvatar(id));
    }

    /// Requests the host to open an image picker for uploading a custom secretary avatar slot.
    pub fn pick_avatar_upload(&mut self, variant: AvatarUploadVariant) {
        if self.settings.avatar_pending || self.settings.avatar_uploading {
            return;
        }
        self.settings.avatar_feedback = None;
        self.pending_commands
            .push(AppCommand::PickAvatarUpload { variant });
    }

    /// Marks an avatar upload in progress (called by the host once the user selects an image).
    pub fn mark_avatar_uploading(&mut self) {
        self.settings.avatar_uploading = true;
        self.settings.avatar_feedback = Some((tr(self.locale, "Uploading avatar…"), false));
    }

    /// Applies `GET /api/avatar` overview responses without clobbering an in-flight upload or
    /// pending avatar selection.
    pub fn apply_avatar_overview(&mut self, resp: AvatarSettingsResponse) {
        self.settings.loading_overview = false;
        if !resp.avatars.is_empty() {
            self.settings.avatars = resp.avatars.clone();
            self.chat.list.avatars = resp.avatars.clone();
            if let Some(bs) = self.bootstrap.as_mut() {
                bs.secretary.avatars = resp.avatars;
            }
        }
        if !self.settings.avatar_pending
            && !self.settings.avatar_uploading
            && self.settings.queued_avatar_selection.is_none()
            && !resp.avatar.trim().is_empty()
        {
            self.settings.confirmed_avatar_id = resp.avatar.clone();
            self.apply_avatar_id_locally(&resp.avatar);
        }
    }

    /// Applies a completed `POST /api/avatar/upload/{variant}` response.
    pub fn apply_avatar_upload_complete(&mut self, resp: AvatarSettingsResponse) {
        self.settings.loading_overview = false;
        self.settings.avatar_pending = false;
        self.settings.queued_avatar_selection = None;
        self.settings.avatar_uploading = false;
        if !resp.avatars.is_empty() {
            self.settings.avatars = resp.avatars.clone();
            self.chat.list.avatars = resp.avatars.clone();
            if let Some(bs) = self.bootstrap.as_mut() {
                bs.secretary.avatars = resp.avatars;
            }
        }
        if !resp.avatar.trim().is_empty() {
            self.settings.confirmed_avatar_id = resp.avatar.clone();
            self.apply_avatar_id_locally(&resp.avatar);
        }
        self.settings.avatar_feedback = Some((
            tr_or(self.locale, "Avatar uploaded.", "形象已上传。"),
            false,
        ));
    }

    /// Applies a confirmed `POST /api/avatar` response, dispatching any queued follow-up selection.
    pub fn apply_avatar_saved(&mut self, avatar_id: String) {
        self.settings.confirmed_avatar_id = avatar_id.clone();
        if let Some(queued) = self.settings.queued_avatar_selection.take()
            && queued != avatar_id
        {
            self.apply_avatar_id_locally(&queued);
            self.settings.avatar_pending = true;
            self.settings.avatar_feedback = Some((tr(self.locale, "Saving avatar…"), false));
            self.pending_commands.push(AppCommand::SelectAvatar(queued));
            return;
        }
        self.apply_avatar_id_locally(&avatar_id);
        self.settings.avatar_pending = false;
        self.settings.avatar_feedback =
            Some((tr_or(self.locale, "Avatar saved.", "形象已保存。"), false));
    }

    /// Rolls back an unconfirmed avatar selection or reports an upload error.
    pub fn apply_avatar_failed(&mut self, error: impl Into<String>) {
        let prev = self.settings.confirmed_avatar_id.clone();
        self.settings.queued_avatar_selection = None;
        self.settings.avatar_pending = false;
        self.settings.avatar_uploading = false;
        self.apply_avatar_id_locally(&prev);
        self.settings.avatar_feedback = Some((error.into(), true));
    }

    /// Applies `GET /api/push` (devices, linked phones, VAPID public key, active settings).
    pub fn apply_push_overview(&mut self, resp: PushOverviewResponse) {
        self.settings.loading_overview = false;
        if !resp.public_key.trim().is_empty()
            && let Some(bs) = self.bootstrap.as_mut()
        {
            bs.gateway.push.public_key = Some(resp.public_key);
        }
        self.settings.push_devices = resp.devices;
        self.settings.app_links = resp.links;
        self.sync_active_push_and_widget_from_overview();
    }

    /// Applies `GET /api/app/links`.
    pub fn apply_app_links(&mut self, links: Vec<AppLinkItem>) {
        self.settings.loading_overview = false;
        self.settings.app_links = links;
        self.sync_active_push_and_widget_from_overview();
    }

    fn emit_push_settings_save(&mut self, next: PushNotificationSettings, update_time_edits: bool) {
        let Some(target) = self.current_push_target() else {
            return;
        };
        if let Err(err) = next.validate() {
            self.settings.push_settings_feedback = Some((err, true));
            return;
        }
        self.settings.push_settings = next.clone();
        if update_time_edits {
            self.settings.gm_time_edit = TextEdit::new(&next.gm_time);
            self.settings.gn_time_edit = TextEdit::new(&next.gn_time);
            self.settings.last_synced_gm_time = next.gm_time.clone();
            self.settings.last_synced_gn_time = next.gn_time.clone();
        }
        self.settings.push_settings_pending = true;
        self.settings.push_settings_feedback =
            Some((tr_or(self.locale, "Saving…", "正在保存…"), false));
        self.pending_commands.push(AppCommand::SavePushSettings {
            target,
            settings: next,
        });
    }

    /// Toggles one notification kind (`briefing`, `waiting`, `chat`, `events`, `gm`, `gn`) and
    /// immediately saves to `POST /api/push/settings` without clobbering unsaved time inputs.
    pub fn toggle_push_kind(&mut self, kind: &str) {
        if self.settings.push_settings_pending {
            return;
        }
        let mut next = self.settings.push_settings.clone();
        match kind {
            "briefing" => next.briefing = !next.briefing,
            "waiting" => next.waiting = !next.waiting,
            "chat" => next.chat = !next.chat,
            "events" => next.events = !next.events,
            "gm" => next.gm = !next.gm,
            "gn" => next.gn = !next.gn,
            _ => return,
        }
        self.emit_push_settings_save(next, false);
    }

    /// Updates the event reminder lead time (`5`, `10`, `15`, `30`, `60`) and saves immediately
    /// without clobbering unsaved time inputs.
    pub fn set_push_lead(&mut self, lead: u32) {
        if self.settings.push_settings_pending {
            return;
        }
        let mut next = self.settings.push_settings.clone();
        next.lead = lead;
        self.emit_push_settings_save(next, false);
    }

    /// Validates `gm_time_edit` and `gn_time_edit` (`HH:MM`) and saves notification preferences.
    pub fn save_push_reminder_times(&mut self) {
        if self.settings.push_settings_pending || self.current_push_target().is_none() {
            return;
        }
        let gm_time = self.settings.gm_time_edit.text.trim().to_string();
        let gn_time = self.settings.gn_time_edit.text.trim().to_string();
        if !is_valid_reminder_time(&gm_time) || !is_valid_reminder_time(&gn_time) {
            self.settings.push_settings_feedback = Some((
                tr_or(
                    self.locale,
                    "Use 24-hour HH:MM format (e.g. 07:00).",
                    "请使用 24 小时制 HH:MM 格式（例如 07:00）。",
                ),
                true,
            ));
            return;
        }
        let mut next = self.settings.push_settings.clone();
        next.gm_time = gm_time;
        next.gn_time = gn_time;
        self.emit_push_settings_save(next, true);
    }

    /// Applies a confirmed `POST /api/push/settings` response while preserving any unsaved draft
    /// edits in `gm_time_edit` / `gn_time_edit`.
    pub fn apply_push_settings_saved(
        &mut self,
        target: &PushTarget,
        settings: PushNotificationSettings,
    ) {
        match target {
            PushTarget::Device(id) => {
                if let Some(dev) = self.settings.push_devices.iter_mut().find(|d| &d.id == id) {
                    dev.settings = settings.clone();
                }
            }
            PushTarget::Link(id) => {
                if let Some(link) = self.settings.app_links.iter_mut().find(|l| &l.id == id) {
                    link.settings = settings.clone();
                }
            }
        }
        if self.current_push_target().as_ref() == Some(target) {
            if !self.settings.is_gm_time_dirty() {
                self.settings.gm_time_edit = TextEdit::new(&settings.gm_time);
            }
            if !self.settings.is_gn_time_dirty() {
                self.settings.gn_time_edit = TextEdit::new(&settings.gn_time);
            }
            self.settings.last_synced_gm_time = settings.gm_time.clone();
            self.settings.last_synced_gn_time = settings.gn_time.clone();
            self.settings.confirmed_push_settings = settings.clone();
            self.settings.push_settings = settings;
        }
        self.settings.push_settings_pending = false;
        self.settings.push_settings_feedback =
            Some((tr(self.locale, "Notification settings saved."), false));
    }

    /// Rolls back unconfirmed push settings after an API failure while preserving unsaved time
    /// edits if the user was editing reminder times.
    pub fn apply_push_settings_failed(&mut self, error: impl Into<String>) {
        let prev = self.settings.confirmed_push_settings.clone();
        if !self.settings.is_gm_time_dirty() {
            self.settings.gm_time_edit = TextEdit::new(&prev.gm_time);
        }
        if !self.settings.is_gn_time_dirty() {
            self.settings.gn_time_edit = TextEdit::new(&prev.gn_time);
        }
        self.settings.last_synced_gm_time = prev.gm_time.clone();
        self.settings.last_synced_gn_time = prev.gn_time.clone();
        self.settings.push_settings = prev;
        self.settings.push_settings_pending = false;
        self.settings.push_settings_feedback = Some((error.into(), true));
    }

    /// Removes notifications for a browser device or linked phone listed in Settings → Notifications.
    pub fn remove_push_device(&mut self, target: PushTarget) {
        if self.settings.removing_push_id.is_some() {
            return;
        }
        let is_current = self.current_push_target().as_ref() == Some(&target);
        self.settings.removing_push_id = Some(target.id().to_string());
        self.settings.push_devices_feedback = None;
        self.pending_commands
            .push(AppCommand::RemovePushDevice { target, is_current });
    }

    /// Confirms removal of a notification device after refreshing `/api/push`.
    pub fn apply_push_device_removed(&mut self, label: Option<&str>) {
        self.settings.removing_push_id = None;
        let msg = match label.filter(|s| !s.trim().is_empty()) {
            Some(name) => crate::tr_args(
                self.locale,
                "Notifications turned off for {name}.",
                &[("name", name)],
            ),
            None => tr_or(self.locale, "Notifications turned off.", "已关闭通知。"),
        };
        self.settings.push_devices_feedback = Some((msg, false));
    }

    /// Reports a failed notification device removal.
    pub fn apply_push_device_remove_failed(&mut self, error: impl Into<String>) {
        self.settings.removing_push_id = None;
        self.settings.push_devices_feedback = Some((error.into(), true));
    }

    /// Submits the phone pairing code (`ABCD-2345`) via [`AppCommand::LinkPhone`].
    pub fn submit_link_phone(&mut self) {
        if self.settings.link_phone_pending {
            return;
        }
        let formatted = format_phone_link_code(&self.settings.phone_code_edit.text);
        if formatted.is_empty() {
            self.settings.phones_feedback = Some((
                tr_or(
                    self.locale,
                    "Enter the code shown in the app.",
                    "请输入应用里显示的代码。",
                ),
                true,
            ));
            return;
        }
        self.settings.phone_code_edit = TextEdit::new(&formatted);
        self.settings.link_phone_pending = true;
        self.settings.phones_feedback =
            Some((tr_or(self.locale, "Linking phone…", "正在关联手机…"), false));
        self.pending_commands
            .push(AppCommand::LinkPhone { code: formatted });
    }

    /// Applies a confirmed `POST /api/app/link` response.
    pub fn apply_phone_linked(&mut self, resp: LinkPhoneResponse) {
        self.settings.link_phone_pending = false;
        self.settings.phone_code_edit = TextEdit::new("");
        self.settings.app_links = resp.links;
        self.sync_active_push_and_widget_from_overview();
        let msg = crate::tr_args(
            self.locale,
            "{name} is linked. Its widgets update within a minute.",
            &[("name", &resp.label)],
        );
        self.settings.phones_feedback = Some((msg, false));
    }

    /// Applies a failed `POST /api/app/link` response.
    pub fn apply_phone_link_failed(&mut self, error: impl Into<String>) {
        self.settings.link_phone_pending = false;
        self.settings.phones_feedback = Some((error.into(), true));
    }

    /// Unlinks a linked Android phone via [`AppCommand::UnlinkPhone`].
    pub fn unlink_phone(&mut self, id: &str) {
        if self.settings.unlinking_phone_id.is_some() || id.trim().is_empty() {
            return;
        }
        let id = id.trim().to_string();
        self.settings.unlinking_phone_id = Some(id.clone());
        self.settings.phones_feedback = None;
        self.pending_commands.push(AppCommand::UnlinkPhone { id });
    }

    /// Applies a confirmed `POST /api/app/unlink` response.
    pub fn apply_phone_unlinked(&mut self, links: Vec<AppLinkItem>) {
        self.settings.unlinking_phone_id = None;
        self.settings.app_links = links;
        self.sync_active_push_and_widget_from_overview();
        self.settings.phones_feedback = Some((
            tr_or(
                self.locale,
                "Phone unlinked. Its widgets stop updating.",
                "已取消手机关联，其小组件将停止更新。",
            ),
            false,
        ));
    }

    /// Applies a failed `POST /api/app/unlink` response.
    pub fn apply_phone_unlink_failed(&mut self, error: impl Into<String>) {
        self.settings.unlinking_phone_id = None;
        self.settings.phones_feedback = Some((error.into(), true));
    }

    /// Selects the Android home-screen widget theme (`clock` / `phone` / `day` / `night`) for the
    /// current linked phone (only when present in `app_links`) and emits [`AppCommand::SaveWidgetTheme`].
    pub fn select_widget_theme(&mut self, theme: WidgetTheme) {
        if self.settings.widget_theme_pending {
            return;
        }
        let Some(link_id) = self.active_linked_phone().map(|l| l.id.clone()) else {
            return;
        };
        self.settings.widget_theme = theme;
        self.settings.widget_theme_pending = true;
        self.settings.widget_theme_feedback =
            Some((tr_or(self.locale, "Saving…", "正在保存…"), false));
        self.pending_commands
            .push(AppCommand::SaveWidgetTheme { link_id, theme });
    }

    /// Confirms a persisted `POST /api/app/widgets` response.
    pub fn apply_widget_theme_saved(&mut self, theme: WidgetTheme) {
        self.settings.widget_theme = theme;
        self.settings.confirmed_widget_theme = theme;
        self.settings.widget_theme_pending = false;
        if let Some(link_id) = self.effective_device_id().map(str::to_string)
            && let Some(link) = self.settings.app_links.iter_mut().find(|l| l.id == link_id)
        {
            link.widgets = theme;
        }
        self.settings.widget_theme_feedback = Some((
            tr(
                self.locale,
                "Widget theme saved. Widgets change when you leave the app.",
            ),
            false,
        ));
    }

    /// Rolls back an unconfirmed widget theme selection after an API error.
    pub fn apply_widget_theme_failed(&mut self, error: impl Into<String>) {
        self.settings.widget_theme = self.settings.confirmed_widget_theme;
        self.settings.widget_theme_pending = false;
        self.settings.widget_theme_feedback = Some((error.into(), true));
    }

    pub fn open_phone_more(&mut self) {
        if self.is_offline_route() || self.has_blocking_overlay() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.overlay = ActiveOverlay::None;
        self.desktop_more_open = false;
        self.phone_more_open = true;
    }

    pub fn open_desktop_more(&mut self) {
        if self.is_offline_route() || self.has_blocking_overlay() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.overlay = ActiveOverlay::None;
        self.phone_more_open = false;
        self.desktop_more_open = true;
    }

    pub fn open_location(&mut self) {
        self.open_location_inner(None);
    }

    pub fn open_location_from(&mut self, return_focus: impl Into<String>) {
        self.open_location_inner(Some(return_focus.into()));
    }

    fn open_location_inner(&mut self, return_focus: Option<String>) {
        if self.is_offline_route() || self.has_blocking_overlay() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.phone_more_open = false;
        self.desktop_more_open = false;
        self.location.notice = None;
        self.location.return_focus = return_focus;
        self.overlay = ActiveOverlay::Location;
    }

    fn mark_current_release_seen_if_unseen(&mut self) {
        if let Some(latest) = self.patch_notes.latest_version().map(str::to_string) {
            if self.patch_notes.selected_version.is_none() {
                self.patch_notes.selected_version = Some(latest.clone());
            }
            if self.patch_notes.release_status.has_unseen
                && self.patch_notes.release_status.seen_enabled
            {
                self.patch_notes.release_status.has_unseen = false;
                self.patch_notes.release_status.seen = Some(latest.clone());
                self.pending_commands
                    .push(AppCommand::MarkReleaseSeen { version: latest });
            }
        }
    }

    pub fn open_patch_notes(&mut self) {
        if self.has_blocking_overlay() {
            return;
        }
        self.chat.quick_chat_open = false;
        self.phone_more_open = false;
        self.desktop_more_open = false;
        if self.patch_notes.document.notes.is_empty() {
            if !self.patch_notes.loading {
                self.patch_notes.loading = true;
                self.patch_notes.error = None;
                self.pending_commands.push(AppCommand::FetchReleaseInfo);
            }
            // Defer `MarkReleaseSeen` until `apply_release_info` succeeds so a failed fetch
            // never clears the unread badge before the user can read the notes.
        } else {
            if let Some(latest) = self.patch_notes.latest_version().map(str::to_string) {
                self.patch_notes.selected_version = Some(latest);
            }
            self.mark_current_release_seen_if_unseen();
        }
        self.overlay = ActiveOverlay::PatchNotes;
    }

    /// Retries fetching `/api/release` when the Patch Notes drawer had no cached notes.
    pub fn reload_patch_notes(&mut self) {
        if self.patch_notes.loading {
            return;
        }
        self.patch_notes.loading = true;
        self.patch_notes.error = None;
        self.pending_commands.push(AppCommand::FetchReleaseInfo);
    }

    pub fn close_overlay(&mut self) {
        if self.overlay != ActiveOverlay::None || self.phone_more_open || self.desktop_more_open {
            self.note_overlay_closed();
        }
        self.overlay = ActiveOverlay::None;
        self.phone_more_open = false;
        self.desktop_more_open = false;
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

    /// Saves the currently selected fresh location candidate (or free-text query if the query was
    /// edited after the previous search results).
    pub fn save_selected_location(&mut self) {
        if self.location.saving {
            return;
        }
        let _ = self.location.sync_query_from_edit();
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
    /// `stock_report`, `weekly_letter`), sending strictly `"true"` or `"false"` to match
    /// `src/goodmorning/web/about_me.py`.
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
                    "true".to_string()
                } else {
                    "false".to_string()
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
        self.activity.collapsed = None;
        self.pending_commands.push(AppCommand::SignOut);
    }

    /// Toggles push notification subscription state with pending/rollback support and emits
    /// [`AppCommand::TogglePushNotifications`].
    pub fn toggle_push_notifications(&mut self) {
        if self.settings.push_pending {
            return;
        }
        let next = !self.settings.push_enabled;
        self.settings.push_enabled = next;
        self.settings.push_pending = true;
        self.settings.push_feedback = Some((tr_or(self.locale, "Saving…", "正在保存…"), false));
        self.pending_commands
            .push(AppCommand::TogglePushNotifications(next));
    }

    /// Confirms push notification subscription state after host subscription succeeds.
    pub fn apply_push_saved(&mut self, enabled: bool) {
        self.settings.push_enabled = enabled;
        self.settings.confirmed_push_enabled = enabled;
        self.settings.push_pending = false;
        self.settings.push_feedback = Some((
            if enabled {
                tr_or(
                    self.locale,
                    "Push notifications enabled.",
                    "已开启推送提醒。",
                )
            } else {
                tr_or(
                    self.locale,
                    "Push notifications disabled.",
                    "已关闭推送提醒。",
                )
            },
            false,
        ));
    }

    /// Rolls back push notification toggle on failure and reports error feedback.
    pub fn apply_push_failed(&mut self, error: impl Into<String>) {
        self.settings.push_enabled = self.settings.confirmed_push_enabled;
        self.settings.push_pending = false;
        self.settings.push_feedback = Some((error.into(), true));
    }

    // -----------------------------------------------------------------------
    // Response Application Methods (Host -> State)
    // -----------------------------------------------------------------------

    /// Returns the current monotonic session generation counter (bumped on 401 / sign-out).
    pub fn session_gen(&self) -> u64 {
        self.session_gen
    }

    /// Returns `true` when `expected_gen` still matches the active session generation.
    pub fn is_session_current(&self, expected_gen: u64) -> bool {
        self.session_gen == expected_gen
    }

    /// Returns `true` when an unauthenticated HTTP 401 lock is active.
    pub fn is_unauthorized(&self) -> bool {
        self.auth_required == Some(AuthPromptKind::Unauthorized)
    }

    /// Applies `GET /api/ui/bootstrap` only if `expected_gen` still matches [`Self::session_gen`],
    /// so a late pre-401 bootstrap response can never clear `auth_required` or repopulate data.
    pub fn apply_bootstrap_for_session(
        &mut self,
        expected_gen: u64,
        resp: BootstrapResponse,
    ) -> bool {
        if self.session_gen != expected_gen {
            return false;
        }
        self.apply_bootstrap(resp);
        true
    }

    /// Applies `GET /api/ui/bootstrap` to synchronize appearance, locale, secretary identity,
    /// location, release badge, push capability, clock day/night state, and setup lifecycle.
    pub fn apply_bootstrap(&mut self, resp: BootstrapResponse) {
        let appearance = resp.appearance.current();
        self.set_appearance(appearance, false);
        self.set_locale(resp.language, false);
        self.set_clock_is_night(resp.secretary.theme.is_night());

        let avatar = secretary_avatar_from_id(&resp.secretary.avatar);
        self.schedule
            .set_secretary(resp.secretary.name.clone(), avatar);
        self.morning
            .set_secretary(resp.secretary.name.clone(), avatar);
        self.evening
            .set_secretary(resp.secretary.name.clone(), avatar);
        self.offline_morning
            .set_secretary(resp.secretary.name.clone(), avatar);
        self.offline_evening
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
        // Do NOT assume `push_enabled = true` merely because the server has VAPID configured;
        // actual per-device push status comes from browser PushManager / Android NotificationManager.
        self.settings.push_pending = false;
        if !resp.secretary.avatar.trim().is_empty()
            && !self.settings.avatar_pending
            && !self.settings.avatar_uploading
        {
            self.settings.avatar_id = resp.secretary.avatar.clone();
            self.settings.confirmed_avatar_id = resp.secretary.avatar.clone();
        }
        if !resp.secretary.avatars.is_empty() {
            self.settings.avatars = resp.secretary.avatars.clone();
        }
        if self.settings.device_id.is_none()
            && let Some(link_id) = resp
                .gateway
                .app_link_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        {
            self.settings.device_id = Some(link_id.to_string());
        }
        self.sync_custom_avatar_to_views();

        // First-time setup lifecycle:
        // - Uninitialized accounts show `AppRoute::Initialize` unless the user is already inside
        //   the active setup chat (`initialize_chat_active`) or viewing an offline snapshot.
        // - Once `initialized` becomes `true`, exit `AppRoute::Initialize` automatically.
        if !resp.initialized {
            if !self.is_offline_route() && !self.initialize_chat_active {
                let changed = self.route != AppRoute::Initialize;
                self.route = AppRoute::Initialize;
                if changed {
                    self.sync_nav_pill_rect(true);
                }
            }
        } else {
            self.initialize_chat_active = false;
            if self.route == AppRoute::Initialize {
                self.route = AppRoute::Morning;
                self.sync_nav_pill_rect(true);
            }
        }

        self.maintenance = None;
        self.auth_required = None;
        let hosted = resp.gateway.hosted;
        self.bootstrap = Some(resp);
        self.sync_custom_avatar_to_views();
        if hosted && let Some(code) = self.settings.pending_link_code.take() {
            self.open_phone_link_code(&code);
        }
    }

    /// Applies a fetched `EditionResponse` to either `morning` or `evening` based on `resp.kind`.
    pub fn apply_edition(&mut self, resp: EditionResponse) {
        if self.is_unauthorized() {
            return;
        }
        let target = match resp.kind {
            EditionKind::Gm => &mut self.morning,
            EditionKind::Gn => &mut self.evening,
        };
        target.appearance = self.appearance;
        target.locale = self.locale;
        target.set_temperature_unit(self.temp_unit);
        target.render_backdrop = false;
        target.set_source(BriefingSource::Edition(Box::new(resp)));
    }

    /// Applies a live progressive `PreviewResponse` to `morning` or `evening`.
    pub fn apply_preview(&mut self, resp: PreviewResponse) {
        if self.is_unauthorized() {
            return;
        }
        let target = match resp.kind {
            EditionKind::Gm => &mut self.morning,
            EditionKind::Gn => &mut self.evening,
        };
        target.appearance = self.appearance;
        target.locale = self.locale;
        target.set_temperature_unit(self.temp_unit);
        target.render_backdrop = false;
        target.set_source(BriefingSource::LivePreview(Box::new(resp)));
    }

    /// Applies a read-only `OfflineSnapshotResponse` into its per-edition slot (`offline_morning`
    /// or `offline_evening`). Drops late responses if a different offline edition was requested.
    pub fn apply_offline(&mut self, resp: OfflineSnapshotResponse) {
        if self.is_unauthorized() {
            return;
        }
        if let Some(expected) = self.requested_offline_edition
            && resp.kind != expected
        {
            return;
        }
        let kind = resp.kind;
        let mut next = BriefingViewState::from_offline(resp, self.locale);
        next.appearance = self.appearance;
        next.set_temperature_unit(self.temp_unit);
        next.reduced_motion_override = self.prefers_reduced_motion.then_some(true);
        next.render_backdrop = false;
        let avatar = self.secretary_avatar();
        let sec_name = self
            .bootstrap
            .as_ref()
            .and_then(|b| b.secretary.name.clone())
            .or_else(|| self.chat.list.secretary_name.clone());
        next.set_secretary(sec_name, avatar);
        *self.offline_for_mut(kind) = next;
        self.set_route_internal(AppRoute::Offline(kind));
        self.sync_custom_avatar_to_views();
    }

    /// Applies a fetched `ScheduleResponse` and synchronizes `clock_is_night`.
    pub fn apply_schedule(&mut self, resp: ScheduleResponse) {
        if self.is_unauthorized() {
            return;
        }
        let theme_is_night = resp.theme.is_night();
        self.schedule.set_schedule(resp);
        self.set_clock_is_night(theme_is_night);
    }

    /// Applies a confirmed schedule tick response.
    pub fn apply_schedule_tick_confirmed(&mut self, resp: &ScheduleTickResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.schedule.apply_tick_confirmed(resp);
    }

    /// Applies a confirmed schedule tick response correlated to `retry_key`.
    pub fn apply_schedule_tick_confirmed_for_key(
        &mut self,
        retry_key: &str,
        resp: &ScheduleTickResponse,
    ) {
        if self.is_unauthorized() {
            return;
        }
        self.schedule.apply_tick_confirmed_for_key(retry_key, resp);
    }

    /// Applies a schedule tick HTTP 409 conflict rollback.
    pub fn apply_schedule_tick_conflict(&mut self, date: &str, id: &str) {
        if self.is_unauthorized() {
            return;
        }
        self.schedule.apply_tick_conflict(date, id);
    }

    /// Applies a schedule tick HTTP 409 conflict rollback correlated to `retry_key`.
    pub fn apply_schedule_tick_conflict_for_key(&mut self, retry_key: &str, date: &str, id: &str) {
        if self.is_unauthorized() {
            return;
        }
        self.schedule
            .apply_tick_conflict_for_key(retry_key, date, id);
    }

    /// Applies a schedule tick failure rollback.
    pub fn apply_schedule_tick_failed(&mut self, date: &str, id: &str, message: Option<String>) {
        if self.is_unauthorized() {
            return;
        }
        self.schedule.apply_tick_failed(date, id, message);
    }

    /// Applies a schedule tick failure rollback correlated to `retry_key`.
    pub fn apply_schedule_tick_failed_for_key(
        &mut self,
        retry_key: &str,
        date: &str,
        id: &str,
        message: Option<String>,
    ) {
        if self.is_unauthorized() {
            return;
        }
        self.schedule
            .apply_tick_failed_for_key(retry_key, date, id, message);
    }

    /// Applies `GET /api/chats`.
    pub fn apply_chat_list(&mut self, resp: ChatListResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.chat.apply_list(resp);
    }

    /// Applies `GET /api/chats/<id>`.
    pub fn apply_chat_detail(&mut self, resp: ChatDetailResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.chat.apply_detail(resp);
    }

    /// Applies `GET /api/letters` or `GET /api/letters/<week>`.
    pub fn apply_letters(&mut self, resp: LettersResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.letters.apply_response(resp);
    }

    /// Applies `GET /api/about-me`.
    pub fn apply_about_me(&mut self, resp: AboutMeResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.about_me.apply_response(resp);
    }

    /// Applies a confirmed `POST /api/about-me` response.
    pub fn apply_about_me_saved(&mut self, resp: AboutMePatchResponse) {
        if self.is_unauthorized() {
            return;
        }
        if resp.field == "secretary_name" {
            let trimmed = resp.value.trim();
            let opt = (!trimmed.is_empty()).then(|| trimmed.to_string());
            if let Some(bs) = self.bootstrap.as_mut() {
                bs.secretary.name = opt.clone();
            }
            self.chat.list.secretary_name = opt.clone();
            let avatar = self.secretary_avatar();
            self.schedule.set_secretary(opt.clone(), avatar);
            self.morning.set_secretary(opt.clone(), avatar);
            self.evening.set_secretary(opt.clone(), avatar);
            self.offline_morning.set_secretary(opt.clone(), avatar);
            self.offline_evening.set_secretary(opt, avatar);
        }
        self.about_me.apply_saved(&resp, self.locale);
    }

    /// Applies a failed `POST /api/about-me` response, preserving any unsaved edits in place.
    pub fn apply_about_me_failed(&mut self, field: &str, error: impl Into<String>) {
        if self.is_unauthorized() {
            return;
        }
        self.about_me.apply_failed(field, error);
    }

    /// Applies `GET /api/activity`.
    pub fn apply_activity(&mut self, resp: ActivityResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.activity.apply_activity(resp);
    }

    /// Applies a failed `/api/activity` fetch, clearing `loading` and surfacing the activity error.
    pub fn apply_activity_error(&mut self, error: impl Into<String>) {
        if self.is_unauthorized() {
            return;
        }
        self.activity.apply_activity_error(error);
    }

    /// Applies `GET /api/location/search` (dropped automatically if stale).
    pub fn apply_location_search(&mut self, resp: LocationSearchResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.location.apply_search_results(resp);
    }

    /// Applies `GET /api/location/search` tagged with the query that produced it (dropped if stale).
    pub fn apply_location_search_for(&mut self, query: &str, resp: LocationSearchResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.location.apply_search_results_for(query, resp);
    }

    /// Applies a location search error (dropped automatically if stale).
    pub fn apply_location_search_error(&mut self, error: impl Into<String>) {
        if self.is_unauthorized() {
            return;
        }
        self.location.apply_search_error(error);
    }

    /// Applies a confirmed `POST /api/location` response across bootstrap, location modal,
    /// About Me, and active Day/Night clock theme.
    pub fn apply_location_saved(&mut self, resp: LocationSaveResponse) {
        if self.is_unauthorized() {
            return;
        }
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
        self.location.results_for_query = None;
        self.location.in_flight_search = None;
        self.location.query = TextEdit::new("");
        self.location.last_observed_query.clear();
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
        self.set_clock_is_night(resp.theme.is_night());
    }

    /// Applies a failed `POST /api/location` response.
    pub fn apply_location_save_error(&mut self, error: impl Into<String>) {
        if self.is_unauthorized() {
            return;
        }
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
        } else if self.patch_notes.selected_version.is_none() {
            self.patch_notes.selected_version = self
                .patch_notes
                .document
                .notes
                .first()
                .map(|n| n.version.clone());
        }
        self.patch_notes.loading = false;
        self.patch_notes.error = None;
        if self.overlay == ActiveOverlay::PatchNotes && !self.patch_notes.document.notes.is_empty()
        {
            self.mark_current_release_seen_if_unseen();
        }
    }

    /// Applies a failed `GET /api/release` request.
    pub fn apply_release_info_failed(&mut self, error: impl Into<String>) {
        self.patch_notes.loading = false;
        self.patch_notes.error = Some(error.into());
    }

    /// Applies `GET /api/release/seen` or `POST /api/release/seen`.
    pub fn apply_release_seen(&mut self, resp: ReleaseSeenResponse) {
        if self.is_unauthorized() {
            return;
        }
        self.patch_notes.release_status.seen = resp.version.clone();
        self.patch_notes.release_status.seen_enabled = resp.enabled;
        if let (Some(seen), Some(latest)) =
            (resp.version.as_deref(), self.patch_notes.latest_version())
        {
            self.patch_notes.release_status.has_unseen = seen != latest;
        }
    }

    /// Applies a global [`ApiError`] to surface HTTP 401/403 authentication prompts or HTTP 503
    /// maintenance overlays cleanly, closing any lower overlays so clicks/Tab/Enter cannot leak.
    pub fn apply_api_error(&mut self, err: &ApiError) {
        match err {
            ApiError::Unauthorized => {
                self.overlay = ActiveOverlay::None;
                self.phone_more_open = false;
                self.desktop_more_open = false;
                self.chat.quick_chat_open = false;
                self.clear_account_session_state();
                self.auth_required = Some(AuthPromptKind::Unauthorized);
            }
            ApiError::PasswordChangeRequired => {
                self.overlay = ActiveOverlay::None;
                self.phone_more_open = false;
                self.desktop_more_open = false;
                self.chat.quick_chat_open = false;
                self.auth_required = Some(AuthPromptKind::PasswordChangeRequired);
            }
            ApiError::Maintenance {
                retry_after,
                message,
            } => {
                self.overlay = ActiveOverlay::None;
                self.phone_more_open = false;
                self.desktop_more_open = false;
                self.chat.quick_chat_open = false;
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

const fn active_nav_index(route: AppRoute) -> Option<usize> {
    Some(route_order(route) as usize)
}

#[inline]
fn rect_approx_eq(a: [f32; 4], b: [f32; 4]) -> bool {
    const EPS: f32 = 0.05;
    (a[0] - b[0]).abs() <= EPS
        && (a[1] - b[1]).abs() <= EPS
        && (a[2] - b[2]).abs() <= EPS
        && (a[3] - b[3]).abs() <= EPS
}

fn update_scroll_clearance(
    pane_h_cell: &Cell<f32>,
    content_h_cell: &Cell<f32>,
    needs_cell: &Cell<bool>,
    new_pane_h: Option<f32>,
    new_content_h: Option<f32>,
    show_quick_chat_pill: bool,
) -> bool {
    if let Some(h) = new_pane_h {
        pane_h_cell.set(h);
    }
    if let Some(h) = new_content_h {
        content_h_cell.set(h);
    }
    let pane_h = pane_h_cell.get();
    let content_h = content_h_cell.get();
    if pane_h <= 0.0 || content_h <= 0.0 {
        return false;
    }
    let base = 24.0;
    let fits = content_h + base <= pane_h;
    let pill_covers_content = show_quick_chat_pill && content_h + 84.0 > pane_h;
    let needs = !(fits && !pill_covers_content);
    let prev = needs_cell.replace(needs);
    prev != needs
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
    fn location_debounce_and_stale_response_guard() {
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

        // User edits query before "Ed" response arrives -> stale response MUST be ignored!
        app.location.query = TextEdit::new("Tokyo");
        app.apply_location_search(LocationSearchResponse {
            results: vec![LocationSearchResult {
                city: "Edinburgh, GB".into(),
                label: "Edinburgh".into(),
                name: "Edinburgh".into(),
                admin1: "Scotland".into(),
                country: "UK".into(),
                country_code: "GB".into(),
                region: "global".into(),
                timezone: "Europe/London".into(),
                offset: "UTC+01:00".into(),
                latitude: 55.9,
                longitude: -3.1,
                population: 500_000,
            }],
        });
        assert!(
            app.location.results.is_empty(),
            "stale Edinburgh search response must be dropped after typing Tokyo"
        );
    }

    #[test]
    fn api_error_maps_401_403_and_503_overlays_and_closes_lower_modals() {
        let mut app = GoodMorningAppState::default();
        app.open_settings();
        assert_eq!(app.overlay, ActiveOverlay::Settings);

        app.apply_api_error(&ApiError::Unauthorized);
        assert_eq!(app.auth_required, Some(AuthPromptKind::Unauthorized));
        assert_eq!(app.overlay, ActiveOverlay::None);
        assert!(app.bootstrap.is_none());
        assert!(app.chat.active_chat_id.is_none());
        assert!(app.letters.data.is_none());
        assert!(app.about_me.data.is_none());
        assert!(app.activity.items.is_empty());
        assert!(app.location.results.is_empty());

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

    #[test]
    fn morning_and_evening_settle_completely_idle_with_motion_enabled() {
        use rune::{Env, Runtime};

        let bootstrap: BootstrapResponse = serde_json::from_str(include_str!(
            "../../gm_core/tests/fixtures/bootstrap_gm.json"
        ))
        .expect("bootstrap_gm.json");
        let morning: EditionResponse = serde_json::from_str(include_str!(
            "../../gm_core/tests/fixtures/edition_morning_en.json"
        ))
        .expect("edition_morning_en.json");
        let evening: EditionResponse = serde_json::from_str(include_str!(
            "../../gm_core/tests/fixtures/edition_evening_zh.json"
        ))
        .expect("edition_evening_zh.json");

        for (label, route, load_edition) in [
            ("gm-edition", AppRoute::Morning, true),
            ("gn-edition", AppRoute::Evening, true),
            ("gm-waiting", AppRoute::Morning, false),
            ("gn-waiting", AppRoute::Evening, false),
        ] {
            let mut state = GoodMorningAppState::new(route, Appearance::default(), Locale::En);
            state.set_reduced_motion(false);
            state.apply_bootstrap(bootstrap.clone());
            if load_edition {
                state.apply_edition(morning.clone());
                state.apply_edition(evening.clone());
            }
            let _ = state.drain_commands();

            let mut rt = Runtime::new(
                state,
                crate::app_view,
                (1280.0, 900.0),
                Env::new(false, 2.0),
            );
            // Simulate 3 seconds of frames at 60Hz so entrance springs finish.
            let mut t = 0.0;
            for _ in 0..180 {
                t += 1.0 / 60.0;
                rt.frame(t);
            }
            let commits_after_settle = rt.stats.commits;
            let animating_after_settle = rt.animating();
            let rests_after_settle = rt.rests();
            let wake_after_settle = rt.wake_deadline();

            // Advance another 10 seconds at 60Hz while idle; commits & animating must stay zero/false.
            let mut idle_animating_frames = 0usize;
            for _ in 0..600 {
                t += 1.0 / 60.0;
                rt.frame(t);
                if rt.animating() {
                    idle_animating_frames += 1;
                }
            }
            let commits_after_idle = rt.stats.commits;
            eprintln!(
                "[{label}] after_3s: commits={commits_after_settle} animating={animating_after_settle} rests={rests_after_settle} wake={wake_after_settle:?} | after_10s_idle: commits={commits_after_idle} idle_anim_frames={idle_animating_frames}"
            );
            assert!(
                !animating_after_settle && idle_animating_frames == 0,
                "{label} must settle idle (animating={animating_after_settle}, idle_anim_frames={idle_animating_frames})"
            );
            assert_eq!(
                commits_after_idle, commits_after_settle,
                "{label} must have 0 idle commits over 10s"
            );
            assert!(rests_after_settle, "{label} must report rt.rests() == true");
        }
    }

    #[test]
    fn reduced_motion_os_preference_location_stale_drop_and_viewport_resize_cleanup() {
        let mut app = GoodMorningAppState::default();

        // Explicit set_reduced_motion(false) must NOT write Some(false) into BriefingViewState,
        // so OS `prefers-reduced-motion: reduce` remains respected.
        app.set_reduced_motion(false);
        assert_eq!(app.morning.reduced_motion_override, None);
        assert_eq!(app.evening.reduced_motion_override, None);
        app.sync_system_reduced_motion(true);
        assert!(app.effective_reduced_motion());
        app.set_reduced_motion(true);
        assert_eq!(app.morning.reduced_motion_override, Some(true));

        // Stale location search response with no in-flight search must be dropped.
        app.location.query = TextEdit::new("Tokyo");
        app.location.on_query_changed();
        assert!(app.location.in_flight_search.is_none());
        app.location.apply_search_results_for(
            "Tokyo",
            LocationSearchResponse {
                results: vec![LocationSearchResult {
                    city: "Tokyo, JP".into(),
                    label: "Tokyo".into(),
                    name: "Tokyo".into(),
                    admin1: "Tokyo".into(),
                    country: "Japan".into(),
                    country_code: "JP".into(),
                    region: "global".into(),
                    timezone: "Asia/Tokyo".into(),
                    offset: "UTC+09:00".into(),
                    latitude: 35.68,
                    longitude: 139.69,
                    population: 14_000_000,
                }],
            },
        );
        assert!(
            app.location.results.is_empty(),
            "apply_search_results_for must ignore responses when in_flight_search is None"
        );

        // Crossing >= DESKTOP_NAV_BREAKPOINT clears phone_more_open cleanly.
        app.open_phone_more();
        assert!(app.phone_more_open);
        assert!(app.sync_viewport_width(crate::shell::DESKTOP_NAV_BREAKPOINT));
        assert!(!app.phone_more_open);

        // Crossing >= SECONDARY_NAV_BREAKPOINT clears desktop_more_open cleanly.
        app.open_desktop_more();
        assert!(app.desktop_more_open);
        assert!(app.sync_viewport_width(crate::shell::SECONDARY_NAV_BREAKPOINT));
        assert!(!app.desktop_more_open);

        // apply_offline routes through set_route_internal so transition_dir is computed.
        app.navigate(AppRoute::Schedule);
        app.transition_dir = SlideDirection::None;
        let offline: OfflineSnapshotResponse = serde_json::from_str(include_str!(
            "../../gm_core/tests/fixtures/offline_morning.json"
        ))
        .expect("offline_morning.json");
        app.apply_offline(offline);
        assert_eq!(app.route, AppRoute::Offline(EditionKind::Gm));
        assert_eq!(app.transition_dir, SlideDirection::Right);
    }

    #[test]
    fn late_responses_after_401_are_dropped_until_fresh_post_401_bootstrap() {
        let bootstrap: BootstrapResponse = serde_json::from_str(include_str!(
            "../../gm_core/tests/fixtures/bootstrap_gm.json"
        ))
        .expect("bootstrap_gm.json");
        let morning: EditionResponse = serde_json::from_str(include_str!(
            "../../gm_core/tests/fixtures/edition_morning_en.json"
        ))
        .expect("edition_morning_en.json");
        let chat_list: ChatListResponse =
            serde_json::from_str(include_str!("../../gm_core/tests/fixtures/chat_list.json"))
                .expect("chat_list.json");
        let letters: LettersResponse =
            serde_json::from_str(include_str!("../../gm_core/tests/fixtures/letters.json"))
                .expect("letters.json");

        let mut app = GoodMorningAppState::default();
        let pre_401_gen = app.session_gen();
        assert!(app.apply_bootstrap_for_session(pre_401_gen, bootstrap.clone()));
        assert!(app.bootstrap.is_some());

        // HTTP 401 clears session state and advances session_gen.
        app.apply_api_error(&ApiError::Unauthorized);
        let post_401_gen = app.session_gen();
        assert_ne!(post_401_gen, pre_401_gen);
        assert_eq!(app.auth_required, Some(AuthPromptKind::Unauthorized));
        assert!(app.bootstrap.is_none());

        // Late pre-401 bootstrap MUST NOT clear auth_required or repopulate bootstrap.
        assert!(!app.apply_bootstrap_for_session(pre_401_gen, bootstrap.clone()));
        assert_eq!(app.auth_required, Some(AuthPromptKind::Unauthorized));
        assert!(app.bootstrap.is_none());

        // Late private data responses behind 401 MUST be dropped.
        app.apply_edition(morning);
        app.apply_chat_list(chat_list);
        app.apply_letters(letters);
        assert!(matches!(
            app.morning.source,
            BriefingSource::WaitingRoom { .. }
        ));
        assert!(app.chat.list.chats.is_empty());
        assert!(app.letters.data.is_none());

        // A fresh post-401 authenticated bootstrap clears auth_required and restores session.
        assert!(app.apply_bootstrap_for_session(post_401_gen, bootstrap));
        assert_eq!(app.auth_required, None);
        assert!(app.bootstrap.is_some());
    }

    #[test]
    fn activity_state_tracks_items_errors_collapsed_and_unavailable_fallback() {
        let mut app = GoodMorningAppState::default();
        assert_eq!(app.activity.total_active(), 0);
        assert!(!app.activity.is_collapsed(true));
        assert!(app.activity.is_collapsed(false));

        app.activity.loading = true;
        app.apply_activity_error("activity timeout");
        assert!(!app.activity.loading);
        assert_eq!(app.activity.error.as_deref(), Some("activity timeout"));

        app.apply_activity(ActivityResponse {
            activity: vec![
                ActivityItem {
                    mode: "gm".to_string(),
                    state: "working".to_string(),
                    url: "/d/2026-10-13/gm".to_string(),
                },
                ActivityItem {
                    mode: "gn".to_string(),
                    state: "queued".to_string(),
                    url: "/d/2026-10-13/gn".to_string(),
                },
            ],
        });
        assert_eq!(app.activity.error, None);
        assert_eq!(app.activity.total_active(), 2);

        // Transient outage fallback preserves links while flipping states to "unavailable".
        assert!(app.activity.mark_items_unavailable());
        assert!(
            app.activity
                .items
                .iter()
                .all(|it| it.state == "unavailable")
        );
        assert_eq!(app.activity.items[0].url, "/d/2026-10-13/gm");
        assert!(!app.activity.mark_items_unavailable());

        app.activity.set_collapsed(true);
        assert!(app.activity.is_collapsed(true));
        app.activity.clear_errors();
        assert_eq!(app.activity.error, None);
    }

    #[test]
    fn clear_account_session_state_resets_settings_locks_and_unauthorized_guards() {
        let mut app = GoodMorningAppState::default();
        app.settings.is_android_host = true;
        app.settings.loading_overview = true;
        app.settings.appearance_pending = true;
        app.settings.language_pending = true;
        app.settings.widget_theme_pending = true;
        app.settings.push_settings_pending = true;
        app.settings.removing_push_id = Some("dev1".into());
        app.settings.link_phone_pending = true;
        app.settings.unlinking_phone_id = Some("link1".into());
        app.settings.avatar_id = "m2".into();
        app.settings.gm_time_edit = TextEdit::new("09:15");
        app.settings.gn_time_edit = TextEdit::new("22:30");

        app.apply_api_error(&ApiError::Unauthorized);
        assert!(app.is_unauthorized());
        assert!(app.settings.is_android_host);
        assert!(!app.settings.loading_overview);
        assert!(!app.settings.appearance_pending);
        assert!(!app.settings.language_pending);
        assert!(!app.settings.widget_theme_pending);
        assert!(!app.settings.push_settings_pending);
        assert_eq!(app.settings.removing_push_id, None);
        assert!(!app.settings.link_phone_pending);
        assert_eq!(app.settings.unlinking_phone_id, None);
        assert_eq!(app.settings.avatar_id, "f1");
        assert_eq!(
            app.settings.gm_time_edit.text,
            PushNotificationSettings::default().gm_time
        );

        // Unauthorized guards ignore late location errors and release-seen updates.
        app.location.saving = true;
        app.apply_location_save_error("late error");
        assert!(app.location.saving);
        assert_eq!(app.location.notice, None);

        app.patch_notes.release_status.seen = None;
        app.apply_release_seen(ReleaseSeenResponse {
            version: Some("0.99.0".into()),
            enabled: true,
        });
        assert_eq!(app.patch_notes.release_status.seen, None);
    }

    #[test]
    fn chat_away_tracks_first_departure_and_resets_idle_chat_on_enter() {
        let now = 1_800_000_000.0;
        let mut app =
            GoodMorningAppState::new(AppRoute::Chat, Appearance::default(), Locale::En);
        app.chat.apply_list(gm_core::chat::ChatListResponse {
            default_mode: "secretary".into(),
            connected: true,
            timezone: Some("UTC".into()),
            theme: EditionKind::Gm,
            secretary_name: None,
            avatar: "f1".into(),
            avatars: Vec::new(),
            chats: vec![gm_core::chat::ChatSummary {
                id: "c1".into(),
                mode: gm_core::chat::ChatMode::Secretary,
                title: "Days old".into(),
                title_pending: false,
                unread: false,
                created: Some(now - 3.0 * 86_400.0),
                active: now - 2.0 * 86_400.0,
            }],
        });
        app.chat.select_chat("c1");
        // Repeated mark_chat_away keeps the earliest departure timestamp.
        app.mark_chat_away(now - 1000.0);
        app.mark_chat_away(now - 10.0);
        assert_eq!(app.chat_away_since_secs, Some(now - 1000.0));
        // Entering after >= 15 min clears active_chat_id and chat_away_since_secs.
        assert!(app.maybe_reset_idle_chat_on_enter(now));
        assert_eq!(app.chat.active_chat_id, None);
        assert_eq!(app.chat_away_since_secs, None);

        // Activity item matching URL keeps chat active across idle return.
        app.chat.select_chat("c1");
        app.activity.items = vec![gm_core::secondary::ActivityItem {
            mode: "secretary".into(),
            state: "running".into(),
            url: "/chat?id=c1".into(),
        }];
        app.mark_chat_away(now - 2000.0);
        assert!(!app.maybe_reset_idle_chat_on_enter(now));
        assert_eq!(app.chat.active_chat_id.as_deref(), Some("c1"));
        assert_eq!(app.chat_away_since_secs, None);
    }
}
