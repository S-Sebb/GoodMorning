//! GoodMorning Schedule Week & Day Rune view (`gm_schedule`, Issue #504 Phase 3B).
//!
//! Renders `/schedule` (both Week and Day modes) from typed [`gm_core::schedule::ScheduleResponse`]
//! payloads using [`gm_ui`]'s Soft & Pixel theme system, tactile controls, spring row reordering,
//! and optimistic task ticks + Undo + 409 conflict rollback backed directly by
//! [`gm_core::schedule::ScheduleTickController`].

pub mod state;
pub mod view;

pub use state::{
    ScheduleAction, ScheduleViewState, canonical_task_id, is_weekend_iso, resolve_theme,
    to_ui_day_scheme, to_ui_locale, to_ui_night_scheme, to_ui_style,
};
pub use view::{schedule_view, schedule_view_with_chrome, view};
