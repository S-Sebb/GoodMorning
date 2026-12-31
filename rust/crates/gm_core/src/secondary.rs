//! Secondary page & utility JSON models: Letters, About Me, Activity, Location,
//! Patch Notes / Releases, Language, and Idea actions.

use crate::appearance::{EditionKind, Locale};
use crate::chat::AvatarOption;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Localized English / Simplified Chinese string pair.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LocalizedPair {
    pub en: String,
    #[serde(rename = "zh-CN")]
    pub zh_cn: String,
}

impl LocalizedPair {
    pub fn for_locale(&self, locale: Locale) -> &str {
        match locale {
            Locale::En => &self.en,
            Locale::ZhCn => &self.zh_cn,
        }
    }
}

// ---------------------------------------------------------------------------
// Letters (`/api/letters`, `/api/letters/<week>`)
// ---------------------------------------------------------------------------

/// Summary counts on a weekly letter (`finished`, `habits`, `ideas`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LetterCounts {
    pub finished: usize,
    pub habits: usize,
    pub ideas: usize,
}

/// Secretary signature block shown on weekly letters.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LetterSignature {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub portrait: String,
}

/// Summary row in `LettersResponse.weeks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterWeekSummary {
    pub week: String,
    pub number: usize,
    pub latest: bool,
    pub name: String,
    pub names: LocalizedPair,
    pub range: String,
    pub ranges: LocalizedPair,
}

/// One finished task item in a weekly letter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterFinishedItem {
    pub title: String,
    pub count: usize,
}

/// Project-grouped finished tasks in a weekly letter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterFinishedGroup {
    pub project: String,
    pub label: String,
    #[serde(default)]
    pub items: Vec<LetterFinishedItem>,
}

/// Habit summary row in a weekly letter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterHabit {
    pub title: String,
    pub times: usize,
    pub streak_weeks: usize,
}

/// Upcoming event or deadline item in a weekly letter's `next` section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterUpcomingItem {
    pub date: String,
    pub weekday: String,
    pub day: u32,
    pub day_text: String,
    pub kind: String,
    #[serde(default)]
    pub time: Option<String>,
    pub time_label: String,
    pub all_day: bool,
    pub tbc: bool,
    pub title: String,
}

/// Next-week preview block inside a weekly letter.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LetterNextWeek {
    pub complete: bool,
    pub planned: usize,
    #[serde(default)]
    pub items: Vec<LetterUpcomingItem>,
}

/// Full weekly letter payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeeklyLetter {
    pub week: String,
    pub number: usize,
    pub lang: String,
    pub name: String,
    pub names: LocalizedPair,
    pub range: String,
    pub ranges: LocalizedPair,
    pub opening: String,
    pub signoff: String,
    pub signature: LetterSignature,
    pub counts: LetterCounts,
    #[serde(default)]
    pub finished: Vec<LetterFinishedGroup>,
    #[serde(default)]
    pub habits: Vec<LetterHabit>,
    #[serde(default)]
    pub ideas: Vec<String>,
    pub next: LetterNextWeek,
}

/// Response for `GET /api/letters` and `GET /api/letters/<week>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LettersResponse {
    pub schema_version: u32,
    pub enabled: bool,
    pub today: String,
    #[serde(default)]
    pub timezone: Option<String>,
    pub theme: EditionKind,
    #[serde(default)]
    pub latest_week: Option<String>,
    pub signature: LetterSignature,
    #[serde(default)]
    pub weeks: Vec<LetterWeekSummary>,
    #[serde(default)]
    pub letter: Option<WeeklyLetter>,
}

// ---------------------------------------------------------------------------
// About Me (`GET /api/about-me`, `POST /api/about-me`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AboutMeSecretary {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub portrait: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub heading: String,
    #[serde(default)]
    pub greeting: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AboutMeBirthday {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenderOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AboutMeGender {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub person_icon: String,
    #[serde(default)]
    pub options: Vec<GenderOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AboutMeProfile {
    #[serde(default)]
    pub secretary_name: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub birthday: AboutMeBirthday,
    #[serde(default)]
    pub gender: AboutMeGender,
    #[serde(default)]
    pub city: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub work_days: String,
    #[serde(default)]
    pub work_hours: String,
    #[serde(default)]
    pub sleep_time: String,
    #[serde(default)]
    pub secretary_tone: String,
    #[serde(default)]
    pub special_needs: String,
    #[serde(default)]
    pub occupations: String,
    #[serde(default)]
    pub expertise_fields: String,
    #[serde(default)]
    pub industry: String,
    #[serde(default)]
    pub project_scope: String,
    #[serde(default)]
    pub knowledge_area: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryPart {
    pub field: String,
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryProject {
    pub field: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub updated: Option<String>,
    #[serde(default)]
    pub updated_label: String,
    #[serde(default)]
    pub open_todos: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AboutMeMemory {
    pub enabled: bool,
    pub revision: i64,
    pub max_note_length: usize,
    pub max_project_length: usize,
    #[serde(default)]
    pub parts: Vec<MemoryPart>,
    #[serde(default)]
    pub projects: Vec<MemoryProject>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AboutMeNews {
    #[serde(default)]
    pub countries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AnimeExtraInfo {
    pub enabled: bool,
    pub configured: bool,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_label: Option<String>,
    #[serde(default)]
    pub has_account: bool,
    #[serde(default)]
    pub titles_count: usize,
    #[serde(default)]
    pub details: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GamesExtraInfo {
    pub enabled: bool,
    pub configured: bool,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub threshold: Option<u32>,
    #[serde(default)]
    pub has_account: bool,
    #[serde(default)]
    pub titles_count: usize,
    #[serde(default)]
    pub details: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileStockHolding {
    pub symbol: String,
    pub code: String,
    #[serde(default)]
    pub name: String,
    pub shares: f64,
    #[serde(default)]
    pub cost: Option<f64>,
    pub currency: String,
    pub currency_symbol: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StocksExtraInfo {
    pub enabled: bool,
    pub configured: bool,
    #[serde(default)]
    pub shown_limit: usize,
    #[serde(default)]
    pub holdings: Vec<ProfileStockHolding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WeeklyLetterExtraInfo {
    pub enabled: bool,
    pub configured: bool,
    #[serde(default)]
    pub details: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AboutMeExtras {
    pub anime_updates: AnimeExtraInfo,
    pub game_sales: GamesExtraInfo,
    pub stock_report: StocksExtraInfo,
    pub weekly_letter: WeeklyLetterExtraInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HolidayCountriesSelection {
    #[serde(default)]
    pub codes: Vec<String>,
    #[serde(default)]
    pub raw: String,
    #[serde(default)]
    pub declined: bool,
    #[serde(default)]
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolidayRegionChoice {
    pub code: String,
    pub country: [String; 2],
    #[serde(default)]
    pub region: Option<[String; 2]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AboutMeCalendar {
    pub linked: bool,
    pub holiday_countries: HolidayCountriesSelection,
    #[serde(default)]
    pub holiday_regions: Vec<HolidayRegionChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutMeFieldDef {
    pub field: String,
    pub section: String,
    pub label: String,
    pub kind: String,
    pub editable: bool,
    #[serde(default)]
    pub max_length: Option<usize>,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub requires_revision: bool,
    #[serde(default)]
    pub forgettable: bool,
    #[serde(default)]
    pub chat_starter: Option<String>,
}

/// Response for `GET /api/about-me`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AboutMeResponse {
    pub schema_version: u32,
    pub ready: bool,
    pub readonly: bool,
    pub theme: EditionKind,
    pub secretary: AboutMeSecretary,
    pub profile: AboutMeProfile,
    pub memory: AboutMeMemory,
    pub news: AboutMeNews,
    pub extras: AboutMeExtras,
    pub calendar: AboutMeCalendar,
    #[serde(default)]
    pub fields: Vec<AboutMeFieldDef>,
}

/// Request body for `POST /api/about-me` (one field per request).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutMePatchRequest {
    pub field: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i64>,
}

/// Response for `POST /api/about-me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutMePatchResponse {
    pub field: String,
    pub value: String,
    #[serde(default)]
    pub revision: Option<i64>,
}

// ---------------------------------------------------------------------------
// Activity (`GET /api/activity` & `GET /api/activity/(chat|job)/<id>`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityItem {
    pub mode: String,
    pub state: String,
    pub url: String,
}

/// Response for `GET /api/activity`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ActivityResponse {
    #[serde(default)]
    pub activity: Vec<ActivityItem>,
}

/// Response for `GET /api/activity/(chat|job)/<32-hex>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivitySnapshot {
    pub mode: String,
    pub state: String,
    #[serde(default)]
    pub date: Option<String>,
}

// ---------------------------------------------------------------------------
// Hosted Gateway Queue (`GET /api/queue`)
// ---------------------------------------------------------------------------

/// One queued work entry returned by `GET /api/queue` (`briefing_gateway.py::queue_status`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItem {
    pub work: String,
    pub position: u32,
    #[serde(default)]
    pub chat: Option<String>,
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub edition: Option<EditionKind>,
    #[serde(default)]
    pub previous: Option<String>,
}

/// Response for `GET /api/queue` (both standalone empty queue and hosted gateway queue).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct QueueStatusResponse {
    #[serde(default)]
    pub queue: Vec<QueueItem>,
    #[serde(default)]
    pub depth: u32,
    #[serde(default)]
    pub active: Option<bool>,
}

impl QueueStatusResponse {
    /// Finds a queued chat or reply entry (`work` in `["chat", "reply"]`) for `chat_id`.
    pub fn find_chat_entry(&self, chat_id: &str) -> Option<&QueueItem> {
        self.queue.iter().find(|item| {
            matches!(item.work.as_str(), "chat" | "reply") && item.chat.as_deref() == Some(chat_id)
        })
    }

    /// Finds a queued reply entry (`work == "reply"`) for `chat_id`.
    pub fn find_chat_reply_entry(&self, chat_id: &str) -> Option<&QueueItem> {
        self.queue
            .iter()
            .find(|item| item.work == "reply" && item.chat.as_deref() == Some(chat_id))
    }

    /// Returns a normalized queue depth that is always at least `position.max(1)`.
    pub fn normalized_depth(&self, position: u32) -> u32 {
        self.depth.max(position).max(1)
    }
}

// ---------------------------------------------------------------------------
// Location (`GET /api/location`, `GET /api/location/search`, `POST /api/location`)
// ---------------------------------------------------------------------------

/// Current account location settings (`GET /api/location` and `BootstrapResponse.location`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LocationSettings {
    pub initialized: bool,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub offset: Option<String>,
}

/// One geocoded city candidate returned by `GET /api/location/search?q=...`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocationSearchResult {
    pub city: String,
    pub label: String,
    pub name: String,
    #[serde(default)]
    pub admin1: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub country_code: String,
    pub region: String,
    pub timezone: String,
    #[serde(default)]
    pub offset: String,
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default)]
    pub population: u64,
}

/// Response for `GET /api/location/search?q=...`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LocationSearchResponse {
    #[serde(default)]
    pub results: Vec<LocationSearchResult>,
}

/// Request payload for `POST /api/location` (either a picked candidate or a free-text query).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocationSaveRequest {
    Query {
        query: String,
    },
    Candidate {
        city: String,
        timezone: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        country_code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        latitude: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        longitude: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        admin1: Option<String>,
    },
}

impl LocationSaveRequest {
    pub fn from_candidate(candidate: &LocationSearchResult) -> Self {
        Self::Candidate {
            city: candidate.city.clone(),
            timezone: candidate.timezone.clone(),
            region: Some(candidate.region.clone()),
            country_code: (!candidate.country_code.is_empty())
                .then(|| candidate.country_code.clone()),
            latitude: Some(candidate.latitude),
            longitude: Some(candidate.longitude),
            name: (!candidate.name.is_empty()).then(|| candidate.name.clone()),
            admin1: (!candidate.admin1.is_empty()).then(|| candidate.admin1.clone()),
        }
    }

    pub fn from_query(query: impl Into<String>) -> Self {
        Self::Query {
            query: query.into(),
        }
    }
}

/// Response for `POST /api/location`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocationSaveResponse {
    pub city: String,
    pub region: String,
    pub timezone: String,
    #[serde(default)]
    pub offset: String,
    pub date: String,
    pub theme: EditionKind,
}

// ---------------------------------------------------------------------------
// Patch Notes & Release (`assets/web/patch-notes.json`, `/api/release`, `/api/release/seen`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchNoteChangeGroup {
    pub category: String,
    #[serde(default)]
    pub en: Vec<String>,
    #[serde(default)]
    pub zh: Vec<String>,
}

impl PatchNoteChangeGroup {
    pub fn bullets_for(&self, locale: Locale) -> &[String] {
        match locale {
            Locale::En => &self.en,
            Locale::ZhCn => &self.zh,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchNoteEntry {
    pub version: String,
    pub date: String,
    pub author: String,
    pub title_en: String,
    pub title_zh: String,
    #[serde(default)]
    pub commits: Vec<String>,
    #[serde(default)]
    pub changes: Vec<PatchNoteChangeGroup>,
}

impl PatchNoteEntry {
    pub fn title_for(&self, locale: Locale) -> &str {
        match locale {
            Locale::En => &self.title_en,
            Locale::ZhCn => &self.title_zh,
        }
    }
}

/// Root document schema of `assets/web/patch-notes.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PatchNotesDocument {
    #[serde(default)]
    pub notes: Vec<PatchNoteEntry>,
}

/// Response for `GET /api/release`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfoResponse {
    pub version: String,
    #[serde(default)]
    pub release: Option<String>,
    #[serde(default)]
    pub note: Option<PatchNoteEntry>,
    #[serde(default)]
    pub notes: Vec<PatchNoteEntry>,
}

/// Request for `POST /api/release/seen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseSeenRequest {
    pub version: String,
}

/// Response for `GET /api/release/seen` and `POST /api/release/seen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseSeenResponse {
    #[serde(default)]
    pub version: Option<String>,
    pub enabled: bool,
}

// ---------------------------------------------------------------------------
// Language (`GET/POST /api/language`) & Ideas (`GET /api/ideas`, `POST /api/ideas/close`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguagePayload {
    pub language: Locale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeaStateEntry {
    pub revision: i64,
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IdeasStateResponse {
    #[serde(default)]
    pub ideas: BTreeMap<String, IdeaStateEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeaCloseRequest {
    pub id: String,
    pub revision: i64,
    pub closed: bool,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdeaCloseResponse {
    pub saved: bool,
    pub id: String,
    pub closed: bool,
    pub revision: i64,
}

// ---------------------------------------------------------------------------
// Secretary Avatar (`GET /api/avatar`, `POST /api/avatar`, `POST /api/avatar/upload/{variant}`)
// ---------------------------------------------------------------------------

/// Maximum allowed custom secretary avatar upload size in bytes (5 MiB, matching `avatar_images.py`).
pub const MAX_AVATAR_UPLOAD_BYTES: usize = 5 * 1024 * 1024;

/// Custom secretary avatar upload slots matching `AVATAR_UPLOAD_ROUTE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AvatarUploadVariant {
    Day,
    Night,
    Profile,
}

impl AvatarUploadVariant {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Night => "night",
            Self::Profile => "profile",
        }
    }

    pub fn from_str_code(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "day" => Some(Self::Day),
            "night" => Some(Self::Night),
            "profile" => Some(Self::Profile),
            _ => None,
        }
    }
}

/// Response for `GET /api/avatar` and `POST /api/avatar/upload/{day|night|profile}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AvatarSettingsResponse {
    pub avatar: String,
    #[serde(default)]
    pub avatars: Vec<AvatarOption>,
}

/// Request body for `POST /api/avatar` (`{"avatar": "<id>"}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarSelectRequest {
    pub avatar: String,
}

/// Response for `POST /api/avatar`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarSelectResponse {
    pub avatar: String,
}

// ---------------------------------------------------------------------------
// Push Notifications & Linked Phones (`GET /api/push`, `POST /api/push/*`, `/api/app/*`)
// ---------------------------------------------------------------------------

/// Allowed event reminder lead times in minutes (`web_push.py::LEADS`).
pub const PUSH_LEAD_OPTIONS: [u32; 5] = [5, 10, 15, 30, 60];

/// Returns `true` when `raw` matches `web_push.py`'s `HH:MM` 24-hour clock format (`00:00`..`23:59`).
pub fn is_valid_reminder_time(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    if !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
    {
        return false;
    }
    let hour = (bytes[0] - b'0') * 10 + (bytes[1] - b'0');
    let minute = (bytes[3] - b'0') * 10 + (bytes[4] - b'0');
    hour < 24 && minute < 60
}

/// Per-device / per-link notification choices matching `web_push.py::DEFAULTS` verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushNotificationSettings {
    pub briefing: bool,
    pub waiting: bool,
    pub chat: bool,
    pub events: bool,
    pub lead: u32,
    pub gm: bool,
    pub gm_time: String,
    pub gn: bool,
    pub gn_time: String,
}

impl Default for PushNotificationSettings {
    fn default() -> Self {
        Self {
            briefing: true,
            waiting: true,
            chat: true,
            events: true,
            lead: 15,
            gm: true,
            gm_time: "07:00".to_string(),
            gn: true,
            gn_time: "21:00".to_string(),
        }
    }
}

impl PushNotificationSettings {
    /// Returns `true` when at least one notification kind is enabled.
    pub const fn any_enabled(&self) -> bool {
        self.briefing || self.waiting || self.chat || self.events || self.gm || self.gn
    }

    /// Returns a copy with all six notification booleans turned off while preserving lead and times
    /// (matching `assets/web/app.js` when turning off a linked phone's notifications).
    pub fn with_all_disabled(&self) -> Self {
        Self {
            briefing: false,
            waiting: false,
            chat: false,
            events: false,
            lead: self.lead,
            gm: false,
            gm_time: self.gm_time.clone(),
            gn: false,
            gn_time: self.gn_time.clone(),
        }
    }

    /// Validates that `lead`, `gm_time`, and `gn_time` satisfy `web_push.py::validated`.
    pub fn validate(&self) -> Result<(), String> {
        if !PUSH_LEAD_OPTIONS.contains(&self.lead) {
            return Err("Invalid reminder lead time".to_string());
        }
        if !is_valid_reminder_time(&self.gm_time) || !is_valid_reminder_time(&self.gn_time) {
            return Err("Use HH:MM format (e.g. 07:00)".to_string());
        }
        Ok(())
    }
}

/// Browser Web Push device item inside `GET /api/push` (`web_push.py::devices`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PushDeviceItem {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub created: Option<f64>,
    #[serde(default)]
    pub linked: bool,
    #[serde(default)]
    pub settings: PushNotificationSettings,
}

/// Android home-screen widget theme mode matching `app_link.py::WIDGET_THEMES`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WidgetTheme {
    #[default]
    Clock,
    Phone,
    Day,
    Night,
}

impl WidgetTheme {
    pub const ALL: [Self; 4] = [Self::Clock, Self::Phone, Self::Day, Self::Night];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::Phone => "phone",
            Self::Day => "day",
            Self::Night => "night",
        }
    }
}

/// Linked Android phone entry returned inside `GET /api/app/links` and `GET /api/push`
/// (`app_link.py::links`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppLinkItem {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub created: Option<f64>,
    #[serde(default)]
    pub used: Option<f64>,
    #[serde(default)]
    pub notifies: bool,
    #[serde(default)]
    pub settings: PushNotificationSettings,
    #[serde(default)]
    pub appearance: Option<serde_json::Value>,
    #[serde(default)]
    pub widgets: WidgetTheme,
}

/// Response for `GET /api/push`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PushOverviewResponse {
    #[serde(rename = "publicKey", default)]
    pub public_key: String,
    #[serde(default)]
    pub devices: Vec<PushDeviceItem>,
    #[serde(default)]
    pub links: Vec<AppLinkItem>,
}

/// Target identifier for `POST /api/push/settings` and notification device removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushTarget {
    Device(String),
    Link(String),
}

impl PushTarget {
    pub fn id(&self) -> &str {
        match self {
            Self::Device(id) | Self::Link(id) => id,
        }
    }
}

/// Request body for `POST /api/push/settings` (`{"device": id, "settings": ...}` or
/// `{"link": id, "settings": ...}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PushSettingsSaveRequest {
    Device {
        device: String,
        settings: PushNotificationSettings,
    },
    Link {
        link: String,
        settings: PushNotificationSettings,
    },
}

/// Response for `POST /api/push/settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSettingsSaveResponse {
    pub settings: PushNotificationSettings,
}

/// Request body for `POST /api/push/unsubscribe` (`{"device": id}` or `{"endpoint": url}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PushUnsubscribeRequest {
    Device { device: String },
    Endpoint { endpoint: String },
}

/// Response for `POST /api/push/unsubscribe`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PushUnsubscribeResponse {
    #[serde(default)]
    pub devices: Vec<PushDeviceItem>,
}

/// Response for `GET /api/app/links` and `POST /api/app/unlink`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AppLinksResponse {
    #[serde(default)]
    pub links: Vec<AppLinkItem>,
}

/// Request body for `POST /api/app/link` (`{"code": "ABCD-2345"}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPhoneRequest {
    pub code: String,
}

/// Response for `POST /api/app/link`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkPhoneResponse {
    pub label: String,
    #[serde(default)]
    pub links: Vec<AppLinkItem>,
}

/// Request body for `POST /api/app/unlink` (`{"id": "<16-hex>"}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlinkPhoneRequest {
    pub id: String,
}

/// Request body for `POST /api/app/widgets` (`{"link": "<16-hex>", "theme": "clock"}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetThemeSaveRequest {
    pub link: String,
    pub theme: WidgetTheme,
}

/// Response for `POST /api/app/widgets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetThemeSaveResponse {
    pub theme: WidgetTheme,
}

/// Normalizes a typed or pasted phone pairing code into uppercase `ABCD-2345` format
/// (matching `assets/web/app.js`).
pub fn format_phone_link_code(raw: &str) -> String {
    let cleaned: String = raw
        .to_ascii_uppercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    if cleaned.len() > 4 {
        format!("{}-{}", &cleaned[..4], &cleaned[4..])
    } else {
        cleaned
    }
}
