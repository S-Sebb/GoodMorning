//! Schedule view state and action boundary (`gm_schedule::state`).
//!
//! Owns [`ScheduleTickController`] from `gm_core::schedule`, requested vs. loaded [`ScheduleMode`],
//! loading / error / 409 conflict notice state, live localized clock state, expanded detail
//! toggles, in-flight tick correlation & Undo row-hold tracking, and a pure action queue
//! ([`ScheduleAction`]) for host shells (Web, Android, or headless tests).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use gm_core::appearance::{
    Appearance as CoreAppearance, DayScheme as CoreDayScheme, EditionKind, Locale as CoreLocale,
    NightScheme as CoreNightScheme, StyleKind as CoreStyleKind,
};
use gm_core::i18n::Translator;
use gm_core::schedule::{
    ScheduleMode, ScheduleResponse, ScheduleTask, ScheduleTickController, ScheduleTickRequest,
    ScheduleTickResponse, TickActionError, TickFailureKind, UndoBanner,
};
use gm_ui::assets::SecretaryAvatar;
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

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Generates a portable 24-hex-character (96-bit) per-session entropy prefix so retry keys never
/// collide across reloads, tabs, or devices on native Linux/macOS/Windows/Android or `wasm32`.
fn generate_session_id() -> String {
    static SESSION_COUNTER: AtomicU64 = AtomicU64::new(1);
    let counter = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);

    #[cfg(target_arch = "wasm32")]
    let (a, b) = {
        let r1 = (js_sys::Math::random() * (u64::MAX as f64)) as u64;
        let r2 = (js_sys::Math::random() * (u64::MAX as f64)) as u64;
        let now = (js_sys::Date::now() * 1000.0) as u64;
        let hi = splitmix64(r1 ^ now ^ counter.rotate_left(17));
        let lo = splitmix64(r2 ^ hi ^ counter.wrapping_mul(0xD1B5_4A32_D192_ED03));
        (hi, lo)
    };

    #[cfg(not(target_arch = "wasm32"))]
    let (a, b) = {
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        use std::time::{SystemTime, UNIX_EPOCH};

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64 ^ (d.as_nanos() >> 64) as u64)
            .unwrap_or(0);
        let pid = u64::from(std::process::id());
        // `RandomState::new()` pulls OS CSPRNG entropy per call in Rust std.
        let mut h1 = RandomState::new().build_hasher();
        h1.write_u64(nanos);
        h1.write_u64(pid);
        h1.write_u64(counter);
        let hi = splitmix64(h1.finish());

        let mut h2 = RandomState::new().build_hasher();
        h2.write_u64(hi);
        h2.write_u64(counter.wrapping_add(1));
        let lo = splitmix64(h2.finish());
        (hi, lo)
    };

    format!("{a:016x}{:08x}", (b & 0xFFFF_FFFF) as u32)
}

fn sanitize_session_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(32)
        .collect();
    if cleaned.len() >= 8 {
        cleaned
    } else {
        generate_session_id()
    }
}

/// Metadata tracked alongside an in-flight tick so late confirmations/409 rollbacks correlate
/// accurately by request key and originating revision, and never clobber newer refreshed data.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InFlightTick {
    request: ScheduleTickRequest,
    title: String,
    previous_status: String,
    optimistic_done: bool,
    optimistic_status: String,
    is_undo: bool,
    undone_banner_revision: Option<i64>,
}

/// Tombstone retained for an in-flight tick whose `tick_controller.pending` lock was released
/// when `set_schedule` received a newer snapshot (or navigated to another week/day).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SupersededTick {
    key: String,
    date: String,
    id: String,
    title: String,
    previous_status: String,
    is_undo: bool,
    undone_banner_revision: Option<i64>,
}

const MAX_SUPERSEDED_TICKS: usize = 64;

/// Measured layout geometry used to decide whether `gm_schedule` needs extra bottom padding for
/// scrolling or the floating Quick Chat pill, without oscillating or triggering extra rebuilds.
#[derive(Debug, Clone, Copy, Default)]
struct ScheduleLayoutMetrics {
    pane_h: f32,
    content_h: f32,
    page_top: f32,
    corner_screen_bottom: f32,
    has_pane: bool,
    has_page: bool,
    has_corner: bool,
}

/// State container for the Schedule Week & Day Rune view.
#[derive(Debug, Clone)]
pub struct ScheduleViewState {
    pub schedule: Option<ScheduleResponse>,
    pub tick_controller: ScheduleTickController,
    /// User-requested schedule mode (`Week` or `Day`). May differ from `loaded_mode()` while a
    /// mode switch fetch is in flight (`is_mode_transitioning()`).
    pub mode: ScheduleMode,
    pub locale: CoreLocale,
    pub appearance: CoreAppearance,
    pub loading: bool,
    pub refreshing: bool,
    pub error: Option<String>,
    pub conflict_notice: Option<String>,
    pub clock_display: String,
    pub clock_theme: EditionKind,
    /// Optional secretary display name shown on the floating Quick Chat pill (e.g. `"Aria"`).
    pub secretary_name: Option<String>,
    /// Secretary close-up portrait shown on the floating Quick Chat pill.
    pub secretary_avatar: SecretaryAvatar,
    /// Optional user-uploaded custom secretary profile portrait (`avatar == "custom"`).
    pub custom_avatar_profile: Option<rune::Image>,
    /// Whether `schedule_view` paints its own full-bleed `SceneBackdrop` (default `true` for
    /// standalone use; set to `false` when embedded inside `gm_app`'s shared backdrop).
    pub render_backdrop: bool,
    /// When `true`, suppresses floating chrome controls (e.g. the bottom-right Quick Chat pill)
    /// while a parent shell modal or Quick Chat drawer is open.
    pub hide_floating_controls: bool,
    pub expanded_events: BTreeSet<String>,
    pub earlier_events_open: bool,
    pub done_section_open: bool,
    layout_metrics: ScheduleLayoutMetrics,
    /// Flips to `true` only when natural content overflows `pane_h` or the bottom-right corner
    /// content would sit behind the floating Quick Chat pill.
    needs_extra_clearance: bool,
    pending_actions: Vec<ScheduleAction>,
    session_id: String,
    retry_seq: u64,
    in_flight: BTreeMap<String, BTreeMap<String, InFlightTick>>,
    /// Key-correlated tombstones for ticks superseded by a newer `set_schedule` snapshot so late
    /// responses for the old `retry_key` reconcile Undo/notices cleanly without blocking
    /// immediate re-ticking or overwriting newer server revisions.
    superseded_ticks: VecDeque<SupersededTick>,
    /// Visual group override (`date -> canonical_id -> original_done`) so a just-ticked row holds
    /// its position while in-flight or while its Undo toast is active ("rows never move under the
    /// finger"), then smoothly spring-settles once Undo ends or is dismissed.
    held_group_done: BTreeMap<String, BTreeMap<String, bool>>,
    /// Originating `(date, canonical_id)` scope for `conflict_notice` so confirming an unrelated
    /// task never wipes another task's conflict warning.
    conflict_scope: Option<(String, String)>,
    /// Originating `(date, canonical_id)` scope for `error` (or `None` for schedule-wide errors).
    error_scope: Option<(String, String)>,
}

impl Default for ScheduleViewState {
    fn default() -> Self {
        Self::new(None, CoreLocale::En, CoreAppearance::default())
    }
}

impl ScheduleViewState {
    /// Creates a new [`ScheduleViewState`] with a fresh random per-session retry-key prefix.
    pub fn new(
        schedule: Option<ScheduleResponse>,
        locale: CoreLocale,
        appearance: CoreAppearance,
    ) -> Self {
        Self::with_session_id(schedule, locale, appearance, generate_session_id())
    }

    /// Creates a new [`ScheduleViewState`] with an explicit session ID (useful for deterministic
    /// tests or persisted client session IDs). Falls back to random entropy if too short.
    pub fn with_session_id(
        schedule: Option<ScheduleResponse>,
        locale: CoreLocale,
        appearance: CoreAppearance,
        session_id: impl AsRef<str>,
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
            secretary_name: None,
            secretary_avatar: SecretaryAvatar::F1,
            custom_avatar_profile: None,
            render_backdrop: true,
            hide_floating_controls: false,
            expanded_events: BTreeSet::new(),
            earlier_events_open: false,
            done_section_open: false,
            layout_metrics: ScheduleLayoutMetrics::default(),
            needs_extra_clearance: false,
            pending_actions: Vec::new(),
            session_id: sanitize_session_id(session_id.as_ref()),
            retry_seq: 1,
            in_flight: BTreeMap::new(),
            superseded_ticks: VecDeque::new(),
            held_group_done: BTreeMap::new(),
            conflict_scope: None,
            error_scope: None,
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

    /// Returns the mode currently requested by the user (`Week` or `Day`).
    pub fn requested_mode(&self) -> ScheduleMode {
        self.mode
    }

    /// Returns the mode of the currently loaded [`ScheduleResponse`], if any.
    pub fn loaded_mode(&self) -> Option<ScheduleMode> {
        self.schedule.as_ref().map(|s| s.mode)
    }

    /// Returns `true` while a `Week` ↔ `Day` mode switch has been requested and the matching
    /// server payload has not yet arrived.
    pub fn is_mode_transitioning(&self) -> bool {
        self.schedule
            .as_ref()
            .is_some_and(|s| s.ready && s.mode != self.mode)
    }

    /// Returns the active in-flight [`ScheduleTickRequest`] for `(date, id)`, if any, so network
    /// retries of the same operation reuse the exact same idempotency retry key.
    pub fn active_tick_request(&self, date: &str, id: &str) -> Option<&ScheduleTickRequest> {
        if self.in_flight.is_empty() {
            return None;
        }
        self.in_flight
            .get(date)
            .and_then(|by_id| by_id.get(id))
            .map(|entry| &entry.request)
    }

    fn insert_in_flight(&mut self, date: String, id: String, tick: InFlightTick) {
        self.in_flight.entry(date).or_default().insert(id, tick);
    }

    fn remove_in_flight(&mut self, date: &str, id: &str) -> Option<InFlightTick> {
        let by_id = self.in_flight.get_mut(date)?;
        let removed = by_id.remove(id);
        if by_id.is_empty() {
            self.in_flight.remove(date);
        }
        removed
    }

    fn remove_held_group(&mut self, date: &str, id: &str) {
        if let Some(by_id) = self.held_group_done.get_mut(date) {
            by_id.remove(id);
            if by_id.is_empty() {
                self.held_group_done.remove(date);
            }
        }
    }

    fn record_superseded_tick(&mut self, tick: SupersededTick) {
        if self.superseded_ticks.len() >= MAX_SUPERSEDED_TICKS {
            self.superseded_ticks.pop_front();
        }
        self.superseded_ticks.push_back(tick);
    }

    fn take_superseded_tick(&mut self, key: &str) -> Option<SupersededTick> {
        let pos = self.superseded_ticks.iter().position(|t| t.key == key)?;
        self.superseded_ticks.remove(pos)
    }

    /// Returns whether a task should visually sit in the Done group (`true`) or Open group
    /// (`false`), holding just-ticked rows in place while in-flight or while their Undo toast is
    /// active so rapid tapping never hits a shifted row.
    pub fn visual_done_group(&self, date: &str, task: &ScheduleTask) -> bool {
        if self.held_group_done.is_empty() {
            return task.done;
        }
        let canonical = canonical_task_id(task);
        self.held_group_done
            .get(date)
            .and_then(|by_id| by_id.get(canonical))
            .copied()
            .unwrap_or(task.done)
    }

    /// Replaces the loaded [`ScheduleResponse`].
    ///
    /// - Ignores stale out-of-order responses whose `mode` does not match `self.mode` when a
    ///   previous schedule is already loaded (preventing a late Week fetch from overwriting a Day
    ///   mode switch).
    /// - Reconciles any in-flight optimistic ticks safely: if the refreshed snapshot still has the
    ///   tick's originating revision, the optimistic state is re-applied without flicker; if the
    ///   server revision moved forward, the tick is marked superseded so a late 409/error never
    ///   rolls the newer server revision back to stale data.
    pub fn set_schedule(&mut self, mut schedule: ScheduleResponse) {
        if self.schedule.is_some() && schedule.ready && schedule.mode != self.mode {
            // Stale response from an older mode before a Week <-> Day switch: ignore it.
            return;
        }
        if self.schedule.is_none() {
            self.mode = schedule.mode;
        }
        self.clock_theme = schedule.theme;
        if let Some(checked) = schedule.checked.as_deref()
            && !checked.is_empty()
        {
            self.clock_display = checked.to_string();
        }

        // Reconcile any in-flight optimistic ticks against the newly received snapshot.
        // If a task moved past our originating revision (or disappeared), release the pending
        // lock immediately so the refreshed task stays interactive and keep a key-correlated
        // tombstone so late responses for the old `req_key` reconcile Undo/notices cleanly.
        let mut reapplied_any = false;
        let mut superseded_ids: Vec<(String, String)> = Vec::new();
        for (date, by_id) in &self.in_flight {
            for (id, inflight) in by_id {
                if let Some(task) = schedule.find_task_mut(date, id) {
                    if task.revision == Some(inflight.request.revision) {
                        task.done = inflight.optimistic_done;
                        task.status = inflight.optimistic_status.clone();
                        reapplied_any = true;
                    } else {
                        superseded_ids.push((date.clone(), id.clone()));
                    }
                } else {
                    superseded_ids.push((date.clone(), id.clone()));
                }
            }
        }
        for (date, id) in superseded_ids {
            if let Some(inflight) = self.remove_in_flight(&date, &id) {
                self.tick_controller.release_pending(&date, &id);
                self.record_superseded_tick(SupersededTick {
                    key: inflight.request.key,
                    date,
                    id,
                    title: inflight.title,
                    previous_status: inflight.previous_status,
                    is_undo: inflight.is_undo,
                    undone_banner_revision: inflight.undone_banner_revision,
                });
            }
        }
        if reapplied_any {
            schedule.recount_done();
        }

        // Prune `expanded_events` to retain only dates present in the loaded schedule.
        if !self.expanded_events.is_empty() {
            let valid_dates: BTreeSet<&str> =
                schedule.days.iter().map(|d| d.date.as_str()).collect();
            self.expanded_events.retain(|entry| {
                entry
                    .split_once(':')
                    .is_some_and(|(date, _)| valid_dates.contains(date))
            });
        }

        // Release held positions for any non-in-flight, non-active-undo rows on fresh sync.
        self.prune_held_groups();

        let mode_changed = self
            .schedule
            .as_ref()
            .is_some_and(|prev| prev.mode != schedule.mode);
        let reset_corner = mode_changed || !schedule.ready || schedule.days.is_empty();
        self.schedule = Some(schedule);
        if reset_corner {
            self.layout_metrics.has_corner = false;
            self.layout_metrics.corner_screen_bottom = 0.0;
        }
        self.loading = false;
        self.refreshing = false;
        self.error = None;
        self.error_scope = None;
        self.conflict_notice = None;
        self.conflict_scope = None;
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

    /// Configures the secretary's display name and portrait avatar for the floating Quick Chat
    /// pill.
    pub fn set_secretary(&mut self, name: Option<String>, avatar: SecretaryAvatar) {
        self.secretary_name = name.filter(|n| !n.trim().is_empty());
        self.secretary_avatar = avatar;
    }

    /// Sets initial skeleton loading state.
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
        if loading {
            self.layout_metrics.has_corner = false;
            self.layout_metrics.corner_screen_bottom = 0.0;
        }
    }

    /// Sets background refresh state.
    pub fn set_refreshing(&mut self, refreshing: bool) {
        self.refreshing = refreshing;
    }

    /// Sets or clears a schedule-wide error notice, clearing `refreshing`, `loading`, and any
    /// failed Week ↔ Day mode transition so refresh controls never stay stuck disabled and the
    /// view never strands on a perpetual loading skeleton.
    pub fn set_error(&mut self, error: Option<String>) {
        if error.is_some() {
            self.refreshing = false;
            self.loading = false;
            if let Some(sched) = self.schedule.as_ref()
                && sched.ready
                && sched.mode != self.mode
            {
                self.mode = sched.mode;
            }
        }
        self.error = error;
        self.error_scope = None;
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
        self.expanded_events.clear();
        self.earlier_events_open = false;
        self.done_section_open = false;
        self.layout_metrics.has_corner = false;
        self.layout_metrics.corner_screen_bottom = 0.0;
        self.pending_actions.push(ScheduleAction::SetMode(mode));
    }

    /// Emits [`ScheduleAction::NavigateOffset`] for the previous week/day if enabled and not
    /// currently transitioning between Week and Day modes.
    pub fn on_navigate_previous(&mut self) {
        if self.is_mode_transitioning() {
            return;
        }
        if let Some(prev) = self
            .schedule
            .as_ref()
            .and_then(|s| s.navigation)
            .and_then(|n| n.prev_offset)
        {
            self.expanded_events.clear();
            self.earlier_events_open = false;
            self.done_section_open = false;
            self.pending_actions
                .push(ScheduleAction::NavigateOffset(prev));
        }
    }

    /// Emits [`ScheduleAction::NavigateOffset`] for the next week/day if enabled and not
    /// currently transitioning between Week and Day modes.
    pub fn on_navigate_next(&mut self) {
        if self.is_mode_transitioning() {
            return;
        }
        if let Some(next) = self
            .schedule
            .as_ref()
            .and_then(|s| s.navigation)
            .and_then(|n| n.next_offset)
        {
            self.expanded_events.clear();
            self.earlier_events_open = false;
            self.done_section_open = false;
            self.pending_actions
                .push(ScheduleAction::NavigateOffset(next));
        }
    }

    /// Emits [`ScheduleAction::JumpToday`] to return to the current week or day.
    pub fn on_jump_today(&mut self) {
        self.expanded_events.clear();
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
        self.error = None;
        self.error_scope = None;
        self.pending_actions.push(ScheduleAction::Refresh);
    }

    /// Emits [`ScheduleAction::OpenQuickChat`] with an optional prefill prompt.
    pub fn on_open_quick_chat(&mut self, prompt: Option<String>) {
        self.pending_actions
            .push(ScheduleAction::OpenQuickChat { prompt });
    }

    /// Generates a session-unique, valid `16..=64` ASCII `[A-Za-z0-9_-]` retry key for
    /// `POST /api/schedule/tick`.
    fn next_retry_key(&mut self, prefix: &str) -> String {
        let seq = self.retry_seq;
        self.retry_seq = self.retry_seq.wrapping_add(1).max(1);
        format!("gm_{prefix}_{}_{seq:08x}", self.session_id)
    }

    fn clear_notices_for(&mut self, date: &str, id: &str) {
        if self
            .conflict_scope
            .as_ref()
            .is_some_and(|(d, i)| d == date && i == id)
        {
            self.conflict_notice = None;
            self.conflict_scope = None;
        }
        if self
            .error_scope
            .as_ref()
            .is_some_and(|(d, i)| d == date && i == id)
        {
            self.error = None;
            self.error_scope = None;
        }
    }

    fn prune_held_groups(&mut self) {
        let active_undo = self
            .tick_controller
            .undo_banner()
            .map(|u| (u.date.as_str(), u.id.as_str()));
        let in_flight = &self.in_flight;
        self.held_group_done.retain(|date, by_id| {
            let flight_for_date = in_flight.get(date);
            by_id.retain(|id, _| {
                flight_for_date.is_some_and(|m| m.contains_key(id))
                    || active_undo.is_some_and(|(ud, ui)| ud == date && ui == id)
            });
            !by_id.is_empty()
        });
    }

    /// Applies an immediate optimistic tick through [`ScheduleTickController::begin_tick`], holds
    /// the row in its current open/done group while in-flight/Undo is active, and emits
    /// [`ScheduleAction::SubmitTick`].
    pub fn on_tick_clicked(
        &mut self,
        date: &str,
        id: &str,
    ) -> Result<ScheduleTickRequest, TickActionError> {
        let retry_key = self.next_retry_key("tick");
        let Some(schedule) = self.schedule.as_mut() else {
            return Err(TickActionError::TaskNotFound);
        };
        let (previous_done, previous_status, title) = schedule
            .find_task_mut(date, id)
            .map(|t| (t.done, t.status.clone(), t.title.clone()))
            .ok_or(TickActionError::TaskNotFound)?;

        let req = self
            .tick_controller
            .begin_tick(schedule, date, id, retry_key)?;

        let optimistic_status = schedule
            .find_task_mut(&req.date, &req.id)
            .map(|t| t.status.clone())
            .unwrap_or_else(|| if req.done { "done" } else { "open" }.to_string());

        // Hold the row in its pre-tick visual group if not already anchored.
        self.held_group_done
            .entry(req.date.clone())
            .or_default()
            .entry(req.id.clone())
            .or_insert(previous_done);
        self.insert_in_flight(
            req.date.clone(),
            req.id.clone(),
            InFlightTick {
                request: req.clone(),
                title,
                previous_status,
                optimistic_done: req.done,
                optimistic_status,
                is_undo: false,
                undone_banner_revision: None,
            },
        );
        self.clear_notices_for(&req.date, &req.id);
        self.pending_actions
            .push(ScheduleAction::SubmitTick(req.clone()));
        Ok(req)
    }

    /// Reverts the active Undo record through [`ScheduleTickController::begin_undo`], restoring
    /// original task status (`"partial"`, `"blocked"`, `"open"`), and emits the reverse
    /// [`ScheduleAction::SubmitTick`].
    pub fn on_undo_clicked(&mut self) -> Result<ScheduleTickRequest, TickActionError> {
        let retry_key = self.next_retry_key("undo");
        let banner_meta = self
            .tick_controller
            .undo_banner()
            .map(|b| (b.title.clone(), b.original_status.clone(), b.revision));
        let Some(schedule) = self.schedule.as_mut() else {
            return Err(TickActionError::NothingToUndo);
        };
        let req = self.tick_controller.begin_undo(schedule, retry_key)?;
        let optimistic_status = schedule
            .find_task_mut(&req.date, &req.id)
            .map(|t| t.status.clone())
            .unwrap_or_else(|| if req.done { "done" } else { "open" }.to_string());
        let (title, previous_status, undone_banner_revision) = banner_meta.map_or_else(
            || (String::new(), "open".to_string(), None),
            |(t, s, r)| (t, s, Some(r)),
        );

        self.insert_in_flight(
            req.date.clone(),
            req.id.clone(),
            InFlightTick {
                request: req.clone(),
                title,
                previous_status,
                optimistic_done: req.done,
                optimistic_status,
                is_undo: true,
                undone_banner_revision,
            },
        );
        self.clear_notices_for(&req.date, &req.id);
        self.pending_actions
            .push(ScheduleAction::SubmitTick(req.clone()));
        Ok(req)
    }

    /// Dismisses the active Undo toast banner and releases the held row so it smoothly
    /// spring-reorders into its settled open/done group.
    pub fn on_dismiss_undo(&mut self) {
        self.tick_controller.dismiss_undo();
        self.prune_held_groups();
    }

    /// Commits a server confirmation response from `POST /api/schedule/tick`.
    pub fn apply_tick_confirmed(&mut self, response: &ScheduleTickResponse) {
        self.apply_tick_confirmed_inner(None, response);
    }

    /// Commits a server confirmation response correlated to a specific request `retry_key`.
    /// Ignores stale confirmations whose key no longer matches the active in-flight operation.
    pub fn apply_tick_confirmed_for_key(
        &mut self,
        retry_key: &str,
        response: &ScheduleTickResponse,
    ) {
        self.apply_tick_confirmed_inner(Some(retry_key), response);
    }

    fn apply_tick_confirmed_inner(
        &mut self,
        expected_key: Option<&str>,
        response: &ScheduleTickResponse,
    ) {
        if let Some(req_key) = expected_key {
            if let Some(superseded) = self.take_superseded_tick(req_key) {
                // If the user already started a newer tick for the same task, ignore this stale
                // confirmation completely.
                if self
                    .active_tick_request(&superseded.date, &superseded.id)
                    .is_some()
                {
                    return;
                }
                // If the refreshed snapshot already moved strictly past our confirmed revision,
                // only clear a matching stale undo banner; never install an outdated Undo banner.
                let server_strictly_newer = self
                    .schedule
                    .as_ref()
                    .and_then(|s| s.days.iter().find(|d| d.date == response.date))
                    .and_then(|d| {
                        d.tasks.iter().find(|t| {
                            t.id == response.id || t.task_id.as_deref() == Some(&response.id)
                        })
                    })
                    .is_some_and(|t| t.revision.is_some_and(|rev| rev > response.revision));
                if !server_strictly_newer || superseded.is_undo {
                    self.tick_controller.confirm_superseded_tick(
                        response,
                        superseded.title,
                        superseded.previous_status,
                        superseded.undone_banner_revision,
                    );
                }
                if superseded.is_undo {
                    self.remove_held_group(&response.date, &response.id);
                }
                self.prune_held_groups();
                self.clear_notices_for(&response.date, &response.id);
                return;
            }
            if !self
                .active_tick_request(&response.date, &response.id)
                .is_some_and(|req| req.key == req_key)
            {
                return;
            }
        }
        let inflight = self.remove_in_flight(&response.date, &response.id);
        let was_undo = inflight.as_ref().is_some_and(|entry| entry.is_undo);

        if let Some(schedule) = self.schedule.as_mut() {
            self.tick_controller.confirm_tick(schedule, response);
        }

        if was_undo {
            self.remove_held_group(&response.date, &response.id);
        }
        self.prune_held_groups();
        self.clear_notices_for(&response.date, &response.id);
    }

    /// Rolls back an in-flight tick on HTTP 409 conflict and sets a localized non-blocking
    /// conflict notice with a Refresh action.
    pub fn apply_tick_conflict(&mut self, date: &str, id: &str) {
        self.apply_tick_failure_inner(None, date, id, TickFailureKind::Conflict, None);
    }

    /// Correlated variant of [`Self::apply_tick_conflict`] that ignores stale failures whose
    /// `retry_key` no longer matches the active in-flight operation.
    pub fn apply_tick_conflict_for_key(&mut self, retry_key: &str, date: &str, id: &str) {
        self.apply_tick_failure_inner(Some(retry_key), date, id, TickFailureKind::Conflict, None);
    }

    /// Rolls back an in-flight tick on a generic/transient failure and sets a localized notice.
    pub fn apply_tick_failed(&mut self, date: &str, id: &str, message: Option<String>) {
        self.apply_tick_failure_inner(None, date, id, TickFailureKind::Transient, message);
    }

    /// Correlated variant of [`Self::apply_tick_failed`] that ignores stale failures whose
    /// `retry_key` no longer matches the active in-flight operation.
    pub fn apply_tick_failed_for_key(
        &mut self,
        retry_key: &str,
        date: &str,
        id: &str,
        message: Option<String>,
    ) {
        self.apply_tick_failure_inner(
            Some(retry_key),
            date,
            id,
            TickFailureKind::Transient,
            message,
        );
    }

    fn apply_tick_failure_inner(
        &mut self,
        expected_key: Option<&str>,
        date: &str,
        id: &str,
        failure: TickFailureKind,
        message: Option<String>,
    ) {
        if let Some(req_key) = expected_key {
            if let Some(superseded) = self.take_superseded_tick(req_key) {
                // If a newer tick is already in flight for this task, drop this stale failure
                // cleanly so it never cancels or overwrites the newer operation.
                if self
                    .active_tick_request(&superseded.date, &superseded.id)
                    .is_some()
                {
                    return;
                }
                // Otherwise surface the failure/conflict notice cleanly without rolling back the
                // newer refreshed schedule state.
                self.tick_controller.fail_superseded_tick(date, id, failure);
                self.remove_held_group(date, id);
                self.prune_held_groups();
                self.set_tick_failure_notice(date, id, failure, message);
                return;
            }
            if !self
                .active_tick_request(date, id)
                .is_some_and(|req| req.key == req_key)
            {
                return;
            }
        }
        let _inflight = self.remove_in_flight(date, id);

        if let Some(schedule) = self.schedule.as_mut() {
            self.tick_controller.fail_tick(schedule, date, id, failure);
        }

        self.remove_held_group(date, id);
        self.prune_held_groups();
        self.set_tick_failure_notice(date, id, failure, message);
    }

    fn set_tick_failure_notice(
        &mut self,
        date: &str,
        id: &str,
        failure: TickFailureKind,
        message: Option<String>,
    ) {
        let map_key = (date.to_string(), id.to_string());
        let tr = Translator::embedded();
        match failure {
            TickFailureKind::Conflict => {
                self.conflict_notice = Some(tr.t(
                    self.locale,
                    "Couldn’t save — this task changed since the page loaded. Refresh and try again.",
                ));
                self.conflict_scope = Some(map_key);
            }
            TickFailureKind::Transient => {
                self.error = Some(message.unwrap_or_else(|| {
                    tr.t(
                        self.locale,
                        "Couldn’t save. Check your connection and try again.",
                    )
                }));
                self.error_scope = Some(map_key);
            }
        }
    }

    /// Dismisses the active 409 conflict notice.
    pub fn dismiss_conflict(&mut self) {
        self.conflict_notice = None;
        self.conflict_scope = None;
    }

    /// Dismisses the active transient error notice.
    pub fn dismiss_error(&mut self) {
        self.error = None;
        self.error_scope = None;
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
        if self.expanded_events.is_empty() {
            return false;
        }
        let target_len = date.len() + 1 + event_id.len();
        self.expanded_events.iter().any(|k| {
            k.len() == target_len
                && k.as_bytes().get(date.len()) == Some(&b':')
                && k.starts_with(date)
                && &k[date.len() + 1..] == event_id
        })
    }

    /// Toggles the "Earlier today" ended events section in Day view.
    pub fn toggle_earlier_events(&mut self) {
        self.earlier_events_open = !self.earlier_events_open;
    }

    /// Toggles the folded "Done · N" section in Day view when all tasks are completed.
    pub fn toggle_done_section(&mut self) {
        self.done_section_open = !self.done_section_open;
    }

    /// Returns whether the view currently reserves extra bottom clearance based on the last
    /// recorded layout update. Prefer [`Self::needs_extra_clearance_for`] when the current
    /// `show_quick_chat_pill` flag is known.
    pub fn needs_extra_clearance(&self) -> bool {
        self.needs_extra_clearance
    }

    /// Computes whether extra bottom clearance is needed for the given `show_quick_chat_pill`
    /// state directly from the stored layout metrics, so toggling the pill updates padding
    /// immediately without waiting for another layout callback.
    pub fn needs_extra_clearance_for(&self, show_quick_chat_pill: bool) -> bool {
        if !self.layout_metrics.has_pane || !self.layout_metrics.has_page {
            return false;
        }
        let base = 24.0;
        let fits = self.layout_metrics.content_h + base <= self.layout_metrics.pane_h;
        let corner_bottom = if self.layout_metrics.has_corner {
            (self.layout_metrics.corner_screen_bottom - self.layout_metrics.page_top).max(0.0)
        } else {
            0.0
        };
        let pill_covers_content =
            show_quick_chat_pill && corner_bottom + 84.0 > self.layout_metrics.pane_h;
        !fits || pill_covers_content
    }

    /// Records the laid-out height of the Schedule scroll pane. Returns `true` only when the
    /// bottom-clearance boolean flips and a view rebuild is needed.
    pub fn record_pane_rect(&mut self, rect: [f32; 4], show_quick_chat_pill: bool) -> bool {
        let prev = self.needs_extra_clearance_for(show_quick_chat_pill);
        self.layout_metrics.pane_h = rect[3].max(0.0);
        self.layout_metrics.has_pane = rect[3] > 0.0;
        let next = self.needs_extra_clearance_for(show_quick_chat_pill);
        self.needs_extra_clearance = next;
        prev != next
    }

    /// Records the natural height and top coordinate of the Schedule page content (excluding bottom
    /// padding). Returns `true` only when the bottom-clearance boolean flips.
    pub fn record_page_rect(&mut self, rect: [f32; 4], show_quick_chat_pill: bool) -> bool {
        let prev = self.needs_extra_clearance_for(show_quick_chat_pill);
        let new_top = rect[1];
        if self.layout_metrics.has_page && self.layout_metrics.has_corner {
            // Keep the measured corner bottom synchronized across scroll updates so a parent
            // callback firing before its child cannot create a transient clearance spike.
            self.layout_metrics.corner_screen_bottom += new_top - self.layout_metrics.page_top;
        }
        self.layout_metrics.page_top = new_top;
        self.layout_metrics.content_h = rect[3].max(0.0);
        self.layout_metrics.has_page = rect[3] > 0.0;
        let next = self.needs_extra_clearance_for(show_quick_chat_pill);
        self.needs_extra_clearance = next;
        prev != next
    }

    /// Records the screen rect of the bottom-right corner content (last day column content in Week
    /// view, or the Day tasks panel content / bottom-pinned note in Day view). Returns `true` only
    /// when the bottom-clearance boolean flips.
    pub fn record_corner_rect(&mut self, rect: [f32; 4], show_quick_chat_pill: bool) -> bool {
        let prev = self.needs_extra_clearance_for(show_quick_chat_pill);
        self.layout_metrics.corner_screen_bottom = rect[1] + rect[3].max(0.0);
        self.layout_metrics.has_corner = true;
        let next = self.needs_extra_clearance_for(show_quick_chat_pill);
        self.needs_extra_clearance = next;
        prev != next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::schedule::{
        ScheduleDateLabels, ScheduleDay, ScheduleNavigation, SchedulePlanError, ScheduleTotals,
        is_valid_retry_key,
    };

    fn sample_task(id: &str, task_id: &str, title: &str, rev: i64, status: &str) -> ScheduleTask {
        ScheduleTask {
            id: id.to_string(),
            task_id: Some(task_id.to_string()),
            revision: Some(rev),
            title: title.to_string(),
            status: status.to_string(),
            done: status == "done",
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
        }
    }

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
                tasks: 2,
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
                tasks: vec![
                    sample_task("oc_1", "task_1", "Review schedule", 2, "partial"),
                    sample_task("oc_2", "task_2", "Take vitamins", 1, "open"),
                ],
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
    fn fresh_instances_emit_distinct_valid_retry_keys() {
        let mut s1 = ScheduleViewState::from_schedule(sample_day_schedule());
        let mut s2 = ScheduleViewState::from_schedule(sample_day_schedule());

        let r1 = s1.on_tick_clicked("2026-10-10", "task_1").unwrap();
        let r2 = s2.on_tick_clicked("2026-10-10", "task_1").unwrap();

        assert!(is_valid_retry_key(&r1.key));
        assert!(is_valid_retry_key(&r2.key));
        assert_ne!(
            r1.key, r2.key,
            "two fresh ScheduleViewState sessions must never produce colliding retry keys"
        );
        assert_eq!(s1.active_tick_request("2026-10-10", "task_1"), Some(&r1));
    }

    #[test]
    fn optimistic_tick_holds_row_during_undo_and_restores_partial_status() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());

        // 1. Optimistic tick holds task_1 in open visual group (visual_done_group == false)
        let req = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert_eq!(req.id, "task_1");
        assert!(req.done);
        assert_eq!(req.revision, 2);
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert!(task.done);
        assert!(!st.visual_done_group("2026-10-10", task));
        assert_eq!(st.drain_actions(), vec![ScheduleAction::SubmitTick(req)]);

        // 2. Confirm -> Undo banner active; row stays held in place until Undo ends/dismissed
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
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert!(!st.visual_done_group("2026-10-10", task));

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

        // Confirm undo -> toast clears, needs_refresh true
        st.apply_tick_confirmed(&ScheduleTickResponse {
            saved: true,
            id: "task_1".to_string(),
            date: "2026-10-10".to_string(),
            done: false,
            revision: 4,
        });
        assert!(st.undo_banner().is_none());
        assert!(st.needs_refresh());

        // 4. Tick again + confirm + dismiss Undo -> row releases into Done visual group
        let _ = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        st.apply_tick_confirmed(&ScheduleTickResponse {
            saved: true,
            id: "task_1".to_string(),
            date: "2026-10-10".to_string(),
            done: true,
            revision: 5,
        });
        st.on_dismiss_undo();
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert!(st.visual_done_group("2026-10-10", task));
    }

    #[test]
    fn mid_tick_refresh_and_late_409_do_not_clobber_newer_server_revision() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());

        // Start optimistic tick on rev 2 -> done: true
        let req = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert_eq!(req.revision, 2);

        // Refresh arrives while POST is in flight: server has already moved to rev 5 ("blocked", not done)
        let mut refreshed = sample_day_schedule();
        refreshed.days[0].tasks[0].revision = Some(5);
        refreshed.days[0].tasks[0].status = "blocked".to_string();
        refreshed.days[0].tasks[0].done = false;
        st.set_schedule(refreshed);

        // Newer server revision must stay intact AND pending lock is released immediately so
        // the task is clickable without waiting for the superseded response.
        assert!(!st.tick_controller.is_pending("2026-10-10", "task_1"));
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert_eq!(task.revision, Some(5));
        assert_eq!(task.status, "blocked");
        assert!(!task.done);

        // User can immediately tick task_1 again at rev 5 before the late rev 2 response arrives.
        let retry_req = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert_eq!(retry_req.revision, 5);
        assert!(st.tick_controller.is_pending("2026-10-10", "task_1"));

        // Late 409 arrives for the superseded rev 2 request -> MUST be ignored cleanly (never
        // rolls back rev 5, never clears pending for retry_req, never sets stale conflict notice)!
        st.apply_tick_conflict_for_key(&req.key, "2026-10-10", "task_1");
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert_eq!(task.revision, Some(5));
        assert!(task.done);
        assert!(st.tick_controller.is_pending("2026-10-10", "task_1"));
        assert!(st.conflict_notice.is_none());
    }

    #[test]
    fn scoped_error_clearing_preserves_unrelated_conflict_and_set_error_clears_refreshing() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());

        // Task 1 hits a 409 conflict
        let _ = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        st.apply_tick_conflict("2026-10-10", "task_1");
        assert!(st.conflict_notice.is_some());

        // Ticking and confirming unrelated Task 2 must NOT clear Task 1's conflict notice
        let _ = st.on_tick_clicked("2026-10-10", "task_2").unwrap();
        assert!(st.conflict_notice.is_some());
        st.apply_tick_confirmed(&ScheduleTickResponse {
            saved: true,
            id: "task_2".to_string(),
            date: "2026-10-10".to_string(),
            done: true,
            revision: 2,
        });
        assert!(
            st.conflict_notice.is_some(),
            "confirming task_2 must not clear task_1's conflict notice"
        );

        // Re-ticking task_1 DOES clear task_1's own conflict notice
        let _ = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert!(st.conflict_notice.is_none());

        // set_error(Some(...)) clears refreshing flag
        st.on_refresh_clicked();
        assert!(st.refreshing);
        st.set_error(Some("Network timeout".to_string()));
        assert!(!st.refreshing);
        assert_eq!(st.error.as_deref(), Some("Network timeout"));
    }

    #[test]
    fn mode_transition_disables_navigation_and_ignores_stale_mode_responses() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());
        assert_eq!(st.requested_mode(), ScheduleMode::Day);
        assert!(!st.is_mode_transitioning());

        // Switch Day -> Week
        st.on_mode_selected(ScheduleMode::Week);
        assert!(st.is_mode_transitioning());
        assert_eq!(
            st.drain_actions(),
            vec![ScheduleAction::SetMode(ScheduleMode::Week)]
        );

        // Prev/Next must not emit Day offsets while awaiting Week payload
        st.on_navigate_previous();
        st.on_navigate_next();
        assert!(st.drain_actions().is_empty());

        // Stale Day response is ignored
        st.set_schedule(sample_day_schedule());
        assert!(st.is_mode_transitioning());
        assert_eq!(st.requested_mode(), ScheduleMode::Week);

        // Matching Week response completes transition
        let mut week = sample_day_schedule();
        week.mode = ScheduleMode::Week;
        st.set_schedule(week);
        assert!(!st.is_mode_transitioning());
        assert_eq!(st.loaded_mode(), Some(ScheduleMode::Week));

        st.on_navigate_previous();
        st.on_jump_today();
        st.on_navigate_next();
        st.on_refresh_clicked();
        st.on_open_quick_chat(Some("Add a daily routine: ".to_string()));

        assert_eq!(
            st.drain_actions(),
            vec![
                ScheduleAction::NavigateOffset(-1),
                ScheduleAction::JumpToday,
                ScheduleAction::NavigateOffset(1),
                ScheduleAction::Refresh,
                ScheduleAction::OpenQuickChat {
                    prompt: Some("Add a daily routine: ".to_string()),
                },
            ]
        );

        // Failed Week -> Day switch clears mode transition cleanly instead of stranding a skeleton
        st.on_mode_selected(ScheduleMode::Day);
        assert!(st.is_mode_transitioning());
        st.set_error(Some("Offline".to_string()));
        assert!(!st.is_mode_transitioning());
        assert_eq!(st.requested_mode(), ScheduleMode::Week);
        assert_eq!(st.error.as_deref(), Some("Offline"));
    }

    #[test]
    fn correlated_tick_handlers_drop_untracked_keys_and_equal_rev_superseded_confirmations() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());

        // Stale key when nothing is in flight must be ignored (never corrupt task or set error).
        st.apply_tick_failed_for_key(
            "stale_key_00000000",
            "2026-10-10",
            "task_1",
            Some("err".into()),
        );
        assert!(st.error.is_none());
        assert!(!st.schedule.as_ref().unwrap().days[0].tasks[0].done);

        // Start a tick at rev 2, refresh arrives already at rev 3 (equal to late confirmation rev 3)
        let req = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        let mut refreshed = sample_day_schedule();
        refreshed.days[0].tasks[0].revision = Some(3);
        refreshed.days[0].tasks[0].done = false;
        refreshed.days[0].tasks[0].status = "blocked".to_string();
        st.set_schedule(refreshed);

        // Late confirmation with rev == 3 must drain on scratch without clobbering server truth
        st.apply_tick_confirmed_for_key(
            &req.key,
            &ScheduleTickResponse {
                saved: true,
                id: "task_1".to_string(),
                date: "2026-10-10".to_string(),
                done: true,
                revision: 3,
            },
        );
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert!(!task.done);
        assert_eq!(task.status, "blocked");
        assert_eq!(task.revision, Some(3));

        // set_loading(true) and empty/unready schedule reset stale corner metrics
        st.layout_metrics.has_corner = true;
        st.layout_metrics.corner_screen_bottom = 420.0;
        st.set_loading(true);
        assert!(!st.layout_metrics.has_corner);
        assert_eq!(st.layout_metrics.corner_screen_bottom, 0.0);

        st.layout_metrics.has_corner = true;
        st.layout_metrics.corner_screen_bottom = 420.0;
        let mut empty_sched = sample_day_schedule();
        empty_sched.days.clear();
        st.set_schedule(empty_sched);
        assert!(!st.layout_metrics.has_corner);
        assert_eq!(st.layout_metrics.corner_screen_bottom, 0.0);
    }

    #[test]
    fn two_tick_race_late_failure_does_not_cancel_newer_tick() {
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());

        // 1. Tick 1 starts at rev 2.
        let req1 = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert_eq!(req1.revision, 2);

        // 2. Refresh arrives with rev 4 -> supersedes Tick 1 and releases pending lock.
        let mut refreshed = sample_day_schedule();
        refreshed.days[0].tasks[0].revision = Some(4);
        refreshed.days[0].tasks[0].done = false;
        refreshed.days[0].tasks[0].status = "open".to_string();
        st.set_schedule(refreshed);
        assert!(!st.tick_controller.is_pending("2026-10-10", "task_1"));

        // 3. User starts Tick 2 at rev 4.
        let req2 = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        assert_eq!(req2.revision, 4);
        assert_ne!(req1.key, req2.key);
        assert!(st.tick_controller.is_pending("2026-10-10", "task_1"));

        // 4. Late transient failure arrives for Tick 1 -> must NOT cancel Tick 2 or set error!
        st.apply_tick_failed_for_key(&req1.key, "2026-10-10", "task_1", Some("timeout".into()));
        assert!(st.error.is_none());
        assert!(st.tick_controller.is_pending("2026-10-10", "task_1"));
        assert!(st.schedule.as_ref().unwrap().days[0].tasks[0].done);

        // 5. Tick 2 confirms cleanly at rev 5 with Undo banner.
        st.apply_tick_confirmed_for_key(
            &req2.key,
            &ScheduleTickResponse {
                saved: true,
                id: "task_1".to_string(),
                date: "2026-10-10".to_string(),
                done: true,
                revision: 5,
            },
        );
        let task = &st.schedule.as_ref().unwrap().days[0].tasks[0];
        assert!(task.done);
        assert_eq!(task.revision, Some(5));
        assert_eq!(st.undo_banner().unwrap().revision, 5);
    }

    #[test]
    fn superseded_tick_reconciles_undo_banner_and_surfaces_conflict_after_navigation() {
        // (a) Refresh already includes our own tick (rev 3) -> confirm still creates Undo banner.
        let mut st = ScheduleViewState::from_schedule(sample_day_schedule());
        let req = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        let mut refreshed = sample_day_schedule();
        refreshed.days[0].tasks[0].revision = Some(3);
        refreshed.days[0].tasks[0].done = true;
        refreshed.days[0].tasks[0].status = "done".to_string();
        st.set_schedule(refreshed);

        st.apply_tick_confirmed_for_key(
            &req.key,
            &ScheduleTickResponse {
                saved: true,
                id: "task_1".to_string(),
                date: "2026-10-10".to_string(),
                done: true,
                revision: 3,
            },
        );
        let undo = st
            .undo_banner()
            .expect("Undo banner must appear when refresh already included own tick");
        assert_eq!(undo.revision, 3);
        assert_eq!(undo.original_status, "partial");

        // (b) Refresh already includes our own undo (rev 4) -> confirm still clears stale Undo banner.
        let undo_req = st.on_undo_clicked().unwrap();
        let mut refreshed_undo = sample_day_schedule();
        refreshed_undo.days[0].tasks[0].revision = Some(4);
        refreshed_undo.days[0].tasks[0].done = false;
        refreshed_undo.days[0].tasks[0].status = "partial".to_string();
        st.set_schedule(refreshed_undo);
        assert!(st.undo_banner().is_some());

        st.apply_tick_confirmed_for_key(
            &undo_req.key,
            &ScheduleTickResponse {
                saved: true,
                id: "task_1".to_string(),
                date: "2026-10-10".to_string(),
                done: false,
                revision: 4,
            },
        );
        assert!(
            st.undo_banner().is_none(),
            "stale Undo banner must clear when refresh already included own undo"
        );
        assert!(st.needs_refresh());

        // (c) Conflict after navigating to another day surfaces notice without rolling back.
        let req_nav = st.on_tick_clicked("2026-10-10", "task_1").unwrap();
        let mut other_day = sample_day_schedule();
        other_day.days[0].date = "2026-10-11".to_string();
        other_day.days[0].tasks[0].revision = Some(9);
        st.set_schedule(other_day);
        assert!(st.conflict_notice.is_none());

        st.apply_tick_conflict_for_key(&req_nav.key, "2026-10-10", "task_1");
        assert!(
            st.conflict_notice.is_some(),
            "conflict after navigating away must still surface a notice"
        );
        assert_eq!(st.schedule.as_ref().unwrap().days[0].date, "2026-10-11");
        assert_eq!(st.schedule.as_ref().unwrap().days[0].tasks[0].revision, Some(9));
    }
}
