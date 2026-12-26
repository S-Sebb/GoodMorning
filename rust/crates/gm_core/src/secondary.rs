//! Secondary page & utility JSON models: Letters, About Me, Activity, Location,
//! Patch Notes / Releases, Language, and Idea actions.

use crate::appearance::{EditionKind, Locale};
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

/// Backwards-compatible alias for list vs single-letter responses (same server payload shape).
pub type LettersListResponse = LettersResponse;
pub type LetterResponse = LettersResponse;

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
