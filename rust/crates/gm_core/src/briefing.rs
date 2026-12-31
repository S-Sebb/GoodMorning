//! Typed briefing document, edition, streaming preview, offline snapshot, and block models
//! matching `src/goodmorning/web/ui_json.py`.

use crate::appearance::{Appearance, EditionKind};
use crate::chat::{PermissionRequest, QuestionField, QuestionForm};
use crate::format::WeatherYScale;
use crate::secondary::LetterCounts;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

/// Deserializes a JSON string or number into a `String` (resilient for fields like `episode`).
fn deserialize_string_or_number<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::String(s) => Ok(s),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        serde_json::Value::Null => Ok(String::new()),
        other => Ok(other.to_string()),
    }
}

/// Cached responsive preview image (`ui_json._cached_image`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedImage {
    pub src: String,
    #[serde(default)]
    pub small_src: Option<String>,
    #[serde(default)]
    pub small_width: Option<u32>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub alt: Option<String>,
}

/// Attribution source link (`label` + `url`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLink {
    pub label: String,
    pub url: String,
}

/// Seven-day briefing switcher chip (`ui_json._week_days`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeekDayChip {
    pub date: String,
    pub label: String,
    pub is_today: bool,
    pub selected: bool,
    pub ready: bool,
    pub href: String,
}

/// Active evening check-in form state extracted from a briefing job (`ui_json.extract_checkin`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckinState {
    pub active: bool,
    pub job_id: String,
    pub form_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub fields: Vec<QuestionField>,
    #[serde(default)]
    pub already_done: Vec<String>,
    #[serde(default)]
    pub recovery: Option<String>,
    #[serde(default)]
    pub recovery_action: Option<String>,
}

/// Briefing generation job status (`GET /api/jobs/<id>`, `EditionResponse.status`, `PreviewResponse.job`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BriefingJob {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub progress: Option<f64>,
    #[serde(default)]
    pub progress_cap: Option<f64>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub step_label: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub scene: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub kind: Option<EditionKind>,
    #[serde(default)]
    pub elapsed: Option<u64>,
    #[serde(default)]
    pub preview_revision: Option<String>,
    #[serde(default)]
    pub image_revision: Option<String>,
    #[serde(default)]
    pub preview_error: Option<String>,
    #[serde(default)]
    pub reservation_required: Option<bool>,
    #[serde(default)]
    pub recovery: Option<String>,
    #[serde(default)]
    pub recovery_action: Option<String>,
    #[serde(default)]
    pub regeneratable: Option<bool>,
    #[serde(default)]
    pub forms: Vec<QuestionForm>,
    #[serde(default)]
    pub permissions: Vec<PermissionRequest>,
}

/// Request body for `POST /api/generate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefingGenerateRequest {
    pub date: String,
    pub kind: EditionKind,
}

/// Request body for `POST /api/regenerate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefingRegenerateRequest {
    pub date: String,
    pub kind: EditionKind,
    pub id: String,
    pub previous: Option<String>,
}

/// Request body for `POST /api/jobs/<id>/recover`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefingRecoverRequest {
    pub id: String,
}

/// Response for `POST /api/generate`, `POST /api/regenerate`, and `POST /api/jobs/<id>/recover`.
///
/// Covers both direct standalone receipts (`job`, `ready`) and hosted gateway HTTP 202 queued
/// receipts (`queued`, `position`, `depth`, `date`, `edition`, `job`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BriefingJobTriggerResponse {
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub ready: Option<bool>,
    #[serde(default)]
    pub queued: bool,
    #[serde(default)]
    pub position: Option<u32>,
    #[serde(default)]
    pub depth: Option<u32>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub edition: Option<EditionKind>,
}

/// Alias for briefing generation / regeneration responses.
pub type GenerateResponse = BriefingJobTriggerResponse;

// ---------------------------------------------------------------------------
// Weather & Outlook sub-types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeatherAsOfEntry {
    pub time: String,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WeatherAsOf {
    #[serde(default)]
    pub forecast: Option<WeatherAsOfEntry>,
    #[serde(default)]
    pub air: Option<WeatherAsOfEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeatherUnits {
    pub temperature: String,
    pub precipitation: String,
    pub aqi: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SunMarker {
    pub kind: String,
    pub offset: f64,
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NightSpan {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherHourlyPoint {
    pub index: usize,
    pub time: String,
    pub past: bool,
    pub temperature_c: f64,
    pub temperature_rounded: i32,
    pub precip_prob_pct: f64,
    pub wet: bool,
    #[serde(default)]
    pub aqi: Option<f64>,
}

/// Structured 18-hour weather/rain/AQI series (`ui_json._weather_hourly`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherHourly {
    pub start: String,
    pub past: usize,
    pub snow: bool,
    pub wet_threshold_pct: f64,
    pub units: WeatherUnits,
    pub y_scale: WeatherYScale,
    #[serde(default)]
    pub periods: Vec<String>,
    #[serde(default)]
    pub sun: Vec<SunMarker>,
    #[serde(default)]
    pub night: Vec<NightSpan>,
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    #[serde(default)]
    pub as_of: WeatherAsOf,
    #[serde(default)]
    pub air_now: Option<serde_json::Value>,
    #[serde(default)]
    pub points: Vec<WeatherHourlyPoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeatherSource {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub as_of: Option<String>,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherCard {
    pub kind: String,
    pub label: String,
    pub icon: String,
    pub style: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub sub: Option<String>,
    #[serde(default)]
    pub raw_value: Option<String>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub aqi_level: Option<u8>,
    #[serde(default)]
    pub aqi_label: Option<String>,
    #[serde(default)]
    pub aqi_now: Option<serde_json::Value>,
    #[serde(default)]
    pub source: Option<WeatherSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherBlock {
    pub has_frame: bool,
    #[serde(default)]
    pub tone: Option<String>,
    #[serde(default)]
    pub wear: String,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub cards: Vec<WeatherCard>,
    #[serde(default)]
    pub hourly: Option<WeatherHourly>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutlookBringItem {
    pub code: String,
    #[serde(default)]
    pub time: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeatherSummaryPill {
    pub value: String,
    #[serde(default)]
    pub sub: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AirSummaryPill {
    pub value: String,
    #[serde(default)]
    pub sub: String,
    pub aqi_level: u8,
    pub aqi_label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutlookBlock {
    pub low_c: f64,
    pub high_c: f64,
    pub unit: String,
    pub tone: String,
    pub icon: String,
    #[serde(default)]
    pub sky: Vec<String>,
    #[serde(default)]
    pub sky_text: String,
    #[serde(default)]
    pub compare: Option<String>,
    #[serde(default)]
    pub compare_text: String,
    #[serde(default)]
    pub alert: Option<String>,
    #[serde(default)]
    pub alert_text: String,
    #[serde(default)]
    pub bring: Vec<OutlookBringItem>,
    #[serde(default)]
    pub hourly: Option<WeatherHourly>,
    #[serde(default)]
    pub rain_summary: Option<WeatherSummaryPill>,
    #[serde(default)]
    pub air_summary: Option<AirSummaryPill>,
}

// ---------------------------------------------------------------------------
// News, Tasks, Schedule, Decisions, Errands, Stocks, Media, Celebration, Letter
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsStory {
    pub headline: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub sources: Vec<SourceLink>,
    #[serde(default)]
    pub image: Option<CachedImage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsBlock {
    pub category: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub country_code: Option<String>,
    #[serde(default)]
    pub story_count: usize,
    #[serde(default)]
    pub stories: Vec<NewsStory>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionItem {
    pub id: String,
    pub revision: i64,
    #[serde(default)]
    pub occurrence_id: Option<String>,
    #[serde(default)]
    pub date: String,
    pub status: String,
    pub done: bool,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub raw_detail: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub due_soft: bool,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub flexible: bool,
    #[serde(default)]
    pub heads_up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionProjectGroup {
    #[serde(default)]
    pub project: String,
    pub label: String,
    #[serde(default)]
    pub shared_due: String,
    #[serde(default)]
    pub default_open: bool,
    #[serde(default)]
    pub items: Vec<ActionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionDayGroup {
    #[serde(default)]
    pub date: String,
    pub label: String,
    #[serde(default)]
    pub collapsible: bool,
    #[serde(default)]
    pub projects: Vec<ActionProjectGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionsBlock {
    #[serde(default)]
    pub days: Vec<ActionDayGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBlockItem {
    pub status: String,
    pub done: bool,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub due_soft: bool,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub flexible: bool,
    #[serde(default)]
    pub heads_up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TasksBlock {
    #[serde(default)]
    pub items: Vec<TaskBlockItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlexibleTaskItem {
    #[serde(default)]
    pub date: String,
    pub status: String,
    pub done: bool,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub due_soft: bool,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub flexible: bool,
    #[serde(default)]
    pub heads_up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlexibleDayGroup {
    #[serde(default)]
    pub date: String,
    pub label: String,
    #[serde(default)]
    pub items: Vec<FlexibleTaskItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlexibleBlock {
    #[serde(default)]
    pub days: Vec<FlexibleDayGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RainMarker {
    pub date: String,
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefingEvent {
    pub id: String,
    pub revision: i64,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub time: String,
    pub timed: bool,
    pub all_day: bool,
    pub unknown_time: bool,
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub end: String,
    pub title: String,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub preparation: String,
    #[serde(default)]
    pub overlaps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsDayGroup {
    #[serde(default)]
    pub date: String,
    pub label: String,
    #[serde(default)]
    pub events: Vec<BriefingEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsBlock {
    #[serde(default)]
    pub rain_marker: Option<RainMarker>,
    #[serde(default)]
    pub days: Vec<EventsDayGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgendaItem {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub time: String,
    pub event: String,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub preparation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgendaDayGroup {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub items: Vec<AgendaItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgendaBlock {
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub days: Vec<AgendaDayGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionItem {
    pub id: String,
    pub revision: i64,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub meta: Vec<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    pub reviewable: bool,
    #[serde(default)]
    pub idea_entry_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionsBlock {
    #[serde(default)]
    pub items: Vec<DecisionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrandItem {
    pub id: String,
    pub revision: i64,
    pub title: String,
    pub finding: String,
    #[serde(default)]
    pub sources: Vec<SourceLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrandsBlock {
    #[serde(default)]
    pub items: Vec<ErrandItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketClosedInfo {
    pub closed_date: String,
    pub closed_today: bool,
    #[serde(default)]
    pub next_trading_day: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketIndex {
    pub code: String,
    pub name: String,
    pub session_date: String,
    pub close: f64,
    pub previous_close: f64,
    pub change: f64,
    pub change_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockHolding {
    pub symbol: String,
    pub code: String,
    pub name: String,
    pub session_date: String,
    pub shares: f64,
    pub close: f64,
    pub previous_close: f64,
    #[serde(default)]
    pub cost: Option<f64>,
    pub currency: String,
    pub currency_symbol: String,
    pub day_change: f64,
    pub day_change_pct: f64,
    #[serde(default)]
    pub total_gain: Option<f64>,
    #[serde(default)]
    pub total_gain_pct: Option<f64>,
    #[serde(default)]
    pub dividends_counted: f64,
    #[serde(default)]
    pub dividend_today: f64,
    #[serde(default)]
    pub shares_may_have_changed: bool,
    #[serde(default)]
    pub no_trading: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockMarket {
    pub currency: String,
    pub currency_symbol: String,
    pub label: String,
    pub session_date: String,
    #[serde(default)]
    pub closed: Option<MarketClosedInfo>,
    pub market_value: f64,
    pub day_change: f64,
    pub day_change_pct: f64,
    #[serde(default)]
    pub total_gain: Option<f64>,
    pub costed_count: usize,
    pub holding_count: usize,
    #[serde(default)]
    pub indices: Vec<MarketIndex>,
    #[serde(default)]
    pub holdings: Vec<StockHolding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoldingsBlock {
    #[serde(default)]
    pub markets: Vec<StockMarket>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub local_title: String,
    #[serde(deserialize_with = "deserialize_string_or_number")]
    pub episode: String,
    #[serde(default)]
    pub episode_title: String,
    #[serde(default)]
    pub episode_local_title: String,
    #[serde(default)]
    pub aired: String,
    #[serde(default)]
    pub aired_date: String,
    #[serde(default)]
    pub aired_time: String,
    #[serde(default)]
    pub aired_label: String,
    #[serde(default)]
    pub cover_url: String,
    #[serde(default)]
    pub image: Option<CachedImage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodesBlock {
    #[serde(default)]
    pub items: Vec<EpisodeItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DealItem {
    pub id: String,
    pub name: String,
    pub discount_percent: i32,
    pub price: String,
    #[serde(default)]
    pub original_price: String,
    #[serde(default)]
    pub sale_ends: String,
    #[serde(default)]
    pub sale_ends_date: String,
    #[serde(default)]
    pub sale_ends_time: String,
    #[serde(default)]
    pub sale_ends_label: String,
    #[serde(default)]
    pub cover_url: String,
    #[serde(default)]
    pub image: Option<CachedImage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DealsBlock {
    #[serde(default)]
    pub items: Vec<DealItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CelebrationItem {
    pub kind: String,
    pub headline: String,
    #[serde(default)]
    pub line: String,
    #[serde(default)]
    pub raw: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CelebrationBlock {
    #[serde(default)]
    pub items: Vec<CelebrationItem>,
    #[serde(default)]
    pub wish: String,
    #[serde(default)]
    pub signer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterBlock {
    pub week: String,
    pub available: bool,
    pub is_previous_week: bool,
    #[serde(default)]
    pub counts: Option<LetterCounts>,
    pub href: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParagraphBlock {
    pub text: String,
    #[serde(default)]
    pub sources: Vec<SourceLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListBlock {
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableBlock {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
}

/// Tagged union of all 18 structured briefing blocks in `ui_json.py`, plus a resilient
/// forward-compatible [`BriefingBlock::Unknown`] fallback so newer server block types never
/// crash older clients.
#[derive(Debug, Clone, PartialEq)]
pub enum BriefingBlock {
    Weather(Box<WeatherBlock>),
    Outlook(Box<OutlookBlock>),
    News(NewsBlock),
    Actions(ActionsBlock),
    Tasks(TasksBlock),
    Flexible(FlexibleBlock),
    Events(EventsBlock),
    Agenda(AgendaBlock),
    Decisions(DecisionsBlock),
    Errands(ErrandsBlock),
    Holdings(HoldingsBlock),
    Episodes(EpisodesBlock),
    Deals(DealsBlock),
    Celebration(CelebrationBlock),
    Letter(LetterBlock),
    Paragraph(ParagraphBlock),
    List(ListBlock),
    Table(TableBlock),
    Unknown {
        block_type: String,
        raw: serde_json::Value,
    },
}

impl BriefingBlock {
    pub fn block_type(&self) -> &str {
        match self {
            BriefingBlock::Weather(_) => "weather",
            BriefingBlock::Outlook(_) => "outlook",
            BriefingBlock::News(_) => "news",
            BriefingBlock::Actions(_) => "actions",
            BriefingBlock::Tasks(_) => "tasks",
            BriefingBlock::Flexible(_) => "flexible",
            BriefingBlock::Events(_) => "events",
            BriefingBlock::Agenda(_) => "agenda",
            BriefingBlock::Decisions(_) => "decisions",
            BriefingBlock::Errands(_) => "errands",
            BriefingBlock::Holdings(_) => "holdings",
            BriefingBlock::Episodes(_) => "episodes",
            BriefingBlock::Deals(_) => "deals",
            BriefingBlock::Celebration(_) => "celebration",
            BriefingBlock::Letter(_) => "letter",
            BriefingBlock::Paragraph(_) => "p",
            BriefingBlock::List(_) => "list",
            BriefingBlock::Table(_) => "table",
            BriefingBlock::Unknown { block_type, .. } => block_type,
        }
    }
}

impl<'de> Deserialize<'de> for BriefingBlock {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = serde_json::Value::deserialize(deserializer)?;
        let block_type = raw
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();

        fn from_val<T: serde::de::DeserializeOwned, E: serde::de::Error>(
            v: serde_json::Value,
        ) -> Result<T, E> {
            serde_json::from_value(v).map_err(E::custom)
        }
        match block_type.as_str() {
            "weather" => Ok(BriefingBlock::Weather(Box::new(from_val(raw)?))),
            "outlook" => Ok(BriefingBlock::Outlook(Box::new(from_val(raw)?))),
            "news" => Ok(BriefingBlock::News(from_val(raw)?)),
            "actions" => Ok(BriefingBlock::Actions(from_val(raw)?)),
            "tasks" => Ok(BriefingBlock::Tasks(from_val(raw)?)),
            "flexible" => Ok(BriefingBlock::Flexible(from_val(raw)?)),
            "events" => Ok(BriefingBlock::Events(from_val(raw)?)),
            "agenda" => Ok(BriefingBlock::Agenda(from_val(raw)?)),
            "decisions" => Ok(BriefingBlock::Decisions(from_val(raw)?)),
            "errands" => Ok(BriefingBlock::Errands(from_val(raw)?)),
            "holdings" => Ok(BriefingBlock::Holdings(from_val(raw)?)),
            "episodes" => Ok(BriefingBlock::Episodes(from_val(raw)?)),
            "deals" => Ok(BriefingBlock::Deals(from_val(raw)?)),
            "celebration" => Ok(BriefingBlock::Celebration(from_val(raw)?)),
            "letter" => Ok(BriefingBlock::Letter(from_val(raw)?)),
            "p" => Ok(BriefingBlock::Paragraph(from_val(raw)?)),
            "list" => Ok(BriefingBlock::List(from_val(raw)?)),
            "table" => Ok(BriefingBlock::Table(from_val(raw)?)),
            _ => Ok(BriefingBlock::Unknown { block_type, raw }),
        }
    }
}

impl Serialize for BriefingBlock {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        fn tagged<T: Serialize, S: Serializer>(
            tag: &str,
            inner: &T,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            let mut val = serde_json::to_value(inner).map_err(serde::ser::Error::custom)?;
            if let Some(map) = val.as_object_mut() {
                map.insert(
                    "type".to_string(),
                    serde_json::Value::String(tag.to_string()),
                );
            }
            val.serialize(serializer)
        }

        match self {
            BriefingBlock::Weather(b) => tagged("weather", b.as_ref(), serializer),
            BriefingBlock::Outlook(b) => tagged("outlook", b.as_ref(), serializer),
            BriefingBlock::News(b) => tagged("news", b, serializer),
            BriefingBlock::Actions(b) => tagged("actions", b, serializer),
            BriefingBlock::Tasks(b) => tagged("tasks", b, serializer),
            BriefingBlock::Flexible(b) => tagged("flexible", b, serializer),
            BriefingBlock::Events(b) => tagged("events", b, serializer),
            BriefingBlock::Agenda(b) => tagged("agenda", b, serializer),
            BriefingBlock::Decisions(b) => tagged("decisions", b, serializer),
            BriefingBlock::Errands(b) => tagged("errands", b, serializer),
            BriefingBlock::Holdings(b) => tagged("holdings", b, serializer),
            BriefingBlock::Episodes(b) => tagged("episodes", b, serializer),
            BriefingBlock::Deals(b) => tagged("deals", b, serializer),
            BriefingBlock::Celebration(b) => tagged("celebration", b, serializer),
            BriefingBlock::Letter(b) => tagged("letter", b, serializer),
            BriefingBlock::Paragraph(b) => tagged("p", b, serializer),
            BriefingBlock::List(b) => tagged("list", b, serializer),
            BriefingBlock::Table(b) => tagged("table", b, serializer),
            BriefingBlock::Unknown { raw, .. } => raw.serialize(serializer),
        }
    }
}

// ---------------------------------------------------------------------------
// Sections, Documents, Editions, Streaming Previews, and Offline Snapshots
// ---------------------------------------------------------------------------

/// Layout placement hint emitted by `ui_json.serialize_section`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SectionLayoutHint {
    Band,
    Strip,
    #[default]
    Column,
    #[serde(other)]
    Unknown,
}

/// One validated briefing section (`ui_json.serialize_section`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BriefingSection {
    pub index: usize,
    pub number: usize,
    pub id: String,
    #[serde(rename = "type")]
    pub section_type: String,
    pub title: String,
    #[serde(default)]
    pub title_base: String,
    #[serde(default)]
    pub title_date: Option<String>,
    #[serde(default)]
    pub title_date_human: Option<String>,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub rank: i32,
    #[serde(default)]
    pub layout_hint: SectionLayoutHint,
    #[serde(default)]
    pub calm: bool,
    #[serde(default)]
    pub open_count: usize,
    #[serde(default)]
    pub open_count_label: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub blocks: Vec<BriefingBlock>,
}

/// Canonical briefing document (`ui_json.briefing_document_json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BriefingDocument {
    pub schema_version: u32,
    pub v: u32,
    pub date: String,
    pub kind: EditionKind,
    pub lang: String,
    pub hash: String,
    pub greeting: String,
    pub opening: String,
    #[serde(default)]
    pub closing: String,
    #[serde(default)]
    pub sections: Vec<BriefingSection>,
}

/// Response for `GET /api/edition/<date>/<kind>?format=json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditionResponse {
    pub schema_version: u32,
    pub date: String,
    pub kind: EditionKind,
    pub today: String,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub regeneration_request: Option<String>,
    pub state: String,
    pub missing: bool,
    pub initialized: bool,
    pub can_generate: bool,
    pub can_regenerate: bool,
    #[serde(default)]
    pub prepared_at: Option<String>,
    #[serde(default)]
    pub prepared_time: Option<String>,
    #[serde(default)]
    pub week_days: Vec<WeekDayChip>,
    #[serde(default)]
    pub status: Option<BriefingJob>,
    #[serde(default)]
    pub checkin: Option<CheckinState>,
    #[serde(default)]
    pub document: Option<BriefingDocument>,
    #[serde(default)]
    pub v: Option<u32>,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub hash: Option<String>,
    #[serde(default)]
    pub greeting: String,
    #[serde(default)]
    pub opening: String,
    #[serde(default)]
    pub closing: String,
    #[serde(default)]
    pub sections: Vec<BriefingSection>,
}

/// Read-only offline snapshot (`GET /api/offline/<gm|gn>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfflineSnapshotResponse {
    pub schema_version: u32,
    pub v: u32,
    pub date: String,
    pub kind: EditionKind,
    pub lang: String,
    pub hash: String,
    pub greeting: String,
    pub opening: String,
    #[serde(default)]
    pub closing: String,
    #[serde(default)]
    pub sections: Vec<BriefingSection>,
    pub offline: bool,
    #[serde(default)]
    pub timezone: Option<String>,
    pub saved_at: String,
    pub saved_time: String,
    pub saved_date: String,
    pub saved_day_label: String,
    pub appearance: Appearance,
}

/// One planned section slot in a streaming briefing preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewPlanItem {
    pub index: usize,
    pub number: usize,
    pub id: String,
    pub tag: String,
    pub title: String,
    pub state: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub scene: String,
}

/// Incremental section outcome in `PreviewResponse.changes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewChange {
    pub index: usize,
    pub state: String,
    #[serde(default)]
    pub section: Option<BriefingSection>,
    #[serde(default)]
    pub strip: Option<bool>,
}

/// Response for `GET /api/jobs/<id>/preview?format=json&after=<offset>`.
///
/// When `after < 0`, `sections` is `Some(vec)` with all currently resolved sections.
/// When `after >= 0`, `sections` is `None` and only `changes` at indices `>= after` are returned;
/// call [`PreviewResponse::apply_preview_update`] on the held preview state to merge incrementally.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewResponse {
    pub schema_version: u32,
    #[serde(default)]
    pub v: Option<u32>,
    pub date: String,
    pub kind: EditionKind,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub image_revision: Option<String>,
    pub resolved: usize,
    pub planned: usize,
    pub lang: String,
    pub greeting: String,
    #[serde(default)]
    pub opening: String,
    #[serde(default)]
    pub closing: String,
    #[serde(default)]
    pub plan: Vec<PreviewPlanItem>,
    #[serde(default)]
    pub changes: Vec<PreviewChange>,
    #[serde(default)]
    pub sections: Option<Vec<BriefingSection>>,
    pub job: BriefingJob,
    #[serde(default)]
    pub checkin: Option<CheckinState>,
}

impl PreviewResponse {
    /// Returns the resolved sections held in this preview snapshot (empty if none loaded yet).
    pub fn resolved_sections(&self) -> &[BriefingSection] {
        self.sections.as_deref().unwrap_or(&[])
    }

    /// Merges a subsequent full (`after < 0`) or incremental (`after >= 0`) preview response into
    /// this held preview state without losing previously received sections.
    pub fn apply_preview_update(&mut self, update: PreviewResponse) {
        self.schema_version = update.schema_version;
        if update.v.is_some() {
            self.v = update.v;
        }
        self.date = update.date;
        self.kind = update.kind;
        self.revision = update.revision;
        self.image_revision = update.image_revision;
        self.resolved = update.resolved;
        self.planned = update.planned;
        self.lang = update.lang;
        self.greeting = update.greeting;
        self.opening = update.opening;
        self.closing = update.closing;
        self.plan = update.plan;
        self.job = update.job;
        self.checkin = update.checkin;

        if let Some(full_sections) = update.sections {
            self.sections = Some(full_sections);
            self.changes = update.changes;
            return;
        }

        let sections = self.sections.get_or_insert_with(Vec::new);
        for change in &update.changes {
            if let Some(section) = &change.section {
                if let Some(existing) = sections.iter_mut().find(|s| s.index == section.index) {
                    *existing = section.clone();
                } else {
                    sections.push(section.clone());
                }
            } else if change.state != "ready" {
                sections.retain(|s| s.index != change.index);
            }
        }
        sections.sort_by_key(|s| s.index);
        self.changes = update.changes;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_briefing_block_deserializes_gracefully() {
        let json = r#"{"type":"future_widget","foo":42,"nested":{"ok":true}}"#;
        let block: BriefingBlock = serde_json::from_str(json).unwrap();
        assert_eq!(block.block_type(), "future_widget");
        match &block {
            BriefingBlock::Unknown { block_type, raw } => {
                assert_eq!(block_type, "future_widget");
                assert_eq!(raw["foo"], 42);
            }
            other => panic!("expected Unknown, got {other:?}"),
        }
        let roundtrip = serde_json::to_value(&block).unwrap();
        assert_eq!(roundtrip["type"], "future_widget");
        assert_eq!(roundtrip["foo"], 42);
    }

    #[test]
    fn preview_incremental_merge_preserves_initial_sections_and_applies_deltas() {
        let mut initial: PreviewResponse = serde_json::from_str(
            r#"{
                "schema_version": 1,
                "v": 2,
                "date": "2026-10-10",
                "kind": "gm",
                "revision": "rev1",
                "image_revision": null,
                "resolved": 1,
                "planned": 3,
                "lang": "en",
                "greeting": "Preparing...",
                "opening": "",
                "closing": "",
                "plan": [
                    {"index": 0, "number": 1, "id": "section-1", "tag": "weather", "title": "Weather", "state": "ready", "icon": "weather", "scene": "weather"},
                    {"index": 1, "number": 2, "id": "section-2", "tag": "news", "title": "News", "state": "pending", "icon": "news", "scene": "news"},
                    {"index": 2, "number": 3, "id": "section-3", "tag": "tasks", "title": "Tasks", "state": "pending", "icon": "tasks", "scene": "tasks"}
                ],
                "changes": [{"index": 0, "state": "ready"}],
                "sections": [
                    {
                        "index": 0, "number": 1, "id": "section-1", "type": "weather",
                        "title": "Weather", "title_base": "Weather", "icon": "weather",
                        "rank": 1, "layout_hint": "band", "calm": true, "open_count": 0,
                        "open_count_label": "", "note": "",
                        "blocks": [{"type": "p", "text": "Sunny", "sources": []}]
                    }
                ],
                "job": {"id": "0123456789abcdef0123456789abcdef", "state": "running"},
                "checkin": null
            }"#,
        )
        .unwrap();
        assert_eq!(initial.resolved_sections().len(), 1);

        let delta: PreviewResponse = serde_json::from_str(
            r#"{
                "schema_version": 1,
                "v": 2,
                "date": "2026-10-10",
                "kind": "gm",
                "revision": "rev2",
                "image_revision": "123:456",
                "resolved": 3,
                "planned": 3,
                "lang": "en",
                "greeting": "Clear morning",
                "opening": "Good morning!",
                "closing": "Enjoy.",
                "plan": [
                    {"index": 0, "number": 1, "id": "section-1", "tag": "weather", "title": "Weather", "state": "ready", "icon": "weather", "scene": "weather"},
                    {"index": 1, "number": 2, "id": "section-2", "tag": "news", "title": "News", "state": "skipped", "icon": "news", "scene": "news"},
                    {"index": 2, "number": 3, "id": "section-3", "tag": "tasks", "title": "Tasks", "state": "ready", "icon": "tasks", "scene": "tasks"}
                ],
                "changes": [
                    {"index": 1, "state": "skipped"},
                    {
                        "index": 2,
                        "state": "ready",
                        "section": {
                            "index": 2, "number": 3, "id": "section-3", "type": "tasks",
                            "title": "Tasks", "title_base": "Tasks", "icon": "tasks",
                            "rank": 3, "layout_hint": "column", "calm": false, "open_count": 1,
                            "open_count_label": "1 open", "note": "",
                            "blocks": [{"type": "list", "items": ["Ship gm_core"]}]
                        }
                    }
                ],
                "job": {"id": "0123456789abcdef0123456789abcdef", "state": "ready"},
                "checkin": null
            }"#,
        )
        .unwrap();
        assert!(delta.sections.is_none());

        initial.apply_preview_update(delta);
        assert_eq!(initial.resolved, 3);
        assert_eq!(initial.greeting, "Clear morning");
        assert_eq!(initial.resolved_sections().len(), 2);
        assert_eq!(initial.resolved_sections()[0].index, 0);
        assert_eq!(initial.resolved_sections()[1].index, 2);
    }
}
