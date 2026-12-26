//! GoodMorning Rune Briefings View (`gm_briefing`, Issue #504 Phase 3A).
//!
//! Provides a pure, panic-free, composable Rune UI for:
//! - **Morning Briefing (`/gm`)** & **Evening Briefing (`/gn`)**
//! - **Live Progressive Preview** & **Waiting Room** (HTTP 202 queued + streaming sections)
//! - **Evening Check-in Interactive Form** (due verdicts, early/rest-day extras, stale-task tidy-up,
//!   free-text details, and generic `QuestionForm` fallback)
//! - **Read-Only Offline Snapshot (`/offline/gm`, `/offline/gn`)**
//! - **Native Rune Hourly Weather / Rain / AQI Chart** (`weather_chart`)
//! - **All 18 `BriefingBlock` Variants** + forward-compatible `Unknown` fallback (`blocks`)

pub mod blocks;
pub mod checkin;
pub mod state;
pub mod view;
pub mod weather_chart;

pub use state::{
    BriefingAction, BriefingSource, BriefingViewState, CheckinDraft, CheckinStep,
    from_ui_day_scheme, from_ui_locale, from_ui_night_scheme, from_ui_style, resolve_theme,
    to_ui_appearance, to_ui_day_scheme, to_ui_locale, to_ui_night_scheme, to_ui_style, tr, tr_args,
    tr_or,
};
pub use view::{DESKTOP_BREAKPOINT, briefing_view};
