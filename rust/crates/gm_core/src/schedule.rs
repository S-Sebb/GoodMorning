//! Schedule Week & Day JSON models (`GET /api/schedule`, `POST /api/schedule/tick`)
//! plus a pure-Rust optimistic tick + undo + 409 conflict state machine.

use crate::appearance::EditionKind;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// Schedule view mode (`"week"` or `"day"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleMode {
    #[default]
    Week,
    Day,
}

impl ScheduleMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            ScheduleMode::Week => "week",
            ScheduleMode::Day => "day",
        }
    }
}

/// Day-level plan error indicator (`false`, `true`, or `"tasks"` in `schedule.py`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SchedulePlanError {
    #[default]
    None,
    DailyPlan,
    Tasks,
    Other(String),
}

impl SchedulePlanError {
    pub fn is_error(&self) -> bool {
        !matches!(self, SchedulePlanError::None)
    }
}

impl<'de> Deserialize<'de> for SchedulePlanError {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::Bool(false) | serde_json::Value::Null => Ok(SchedulePlanError::None),
            serde_json::Value::Bool(true) => Ok(SchedulePlanError::DailyPlan),
            serde_json::Value::String(s) if s == "tasks" => Ok(SchedulePlanError::Tasks),
            serde_json::Value::String(s) if s.is_empty() => Ok(SchedulePlanError::None),
            serde_json::Value::String(s) => Ok(SchedulePlanError::Other(s)),
            other => Ok(SchedulePlanError::Other(other.to_string())),
        }
    }
}

impl Serialize for SchedulePlanError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            SchedulePlanError::None => serializer.serialize_bool(false),
            SchedulePlanError::DailyPlan => serializer.serialize_bool(true),
            SchedulePlanError::Tasks => serializer.serialize_str("tasks"),
            SchedulePlanError::Other(s) => serializer.serialize_str(s),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScheduleDateLabels {
    pub day: String,
    pub weekday: String,
    pub month: String,
    pub short: String,
    pub dated: String,
    pub full: String,
    pub weekday_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleHoliday {
    pub kind: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleEvent {
    pub id: String,
    pub title: String,
    pub unknown_time: bool,
    pub all_day: bool,
    pub tbc: bool,
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub start_label: String,
    #[serde(default)]
    pub end: String,
    #[serde(default)]
    pub end_label: String,
    #[serde(default)]
    pub starts_at: Option<String>,
    #[serde(default)]
    pub ends_at: Option<String>,
    #[serde(default)]
    pub continues: bool,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub overlaps: Vec<String>,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TaskWhen {
    #[serde(default)]
    pub morning_before: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleTask {
    pub id: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub revision: Option<i64>,
    pub title: String,
    pub status: String,
    pub done: bool,
    pub tickable: bool,
    pub kind: String,
    pub icon: String,
    #[serde(default)]
    pub icon_hint: String,
    #[serde(default)]
    pub category: Option<String>,
    pub section: String,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub cadence: String,
    #[serde(default)]
    pub time_of_day: String,
    #[serde(default)]
    pub time_label: String,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub when: Option<TaskWhen>,
    #[serde(default)]
    pub trigger_label: String,
    #[serde(default)]
    pub due_date: Option<String>,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub due_soft: bool,
    #[serde(default)]
    pub due_label: String,
    #[serde(default)]
    pub marker: Option<String>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub report_detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDay {
    pub date: String,
    pub is_today: bool,
    pub is_past: bool,
    pub is_future: bool,
    pub labels: ScheduleDateLabels,
    #[serde(default)]
    pub plan_error: SchedulePlanError,
    #[serde(default)]
    pub holidays: Vec<ScheduleHoliday>,
    #[serde(default)]
    pub events: Vec<ScheduleEvent>,
    #[serde(default)]
    pub tasks: Vec<ScheduleTask>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScheduleNavigation {
    #[serde(default)]
    pub prev_offset: Option<i32>,
    #[serde(default)]
    pub next_offset: Option<i32>,
    pub min_offset: i32,
    pub max_offset: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlistedHoliday {
    pub year: i32,
    pub regions: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScheduleTotals {
    pub events: usize,
    pub tasks: usize,
    pub done: usize,
}

/// Response for `GET /api/schedule?format=json` (both `Week` and `Day` views).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleResponse {
    pub schema_version: u32,
    pub ready: bool,
    pub mode: ScheduleMode,
    pub offset: i32,
    pub week: i32,
    #[serde(default)]
    pub today: Option<String>,
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    pub theme: EditionKind,
    #[serde(default)]
    pub checked: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub heading: Option<String>,
    #[serde(default)]
    pub range_label: Option<String>,
    #[serde(default)]
    pub relative_label: Option<String>,
    #[serde(default)]
    pub navigation: Option<ScheduleNavigation>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub calendar_error: bool,
    #[serde(default)]
    pub unlisted_holidays: Vec<UnlistedHoliday>,
    pub totals: ScheduleTotals,
    #[serde(default)]
    pub days: Vec<ScheduleDay>,
}

impl ScheduleResponse {
    /// Recomputes `totals.done` from current day tasks.
    pub fn recount_done(&mut self) {
        self.totals.done = self
            .days
            .iter()
            .flat_map(|d| d.tasks.iter())
            .filter(|t| t.done)
            .count();
    }

    /// Finds a mutable task by `(date, task.id)` or `(date, task.task_id)`.
    pub fn find_task_mut(&mut self, date: &str, id: &str) -> Option<&mut ScheduleTask> {
        self.days.iter_mut().find(|d| d.date == date).and_then(|d| {
            d.tasks
                .iter_mut()
                .find(|t| t.id == id || t.task_id.as_deref() == Some(id))
        })
    }
}

/// Request body for `POST /api/schedule/tick` (`schedule.py::tick`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleTickRequest {
    pub id: String,
    pub date: String,
    pub revision: i64,
    pub done: bool,
    pub key: String,
}

/// Response body for `POST /api/schedule/tick`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleTickResponse {
    pub saved: bool,
    pub id: String,
    pub date: String,
    pub done: bool,
    pub revision: i64,
}

// ---------------------------------------------------------------------------
// Optimistic tick + Undo + 409 Conflict state machine
// ---------------------------------------------------------------------------

/// Validation / transition error for [`ScheduleTickController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickActionError {
    TaskNotFound,
    NotTickable,
    MissingRevision,
    AlreadyInFlight,
    InvalidRetryKey,
    NothingToUndo,
}

impl fmt::Display for TickActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TickActionError::TaskNotFound => f.write_str("Task not found on that day"),
            TickActionError::NotTickable => f.write_str("Task is not tickable"),
            TickActionError::MissingRevision => f.write_str("Task has no revision"),
            TickActionError::AlreadyInFlight => f.write_str("Tick already in flight"),
            TickActionError::InvalidRetryKey => {
                f.write_str("Retry key must be 16..=64 ASCII [A-Za-z0-9_-] characters")
            }
            TickActionError::NothingToUndo => f.write_str("No recent tick available to undo"),
        }
    }
}

impl std::error::Error for TickActionError {}

/// Outcome category after a tick network call fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickFailureKind {
    /// Server returned HTTP 409 (task changed since page loaded); caller should refresh schedule.
    Conflict,
    /// Transient network or non-conflict server failure.
    Transient,
}

/// Snapshot kept while an optimistic tick or undo request is in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingTick {
    title: String,
    previous_done: bool,
    previous_status: String,
    previous_revision: i64,
    /// Target status to apply once confirmed (preserves `"partial"`, `"blocked"`, etc. on undo).
    target_status: String,
    /// Set when this in-flight request is an undo of a specific [`UndoBanner`] revision.
    undone_banner_revision: Option<i64>,
}

/// Active undo banner state shown after a tick succeeds (matching `assets/web/schedule.js`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoBanner {
    pub id: String,
    pub date: String,
    pub title: String,
    pub done: bool,
    pub revision: i64,
    /// Original task status before the tick (e.g., `"partial"`, `"blocked"`, `"open"`), restored
    /// when the user clicks Undo.
    pub original_status: String,
}

/// Validates a schedule tick retry key (`[A-Za-z0-9_-]{16,64}`).
pub fn is_valid_retry_key(key: &str) -> bool {
    (16..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Pure-Rust state machine managing optimistic schedule task ticks, undo banners, and 409
/// conflict rollback + refresh signaling.
#[derive(Debug, Clone, Default)]
pub struct ScheduleTickController {
    pending: BTreeMap<String, BTreeMap<String, PendingTick>>,
    undo: Option<UndoBanner>,
    last_failure: Option<TickFailureKind>,
    needs_refresh: bool,
}

impl ScheduleTickController {
    pub fn new() -> Self {
        Self::default()
    }

    fn insert_pending(&mut self, date: String, id: String, tick: PendingTick) {
        self.pending.entry(date).or_default().insert(id, tick);
    }

    fn remove_pending(&mut self, date: &str, id: &str) -> Option<PendingTick> {
        let by_id = self.pending.get_mut(date)?;
        let removed = by_id.remove(id);
        if by_id.is_empty() {
            self.pending.remove(date);
        }
        removed
    }

    /// Returns `true` if a tick request is currently in flight for `(date, id)`.
    pub fn is_pending(&self, date: &str, id: &str) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        self.pending
            .get(date)
            .is_some_and(|by_id| by_id.contains_key(id))
    }

    /// Releases an in-flight pending lock for `(date, id)` without mutating the schedule or
    /// undo banner (used when a newer schedule refresh supersedes an older tick request).
    pub fn release_pending(&mut self, date: &str, id: &str) -> bool {
        self.remove_pending(date, id).is_some()
    }

    /// Reconciles the Undo banner and `needs_refresh` flag when a superseded tick confirmation
    /// arrives after a newer schedule refresh, without mutating the refreshed schedule or any
    /// unrelated pending lock.
    pub fn confirm_superseded_tick(
        &mut self,
        response: &ScheduleTickResponse,
        title: String,
        previous_status: String,
        undone_banner_revision: Option<i64>,
    ) {
        self.last_failure = None;
        if let Some(undone_rev) = undone_banner_revision {
            let matches_active = self.undo.as_ref().is_some_and(|active| {
                active.id == response.id
                    && active.date == response.date
                    && active.revision == undone_rev
            });
            if matches_active {
                self.undo = None;
                self.needs_refresh = true;
            }
        } else {
            self.undo = Some(UndoBanner {
                id: response.id.clone(),
                date: response.date.clone(),
                title,
                done: response.done,
                revision: response.revision,
                original_status: previous_status,
            });
        }
    }

    /// Records a superseded tick failure without rolling back the refreshed schedule or touching
    /// any newer pending lock, clearing the Undo banner only if it matches `(date, id)`.
    pub fn fail_superseded_tick(&mut self, date: &str, id: &str, failure: TickFailureKind) {
        let cleared_undo = if self
            .undo
            .as_ref()
            .is_some_and(|active| active.date == date && active.id == id)
        {
            self.undo = None;
            true
        } else {
            false
        };
        self.last_failure = Some(failure);
        if failure == TickFailureKind::Conflict || cleared_undo {
            self.needs_refresh = true;
        }
    }

    /// Active undo banner, if any.
    pub fn undo_banner(&self) -> Option<&UndoBanner> {
        self.undo.as_ref()
    }

    /// Last tick failure kind, if any.
    pub fn last_failure(&self) -> Option<TickFailureKind> {
        self.last_failure
    }

    /// True after a 409 conflict or dismissed/completed undo when the schedule should re-sync.
    pub fn needs_refresh(&self) -> bool {
        self.needs_refresh
    }

    /// Clears the `needs_refresh` flag once the caller has reloaded the schedule.
    pub fn mark_refreshed(&mut self) {
        self.needs_refresh = false;
    }

    /// Dismisses the active undo banner (e.g. after timeout) and marks the schedule ready to settle.
    pub fn dismiss_undo(&mut self) {
        if self.undo.take().is_some() {
            self.needs_refresh = true;
        }
    }

    /// Optimistically flips `task.done` on `schedule` and returns the [`ScheduleTickRequest`] to send.
    pub fn begin_tick(
        &mut self,
        schedule: &mut ScheduleResponse,
        date: &str,
        id: &str,
        retry_key: impl Into<String>,
    ) -> Result<ScheduleTickRequest, TickActionError> {
        let key = retry_key.into();
        if !is_valid_retry_key(&key) {
            return Err(TickActionError::InvalidRetryKey);
        }
        let task = schedule
            .find_task_mut(date, id)
            .ok_or(TickActionError::TaskNotFound)?;
        if !task.tickable {
            return Err(TickActionError::NotTickable);
        }
        let revision = task.revision.ok_or(TickActionError::MissingRevision)?;
        let previous_done = task.done;
        let previous_status = task.status.clone();
        let target_done = !previous_done;
        // `POST /api/schedule/tick` expects `task_id` (not the occurrence `id`), falling back to
        // `task.id` whenever `task_id` is absent or empty.
        let tick_id = task
            .task_id
            .clone()
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| task.id.clone());
        if self.is_pending(date, &tick_id) {
            return Err(TickActionError::AlreadyInFlight);
        }
        let title = task.title.clone();

        let target_status = if target_done {
            "done".to_string()
        } else if previous_status == "done" {
            "open".to_string()
        } else {
            previous_status.clone()
        };

        // Optimistically flip immediately.
        task.done = target_done;
        task.status = target_status.clone();
        schedule.recount_done();

        self.last_failure = None;
        self.insert_pending(
            date.to_string(),
            tick_id.clone(),
            PendingTick {
                title,
                previous_done,
                previous_status,
                previous_revision: revision,
                target_status,
                undone_banner_revision: None,
            },
        );

        Ok(ScheduleTickRequest {
            id: tick_id,
            date: date.to_string(),
            revision,
            done: target_done,
            key,
        })
    }

    /// Optimistically reverts the most recently confirmed tick via its updated `revision`.
    pub fn begin_undo(
        &mut self,
        schedule: &mut ScheduleResponse,
        retry_key: impl Into<String>,
    ) -> Result<ScheduleTickRequest, TickActionError> {
        let key = retry_key.into();
        if !is_valid_retry_key(&key) {
            return Err(TickActionError::InvalidRetryKey);
        }
        let banner = self.undo.clone().ok_or(TickActionError::NothingToUndo)?;
        if self.is_pending(&banner.date, &banner.id) {
            return Err(TickActionError::AlreadyInFlight);
        }
        let target_done = !banner.done;
        let restored_status = if target_done {
            "done".to_string()
        } else if banner.original_status == "done" || banner.original_status.is_empty() {
            "open".to_string()
        } else {
            banner.original_status.clone()
        };
        let (previous_done, previous_status, previous_revision) =
            if let Some(task) = schedule.find_task_mut(&banner.date, &banner.id) {
                let prev_done = task.done;
                let prev_status = task.status.clone();
                let prev_rev = task.revision.unwrap_or(banner.revision);
                task.done = target_done;
                task.status = restored_status.clone();
                schedule.recount_done();
                (prev_done, prev_status, prev_rev)
            } else {
                (
                    banner.done,
                    if banner.done { "done" } else { "open" }.to_string(),
                    banner.revision,
                )
            };

        self.last_failure = None;
        self.insert_pending(
            banner.date.clone(),
            banner.id.clone(),
            PendingTick {
                title: banner.title,
                previous_done,
                previous_status,
                previous_revision,
                target_status: restored_status,
                undone_banner_revision: Some(banner.revision),
            },
        );

        Ok(ScheduleTickRequest {
            id: banner.id,
            date: banner.date,
            revision: banner.revision,
            done: target_done,
            key,
        })
    }

    /// Commits a successful `POST /api/schedule/tick` response into `schedule`.
    pub fn confirm_tick(
        &mut self,
        schedule: &mut ScheduleResponse,
        response: &ScheduleTickResponse,
    ) {
        let pending = self.remove_pending(&response.date, &response.id);
        let mut title = pending
            .as_ref()
            .map(|p| p.title.clone())
            .unwrap_or_default();

        if let Some(task) = schedule.find_task_mut(&response.date, &response.id) {
            task.done = response.done;
            task.revision = Some(response.revision);
            task.status = if let Some(p) = pending.as_ref() {
                if response.done {
                    "done".to_string()
                } else if p.target_status == "done" {
                    if p.previous_status != "done" && !p.previous_status.is_empty() {
                        p.previous_status.clone()
                    } else {
                        "open".to_string()
                    }
                } else {
                    p.target_status.clone()
                }
            } else if response.done {
                "done".to_string()
            } else if task.status == "done" {
                "open".to_string()
            } else {
                task.status.clone()
            };
            if title.is_empty() {
                title = task.title.clone();
            }
            schedule.recount_done();
        }

        self.last_failure = None;
        if let Some(undone_rev) = pending.as_ref().and_then(|p| p.undone_banner_revision) {
            // Only clear the active Undo banner and trigger refresh if it still represents the
            // exact undone tick (matching `assets/web/schedule.js::closeNotice(own)`).
            let matches_active = self.undo.as_ref().is_some_and(|active| {
                active.id == response.id
                    && active.date == response.date
                    && active.revision == undone_rev
            });
            if matches_active {
                self.undo = None;
                self.needs_refresh = true;
            }
        } else {
            let original_status = pending
                .map(|p| p.previous_status)
                .unwrap_or_else(|| if response.done { "open" } else { "done" }.to_string());
            self.undo = Some(UndoBanner {
                id: response.id.clone(),
                date: response.date.clone(),
                title,
                done: response.done,
                revision: response.revision,
                original_status,
            });
        }
    }

    /// Rolls back an in-flight optimistic tick after an error (such as HTTP 409 conflict or
    /// network failure) and clears the active undo banner only when it matches `(date, id)`.
    pub fn fail_tick(
        &mut self,
        schedule: &mut ScheduleResponse,
        date: &str,
        id: &str,
        failure: TickFailureKind,
    ) {
        if let Some(pending) = self.remove_pending(date, id)
            && let Some(task) = schedule.find_task_mut(date, id)
        {
            task.done = pending.previous_done;
            task.status = pending.previous_status;
            task.revision = Some(pending.previous_revision);
            schedule.recount_done();
        }
        let cleared_undo = if self
            .undo
            .as_ref()
            .is_some_and(|active| active.date == date && active.id == id)
        {
            self.undo = None;
            true
        } else {
            false
        };
        self.last_failure = Some(failure);
        if failure == TickFailureKind::Conflict || cleared_undo {
            self.needs_refresh = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_schedule() -> ScheduleResponse {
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
            checked: Some("09:00".to_string()),
            revision: Some("rev".to_string()),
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
                    id: "oc_0123456789abcdef".to_string(),
                    task_id: Some("task_0123456789abcdef".to_string()),
                    revision: Some(3),
                    title: "Ship gm_core".to_string(),
                    status: "partial".to_string(),
                    done: false,
                    tickable: true,
                    kind: "todo".to_string(),
                    icon: "todo".to_string(),
                    icon_hint: "To-do".to_string(),
                    category: None,
                    section: "flexible".to_string(),
                    optional: false,
                    project: "GoodMorning".to_string(),
                    cadence: String::new(),
                    time_of_day: String::new(),
                    time_label: String::new(),
                    timezone: None,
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
    fn optimistic_tick_confirm_and_undo_lifecycle() {
        let mut sched = sample_schedule();
        let mut ctrl = ScheduleTickController::new();

        let req = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_12345678",
            )
            .unwrap();
        assert_eq!(req.id, "task_0123456789abcdef");
        assert_eq!(req.revision, 3);
        assert!(req.done);
        assert!(sched.days[0].tasks[0].done);
        assert_eq!(sched.totals.done, 1);
        assert!(ctrl.is_pending("2026-10-10", "task_0123456789abcdef"));

        // Double tap while in flight is rejected (whether keyed by occurrence id or task_id).
        assert_eq!(
            ctrl.begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_99999999"
            ),
            Err(TickActionError::AlreadyInFlight)
        );

        // Confirm from server with new revision 4.
        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: "task_0123456789abcdef".to_string(),
                date: "2026-10-10".to_string(),
                done: true,
                revision: 4,
            },
        );
        assert_eq!(sched.days[0].tasks[0].revision, Some(4));
        assert_eq!(ctrl.undo_banner().unwrap().revision, 4);
        assert_eq!(ctrl.undo_banner().unwrap().original_status, "partial");

        // Trigger undo -> uses revision 4, flips done back to false, and restores "partial" status.
        let undo_req = ctrl.begin_undo(&mut sched, "undo_retry_key_1234").unwrap();
        assert_eq!(undo_req.id, "task_0123456789abcdef");
        assert_eq!(undo_req.revision, 4);
        assert!(!undo_req.done);
        assert!(!sched.days[0].tasks[0].done);
        assert_eq!(sched.days[0].tasks[0].status, "partial");
        assert_eq!(sched.totals.done, 0);

        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: "task_0123456789abcdef".to_string(),
                date: "2026-10-10".to_string(),
                done: false,
                revision: 5,
            },
        );
        assert_eq!(sched.days[0].tasks[0].revision, Some(5));
        assert_eq!(sched.days[0].tasks[0].status, "partial");
        assert!(ctrl.undo_banner().is_none());
        assert!(ctrl.needs_refresh());
    }

    #[test]
    fn late_undo_confirmation_does_not_clobber_newer_undo_banner() {
        let mut sched = sample_schedule();
        let mut second_task = sched.days[0].tasks[0].clone();
        second_task.id = "oc_bbbbbbbbbbbbbbbb".to_string();
        second_task.task_id = Some("task_bbbbbbbbbbbbbbbb".to_string());
        second_task.title = "Task B".to_string();
        second_task.status = "blocked".to_string();
        second_task.revision = Some(1);
        sched.days[0].tasks.push(second_task);
        sched.totals.tasks = 2;

        let mut ctrl = ScheduleTickController::new();
        // 1. Tick A and confirm.
        let req_a = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_task_a_01",
            )
            .unwrap();
        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: req_a.id.clone(),
                date: "2026-10-10".to_string(),
                done: true,
                revision: 4,
            },
        );
        assert_eq!(ctrl.undo_banner().unwrap().id, "task_0123456789abcdef");

        // 2. Begin Undo A (stays in flight).
        let undo_a = ctrl.begin_undo(&mut sched, "retry_key_undo_a_02").unwrap();

        // 3. Before Undo A returns, user ticks B and B confirms (B owns the Undo banner).
        let req_b = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_bbbbbbbbbbbbbbbb",
                "retry_key_task_b_03",
            )
            .unwrap();
        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: req_b.id.clone(),
                date: "2026-10-10".to_string(),
                done: true,
                revision: 2,
            },
        );
        assert_eq!(ctrl.undo_banner().unwrap().id, "task_bbbbbbbbbbbbbbbb");
        assert!(!ctrl.needs_refresh());

        // 4. Late Undo A confirmation arrives — must NOT clear B's Undo banner!
        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: undo_a.id,
                date: "2026-10-10".to_string(),
                done: false,
                revision: 5,
            },
        );
        assert_eq!(sched.days[0].tasks[0].status, "partial");
        assert_eq!(sched.days[0].tasks[0].revision, Some(5));
        let active = ctrl
            .undo_banner()
            .expect("B's undo banner must remain intact");
        assert_eq!(active.id, "task_bbbbbbbbbbbbbbbb");
        assert_eq!(active.revision, 2);
        assert_eq!(active.original_status, "blocked");
    }

    #[test]
    fn fail_tick_preserves_unrelated_undo_and_clears_matching_undo() {
        let mut sched = sample_schedule();
        let mut second_task = sched.days[0].tasks[0].clone();
        second_task.id = "oc_bbbbbbbbbbbbbbbb".to_string();
        second_task.task_id = Some("task_bbbbbbbbbbbbbbbb".to_string());
        second_task.revision = Some(1);
        sched.days[0].tasks.push(second_task);

        let mut ctrl = ScheduleTickController::new();
        let req_a = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_task_a_01",
            )
            .unwrap();
        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: req_a.id.clone(),
                date: "2026-10-10".to_string(),
                done: true,
                revision: 4,
            },
        );
        assert!(ctrl.undo_banner().is_some());
        assert!(!ctrl.needs_refresh());

        // Start ticking unrelated task B, then fail with a transient error: A's Undo banner stays!
        let req_b = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_bbbbbbbbbbbbbbbb",
                "retry_key_task_b_02",
            )
            .unwrap();
        ctrl.fail_tick(
            &mut sched,
            "2026-10-10",
            &req_b.id,
            TickFailureKind::Transient,
        );
        assert_eq!(ctrl.undo_banner().unwrap().id, req_a.id);
        assert_eq!(ctrl.last_failure(), Some(TickFailureKind::Transient));
        assert!(!ctrl.needs_refresh());

        // Failing the undo for matching task A clears A's Undo banner and flags refresh.
        let undo_a = ctrl.begin_undo(&mut sched, "retry_key_undo_a_03").unwrap();
        ctrl.fail_tick(
            &mut sched,
            "2026-10-10",
            &undo_a.id,
            TickFailureKind::Transient,
        );
        assert!(ctrl.undo_banner().is_none());
        assert!(ctrl.needs_refresh());
    }

    #[test]
    fn confirm_tick_with_done_false_when_targeting_done_restores_previous_or_open() {
        let mut sched = sample_schedule();
        let mut ctrl = ScheduleTickController::new();

        // Task starts with status "partial", optimistic tick targets "done".
        let req = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_12345678",
            )
            .unwrap();
        assert_eq!(sched.days[0].tasks[0].status, "done");

        // Server responds done: false -> must restore "partial", not leave "done".
        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: req.id.clone(),
                date: "2026-10-10".to_string(),
                done: false,
                revision: 4,
            },
        );
        assert!(!sched.days[0].tasks[0].done);
        assert_eq!(sched.days[0].tasks[0].status, "partial");

        // If previous_status was "done" (inconsistent state) and server confirms done: false -> "open".
        sched.days[0].tasks[0].status = "done".to_string();
        let req2 = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_87654321",
            )
            .unwrap();
        ctrl.confirm_tick(
            &mut sched,
            &ScheduleTickResponse {
                saved: true,
                id: req2.id,
                date: "2026-10-10".to_string(),
                done: false,
                revision: 5,
            },
        );
        assert!(!sched.days[0].tasks[0].done);
        assert_eq!(sched.days[0].tasks[0].status, "open");
    }

    #[test]
    fn conflict_409_rolls_back_optimistic_flip_and_flags_refresh() {
        let mut sched = sample_schedule();
        let mut ctrl = ScheduleTickController::new();

        let req = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_12345678",
            )
            .unwrap();
        assert!(sched.days[0].tasks[0].done);

        ctrl.fail_tick(&mut sched, "2026-10-10", &req.id, TickFailureKind::Conflict);
        assert!(!sched.days[0].tasks[0].done);
        assert_eq!(sched.days[0].tasks[0].status, "partial");
        assert_eq!(sched.days[0].tasks[0].revision, Some(3));
        assert_eq!(sched.totals.done, 0);
        assert_eq!(ctrl.last_failure(), Some(TickFailureKind::Conflict));
        assert!(ctrl.needs_refresh());
    }

    #[test]
    fn begin_tick_falls_back_to_task_id_when_canonical_task_id_is_empty() {
        let mut sched = sample_schedule();
        sched.days[0].tasks[0].task_id = Some(String::new());
        let mut ctrl = ScheduleTickController::new();

        let req = ctrl
            .begin_tick(
                &mut sched,
                "2026-10-10",
                "oc_0123456789abcdef",
                "retry_key_12345678",
            )
            .unwrap();
        assert_eq!(req.id, "oc_0123456789abcdef");
        assert!(ctrl.is_pending("2026-10-10", "oc_0123456789abcdef"));
    }

    #[test]
    fn plan_error_deserializes_bool_and_tasks_string() {
        assert_eq!(
            serde_json::from_str::<SchedulePlanError>("false").unwrap(),
            SchedulePlanError::None
        );
        assert_eq!(
            serde_json::from_str::<SchedulePlanError>("true").unwrap(),
            SchedulePlanError::DailyPlan
        );
        assert_eq!(
            serde_json::from_str::<SchedulePlanError>(r#""tasks""#).unwrap(),
            SchedulePlanError::Tasks
        );
    }
}
