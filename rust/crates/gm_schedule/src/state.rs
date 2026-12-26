//! Schedule view state and action boundary (`gm_schedule::state`).
//!
//! Owns [`ScheduleTickController`] from `gm_core::schedule`, active [`ScheduleMode`], loading /
//! error / 409 conflict notice state, live localized clock state, expanded detail toggles, and a
//! pure action queue ([`ScheduleAction`]) for host shells (Web, Android, or headless tests).

use std::collections::BTreeSet;

use gm_core::appearance::{
    Appearance as CoreAppearance, DayScheme as CoreDayScheme, EditionKind, Locale as CoreLocale,
    NightScheme as CoreNightScheme, StyleKind as CoreStyleKind,
};
use gm_core::i18n::Translator;
use gm_core::schedule::{
    ScheduleMode, ScheduleResponse, ScheduleTask, ScheduleTickController, ScheduleTickRequest,
    ScheduleTickResponse, TickActionError, TickFailureKind, UndoBanner,
};
use gm_ui::theme::{
    DayScheme as UiDayScheme, Locale as UiLocale, NightScheme as UiNightScheme,
    StyleKind as UiStyleKind, Theme,
};

/// Action emitted by the Schedule view to its host shell (transport, router, or Quick Chat).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScheduleAction {
    /// User toggled between Week and Day views via the segmented control.
    SetMode(ScheduleMode),
    /// User clicked Previous or Next navigation with the target week/day offset.
    NavigateOffset(i32),
    /// User clicked Today / This week to jump back to offset 0.
    JumpToday,
    /// User ticked a task or clicked Undo; host must send `POST /api/schedule/tick`.
    SubmitTick(ScheduleTickRequest),
    /// User requested a fresh `GET /api/schedule?format=json` sync.
    Refresh,
    /// User clicked an assistant CTA (e.g. "Add a routine with your secretary").
    OpenQuickChat { prompt: Option<String> },
}

/// Converts a `gm_core` locale into a `gm_ui` locale.
pub const fn to_ui_locale(locale: CoreLocale) -> UiLocale {
    match locale {
        CoreLocale::En => UiLocale::En,
        CoreLocale::ZhCn => UiLocale::Zh,
    }
}

/// Converts a `gm_core` chrome style into a `gm_ui` chrome style.
pub const fn to_ui_style(style: CoreStyleKind) -> UiStyleKind {
    match style {
        CoreStyleKind::Soft => UiStyleKind::Soft,
        CoreStyleKind::Pixel => UiStyleKind::Pixel,
    }
}

/// Converts a `gm_core` Day scheme into a `gm_ui` Day scheme.
pub const fn to_ui_day_scheme(day: CoreDayScheme) -> UiDayScheme {
    match day {
        CoreDayScheme::Classic => UiDayScheme::Classic,
        CoreDayScheme::Warm => UiDayScheme::Warm,
        CoreDayScheme::MorningSky => UiDayScheme::MorningSky,
        CoreDayScheme::FirstLight => UiDayScheme::FirstLight,
        CoreDayScheme::GrassBlock => UiDayScheme::GrassBlock,
        CoreDayScheme::Picnic => UiDayScheme::Picnic,
    }
}

/// Converts a `gm_core` Night scheme into a `gm_ui` Night scheme.
pub const fn to_ui_night_scheme(night: CoreNightScheme) -> UiNightScheme {
    match night {
        CoreNightScheme::Classic => UiNightScheme::Classic,
        CoreNightScheme::Starry => UiNightScheme::Starry,
        CoreNightScheme::CityLights => UiNightScheme::CityLights,
        CoreNightScheme::MidnightViolet => UiNightScheme::MidnightViolet,
        CoreNightScheme::GrassBlock => UiNightScheme::GrassBlock,
        CoreNightScheme::Picnic => UiNightScheme::Picnic,
    }
}

/// Resolves a [`gm_ui::Theme`] from a `gm_core` [`CoreAppearance`] and [`EditionKind`].
pub const fn resolve_theme(appearance: CoreAppearance, edition: EditionKind) -> Theme {
    Theme::resolve(
        to_ui_style(appearance.style),
        to_ui_day_scheme(appearance.day),
        to_ui_night_scheme(appearance.night),
        edition.is_night(),
    )
}

/// Returns the canonical stable identifier for a [`ScheduleTask`], preferring `task_id` over `id`
/// so keyed Rune rows preserve identity across optimistic ticks and refreshes.
pub fn canonical_task_id(task: &ScheduleTask) -> &str {
    task.task_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .unwrap_or(&task.id)
}

/// Returns `true` if `date` (`YYYY-MM-DD`) falls on Saturday or Sunday using Sakamoto's algorithm.
/// Returns `false` safely on malformed inputs without panicking.
pub fn is_weekend_iso(date: &str) -> bool {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(mut year) = date[0..4].parse::<i32>() else {
        return false;
    };
    let Ok(month) = date[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = date[8..10].parse::<i32>() else {
        return false;
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    if month < 3 {
        year -= 1;
    }
    // 0 = Sunday, 1 = Monday, ..., 6 = Saturday
    let dow = (year + year / 4 - year / 100 + year / 400 + OFFSETS[(month - 1) as usize] + day)
        .rem_euclid(7);
    dow == 0 || dow == 6
}

/// State container for the Schedule Week & Day Rune view.
#[derive(Debug, Clone)]
pub struct ScheduleViewState {
    pub schedule: Option<ScheduleResponse>,
    pub tick_controller: ScheduleTickController,
    pub mode: ScheduleMode,
    pub locale: CoreLocale,
    pub appearance: CoreAppearance,
    pub loading: bool,
    pub refreshing: bool,
    pub error: Option<String>,
    pub conflict_notice: Option<String>,
    pub clock_display: String,
    pub clock_theme: EditionKind,
    pub expanded_events: BTreeSet<String>,
    pub earlier_events_open: bool,
    pub done_section_open: bool,
    pub details_panel_open: bool,
    pending_actions: Vec<ScheduleAction>,
    retry_seq: u64,
}

impl Default for ScheduleViewState {
    fn default() -> Self {
        Self::new(None, CoreLocale::En, CoreAppearance::default())
    }
}

impl ScheduleViewState {
    /// Creates a new [`ScheduleViewState`] with optional initial schedule data, locale, and
    /// appearance settings.
    pub fn new(
        schedule: Option<ScheduleResponse>,
        locale: CoreLocale,
        appearance: CoreAppearance,
    ) -> Self {
        let mode = schedule.as_ref().map_or(ScheduleMode::Week, |s| s.mode);
        let clock_theme = schedule.as_ref().map_or(EditionKind::Gm, |s| s.theme);
        let clock_display = schedule
            .as_ref()
            .and_then(|s| s.checked.clone())
            .unwrap_or_default();
        Self {
            schedule,
            tick_controller: ScheduleTickController::new(),
            mode,
            locale,
            appearance,
            loading: false,
            refreshing: false,
            error: None,
            conflict_notice: None,
            clock_display,
            clock_theme,
            expanded_events: BTreeSet::new(),
            earlier_events_open: false,
            done_section_open: false,
            details_panel_open: false,
            pending_actions: Vec::new(),
            retry_seq: 1,
        }
    }

    /// Convenience constructor starting from a loaded [`ScheduleResponse`].
    pub fn from_schedule(schedule: ScheduleResponse) -> Self {
        Self::new(Some(schedule), CoreLocale::En, CoreAppearance::default())
    }

    /// Resolves the active [`gm_ui::Theme`] for the current `appearance` and `clock_theme`.
    pub fn theme(&self) -> Theme {
        resolve_theme(self.appearance, self.clock_theme)
    }

    /// Replaces the loaded [`ScheduleResponse`], clearing loading/error/conflict flags and
    /// syncing `mode`, `clock_theme`, and `clock_display` (when `checked` is provided).
    pub fn set_schedule(&mut self, schedule: ScheduleResponse) {
        self.mode = schedule.mode;
        self.clock_theme = schedule.theme;
        if let Some(checked) = schedule.checked.as_deref()
            && !checked.is_empty()
        {
            self.clock_display = checked.to_string();
        }
        self.schedule = Some(schedule);
        self.loading = false;
        self.refreshing = false;
        self.error = None;
        self.conflict_notice = None;
        self.tick_controller.mark_refreshed();
    }

    /// Updates the live localized clock string and Day/Night theme indicator.
    pub fn set_clock(&mut self, display: impl Into<String>, theme: EditionKind) {
        self.clock_display = display.into();
        self.clock_theme = theme;
    }

    /// Updates the display locale.
    pub fn set_locale(&mut self, locale: CoreLocale) {
        self.locale = locale;
    }

    /// Updates the GoodMorning appearance (Soft/Pixel + Day/Night schemes).
    pub fn set_appearance(&mut self, appearance: CoreAppearance) {
        self.appearance = appearance;
    }

    /// Sets initial skeleton loading state.
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    /// Sets background refresh state.
    pub fn set_refreshing(&mut self, refreshing: bool) {
        self.refreshing = refreshing;
    }

    /// Sets or clears a general non-conflict error notice.
    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    /// Returns queued actions without removing them.
    pub fn pending_actions(&self) -> &[ScheduleAction] {
        &self.pending_actions
    }

    /// Drains all queued [`ScheduleAction`] values emitted since the last call.
    pub fn drain_actions(&mut self) -> Vec<ScheduleAction> {
        std::mem::take(&mut self.pending_actions)
    }

    /// Active Undo banner from the underlying [`ScheduleTickController`], if any.
    pub fn undo_banner(&self) -> Option<&UndoBanner> {
        self.tick_controller.undo_banner()
    }

    /// Returns `true` when the underlying tick controller recommends re-fetching `/api/schedule`.
    pub fn needs_refresh(&self) -> bool {
        self.tick_controller.needs_refresh()
    }

    /// Localized label for the Previous navigation button (`"Previous week"` / `"Previous day"`).
    pub fn previous_nav_label(&self) -> String {
        let tr = Translator::embedded();
        match self.mode {
            ScheduleMode::Week => tr.t(self.locale, "Previous week"),
            ScheduleMode::Day => tr.t(self.locale, "Previous day"),
        }
    }

    /// Localized label for the Today / This week navigation button.
    pub fn today_nav_label(&self) -> String {
        let tr = Translator::embedded();
        match self.mode {
            ScheduleMode::Week => tr.t(self.locale, "This week"),
            ScheduleMode::Day => tr.t(self.locale, "Today"),
        }
    }

    /// Localized label for the Next navigation button (`"Next week"` / `"Next day"`).
    pub fn next_nav_label(&self) -> String {
        let tr = Translator::embedded();
        match self.mode {
            ScheduleMode::Week => tr.t(self.locale, "Next week"),
            ScheduleMode::Day => tr.t(self.locale, "Next day"),
        }
    }

    /// Handles mode selection from the Week/Day [`gm_ui::widgets::SegmentedControl`].
    pub fn on_mode_selected(&mut self, mode: ScheduleMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.earlier_events_open = false;
        self.done_section_open = false;
        self.pending_actions.push(ScheduleAction::SetMode(mode));
    }

    /// Emits [`ScheduleAction::NavigateOffset`] for the previous week/day if enabled.
    pub fn on_navigate_previous(&mut self) {
        if let Some(prev) = self
            .schedule
            .as_ref()
            .and_then(|s| s.navigation)
            .and_then(|n| n.prev_offset)
        {
            self.earlier_events_open = false;
            self.done_section_open = false;
            self.pending_actions
                .push(ScheduleAction::NavigateOffset(prev));
        }
    }

    /// Emits [`ScheduleAction::NavigateOffset`] for the next week/day if enabled.
    pub fn on_navigate_next(&mut self) {
        if let Some(next) = self
            .schedule
            .as_ref()
            .and_then(|s| s.navigation)
            .and_then(|n| n.next_offset)
        {
            self.earlier_events_open = false;
            self.done_section_open = false;
            self.pending_actions
                .push(ScheduleAction::NavigateOffset(next));
        }
    }

    /// Emits [`ScheduleAction::JumpToday`] to return to the current week or day.
    pub fn on_jump_today(&mut self) {
        self.earlier_events_open = false;
        self.done_section_open = false;
        self.pending_actions.push(ScheduleAction::JumpToday);
    }

    /// Marks refreshing and emits [`ScheduleAction::Refresh`].
    pub fn on_refresh_clicked(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.pending_actions.push(ScheduleAction::Refresh);
    }

    /// Emits [`ScheduleAction::OpenQuickChat`] with an optional prefill prompt.
    pub fn on_open_quick_chat(&mut self, prompt: Option<String>) {
        self.pending_actions
            .push(ScheduleAction::OpenQuickChat { prompt });
    }

    /// Generates a deterministic, valid `16..=64` ASCII `[A-Za-z0-9_-]` retry key for
    /// `POST /api/schedule/tick`.
    fn next_retry_key(&mut self, prefix: &str) -> String {
        let seq = self.retry_seq;
        self.retry_seq = self.retry_seq.wrapping_add(1).max(1);
        format!("gm_{prefix}_{seq:016x}")
    }

    /// Applies an immediate optimistic tick through [`ScheduleTickController::begin_tick`] and
    /// emits [`ScheduleAction::SubmitTick`].
    pub fn on_tick_clicked(
        &mut self,
        date: &str,
        id: &str,
    ) -> Result<ScheduleTickRequest, TickActionError> {
        let retry_key = self.next_retry_key("tick");
        let Some(schedule) = self.schedule.as_mut() else {
            return Err(TickActionError::TaskNotFound);
        };
        let req = self
            .tick_controller
            .begin_tick(schedule, date, id, retry_key)?;
        self.conflict_notice = None;
        self.error = None;
        self.pending_actions
            .push(ScheduleAction::SubmitTick(req.clone()));
        Ok(req)
    }

    /// Reverts the active Undo record through [`ScheduleTickController::begin_undo`], restoring
    /// original task status (`"partial"`, `"blocked"`, `"open"`), and emits the reverse
    /// [`ScheduleAction::SubmitTick`].
    pub fn on_undo_clicked(&mut self) -> Result<ScheduleTickRequest, TickActionError> {
        let retry_key = self.next_retry_key("undo");
        let Some(schedule) = self.schedule.as_mut() else {
            return Err(TickActionError::NothingToUndo);
        };
        let req = self.tick_controller.begin_undo(schedule, retry_key)?;
        self.conflict_notice = None;
        self.error = None;
        self.pending_actions
            .push(ScheduleAction::SubmitTick(req.clone()));
        Ok(req)
    }

    /// Dismisses the active Undo toast banner.
    pub fn on_dismiss_undo(&mut self) {
        self.tick_controller.dismiss_undo();
    }

    /// Commits a server confirmation response from `POST /api/schedule/tick`.
    pub fn apply_tick_confirmed(&mut self, response: &ScheduleTickResponse) {
        if let Some(schedule) = self.schedule.as_mut() {
            self.tick_controller.confirm_tick(schedule, response);
        }
        self.conflict_notice = None;
        self.error = None;
    }

    /// Rolls back an in-flight tick on HTTP 409 conflict and sets a localized non-blocking
    /// conflict notice with a Refresh action.
    pub fn apply_tick_conflict(&mut self, date: &str, id: &str) {
        if let Some(schedule) = self.schedule.as_mut() {
            self.tick_controller
                .fail_tick(schedule, date, id, TickFailureKind::Conflict);
        }
        let tr = Translator::embedded();
        self.conflict_notice = Some(tr.t(
            self.locale,
            "Couldn’t save — this task changed since the page loaded. Refresh and try again.",
        ));
    }

    /// Rolls back an in-flight tick on a generic/transient failure and sets a localized notice.
    pub fn apply_tick_failed(&mut self, date: &str, id: &str, message: Option<String>) {
        if let Some(schedule) = self.schedule.as_mut() {
            self.tick_controller
                .fail_tick(schedule, date, id, TickFailureKind::Transient);
        }
        let tr = Translator::embedded();
        self.error = Some(message.unwrap_or_else(|| {
            tr.t(
                self.locale,
                "Couldn’t save. Check your connection and try again.",
            )
        }));
    }

    /// Dismisses the active 409 conflict notice.
    pub fn dismiss_conflict(&mut self) {
        self.conflict_notice = None;
    }

    /// Dismisses the active transient error notice.
    pub fn dismiss_error(&mut self) {
        self.error = None;
    }

    /// Toggles expanded detail disclosure for a specific event on `date`.
    pub fn toggle_event_expanded(&mut self, date: &str, event_id: &str) {
        let key = format!("{date}:{event_id}");
        if !self.expanded_events.remove(&key) {
            self.expanded_events.insert(key);
        }
    }

    /// Returns whether an event's detail drawer is currently expanded.
    pub fn is_event_expanded(&self, date: &str, event_id: &str) -> bool {
        self.expanded_events.contains(&format!("{date}:{event_id}"))
    }

    /// Toggles the "Earlier today" ended events section in Day view.
    pub fn toggle_earlier_events(&mut self) {
        self.earlier_events_open = !self.earlier_events_open;
    }

    /// Toggles the folded "Done · N" section in Day view when all tasks are completed.
    pub fn toggle_done_section(&mut self) {
        self.done_section_open = !self.done_section_open;
    }

    /// Toggles the schedule details info summary strip.
    pub fn toggle_details_panel(&mut self) {
        self.details_panel_open = !self.details_panel_open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::schedule::{
        ScheduleDateLabels, ScheduleDay, ScheduleNavigation, SchedulePlanError, ScheduleTotals,
    };

    fn sample_day_schedule() -> ScheduleResponse {
        ScheduleResponse {
            schema_version: 1,
            ready: true,
            mode: ScheduleMode::Day,
            offset: 0,
            week: 0,
            today: Some("2026-10-10".to_string()),
            start: Some("2026-10-10".to_string()),
            end: Some("2026-10-10".to_string()),
            timezone: Some("Europe/London".to_string()),
            theme: EditionKind::Gm,
            checked: Some("10:30".to_string()),
            revision: Some("rev-1".to_string()),
            heading: Some("Saturday, October 10".to_string()),
            range_label: Some("Oct 10–10".to_string()),
            relative_label: Some("Today".to_string()),
            navigation: Some(ScheduleNavigation {
                prev_offset: Some(-1),
                next_offset: Some(1),
                min_offset: -21,
                max_offset: 21,
            }),
            warnings: vec![],
            calendar_error: false,
            unlisted_holidays: vec![],
            totals: ScheduleTotals {
                events: 0,
                tasks: 1,
                done: 0,
            },
            days: vec![ScheduleDay {
                date: "2026-10-10".to_string(),
                is_today: true,
                is_past: false,
                is_future: false,
                labels: ScheduleDateLabels::default(),
                plan_error: SchedulePlanError::None,
                holidays: vec![],
                events: vec![],
                tasks: vec![ScheduleTask {
                    id: "oc_1".to_string(),
                    task_id: Some("task_1".to_string()),
                    revision: Some(2),
                    title: "Review schedule".to_string(),
                    status: "partial".to_string(),
                    done: false,
                    tickable: true,
                    kind: "todo".to_string(),
                    icon: "project".to_string(),
                    icon_hint: "Project step".to_string(),
                    category: Some("day".to_string()),
                    section: "flexible".to_string(),
                    optional: false,
                    project: "GoodMorning".to_string(),
                    cadence: String::new(),
                    time_of_day: "morning".to_string(),
                    time_label: "In the morning".to_string(),
                    timezone: Some("Europe/London".to_string()),
                    when: None,
                    trigger_label: String::new(),
                    due_date: None,
                    due_at: None,
                    due_soft: false,
                    due_label: String::new(),
                    marker: None,
                    closed: false,
                    detail: String::new(),
                    report_detail: String::new(),
                }],
            }],
        }
    }

    #[test]
    fn weekend_detection_is_accurate_and_panic_free() {
        assert!(!is_weekend_iso("2026-10-05")); // Monday
        assert!(!is_weekend_iso("2026-10-09")); // Friday
        assert!(is_weekend_iso("2026-10-10")); // Saturday
        assert!(is_weekend_iso("2026-10-11")); // Sunday
        assert!(!is_weekend_iso("2024-02-29")); // Thursday (leap day)
        assert!(!is_weekend_iso(""));
        assert!(!is_weekend_iso("not-a-date"));
        assert!(!is_weekend_iso("2026-99-99"));
    }

    #[test]
    fn optimistic_tick_undo_preserves_partial_status_and_conflict_rolls_back() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());

        // 1. Optimistic tick
        let req = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert_eq!(req.id, "task_1");
        assert!(req.done);
        assert_eq!(req.revision, 2);
        assert!(st.schedule.as_ref().unwrap().days[0].tasks[0].done);
        assert_eq!(st.drain_actions(), vec![ScheduleAction::SubmitTick(req)]);

        // 2. Confirm -> Undo banner appears
        st.apply_tick_confirmed(&ScheduleTickResponse {
            saved: true,
            id: "task_1".to_string(),
            date: "2026-10-10".to_string(),
            done: true,
            revision: 3,
        });
        let undo = st.undo_banner().expect("undo banner active");
        assert_eq!(undo.original_status, "partial");
        assert_eq!(undo.revision, 3);

        // 3. Undo -> restores original "partial" status and emits reverse tick
        let undo_req = st.on_undo_clicked().unwrap();
        assert!(!undo_req.done);
        assert_eq!(undo_req.revision, 3);
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert!(!task.done);
        assert_eq!(task.status, "partial");
        assert_eq!(
            st.drain_actions(),
            vec![ScheduleAction::SubmitTick(undo_req)]
        );

        // Confirm undo
        st.apply_tick_confirmed(&ScheduleTickResponse {
            saved: true,
            id: "task_1".to_string(),
            date: "2026-10-10".to_string(),
            done: false,
            revision: 4,
        });
        assert!(st.undo_banner().is_none());
        assert!(st.needs_refresh());

        // 4. Another tick -> 409 conflict rolls back to partial and shows conflict notice
        let _ = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert!(st.schedule.as_ref().unwrap().days[0].tasks[0].done);
        st.apply_tick_conflict("2026-10-10", "task_1");
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert!(!task.done);
        assert_eq!(task.status, "partial");
        assert!(st.conflict_notice.is_some());
    }

    #[test]
    fn navigation_mode_and_quick_chat_actions_queue_cleanly() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());
        st.on_mode_selected(ScheduleMode::Week);
        st.on_navigate_previous();
        st.on_jump_today();
        st.on_navigate_next();
        st.on_refresh_clicked();
        st.on_open_quick_chat(Some("Add a daily routine: ".to_string()));

        assert_eq!(
            st.drain_actions(),
            vec![
                ScheduleAction::SetMode(ScheduleMode::Week),
                ScheduleAction::NavigateOffset(-1),
                ScheduleAction::JumpToday,
                ScheduleAction::NavigateOffset(1),
                ScheduleAction::Refresh,
                ScheduleAction::OpenQuickChat {
                    prompt: Some("Add a daily routine: ".to_string()),
                },
            ]
        );
    }
}
