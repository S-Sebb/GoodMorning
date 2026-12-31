//! Live Web WASM application host controller (`gm_web::host`).
//!
//! Coordinates `gm_app::GoodMorningAppState` with `gm_core::client::GoodMorningClient<BrowserTransport>`
//! over standard browser `fetch` (`js_sys::futures::spawn_local` + `AppHandle::update_if`, ZERO JSPI):
//! - Consumes `gm_web_bridge.js`'s parallel bootstrap prefetch immediately at WASM start,
//! - Resets account state cleanly (`location.reload()`) if `workspace_scope` ever changes,
//! - Executes every `AppCommand`, `BriefingAction`, and `ChatAction` against GoodMorning's Python API,
//! - Merges incremental live previews via `PreviewResponse::apply_preview_update` with stale job/date
//!   guards and transient-error retry,
//! - Polls queued briefing generation (`/api/queue` + `/api/edition/...`) until dispatch or expiry,
//! - Invalidates stale chat polls immediately on chat switch / New Chat while preserving expanded
//!   history limits and retrying transient errors,
//! - Synchronizes `history.pushState` and browser Back/Forward (`popstate` via `App::on_url_change`),
//! - Lazily loads ONLY the active style's WOFF2 fonts, single-size media thumbnails, and active desk
//!   secretary APNG variant (decoded in pure Rust via `load_scaled_with_limits`),
//! - Pauses background polling and desk APNG animation when `document.hidden`.

#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gm_app::{ActiveOverlay, AppCommand, GoodMorningAppState};
use gm_briefing::{BriefingAction, BriefingSource};
use gm_chat::state::generate_page_token;
use gm_chat::{ChatAction, ChatTurnStatus};
use gm_core::appearance::{AppRoute, EditionKind, Locale, StyleKind};
use gm_core::briefing::{BriefingBlock, BriefingRegenerateRequest, OfflineSnapshotResponse};
use gm_core::chat::{
    ChatMode, ChatSendRequest, ChatSettingClaimRequest, ChatStartRequest, DEFAULT_CHAT_LIMIT,
    FormReplyRequest,
};
use gm_core::client::{ApiError, GoodMorningClient};
use gm_core::secondary::{
    AvatarUploadVariant, IdeaCloseRequest, MAX_AVATAR_UPLOAD_BYTES, PushNotificationSettings,
    PushTarget, WidgetTheme,
};
use gm_core::wasm_transport::BrowserTransport;
use gm_ui::assets::{self, AssetRegistry};
use js_sys::futures::spawn_local;
use rune::{AppHandle, Tx};

use crate::browser::{self, OfflineFetchResult, TabWorkspaceState};
use crate::chat_poll::{
    ChatDetail404Outcome, ChatPollMode, DISPATCH_404_GRACE_POLLS, DetailQueueOutcome,
    QueuePollErrorOutcome, QueuePollOutcome, classify_detail_queue_check, classify_queue_poll,
    decide_chat_detail_404, decide_queue_poll_error, is_terminal_poll_error,
    next_chat_poll_after_detail, poll_mode_for_receipt, should_check_queue_after_detail,
};
use crate::routing::{
    ParsedWebLocation, format_web_url, normalize_web_auth_route, parse_web_location_with_default,
    split_url_path_and_query,
};

const PREVIEW_POLL_MS: i32 = 2000;
const QUEUE_POLL_MS: i32 = 2500;
const CHAT_POLL_MS: i32 = 1800;
const ACTIVITY_POLL_ACTIVE_MS: i32 = 2500;
const ACTIVITY_POLL_IDLE_MS: i32 = 10_000;
const POLL_BACKOFF_CAP_MS: i32 = 30_000;
const MAX_POLL_RETRIES: u8 = 8;

fn next_poll_delay_ms(base_ms: i32, failures: u8) -> i32 {
    if failures == 0 {
        return base_ms;
    }
    let shift = (failures - 1).min(4);
    let factor = 1_i32 << shift;
    base_ms.saturating_mul(factor).min(POLL_BACKOFF_CAP_MS)
}

#[derive(Debug, Clone)]
struct PreviewPollState {
    job_id: String,
    kind: EditionKind,
    date: String,
    after: usize,
    epoch: u64,
}

#[derive(Default)]
struct PreviewPollSlot {
    gen_id: u64,
    timer_gen: u64,
    timer: Option<browser::TimeoutHandle>,
    job: Option<PreviewPollState>,
    scheduled: bool,
    consecutive_failures: u8,
    connection_warning: Option<String>,
}

#[derive(Default)]
struct ActivityPollSlot {
    gen_id: u64,
    timer_gen: u64,
    timer: Option<browser::TimeoutHandle>,
    enabled: bool,
    active: bool,
    scheduled: bool,
    in_flight: bool,
    refresh_pending: bool,
    consecutive_failures: u8,
}

#[derive(Debug, Clone)]
struct QueuedBriefingPoll {
    date: String,
    kind: EditionKind,
    epoch: u64,
}

struct WebHost {
    handle: Option<AppHandle<GoodMorningAppState>>,
    csrf: Option<String>,
    workspace_scope: String,
    default_route_hint: Option<String>,
    preserve_cpu: bool,
    preserve_webgl2: bool,
    visible: bool,
    bootstrap_loaded: bool,
    startup_bootstrap_started: bool,
    chats_loaded: bool,
    release_loaded: bool,
    prefetch_started_gen: u64,
    loaded_edition_gm: Option<String>,
    loaded_edition_gn: Option<String>,
    quick_chat_was_open: bool,
    section_picker_was_open: bool,
    last_confirm_leave: bool,
    last_pushed_url: String,
    last_doc_meta: Option<(&'static str, Locale, bool)>,
    last_font_key: Option<(StyleKind, Locale)>,
    in_flight_edition_gm: Option<String>,
    in_flight_edition_gn: Option<String>,
    location_debounce_rev: u64,
    location_debounce_timer: Option<browser::TimeoutHandle>,
    overlay_close_timer_gen: u64,
    overlay_close_timer_target_ms: f64,
    session_gen: u64,
    chat_selection_gen: u64,
    preview_poll_gm: PreviewPollSlot,
    preview_poll_gn: PreviewPollSlot,
    queue_poll_gen: u64,
    queue_poll_timer_gen: u64,
    queue_poll_timer: Option<browser::TimeoutHandle>,
    queued_briefing: Option<QueuedBriefingPoll>,
    queue_poll_scheduled: bool,
    queue_poll_failures: u8,
    queue_connection_warning: Option<String>,
    chat_poll_gen: u64,
    chat_poll_timer_gen: u64,
    chat_poll_timer: Option<browser::TimeoutHandle>,
    chat_poll_id: Option<String>,
    chat_poll_limit: u32,
    chat_poll_mode: ChatPollMode,
    chat_poll_scheduled: bool,
    chat_poll_failures: u8,
    chat_dispatch_404_grace: u8,
    chat_idle_recheck_grace: u8,
    chat_connection_warning: Option<String>,
    activity_poll: ActivityPollSlot,
    pending_phone_pair_poll: Option<(usize, u8, u64)>,
    edition_seq_gm: u64,
    edition_seq_gn: u64,
    schedule_seq: u64,
    chat_list_seq: u64,
    chat_detail_seq: u64,
    letters_seq: u64,
    about_me_seq: u64,
    activity_seq: u64,
    location_seq: u64,
    offline_cache: HashMap<EditionKind, (Option<String>, OfflineSnapshotResponse)>,
    reduced_motion_listener_installed: bool,
}

impl Default for WebHost {
    fn default() -> Self {
        Self {
            handle: None,
            csrf: BrowserTransport::read_page_csrf_token(),
            workspace_scope: String::new(),
            default_route_hint: browser::read_default_route_hint(),
            preserve_cpu: false,
            preserve_webgl2: false,
            visible: !browser::is_document_hidden(),
            bootstrap_loaded: false,
            startup_bootstrap_started: false,
            chats_loaded: false,
            release_loaded: false,
            prefetch_started_gen: 0,
            loaded_edition_gm: None,
            loaded_edition_gn: None,
            quick_chat_was_open: false,
            section_picker_was_open: false,
            last_confirm_leave: false,
            last_pushed_url: String::new(),
            last_doc_meta: None,
            last_font_key: None,
            in_flight_edition_gm: None,
            in_flight_edition_gn: None,
            location_debounce_rev: 0,
            location_debounce_timer: None,
            overlay_close_timer_gen: 0,
            overlay_close_timer_target_ms: 0.0,
            session_gen: 0,
            chat_selection_gen: 0,
            preview_poll_gm: PreviewPollSlot::default(),
            preview_poll_gn: PreviewPollSlot::default(),
            queue_poll_gen: 0,
            queue_poll_timer_gen: 0,
            queue_poll_timer: None,
            queued_briefing: None,
            queue_poll_scheduled: false,
            queue_poll_failures: 0,
            queue_connection_warning: None,
            chat_poll_gen: 0,
            chat_poll_timer_gen: 0,
            chat_poll_timer: None,
            chat_poll_id: None,
            chat_poll_limit: DEFAULT_CHAT_LIMIT,
            chat_poll_mode: ChatPollMode::Detail,
            chat_poll_scheduled: false,
            chat_poll_failures: 0,
            chat_dispatch_404_grace: 0,
            chat_idle_recheck_grace: 0,
            chat_connection_warning: None,
            activity_poll: ActivityPollSlot::default(),
            pending_phone_pair_poll: None,
            edition_seq_gm: 0,
            edition_seq_gn: 0,
            schedule_seq: 0,
            chat_list_seq: 0,
            chat_detail_seq: 0,
            letters_seq: 0,
            about_me_seq: 0,
            activity_seq: 0,
            location_seq: 0,
            offline_cache: HashMap::new(),
            reduced_motion_listener_installed: false,
        }
    }
}

thread_local! {
    static HOST: RefCell<WebHost> = RefCell::new(WebHost::default());
}

fn with_host<R>(f: impl FnOnce(&mut WebHost) -> R) -> R {
    HOST.with(|cell| f(&mut cell.borrow_mut()))
}

fn build_client() -> GoodMorningClient<BrowserTransport> {
    let csrf = with_host(|h| {
        if h.csrf.is_none() {
            h.csrf = BrowserTransport::read_page_csrf_token();
        }
        h.csrf.clone()
    });
    match csrf {
        Some(token) => GoodMorningClient::with_csrf(BrowserTransport::new(), token),
        None => GoodMorningClient::new(BrowserTransport::new()),
    }
}

fn current_handle() -> Option<AppHandle<GoodMorningAppState>> {
    with_host(|h| h.handle.clone())
}

fn current_web_location() -> ParsedWebLocation {
    let (pathname, search) = browser::current_pathname_and_search();
    let hint = with_host(|h| h.default_route_hint.clone());
    parse_web_location_with_default(&pathname, &search, hint.as_deref())
}

fn poll_connection_warning(locale: gm_core::Locale) -> String {
    gm_app::tr_or(
        locale,
        "Connection interrupted — still checking for updates…",
        "连接中断，仍在尝试获取更新…",
    )
}

impl WebHost {
    fn preview_slot(&self, kind: EditionKind) -> &PreviewPollSlot {
        match kind {
            EditionKind::Gm => &self.preview_poll_gm,
            EditionKind::Gn => &self.preview_poll_gn,
        }
    }

    fn preview_slot_mut(&mut self, kind: EditionKind) -> &mut PreviewPollSlot {
        match kind {
            EditionKind::Gm => &mut self.preview_poll_gm,
            EditionKind::Gn => &mut self.preview_poll_gn,
        }
    }
}

fn cancel_chat_polling() {
    with_host(|h| {
        h.chat_detail_seq = h.chat_detail_seq.wrapping_add(1);
        h.chat_poll_gen = h.chat_poll_gen.wrapping_add(1);
        h.chat_poll_timer_gen = h.chat_poll_timer_gen.wrapping_add(1);
        h.chat_poll_timer = None;
        h.chat_poll_id = None;
        h.chat_poll_mode = ChatPollMode::Detail;
        h.chat_poll_scheduled = false;
        h.chat_poll_failures = 0;
        h.chat_dispatch_404_grace = 0;
        h.chat_idle_recheck_grace = 0;
        h.chat_connection_warning = None;
    });
}

fn arm_chat_poll(chat_id: String, limit: u32, mode: ChatPollMode) {
    with_host(|h| {
        h.chat_poll_gen = h.chat_poll_gen.wrapping_add(1);
        h.chat_poll_timer_gen = h.chat_poll_timer_gen.wrapping_add(1);
        h.chat_poll_timer = None;
        h.chat_poll_id = Some(chat_id);
        h.chat_poll_limit = limit;
        h.chat_poll_mode = mode;
        h.chat_poll_scheduled = false;
        h.chat_poll_failures = 0;
        h.chat_dispatch_404_grace = 0;
        h.chat_idle_recheck_grace = 0;
        h.chat_connection_warning = None;
    });
    maybe_schedule_chat_poll();
}

fn cancel_preview_polling_for(kind: EditionKind) {
    with_host(|h| {
        let slot = h.preview_slot_mut(kind);
        slot.gen_id = slot.gen_id.wrapping_add(1);
        slot.timer_gen = slot.timer_gen.wrapping_add(1);
        slot.timer = None;
        slot.job = None;
        slot.scheduled = false;
        slot.consecutive_failures = 0;
        slot.connection_warning = None;
    });
}

fn cancel_queue_polling_for(kind: EditionKind) {
    with_host(|h| {
        if h.queued_briefing.as_ref().is_some_and(|q| q.kind == kind) {
            h.queue_poll_gen = h.queue_poll_gen.wrapping_add(1);
            h.queue_poll_timer_gen = h.queue_poll_timer_gen.wrapping_add(1);
            h.queue_poll_timer = None;
            h.queued_briefing = None;
            h.queue_poll_scheduled = false;
            h.queue_poll_failures = 0;
            h.queue_connection_warning = None;
        }
    });
}

fn cancel_activity_polling() {
    with_host(|h| {
        let slot = &mut h.activity_poll;
        slot.gen_id = slot.gen_id.wrapping_add(1);
        slot.timer_gen = slot.timer_gen.wrapping_add(1);
        slot.timer = None;
        slot.enabled = false;
        slot.scheduled = false;
        slot.in_flight = false;
        slot.refresh_pending = false;
        slot.consecutive_failures = 0;
    });
}

/// Invalidates all in-flight web requests, polls, and cached snapshots when HTTP 401 fires so
/// late responses captured before re-authentication can never repopulate data or clear 401.
fn invalidate_web_session() {
    with_host(|h| {
        h.session_gen = h.session_gen.wrapping_add(1);
        h.bootstrap_loaded = false;
        h.chats_loaded = false;
        h.release_loaded = false;
        h.loaded_edition_gm = None;
        h.loaded_edition_gn = None;
        h.in_flight_edition_gm = None;
        h.in_flight_edition_gn = None;
        h.location_debounce_timer = None;
        h.pending_phone_pair_poll = None;
        h.offline_cache.clear();
        for kind in [EditionKind::Gm, EditionKind::Gn] {
            let slot = h.preview_slot_mut(kind);
            slot.gen_id = slot.gen_id.wrapping_add(1);
            slot.timer_gen = slot.timer_gen.wrapping_add(1);
            slot.timer = None;
            slot.job = None;
            slot.scheduled = false;
            slot.consecutive_failures = 0;
            slot.connection_warning = None;
        }
        h.queue_poll_gen = h.queue_poll_gen.wrapping_add(1);
        h.queue_poll_timer_gen = h.queue_poll_timer_gen.wrapping_add(1);
        h.queue_poll_timer = None;
        h.queued_briefing = None;
        h.queue_poll_scheduled = false;
        h.queue_poll_failures = 0;
        h.queue_connection_warning = None;
        h.chat_detail_seq = h.chat_detail_seq.wrapping_add(1);
        h.chat_poll_gen = h.chat_poll_gen.wrapping_add(1);
        h.chat_poll_timer_gen = h.chat_poll_timer_gen.wrapping_add(1);
        h.chat_poll_timer = None;
        h.chat_poll_id = None;
        h.chat_poll_mode = ChatPollMode::Detail;
        h.chat_poll_scheduled = false;
        h.chat_poll_failures = 0;
        h.chat_dispatch_404_grace = 0;
        h.chat_idle_recheck_grace = 0;
        h.chat_connection_warning = None;
        h.activity_poll.gen_id = h.activity_poll.gen_id.wrapping_add(1);
        h.activity_poll.timer_gen = h.activity_poll.timer_gen.wrapping_add(1);
        h.activity_poll.timer = None;
        h.activity_poll.enabled = false;
        h.activity_poll.active = false;
        h.activity_poll.scheduled = false;
        h.activity_poll.in_flight = false;
        h.activity_poll.refresh_pending = false;
        h.activity_poll.consecutive_failures = 0;
        h.edition_seq_gm = h.edition_seq_gm.wrapping_add(1);
        h.edition_seq_gn = h.edition_seq_gn.wrapping_add(1);
        h.schedule_seq = h.schedule_seq.wrapping_add(1);
        h.chat_list_seq = h.chat_list_seq.wrapping_add(1);
        h.letters_seq = h.letters_seq.wrapping_add(1);
        h.about_me_seq = h.about_me_seq.wrapping_add(1);
        h.activity_seq = h.activity_seq.wrapping_add(1);
        h.location_seq = h.location_seq.wrapping_add(1);
    });
}

fn handle_api_error(state: &mut GoodMorningAppState, err: &ApiError) {
    if matches!(err, ApiError::Unauthorized) {
        invalidate_web_session();
    }
    state.apply_api_error(err);
}

/// Initializes thread-local web host state before `App::run()` starts and kicks off immediate
/// parallel bootstrap consumption so API data arrives alongside first-frame rendering.
pub fn configure_host(
    handle: AppHandle<GoodMorningAppState>,
    initial_loc: ParsedWebLocation,
    initial_style: StyleKind,
    initial_locale: Locale,
) {
    let route = initial_loc.route;
    let install_mql = with_host(|h| {
        h.handle = Some(handle);
        h.preserve_cpu = initial_loc.preserve_cpu;
        h.preserve_webgl2 = initial_loc.preserve_webgl2;
        h.visible = !browser::is_document_hidden();
        h.csrf = BrowserTransport::read_page_csrf_token();
        h.last_font_key = Some((initial_style, initial_locale));
        h.startup_bootstrap_started = true;
        let first = !h.reduced_motion_listener_installed;
        h.reduced_motion_listener_installed = true;
        first
    });
    if install_mql {
        browser::install_reduced_motion_listener(|reduced| {
            let Some(handle) = current_handle() else {
                return;
            };
            handle.update_if(move |state, _tx| {
                if state.prefers_reduced_motion == reduced {
                    return false;
                }
                state.set_reduced_motion(reduced);
                state.sync_desk_animation(state.effective_reduced_motion());
                true
            });
        });
    }
    if let AppRoute::Offline(kind) = route {
        spawn_fetch_offline(kind);
    } else {
        let page = route.bootstrap_page().map(str::to_string);
        spawn_fetch_bootstrap(page, true);
    }
}

/// Called once when Rune's first frame is ready; records telemetry and starts startup fetch if
/// not already started.
pub fn on_app_ready() {
    browser::record_metric_mark("first_frame");
    let already_started = with_host(|h| {
        let prev = h.startup_bootstrap_started;
        h.startup_bootstrap_started = true;
        prev
    });
    if already_started {
        return;
    }
    let Some(handle) = current_handle() else {
        return;
    };
    handle.update_if(|state, tx| {
        tx.instant();
        if let AppRoute::Offline(kind) = state.route {
            spawn_fetch_offline(kind);
            return true;
        }
        let page = state.route.bootstrap_page().map(str::to_string);
        spawn_fetch_bootstrap(page, true);
        true
    });
}

fn edition_needs_fetch(
    state: &GoodMorningAppState,
    kind: EditionKind,
    target_date: Option<&str>,
) -> bool {
    let view = match kind {
        EditionKind::Gm => &state.morning,
        EditionKind::Gn => &state.evening,
    };
    if matches!(view.source, BriefingSource::Error { .. }) {
        return true;
    }
    if matches!(view.source, BriefingSource::LivePreview(_))
        && with_host(|h| h.preview_slot(kind).job.is_none())
    {
        return true;
    }
    let expected = target_date
        .filter(|d| !d.is_empty())
        .or_else(|| state.bootstrap.as_ref().and_then(|b| b.today.as_deref()));
    if let Some(exp) = expected {
        let already_loaded = with_host(|h| match kind {
            EditionKind::Gm => h.loaded_edition_gm.as_deref() == Some(exp),
            EditionKind::Gn => h.loaded_edition_gn.as_deref() == Some(exp),
        });
        if already_loaded {
            return false;
        }
        return view.date() != exp;
    }
    matches!(view.source, BriefingSource::WaitingRoom { .. })
}

/// Called on browser `popstate` / `hashchange` via `App::on_url_change`.
pub fn on_browser_url_change(state: &mut GoodMorningAppState, raw_url: &str, tx: &mut Tx) {
    let (pathname, search) = split_url_path_and_query(raw_url);
    let hint = with_host(|h| h.default_route_hint.clone());
    let parsed = parse_web_location_with_default(pathname, search, hint.as_deref());
    with_host(|h| {
        if parsed.preserve_cpu {
            h.preserve_cpu = true;
        }
        if parsed.preserve_webgl2 {
            h.preserve_webgl2 = true;
        }
        h.last_pushed_url = format_web_url(
            parsed.route,
            parsed.edition_date.as_deref(),
            parsed.chat_id.as_deref(),
            parsed.letter_week.as_deref(),
            h.preserve_cpu,
            h.preserve_webgl2,
        );
    });

    state.overlay = ActiveOverlay::None;
    state.phone_more_open = false;
    state.desktop_more_open = false;
    state.chat.quick_chat_open = false;
    let prev_route = state.route;
    let now_secs = js_sys::Date::now() / 1000.0;
    if prev_route == AppRoute::Chat && parsed.route != AppRoute::Chat {
        state.mark_chat_away(now_secs);
    }
    if prev_route != parsed.route {
        state.navigate(parsed.route);
        // Drop `Navigate` so popstate never pushes back onto browser history, while running data fetches.
        let cmds = state.drain_commands();
        for cmd in cmds {
            if !matches!(cmd, AppCommand::Navigate(_)) {
                execute_command(cmd, state, tx);
            }
        }
    }

    match parsed.route {
        AppRoute::Morning => {
            if edition_needs_fetch(state, EditionKind::Gm, parsed.edition_date.as_deref()) {
                spawn_fetch_edition(parsed.edition_date, EditionKind::Gm, state);
            }
        }
        AppRoute::Evening => {
            if edition_needs_fetch(state, EditionKind::Gn, parsed.edition_date.as_deref()) {
                spawn_fetch_edition(parsed.edition_date, EditionKind::Gn, state);
            }
        }
        AppRoute::Schedule => {
            let mode = parsed
                .schedule_mode
                .unwrap_or_else(|| state.schedule.requested_mode());
            let offset = parsed.schedule_offset.unwrap_or(0);
            state.schedule.mode = mode;
            spawn_fetch_schedule(mode, offset, state);
        }
        AppRoute::Chat => {
            with_host(|h| h.chat_selection_gen = h.chat_selection_gen.wrapping_add(1));
            let now_secs = js_sys::Date::now() / 1000.0;
            if let Some(cid) = parsed.chat_id {
                state.chat_away_since_secs = None;
                cancel_chat_polling();
                state.chat.select_chat(&cid);
                spawn_fetch_chat_detail(cid, state.chat.history_limit, true);
            } else if !with_host(|h| h.chats_loaded) {
                state.maybe_reset_idle_chat_on_enter(now_secs);
                cancel_chat_polling();
                spawn_fetch_chats(state.chat.active_chat_id.clone());
            } else {
                let reset = state.maybe_reset_idle_chat_on_enter(now_secs);
                let target = if reset {
                    None
                } else {
                    state.chat.active_chat_id.clone().or_else(|| {
                        state.chat.list.chats.first().and_then(|top| {
                            let is_act = state.is_chat_active_in_activity(&top.id);
                            let setup_inc = state.is_setup_incomplete();
                            gm_chat::should_auto_resume_chat(top, now_secs, is_act, setup_inc)
                                .then(|| top.id.clone())
                        })
                    })
                };
                if let Some(cid) = target {
                    if state.chat.active_chat_id.as_deref() != Some(cid.as_str()) {
                        state.chat.select_chat(&cid);
                    }
                    if state.chat.detail.as_ref().map(|d| d.chat.as_str()) == Some(cid.as_str()) {
                        if state.chat.detail.as_ref().is_some_and(|d| d.unread) {
                            spawn_mark_chat_seen(cid.clone());
                        }
                        if state.chat.is_queued_for(&cid)
                            || state.chat.turn_status.is_busy()
                            || state
                                .chat
                                .detail
                                .as_ref()
                                .is_some_and(|d| d.state != gm_core::chat::ChatRunState::Idle)
                        {
                            spawn_fetch_chat_detail(cid, state.chat.history_limit, true);
                        } else {
                            cancel_chat_polling();
                        }
                    } else {
                        cancel_chat_polling();
                        spawn_fetch_chat_detail(cid, state.chat.history_limit, true);
                    }
                } else {
                    cancel_chat_polling();
                }
            }
        }
        AppRoute::Letters => {
            if let Some(week) = parsed.letter_week {
                state.select_letter_week(week);
            }
        }
        AppRoute::Offline(kind) => {
            cancel_activity_polling();
            spawn_fetch_offline(kind);
        }
        AppRoute::AboutMe | AppRoute::Initialize => {}
    }

    if !state.is_offline_route()
        && !state.is_unauthorized()
        && with_host(|h| h.bootstrap_loaded && !h.activity_poll.enabled)
    {
        start_activity_polling(state.activity.total_active() > 0);
    }

    sync_document_title_and_meta(state);
    if state.settings.avatar_id == "custom" {
        spawn_sync_custom_avatar_images(state);
    }
    if let Some(code) = parsed.link_code {
        browser::strip_link_query_param();
        state.open_phone_link_code(&code);
    }
    tx.instant();
}

/// Called on browser `visibilitychange` / `pagehide` via `App::on_visibility`.
/// Pauses background polling and APNG animation while hidden so idle CPU stays near 0%.
pub fn on_visibility_change(state: &mut GoodMorningAppState, visible: bool, _tx: &mut Tx) {
    let became_visible = with_host(|h| {
        let prev = h.visible;
        h.visible = visible;
        !prev && visible
    });

    state.host_visible = visible;
    let now_secs = js_sys::Date::now() / 1000.0;
    if !visible && (state.route == AppRoute::Chat || state.is_quick_chat_open()) {
        state.mark_chat_away(now_secs);
        flush_workspace_to_session_storage(state);
    }
    let reduced = browser::prefers_reduced_motion();
    if state.prefers_reduced_motion != reduced {
        state.set_reduced_motion(reduced);
    }
    state.sync_desk_animation(state.effective_reduced_motion());

    if became_visible {
        if (state.route == AppRoute::Chat || state.is_quick_chat_open())
            && state.maybe_reset_idle_chat_on_enter(now_secs)
        {
            cancel_chat_polling();
            flush_workspace_to_session_storage(state);
        }
        // Reset backoff counters and cancel any long backoff timers so returning to a tab retries
        // promptly instead of waiting up to 30 seconds.
        with_host(|h| {
            for kind in [EditionKind::Gm, EditionKind::Gn] {
                let slot = h.preview_slot_mut(kind);
                if slot.consecutive_failures > 0 {
                    slot.consecutive_failures = 0;
                    slot.timer_gen = slot.timer_gen.wrapping_add(1);
                    slot.timer = None;
                    slot.scheduled = false;
                }
            }
            if h.queue_poll_failures > 0 {
                h.queue_poll_failures = 0;
                h.queue_poll_timer_gen = h.queue_poll_timer_gen.wrapping_add(1);
                h.queue_poll_timer = None;
                h.queue_poll_scheduled = false;
            }
            if h.chat_poll_failures > 0 {
                h.chat_poll_failures = 0;
                h.chat_poll_timer_gen = h.chat_poll_timer_gen.wrapping_add(1);
                h.chat_poll_timer = None;
                h.chat_poll_scheduled = false;
            }
        });
        maybe_schedule_preview_poll(EditionKind::Gm);
        maybe_schedule_preview_poll(EditionKind::Gn);
        maybe_schedule_queue_poll();
        maybe_schedule_chat_poll();
        kick_activity_poll();
        if let Some((initial_count, attempt, session_gen)) =
            with_host(|h| h.pending_phone_pair_poll.take())
        {
            spawn_poll_linked_phones_after_pair(initial_count, attempt, session_gen);
        }
    }
}

/// Called synchronously on `pagehide` / app exit via `App::on_quit`.
pub fn on_app_quit(state: &mut GoodMorningAppState, _tx: &mut Tx) {
    flush_workspace_to_session_storage(state);
}

/// Main Rune `AppSpec::poll` hook: drains `GoodMorningAppState` commands, runs location debounce
/// arming, updates `beforeunload` unsent-draft protection, lazily triggers Pixel/CJK fonts and
/// active desk APNG load, and syncs document title/metadata.
pub fn poll_app(state: &mut GoodMorningAppState, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    state.host_now_ms = now * 1000.0;

    // 1. Live typing inside Location modal arms a single resettable 350ms browser debounce timer.
    if state.overlay == ActiveOverlay::Location {
        if state.location.sync_query_from_edit() {
            changed = true;
        }
        if state.location.pending_debounce_query.is_some() {
            arm_location_debounce_timer(
                state.location.search_revision,
                state.location.debounce_remaining_ms,
            );
        } else {
            clear_location_debounce_timer();
        }
    } else {
        clear_location_debounce_timer();
    }

    // 2. Auto-load chats when Quick Chat drawer opens for the first time, and note smooth close
    // across Quick Chat, the Briefing Sections picker drawer and the evening check-in.
    let qc_open = state.is_quick_chat_open();
    let sp_open = state.is_section_picker_open() || state.is_checkin_modal_visible();
    let (opened_qc, closed_qc, closed_sp) = with_host(|h| {
        let opened = qc_open && !h.quick_chat_was_open;
        let closed_q = !qc_open && h.quick_chat_was_open;
        let closed_s = !sp_open && h.section_picker_was_open;
        h.quick_chat_was_open = qc_open;
        h.section_picker_was_open = sp_open;
        (opened, closed_q, closed_s)
    });
    let now_secs = js_sys::Date::now() / 1000.0;
    if opened_qc {
        if state.maybe_reset_idle_chat_on_enter(now_secs) {
            cancel_chat_polling();
            flush_workspace_to_session_storage(state);
        }
        if !with_host(|h| h.chats_loaded) {
            spawn_fetch_chats(None);
        } else if let Some(cid) = state.chat.active_chat_id.clone()
            && (state.chat.detail.is_none()
                || (state.chat.turn_status == ChatTurnStatus::Idle
                    && with_host(|h| h.chat_poll_id.as_deref() != Some(cid.as_str()))))
        {
            // Recover queued new chats whose prefetch hit 404 or queued follow-ups on re-open.
            spawn_fetch_chat_detail(cid, state.chat.history_limit, true);
        }
    }
    if closed_qc {
        state.mark_chat_away(now_secs);
        flush_workspace_to_session_storage(state);
    }
    if closed_qc || (closed_sp && !state.is_overlay_closing()) {
        state.note_overlay_closed();
    }
    if state.is_overlay_closing() {
        arm_overlay_close_timer(state.overlay_closing_until_ms, state.host_now_ms);
    } else if state.overlay_closing_until_ms <= 0.0 {
        with_host(|h| h.overlay_close_timer_target_ms = 0.0);
    }

    // 3. Drain and execute every typed `AppCommand`.
    let commands = state.drain_commands();
    if !commands.is_empty() {
        changed = true;
        let fetch_gm = commands.iter().any(|c| {
            matches!(
                c,
                AppCommand::FetchEdition {
                    kind: EditionKind::Gm,
                    ..
                }
            )
        });
        let fetch_gn = commands.iter().any(|c| {
            matches!(
                c,
                AppCommand::FetchEdition {
                    kind: EditionKind::Gn,
                    ..
                }
            )
        });
        for cmd in commands {
            let skip_nav_fetch = match cmd {
                AppCommand::Navigate(AppRoute::Morning) => fetch_gm,
                AppCommand::Navigate(AppRoute::Evening) => fetch_gn,
                _ => false,
            };
            execute_command_inner(cmd, state, tx, skip_nav_fetch);
        }
    }

    // 4. Trigger automatic `tap: false` setting claims when an owned chat turn finishes.
    let auto_claims = state.chat.pending_auto_claims();
    for action in auto_claims {
        changed = true;
        execute_chat_action(action, state, tx);
    }

    // 5. Sync `beforeunload` leave-site guard strictly while unsaved edits exist.
    let dirty = has_unsent_drafts(state);
    let dirty_changed = with_host(|h| {
        if h.last_confirm_leave != dirty {
            h.last_confirm_leave = dirty;
            true
        } else {
            false
        }
    });
    if dirty_changed {
        tx.set_confirm_leave(dirty);
    }

    // 6. Lazily load Pixel display fonts (and `fusion-pixel-zh.woff2` ONLY for Pixel + zh-CN).
    ensure_active_style_fonts(state);

    // 7. Synchronize animation playback strictly on state transitions (reduced-motion is synced
    // once at startup, via MediaQueryList `"change"`, and on `visibilitychange`, avoiding
    // per-frame `window.matchMedia(...)` JS interop; desk APNGs render via browser-native
    // `El::web_image_fit` with zero WASM main-thread decoding).
    state.sync_desk_animation(state.effective_reduced_motion());

    // 8. Keep `document.title` and `<html lang data-edition>` synchronized.
    sync_document_title_and_meta(state);

    // 9. Automatically fall back from any errored `small_src` thumbnail to full `src`.
    if sync_errored_briefing_media_fallbacks(state) {
        changed = true;
    }

    changed
}

fn ensure_active_style_fonts(state: &GoodMorningAppState) {
    let key = (state.appearance.style, state.locale);
    let needs_check = with_host(|h| {
        if h.last_font_key == Some(key) {
            false
        } else {
            h.last_font_key = Some(key);
            true
        }
    });
    if needs_check {
        assets::ensure_web_style_fonts(
            state.appearance.style == StyleKind::Pixel,
            state.locale == Locale::ZhCn,
            "/",
        );
    }
}

/// Returns `true` when the user has unsent chat composer text, staged attachments, or an open
/// dirty About Me editor — driving `beforeunload` protection cleanly without hurting bfcache.
pub fn has_unsent_drafts(state: &GoodMorningAppState) -> bool {
    if !state.chat.composer.text.trim().is_empty() || !state.chat.pending_attachments.is_empty() {
        return true;
    }
    if state
        .chat
        .drafts
        .values()
        .any(|d| !d.text.trim().is_empty() || !d.attachments.is_empty())
    {
        return true;
    }
    if !state.about_me.saved_drafts.is_empty() {
        return true;
    }
    if let Some(edit) = state.about_me.active_edit.as_ref()
        && edit.text.text != edit.original_value
    {
        return true;
    }
    false
}

/// Called by the JS bridge when the user selects a file, pastes an image, or drops a file onto
/// the page: stages the upload inside `GoodMorningAppState.chat`, streams raw bytes to
/// `POST /api/chat-uploads/<32-hex>?name=...` (`application/octet-stream`), and updates UI state.
pub async fn handle_browser_file_upload(file: web_sys::File) -> Result<String, String> {
    let filename = {
        let n = file.name();
        if n.trim().is_empty() {
            "attachment.bin".to_string()
        } else {
            n
        }
    };
    let mime = {
        let m = file.type_();
        (!m.trim().is_empty()).then_some(m)
    };
    let size = file.size().max(0.0) as u64;
    let upload_id = generate_page_token();

    let csrf = with_host(|h| {
        if h.csrf.is_none() {
            h.csrf = BrowserTransport::read_page_csrf_token();
        }
        h.csrf.clone()
    })
    .ok_or_else(|| "Missing CSRF token — reload the page and try again.".to_string())?;
    let session_gen = with_host(|h| h.session_gen);

    let handle = current_handle().ok_or_else(|| "App is not ready yet.".to_string())?;
    let origin_chat: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));
    let origin_chat_stage = origin_chat.clone();
    let uid_stage = upload_id.clone();
    let name_stage = filename.clone();
    let mime_stage = mime.clone();
    handle.update_if(move |state, _tx| {
        if state.route != AppRoute::Chat && !state.is_offline_route() && !state.is_quick_chat_open()
        {
            state.open_quick_chat(None);
        }
        if let Ok(mut guard) = origin_chat_stage.lock() {
            *guard = state.chat.active_chat_id.clone();
        }
        state
            .chat
            .stage_upload(uid_stage, name_stage, size, mime_stage, None);
        true
    });

    let blob: &web_sys::Blob = file.as_ref();
    let transport = BrowserTransport::new();
    match transport
        .upload_blob_same_origin_with_raw(&upload_id, &filename, blob, &csrf)
        .await
    {
        Ok((resp, raw_json)) => {
            let origin = origin_chat.lock().ok().and_then(|guard| guard.clone());
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen) {
                    return false;
                }
                state.chat.on_upload_completed(origin.as_deref(), &resp);
                let img_url = resp.image_url();
                if resp.is_image()
                    && img_url.starts_with('/')
                    && let Some(reg) = state.assets.as_ref()
                {
                    let img = reg.cache.url(&img_url, 120.0, 2.0);
                    state.chat.register_attachment_thumbnail(&resp.id, img);
                }
                true
            });
            Ok(raw_json)
        }
        Err(err) => {
            let origin = origin_chat.lock().ok().and_then(|guard| guard.clone());
            let msg = err.to_string();
            let err_for_ui = msg.clone();
            let uid_fail = upload_id.clone();
            let api_err = err.clone();
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen) {
                    return false;
                }
                handle_api_error(state, &api_err);
                state
                    .chat
                    .on_upload_failed(origin.as_deref(), &uid_fail, err_for_ui);
                true
            });
            Err(msg)
        }
    }
}

/// Uploads a custom secretary avatar `File` picked from Settings → Account to
/// `POST /api/avatar/upload/{day|night|profile}` (`application/octet-stream` + `X-Briefing-CSRF`).
pub async fn handle_browser_avatar_upload(
    variant_raw: String,
    file: web_sys::File,
) -> Result<String, String> {
    let Some(variant) = AvatarUploadVariant::from_str_code(&variant_raw) else {
        return Err("Invalid avatar upload slot.".to_string());
    };
    let handle = current_handle().ok_or_else(|| "App is not ready yet.".to_string())?;
    let size = file.size();
    if size <= 0.0 || size > MAX_AVATAR_UPLOAD_BYTES as f64 {
        let msg = "Avatar images must be 5 MB or smaller.".to_string();
        handle.update_if(move |state, _tx| {
            let localized = gm_app::tr(state.locale, "Avatar images must be 5 MB or smaller.");
            state.apply_avatar_failed(localized);
            true
        });
        return Err(msg);
    }
    let csrf = with_host(|h| {
        if h.csrf.is_none() {
            h.csrf = BrowserTransport::read_page_csrf_token();
        }
        h.csrf.clone()
    })
    .ok_or_else(|| "Missing CSRF token — reload the page and try again.".to_string())?;
    let session_gen = with_host(|h| h.session_gen);

    handle.update_if(|state, _tx| {
        state.mark_avatar_uploading();
        true
    });

    let blob: &web_sys::Blob = file.as_ref();
    let transport = BrowserTransport::new();
    match transport
        .upload_avatar_blob_same_origin_with_raw(variant, blob, &csrf)
        .await
    {
        Ok((resp, raw_json)) => {
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen) {
                    return false;
                }
                state.apply_avatar_upload_complete(resp);
                spawn_sync_custom_avatar_images(state);
                true
            });
            Ok(raw_json)
        }
        Err(err) => {
            let raw_msg = match &err {
                ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                    Some(message.clone())
                }
                _ => None,
            };
            let ret_err = raw_msg.clone().unwrap_or_else(|| {
                "Avatar could not be uploaded. Use a PNG, JPEG or WebP image up to 5 MB."
                    .to_string()
            });
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen) {
                    return false;
                }
                handle_api_error(state, &err);
                let localized = match raw_msg {
                    Some(ref m) => gm_app::tr(state.locale, m),
                    None => gm_app::tr(
                        state.locale,
                        "Avatar could not be uploaded. Use a PNG, JPEG or WebP image up to 5 MB.",
                    ),
                };
                state.apply_avatar_failed(localized);
                true
            });
            Err(ret_err)
        }
    }
}

fn custom_avatar_url_triple(
    state: &GoodMorningAppState,
) -> (Option<String>, Option<String>, Option<String>) {
    let Some(custom) = state.settings.avatars.iter().find(|a| a.id == "custom") else {
        return (None, None, None);
    };
    let clean = |opt: &Option<String>| {
        opt.as_deref()
            .filter(|u| u.starts_with('/') && !u.starts_with("//"))
            .map(str::to_string)
    };
    (
        clean(&custom.day),
        clean(&custom.night),
        clean(&custom.profile),
    )
}

fn spawn_sync_custom_avatar_images(state: &mut GoodMorningAppState) {
    let urls = custom_avatar_url_triple(state);
    if urls == (None, None, None) {
        if state.settings.custom_avatar_urls != (None, None, None) {
            state.set_custom_avatar_images(None, None, None, (None, None, None));
        }
        return;
    }

    let is_custom = state.settings.avatar_id == "custom";
    let settings_open = state.overlay == ActiveOverlay::Settings;
    if !is_custom && !settings_open {
        // Avoid eagerly fetching/decoding unused custom avatar variants when a built-in avatar
        // is active and Settings is closed.
        return;
    }

    let is_night = state.effective_is_night();
    let (day_url, night_url, profile_url) = urls.clone();
    // Determine only the URLs needed right now:
    // - When `avatar_id != "custom"` (Settings preview only): fetch the single preview slot
    //   (`profile`, falling back to `day` or `night`).
    // - When `avatar_id == "custom"`: fetch `profile` plus the currently active time-of-day desk
    //   variant (falling back to the opposite time-of-day only if the preferred slot is absent).
    let mut want_day = false;
    let mut want_night = false;
    let mut want_profile = false;
    if is_custom {
        want_profile = profile_url.is_some();
        if is_night {
            if night_url.is_some() {
                want_night = true;
            } else if day_url.is_some() {
                want_day = true;
            }
        } else if day_url.is_some() {
            want_day = true;
        } else if night_url.is_some() {
            want_night = true;
        }
    } else if settings_open {
        if profile_url.is_some() {
            want_profile = true;
        } else if day_url.is_some() {
            want_day = true;
        } else if night_url.is_some() {
            want_night = true;
        }
    }

    let same_day_url = state.settings.custom_avatar_urls.0 == day_url;
    let same_night_url = state.settings.custom_avatar_urls.1 == night_url;
    let same_profile_url = state.settings.custom_avatar_urls.2 == profile_url;

    let need_day = want_day && !(same_day_url && state.settings.custom_avatar_day.is_some());
    let need_night =
        want_night && !(same_night_url && state.settings.custom_avatar_night.is_some());
    let need_profile =
        want_profile && !(same_profile_url && state.settings.custom_avatar_profile.is_some());

    if !need_day && !need_night && !need_profile {
        state.sync_custom_avatar_to_views();
        return;
    }
    let Some(handle) = current_handle() else {
        return;
    };

    let mut urls_to_fetch: Vec<String> = Vec::new();
    let mut push_unique = |opt: &Option<String>| {
        if let Some(u) = opt
            && !urls_to_fetch.contains(u)
        {
            urls_to_fetch.push(u.clone());
        }
    };
    if need_day {
        push_unique(&day_url);
    }
    if need_night {
        push_unique(&night_url);
    }
    if need_profile {
        push_unique(&profile_url);
    }

    let session_gen = with_host(|h| h.session_gen);
    spawn_local(async move {
        let mut fetched: HashMap<String, Arc<[u8]>> = HashMap::new();
        for url in urls_to_fetch {
            if let Ok(bytes) = browser::fetch_bytes_same_origin(&url).await
                && !bytes.is_empty()
            {
                fetched.insert(url, Arc::<[u8]>::from(bytes));
            }
        }
        if fetched.is_empty() {
            return;
        }
        handle.update_if(move |state, _tx| {
            if with_host(|h| h.session_gen != session_gen) {
                return false;
            }
            let Some(reg) = state.assets.as_ref() else {
                return false;
            };
            let prev_urls = state.settings.custom_avatar_urls.clone();
            let day_img = if let Some(b) = day_url.as_ref().and_then(|u| fetched.get(u)) {
                Some(reg.cache.load_scaled(b.clone(), 256.0, 2.0))
            } else if prev_urls.0 == day_url {
                state.settings.custom_avatar_day.clone()
            } else {
                None
            };
            let night_img = if let Some(b) = night_url.as_ref().and_then(|u| fetched.get(u)) {
                Some(reg.cache.load_scaled(b.clone(), 256.0, 2.0))
            } else if prev_urls.1 == night_url {
                state.settings.custom_avatar_night.clone()
            } else {
                None
            };
            let profile_img = if let Some(b) = profile_url.as_ref().and_then(|u| fetched.get(u)) {
                Some(reg.cache.load_scaled(b.clone(), 128.0, 2.0))
            } else if prev_urls.2 == profile_url {
                state.settings.custom_avatar_profile.clone()
            } else {
                None
            };
            state.set_custom_avatar_images(day_img, night_img, profile_img, urls);
            true
        });
    });
}

// ---------------------------------------------------------------------------
// Command Execution
// ---------------------------------------------------------------------------

fn execute_command(cmd: AppCommand, state: &mut GoodMorningAppState, tx: &mut Tx) {
    execute_command_inner(cmd, state, tx, false);
}

fn execute_command_inner(
    cmd: AppCommand,
    state: &mut GoodMorningAppState,
    tx: &mut Tx,
    skip_nav_edition_fetch: bool,
) {
    match cmd {
        AppCommand::Navigate(route) => {
            push_route_url(
                tx,
                route,
                None,
                state.chat.active_chat_id.as_deref(),
                state.letters.selected_week.as_deref(),
            );
            flush_workspace_to_session_storage(state);
            if matches!(route, AppRoute::Offline(_)) {
                cancel_activity_polling();
            } else if !state.is_unauthorized()
                && with_host(|h| h.bootstrap_loaded && !h.activity_poll.enabled)
            {
                start_activity_polling(state.activity.total_active() > 0);
            }
            if state.settings.avatar_id == "custom" {
                spawn_sync_custom_avatar_images(state);
            }
            match route {
                AppRoute::Morning => {
                    // If user previously viewed an archive date `/d/<past>/gm`, clicking Morning
                    // returns to today's edition!
                    if !skip_nav_edition_fetch && edition_needs_fetch(state, EditionKind::Gm, None)
                    {
                        spawn_fetch_edition(None, EditionKind::Gm, state);
                    } else if with_host(|h| h.preview_slot(EditionKind::Gm).job.is_none())
                        && let Some(job) = state.morning.active_job()
                        && matches!(
                            job.state.as_str(),
                            "starting" | "running" | "preflight" | "waiting"
                        )
                        && let Some(job_id) = job.id.clone()
                    {
                        let date = state.morning.date().to_string();
                        start_preview_polling(job_id, EditionKind::Gm, date, -1);
                    }
                }
                AppRoute::Evening => {
                    if !skip_nav_edition_fetch && edition_needs_fetch(state, EditionKind::Gn, None)
                    {
                        spawn_fetch_edition(None, EditionKind::Gn, state);
                    } else if with_host(|h| h.preview_slot(EditionKind::Gn).job.is_none())
                        && let Some(job) = state.evening.active_job()
                        && matches!(
                            job.state.as_str(),
                            "starting" | "running" | "preflight" | "waiting"
                        )
                        && let Some(job_id) = job.id.clone()
                    {
                        let date = state.evening.date().to_string();
                        start_preview_polling(job_id, EditionKind::Gn, date, -1);
                    }
                }
                AppRoute::Chat => {
                    let now_secs = js_sys::Date::now() / 1000.0;
                    if !with_host(|h| h.chats_loaded) {
                        state.maybe_reset_idle_chat_on_enter(now_secs);
                        spawn_fetch_chats(state.chat.active_chat_id.clone());
                    } else {
                        let reset = state.maybe_reset_idle_chat_on_enter(now_secs);
                        let target = if reset {
                            None
                        } else {
                            state.chat.active_chat_id.clone().or_else(|| {
                                state.chat.list.chats.first().and_then(|top| {
                                    let is_act = state.is_chat_active_in_activity(&top.id);
                                    let setup_inc = state.is_setup_incomplete();
                                    gm_chat::should_auto_resume_chat(
                                        top, now_secs, is_act, setup_inc,
                                    )
                                    .then(|| top.id.clone())
                                })
                            })
                        };
                        if let Some(cid) = target {
                            if state.chat.active_chat_id.as_deref() != Some(cid.as_str()) {
                                state.chat.select_chat(&cid);
                            }
                            if state.chat.detail.as_ref().map(|d| d.chat.as_str())
                                == Some(cid.as_str())
                            {
                                if state.chat.detail.as_ref().is_some_and(|d| d.unread) {
                                    spawn_mark_chat_seen(cid.clone());
                                }
                                if state.chat.is_queued_for(&cid)
                                    || state.chat.turn_status.is_busy()
                                    || state.chat.detail.as_ref().is_some_and(|d| {
                                        d.state != gm_core::chat::ChatRunState::Idle
                                    })
                                {
                                    spawn_fetch_chat_detail(cid, state.chat.history_limit, true);
                                }
                            } else {
                                cancel_chat_polling();
                                spawn_fetch_chat_detail(cid, state.chat.history_limit, true);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        AppCommand::StartInitializeChat => {
            cancel_chat_polling();
            push_route_url(tx, AppRoute::Initialize, None, None, None);
            spawn_fetch_chats(None);
        }
        AppCommand::OpenChat { chat_id } => {
            with_host(|h| h.chat_selection_gen = h.chat_selection_gen.wrapping_add(1));
            cancel_chat_polling();
            push_route_url(tx, AppRoute::Chat, None, Some(&chat_id), None);
            spawn_fetch_chat_detail(chat_id, state.chat.history_limit, true);
        }
        AppCommand::FetchBootstrap { page } => {
            spawn_fetch_bootstrap(page, true);
        }
        AppCommand::FetchEdition { date, kind } => {
            if let Some(d) = date.as_deref() {
                let route = match kind {
                    EditionKind::Gm => AppRoute::Morning,
                    EditionKind::Gn => AppRoute::Evening,
                };
                let is_today = state.bootstrap.as_ref().and_then(|b| b.today.as_deref()) == Some(d);
                push_route_url(tx, route, (!is_today).then_some(d), None, None);
            }
            spawn_fetch_edition(date, kind, state);
        }
        AppCommand::FetchPreview { job_id, after } => {
            let kind = match state.route {
                AppRoute::Evening => EditionKind::Gn,
                _ => EditionKind::Gm,
            };
            let date = current_briefing_date(state, kind).unwrap_or_default();
            start_preview_polling(job_id, kind, date, after.map_or(-1, |n| n as i32));
        }
        AppCommand::FetchOffline(kind) => {
            cancel_activity_polling();
            push_route_url(tx, AppRoute::Offline(kind), None, None, None);
            spawn_fetch_offline(kind);
        }
        AppCommand::FetchSchedule { mode, offset } => {
            spawn_fetch_schedule(mode, offset, state);
        }
        AppCommand::SubmitScheduleTick(req) => {
            spawn_submit_schedule_tick(req);
        }
        AppCommand::FetchLetters => {
            spawn_fetch_letters(None);
        }
        AppCommand::FetchLetter { week } => {
            state.letters.selected_week = Some(week.clone());
            push_route_url(tx, AppRoute::Letters, None, None, Some(&week));
            spawn_fetch_letters(Some(week));
        }
        AppCommand::FetchAboutMe => {
            spawn_fetch_about_me();
        }
        AppCommand::SaveAboutMe(req) => {
            spawn_save_about_me(req);
        }
        AppCommand::FetchActivity => {
            if with_host(|h| h.activity_poll.enabled) {
                kick_activity_poll();
            } else if !state.is_offline_route() && !state.is_unauthorized() {
                spawn_fetch_activity();
            }
        }
        AppCommand::SearchLocation { query } => {
            spawn_search_location(query);
        }
        AppCommand::SaveLocation(req) => {
            spawn_save_location(req);
        }
        AppCommand::SaveAppearance(appearance) => {
            spawn_save_appearance(appearance);
        }
        AppCommand::SaveLanguage(locale) => {
            spawn_save_language(locale);
        }
        AppCommand::SaveTemperatureUnit(unit) => {
            browser::write_temp_unit(unit);
        }
        AppCommand::FetchReleaseInfo => {
            spawn_fetch_release_info();
        }
        AppCommand::MarkReleaseSeen { version } => {
            spawn_mark_release_seen(version);
        }
        AppCommand::OpenExternalUrl(url) => {
            if gm_app::is_safe_external_url(&url) {
                let _ = rune::web::open_url(&url);
            }
        }
        AppCommand::OpenAuthRoute(route) => {
            if let Some(normalized) = normalize_web_auth_route(&route) {
                if normalized == "/logout" {
                    spawn_sign_out();
                } else {
                    browser::navigate_same_origin_top(normalized);
                }
            }
        }
        AppCommand::SignOut => {
            spawn_sign_out();
        }
        AppCommand::TogglePushNotifications(enable) => {
            let public_key = state
                .bootstrap
                .as_ref()
                .and_then(|b| b.gateway.push.public_key.clone());
            let (csrf, session_gen) =
                with_host(|h| (h.csrf.clone().unwrap_or_default(), h.session_gen));
            let hosted = state.is_hosted();
            spawn_local(async move {
                match browser::toggle_push_notifications(enable, public_key.as_deref(), &csrf).await
                {
                    Ok(actual) => {
                        let dev_id = if actual {
                            browser::current_push_device_id().await
                        } else {
                            None
                        };
                        if let Some(handle) = current_handle() {
                            handle.update_if(move |state, _tx| {
                                if with_host(|h| h.session_gen != session_gen) {
                                    return false;
                                }
                                state.set_current_push_device_id(dev_id);
                                state.apply_push_saved(actual);
                                if hosted {
                                    spawn_fetch_push_overview();
                                }
                                true
                            });
                        }
                    }
                    Err(err) => {
                        if let Some(handle) = current_handle() {
                            handle.update_if(move |state, _tx| {
                                if with_host(|h| h.session_gen != session_gen) {
                                    return false;
                                }
                                state.apply_push_failed(err);
                                true
                            });
                        }
                    }
                }
            });
        }
        AppCommand::FetchSettingsOverview => {
            spawn_sync_custom_avatar_images(state);
            spawn_fetch_avatar_settings();
            if state.is_hosted() {
                spawn_sync_push_subscription();
                spawn_fetch_push_overview();
            }
        }
        AppCommand::SelectAvatar(id) => {
            spawn_select_avatar(id);
        }
        AppCommand::PickAvatarUpload { variant } => {
            browser::trigger_avatar_picker(variant);
        }
        AppCommand::SavePushSettings { target, settings } => {
            spawn_save_push_settings(target, settings);
        }
        AppCommand::RemovePushDevice { target, is_current } => {
            let link_disabled_settings = match &target {
                PushTarget::Link(id) => state
                    .settings
                    .app_links
                    .iter()
                    .find(|l| &l.id == id)
                    .map(|l| (l.label.clone(), l.settings.with_all_disabled())),
                PushTarget::Device(id) => state
                    .settings
                    .push_devices
                    .iter()
                    .find(|d| &d.id == id)
                    .map(|d| (d.label.clone(), d.settings.clone())),
            };
            spawn_remove_push_device(target, is_current, link_disabled_settings);
        }
        AppCommand::LinkPhone { code } => {
            spawn_link_phone(code);
        }
        AppCommand::UnlinkPhone { id } => {
            spawn_unlink_phone(id);
        }
        AppCommand::SaveWidgetTheme { link_id, theme } => {
            spawn_save_widget_theme(link_id, theme);
        }
        AppCommand::Briefing(action) => execute_briefing_action(action, state),
        AppCommand::Chat(action) => execute_chat_action(action, state, tx),
    }
}

fn spawn_fetch_avatar_settings() {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.get_avatar_settings().await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_avatar_overview(resp);
                    spawn_sync_custom_avatar_images(state);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.settings.loading_overview = false;
                    handle_api_error(state, &err);
                    true
                });
            }
        }
    });
}

fn spawn_select_avatar(avatar_id: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.select_avatar(&avatar_id).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_avatar_saved(resp.avatar);
                    spawn_sync_custom_avatar_images(state);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let msg = gm_app::tr(state.locale, "Avatar could not be saved. Try again.");
                    state.apply_avatar_failed(msg);
                    true
                });
            }
        }
    });
}

fn spawn_fetch_push_overview() {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        let dev_id = browser::current_push_device_id().await;
        match client.get_push_overview().await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.set_current_push_device_id(dev_id);
                    state.apply_push_overview(resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.settings.loading_overview = false;
                    handle_api_error(state, &err);
                    true
                });
            }
        }
    });
}

fn spawn_save_push_settings(target: PushTarget, settings: PushNotificationSettings) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.save_push_settings(&target, &settings).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_push_settings_saved(&target, resp.settings);
                    true
                });
            }
            Err(err) => {
                let raw_msg = match &err {
                    ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                        Some(message.clone())
                    }
                    _ => None,
                };
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let localized = match raw_msg {
                        Some(ref m) => gm_app::tr(state.locale, m),
                        None => gm_app::tr(
                            state.locale,
                            "Notification settings could not be saved. Try again.",
                        ),
                    };
                    state.apply_push_settings_failed(localized);
                    true
                });
            }
        }
    });
}

fn spawn_remove_push_device(
    target: PushTarget,
    is_current: bool,
    info: Option<(String, PushNotificationSettings)>,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let (csrf, session_gen) = with_host(|h| (h.csrf.clone().unwrap_or_default(), h.session_gen));
    let client = build_client();
    let label = info.as_ref().map(|(l, _)| l.clone());
    spawn_local(async move {
        enum RemoveErr {
            Api(ApiError),
            Bridge(String),
        }
        let res: Result<(), RemoveErr> = match &target {
            PushTarget::Device(_) if is_current => {
                browser::toggle_push_notifications(false, None, &csrf)
                    .await
                    .map(|_| ())
                    .map_err(RemoveErr::Bridge)
            }
            PushTarget::Device(id) => client
                .remove_push_device(id)
                .await
                .map(|_| ())
                .map_err(RemoveErr::Api),
            PushTarget::Link(_) => {
                let disabled = info
                    .map(|(_, s)| s)
                    .unwrap_or_else(|| PushNotificationSettings::default().with_all_disabled());
                client
                    .save_push_settings(&target, &disabled)
                    .await
                    .map(|_| ())
                    .map_err(RemoveErr::Api)
            }
        };
        match res {
            Ok(()) => {
                if with_host(|h| h.session_gen != session_gen) {
                    return;
                }
                let overview_res = client.get_push_overview().await;
                let dev_id = browser::current_push_device_id().await;
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    if is_current && matches!(target, PushTarget::Device(_)) {
                        state.settings.push_enabled = false;
                        state.settings.confirmed_push_enabled = false;
                    }
                    state.set_current_push_device_id(dev_id);
                    match overview_res {
                        Ok(ov) => state.apply_push_overview(ov),
                        Err(err) => handle_api_error(state, &err),
                    }
                    state.apply_push_device_removed(label.as_deref());
                    true
                });
            }
            Err(RemoveErr::Api(err)) => {
                let raw_msg = match &err {
                    ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                        Some(message.clone())
                    }
                    _ => None,
                };
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let localized = match raw_msg {
                        Some(ref m) => gm_app::tr(state.locale, m),
                        None => gm_app::tr(
                            state.locale,
                            "Notification settings could not be saved. Try again.",
                        ),
                    };
                    state.apply_push_device_remove_failed(localized);
                    true
                });
            }
            Err(RemoveErr::Bridge(msg)) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    let localized = gm_app::tr(state.locale, &msg);
                    state.apply_push_device_remove_failed(localized);
                    true
                });
            }
        }
    });
}

fn spawn_link_phone(code: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.link_phone(&code).await {
            Ok(resp) => {
                let initial_count = resp.links.len();
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_phone_linked(resp);
                    // The phone claims its token a few seconds later; poll /api/app/links briefly.
                    browser::set_timeout(3000, move || {
                        spawn_poll_linked_phones_after_pair(initial_count, 0, session_gen);
                    });
                    true
                });
            }
            Err(err) => {
                let raw_msg = match &err {
                    ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                        Some(message.clone())
                    }
                    _ => None,
                };
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let localized = match raw_msg {
                        Some(ref m) => gm_app::tr(state.locale, m),
                        None => gm_app::tr(
                            state.locale,
                            "Phone request could not be read. Update the app or try again.",
                        ),
                    };
                    state.apply_phone_link_failed(localized);
                    true
                });
            }
        }
    });
}

fn spawn_poll_linked_phones_after_pair(initial_count: usize, attempt: u8, session_gen: u64) {
    if attempt >= 8 || with_host(|h| h.session_gen != session_gen) {
        return;
    }
    let visible = with_host(|h| {
        if !h.visible {
            h.pending_phone_pair_poll = Some((initial_count, attempt, session_gen));
            false
        } else {
            true
        }
    });
    if !visible {
        return;
    }
    let Some(handle) = current_handle() else {
        return;
    };
    let client = build_client();
    spawn_local(async move {
        let res = client.get_app_links().await;
        if with_host(|h| h.session_gen != session_gen) {
            return;
        }
        match res {
            Ok(resp) => {
                if resp.links.len() > initial_count {
                    handle.update_if(move |state, _tx| {
                        if with_host(|h| h.session_gen != session_gen) {
                            return false;
                        }
                        state.apply_app_links(resp.links);
                        spawn_fetch_push_overview();
                        true
                    });
                    return;
                }
            }
            Err(err) if is_terminal_poll_error(&err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    true
                });
                return;
            }
            Err(_) => {}
        }
        browser::set_timeout(3000, move || {
            spawn_poll_linked_phones_after_pair(initial_count, attempt + 1, session_gen);
        });
    });
}

fn spawn_unlink_phone(link_id: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.unlink_phone(&link_id).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_phone_unlinked(resp.links);
                    spawn_fetch_push_overview();
                    true
                });
            }
            Err(err) => {
                let raw_msg = match &err {
                    ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                        Some(message.clone())
                    }
                    _ => None,
                };
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let localized = match raw_msg {
                        Some(ref m) => gm_app::tr(state.locale, m),
                        None => gm_app::tr(
                            state.locale,
                            "Phone request could not be read. Update the app or try again.",
                        ),
                    };
                    state.apply_phone_unlink_failed(localized);
                    true
                });
            }
        }
    });
}

fn spawn_save_widget_theme(link_id: String, theme: WidgetTheme) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.save_widget_theme(&link_id, theme).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_widget_theme_saved(resp.theme);
                    true
                });
            }
            Err(err) => {
                let raw_msg = match &err {
                    ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                        Some(message.clone())
                    }
                    _ => None,
                };
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let localized = match raw_msg {
                        Some(ref m) => gm_app::tr(state.locale, m),
                        None => {
                            gm_app::tr(state.locale, "Widget theme could not be saved. Try again.")
                        }
                    };
                    state.apply_widget_theme_failed(localized);
                    true
                });
            }
        }
    });
}

fn spawn_sign_out() {
    cancel_activity_polling();
    let (csrf, session_gen) = with_host(|h| (h.csrf.clone(), h.session_gen));
    let handle = current_handle();
    spawn_local(async move {
        if let Err(err) = browser::perform_sign_out(csrf.as_deref()).await
            && let Some(h) = handle
        {
            h.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen) {
                    return false;
                }
                let target = match state.route {
                    AppRoute::Evening => &mut state.evening,
                    _ => &mut state.morning,
                };
                target.toast = Some((err.clone(), gm_ui::widgets::BadgeTone::Danger));
                state.chat.error_banner = Some(err);
                if !state.is_offline_route()
                    && !state.is_unauthorized()
                    && with_host(|h| h.bootstrap_loaded && !h.activity_poll.enabled)
                {
                    start_activity_polling(state.activity.total_active() > 0);
                }
                true
            });
        }
    });
}

fn current_briefing_date(state: &GoodMorningAppState, kind: EditionKind) -> Option<String> {
    let view = match kind {
        EditionKind::Gm => &state.morning,
        EditionKind::Gn => &state.evening,
    };
    let d = view.date().trim();
    if !d.is_empty() {
        Some(d.to_string())
    } else {
        state
            .bootstrap
            .as_ref()
            .and_then(|b| b.today.clone())
            .filter(|s| !s.trim().is_empty())
    }
}

fn execute_briefing_action(action: BriefingAction, state: &mut GoodMorningAppState) {
    match action {
        BriefingAction::Generate { kind } => {
            let Some(date) = resolve_edition_date(None, state) else {
                spawn_fetch_bootstrap(Some(kind.as_str().to_string()), true);
                return;
            };
            spawn_generate_briefing(date, kind);
        }
        BriefingAction::Regenerate { date, kind } => {
            let previous = match kind {
                EditionKind::Gm => state.morning.active_job().and_then(|j| j.id.clone()),
                EditionKind::Gn => state.evening.active_job().and_then(|j| j.id.clone()),
            };
            let req = BriefingRegenerateRequest {
                date,
                kind,
                id: generate_page_token(),
                previous,
            };
            spawn_regenerate_briefing(req);
        }
        BriefingAction::Recover { job_id } => {
            let kind = match state.route {
                AppRoute::Evening => EditionKind::Gn,
                _ => EditionKind::Gm,
            };
            let date = current_briefing_date(state, kind).unwrap_or_default();
            spawn_recover_job(job_id, kind, date);
        }
        BriefingAction::SubmitCheckin {
            job_id,
            request_id,
            answers,
        } => {
            let kind = match state.route {
                AppRoute::Evening => EditionKind::Gn,
                _ => EditionKind::Gm,
            };
            let date = current_briefing_date(state, kind).unwrap_or_default();
            spawn_reply_job_form(job_id, request_id, answers, kind, date, true);
        }
        BriefingAction::SubmitForm {
            job_id,
            request_id,
            answers,
        } => {
            let kind = match state.route {
                AppRoute::Evening => EditionKind::Gn,
                _ => EditionKind::Gm,
            };
            let date = current_briefing_date(state, kind).unwrap_or_default();
            spawn_reply_job_form(job_id, request_id, answers, kind, date, false);
        }
        BriefingAction::SubmitPermissionReply {
            job_id,
            request_id,
            decision,
        } => {
            let kind = match state.route {
                AppRoute::Evening => EditionKind::Gn,
                _ => EditionKind::Gm,
            };
            let date = current_briefing_date(state, kind).unwrap_or_default();
            spawn_reply_job_permission(job_id, request_id, decision, kind, date);
        }
        BriefingAction::CloseIdea { entry_id, revision } => {
            let kind = match state.route {
                AppRoute::Evening => EditionKind::Gn,
                _ => EditionKind::Gm,
            };
            spawn_close_idea(entry_id, revision, kind);
        }
        BriefingAction::SelectWeekDay { date, kind } => {
            spawn_fetch_edition(Some(date), kind, state);
        }
        BriefingAction::Reload { kind, date } => {
            clear_errored_briefing_media(state, kind, false);
            spawn_fetch_edition(date, kind, state);
        }
        BriefingAction::OpenExternalUrl(url) => {
            if gm_app::is_safe_external_url(&url) {
                let _ = rune::web::open_url(&url);
            }
        }
        BriefingAction::Navigate(route) => {
            state.navigate(route);
        }
        BriefingAction::OpenQuickChat { prompt } => {
            state.open_quick_chat(prompt);
        }
        BriefingAction::ScrollToSection(_) | BriefingAction::CloseSectionPicker => {}
    }
}

fn execute_chat_action(action: ChatAction, state: &mut GoodMorningAppState, tx: &mut Tx) {
    match action {
        ChatAction::SelectChat(chat_id) => {
            with_host(|h| h.chat_selection_gen = h.chat_selection_gen.wrapping_add(1));
            cancel_chat_polling();
            if state.route == AppRoute::Chat {
                push_route_url(tx, AppRoute::Chat, None, Some(&chat_id), None);
            }
            spawn_fetch_chat_detail(chat_id, state.chat.history_limit, true);
        }
        ChatAction::StartNewChat => {
            with_host(|h| h.chat_selection_gen = h.chat_selection_gen.wrapping_add(1));
            cancel_chat_polling();
            if state.route == AppRoute::Chat {
                push_route_url(tx, AppRoute::Chat, None, None, None);
            }
        }
        ChatAction::LoadOlderMessages { chat_id, limit } => {
            with_host(|h| {
                if h.chat_poll_id.as_deref() == Some(chat_id.as_str()) {
                    h.chat_poll_limit = limit;
                }
            });
            spawn_fetch_chat_detail(chat_id, limit, false);
        }
        ChatAction::SendMessage {
            chat_id,
            text,
            attachment_ids,
        } => {
            let turn_id = generate_page_token();
            state.chat.remember_owned_turn(&turn_id);
            let mode = if state.initialize_chat_active || state.route == AppRoute::Initialize {
                ChatMode::Initialize
            } else {
                ChatMode::Secretary
            };
            let page_token = state.chat.page_token.clone();
            let limit = state.chat.history_limit;
            spawn_send_chat_message(
                chat_id,
                turn_id,
                mode,
                text,
                attachment_ids,
                page_token,
                limit,
            );
        }
        ChatAction::SubmitFormReply {
            chat_id,
            request_id,
            answers,
        } => {
            let page_token = state.chat.page_token.clone();
            spawn_reply_chat_form(chat_id, request_id, answers, page_token);
        }
        ChatAction::SubmitPermissionReply {
            chat_id,
            request_id,
            decision,
        } => {
            spawn_reply_chat_permission(chat_id, request_id, decision);
        }
        ChatAction::ClaimSetting {
            chat_id,
            seq,
            setting,
            page,
            tap,
        } => {
            spawn_claim_chat_setting(chat_id, seq, setting, page, tap);
        }
        ChatAction::RequestFilePicker => {
            browser::trigger_file_picker();
        }
        ChatAction::RemoveAttachment(_) => {
            flush_workspace_to_session_storage(state);
        }
        ChatAction::OpenExternalUrl(url) => {
            if gm_app::is_safe_external_url(&url) {
                let _ = rune::web::open_url(&url);
            }
        }
        ChatAction::CloseQuickChat => {
            flush_workspace_to_session_storage(state);
        }
    }
}

// ---------------------------------------------------------------------------
// Async API Request Drivers (`spawn_local` + `AppHandle::update_if`, ZERO JSPI)
// ---------------------------------------------------------------------------

fn spawn_fetch_bootstrap(page: Option<String>, load_active_route: bool) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        let fetched = match browser::take_prefetched_bootstrap(page.as_deref()).await {
            Some(prefetched) => prefetched,
            None => client.bootstrap(page.as_deref()).await,
        };
        if with_host(|h| h.session_gen != session_gen) {
            return;
        }
        match fetched {
            Ok(resp) => {
                let csrf = (!resp.csrf.trim().is_empty()).then(|| resp.csrf.clone());
                let new_scope = resp.workspace_scope.clone();

                // Account-isolation guard: if a bootstrap retry/refresh ever returns a different
                // `workspace_scope` than the previously loaded account, reload the page cleanly
                // BEFORE applying or writing storage so Account A's drafts/chat/briefings never
                // leak into Account B!
                let account_changed = with_host(|h| {
                    let changed = h.bootstrap_loaded
                        && !h.workspace_scope.is_empty()
                        && !new_scope.is_empty()
                        && h.workspace_scope != new_scope;
                    if changed {
                        h.offline_cache.clear();
                        h.preview_poll_gm.job = None;
                        h.preview_poll_gn.job = None;
                        h.queued_briefing = None;
                        h.chat_poll_id = None;
                        h.chat_poll_mode = ChatPollMode::Detail;
                        h.chat_dispatch_404_grace = 0;
                        h.chat_idle_recheck_grace = 0;
                        h.activity_poll.enabled = false;
                        h.activity_poll.timer = None;
                        return true;
                    }
                    if let Some(token) = csrf {
                        h.csrf = Some(token);
                    }
                    h.workspace_scope = new_scope.clone();
                    h.bootstrap_loaded = true;
                    false
                });
                if account_changed {
                    browser::reload_page();
                    return;
                }

                let saved_ws = browser::load_workspace_state(&new_scope);
                let live_loc = current_web_location();
                let hosted_push_capable = resp.gateway.hosted && resp.gateway.push.enabled;

                handle.update_if(move |state, tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_bootstrap(resp);
                    // Reflect actual per-browser push subscription state rather than server-wide
                    // VAPID availability (`sync_actual_push_subscription` resolves real state).
                    state.settings.push_enabled = false;
                    state.settings.confirmed_push_enabled = false;
                    ensure_active_style_fonts(state);
                    if let Some(ws) = saved_ws {
                        if state.chat.composer.text.is_empty() && !ws.composer_draft.is_empty() {
                            state.chat.composer = rune::TextEdit::new(ws.composer_draft);
                        }
                        state.chat_away_since_secs = ws.chat_away_since_secs;
                        let now_secs = js_sys::Date::now() / 1000.0;
                        let has_draft = !state.chat.composer.text.trim().is_empty();
                        let away_expired = ws.chat_away_since_secs.is_some_and(|t| {
                            t > 0.0
                                && now_secs >= t
                                && (now_secs - t) >= gm_core::chat::RESUME_INACTIVITY_SECONDS as f64
                        });
                        if state.chat.active_chat_id.is_none()
                            && live_loc.chat_id.is_none()
                            && (has_draft || !away_expired)
                        {
                            state.chat.active_chat_id = ws.active_chat_id;
                        }
                    }

                    if load_active_route {
                        load_route_data_after_bootstrap(state, &live_loc);
                    }
                    if !state.is_offline_route() && !state.is_unauthorized() {
                        start_activity_polling(state.activity.total_active() > 0);
                        if state.bootstrap.as_ref().is_some_and(|b| b.initialized) {
                            let today_opt = state
                                .bootstrap
                                .as_ref()
                                .and_then(|b| b.today.clone())
                                .filter(|d| !d.trim().is_empty());
                            let sched_mode = state.schedule.requested_mode();
                            spawn_prefetch_all_routes(
                                session_gen,
                                state.route,
                                today_opt,
                                sched_mode,
                            );
                        }
                    }
                    spawn_sync_custom_avatar_images(state);
                    if hosted_push_capable {
                        spawn_sync_push_subscription();
                    }
                    browser::record_metric_mark("bootstrap_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    true
                });
            }
        }
    });
}

fn spawn_sync_push_subscription() {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    spawn_local(async move {
        let subscribed = browser::is_push_subscribed().await;
        let dev_id = if subscribed {
            browser::current_push_device_id().await
        } else {
            None
        };
        handle.update_if(move |state, _tx| {
            if with_host(|h| h.session_gen != session_gen) {
                return false;
            }
            let mut changed = false;
            if !state.settings.push_pending
                && (state.settings.push_enabled != subscribed
                    || state.settings.confirmed_push_enabled != subscribed)
            {
                state.settings.push_enabled = subscribed;
                state.settings.confirmed_push_enabled = subscribed;
                changed = true;
            }
            if state.settings.current_push_device_id != dev_id {
                state.set_current_push_device_id(dev_id);
                changed = true;
            }
            changed
        });
    });
}

fn load_route_data_after_bootstrap(state: &mut GoodMorningAppState, live_loc: &ParsedWebLocation) {
    match state.route {
        AppRoute::Morning => {
            if edition_needs_fetch(state, EditionKind::Gm, live_loc.edition_date.as_deref()) {
                spawn_fetch_edition(live_loc.edition_date.clone(), EditionKind::Gm, state);
            }
        }
        AppRoute::Evening => {
            if edition_needs_fetch(state, EditionKind::Gn, live_loc.edition_date.as_deref()) {
                spawn_fetch_edition(live_loc.edition_date.clone(), EditionKind::Gn, state);
            }
        }
        AppRoute::Offline(kind) => spawn_fetch_offline(kind),
        AppRoute::Schedule => {
            let mode = live_loc
                .schedule_mode
                .unwrap_or_else(|| state.schedule.requested_mode());
            let offset = live_loc.schedule_offset.unwrap_or(0);
            state.schedule.mode = mode;
            spawn_fetch_schedule(mode, offset, state);
        }
        AppRoute::Chat => {
            let target_chat = live_loc
                .chat_id
                .clone()
                .or_else(|| state.chat.active_chat_id.clone());
            if let Some(cid) = target_chat {
                if state.chat.active_chat_id.as_deref() != Some(cid.as_str()) {
                    state.chat.select_chat(&cid);
                }
                let limit = state.chat.history_limit;
                spawn_refresh_chat_list_only();
                spawn_fetch_chat_detail(cid, limit, true);
            } else {
                spawn_fetch_chats(None);
            }
        }
        AppRoute::Letters => {
            if let Some(week) = live_loc.letter_week.clone() {
                state.letters.selected_week = Some(week.clone());
                state.letters.loading = true;
                state.letters.error = None;
                spawn_fetch_letters(Some(week));
            } else {
                state.letters.loading = true;
                state.letters.error = None;
                spawn_fetch_letters(None);
            }
        }
        AppRoute::AboutMe => {
            spawn_fetch_about_me();
        }
        AppRoute::Initialize => {}
    }
}

fn spawn_prefetch_all_routes(
    session_gen: u64,
    active_route: AppRoute,
    today_opt: Option<String>,
    sched_mode: gm_core::schedule::ScheduleMode,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let should_start = with_host(|h| {
        if h.session_gen != session_gen || h.prefetch_started_gen == session_gen {
            return false;
        }
        h.prefetch_started_gen = session_gen;
        true
    });
    if !should_start {
        return;
    }
    let client = build_client();
    let (
        init_gm_seq,
        init_gn_seq,
        init_sched_seq,
        init_chat_seq,
        init_chat_sel_gen,
        init_chat_detail_seq,
        init_letters_seq,
        init_about_seq,
    ) = with_host(|h| {
        (
            h.edition_seq_gm,
            h.edition_seq_gn,
            h.schedule_seq,
            h.chat_list_seq,
            h.chat_selection_gen,
            h.chat_detail_seq,
            h.letters_seq,
            h.about_me_seq,
        )
    });
    spawn_local(async move {
        // 1. Morning & Evening today editions (skip active route; no background preview polls).
        if let Some(today) = today_opt.as_deref() {
            for (kind, init_seq) in [
                (EditionKind::Gm, init_gm_seq),
                (EditionKind::Gn, init_gn_seq),
            ] {
                if (kind == EditionKind::Gm && active_route == AppRoute::Morning)
                    || (kind == EditionKind::Gn && active_route == AppRoute::Evening)
                {
                    continue;
                }
                let skip = with_host(|h| {
                    if h.session_gen != session_gen {
                        return true;
                    }
                    match kind {
                        EditionKind::Gm => {
                            h.loaded_edition_gm.is_some()
                                || h.in_flight_edition_gm.is_some()
                                || h.edition_seq_gm != init_seq
                        }
                        EditionKind::Gn => {
                            h.loaded_edition_gn.is_some()
                                || h.in_flight_edition_gn.is_some()
                                || h.edition_seq_gn != init_seq
                        }
                    }
                });
                if !skip && let Ok(resp) = client.edition(today, kind).await {
                    let resp_date = resp.date.clone();
                    handle.update_if(move |state, _tx| {
                        let apply = with_host(|h| {
                            if h.session_gen != session_gen {
                                return false;
                            }
                            match kind {
                                EditionKind::Gm => {
                                    if h.loaded_edition_gm.is_some()
                                        || h.in_flight_edition_gm.is_some()
                                        || h.edition_seq_gm != init_seq
                                    {
                                        return false;
                                    }
                                    h.loaded_edition_gm = Some(resp_date.clone());
                                    true
                                }
                                EditionKind::Gn => {
                                    if h.loaded_edition_gn.is_some()
                                        || h.in_flight_edition_gn.is_some()
                                        || h.edition_seq_gn != init_seq
                                    {
                                        return false;
                                    }
                                    h.loaded_edition_gn = Some(resp_date.clone());
                                    true
                                }
                            }
                        });
                        if !apply {
                            return false;
                        }
                        state.apply_edition(resp);
                        sync_briefing_media(state, kind);
                        true
                    });
                }
            }
        }

        // 2. Default Schedule (week or day offset 0), skipped if Schedule is the active route.
        if active_route != AppRoute::Schedule
            && with_host(|h| h.session_gen == session_gen && h.schedule_seq == init_sched_seq)
        {
            let sched_res = match sched_mode {
                gm_core::schedule::ScheduleMode::Week => client.schedule_week(0).await,
                gm_core::schedule::ScheduleMode::Day => client.schedule_day(0).await,
            };
            if let Ok(resp) = sched_res {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| {
                        h.session_gen != session_gen || h.schedule_seq != init_sched_seq
                    }) || state.schedule.schedule.is_some()
                    {
                        return false;
                    }
                    state.apply_schedule(resp);
                    true
                });
            }
        }

        // 3. Conversations list + read-only detail prefetch (NEVER mark chats seen or start polling).
        if active_route != AppRoute::Chat
            && with_host(|h| {
                h.session_gen == session_gen && !h.chats_loaded && h.chat_list_seq == init_chat_seq
            })
            && let Ok(list) = client.list_chats().await
        {
            let target_slot: std::sync::Arc<std::sync::Mutex<Option<String>>> =
                std::sync::Arc::new(std::sync::Mutex::new(None));
            let target_slot_cb = std::sync::Arc::clone(&target_slot);
            let now_secs = js_sys::Date::now() / 1000.0;
            handle.update_if(move |state, _tx| {
                let ok = with_host(|h| {
                    if h.session_gen != session_gen
                        || h.chats_loaded
                        || h.chat_list_seq != init_chat_seq
                    {
                        return false;
                    }
                    h.chats_loaded = true;
                    true
                });
                if !ok {
                    return false;
                }
                state.apply_chat_list(list);
                let auto_first = state.chat.list.chats.first().and_then(|top| {
                    let is_act = state.is_chat_active_in_activity(&top.id);
                    let setup_inc = state.is_setup_incomplete();
                    gm_chat::should_auto_resume_chat(top, now_secs, is_act, setup_inc)
                        .then(|| top.id.clone())
                });
                *target_slot_cb.lock().unwrap_or_else(|p| p.into_inner()) =
                    state.chat.active_chat_id.clone().or(auto_first);
                true
            });
            let target_chat_id = target_slot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(cid) = target_chat_id
                && with_host(|h| {
                    h.session_gen == session_gen
                        && h.chat_selection_gen == init_chat_sel_gen
                        && h.chat_detail_seq == init_chat_detail_seq
                })
            {
                match client.get_chat(&cid, Some(100)).await {
                    Ok(detail) => {
                        let resolved =
                            resolve_chat_detail_queue(&client, &cid, 100, detail, true).await;
                        handle.update_if(move |state, _tx| {
                            if with_host(|h| {
                                h.session_gen != session_gen
                                    || h.chat_selection_gen != init_chat_sel_gen
                                    || h.chat_detail_seq != init_chat_detail_seq
                            }) {
                                return false;
                            }
                            let prepared = match resolved {
                                Ok(p) => p,
                                Err(q_err) => {
                                    handle_api_error(state, &q_err);
                                    cancel_chat_polling();
                                    return true;
                                }
                            };
                            if state.chat.detail.is_some() {
                                return false;
                            }
                            if state.chat.active_chat_id.is_some()
                                && state.chat.active_chat_id.as_deref() != Some(cid.as_str())
                            {
                                return false;
                            }
                            if state.chat.active_chat_id.is_none() {
                                state.chat.select_chat(&cid);
                            }
                            let detail_id = prepared.detail.chat.clone();
                            let applied = state.chat.set_detail(prepared.detail);
                            let queued_changed = if let Some((pos, depth)) = prepared.queued_reply {
                                state.chat.on_queued_reply_detected(&detail_id, pos, depth)
                            } else if let Some((pos, depth)) = prepared.queued_chat {
                                state.chat.update_queued_position(&detail_id, pos, depth)
                            } else {
                                false
                            };
                            if applied {
                                sync_chat_thumbnails(state);
                            }
                            if queued_changed {
                                let active_limit = state.chat.history_limit;
                                with_host(|h| {
                                    if h.chat_detail_seq == init_chat_detail_seq
                                        && h.chat_poll_id.is_none()
                                    {
                                        h.chat_poll_id = Some(detail_id);
                                        h.chat_poll_limit = active_limit;
                                        h.chat_poll_mode = ChatPollMode::Queued;
                                    }
                                });
                                maybe_schedule_chat_poll();
                            }
                            applied || queued_changed
                        });
                    }
                    Err(err) if err.is_not_found() => {
                        if let Ok(q) = client.get_queue().await
                            && let Some(entry) = q.find_chat_entry(&cid)
                        {
                            let pos = entry.position;
                            let depth = q.normalized_depth(pos);
                            handle.update_if(move |state, _tx| {
                                if with_host(|h| {
                                    h.session_gen != session_gen
                                        || h.chat_selection_gen != init_chat_sel_gen
                                        || h.chat_detail_seq != init_chat_detail_seq
                                }) {
                                    return false;
                                }
                                if state.chat.active_chat_id.is_some()
                                    && state.chat.active_chat_id.as_deref() != Some(cid.as_str())
                                {
                                    return false;
                                }
                                if state.chat.active_chat_id.is_none() {
                                    state.chat.select_chat(&cid);
                                }
                                let changed = state.chat.update_queued_position(&cid, pos, depth);
                                let active_limit = state.chat.history_limit;
                                with_host(|h| {
                                    if h.chat_detail_seq == init_chat_detail_seq
                                        && h.chat_poll_id.is_none()
                                    {
                                        h.chat_poll_id = Some(cid);
                                        h.chat_poll_limit = active_limit;
                                        h.chat_poll_mode = ChatPollMode::Queued;
                                    }
                                });
                                maybe_schedule_chat_poll();
                                changed
                            });
                        }
                    }
                    Err(_) => {}
                }
            }
        }

        // 4. Letters (default week), skipped if Letters is the active route.
        if active_route != AppRoute::Letters
            && with_host(|h| h.session_gen == session_gen && h.letters_seq == init_letters_seq)
            && let Ok(resp) = client.letters(None).await
        {
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen || h.letters_seq != init_letters_seq)
                    || state.letters.data.is_some()
                {
                    return false;
                }
                state.apply_letters(resp);
                true
            });
        }

        // 5. About me, skipped if AboutMe is the active route.
        if active_route != AppRoute::AboutMe
            && with_host(|h| h.session_gen == session_gen && h.about_me_seq == init_about_seq)
            && let Ok(resp) = client.about_me().await
        {
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen || h.about_me_seq != init_about_seq)
                    || state.about_me.data.is_some()
                {
                    return false;
                }
                state.apply_about_me(resp);
                true
            });
        }

        // 6. Release status (What's new badge / patch notes).
        if with_host(|h| h.session_gen == session_gen && !h.release_loaded)
            && let Ok(resp) = client.release_info().await
        {
            handle.update_if(move |state, _tx| {
                let ok = with_host(|h| {
                    if h.session_gen != session_gen || h.release_loaded {
                        return false;
                    }
                    h.release_loaded = true;
                    true
                });
                if !ok {
                    return false;
                }
                state.apply_release_info(resp);
                true
            });
        }
    });
}

fn resolve_edition_date(date: Option<String>, state: &GoodMorningAppState) -> Option<String> {
    date.filter(|d| !d.trim().is_empty()).or_else(|| {
        state
            .bootstrap
            .as_ref()
            .and_then(|b| b.today.clone())
            .filter(|d| !d.trim().is_empty())
    })
}

fn spawn_fetch_edition(date: Option<String>, kind: EditionKind, state: &mut GoodMorningAppState) {
    let Some(resolved_date) = resolve_edition_date(date, state) else {
        spawn_fetch_bootstrap(Some(kind.as_str().to_string()), true);
        return;
    };
    let Some(handle) = current_handle() else {
        return;
    };
    let already_in_flight = with_host(|h| {
        let slot = match kind {
            EditionKind::Gm => &h.in_flight_edition_gm,
            EditionKind::Gn => &h.in_flight_edition_gn,
        };
        slot.as_deref() == Some(resolved_date.as_str())
    });
    if already_in_flight {
        return;
    }
    cancel_preview_polling_for(kind);
    let (seq, session_gen) = with_host(|h| {
        let seq = match kind {
            EditionKind::Gm => {
                h.edition_seq_gm = h.edition_seq_gm.wrapping_add(1);
                h.in_flight_edition_gm = Some(resolved_date.clone());
                h.edition_seq_gm
            }
            EditionKind::Gn => {
                h.edition_seq_gn = h.edition_seq_gn.wrapping_add(1);
                h.in_flight_edition_gn = Some(resolved_date.clone());
                h.edition_seq_gn
            }
        };
        (seq, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        let res = client.edition(&resolved_date, kind).await;
        with_host(|h| match kind {
            EditionKind::Gm if h.edition_seq_gm == seq => {
                h.in_flight_edition_gm = None;
            }
            EditionKind::Gn if h.edition_seq_gn == seq => {
                h.in_flight_edition_gn = None;
            }
            _ => {}
        });
        match res {
            Ok(resp) => {
                let active_job_id = resp
                    .status
                    .as_ref()
                    .filter(|j| {
                        matches!(
                            j.state.as_str(),
                            "starting" | "running" | "preflight" | "waiting"
                        )
                    })
                    .and_then(|j| j.id.clone());
                let resp_date = resp.date.clone();
                handle.update_if(move |state, tx| {
                    let is_current = with_host(|h| {
                        h.session_gen == session_gen
                            && match kind {
                                EditionKind::Gm => h.edition_seq_gm == seq,
                                EditionKind::Gn => h.edition_seq_gn == seq,
                            }
                    });
                    if !is_current {
                        return false;
                    }
                    state.apply_edition(resp);
                    with_host(|h| match kind {
                        EditionKind::Gm => h.loaded_edition_gm = Some(resp_date.clone()),
                        EditionKind::Gn => h.loaded_edition_gn = Some(resp_date.clone()),
                    });
                    clear_errored_briefing_media(state, kind, false);
                    sync_briefing_media(state, kind);
                    if let Some(job_id) = active_job_id {
                        cancel_queue_polling_for(kind);
                        start_preview_polling(job_id, kind, resp_date, -1);
                    } else {
                        cancel_preview_polling_for(kind);
                    }
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    let is_current = with_host(|h| {
                        h.session_gen == session_gen
                            && match kind {
                                EditionKind::Gm => h.edition_seq_gm == seq,
                                EditionKind::Gn => h.edition_seq_gn == seq,
                            }
                    });
                    if !is_current {
                        return false;
                    }
                    handle_api_error(state, &err);
                    if !state.has_blocking_overlay() {
                        let target = match kind {
                            EditionKind::Gm => &mut state.morning,
                            EditionKind::Gn => &mut state.evening,
                        };
                        target.set_source(BriefingSource::Error {
                            kind,
                            date: Some(resolved_date),
                            message: err.to_string(),
                        });
                    }
                    true
                });
            }
        }
    });
}

fn start_preview_polling(job_id: String, kind: EditionKind, date: String, after: i32) {
    let epoch = with_host(|h| {
        let slot = h.preview_slot_mut(kind);
        slot.gen_id = slot.gen_id.wrapping_add(1);
        slot.timer_gen = slot.timer_gen.wrapping_add(1);
        slot.timer = None;
        let epoch = slot.gen_id;
        slot.job = Some(PreviewPollState {
            job_id: job_id.clone(),
            kind,
            date: date.clone(),
            after: after.max(0) as usize,
            epoch,
        });
        slot.scheduled = false;
        slot.consecutive_failures = 0;
        slot.connection_warning = None;
        epoch
    });
    spawn_fetch_preview(job_id, kind, date, after, epoch);
}

fn spawn_fetch_preview(
    job_id: String,
    kind: EditionKind,
    target_date: String,
    after: i32,
    epoch: u64,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        // `/api/jobs/<id>/preview` already embeds the authoritative `job` status snapshot,
        // so only fall back to `GET /api/jobs/<id>` on non-terminal preview errors.
        let preview_res = client.preview(&job_id, after).await;
        let status_res = match &preview_res {
            Err(err) if !is_terminal_poll_error(err) => Some(client.job_status(&job_id).await),
            _ => None,
        };
        handle.update_if(move |state, _tx| {
            // Stale guard: drop response if session reset or another job/date/poll generation superseded this one.
            let still_current = with_host(|h| {
                h.session_gen == session_gen
                    && h.preview_slot(kind).job.as_ref().is_some_and(|p| {
                        p.epoch == epoch
                            && p.job_id == job_id
                            && p.kind == kind
                            && p.date == target_date
                    })
            });
            if !still_current {
                return false;
            }
            let current_view_date = match kind {
                EditionKind::Gm => state.morning.date().to_string(),
                EditionKind::Gn => state.evening.date().to_string(),
            };
            if !target_date.is_empty()
                && !current_view_date.is_empty()
                && current_view_date != target_date
            {
                cancel_preview_polling_for(kind);
                return false;
            }

            let mut still_active = false;
            let mut finished_ready = false;
            let mut needs_image_refresh = false;
            let mut next_after = after.max(0) as usize;
            let mut ui_changed = true;

            if let Ok(preview) = preview_res {
                let prev_warning = with_host(|h| {
                    let slot = h.preview_slot_mut(kind);
                    slot.consecutive_failures = 0;
                    slot.connection_warning.take()
                });
                next_after = preview.resolved;
                let st = preview.job.state.as_str();
                still_active = matches!(st, "starting" | "running" | "preflight" | "waiting");
                finished_ready = st == "ready" || st == "complete";

                let target = match kind {
                    EditionKind::Gm => &mut state.morning,
                    EditionKind::Gn => &mut state.evening,
                };
                let cleared_warning = prev_warning.as_deref().is_some_and(|warn| {
                    if target
                        .toast
                        .as_ref()
                        .is_some_and(|(msg, _)| msg == warn)
                    {
                        target.toast = None;
                        true
                    } else {
                        false
                    }
                });
                // Skip full view rebuilds when a poll returns an identical live-preview snapshot
                // (for instance while an evening check-in sits in `"waiting"` for user input).
                let unchanged = !cleared_warning
                    && matches!(
                        &target.source,
                        BriefingSource::LivePreview(existing)
                            if existing.job.id.as_deref() == Some(job_id.as_str())
                                && preview.changes.is_empty()
                                && existing.revision == preview.revision
                                && existing.image_revision == preview.image_revision
                                && existing.lang == preview.lang
                                && existing.date == preview.date
                                && existing.kind == preview.kind
                                && (preview.sections.is_none() || existing.sections == preview.sections)
                                && existing.resolved == preview.resolved
                                && existing.planned == preview.planned
                                && existing.greeting == preview.greeting
                                && existing.opening == preview.opening
                                && existing.closing == preview.closing
                                && existing.plan == preview.plan
                                && existing.checkin == preview.checkin
                                && crate::jobs_visually_equal(&existing.job, &preview.job)
                    );
                if unchanged {
                    ui_changed = false;
                } else if after >= 0
                    && preview.sections.is_none()
                    && let BriefingSource::LivePreview(existing) = &mut target.source
                    && existing.job.id.as_deref() == Some(job_id.as_str())
                {
                    needs_image_refresh = crate::apply_incremental_preview_update(
                        existing,
                        preview,
                        after,
                        still_active,
                        finished_ready,
                    );
                    target.sync_checkin_draft();
                    target.sync_job_forms();
                    sync_briefing_media(state, kind);
                } else {
                    state.apply_preview(preview);
                    sync_briefing_media(state, kind);
                }
            } else if let Some(Ok(job)) = status_res {
                let prev_warning = with_host(|h| {
                    let slot = h.preview_slot_mut(kind);
                    slot.consecutive_failures = 0;
                    slot.connection_warning.take()
                });
                let st = job.state.as_str();
                still_active = matches!(st, "starting" | "running" | "preflight" | "waiting");
                finished_ready = st == "ready" || st == "complete";
                let date = job.date.clone().unwrap_or_else(|| target_date.clone());
                let target = match kind {
                    EditionKind::Gm => &mut state.morning,
                    EditionKind::Gn => &mut state.evening,
                };
                let cleared_warning = prev_warning.as_deref().is_some_and(|warn| {
                    if target
                        .toast
                        .as_ref()
                        .is_some_and(|(msg, _)| msg == warn)
                    {
                        target.toast = None;
                        true
                    } else {
                        false
                    }
                });
                if let BriefingSource::LivePreview(existing) = &mut target.source {
                    if !cleared_warning && crate::jobs_visually_equal(&existing.job, &job) {
                        ui_changed = false;
                    } else {
                        existing.job = job;
                        target.sync_checkin_draft();
                        target.sync_job_forms();
                        ui_changed = true;
                    }
                } else {
                    let same_waiting = !cleared_warning
                        && matches!(
                            &target.source,
                            BriefingSource::WaitingRoom {
                                job: Some(existing),
                                ..
                            } if crate::jobs_visually_equal(existing, &job)
                        );
                    if same_waiting {
                        ui_changed = false;
                    } else {
                        target.set_source(BriefingSource::WaitingRoom {
                            kind,
                            date,
                            job: Some(Box::new(job)),
                            queued_position: None,
                            queued_depth: None,
                            can_generate: false,
                        });
                    }
                }
            } else if let Some(Err(status_err)) = status_res
                && is_terminal_poll_error(&status_err)
            {
                handle_api_error(state, &status_err);
                cancel_preview_polling_for(kind);
                return true;
            } else if let Err(err) = preview_res {
                handle_api_error(state, &err);
                if !is_terminal_poll_error(&err) {
                    let warning_text = poll_connection_warning(state.locale);
                    let show_warning = with_host(|h| {
                        let slot = h.preview_slot_mut(kind);
                        slot.consecutive_failures = slot.consecutive_failures.saturating_add(1);
                        if slot.consecutive_failures >= MAX_POLL_RETRIES
                            && slot.connection_warning.is_none()
                        {
                            slot.connection_warning = Some(warning_text.clone());
                            true
                        } else {
                            false
                        }
                    });
                    // Keep polling at the 30-second cap so the user is never stranded on a frozen
                    // waiting room, while surfacing a connection warning once retries persist.
                    maybe_schedule_preview_poll(kind);
                    if show_warning {
                        let target = match kind {
                            EditionKind::Gm => &mut state.morning,
                            EditionKind::Gn => &mut state.evening,
                        };
                        target.toast = Some((warning_text, gm_ui::widgets::BadgeTone::Warning));
                        return true;
                    }
                    return false;
                }
                cancel_preview_polling_for(kind);
                return true;
            }

            if finished_ready {
                cancel_preview_polling_for(kind);
                browser::notify_service_worker_refresh_offline();
                let refresh_date = (!target_date.is_empty()).then_some(target_date);
                spawn_fetch_edition(refresh_date, kind, state);
            } else if needs_image_refresh {
                // `image_revision` updated after sections were already published; trigger one
                // immediate `after = -1` refresh so existing sections receive their new images.
                with_host(|h| {
                    let slot = h.preview_slot_mut(kind);
                    if let Some(p) = slot.job.as_mut()
                        && p.epoch == epoch
                    {
                        p.after = next_after;
                    }
                    slot.timer_gen = slot.timer_gen.wrapping_add(1);
                    slot.timer = None;
                    slot.scheduled = false;
                });
                spawn_fetch_preview(job_id, kind, target_date, -1, epoch);
            } else if still_active {
                with_host(|h| {
                    if let Some(p) = h.preview_slot_mut(kind).job.as_mut()
                        && p.epoch == epoch
                    {
                        p.after = next_after;
                    }
                });
                maybe_schedule_preview_poll(kind);
            } else {
                cancel_preview_polling_for(kind);
            }
            ui_changed
        });
    });
}

fn maybe_schedule_preview_poll(kind: EditionKind) {
    let scheduled = with_host(|h| {
        if !h.visible {
            return None;
        }
        let slot = h.preview_slot_mut(kind);
        if slot.scheduled || slot.job.is_none() {
            return None;
        }
        slot.scheduled = true;
        slot.timer_gen = slot.timer_gen.wrapping_add(1);
        Some((
            slot.gen_id,
            slot.timer_gen,
            next_poll_delay_ms(PREVIEW_POLL_MS, slot.consecutive_failures),
        ))
    });
    let Some((expected_epoch, expected_timer_gen, delay_ms)) = scheduled else {
        return;
    };
    let timer = browser::set_cancellable_timeout(delay_ms, move || {
        let next = with_host(|h| {
            let visible = h.visible;
            let slot = h.preview_slot_mut(kind);
            if slot.gen_id != expected_epoch || slot.timer_gen != expected_timer_gen {
                return None;
            }
            slot.scheduled = false;
            slot.timer = None;
            if !visible {
                return None;
            }
            slot.job.clone()
        });
        if let Some(poll) = next {
            spawn_fetch_preview(
                poll.job_id,
                poll.kind,
                poll.date,
                poll.after as i32,
                poll.epoch,
            );
        }
    });
    with_host(|h| {
        let slot = h.preview_slot_mut(kind);
        if slot.gen_id == expected_epoch && slot.timer_gen == expected_timer_gen {
            slot.timer = timer;
            if slot.timer.is_none() {
                slot.scheduled = false;
            }
        }
    });
}

fn start_queued_briefing_polling(date: String, kind: EditionKind) {
    with_host(|h| {
        h.queue_poll_gen = h.queue_poll_gen.wrapping_add(1);
        h.queue_poll_timer_gen = h.queue_poll_timer_gen.wrapping_add(1);
        h.queue_poll_timer = None;
        let epoch = h.queue_poll_gen;
        h.queued_briefing = Some(QueuedBriefingPoll {
            date: date.clone(),
            kind,
            epoch,
        });
        h.queue_poll_scheduled = false;
        h.queue_poll_failures = 0;
        h.queue_connection_warning = None;
    });
    maybe_schedule_queue_poll();
}

fn maybe_schedule_queue_poll() {
    let scheduled = with_host(|h| {
        if !h.visible || h.queue_poll_scheduled || h.queued_briefing.is_none() {
            return None;
        }
        h.queue_poll_scheduled = true;
        h.queue_poll_timer_gen = h.queue_poll_timer_gen.wrapping_add(1);
        Some((
            h.queue_poll_gen,
            h.queue_poll_timer_gen,
            next_poll_delay_ms(QUEUE_POLL_MS, h.queue_poll_failures),
        ))
    });
    let Some((expected_epoch, expected_timer_gen, delay_ms)) = scheduled else {
        return;
    };
    let timer = browser::set_cancellable_timeout(delay_ms, move || {
        let next = with_host(|h| {
            if h.queue_poll_gen != expected_epoch || h.queue_poll_timer_gen != expected_timer_gen {
                return None;
            }
            h.queue_poll_scheduled = false;
            h.queue_poll_timer = None;
            if !h.visible {
                return None;
            }
            h.queued_briefing.clone()
        });
        if let Some(poll) = next {
            spawn_poll_queued_briefing(poll);
        }
    });
    with_host(|h| {
        if h.queue_poll_gen == expected_epoch && h.queue_poll_timer_gen == expected_timer_gen {
            h.queue_poll_timer = timer;
            if h.queue_poll_timer.is_none() {
                h.queue_poll_scheduled = false;
            }
        }
    });
}

fn spawn_poll_queued_briefing(poll: QueuedBriefingPoll) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        // Check `/api/queue` first; only fetch `/api/edition/...` once our entry leaves the
        // queue (dispatched/completed) or on non-terminal `/api/queue` errors.
        let queue_res = client.get_queue().await;
        let skip_edition = match &queue_res {
            Ok(queue_resp) => queue_resp.queue.iter().any(|item| {
                item.work == "generate"
                    && item.date.as_deref() == Some(poll.date.as_str())
                    && item.edition == Some(poll.kind)
            }),
            Err(err) => is_terminal_poll_error(err),
        };
        let edition_res = if skip_edition {
            None
        } else {
            Some(client.edition(&poll.date, poll.kind).await)
        };
        handle.update_if(move |state, _tx| {
            let still_current = with_host(|h| {
                h.session_gen == session_gen
                    && h.queued_briefing
                        .as_ref()
                        .is_some_and(|q| q.epoch == poll.epoch && q.kind == poll.kind)
            });
            if !still_current {
                return false;
            }

            if let Some(Err(ed_err)) = &edition_res
                && is_terminal_poll_error(ed_err)
            {
                handle_api_error(state, ed_err);
                cancel_queue_polling_for(poll.kind);
                return true;
            }

            // First check whether the edition already started a job or completed.
            if let Some(Ok(resp)) = edition_res {
                with_host(|h| h.queue_poll_failures = 0);
                let active_job_id = resp
                    .status
                    .as_ref()
                    .filter(|j| {
                        matches!(
                            j.state.as_str(),
                            "starting" | "running" | "preflight" | "waiting"
                        )
                    })
                    .and_then(|j| j.id.clone());
                if let Some(job_id) = active_job_id {
                    cancel_queue_polling_for(poll.kind);
                    let resp_date = resp.date.clone();
                    state.apply_edition(resp);
                    start_preview_polling(job_id, poll.kind, resp_date, -1);
                    return true;
                }
                if !resp.missing {
                    cancel_queue_polling_for(poll.kind);
                    state.apply_edition(resp);
                    sync_briefing_media(state, poll.kind);
                    return true;
                }
            }

            match queue_res {
                Ok(queue_resp) => {
                    let prev_warning = with_host(|h| {
                        h.queue_poll_failures = 0;
                        h.queue_connection_warning.take()
                    });
                    let mine = queue_resp.queue.iter().find(|item| {
                        item.work == "generate"
                            && item.date.as_deref() == Some(poll.date.as_str())
                            && item.edition == Some(poll.kind)
                    });
                    if let Some(entry) = mine {
                        let target = match poll.kind {
                            EditionKind::Gm => &mut state.morning,
                            EditionKind::Gn => &mut state.evening,
                        };
                        let cleared_warning = prev_warning.as_deref().is_some_and(|warn| {
                            if target.toast.as_ref().is_some_and(|(msg, _)| msg == warn) {
                                target.toast = None;
                                true
                            } else {
                                false
                            }
                        });
                        let unchanged = !cleared_warning
                            && matches!(
                                &target.source,
                                BriefingSource::WaitingRoom {
                                    kind,
                                    date,
                                    job: None,
                                    queued_position,
                                    queued_depth,
                                    can_generate: false,
                                } if *kind == poll.kind
                                    && date == &poll.date
                                    && *queued_position == Some(entry.position)
                                    && *queued_depth == Some(queue_resp.depth)
                            );
                        maybe_schedule_queue_poll();
                        if unchanged {
                            return false;
                        }
                        target.set_source(BriefingSource::WaitingRoom {
                            kind: poll.kind,
                            date: poll.date.clone(),
                            job: None,
                            queued_position: Some(entry.position),
                            queued_depth: Some(queue_resp.depth),
                            can_generate: false,
                        });
                    } else {
                        cancel_queue_polling_for(poll.kind);
                        let target = match poll.kind {
                            EditionKind::Gm => &mut state.morning,
                            EditionKind::Gn => &mut state.evening,
                        };
                        target.set_source(BriefingSource::WaitingRoom {
                            kind: poll.kind,
                            date: poll.date.clone(),
                            job: None,
                            queued_position: None,
                            queued_depth: None,
                            can_generate: true,
                        });
                        target.toast = Some((
                            "Your queued request expired. Please try again.".to_string(),
                            gm_ui::widgets::BadgeTone::Warning,
                        ));
                    }
                    true
                }
                Err(err) => {
                    handle_api_error(state, &err);
                    if !is_terminal_poll_error(&err) {
                        let warning_text = poll_connection_warning(state.locale);
                        let show_warning = with_host(|h| {
                            h.queue_poll_failures = h.queue_poll_failures.saturating_add(1);
                            if h.queue_poll_failures >= MAX_POLL_RETRIES
                                && h.queue_connection_warning.is_none()
                            {
                                h.queue_connection_warning = Some(warning_text.clone());
                                true
                            } else {
                                false
                            }
                        });
                        maybe_schedule_queue_poll();
                        if show_warning {
                            let target = match poll.kind {
                                EditionKind::Gm => &mut state.morning,
                                EditionKind::Gn => &mut state.evening,
                            };
                            target.toast = Some((warning_text, gm_ui::widgets::BadgeTone::Warning));
                            return true;
                        }
                        return false;
                    }
                    cancel_queue_polling_for(poll.kind);
                    true
                }
            }
        });
    });
}

fn spawn_generate_briefing(date: String, kind: EditionKind) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.generate_briefing(&date, kind).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    if let Some(job_id) = resp.job {
                        cancel_queue_polling_for(kind);
                        start_preview_polling(job_id, kind, date, -1);
                    } else if resp.queued {
                        let target = match kind {
                            EditionKind::Gm => &mut state.morning,
                            EditionKind::Gn => &mut state.evening,
                        };
                        target.set_source(BriefingSource::WaitingRoom {
                            kind,
                            date: date.clone(),
                            job: None,
                            queued_position: resp.position,
                            queued_depth: resp.depth,
                            can_generate: false,
                        });
                        start_queued_briefing_polling(date, kind);
                    } else {
                        spawn_fetch_edition(Some(date), kind, state);
                    }
                    kick_activity_poll();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.toast = Some((err.to_string(), gm_ui::widgets::BadgeTone::Danger));
                    true
                });
            }
        }
    });
}

fn spawn_regenerate_briefing(req: BriefingRegenerateRequest) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let kind = req.kind;
    let date = req.date.clone();
    let client = build_client();
    spawn_local(async move {
        match client.regenerate_briefing(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    if let Some(job_id) = resp.job {
                        cancel_queue_polling_for(kind);
                        start_preview_polling(job_id, kind, date, -1);
                    } else if resp.queued {
                        let target = match kind {
                            EditionKind::Gm => &mut state.morning,
                            EditionKind::Gn => &mut state.evening,
                        };
                        target.set_source(BriefingSource::WaitingRoom {
                            kind,
                            date: date.clone(),
                            job: None,
                            queued_position: resp.position,
                            queued_depth: resp.depth,
                            can_generate: false,
                        });
                        start_queued_briefing_polling(date, kind);
                    } else {
                        spawn_fetch_edition(Some(date), kind, state);
                    }
                    kick_activity_poll();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.toast = Some((err.to_string(), gm_ui::widgets::BadgeTone::Danger));
                    true
                });
            }
        }
    });
}

fn spawn_recover_job(job_id: String, kind: EditionKind, date: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    let req_id = generate_page_token();
    spawn_local(async move {
        match client.recover_job(&job_id, &req_id).await {
            Ok(_) => {
                if with_host(|h| h.session_gen == session_gen) {
                    start_preview_polling(job_id, kind, date, -1);
                }
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.toast = Some((err.to_string(), gm_ui::widgets::BadgeTone::Danger));
                    true
                });
            }
        }
    });
}

fn spawn_reply_job_form(
    job_id: String,
    request_id: String,
    answers: std::collections::BTreeMap<String, serde_json::Value>,
    kind: EditionKind,
    date: String,
    is_checkin: bool,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    let req = FormReplyRequest {
        answer: answers,
        page: None,
    };
    spawn_local(async move {
        match client.reply_job_form(&job_id, &request_id, &req).await {
            Ok(_) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    let accepted = if is_checkin {
                        target.on_checkin_succeeded(&request_id)
                    } else {
                        target.on_job_form_succeeded(&request_id);
                        true
                    };
                    if accepted {
                        start_preview_polling(job_id, kind, date, -1);
                    }
                    accepted
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    if is_checkin {
                        target.on_checkin_failed(&request_id, err.to_string());
                    } else {
                        target.on_job_form_failed(&request_id, err.to_string());
                    }
                    true
                });
            }
        }
    });
}

fn spawn_reply_job_permission(
    job_id: String,
    request_id: String,
    decision: gm_core::chat::PermissionDecision,
    kind: EditionKind,
    date: String,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client
            .reply_job_permission(&job_id, &request_id, decision)
            .await
        {
            Ok(_) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.on_permission_succeeded(&request_id);
                    start_preview_polling(job_id, kind, date, -1);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.on_permission_failed(&request_id, err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_close_idea(entry_id: String, revision: i64, kind: EditionKind) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    let req = IdeaCloseRequest {
        id: entry_id.clone(),
        revision,
        closed: true,
        key: format!("gm_idea_{}", generate_page_token()),
    };
    spawn_local(async move {
        match client.close_idea(&req).await {
            Ok(_) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.on_close_idea_succeeded(&entry_id);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.on_close_idea_failed(&entry_id, err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_fetch_offline(kind: EditionKind) {
    let Some(handle) = current_handle() else {
        return;
    };
    let (cached_etag, session_gen) = with_host(|h| {
        (
            h.offline_cache
                .get(&kind)
                .and_then(|(etag, _)| etag.clone()),
            h.session_gen,
        )
    });
    spawn_local(async move {
        match browser::fetch_offline_with_etag(kind, cached_etag.as_deref()).await {
            Ok(OfflineFetchResult::NotModified) => {
                if let Some(snapshot) = with_host(|h| {
                    (h.session_gen == session_gen)
                        .then(|| h.offline_cache.get(&kind).map(|(_, snap)| snap.clone()))
                        .flatten()
                }) {
                    handle.update_if(move |state, tx| {
                        if with_host(|h| h.session_gen != session_gen) {
                            return false;
                        }
                        let current_offline = match kind {
                            EditionKind::Gm => &state.offline_morning,
                            EditionKind::Gn => &state.offline_evening,
                        };
                        if matches!(
                            &current_offline.source,
                            BriefingSource::Offline(existing) if existing.as_ref() == &snapshot
                        ) {
                            let retried = clear_errored_briefing_media(state, kind, true)
                                && sync_briefing_media_target(state, kind, true);
                            return retried;
                        }
                        state.apply_offline(snapshot);
                        clear_errored_briefing_media(state, kind, true);
                        sync_briefing_media_target(state, kind, true);
                        ensure_active_style_fonts(state);
                        tx.instant();
                        true
                    });
                }
            }
            Ok(OfflineFetchResult::Fresh { etag, snapshot }) => {
                let is_current = with_host(|h| {
                    if h.session_gen != session_gen {
                        return false;
                    }
                    h.offline_cache.insert(kind, (etag, snapshot.clone()));
                    true
                });
                if !is_current {
                    return;
                }
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_offline(snapshot);
                    clear_errored_briefing_media(state, kind, true);
                    sync_briefing_media_target(state, kind, true);
                    ensure_active_style_fonts(state);
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    if !state.has_blocking_overlay() {
                        state
                            .offline_for_mut(kind)
                            .set_source(BriefingSource::Error {
                                kind,
                                date: None,
                                message: err.to_string(),
                            });
                    }
                    true
                });
            }
        }
    });
}

fn spawn_fetch_schedule(
    mode: gm_core::schedule::ScheduleMode,
    offset: i32,
    state: &mut GoodMorningAppState,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    if state.schedule.schedule.is_none() {
        state.schedule.set_loading(true);
    } else {
        state.schedule.set_refreshing(true);
    }
    let (seq, session_gen) = with_host(|h| {
        h.schedule_seq = h.schedule_seq.wrapping_add(1);
        (h.schedule_seq, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        let res = match mode {
            gm_core::schedule::ScheduleMode::Week => client.schedule_week(offset).await,
            gm_core::schedule::ScheduleMode::Day => client.schedule_day(offset).await,
        };
        handle.update_if(move |state, tx| {
            if with_host(|h| h.session_gen != session_gen || h.schedule_seq != seq) {
                return false;
            }
            match res {
                Ok(resp) => {
                    state.apply_schedule(resp);
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                }
                Err(err) => {
                    handle_api_error(state, &err);
                    state.schedule.set_error(Some(err.to_string()));
                }
            }
            true
        });
    });
}

fn spawn_submit_schedule_tick(req: gm_core::schedule::ScheduleTickRequest) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.tick_schedule(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.schedule.apply_tick_confirmed_for_key(&req.key, &resp);
                    true
                });
            }
            Err(ApiError::Conflict { .. }) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state
                        .schedule
                        .apply_tick_conflict_for_key(&req.key, &req.date, &req.id);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.schedule.apply_tick_failed_for_key(
                        &req.key,
                        &req.date,
                        &req.id,
                        Some(err.to_string()),
                    );
                    true
                });
            }
        }
    });
}

fn spawn_fetch_chats(preferred_chat_id: Option<String>) {
    spawn_fetch_chats_inner(preferred_chat_id, true);
}

fn spawn_refresh_chat_list_only() {
    spawn_fetch_chats_inner(None, false);
}

fn spawn_fetch_chats_inner(preferred_chat_id: Option<String>, auto_select: bool) {
    let Some(handle) = current_handle() else {
        return;
    };
    let (seq, session_gen, selection_gen) = with_host(|h| {
        h.chat_list_seq = h.chat_list_seq.wrapping_add(1);
        (h.chat_list_seq, h.session_gen, h.chat_selection_gen)
    });
    let client = build_client();
    spawn_local(async move {
        match client.list_chats().await {
            Ok(list) => {
                let now_secs = js_sys::Date::now() / 1000.0;
                handle.update_if(move |state, tx| {
                    let (still_current, selection_unchanged) = with_host(|h| {
                        let ok = h.session_gen == session_gen && h.chat_list_seq == seq;
                        if ok {
                            h.chats_loaded = true;
                        }
                        (ok, h.chat_selection_gen == selection_gen)
                    });
                    if !still_current {
                        return false;
                    }
                    state.apply_chat_list(list);
                    if auto_select && selection_unchanged {
                        let auto_first = state.chat.list.chats.first().and_then(|top| {
                            let is_act = state.is_chat_active_in_activity(&top.id);
                            let setup_inc = state.is_setup_incomplete();
                            gm_chat::should_auto_resume_chat(top, now_secs, is_act, setup_inc)
                                .then(|| top.id.clone())
                        });
                        let candidate = {
                            let restored =
                                preferred_chat_id.or_else(|| state.chat.active_chat_id.clone());
                            if let Some(cid) = restored {
                                let has_draft = state.chat.has_unsent_or_active_work();
                                let keep = has_draft
                                    || state
                                        .chat
                                        .list
                                        .chats
                                        .iter()
                                        .find(|c| c.id == cid)
                                        .is_none_or(|top| {
                                            let is_act = state.is_chat_active_in_activity(&top.id);
                                            let setup_inc = state.is_setup_incomplete();
                                            gm_chat::should_auto_resume_chat(
                                                top, now_secs, is_act, setup_inc,
                                            )
                                        });
                                if keep {
                                    Some(cid)
                                } else {
                                    state.chat.start_new_chat();
                                    None
                                }
                            } else {
                                auto_first
                            }
                        };
                        if let Some(cid) = candidate {
                            if state.chat.active_chat_id.as_deref() != Some(cid.as_str()) {
                                state.chat.select_chat(&cid);
                            }
                            let limit = state.chat.history_limit;
                            spawn_fetch_chat_detail(cid, limit, true);
                        } else {
                            browser::record_metric_mark("route_data_ready");
                        }
                    } else {
                        browser::record_metric_mark("route_data_ready");
                    }
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen || h.chat_list_seq != seq) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.chat.error_banner = Some(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_poll_queued_chat(chat_id: String, limit: u32) {
    let Some(handle) = current_handle() else {
        return;
    };
    let (seq, poll_gen, session_gen) = with_host(|h| {
        h.chat_detail_seq = h.chat_detail_seq.wrapping_add(1);
        (h.chat_detail_seq, h.chat_poll_gen, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        match client.get_queue().await {
            Ok(queue_resp) => {
                let outcome = classify_queue_poll(&chat_id, &queue_resp);
                handle.update_if(move |state, _tx| {
                    if with_host(|h| {
                        h.session_gen != session_gen
                            || h.chat_detail_seq != seq
                            || h.chat_poll_gen != poll_gen
                    }) {
                        return false;
                    }
                    if state.chat.active_chat_id.as_deref() != Some(chat_id.as_str()) {
                        return false;
                    }
                    let prev_warning = with_host(|h| {
                        if h.chat_poll_gen == poll_gen {
                            h.chat_poll_failures = 0;
                            h.chat_connection_warning.take()
                        } else {
                            None
                        }
                    });
                    let cleared_warning = prev_warning.as_deref().is_some_and(|warn| {
                        if state.chat.error_banner.as_deref() == Some(warn) {
                            state.chat.error_banner = None;
                            true
                        } else {
                            false
                        }
                    });
                    match outcome {
                        QueuePollOutcome::StillQueued { position, depth } => {
                            let changed =
                                state.chat.update_queued_position(&chat_id, position, depth);
                            with_host(|h| {
                                if h.chat_poll_gen == poll_gen {
                                    h.chat_poll_id = Some(chat_id);
                                    h.chat_poll_limit = limit;
                                    h.chat_poll_mode = ChatPollMode::Queued;
                                }
                            });
                            maybe_schedule_chat_poll();
                            changed || cleared_warning
                        }
                        QueuePollOutcome::LeftQueue { dispatch_404_grace } => {
                            let changed = state.chat.clear_queued_for_dispatch(&chat_id);
                            with_host(|h| {
                                if h.chat_poll_gen == poll_gen {
                                    h.chat_poll_id = Some(chat_id.clone());
                                    h.chat_poll_limit = limit;
                                    h.chat_poll_mode = ChatPollMode::Detail;
                                    h.chat_dispatch_404_grace = dispatch_404_grace;
                                }
                            });
                            spawn_fetch_chat_detail(chat_id, limit, false);
                            spawn_refresh_chat_list_only();
                            changed || cleared_warning
                        }
                    }
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| {
                        h.session_gen != session_gen
                            || h.chat_detail_seq != seq
                            || h.chat_poll_gen != poll_gen
                    }) {
                        return false;
                    }
                    match decide_queue_poll_error(&err) {
                        QueuePollErrorOutcome::TerminalError => {
                            handle_api_error(state, &err);
                            cancel_chat_polling();
                            if state.chat.active_chat_id.as_deref() == Some(chat_id.as_str()) {
                                state.chat.on_load_older_failed(err.to_string());
                            }
                            true
                        }
                        QueuePollErrorOutcome::FallbackToDetail => {
                            let is_active =
                                state.chat.active_chat_id.as_deref() == Some(chat_id.as_str());
                            if is_active {
                                let changed = state.chat.clear_queued_for_dispatch(&chat_id);
                                with_host(|h| {
                                    if h.chat_poll_gen == poll_gen {
                                        h.chat_poll_id = Some(chat_id.clone());
                                        h.chat_poll_limit = limit;
                                        h.chat_poll_mode = ChatPollMode::Detail;
                                        h.chat_dispatch_404_grace = 0;
                                        h.chat_idle_recheck_grace = 0;
                                    }
                                });
                                spawn_fetch_chat_detail(chat_id, limit, false);
                                changed
                            } else {
                                cancel_chat_polling();
                                false
                            }
                        }
                        QueuePollErrorOutcome::RetryBackoff => {
                            if with_host(|h| {
                                h.chat_poll_gen == poll_gen
                                    && h.chat_poll_id.as_deref() == Some(chat_id.as_str())
                            }) {
                                let warning_text = poll_connection_warning(state.locale);
                                let show_warning = with_host(|h| {
                                    h.chat_poll_failures = h.chat_poll_failures.saturating_add(1);
                                    if h.chat_poll_failures >= MAX_POLL_RETRIES
                                        && h.chat_connection_warning.is_none()
                                    {
                                        h.chat_connection_warning = Some(warning_text.clone());
                                        true
                                    } else {
                                        false
                                    }
                                });
                                maybe_schedule_chat_poll();
                                if show_warning {
                                    state.chat.on_load_older_failed(warning_text);
                                    return true;
                                }
                                return false;
                            }
                            cancel_chat_polling();
                            if state.chat.active_chat_id.as_deref() == Some(chat_id.as_str()) {
                                state.chat.on_load_older_failed(err.to_string());
                            }
                            true
                        }
                    }
                });
            }
        }
    });
}

struct PreparedChatDetail {
    detail: gm_core::chat::ChatDetailResponse,
    queued_reply: Option<(u32, u32)>,
    queued_chat: Option<(u32, u32)>,
    idle_recheck_grace: u8,
}

async fn resolve_chat_detail_queue(
    client: &GoodMorningClient<BrowserTransport>,
    chat_id: &str,
    limit: u32,
    mut detail: gm_core::chat::ChatDetailResponse,
    check_queue_on_idle: bool,
) -> Result<PreparedChatDetail, ApiError> {
    let mut queued_reply = None;
    let mut queued_chat = None;
    let mut idle_recheck_grace = 0;
    if should_check_queue_after_detail(
        detail.reservation_required,
        &detail.state,
        check_queue_on_idle,
    ) {
        let queue_res = client.get_queue().await;
        match classify_detail_queue_check(
            &detail.chat,
            detail.reservation_required,
            &detail.state,
            check_queue_on_idle,
            &queue_res,
        ) {
            DetailQueueOutcome::QueuedReply { position, depth } => {
                queued_reply = Some((position, depth));
            }
            DetailQueueOutcome::QueuedChat { position, depth } => {
                queued_chat = Some((position, depth));
            }
            DetailQueueOutcome::RecheckDetailForPumpRace => {
                if let Ok(refreshed) = client.get_chat(chat_id, Some(limit)).await {
                    detail = refreshed;
                }
                if detail.state == gm_core::chat::ChatRunState::Idle {
                    // Concurrent gateway dispatch may still be forwarding the POST to the viewer.
                    idle_recheck_grace = DISPATCH_404_GRACE_POLLS;
                }
            }
            DetailQueueOutcome::TerminalError => {
                if let Err(q_err) = queue_res {
                    return Err(q_err);
                }
            }
            DetailQueueOutcome::None => {}
        }
    }
    Ok(PreparedChatDetail {
        detail,
        queued_reply,
        queued_chat,
        idle_recheck_grace,
    })
}

fn apply_chat_detail_terminal_error(
    handle: &AppHandle<GoodMorningAppState>,
    err: ApiError,
    seq: u64,
    poll_gen: u64,
    session_gen: u64,
) {
    handle.update_if(move |state, _tx| {
        if with_host(|h| {
            h.session_gen != session_gen || h.chat_detail_seq != seq || h.chat_poll_gen != poll_gen
        }) {
            return false;
        }
        handle_api_error(state, &err);
        cancel_chat_polling();
        true
    });
}

fn apply_chat_detail_success(
    handle: &AppHandle<GoodMorningAppState>,
    prepared: PreparedChatDetail,
    seq: u64,
    poll_gen: u64,
    session_gen: u64,
) {
    let PreparedChatDetail {
        detail,
        queued_reply,
        queued_chat,
        idle_recheck_grace,
    } = prepared;
    let unread = detail.unread;
    let detail_id = detail.chat.clone();
    handle.update_if(move |state, tx| {
        if with_host(|h| {
            h.session_gen != session_gen || h.chat_detail_seq != seq || h.chat_poll_gen != poll_gen
        }) {
            return false;
        }
        // Reject late response if user switched to another chat or started a new empty chat.
        if state.chat.active_chat_id.as_deref() != Some(detail_id.as_str()) {
            return false;
        }
        let applied = state.chat.set_detail(detail);
        let queued_changed = if let Some((pos, depth)) = queued_reply {
            state.chat.on_queued_reply_detected(&detail_id, pos, depth)
        } else if let Some((pos, depth)) = queued_chat {
            state.chat.update_queued_position(&detail_id, pos, depth)
        } else {
            false
        };
        let prev_warning = with_host(|h| {
            if h.chat_poll_gen == poll_gen {
                h.chat_poll_failures = 0;
                h.chat_dispatch_404_grace = 0;
                h.chat_connection_warning.take()
            } else {
                None
            }
        });
        let cleared_warning = prev_warning.as_deref().is_some_and(|warn| {
            if state.chat.error_banner.as_deref() == Some(warn) {
                state.chat.error_banner = None;
                true
            } else {
                false
            }
        });
        if applied {
            sync_chat_thumbnails(state);
            if unread {
                spawn_mark_chat_seen(detail_id.clone());
            }
            tx.instant();
        }
        let active_limit = state.chat.history_limit;
        let is_queued = state.chat.is_queued_for(&detail_id);
        let is_busy_or_waiting = state.chat.turn_status.is_busy()
            || matches!(state.chat.turn_status, ChatTurnStatus::Waiting { .. });
        match next_chat_poll_after_detail(
            queued_reply.or(queued_chat),
            is_queued,
            is_busy_or_waiting,
        ) {
            Some(mode) => {
                with_host(|h| {
                    if h.chat_poll_gen == poll_gen {
                        h.chat_poll_id = Some(detail_id);
                        h.chat_poll_limit = active_limit;
                        h.chat_poll_mode = mode;
                        h.chat_idle_recheck_grace = 0;
                    }
                });
                maybe_schedule_chat_poll();
            }
            None => {
                let keep_rechecking = with_host(|h| {
                    if h.chat_poll_gen != poll_gen {
                        return false;
                    }
                    if idle_recheck_grace > 0 {
                        h.chat_idle_recheck_grace = idle_recheck_grace;
                        h.chat_poll_id = Some(detail_id);
                        h.chat_poll_limit = active_limit;
                        h.chat_poll_mode = ChatPollMode::Detail;
                        true
                    } else if h.chat_idle_recheck_grace > 0 {
                        h.chat_idle_recheck_grace -= 1;
                        if h.chat_idle_recheck_grace > 0 {
                            h.chat_poll_id = Some(detail_id);
                            h.chat_poll_limit = active_limit;
                            h.chat_poll_mode = ChatPollMode::Detail;
                            true
                        } else {
                            h.chat_poll_id = None;
                            h.chat_poll_mode = ChatPollMode::Detail;
                            false
                        }
                    } else {
                        h.chat_poll_id = None;
                        h.chat_poll_mode = ChatPollMode::Detail;
                        false
                    }
                });
                if keep_rechecking {
                    maybe_schedule_chat_poll();
                }
            }
        }
        browser::record_metric_mark("route_data_ready");
        applied || queued_changed || cleared_warning
    });
}

fn apply_chat_detail_non_404_error(
    handle: &AppHandle<GoodMorningAppState>,
    chat_id: String,
    limit: u32,
    err: ApiError,
    seq: u64,
    poll_gen: u64,
    session_gen: u64,
    arm_retry_if_unarmed: bool,
) {
    handle.update_if(move |state, _tx| {
        if with_host(|h| {
            h.session_gen != session_gen || h.chat_detail_seq != seq || h.chat_poll_gen != poll_gen
        }) {
            return false;
        }
        handle_api_error(state, &err);
        if state.chat.active_chat_id.as_deref() != Some(chat_id.as_str()) {
            if is_terminal_poll_error(&err) {
                cancel_chat_polling();
                return true;
            }
            return false;
        }
        if !is_terminal_poll_error(&err)
            && with_host(|h| {
                h.chat_poll_gen == poll_gen
                    && (arm_retry_if_unarmed || h.chat_poll_id.as_deref() == Some(chat_id.as_str()))
            })
        {
            let warning_text = poll_connection_warning(state.locale);
            let show_warning = with_host(|h| {
                if h.chat_poll_gen == poll_gen {
                    h.chat_poll_id = Some(chat_id);
                    h.chat_poll_limit = limit;
                    h.chat_poll_mode = ChatPollMode::Detail;
                    h.chat_poll_failures = h.chat_poll_failures.saturating_add(1);
                    if h.chat_poll_failures >= MAX_POLL_RETRIES
                        && h.chat_connection_warning.is_none()
                    {
                        h.chat_connection_warning = Some(warning_text.clone());
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            });
            // Keep polling at the 30-second cap so a recovered connection or tab
            // return always resumes checking an in-flight turn.
            maybe_schedule_chat_poll();
            if show_warning {
                state.chat.on_load_older_failed(warning_text);
                return true;
            }
            return false;
        }
        state.chat.on_load_older_failed(err.to_string());
        if is_terminal_poll_error(&err) {
            cancel_chat_polling();
        }
        true
    });
}

fn spawn_fetch_chat_detail(chat_id: String, limit: u32, check_queue_on_idle: bool) {
    let Some(handle) = current_handle() else {
        return;
    };
    let (seq, poll_gen, session_gen) = with_host(|h| {
        h.chat_detail_seq = h.chat_detail_seq.wrapping_add(1);
        (h.chat_detail_seq, h.chat_poll_gen, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        match client.get_chat(&chat_id, Some(limit)).await {
            Ok(detail) => {
                match resolve_chat_detail_queue(
                    &client,
                    &chat_id,
                    limit,
                    detail,
                    check_queue_on_idle,
                )
                .await
                {
                    Ok(prepared) => {
                        apply_chat_detail_success(&handle, prepared, seq, poll_gen, session_gen);
                    }
                    Err(q_err) => {
                        apply_chat_detail_terminal_error(
                            &handle,
                            q_err,
                            seq,
                            poll_gen,
                            session_gen,
                        );
                    }
                }
            }
            Err(err) if err.is_not_found() => {
                let queue_res = client.get_queue().await;
                if let Ok(q) = &queue_res
                    && q.find_chat_entry(&chat_id).is_none()
                {
                    // `GET /api/queue` runs `pump_queue()`, which may have just dispatched this
                    // chat. Re-check `GET /api/chats/<id>` once before treating 404 as absent.
                    match client.get_chat(&chat_id, Some(limit)).await {
                        Ok(detail) => {
                            match resolve_chat_detail_queue(&client, &chat_id, limit, detail, false)
                                .await
                            {
                                Ok(prepared) => {
                                    apply_chat_detail_success(
                                        &handle,
                                        prepared,
                                        seq,
                                        poll_gen,
                                        session_gen,
                                    );
                                }
                                Err(q_err) => {
                                    apply_chat_detail_terminal_error(
                                        &handle,
                                        q_err,
                                        seq,
                                        poll_gen,
                                        session_gen,
                                    );
                                }
                            }
                            return;
                        }
                        Err(re_err) if !re_err.is_not_found() => {
                            apply_chat_detail_non_404_error(
                                &handle,
                                chat_id,
                                limit,
                                re_err,
                                seq,
                                poll_gen,
                                session_gen,
                                true,
                            );
                            return;
                        }
                        Err(_) => {}
                    }
                }
                handle.update_if(move |state, tx| {
                    if with_host(|h| {
                        h.session_gen != session_gen
                            || h.chat_detail_seq != seq
                            || h.chat_poll_gen != poll_gen
                    }) {
                        return false;
                    }
                    if state.chat.active_chat_id.as_deref() != Some(chat_id.as_str()) {
                        return false;
                    }
                    let current_grace = with_host(|h| {
                        if check_queue_on_idle
                            && h.chat_poll_id.as_deref() != Some(chat_id.as_str())
                            && h.chat_dispatch_404_grace == 0
                            && queue_res.as_ref().is_ok_and(|q| q.active == Some(true))
                        {
                            h.chat_dispatch_404_grace = DISPATCH_404_GRACE_POLLS;
                        }
                        h.chat_dispatch_404_grace
                    });
                    let is_queued = state.chat.is_queued_for(&chat_id);
                    match decide_chat_detail_404(&chat_id, &queue_res, current_grace, is_queued) {
                        ChatDetail404Outcome::RestoreQueued { position, depth } => {
                            state.chat.update_queued_position(&chat_id, position, depth);
                            with_host(|h| {
                                if h.chat_poll_gen == poll_gen {
                                    h.chat_poll_failures = 0;
                                    h.chat_connection_warning = None;
                                    h.chat_dispatch_404_grace = 0;
                                    h.chat_idle_recheck_grace = 0;
                                    h.chat_poll_id = Some(chat_id);
                                    h.chat_poll_limit = limit;
                                    h.chat_poll_mode = ChatPollMode::Queued;
                                }
                            });
                            maybe_schedule_chat_poll();
                            true
                        }
                        ChatDetail404Outcome::RetryDispatchGrace => {
                            with_host(|h| {
                                if h.chat_poll_gen == poll_gen {
                                    h.chat_dispatch_404_grace =
                                        h.chat_dispatch_404_grace.saturating_sub(1);
                                    h.chat_poll_id = Some(chat_id);
                                    h.chat_poll_limit = limit;
                                    h.chat_poll_mode = ChatPollMode::Detail;
                                }
                            });
                            maybe_schedule_chat_poll();
                            false
                        }
                        ChatDetail404Outcome::TerminalError => {
                            if let Err(q_err) = &queue_res {
                                handle_api_error(state, q_err);
                            }
                            cancel_chat_polling();
                            true
                        }
                        ChatDetail404Outcome::RetryQueueBackoff => {
                            let warning_text = poll_connection_warning(state.locale);
                            let show_warning = with_host(|h| {
                                if h.chat_poll_gen == poll_gen {
                                    h.chat_poll_id = Some(chat_id);
                                    h.chat_poll_limit = limit;
                                    h.chat_poll_mode = ChatPollMode::Queued;
                                    h.chat_poll_failures = h.chat_poll_failures.saturating_add(1);
                                    if h.chat_poll_failures >= MAX_POLL_RETRIES
                                        && h.chat_connection_warning.is_none()
                                    {
                                        h.chat_connection_warning = Some(warning_text.clone());
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            });
                            maybe_schedule_chat_poll();
                            if show_warning {
                                state.chat.on_load_older_failed(warning_text);
                                return true;
                            }
                            false
                        }
                        ChatDetail404Outcome::RetryDetailBackoff => {
                            let warning_text = poll_connection_warning(state.locale);
                            let show_warning = with_host(|h| {
                                if h.chat_poll_gen == poll_gen {
                                    h.chat_poll_id = Some(chat_id);
                                    h.chat_poll_limit = limit;
                                    h.chat_poll_mode = ChatPollMode::Detail;
                                    h.chat_poll_failures = h.chat_poll_failures.saturating_add(1);
                                    if h.chat_poll_failures >= MAX_POLL_RETRIES
                                        && h.chat_connection_warning.is_none()
                                    {
                                        h.chat_connection_warning = Some(warning_text.clone());
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            });
                            maybe_schedule_chat_poll();
                            if show_warning {
                                state.chat.on_load_older_failed(warning_text);
                                return true;
                            }
                            false
                        }
                        ChatDetail404Outcome::Unavailable => {
                            cancel_chat_polling();
                            let locale = state.locale;
                            let changed = state.chat.on_conversation_unavailable(&chat_id, locale);
                            if state.route == AppRoute::Chat {
                                replace_route_url(tx, AppRoute::Chat, None, None, None);
                            }
                            flush_workspace_to_session_storage(state);
                            spawn_refresh_chat_list_only();
                            changed
                        }
                    }
                });
            }
            Err(err) => {
                apply_chat_detail_non_404_error(
                    &handle,
                    chat_id,
                    limit,
                    err,
                    seq,
                    poll_gen,
                    session_gen,
                    false,
                );
            }
        }
    });
}

fn maybe_schedule_chat_poll() {
    let scheduled = with_host(|h| {
        if !h.visible || h.chat_poll_scheduled || h.chat_poll_id.is_none() {
            return None;
        }
        h.chat_poll_scheduled = true;
        h.chat_poll_timer_gen = h.chat_poll_timer_gen.wrapping_add(1);
        let base_ms = match h.chat_poll_mode {
            ChatPollMode::Queued => QUEUE_POLL_MS,
            ChatPollMode::Detail => CHAT_POLL_MS,
        };
        Some((
            h.chat_poll_gen,
            h.chat_poll_timer_gen,
            next_poll_delay_ms(base_ms, h.chat_poll_failures),
        ))
    });
    let Some((expected_epoch, expected_timer_gen, delay_ms)) = scheduled else {
        return;
    };
    let timer = browser::set_cancellable_timeout(delay_ms, move || {
        let next = with_host(|h| {
            if h.chat_poll_gen != expected_epoch || h.chat_poll_timer_gen != expected_timer_gen {
                return None;
            }
            h.chat_poll_scheduled = false;
            h.chat_poll_timer = None;
            if !h.visible {
                return None;
            }
            h.chat_poll_id
                .clone()
                .map(|cid| (cid, h.chat_poll_limit, h.chat_poll_mode))
        });
        if let Some((cid, limit, mode)) = next {
            match mode {
                ChatPollMode::Queued => spawn_poll_queued_chat(cid, limit),
                ChatPollMode::Detail => spawn_fetch_chat_detail(cid, limit, false),
            }
        }
    });
    with_host(|h| {
        if h.chat_poll_gen == expected_epoch && h.chat_poll_timer_gen == expected_timer_gen {
            h.chat_poll_timer = timer;
            if h.chat_poll_timer.is_none() {
                h.chat_poll_scheduled = false;
            }
        }
    });
}

fn spawn_mark_chat_seen(chat_id: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        if let Err(err) = client.mark_chat_seen(&chat_id).await
            && matches!(
                err,
                ApiError::Unauthorized | ApiError::PasswordChangeRequired
            )
        {
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen) {
                    return false;
                }
                handle_api_error(state, &err);
                true
            });
        }
    });
}

fn spawn_send_chat_message(
    chat_id: Option<String>,
    turn_id: String,
    mode: ChatMode,
    text: String,
    attachment_ids: Vec<String>,
    page_token: String,
    limit: u32,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        let res = match chat_id.as_deref() {
            Some(cid) => {
                let req = ChatSendRequest {
                    id: turn_id,
                    text,
                    attachments: attachment_ids,
                    page: Some(page_token),
                };
                client.send_chat_message(cid, &req).await
            }
            None => {
                let req = ChatStartRequest {
                    id: turn_id,
                    mode,
                    text,
                    attachments: attachment_ids,
                    page: Some(page_token),
                };
                client.start_chat(&req).await
            }
        };
        let origin_chat = chat_id;
        handle.update_if(move |state, tx| {
            if with_host(|h| h.session_gen != session_gen) {
                return false;
            }
            match res {
                Ok(receipt) => {
                    let target_chat = if !receipt.chat.is_empty() {
                        Some(receipt.chat.clone())
                    } else {
                        origin_chat.clone()
                    };
                    state
                        .chat
                        .on_send_succeeded_for_origin(origin_chat.as_deref(), &receipt);
                    let still_viewing =
                        state.chat.active_chat_id.as_deref() == target_chat.as_deref();
                    if still_viewing {
                        if let Some(cid) = target_chat {
                            if state.route == AppRoute::Chat {
                                push_route_url(tx, AppRoute::Chat, None, Some(&cid), None);
                            }
                            flush_workspace_to_session_storage(state);
                            arm_chat_poll(cid, limit, poll_mode_for_receipt(receipt.queued));
                            spawn_refresh_chat_list_only();
                        }
                    } else {
                        // Refresh the conversation sidebar without hijacking selection (including
                        // when the user switched to "New chat").
                        spawn_refresh_chat_list_only();
                    }
                    kick_activity_poll();
                }
                Err(err) => {
                    handle_api_error(state, &err);
                    state
                        .chat
                        .on_send_failed_for_origin(origin_chat.as_deref(), err.to_string());
                }
            }
            true
        });
    });
}

fn spawn_reply_chat_form(
    chat_id: String,
    request_id: String,
    answers: std::collections::BTreeMap<String, serde_json::Value>,
    page_token: String,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    let req = FormReplyRequest {
        answer: answers,
        page: Some(page_token),
    };
    spawn_local(async move {
        match client.reply_chat_form(&chat_id, &request_id, &req).await {
            Ok(receipt) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.chat.on_form_reply_succeeded_with_receipt(
                        &chat_id,
                        &request_id,
                        &receipt,
                    );
                    let limit = state.chat.history_limit;
                    if state.chat.active_chat_id.as_deref() == Some(chat_id.as_str()) {
                        if receipt.queued {
                            arm_chat_poll(chat_id, limit, ChatPollMode::Queued);
                        } else {
                            spawn_fetch_chat_detail(chat_id, limit, false);
                        }
                    }
                    kick_activity_poll();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state
                        .chat
                        .on_form_reply_failed(&request_id, err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_reply_chat_permission(
    chat_id: String,
    request_id: String,
    decision: gm_core::chat::PermissionDecision,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client
            .reply_chat_permission(&chat_id, &request_id, decision)
            .await
        {
            Ok(receipt) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.chat.on_permission_reply_succeeded_with_receipt(
                        &chat_id,
                        &request_id,
                        &receipt,
                    );
                    let limit = state.chat.history_limit;
                    if state.chat.active_chat_id.as_deref() == Some(chat_id.as_str()) {
                        if receipt.queued {
                            arm_chat_poll(chat_id, limit, ChatPollMode::Queued);
                        } else {
                            spawn_fetch_chat_detail(chat_id, limit, false);
                        }
                    }
                    kick_activity_poll();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state
                        .chat
                        .on_permission_reply_failed(&request_id, err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_claim_chat_setting(chat_id: String, seq: u64, setting: String, page: String, tap: bool) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    let req = ChatSettingClaimRequest {
        setting: setting.clone(),
        page,
        tap,
    };
    spawn_local(async move {
        match client.claim_chat_setting(&chat_id, seq, &req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    if resp.claimed {
                        state
                            .chat
                            .on_setting_claim_succeeded(&chat_id, seq, "Done.");
                        let page = state.route.bootstrap_page().map(str::to_string);
                        spawn_fetch_bootstrap(page, false);
                    } else {
                        state.chat.on_setting_claim_failed(
                            &chat_id,
                            seq,
                            "Setting change was already handled.",
                        );
                    }
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state
                        .chat
                        .on_setting_claim_failed(&chat_id, seq, err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_fetch_letters(week: Option<String>) {
    let Some(handle) = current_handle() else {
        return;
    };
    let (seq, session_gen) = with_host(|h| {
        h.letters_seq = h.letters_seq.wrapping_add(1);
        (h.letters_seq, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        match client.letters(week.as_deref()).await {
            Ok(resp) => {
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.session_gen != session_gen || h.letters_seq != seq) {
                        return false;
                    }
                    state.apply_letters(resp);
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen || h.letters_seq != seq) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.letters.set_error(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_fetch_about_me() {
    let Some(handle) = current_handle() else {
        return;
    };
    let (seq, session_gen) = with_host(|h| {
        h.about_me_seq = h.about_me_seq.wrapping_add(1);
        (h.about_me_seq, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        match client.about_me().await {
            Ok(resp) => {
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.session_gen != session_gen || h.about_me_seq != seq) {
                        return false;
                    }
                    state.apply_about_me(resp);
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen || h.about_me_seq != seq) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.about_me.loading = false;
                    state.about_me.error = Some(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_save_about_me(req: gm_core::secondary::AboutMePatchRequest) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    let field = req.field.clone();
    spawn_local(async move {
        match client.patch_about_me(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_about_me_saved(resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.apply_about_me_failed(&field, err.to_string());
                    true
                });
            }
        }
    });
}

fn start_activity_polling(active: bool) {
    let initial = with_host(|h| {
        let slot = &mut h.activity_poll;
        slot.gen_id = slot.gen_id.wrapping_add(1);
        slot.timer_gen = slot.timer_gen.wrapping_add(1);
        slot.timer = None;
        slot.enabled = true;
        slot.active = active;
        slot.scheduled = false;
        slot.in_flight = false;
        slot.refresh_pending = false;
        slot.consecutive_failures = 0;
        if h.visible {
            Some((slot.gen_id, h.session_gen))
        } else {
            None
        }
    });
    if let Some((gen_id, session_gen)) = initial {
        spawn_poll_activity_tick(gen_id, session_gen);
    }
}

fn kick_activity_poll() {
    let next = with_host(|h| {
        if !h.visible || !h.activity_poll.enabled {
            return None;
        }
        let slot = &mut h.activity_poll;
        slot.consecutive_failures = 0;
        slot.timer_gen = slot.timer_gen.wrapping_add(1);
        slot.timer = None;
        slot.scheduled = false;
        if slot.in_flight {
            slot.refresh_pending = true;
            return None;
        }
        Some((slot.gen_id, h.session_gen))
    });
    if let Some((gen_id, session_gen)) = next {
        spawn_poll_activity_tick(gen_id, session_gen);
    }
}

fn maybe_schedule_activity_poll() {
    let scheduled = with_host(|h| {
        if !h.visible {
            return None;
        }
        let slot = &mut h.activity_poll;
        if !slot.enabled || slot.scheduled || slot.in_flight {
            return None;
        }
        let base_ms = if slot.active {
            ACTIVITY_POLL_ACTIVE_MS
        } else {
            ACTIVITY_POLL_IDLE_MS
        };
        let delay_ms = next_poll_delay_ms(base_ms, slot.consecutive_failures);
        slot.scheduled = true;
        slot.timer_gen = slot.timer_gen.wrapping_add(1);
        Some((slot.gen_id, slot.timer_gen, h.session_gen, delay_ms))
    });
    let Some((expected_gen, expected_timer_gen, expected_session_gen, delay_ms)) = scheduled else {
        return;
    };
    let timer = browser::set_cancellable_timeout(delay_ms, move || {
        let should_run = with_host(|h| {
            let visible = h.visible;
            let session_matches = h.session_gen == expected_session_gen;
            let slot = &mut h.activity_poll;
            if !session_matches
                || !slot.enabled
                || slot.gen_id != expected_gen
                || slot.timer_gen != expected_timer_gen
            {
                return false;
            }
            slot.scheduled = false;
            slot.timer = None;
            visible && !slot.in_flight
        });
        if should_run {
            spawn_poll_activity_tick(expected_gen, expected_session_gen);
        }
    });
    with_host(|h| {
        let slot = &mut h.activity_poll;
        if h.session_gen == expected_session_gen
            && slot.enabled
            && slot.gen_id == expected_gen
            && slot.timer_gen == expected_timer_gen
        {
            slot.timer = timer;
            if slot.timer.is_none() {
                slot.scheduled = false;
            }
        }
    });
}

fn spawn_poll_activity_tick(expected_gen: u64, session_gen: u64) {
    let Some(handle) = current_handle() else {
        return;
    };
    let seq = with_host(|h| {
        if h.session_gen != session_gen
            || !h.activity_poll.enabled
            || h.activity_poll.gen_id != expected_gen
        {
            return None;
        }
        h.activity_poll.in_flight = true;
        h.activity_poll.refresh_pending = false;
        h.activity_seq = h.activity_seq.wrapping_add(1);
        Some(h.activity_seq)
    });
    let Some(seq) = seq else {
        return;
    };
    let client = build_client();
    spawn_local(async move {
        match client.activity().await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    let valid = with_host(|h| {
                        h.session_gen == session_gen
                            && h.activity_seq == seq
                            && h.activity_poll.enabled
                            && h.activity_poll.gen_id == expected_gen
                    });
                    if !valid {
                        return false;
                    }
                    if state.is_offline_route() || state.is_unauthorized() {
                        cancel_activity_polling();
                        return false;
                    }
                    let mut changed = false;
                    if state.activity.items != resp.activity
                        || state.activity.loading
                        || state.activity.error.is_some()
                    {
                        state.apply_activity(resp);
                        changed = true;
                    }
                    let is_active = state.activity.total_active() > 0;
                    let run_followup = with_host(|h| {
                        let visible = h.visible;
                        let slot = &mut h.activity_poll;
                        slot.in_flight = false;
                        slot.consecutive_failures = 0;
                        slot.active = is_active;
                        let pending = slot.refresh_pending;
                        slot.refresh_pending = false;
                        visible && slot.enabled && pending
                    });
                    if run_followup {
                        spawn_poll_activity_tick(expected_gen, session_gen);
                    } else {
                        maybe_schedule_activity_poll();
                    }
                    changed
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    let valid = with_host(|h| {
                        h.session_gen == session_gen
                            && h.activity_seq == seq
                            && h.activity_poll.enabled
                            && h.activity_poll.gen_id == expected_gen
                    });
                    if !valid {
                        return false;
                    }
                    if matches!(
                        err,
                        ApiError::Unauthorized | ApiError::PasswordChangeRequired
                    ) {
                        with_host(|h| {
                            h.activity_poll.in_flight = false;
                            h.activity_poll.refresh_pending = false;
                        });
                        handle_api_error(state, &err);
                        cancel_activity_polling();
                        return true;
                    }
                    // Treat HTTP 503 and transient network/5xx errors in background polling as
                    // temporary backoff failures without popping the full-screen Maintenance modal
                    // or stopping polling. After 2 consecutive failures, mark known active items
                    // "unavailable" while preserving their links (matching `activity.js`).
                    let (failures, run_followup) = with_host(|h| {
                        let visible = h.visible;
                        let slot = &mut h.activity_poll;
                        slot.in_flight = false;
                        slot.consecutive_failures = slot.consecutive_failures.saturating_add(1);
                        let f = slot.consecutive_failures;
                        let pending = slot.refresh_pending;
                        slot.refresh_pending = false;
                        (f, visible && slot.enabled && pending)
                    });
                    let mut changed = false;
                    if failures >= 2 && !state.activity.items.is_empty() {
                        changed = state.activity.mark_items_unavailable();
                    }
                    if run_followup {
                        spawn_poll_activity_tick(expected_gen, session_gen);
                    } else {
                        maybe_schedule_activity_poll();
                    }
                    changed
                });
            }
        }
    });
}

fn spawn_fetch_activity() {
    let Some(handle) = current_handle() else {
        return;
    };
    let (seq, session_gen) = with_host(|h| {
        h.activity_seq = h.activity_seq.wrapping_add(1);
        (h.activity_seq, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        match client.activity().await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen || h.activity_seq != seq) {
                        return false;
                    }
                    if state.activity.items == resp.activity
                        && !state.activity.loading
                        && state.activity.error.is_none()
                    {
                        return false;
                    }
                    state.apply_activity(resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen || h.activity_seq != seq) {
                        return false;
                    }
                    if matches!(
                        err,
                        ApiError::Unauthorized | ApiError::PasswordChangeRequired
                    ) {
                        handle_api_error(state, &err);
                    }
                    state.apply_activity_error(err.to_string());
                    true
                });
            }
        }
    });
}

fn arm_overlay_close_timer(target_ms: f64, now_ms: f64) {
    let maybe_gen = with_host(|h| {
        if target_ms <= h.overlay_close_timer_target_ms + 0.5 {
            return None;
        }
        h.overlay_close_timer_gen = h.overlay_close_timer_gen.wrapping_add(1);
        h.overlay_close_timer_target_ms = target_ms;
        Some(h.overlay_close_timer_gen)
    });
    let Some(gen_id) = maybe_gen else {
        return;
    };
    let delay_ms = ((target_ms - now_ms).ceil() as i32 + 15).clamp(15, 250);
    browser::set_timeout(delay_ms, move || {
        if with_host(|h| h.overlay_close_timer_gen != gen_id) {
            return;
        }
        let Some(handle) = current_handle() else {
            return;
        };
        handle.update_if(move |state, _tx| {
            if with_host(|h| h.overlay_close_timer_gen != gen_id) {
                return false;
            }
            if state.overlay_closing_until_ms <= 0.0 {
                with_host(|h| {
                    if h.overlay_close_timer_gen == gen_id {
                        h.overlay_close_timer_target_ms = 0.0;
                    }
                });
                return false;
            }
            if state.overlay_closing_until_ms > target_ms + 0.5 {
                let next_target = state.overlay_closing_until_ms;
                let next_now = state.host_now_ms;
                arm_overlay_close_timer(next_target, next_now);
                return false;
            }
            state.overlay_closing_until_ms = 0.0;
            with_host(|h| {
                if h.overlay_close_timer_gen == gen_id {
                    h.overlay_close_timer_target_ms = 0.0;
                }
            });
            true
        });
    });
}

fn clear_location_debounce_timer() {
    with_host(|h| {
        h.location_debounce_timer = None;
    });
}

fn arm_location_debounce_timer(search_rev: u64, delay_ms: u32) {
    let already_armed =
        with_host(|h| h.location_debounce_timer.is_some() && h.location_debounce_rev == search_rev);
    if already_armed {
        return;
    }
    let delay = delay_ms.max(1);
    let timer = browser::set_cancellable_timeout(delay as i32, move || {
        with_host(|h| {
            if h.location_debounce_rev == search_rev {
                h.location_debounce_timer = None;
            }
        });
        let Some(handle) = current_handle() else {
            return;
        };
        handle.update_if(move |state, _tx| {
            if state.overlay != ActiveOverlay::Location
                || state.location.search_revision != search_rev
                || state.location.pending_debounce_query.is_none()
            {
                return false;
            }
            state.tick_location_debounce(delay);
            true
        });
    });
    with_host(|h| {
        h.location_debounce_rev = search_rev;
        h.location_debounce_timer = timer;
    });
}

fn spawn_search_location(query: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let (seq, session_gen) = with_host(|h| {
        h.location_seq = h.location_seq.wrapping_add(1);
        (h.location_seq, h.session_gen)
    });
    let client = build_client();
    spawn_local(async move {
        match client.search_locations(&query).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen || h.location_seq != seq) {
                        return false;
                    }
                    state.apply_location_search_for(&query, resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen || h.location_seq != seq) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.apply_location_search_error(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_save_location(req: gm_core::secondary::LocationSaveRequest) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.set_location(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    let prev_today = state.bootstrap.as_ref().and_then(|b| b.today.clone());
                    let new_today = resp.date.clone();
                    state.apply_location_saved(resp);
                    with_host(|h| {
                        h.loaded_edition_gm = None;
                        h.loaded_edition_gn = None;
                        h.prefetch_started_gen = 0;
                    });
                    if state.route != AppRoute::Schedule {
                        state.schedule.schedule = None;
                    }
                    match state.route {
                        AppRoute::Morning => {
                            let cur = state.morning.date().trim().to_string();
                            let target_date = (!cur.is_empty()
                                && prev_today.as_deref() != Some(cur.as_str()))
                            .then_some(cur);
                            spawn_fetch_edition(target_date, EditionKind::Gm, state);
                        }
                        AppRoute::Evening => {
                            let cur = state.evening.date().trim().to_string();
                            let target_date = (!cur.is_empty()
                                && prev_today.as_deref() != Some(cur.as_str()))
                            .then_some(cur);
                            spawn_fetch_edition(target_date, EditionKind::Gn, state);
                        }
                        AppRoute::Schedule => {
                            let mode = state.schedule.requested_mode();
                            let offset = state.schedule.schedule.as_ref().map_or(0, |s| s.offset);
                            spawn_fetch_schedule(mode, offset, state);
                        }
                        _ => {}
                    }
                    if !state.is_offline_route() && !state.is_unauthorized() {
                        spawn_prefetch_all_routes(
                            session_gen,
                            state.route,
                            Some(new_today).filter(|d| !d.trim().is_empty()),
                            state.schedule.requested_mode(),
                        );
                    }
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.apply_location_save_error(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_save_appearance(appearance: gm_core::appearance::Appearance) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.set_color_schemes(&appearance).await {
            Ok(saved) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_appearance_saved(saved);
                    ensure_active_style_fonts(state);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.apply_appearance_failed(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_save_language(locale: gm_core::appearance::Locale) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.set_language(locale).await {
            Ok(saved) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    state.apply_language_saved(saved.language);
                    with_host(|h| {
                        h.loaded_edition_gm = None;
                        h.loaded_edition_gn = None;
                        h.release_loaded = false;
                        h.prefetch_started_gen = 0;
                    });
                    if state.route != AppRoute::Schedule {
                        state.schedule.schedule = None;
                    }
                    if state.route != AppRoute::Letters {
                        state.letters.data = None;
                    }
                    if state.route != AppRoute::AboutMe {
                        state.about_me.data = None;
                    }
                    ensure_active_style_fonts(state);
                    // Refresh current route content in the newly selected language while
                    // preserving any currently viewed dated archive edition!
                    match state.route {
                        AppRoute::Morning => {
                            let date = current_briefing_date(state, EditionKind::Gm);
                            spawn_fetch_edition(date, EditionKind::Gm, state);
                        }
                        AppRoute::Evening => {
                            let date = current_briefing_date(state, EditionKind::Gn);
                            spawn_fetch_edition(date, EditionKind::Gn, state);
                        }
                        AppRoute::Schedule => {
                            let mode = state.schedule.requested_mode();
                            let offset = state.schedule.schedule.as_ref().map_or(0, |s| s.offset);
                            spawn_fetch_schedule(mode, offset, state);
                        }
                        AppRoute::Letters => {
                            spawn_fetch_letters(state.letters.selected_week.clone());
                        }
                        AppRoute::AboutMe => spawn_fetch_about_me(),
                        _ => {}
                    }
                    if !state.is_offline_route() && !state.is_unauthorized() {
                        let today_opt = state
                            .bootstrap
                            .as_ref()
                            .and_then(|b| b.today.clone())
                            .filter(|d| !d.trim().is_empty());
                        spawn_prefetch_all_routes(
                            session_gen,
                            state.route,
                            today_opt,
                            state.schedule.requested_mode(),
                        );
                    }
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.apply_language_failed(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_fetch_release_info() {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        match client.release_info().await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    with_host(|h| h.release_loaded = true);
                    state.apply_release_info(resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.session_gen != session_gen) {
                        return false;
                    }
                    handle_api_error(state, &err);
                    state.apply_release_info_failed(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_mark_release_seen(version: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let session_gen = with_host(|h| h.session_gen);
    let client = build_client();
    spawn_local(async move {
        if let Ok(resp) = client.acknowledge_release(&version).await {
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.session_gen != session_gen) {
                    return false;
                }
                state.apply_release_seen(resp);
                true
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Single-Size Media Loading (Desk APNGs render via browser-native `El::web_image_fit`)
// ---------------------------------------------------------------------------

fn sync_briefing_media(state: &mut GoodMorningAppState, kind: EditionKind) {
    let _ = sync_briefing_media_target(state, kind, false);
}

fn clear_errored_briefing_media(
    state: &mut GoodMorningAppState,
    kind: EditionKind,
    offline: bool,
) -> bool {
    let target = match (offline, kind) {
        (false, EditionKind::Gm) => &mut state.morning,
        (false, EditionKind::Gn) => &mut state.evening,
        (true, EditionKind::Gm) => &mut state.offline_morning,
        (true, EditionKind::Gn) => &mut state.offline_evening,
    };
    let errored: Vec<(String, rune::ImageId)> = target
        .loaded_media
        .iter()
        .filter(|(_, img)| img.error().is_some())
        .map(|(url, img)| (url.clone(), img.id()))
        .collect();
    if errored.is_empty() {
        return false;
    }
    for (url, id) in errored {
        target.loaded_media.remove(&url);
        if let Some(reg) = state.assets.as_ref() {
            reg.cache.evict(id);
        }
    }
    true
}

fn sync_errored_briefing_media_fallbacks(state: &mut GoodMorningAppState) -> bool {
    let mut started = false;
    for (kind, offline) in [
        (EditionKind::Gm, false),
        (EditionKind::Gn, false),
        (EditionKind::Gm, true),
        (EditionKind::Gn, true),
    ] {
        let has_error = match (offline, kind) {
            (false, EditionKind::Gm) => state
                .morning
                .loaded_media
                .values()
                .any(|img| img.error().is_some()),
            (false, EditionKind::Gn) => state
                .evening
                .loaded_media
                .values()
                .any(|img| img.error().is_some()),
            (true, EditionKind::Gm) => state
                .offline_morning
                .loaded_media
                .values()
                .any(|img| img.error().is_some()),
            (true, EditionKind::Gn) => state
                .offline_evening
                .loaded_media
                .values()
                .any(|img| img.error().is_some()),
        };
        if has_error && sync_briefing_media_target(state, kind, offline) {
            started = true;
        }
    }
    started
}

fn collect_next_briefing_media_urls(target: &gm_briefing::BriefingViewState) -> Vec<String> {
    // Zero allocations when every story/cover already has a pending, ready, or settled fallback.
    let mut to_fetch: Vec<String> = Vec::new();
    let mut visit = |small_src: Option<&str>, src: &str| {
        let next_url = crate::next_briefing_media_url(small_src, src, |u| {
            if to_fetch.iter().any(|queued| queued == u) {
                return crate::MediaLoadState::PendingOrReady;
            }
            match target.loaded_media.get(u) {
                None => crate::MediaLoadState::Missing,
                Some(img) if img.error().is_some() => crate::MediaLoadState::Errored,
                Some(_) => crate::MediaLoadState::PendingOrReady,
            }
        });
        if let Some(url) = next_url {
            to_fetch.push(url.to_string());
        }
    };
    for section in target.sections() {
        for block in &section.blocks {
            match block {
                BriefingBlock::News(news) => {
                    for item in &news.stories {
                        if let Some(img) = item.image.as_ref() {
                            visit(img.small_src.as_deref(), &img.src);
                        }
                    }
                }
                BriefingBlock::Episodes(episodes) => {
                    for item in &episodes.items {
                        if let Some(img) = item.image.as_ref() {
                            visit(img.small_src.as_deref(), &img.src);
                        }
                    }
                }
                BriefingBlock::Deals(deals) => {
                    for item in &deals.items {
                        if let Some(img) = item.image.as_ref() {
                            visit(img.small_src.as_deref(), &img.src);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    to_fetch
}

fn sync_briefing_media_target(
    state: &mut GoodMorningAppState,
    kind: EditionKind,
    offline: bool,
) -> bool {
    let Some(reg) = state.assets.as_ref() else {
        return false;
    };
    let target = match (offline, kind) {
        (false, EditionKind::Gm) => &mut state.morning,
        (false, EditionKind::Gn) => &mut state.evening,
        (true, EditionKind::Gm) => &mut state.offline_morning,
        (true, EditionKind::Gn) => &mut state.offline_evening,
    };
    // Fetch `small_src` first when present; only fall back to full `src` if `small_src` failed
    // (`error().is_some()`), so we never double-download on the happy path.
    let to_fetch = collect_next_briefing_media_urls(target);
    if to_fetch.is_empty() {
        return false;
    }
    for url in to_fetch {
        let img = reg.cache.url(&url, 180.0, 2.0);
        target.loaded_media.insert(url, img);
    }
    true
}

fn sync_chat_thumbnails(state: &mut GoodMorningAppState) {
    let Some(reg) = state.assets.as_ref() else {
        return;
    };
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(detail) = state.chat.detail.as_ref() {
        for msg in &detail.messages {
            for att in &msg.attachments {
                let url = att.image_url();
                if att.is_image()
                    && url.starts_with('/')
                    && !url.starts_with("//")
                    && !state.chat.attachment_thumbnails.contains_key(&att.id)
                {
                    pairs.push((att.id.clone(), url));
                }
            }
        }
    }
    for (id, url) in pairs {
        let img = reg.cache.url(&url, 160.0, 2.0);
        state.chat.register_attachment_thumbnail(id, img);
    }
}

// ---------------------------------------------------------------------------
// History URL, Document Title, & Workspace Persistence Helpers
// ---------------------------------------------------------------------------

fn push_route_url(
    tx: &mut Tx,
    route: AppRoute,
    edition_date: Option<&str>,
    chat_id: Option<&str>,
    letter_week: Option<&str>,
) {
    let (preserve_cpu, preserve_webgl2) = with_host(|h| (h.preserve_cpu, h.preserve_webgl2));
    let url = format_web_url(
        route,
        edition_date,
        chat_id,
        letter_week,
        preserve_cpu,
        preserve_webgl2,
    );
    let should_push = with_host(|h| {
        if h.last_pushed_url == url {
            false
        } else {
            h.last_pushed_url = url.clone();
            true
        }
    });
    if should_push {
        let _ = tx.push_url(&url);
    }
}

fn replace_route_url(
    tx: &mut Tx,
    route: AppRoute,
    edition_date: Option<&str>,
    chat_id: Option<&str>,
    letter_week: Option<&str>,
) {
    let (preserve_cpu, preserve_webgl2) = with_host(|h| (h.preserve_cpu, h.preserve_webgl2));
    let url = format_web_url(
        route,
        edition_date,
        chat_id,
        letter_week,
        preserve_cpu,
        preserve_webgl2,
    );
    let should_replace = with_host(|h| {
        if h.last_pushed_url == url {
            false
        } else {
            h.last_pushed_url = url.clone();
            true
        }
    });
    if should_replace {
        let _ = tx.replace_url(&url);
    }
}

fn flush_workspace_to_session_storage(state: &GoodMorningAppState) {
    let scope = with_host(|h| h.workspace_scope.clone());
    let ws = TabWorkspaceState {
        active_chat_id: state.chat.active_chat_id.clone(),
        composer_draft: state.chat.composer.text.clone(),
        schedule_mode: Some(state.schedule.requested_mode()),
        schedule_offset: state.schedule.schedule.as_ref().map_or(0, |s| s.offset),
        chat_away_since_secs: state.chat_away_since_secs,
    };
    browser::save_workspace_state(&scope, &ws);
}

fn sync_document_title_and_meta(state: &GoodMorningAppState) {
    let title = match (state.route, state.locale) {
        (AppRoute::Morning | AppRoute::Offline(EditionKind::Gm), Locale::En) => {
            "Morning briefing — GoodMorning"
        }
        (AppRoute::Morning | AppRoute::Offline(EditionKind::Gm), Locale::ZhCn) => {
            "早间简报 — GoodMorning"
        }
        (AppRoute::Evening | AppRoute::Offline(EditionKind::Gn), Locale::En) => {
            "Evening briefing — GoodMorning"
        }
        (AppRoute::Evening | AppRoute::Offline(EditionKind::Gn), Locale::ZhCn) => {
            "晚间简报 — GoodMorning"
        }
        (AppRoute::Schedule, Locale::En) => "Schedule — GoodMorning",
        (AppRoute::Schedule, Locale::ZhCn) => "日程 — GoodMorning",
        (AppRoute::Chat, Locale::En) => "Secretary — GoodMorning",
        (AppRoute::Chat, Locale::ZhCn) => "秘书 — GoodMorning",
        (AppRoute::Letters, Locale::En) => "Letters — GoodMorning",
        (AppRoute::Letters, Locale::ZhCn) => "每周来信 — GoodMorning",
        (AppRoute::AboutMe, Locale::En) => "About me — GoodMorning",
        (AppRoute::AboutMe, Locale::ZhCn) => "关于我 — GoodMorning",
        (AppRoute::Initialize, Locale::En) => "Initialize — GoodMorning",
        (AppRoute::Initialize, Locale::ZhCn) => "初始化秘书 — GoodMorning",
    };
    let meta = (title, state.locale, state.effective_is_night());
    let should_update = with_host(|h| {
        if h.last_doc_meta == Some(meta) {
            false
        } else {
            h.last_doc_meta = Some(meta);
            true
        }
    });
    if should_update {
        browser::sync_document_metadata(title, state.locale, meta.2);
    }
}

/// Initializes a lazy root-relative [`AssetRegistry`] on web (`/` prefix so nested routes like
/// `/d/<date>/<kind>` and `/letters/<week>` resolve cleanly without 404s).
pub fn init_web_assets(state: &mut GoodMorningAppState, waker: rune::Waker) {
    state.assets = Some(AssetRegistry::load(waker, "/"));
}
