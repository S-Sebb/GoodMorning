//! Live Web WASM application host controller (`gm_web::host`).
//!
//! Coordinates `gm_app::GoodMorningAppState` with `gm_core::client::GoodMorningClient<BrowserTransport>`
//! over standard browser `fetch` (`js_sys::futures::spawn_local` + `AppHandle::update_if`, ZERO JSPI):
//! - Executes every `AppCommand`, `BriefingAction`, and `ChatAction` against GoodMorning's Python API,
//! - Synchronizes `history.pushState` and browser Back/Forward (`popstate` via `App::on_url_change`),
//! - Drives the 350ms Location search debounce timer, active job preview polling (`after` cursor),
//!   and active chat turn polling (all paused automatically when `document.hidden`),
//! - Lazily fetches ONLY the active desk secretary APNG variant when displayed and decodes it in
//!   pure Rust (`ImageCache::load_scaled_with_limits`) for Chromium/Firefox/Safari parity,
//! - Manages `sessionStorage` tab workspace state and `beforeunload` unsent-draft protection.

#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gm_app::{ActiveOverlay, AppCommand, GoodMorningAppState};
use gm_briefing::{BriefingAction, BriefingSource};
use gm_chat::state::{desk_variant_from_avatar_id, generate_page_token};
use gm_chat::{ChatAction, ChatTurnStatus};
use gm_core::appearance::{AppRoute, EditionKind};
use gm_core::briefing::{BriefingBlock, BriefingRegenerateRequest, OfflineSnapshotResponse};
use gm_core::chat::{
    ChatMode, ChatSendRequest, ChatSettingClaimRequest, ChatStartRequest, DEFAULT_CHAT_LIMIT,
    FormReplyRequest,
};
use gm_core::client::{ApiError, GoodMorningClient};
use gm_core::secondary::IdeaCloseRequest;
use gm_core::wasm_transport::BrowserTransport;
use gm_ui::assets::{AssetRegistry, DeskVariant};
use js_sys::futures::spawn_local;
use rune::{AppHandle, Tx};

use crate::browser::{self, OfflineFetchResult, TabWorkspaceState};
use crate::routing::{
    ParsedWebLocation, format_web_url, is_allowed_web_auth_route, parse_web_location,
    split_url_path_and_query,
};

const PREVIEW_POLL_MS: i32 = 2000;
const CHAT_POLL_MS: i32 = 1800;

struct WebHost {
    handle: Option<AppHandle<GoodMorningAppState>>,
    csrf: Option<String>,
    workspace_scope: String,
    initial_loc: ParsedWebLocation,
    preserve_ui_rune: bool,
    preserve_cpu: bool,
    visible: bool,
    bootstrap_loaded: bool,
    morning_loaded: bool,
    evening_loaded: bool,
    chats_loaded: bool,
    quick_chat_was_open: bool,
    last_confirm_leave: bool,
    last_pushed_url: String,
    last_title: String,
    location_debounce_armed: bool,
    preview_poll_job: Option<(String, EditionKind, usize)>,
    preview_poll_scheduled: bool,
    chat_poll_id: Option<String>,
    chat_poll_scheduled: bool,
    edition_seq: u64,
    schedule_seq: u64,
    chat_list_seq: u64,
    chat_detail_seq: u64,
    letters_seq: u64,
    about_me_seq: u64,
    activity_seq: u64,
    location_seq: u64,
    offline_cache: HashMap<EditionKind, (Option<String>, OfflineSnapshotResponse)>,
    loaded_apng: HashSet<(DeskVariant, bool)>,
    in_flight_apng: HashSet<(DeskVariant, bool)>,
}

impl Default for WebHost {
    fn default() -> Self {
        Self {
            handle: None,
            csrf: BrowserTransport::read_page_csrf_token(),
            workspace_scope: String::new(),
            initial_loc: ParsedWebLocation::default(),
            preserve_ui_rune: false,
            preserve_cpu: false,
            visible: !browser::is_document_hidden(),
            bootstrap_loaded: false,
            morning_loaded: false,
            evening_loaded: false,
            chats_loaded: false,
            quick_chat_was_open: false,
            last_confirm_leave: false,
            last_pushed_url: String::new(),
            last_title: String::new(),
            location_debounce_armed: false,
            preview_poll_job: None,
            preview_poll_scheduled: false,
            chat_poll_id: None,
            chat_poll_scheduled: false,
            edition_seq: 0,
            schedule_seq: 0,
            chat_list_seq: 0,
            chat_detail_seq: 0,
            letters_seq: 0,
            about_me_seq: 0,
            activity_seq: 0,
            location_seq: 0,
            offline_cache: HashMap::new(),
            loaded_apng: HashSet::new(),
            in_flight_apng: HashSet::new(),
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

/// Initializes thread-local web host state before `App::run()` starts.
pub fn configure_host(handle: AppHandle<GoodMorningAppState>, initial_loc: ParsedWebLocation) {
    with_host(|h| {
        h.handle = Some(handle);
        h.preserve_ui_rune = initial_loc.preserve_ui_rune;
        h.preserve_cpu = initial_loc.preserve_cpu;
        h.initial_loc = initial_loc;
        h.visible = !browser::is_document_hidden();
        h.csrf = BrowserTransport::read_page_csrf_token();
    });
}

/// Called once when Rune's first frame is ready; starts initial `GET /api/ui/bootstrap?page=...`
/// (or direct `/api/offline/<gm|gn>` on offline routes).
pub fn on_app_ready() {
    browser::record_metric_mark("first_frame");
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

/// Called on browser `popstate` / `hashchange` via `App::on_url_change`.
pub fn on_browser_url_change(state: &mut GoodMorningAppState, raw_url: &str, tx: &mut Tx) {
    let (pathname, search) = split_url_path_and_query(raw_url);
    let parsed = parse_web_location(pathname, search);
    with_host(|h| {
        h.last_pushed_url = raw_url.to_string();
        if parsed.preserve_ui_rune {
            h.preserve_ui_rune = true;
        }
        if parsed.preserve_cpu {
            h.preserve_cpu = true;
        }
    });

    state.overlay = ActiveOverlay::None;
    let prev_route = state.route;
    if prev_route != parsed.route {
        state.navigate(parsed.route);
        // Drop the `Navigate` command emitted by `state.navigate` so popstate never calls pushState
        // back onto the history stack, while still running any data fetches it queued!
        let cmds = state.drain_commands();
        for cmd in cmds {
            if !matches!(cmd, AppCommand::Navigate(_)) {
                execute_command(cmd, state, tx);
            }
        }
    }

    match parsed.route {
        AppRoute::Morning => {
            if let Some(date) = parsed.edition_date {
                spawn_fetch_edition(Some(date), EditionKind::Gm, state);
            } else if matches!(state.morning.source, BriefingSource::WaitingRoom { .. }) {
                spawn_fetch_edition(None, EditionKind::Gm, state);
            }
        }
        AppRoute::Evening => {
            if let Some(date) = parsed.edition_date {
                spawn_fetch_edition(Some(date), EditionKind::Gn, state);
            } else if matches!(state.evening.source, BriefingSource::WaitingRoom { .. }) {
                spawn_fetch_edition(None, EditionKind::Gn, state);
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
            if let Some(cid) = parsed.chat_id {
                state.chat.select_chat(&cid);
                spawn_fetch_chat_detail(cid, state.chat.history_limit);
            } else if !with_host(|h| h.chats_loaded) {
                spawn_fetch_chats(None);
            }
        }
        AppRoute::Letters => {
            if let Some(week) = parsed.letter_week {
                state.select_letter_week(week);
            }
        }
        AppRoute::Offline(kind) => spawn_fetch_offline(kind),
        AppRoute::AboutMe | AppRoute::Initialize => {}
    }

    sync_document_title_and_meta(state);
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

    if let Some(reg) = state.assets.as_ref() {
        if !visible || state.prefers_reduced_motion {
            reg.desk_anim.pause();
        } else {
            reg.desk_anim.play();
        }
    }

    if became_visible {
        maybe_schedule_preview_poll();
        maybe_schedule_chat_poll();
    }
}

/// Called synchronously on `pagehide` / app exit via `App::on_quit`.
pub fn on_app_quit(state: &mut GoodMorningAppState, _tx: &mut Tx) {
    flush_workspace_to_session_storage(state);
}

/// Main Rune `AppSpec::poll` hook: drains `GoodMorningAppState` commands, runs location debounce
/// arming, updates `beforeunload` unsent-draft protection, lazily triggers active desk APNG load,
/// and syncs document title/metadata.
pub fn poll_app(state: &mut GoodMorningAppState, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;

    // 1. Live typing inside Location modal arms the real browser 350ms debounce timer.
    if state.overlay == ActiveOverlay::Location {
        if state.location.sync_query_from_edit() {
            changed = true;
        }
        if state.location.pending_debounce_query.is_some() {
            arm_location_debounce_timer();
        }
    }

    // 2. Auto-load chats when Quick Chat drawer opens for the first time.
    let qc_open = state.is_quick_chat_open();
    let opened_qc = with_host(|h| {
        let opened = qc_open && !h.quick_chat_was_open;
        h.quick_chat_was_open = qc_open;
        opened
    });
    if opened_qc && !with_host(|h| h.chats_loaded) {
        spawn_fetch_chats(None);
    }

    // 3. Drain and execute every typed `AppCommand`.
    let commands = state.drain_commands();
    if !commands.is_empty() {
        changed = true;
        for cmd in commands {
            execute_command(cmd, state, tx);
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

    // 6. Lazily load ONLY the active desk secretary APNG when a desk scene is visible.
    maybe_load_active_desk_apng(state);

    // 7. Keep `document.title` and `<html lang data-edition>` synchronized.
    sync_document_title_and_meta(state);

    changed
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

    let handle = current_handle().ok_or_else(|| "App is not ready yet.".to_string())?;
    let origin_chat: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));
    let origin_chat_stage = origin_chat.clone();
    let uid_stage = upload_id.clone();
    let name_stage = filename.clone();
    let mime_stage = mime.clone();
    handle.update_if(move |state, _tx| {
        // If the user dropped/pasted a file while not on Chat and Quick Chat is closed,
        // open Quick Chat automatically so the staged attachment pill is immediately visible!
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
        .upload_blob_same_origin(&upload_id, &filename, blob, &csrf)
        .await
    {
        Ok(resp) => {
            let origin = origin_chat.lock().ok().and_then(|guard| guard.clone());
            let resp_for_ui = resp.clone();
            handle.update_if(move |state, _tx| {
                state
                    .chat
                    .on_upload_completed(origin.as_deref(), &resp_for_ui);
                let img_url = resp_for_ui.image_url();
                if resp_for_ui.is_image()
                    && img_url.starts_with('/')
                    && let Some(reg) = state.assets.as_ref()
                {
                    let img = reg.cache.url(&img_url, 120.0, 2.0);
                    state
                        .chat
                        .register_attachment_thumbnail(&resp_for_ui.id, img);
                }
                true
            });
            serde_json::to_string(&resp).map_err(|e| e.to_string())
        }
        Err(err) => {
            let msg = err.to_string();
            let err_for_ui = msg.clone();
            let uid_fail = upload_id.clone();
            let api_err = err.clone();
            handle.update_if(move |state, _tx| {
                state.apply_api_error(&api_err);
                for att in &mut state.chat.pending_attachments {
                    if att.id == uid_fail {
                        att.state = gm_chat::AttachmentUploadState::Failed(err_for_ui.clone());
                    }
                }
                state.chat.error_banner = Some(err_for_ui);
                true
            });
            Err(msg)
        }
    }
}

/// Applies an external push notification toggle result from JS back into `GoodMorningAppState`.
pub fn apply_external_push_result(enabled: bool, error: Option<String>) {
    let Some(handle) = current_handle() else {
        return;
    };
    handle.update_if(move |state, _tx| {
        if let Some(err) = error {
            state.apply_push_failed(err);
        } else {
            state.apply_push_saved(enabled);
        }
        true
    });
}

// ---------------------------------------------------------------------------
// Command Execution
// ---------------------------------------------------------------------------

fn execute_command(cmd: AppCommand, state: &mut GoodMorningAppState, tx: &mut Tx) {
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
            if route == AppRoute::Chat {
                if !with_host(|h| h.chats_loaded) {
                    spawn_fetch_chats(state.chat.active_chat_id.clone());
                } else if let Some(cid) = state.chat.active_chat_id.clone()
                    && state.chat.detail.as_ref().map(|d| d.chat.as_str()) != Some(cid.as_str())
                {
                    spawn_fetch_chat_detail(cid, state.chat.history_limit);
                }
            }
        }
        AppCommand::StartInitializeChat => {
            push_route_url(tx, AppRoute::Initialize, None, None, None);
            spawn_fetch_chats(None);
        }
        AppCommand::OpenChat { chat_id } => {
            push_route_url(tx, AppRoute::Chat, None, Some(&chat_id), None);
            spawn_fetch_chat_detail(chat_id, state.chat.history_limit);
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
            spawn_fetch_preview(job_id, kind, after.map_or(-1, |n| n as i32));
        }
        AppCommand::FetchOffline(kind) => {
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
            spawn_fetch_activity();
        }
        AppCommand::FetchQueue => {
            spawn_fetch_queue();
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
        AppCommand::MarkReleaseSeen { version } => {
            spawn_mark_release_seen(version);
        }
        AppCommand::OpenExternalUrl(url) => {
            if gm_app::is_safe_external_url(&url) {
                let _ = rune::web::open_url(&url);
            }
        }
        AppCommand::OpenAuthRoute(route) => {
            if is_allowed_web_auth_route(&route) {
                browser::navigate_same_origin_top(&route);
            }
        }
        AppCommand::SignOut => {
            let csrf = with_host(|h| h.csrf.clone());
            spawn_local(async move {
                browser::perform_sign_out(csrf.as_deref()).await;
            });
        }
        AppCommand::TogglePushNotifications(enable) => {
            let public_key = state
                .bootstrap
                .as_ref()
                .and_then(|b| b.gateway.push.public_key.clone());
            let csrf = with_host(|h| h.csrf.clone()).unwrap_or_default();
            spawn_local(async move {
                match browser::toggle_push_notifications(enable, public_key.as_deref(), &csrf).await
                {
                    Ok(actual) => apply_external_push_result(actual, None),
                    Err(err) => apply_external_push_result(!enable, Some(err)),
                }
            });
        }
        AppCommand::Briefing(action) => execute_briefing_action(action, state),
        AppCommand::Chat(action) => execute_chat_action(action, state, tx),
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
            spawn_recover_job(job_id, kind);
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
            spawn_reply_job_form(job_id, request_id, answers, kind, true);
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
            spawn_reply_job_form(job_id, request_id, answers, kind, false);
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
            spawn_reply_job_permission(job_id, request_id, decision, kind);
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
        BriefingAction::ScrollToSection(_) => {}
    }
}

fn execute_chat_action(action: ChatAction, state: &mut GoodMorningAppState, tx: &mut Tx) {
    match action {
        ChatAction::SelectChat(chat_id) => {
            if state.route == AppRoute::Chat {
                push_route_url(tx, AppRoute::Chat, None, Some(&chat_id), None);
            }
            spawn_fetch_chat_detail(chat_id, state.chat.history_limit);
        }
        ChatAction::StartNewChat => {
            if state.route == AppRoute::Chat {
                push_route_url(tx, AppRoute::Chat, None, None, None);
            }
            with_host(|h| h.chat_poll_id = None);
        }
        ChatAction::LoadOlderMessages { chat_id, limit } => {
            spawn_fetch_chat_detail(chat_id, limit);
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
            spawn_send_chat_message(chat_id, turn_id, mode, text, attachment_ids, page_token);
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
    let client = build_client();
    spawn_local(async move {
        match client.bootstrap(page.as_deref()).await {
            Ok(resp) => {
                let csrf = (!resp.csrf.trim().is_empty()).then(|| resp.csrf.clone());
                let scope = resp.workspace_scope.clone();
                with_host(|h| {
                    if let Some(token) = csrf {
                        h.csrf = Some(token);
                    }
                    h.workspace_scope = scope.clone();
                    h.bootstrap_loaded = true;
                });
                let saved_ws = browser::load_workspace_state(&scope);
                let initial_loc = with_host(|h| h.initial_loc.clone());

                handle.update_if(move |state, tx| {
                    state.apply_bootstrap(resp);
                    if let Some(ws) = saved_ws {
                        if state.chat.composer.text.is_empty() && !ws.composer_draft.is_empty() {
                            state.chat.composer = rune::TextEdit::new(ws.composer_draft);
                        }
                        if state.chat.active_chat_id.is_none() && initial_loc.chat_id.is_none() {
                            state.chat.active_chat_id = ws.active_chat_id;
                        }
                    }

                    if load_active_route {
                        load_route_data_after_bootstrap(state, &initial_loc);
                    }
                    // Also check background activity badge once without polling when idle.
                    spawn_fetch_activity();
                    browser::record_metric_mark("bootstrap_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
                    true
                });
            }
        }
    });
}

fn load_route_data_after_bootstrap(
    state: &mut GoodMorningAppState,
    initial_loc: &ParsedWebLocation,
) {
    match state.route {
        AppRoute::Morning => {
            spawn_fetch_edition(initial_loc.edition_date.clone(), EditionKind::Gm, state);
        }
        AppRoute::Evening => {
            spawn_fetch_edition(initial_loc.edition_date.clone(), EditionKind::Gn, state);
        }
        AppRoute::Offline(kind) => spawn_fetch_offline(kind),
        AppRoute::Schedule => {
            let mode = initial_loc
                .schedule_mode
                .unwrap_or_else(|| state.schedule.requested_mode());
            let offset = initial_loc.schedule_offset.unwrap_or(0);
            state.schedule.mode = mode;
            spawn_fetch_schedule(mode, offset, state);
        }
        AppRoute::Chat => {
            let target_chat = initial_loc
                .chat_id
                .clone()
                .or_else(|| state.chat.active_chat_id.clone());
            spawn_fetch_chats(target_chat);
        }
        AppRoute::Letters => {
            spawn_fetch_letters(initial_loc.letter_week.clone());
        }
        AppRoute::AboutMe => {
            spawn_fetch_about_me();
        }
        AppRoute::Initialize => {
            maybe_load_active_desk_apng(state);
        }
    }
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
    let seq = with_host(|h| {
        h.edition_seq = h.edition_seq.wrapping_add(1);
        h.edition_seq
    });
    let client = build_client();
    spawn_local(async move {
        match client.edition(&resolved_date, kind).await {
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
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.edition_seq != seq) {
                        return false;
                    }
                    state.apply_edition(resp);
                    with_host(|h| match kind {
                        EditionKind::Gm => h.morning_loaded = true,
                        EditionKind::Gn => h.evening_loaded = true,
                    });
                    sync_briefing_media(state, kind);
                    if let Some(job_id) = active_job_id {
                        with_host(|h| h.preview_poll_job = Some((job_id.clone(), kind, 0)));
                        spawn_fetch_preview(job_id, kind, -1);
                    } else {
                        with_host(|h| {
                            if h.preview_poll_job
                                .as_ref()
                                .is_some_and(|(_, k, _)| *k == kind)
                            {
                                h.preview_poll_job = None;
                            }
                        });
                    }
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.edition_seq != seq) {
                        return false;
                    }
                    state.apply_api_error(&err);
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

fn spawn_fetch_preview(job_id: String, kind: EditionKind, after: i32) {
    let Some(handle) = current_handle() else {
        return;
    };
    let client = build_client();
    spawn_local(async move {
        let preview_res = client.preview(&job_id, after).await;
        let status_res = client.job_status(&job_id).await;
        handle.update_if(move |state, _tx| {
            let mut still_active = false;
            let mut finished_ready = false;
            let mut next_after = after.max(0) as usize;

            if let Ok(mut preview) = preview_res {
                if let Ok(job) = status_res {
                    preview.job = job;
                }
                next_after = preview.resolved;
                let st = preview.job.state.as_str();
                still_active = matches!(st, "starting" | "running" | "preflight" | "waiting");
                finished_ready = st == "ready" || st == "complete";
                state.apply_preview(preview);
                sync_briefing_media(state, kind);
            } else if let Ok(job) = status_res {
                let st = job.state.as_str();
                still_active = matches!(st, "starting" | "running" | "preflight" | "waiting");
                finished_ready = st == "ready" || st == "complete";
                let date = job.date.clone().unwrap_or_default();
                let target = match kind {
                    EditionKind::Gm => &mut state.morning,
                    EditionKind::Gn => &mut state.evening,
                };
                target.set_source(BriefingSource::WaitingRoom {
                    kind,
                    date,
                    job: Some(Box::new(job)),
                    queued_position: None,
                    queued_depth: None,
                    can_generate: false,
                });
            } else if let Err(err) = preview_res {
                state.apply_api_error(&err);
            }

            if finished_ready {
                with_host(|h| h.preview_poll_job = None);
                browser::notify_service_worker_refresh_offline();
                spawn_fetch_edition(None, kind, state);
            } else if still_active {
                with_host(|h| h.preview_poll_job = Some((job_id, kind, next_after)));
                maybe_schedule_preview_poll();
            } else {
                with_host(|h| h.preview_poll_job = None);
            }
            true
        });
    });
}

fn maybe_schedule_preview_poll() {
    let should_schedule = with_host(|h| {
        if !h.visible || h.preview_poll_scheduled || h.preview_poll_job.is_none() {
            return false;
        }
        h.preview_poll_scheduled = true;
        true
    });
    if !should_schedule {
        return;
    }
    browser::set_timeout(PREVIEW_POLL_MS, || {
        let next = with_host(|h| {
            h.preview_poll_scheduled = false;
            if !h.visible {
                return None;
            }
            h.preview_poll_job.clone()
        });
        if let Some((job_id, kind, after)) = next {
            spawn_fetch_preview(job_id, kind, after as i32);
        }
    });
}

fn spawn_generate_briefing(date: String, kind: EditionKind) {
    let Some(handle) = current_handle() else {
        return;
    };
    let client = build_client();
    spawn_local(async move {
        match client.generate_briefing(&date, kind).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if let Some(job_id) = resp.job {
                        with_host(|h| h.preview_poll_job = Some((job_id.clone(), kind, 0)));
                        spawn_fetch_preview(job_id, kind, -1);
                    } else if resp.queued {
                        let target = match kind {
                            EditionKind::Gm => &mut state.morning,
                            EditionKind::Gn => &mut state.evening,
                        };
                        target.set_source(BriefingSource::WaitingRoom {
                            kind,
                            date,
                            job: None,
                            queued_position: resp.position,
                            queued_depth: resp.depth,
                            can_generate: false,
                        });
                    } else {
                        spawn_fetch_edition(Some(date), kind, state);
                    }
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
    let kind = req.kind;
    let client = build_client();
    spawn_local(async move {
        match client.regenerate_briefing(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if let Some(job_id) = resp.job {
                        with_host(|h| h.preview_poll_job = Some((job_id.clone(), kind, 0)));
                        spawn_fetch_preview(job_id, kind, -1);
                    } else {
                        spawn_fetch_edition(Some(req.date), kind, state);
                    }
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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

fn spawn_recover_job(job_id: String, kind: EditionKind) {
    let Some(handle) = current_handle() else {
        return;
    };
    let client = build_client();
    let req_id = generate_page_token();
    spawn_local(async move {
        match client.recover_job(&job_id, &req_id).await {
            Ok(_) => {
                with_host(|h| h.preview_poll_job = Some((job_id.clone(), kind, 0)));
                spawn_fetch_preview(job_id, kind, -1);
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
    is_checkin: bool,
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let client = build_client();
    let req = FormReplyRequest {
        answer: answers,
        page: None,
    };
    spawn_local(async move {
        match client.reply_job_form(&job_id, &request_id, &req).await {
            Ok(_) => {
                handle.update_if(move |state, _tx| {
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    if is_checkin {
                        target.on_checkin_succeeded();
                    } else {
                        target.on_job_form_succeeded(&request_id);
                    }
                    true
                });
                spawn_fetch_preview(job_id, kind, -1);
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    if is_checkin {
                        target.on_checkin_failed(err.to_string());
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
) {
    let Some(handle) = current_handle() else {
        return;
    };
    let client = build_client();
    spawn_local(async move {
        match client
            .reply_job_permission(&job_id, &request_id, decision)
            .await
        {
            Ok(_) => {
                handle.update_if(move |state, _tx| {
                    let target = match kind {
                        EditionKind::Gm => &mut state.morning,
                        EditionKind::Gn => &mut state.evening,
                    };
                    target.on_permission_succeeded(&request_id);
                    true
                });
                spawn_fetch_preview(job_id, kind, -1);
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
                    state.apply_api_error(&err);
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
    let cached_etag = with_host(|h| {
        h.offline_cache
            .get(&kind)
            .and_then(|(etag, _)| etag.clone())
    });
    spawn_local(async move {
        match browser::fetch_offline_with_etag(kind, cached_etag.as_deref()).await {
            Ok(OfflineFetchResult::NotModified) => {
                if let Some(snapshot) =
                    with_host(|h| h.offline_cache.get(&kind).map(|(_, snap)| snap.clone()))
                {
                    handle.update_if(move |state, tx| {
                        state.apply_offline(snapshot);
                        tx.instant();
                        true
                    });
                }
            }
            Ok(OfflineFetchResult::Fresh { etag, snapshot }) => {
                with_host(|h| {
                    h.offline_cache.insert(kind, (etag, snapshot.clone()));
                });
                handle.update_if(move |state, tx| {
                    state.apply_offline(snapshot);
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
    let seq = with_host(|h| {
        h.schedule_seq = h.schedule_seq.wrapping_add(1);
        h.schedule_seq
    });
    let client = build_client();
    spawn_local(async move {
        let res = match mode {
            gm_core::schedule::ScheduleMode::Week => client.schedule_week(offset).await,
            gm_core::schedule::ScheduleMode::Day => client.schedule_day(offset).await,
        };
        handle.update_if(move |state, tx| {
            if with_host(|h| h.schedule_seq != seq) {
                return false;
            }
            match res {
                Ok(resp) => {
                    state.apply_schedule(resp);
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                }
                Err(err) => {
                    state.apply_api_error(&err);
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
    let client = build_client();
    spawn_local(async move {
        match client.tick_schedule(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    state.schedule.apply_tick_confirmed_for_key(&req.key, &resp);
                    true
                });
            }
            Err(ApiError::Conflict { .. }) => {
                handle.update_if(move |state, _tx| {
                    state
                        .schedule
                        .apply_tick_conflict_for_key(&req.key, &req.date, &req.id);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
                    state
                        .schedule
                        .apply_tick_failed(&req.date, &req.id, Some(err.to_string()));
                    true
                });
            }
        }
    });
}

fn spawn_fetch_chats(preferred_chat_id: Option<String>) {
    let Some(handle) = current_handle() else {
        return;
    };
    let seq = with_host(|h| {
        h.chat_list_seq = h.chat_list_seq.wrapping_add(1);
        h.chat_list_seq
    });
    let client = build_client();
    spawn_local(async move {
        match client.list_chats().await {
            Ok(list) => {
                with_host(|h| h.chats_loaded = true);
                let first_id = list.chats.first().map(|c| c.id.clone());
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.chat_list_seq != seq) {
                        return false;
                    }
                    state.apply_chat_list(list);
                    let target = preferred_chat_id
                        .or_else(|| state.chat.active_chat_id.clone())
                        .or(first_id);
                    if let Some(cid) = target {
                        if state.chat.active_chat_id.as_deref() != Some(cid.as_str()) {
                            state.chat.select_chat(&cid);
                        }
                        let limit = state.chat.history_limit;
                        spawn_fetch_chat_detail(cid, limit);
                    } else {
                        browser::record_metric_mark("route_data_ready");
                    }
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
                    state.chat.error_banner = Some(err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_fetch_chat_detail(chat_id: String, limit: u32) {
    let Some(handle) = current_handle() else {
        return;
    };
    let seq = with_host(|h| {
        h.chat_detail_seq = h.chat_detail_seq.wrapping_add(1);
        h.chat_detail_seq
    });
    let client = build_client();
    spawn_local(async move {
        match client.get_chat(&chat_id, Some(limit)).await {
            Ok(detail) => {
                let unread = detail.unread;
                let detail_id = detail.chat.clone();
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.chat_detail_seq != seq) {
                        return false;
                    }
                    let applied = state.chat.apply_detail(detail);
                    if applied {
                        sync_chat_thumbnails(state);
                        if unread {
                            spawn_mark_chat_seen(detail_id.clone());
                        }
                        if state.chat.turn_status.is_busy()
                            || matches!(state.chat.turn_status, ChatTurnStatus::Waiting { .. })
                        {
                            with_host(|h| h.chat_poll_id = Some(detail_id));
                            maybe_schedule_chat_poll();
                        } else {
                            with_host(|h| h.chat_poll_id = None);
                        }
                    }
                    browser::record_metric_mark("route_data_ready");
                    tx.instant();
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.chat_detail_seq != seq) {
                        return false;
                    }
                    state.apply_api_error(&err);
                    state.chat.on_load_older_failed(err.to_string());
                    true
                });
            }
        }
    });
}

fn maybe_schedule_chat_poll() {
    let should_schedule = with_host(|h| {
        if !h.visible || h.chat_poll_scheduled || h.chat_poll_id.is_none() {
            return false;
        }
        h.chat_poll_scheduled = true;
        true
    });
    if !should_schedule {
        return;
    }
    browser::set_timeout(CHAT_POLL_MS, || {
        let next = with_host(|h| {
            h.chat_poll_scheduled = false;
            if !h.visible {
                return None;
            }
            h.chat_poll_id.clone()
        });
        if let Some(cid) = next {
            spawn_fetch_chat_detail(cid, DEFAULT_CHAT_LIMIT);
        }
    });
}

fn spawn_mark_chat_seen(chat_id: String) {
    let client = build_client();
    spawn_local(async move {
        let _ = client.mark_chat_seen(&chat_id).await;
    });
}

fn spawn_send_chat_message(
    chat_id: Option<String>,
    turn_id: String,
    mode: ChatMode,
    text: String,
    attachment_ids: Vec<String>,
    page_token: String,
) {
    let Some(handle) = current_handle() else {
        return;
    };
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
        handle.update_if(move |state, _tx| {
            match res {
                Ok(receipt) => {
                    let target_chat = if !receipt.chat.is_empty() {
                        Some(receipt.chat.clone())
                    } else {
                        chat_id
                    };
                    state.chat.on_send_succeeded(&receipt);
                    if let Some(cid) = target_chat {
                        with_host(|h| h.chat_poll_id = Some(cid.clone()));
                        spawn_fetch_chats(Some(cid));
                        maybe_schedule_chat_poll();
                    }
                }
                Err(err) => {
                    state.apply_api_error(&err);
                    state.chat.on_send_failed(err.to_string());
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
    let client = build_client();
    let req = FormReplyRequest {
        answer: answers,
        page: Some(page_token),
    };
    spawn_local(async move {
        match client.reply_chat_form(&chat_id, &request_id, &req).await {
            Ok(_) => {
                handle.update_if(move |state, _tx| {
                    state.chat.on_form_reply_succeeded(&request_id);
                    let limit = state.chat.history_limit;
                    spawn_fetch_chat_detail(chat_id, limit);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
    let client = build_client();
    spawn_local(async move {
        match client
            .reply_chat_permission(&chat_id, &request_id, decision)
            .await
        {
            Ok(_) => {
                handle.update_if(move |state, _tx| {
                    state.chat.on_permission_reply_succeeded(&request_id);
                    let limit = state.chat.history_limit;
                    spawn_fetch_chat_detail(chat_id, limit);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
                    if resp.claimed {
                        state
                            .chat
                            .on_setting_claim_succeeded(&chat_id, seq, "Done.");
                        // Re-sync bootstrap so any changed language/theme/location applies live.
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
                    state.apply_api_error(&err);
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
    let seq = with_host(|h| {
        h.letters_seq = h.letters_seq.wrapping_add(1);
        h.letters_seq
    });
    let client = build_client();
    spawn_local(async move {
        match client.letters(week.as_deref()).await {
            Ok(resp) => {
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.letters_seq != seq) {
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
                    if with_host(|h| h.letters_seq != seq) {
                        return false;
                    }
                    state.apply_api_error(&err);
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
    let seq = with_host(|h| {
        h.about_me_seq = h.about_me_seq.wrapping_add(1);
        h.about_me_seq
    });
    let client = build_client();
    spawn_local(async move {
        match client.about_me().await {
            Ok(resp) => {
                handle.update_if(move |state, tx| {
                    if with_host(|h| h.about_me_seq != seq) {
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
                    if with_host(|h| h.about_me_seq != seq) {
                        return false;
                    }
                    state.apply_api_error(&err);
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
    let client = build_client();
    let field = req.field.clone();
    spawn_local(async move {
        match client.patch_about_me(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    state.apply_about_me_saved(resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
                    state.apply_about_me_failed(&field, err.to_string());
                    true
                });
            }
        }
    });
}

fn spawn_fetch_activity() {
    let Some(handle) = current_handle() else {
        return;
    };
    let seq = with_host(|h| {
        h.activity_seq = h.activity_seq.wrapping_add(1);
        h.activity_seq
    });
    let client = build_client();
    spawn_local(async move {
        if let Ok(resp) = client.activity().await {
            handle.update_if(move |state, _tx| {
                if with_host(|h| h.activity_seq != seq) {
                    return false;
                }
                state.apply_activity(resp);
                true
            });
        }
    });
}

fn spawn_fetch_queue() {
    let Some(handle) = current_handle() else {
        return;
    };
    let client = build_client();
    spawn_local(async move {
        if let Ok(resp) = client.get_queue().await {
            handle.update_if(move |state, _tx| {
                state.apply_queue(resp);
                true
            });
        }
    });
}

fn arm_location_debounce_timer() {
    let should_arm = with_host(|h| {
        if h.location_debounce_armed {
            return false;
        }
        h.location_debounce_armed = true;
        true
    });
    if !should_arm {
        return;
    }
    const STEP_MS: u32 = 100;
    browser::set_timeout(STEP_MS as i32, || {
        with_host(|h| h.location_debounce_armed = false);
        let Some(handle) = current_handle() else {
            return;
        };
        handle.update_if(|state, _tx| {
            if state.overlay != ActiveOverlay::Location {
                return false;
            }
            state.tick_location_debounce(STEP_MS);
            if state.location.pending_debounce_query.is_some() {
                arm_location_debounce_timer();
            }
            true
        });
    });
}

fn spawn_search_location(query: String) {
    let Some(handle) = current_handle() else {
        return;
    };
    let seq = with_host(|h| {
        h.location_seq = h.location_seq.wrapping_add(1);
        h.location_seq
    });
    let client = build_client();
    spawn_local(async move {
        match client.search_locations(&query).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.location_seq != seq) {
                        return false;
                    }
                    state.apply_location_search_for(&query, resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    if with_host(|h| h.location_seq != seq) {
                        return false;
                    }
                    state.apply_api_error(&err);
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
    let client = build_client();
    spawn_local(async move {
        match client.set_location(&req).await {
            Ok(resp) => {
                handle.update_if(move |state, _tx| {
                    state.apply_location_saved(resp);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
    let client = build_client();
    spawn_local(async move {
        match client.set_color_schemes(&appearance).await {
            Ok(saved) => {
                handle.update_if(move |state, _tx| {
                    state.apply_appearance_saved(saved);
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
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
    let client = build_client();
    spawn_local(async move {
        match client.set_language(locale).await {
            Ok(saved) => {
                handle.update_if(move |state, _tx| {
                    state.apply_language_saved(saved.language);
                    // Refresh current route content in the newly selected language so
                    // server-localized headings/dates/weather strings match immediately.
                    match state.route {
                        AppRoute::Morning => spawn_fetch_edition(None, EditionKind::Gm, state),
                        AppRoute::Evening => spawn_fetch_edition(None, EditionKind::Gn, state),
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
                    true
                });
            }
            Err(err) => {
                handle.update_if(move |state, _tx| {
                    state.apply_api_error(&err);
                    state.apply_language_failed(err.to_string());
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
    let client = build_client();
    spawn_local(async move {
        if let Ok(resp) = client.acknowledge_release(&version).await {
            handle.update_if(move |state, _tx| {
                state.apply_release_seen(resp);
                true
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Lazy Active Desk APNG & Media Loading
// ---------------------------------------------------------------------------

fn route_needs_desk_apng(state: &GoodMorningAppState) -> bool {
    let (bootstrap_loaded, chats_loaded) = with_host(|h| (h.bootstrap_loaded, h.chats_loaded));
    if !bootstrap_loaded {
        return false;
    }
    match state.route {
        // Morning & Evening briefings display the active desk secretary right in the hero
        // (and waiting room / live preview); Initialize shows it in the welcome card; Chat
        // shows it when the desk/empty view is open. Only the active `(variant, is_night)`
        // APNG is fetched — never inactive avatars or the opposite day/night variant.
        AppRoute::Initialize | AppRoute::Morning | AppRoute::Evening => true,
        AppRoute::Chat => {
            chats_loaded
                && state
                    .chat
                    .detail
                    .as_ref()
                    .is_none_or(|d| d.messages.is_empty())
        }
        _ => false,
    }
}

/// Fetches ONLY the active `(DeskVariant, is_night)` 54-frame APNG when a desk scene is visible
/// and decodes it in pure Rust via `AssetRegistry::install_apng_bytes_scaled`.
fn maybe_load_active_desk_apng(state: &GoodMorningAppState) {
    if !route_needs_desk_apng(state) {
        return;
    }
    let avatar_id = state
        .bootstrap
        .as_ref()
        .map(|b| b.secretary.avatar.as_str())
        .unwrap_or(&state.chat.list.avatar);
    let variant = desk_variant_from_avatar_id(avatar_id);
    let is_night = state.effective_is_night();
    let key = (variant, is_night);

    let should_fetch = with_host(|h| {
        if h.loaded_apng.contains(&key) || h.in_flight_apng.contains(&key) {
            return false;
        }
        h.in_flight_apng.insert(key);
        true
    });
    if !should_fetch {
        return;
    }

    let Some(handle) = current_handle() else {
        return;
    };
    let avatar_id_owned = avatar_id.to_string();
    let asset_path = format!("/{}", variant.animated_apng_path(is_night));
    spawn_local(async move {
        let fetched = browser::fetch_bytes_same_origin(&asset_path).await;
        with_host(|h| {
            h.in_flight_apng.remove(&key);
            if fetched.is_ok() {
                h.loaded_apng.insert(key);
            }
        });
        if let Ok(bytes) = fetched {
            let shared: Arc<[u8]> = bytes.into();
            handle.update_if(move |state, _tx| {
                let Some(reg) = state.assets.as_mut() else {
                    return false;
                };
                reg.install_apng_bytes_scaled(is_night, shared, 168.0, 2.0);
                if let Some(img) = reg.desk_apng(is_night).cloned() {
                    state
                        .chat
                        .register_avatar_variant_image(&avatar_id_owned, is_night, img);
                }
                true
            });
        }
    });
}

fn sync_briefing_media(state: &mut GoodMorningAppState, kind: EditionKind) {
    let Some(reg) = state.assets.as_ref() else {
        return;
    };
    let target = match kind {
        EditionKind::Gm => &mut state.morning,
        EditionKind::Gn => &mut state.evening,
    };
    let mut urls: Vec<String> = Vec::new();
    for section in target.sections() {
        for block in &section.blocks {
            match block {
                BriefingBlock::News(news) => {
                    for item in &news.stories {
                        if let Some(img) = item.image.as_ref() {
                            if let Some(small) = img.small_src.as_deref() {
                                urls.push(small.to_string());
                            }
                            urls.push(img.src.clone());
                        }
                    }
                }
                BriefingBlock::Episodes(episodes) => {
                    for item in &episodes.items {
                        if let Some(img) = item.image.as_ref() {
                            if let Some(small) = img.small_src.as_deref() {
                                urls.push(small.to_string());
                            }
                            urls.push(img.src.clone());
                        }
                    }
                }
                BriefingBlock::Deals(deals) => {
                    for item in &deals.items {
                        if let Some(img) = item.image.as_ref() {
                            if let Some(small) = img.small_src.as_deref() {
                                urls.push(small.to_string());
                            }
                            urls.push(img.src.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    for url in urls {
        if url.starts_with('/') && !url.starts_with("//") && !target.loaded_media.contains_key(&url)
        {
            let img = reg.cache.url(&url, 180.0, 2.0);
            target.loaded_media.insert(url, img);
        }
    }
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
    let (preserve_ui, preserve_cpu) = with_host(|h| (h.preserve_ui_rune, h.preserve_cpu));
    let url = format_web_url(
        route,
        edition_date,
        chat_id,
        letter_week,
        preserve_ui,
        preserve_cpu,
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

fn flush_workspace_to_session_storage(state: &GoodMorningAppState) {
    let scope = with_host(|h| h.workspace_scope.clone());
    let ws = TabWorkspaceState {
        active_chat_id: state.chat.active_chat_id.clone(),
        composer_draft: state.chat.composer.text.clone(),
        schedule_mode: Some(state.schedule.requested_mode()),
        schedule_offset: state.schedule.schedule.as_ref().map_or(0, |s| s.offset),
    };
    browser::save_workspace_state(&scope, &ws);
}

fn sync_document_title_and_meta(state: &GoodMorningAppState) {
    let title = match (state.route, state.locale) {
        (
            AppRoute::Morning | AppRoute::Offline(EditionKind::Gm),
            gm_core::appearance::Locale::En,
        ) => "Morning briefing — GoodMorning",
        (
            AppRoute::Morning | AppRoute::Offline(EditionKind::Gm),
            gm_core::appearance::Locale::ZhCn,
        ) => "早间简报 — GoodMorning",
        (
            AppRoute::Evening | AppRoute::Offline(EditionKind::Gn),
            gm_core::appearance::Locale::En,
        ) => "Evening briefing — GoodMorning",
        (
            AppRoute::Evening | AppRoute::Offline(EditionKind::Gn),
            gm_core::appearance::Locale::ZhCn,
        ) => "晚间简报 — GoodMorning",
        (AppRoute::Schedule, gm_core::appearance::Locale::En) => "Schedule — GoodMorning",
        (AppRoute::Schedule, gm_core::appearance::Locale::ZhCn) => "日程 — GoodMorning",
        (AppRoute::Chat, gm_core::appearance::Locale::En) => "Secretary — GoodMorning",
        (AppRoute::Chat, gm_core::appearance::Locale::ZhCn) => "秘书 — GoodMorning",
        (AppRoute::Letters, gm_core::appearance::Locale::En) => "Letters — GoodMorning",
        (AppRoute::Letters, gm_core::appearance::Locale::ZhCn) => "每周来信 — GoodMorning",
        (AppRoute::AboutMe, gm_core::appearance::Locale::En) => "About me — GoodMorning",
        (AppRoute::AboutMe, gm_core::appearance::Locale::ZhCn) => "关于我 — GoodMorning",
        (AppRoute::Initialize, gm_core::appearance::Locale::En) => "Initialize — GoodMorning",
        (AppRoute::Initialize, gm_core::appearance::Locale::ZhCn) => "初始化秘书 — GoodMorning",
    };
    let should_update = with_host(|h| {
        if h.last_title == title {
            false
        } else {
            h.last_title = title.to_string();
            true
        }
    });
    if should_update {
        browser::sync_document_metadata(title, state.locale, state.effective_is_night());
    }
}

/// Initializes a lazy root-relative [`AssetRegistry`] on web (`/` prefix so nested routes like
/// `/d/<date>/<kind>` and `/letters/<week>` resolve cleanly without 404s).
pub fn init_web_assets(state: &mut GoodMorningAppState, waker: rune::Waker) {
    state.assets = Some(AssetRegistry::load(waker, "/"));
}
