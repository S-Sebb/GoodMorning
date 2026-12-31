//! Dedicated blocking HTTP worker thread driving [`GoodMorningClient`] and updating
//! [`GoodMorningAppState`] on Rune's UI thread via [`rune::AppHandle::update_if`].
//!
//! Key guarantees:
//! - At most ONE chat poll and ONE briefing preview/queue poll in flight at a time,
//! - Incremental `/api/jobs/<id>/preview` polling merged via `PreviewResponse::apply_preview_update`
//!   with stale `(job_id, kind, date)` guards until terminal state, followed by final edition fetch,
//! - HTTP 202 queued run polling via `/api/queue` + `/api/edition/...`,
//! - Visible offline startup error + exponential backoff auto-retry (and immediate retry on resume),
//! - Real `POST /api/auth/logout` with `Origin` + `X-Briefing-CSRF` (surfacing errors on failure
//!   instead of faking sign-out),
//! - Full success callbacks (`on_checkin_succeeded`, `on_job_form_succeeded`,
//!   `on_permission_succeeded`, `on_close_idea_succeeded`),
//! - Raw binary chat attachment upload (`POST /api/chat-uploads/<32-hex>?name=...`),
//! - Deep-link routing that preserves unrelated queued commands (including `StartInitializeChat`),
//! - Java `Sync` widget refresh + `Sync.departed(chatId)` notifications over JNI.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gm_app::{AppCommand, GoodMorningAppState, MaintenanceOverlay};
use gm_briefing::{BriefingAction, BriefingSource};
use gm_chat::{ChatAction, should_auto_resume_chat};
use gm_core::appearance::{AppRoute, EditionKind};
use gm_core::briefing::{
    BriefingBlock, BriefingRegenerateRequest, BriefingSection, PreviewResponse,
};
use gm_core::chat::{
    ChatMode, ChatSendRequest, ChatSettingClaimRequest, ChatStartRequest, FormReplyRequest,
};
use gm_core::client::{ApiError, GoodMorningClient};
use gm_core::schedule::ScheduleMode;
use gm_core::secondary::{
    AvatarUploadVariant, IdeaCloseRequest, PushNotificationSettings, PushTarget,
};
use rune::AppHandle;

use crate::config::{
    AuthConfig, DeepLinkTarget, LaunchConfig, app_files_dir, save_temperature_unit,
};
use crate::jni_bridge;
use crate::transport::{AndroidHttpTransport, block_on_immediate};
use crate::widgets::{notify_chat_departed, refresh_widgets_via_sync};

const OFFLINE_BACKOFF_SECS: &[u64] = &[3, 6, 12, 30];
const BRIEFING_POLL_BACKOFF_SECS: &[u64] = &[3, 6, 12, 30];
const ACTIVITY_POLL_BACKOFF_SECS: &[u64] = &[3, 6, 12, 30];
const CHAT_POLL_BASE_MS: u64 = 2500;
const CHAT_POLL_MAX_SECS: u64 = 30;
const MAX_CACHED_MEDIA_ENTRIES: usize = 64;
const MAX_BRIEFING_MEDIA_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveChatPoll {
    chat_id: String,
    queued: bool,
    dispatch_404_grace: u8,
    idle_recheck_grace: u8,
    consecutive_errors: u8,
    next_poll_at: Option<Instant>,
}

fn chat_poll_backoff_duration(consecutive_errors: u8) -> Duration {
    let shift = consecutive_errors.saturating_sub(1).min(4) as u32;
    let ms = CHAT_POLL_BASE_MS.saturating_mul(1u64 << shift);
    Duration::from_millis(ms).min(Duration::from_secs(CHAT_POLL_MAX_SECS))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BriefingMediaTarget {
    primary: String,
    fallback: Option<String>,
}

#[derive(Debug)]
enum MediaTask {
    Fetch {
        session_gen: u64,
        kind: EditionKind,
        offline: bool,
        url: String,
        fallback_url: Option<String>,
    },
    Shutdown,
}

fn now_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn is_local_media_path(raw: &str) -> bool {
    raw.starts_with('/') && !raw.starts_with("//")
}

fn is_valid_image_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_BRIEFING_MEDIA_BYTES {
        return false;
    }
    let is_webp = bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    let is_png = bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let is_jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    let is_gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let is_bmp = bytes.starts_with(b"BM");
    let is_isobmff = bytes.len() >= 12 && &bytes[4..8] == b"ftyp";
    is_webp || is_png || is_jpeg || is_gif || is_bmp || is_isobmff
}

fn collect_briefing_media_targets(sections: &[BriefingSection]) -> Vec<BriefingMediaTarget> {
    let mut targets: Vec<BriefingMediaTarget> = Vec::new();
    let mut index_by_primary: HashMap<String, usize> = HashMap::new();
    let mut push_image = |small_src: Option<&str>, src: &str| {
        let valid_small = small_src.filter(|s| is_local_media_path(s));
        let valid_src = is_local_media_path(src).then_some(src);
        let (primary, fallback) = match valid_small {
            Some(small) => (
                small.to_string(),
                valid_src.filter(|s| *s != small).map(str::to_string),
            ),
            None => match valid_src {
                Some(full) => (full.to_string(), None),
                None => return,
            },
        };
        if let Some(&idx) = index_by_primary.get(&primary) {
            if targets[idx].fallback.is_none() && fallback.is_some() {
                targets[idx].fallback = fallback;
            }
        } else {
            index_by_primary.insert(primary.clone(), targets.len());
            targets.push(BriefingMediaTarget { primary, fallback });
        }
    };
    for section in sections {
        for block in &section.blocks {
            match block {
                BriefingBlock::News(news) => {
                    for item in &news.stories {
                        if let Some(img) = item.image.as_ref() {
                            push_image(img.small_src.as_deref(), &img.src);
                        }
                    }
                }
                BriefingBlock::Episodes(episodes) => {
                    for item in &episodes.items {
                        if let Some(img) = item.image.as_ref() {
                            push_image(img.small_src.as_deref(), &img.src);
                        }
                    }
                }
                BriefingBlock::Deals(deals) => {
                    for item in &deals.items {
                        if let Some(img) = item.image.as_ref() {
                            push_image(img.small_src.as_deref(), &img.src);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    targets
}

#[cfg(test)]
fn collect_briefing_media_urls(sections: &[BriefingSection]) -> Vec<String> {
    collect_briefing_media_targets(sections)
        .into_iter()
        .map(|t| t.primary)
        .collect()
}

fn decodes_as_valid_image(cache: &rune::ImageCache, bytes: Arc<[u8]>) -> bool {
    if !is_valid_image_bytes(&bytes) {
        return false;
    }
    let probe = cache.load_scaled(bytes, 180.0, 2.0);
    let _ = probe.wait();
    probe.error().is_none() && probe.is_ready()
}

fn evict_errored_briefing_media(
    state: &mut GoodMorningAppState,
    shared: &Arc<Mutex<WorkerShared>>,
    kind: EditionKind,
    offline: bool,
    record_failed: bool,
) {
    let errored: Vec<(String, rune::ImageId)> = briefing_view_ref(state, kind, offline)
        .loaded_media
        .iter()
        .filter(|(_, img)| img.error().is_some())
        .map(|(url, img)| (url.clone(), img.id()))
        .collect();
    if errored.is_empty() {
        return;
    }
    let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
    let session_gen = sh.session_gen;
    for (url, id) in errored {
        briefing_view_mut(state, kind, offline)
            .loaded_media
            .remove(&url);
        sh.media_bytes.remove(&url);
        if record_failed {
            sh.media_failed.insert((session_gen, kind, offline, url));
        }
        if let Some(reg) = state.assets.as_ref() {
            reg.cache.evict(id);
        }
    }
}

fn clear_briefing_media_failures(
    shared: &Arc<Mutex<WorkerShared>>,
    kind: EditionKind,
    offline: bool,
) {
    let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
    sh.media_failed
        .retain(|(_, k, off, _)| !(*k == kind && *off == offline));
}

fn briefing_view_mut(
    state: &mut GoodMorningAppState,
    kind: EditionKind,
    offline: bool,
) -> &mut gm_briefing::BriefingViewState {
    match (offline, kind) {
        (false, EditionKind::Gm) => &mut state.morning,
        (false, EditionKind::Gn) => &mut state.evening,
        (true, EditionKind::Gm) => &mut state.offline_morning,
        (true, EditionKind::Gn) => &mut state.offline_evening,
    }
}

fn briefing_view_ref(
    state: &GoodMorningAppState,
    kind: EditionKind,
    offline: bool,
) -> &gm_briefing::BriefingViewState {
    match (offline, kind) {
        (false, EditionKind::Gm) => &state.morning,
        (false, EditionKind::Gn) => &state.evening,
        (true, EditionKind::Gm) => &state.offline_morning,
        (true, EditionKind::Gn) => &state.offline_evening,
    }
}

/// Runs on the UI thread immediately after `apply_edition`, `apply_offline`, or `apply_preview`:
/// attaches any already-cached thumbnail bytes immediately and queues missing URLs on the
/// dedicated background media thread so interactive worker requests are never blocked.
fn queue_briefing_media_after_apply(
    state: &mut GoodMorningAppState,
    shared: &Arc<Mutex<WorkerShared>>,
    kind: EditionKind,
    offline: bool,
) {
    // Evict any errored handles from loaded_media + media_bytes and mark them failed so we
    // immediately enqueue the `src` fallback instead of getting stuck on corrupt cached bytes.
    evict_errored_briefing_media(state, shared, kind, offline, true);
    let targets = {
        let view = briefing_view_ref(state, kind, offline);
        collect_briefing_media_targets(view.sections())
    };
    if targets.is_empty() {
        return;
    }
    let mut ready_bytes: Vec<(String, Arc<[u8]>)> = Vec::new();
    let mut to_fetch: Vec<(Sender<MediaTask>, MediaTask)> = Vec::new();
    {
        let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
        let session_gen = sh.session_gen;
        let view = briefing_view_ref(state, kind, offline);
        for target in targets {
            let primary_loaded = view
                .loaded_media
                .get(&target.primary)
                .is_some_and(|img| img.error().is_none());
            let fallback_loaded = target.fallback.as_deref().is_some_and(|fb| {
                view.loaded_media
                    .get(fb)
                    .is_some_and(|img| img.error().is_none())
            });
            if primary_loaded || fallback_loaded {
                continue;
            }
            if let Some(bytes) = sh.media_bytes.get(&target.primary).cloned() {
                ready_bytes.push((target.primary, bytes));
                continue;
            }
            let primary_key = (session_gen, kind, offline, target.primary.clone());
            if sh.media_failed.contains(&primary_key) {
                if let Some(fb) = target.fallback {
                    if let Some(bytes) = sh.media_bytes.get(&fb).cloned() {
                        ready_bytes.push((fb, bytes));
                        continue;
                    }
                    let fb_key = (session_gen, kind, offline, fb.clone());
                    if !sh.media_failed.contains(&fb_key)
                        && sh.media_in_flight.insert(fb_key)
                        && let Some(tx) = sh.media_tx.as_ref().cloned()
                    {
                        to_fetch.push((
                            tx,
                            MediaTask::Fetch {
                                session_gen,
                                kind,
                                offline,
                                url: fb,
                                fallback_url: None,
                            },
                        ));
                    }
                }
                continue;
            }
            if !sh.media_in_flight.insert(primary_key) {
                continue;
            }
            if let Some(tx) = sh.media_tx.as_ref().cloned() {
                to_fetch.push((
                    tx,
                    MediaTask::Fetch {
                        session_gen,
                        kind,
                        offline,
                        url: target.primary,
                        fallback_url: target.fallback,
                    },
                ));
            }
        }
    }
    if !ready_bytes.is_empty()
        && let Some(reg) = state.assets.as_ref()
    {
        let decoded: Vec<(String, rune::Image)> = ready_bytes
            .into_iter()
            .map(|(url, bytes)| (url, reg.cache.load_scaled(bytes, 180.0, 2.0)))
            .collect();
        let target = briefing_view_mut(state, kind, offline);
        for (url, img) in decoded {
            target.loaded_media.insert(url, img);
        }
    }
    for (tx, task) in to_fetch {
        if let MediaTask::Fetch {
            session_gen,
            kind,
            offline,
            ref url,
            ..
        } = task
            && tx.send(task.clone_for_retry()).is_err()
        {
            let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
            sh.media_in_flight
                .remove(&(session_gen, kind, offline, url.clone()));
        }
    }
}

impl MediaTask {
    fn clone_for_retry(&self) -> Self {
        match self {
            MediaTask::Fetch {
                session_gen,
                kind,
                offline,
                url,
                fallback_url,
            } => MediaTask::Fetch {
                session_gen: *session_gen,
                kind: *kind,
                offline: *offline,
                url: url.clone(),
                fallback_url: fallback_url.clone(),
            },
            MediaTask::Shutdown => MediaTask::Shutdown,
        }
    }
}

fn fetch_one_media_url(
    transport: &AndroidHttpTransport,
    decode_cache: &rune::ImageCache,
    shared: &Arc<Mutex<WorkerShared>>,
    session_gen: u64,
    kind: EditionKind,
    offline: bool,
    url: &str,
) -> Option<Arc<[u8]>> {
    let res = transport.fetch_bytes(url);
    match res {
        Ok(bytes) => {
            let arc: Arc<[u8]> = Arc::from(bytes);
            if decodes_as_valid_image(decode_cache, Arc::clone(&arc)) {
                let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
                let key = (session_gen, kind, offline, url.to_string());
                sh.media_in_flight.remove(&key);
                if sh.session_gen != session_gen {
                    None
                } else {
                    if sh.media_bytes.len() >= MAX_CACHED_MEDIA_ENTRIES {
                        sh.media_bytes.clear();
                    }
                    sh.media_bytes.insert(url.to_string(), arc.clone());
                    Some(arc)
                }
            } else {
                let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
                let key = (session_gen, kind, offline, url.to_string());
                sh.media_in_flight.remove(&key);
                sh.media_bytes.remove(url);
                if sh.session_gen == session_gen {
                    sh.media_failed.insert(key);
                }
                None
            }
        }
        Err(_) => {
            let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
            let key = (session_gen, kind, offline, url.to_string());
            sh.media_in_flight.remove(&key);
            if sh.session_gen == session_gen {
                sh.media_failed.insert(key);
            }
            None
        }
    }
}

fn run_media_loop(
    rx: Receiver<MediaTask>,
    transport: AndroidHttpTransport,
    handle: AppHandle<GoodMorningAppState>,
    shared: Arc<Mutex<WorkerShared>>,
    shutdown: Arc<AtomicBool>,
) {
    let decode_cache = rune::ImageCache::new(Arc::new(|| {}));
    while !shutdown.load(Ordering::Acquire)
        && let Ok(task) = rx.recv()
    {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let MediaTask::Fetch {
            session_gen,
            kind,
            offline,
            url,
            fallback_url,
        } = task
        else {
            break;
        };
        if current_session_gen(&shared) != session_gen {
            let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
            sh.media_in_flight
                .remove(&(session_gen, kind, offline, url));
            continue;
        }
        let mut accepted: Option<(String, Arc<[u8]>)> = fetch_one_media_url(
            &transport,
            &decode_cache,
            &shared,
            session_gen,
            kind,
            offline,
            &url,
        )
        .map(|bytes| (url.clone(), bytes));
        if accepted.is_none()
            && let Some(fb) = fallback_url.filter(|fb| fb != &url)
            && current_session_gen(&shared) == session_gen
        {
            let cached_or_claim = {
                let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
                if sh.session_gen != session_gen {
                    None
                } else if let Some(bytes) = sh.media_bytes.get(&fb).cloned() {
                    Some(Ok(bytes))
                } else {
                    let fb_key = (session_gen, kind, offline, fb.clone());
                    if !sh.media_failed.contains(&fb_key) && sh.media_in_flight.insert(fb_key) {
                        Some(Err(()))
                    } else {
                        None
                    }
                }
            };
            match cached_or_claim {
                Some(Ok(bytes)) => {
                    accepted = Some((fb, bytes));
                }
                Some(Err(())) => {
                    accepted = fetch_one_media_url(
                        &transport,
                        &decode_cache,
                        &shared,
                        session_gen,
                        kind,
                        offline,
                        &fb,
                    )
                    .map(|bytes| (fb, bytes));
                }
                None => {}
            }
        }
        if let Some((loaded_url, bytes)) = accepted {
            let shared_ui = Arc::clone(&shared);
            handle.update_if(move |s, _| {
                if current_session_gen(&shared_ui) != session_gen {
                    return false;
                }
                let still_referenced =
                    collect_briefing_media_targets(briefing_view_ref(s, kind, offline).sections())
                        .iter()
                        .any(|t| {
                            t.primary == loaded_url
                                || t.fallback.as_deref() == Some(loaded_url.as_str())
                        });
                if !still_referenced {
                    return false;
                }
                let img = {
                    let Some(reg) = s.assets.as_ref() else {
                        return false;
                    };
                    reg.cache.load_scaled(bytes, 180.0, 2.0)
                };
                let target = briefing_view_mut(s, kind, offline);
                target.loaded_media.insert(loaded_url, img);
                true
            });
        }
    }
}

fn is_url_active_in_activity(urls: &[String], chat_id: &str) -> bool {
    urls.iter()
        .any(|u| u.contains(&format!("id={chat_id}")) || u.ends_with(&format!("/{chat_id}")))
}

/// Messages sent from Rune's UI thread / JNI hooks to the background HTTP worker thread.
#[derive(Debug)]
pub enum WorkerMsg {
    BootstrapInitial {
        route: AppRoute,
        initial_target: Option<DeepLinkTarget>,
    },
    Command(AppCommand),
    DeepLink {
        server_override: Option<String>,
        target: DeepLinkTarget,
    },
    RefreshChat {
        chat_id: String,
    },
    MarkChatSeen {
        chat_id: String,
        session_gen: u64,
        background_refresh: bool,
    },
    PollBriefing,
    PollActivity,
    AuthComplete {
        session_cookie: String,
    },
    RetryBootstrapIfOffline,
    SyncCsrf(String),
    UploadAttachment {
        origin_chat_id: Option<String>,
        upload_id: String,
        filename: String,
        bytes: Vec<u8>,
    },
    UploadAvatar {
        variant: AvatarUploadVariant,
        bytes: Vec<u8>,
    },
    PollLinkedPhones,
    PrefetchSiblingRoutes {
        session_gen: u64,
        step: u8,
        force: bool,
    },
    Shutdown,
}

/// Active briefing generation / queue tracking for incremental preview & queue polling.
#[derive(Debug, Clone)]
enum ActiveBriefingPoll {
    Preview {
        job_id: String,
        kind: EditionKind,
        date: String,
        held: Option<Box<PreviewResponse>>,
        consecutive_errors: u32,
        next_poll_at: Option<Instant>,
    },
    Queued {
        date: String,
        consecutive_errors: u32,
        next_poll_at: Option<Instant>,
    },
}

impl ActiveBriefingPoll {
    fn date(&self) -> &str {
        match self {
            Self::Preview { date, .. } | Self::Queued { date, .. } => date,
        }
    }

    fn next_poll_at(&self) -> Option<Instant> {
        match self {
            Self::Preview { next_poll_at, .. } | Self::Queued { next_poll_at, .. } => *next_poll_at,
        }
    }
}

/// Shared worker metadata & in-flight polling gates readable from `android_poll` without blocking.
#[derive(Debug, Default)]
pub struct WorkerShared {
    session_gen: u64,
    csrf: Option<String>,
    today: Option<String>,
    chat_page_token: String,
    active_chat_id: Option<String>,
    chat_poll: Option<ActiveChatPoll>,
    loaded_chats: bool,
    prefetched_gen: u64,
    briefing_polls: HashMap<EditionKind, ActiveBriefingPoll>,
    offline_failures: u32,
    next_offline_retry_at: Option<Instant>,
    bootstrap_succeeded: bool,
    hosted: bool,
    last_route: Option<AppRoute>,
    activity_poll_failures: u32,
    next_activity_poll_at: Option<Instant>,
    post_link_poll_remaining: u8,
    post_link_initial_count: usize,
    next_link_poll_at: Option<Instant>,
    /// URL-only cache for `[day, night, profile]` slots; raw encoded bytes are dropped once
    /// handed to the UI thread for decoding into `rune::Image`.
    custom_avatar_cache: [Option<String>; 3],
    setup_incomplete: bool,
    active_activity_urls: Vec<String>,
    chat_away_since_secs: Option<f64>,
    media_tx: Option<Sender<MediaTask>>,
    media_bytes: HashMap<String, Arc<[u8]>>,
    media_in_flight: HashSet<(u64, EditionKind, bool, String)>,
    media_failed: HashSet<(u64, EditionKind, bool, String)>,
}

/// Handle to the background HTTP and upload workers owned by the Android runtime.
pub struct AndroidWorker {
    tx: Sender<WorkerMsg>,
    upload_tx: Sender<WorkerMsg>,
    media_tx: Sender<MediaTask>,
    shutdown: Arc<AtomicBool>,
    transport: AndroidHttpTransport,
    shared: Arc<Mutex<WorkerShared>>,
    chat_poll_in_flight: Arc<AtomicBool>,
    briefing_poll_in_flight: Arc<AtomicBool>,
    activity_poll_in_flight: Arc<AtomicBool>,
}

impl Drop for AndroidWorker {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = self.tx.send(WorkerMsg::Shutdown);
        let _ = self.upload_tx.send(WorkerMsg::Shutdown);
        let _ = self.media_tx.send(MediaTask::Shutdown);
    }
}

impl AndroidWorker {
    /// Spawns the background HTTP worker thread and returns its command handle.
    pub fn spawn(
        launch: LaunchConfig,
        auth: AuthConfig,
        handle: AppHandle<GoodMorningAppState>,
    ) -> Self {
        let base_url = launch.normalized_server_url();
        let ua = launch.user_agent();
        let transport =
            AndroidHttpTransport::new(&base_url, ua, auth.app_token, auth.cookie, auth.signed_out);
        let worker_transport = transport.clone();
        let upload_transport = transport.clone();
        let media_transport = transport.clone();

        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let (upload_tx, upload_rx) = mpsc::channel::<WorkerMsg>();
        let (media_tx, media_rx) = mpsc::channel::<MediaTask>();
        let worker_tx = tx.clone();
        let worker_tx_upload = tx.clone();
        let worker_upload_tx = upload_tx.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_worker = shutdown.clone();
        let shutdown_upload = shutdown.clone();
        let shutdown_media = shutdown.clone();
        let shared = Arc::new(Mutex::new(WorkerShared {
            media_tx: Some(media_tx.clone()),
            ..WorkerShared::default()
        }));
        let shared_worker = shared.clone();
        let shared_upload = shared.clone();
        let shared_media = shared.clone();
        let handle_upload = handle.clone();
        let handle_media = handle.clone();
        let chat_poll_in_flight = Arc::new(AtomicBool::new(false));
        let briefing_poll_in_flight = Arc::new(AtomicBool::new(false));
        let activity_poll_in_flight = Arc::new(AtomicBool::new(false));
        let chat_flag = chat_poll_in_flight.clone();
        let briefing_flag = briefing_poll_in_flight.clone();
        let activity_flag = activity_poll_in_flight.clone();

        let _ = std::thread::Builder::new()
            .name("gm-android-http".to_string())
            .spawn(move || {
                run_worker_loop(
                    rx,
                    worker_tx,
                    worker_upload_tx,
                    worker_transport,
                    handle,
                    shared_worker,
                    WorkerFlags {
                        shutdown: shutdown_worker,
                        chat_poll_in_flight: chat_flag,
                        briefing_poll_in_flight: briefing_flag,
                        activity_poll_in_flight: activity_flag,
                    },
                );
            });

        let _ = std::thread::Builder::new()
            .name("gm-android-upload".to_string())
            .spawn(move || {
                run_upload_loop(
                    upload_rx,
                    worker_tx_upload,
                    upload_transport,
                    handle_upload,
                    shared_upload,
                    shutdown_upload,
                );
            });

        let _ = std::thread::Builder::new()
            .name("gm-android-media".to_string())
            .spawn(move || {
                run_media_loop(
                    media_rx,
                    media_transport,
                    handle_media,
                    shared_media,
                    shutdown_media,
                );
            });

        Self {
            tx,
            upload_tx,
            media_tx,
            shutdown,
            transport,
            shared,
            chat_poll_in_flight,
            briefing_poll_in_flight,
            activity_poll_in_flight,
        }
    }

    pub fn send(&self, msg: WorkerMsg) {
        let _ = self.tx.send(msg);
    }

    pub fn sender(&self) -> Sender<WorkerMsg> {
        self.tx.clone()
    }

    pub fn upload_sender(&self) -> Sender<WorkerMsg> {
        self.upload_tx.clone()
    }

    pub fn base_url(&self) -> String {
        self.transport.base_url()
    }

    /// Records when the app backgrounded or left Secretary Chat so 15-minute idle resets match.
    pub fn mark_chat_away(&self, now_secs: f64) {
        let mut s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        if now_secs > 0.0 && s.chat_away_since_secs.is_none() {
            s.chat_away_since_secs = Some(now_secs);
        }
    }

    /// Clears the worker's tracked active chat ID after a UI-side 15-minute idle reset.
    pub fn clear_active_chat_after_idle_reset(&self) {
        let mut s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        s.chat_away_since_secs = None;
        s.active_chat_id = None;
        s.chat_poll = None;
    }

    /// Clears the recorded departure timestamp when returning to chat before 15 minutes elapsed.
    pub fn clear_chat_away(&self) {
        let mut s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        s.chat_away_since_secs = None;
    }

    /// Returns `true` when the worker has an active or backed-off chat poll for `chat_id`
    /// (including reload 404/idle recovery retries when `turn_status` is still `Idle`).
    pub fn has_pending_chat_poll(&self, chat_id: &str) -> bool {
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .chat_poll
            .as_ref()
            .is_some_and(|p| p.chat_id == chat_id)
    }

    /// Returns `true` when active chat polling is not currently delayed by error backoff.
    pub fn is_chat_poll_due(&self) -> bool {
        let now = Instant::now();
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .chat_poll
            .as_ref()
            .is_none_or(|p| p.next_poll_at.is_none_or(|at| now >= at))
    }

    /// Returns the remaining duration until a backed-off chat poll becomes due, if in the future.
    pub fn next_chat_poll_in(&self) -> Option<Duration> {
        let now = Instant::now();
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .chat_poll
            .as_ref()
            .and_then(|p| p.next_poll_at)
            .filter(|&at| at > now)
            .map(|at| at.saturating_duration_since(now))
    }

    /// Attempts to schedule ONE in-flight chat refresh; returns `false` if one is already running
    /// or delayed by error backoff.
    pub fn try_request_chat_poll(&self, chat_id: String) -> bool {
        if !self.is_chat_poll_due() {
            return false;
        }
        if self
            .chat_poll_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            if self.tx.send(WorkerMsg::RefreshChat { chat_id }).is_err() {
                self.chat_poll_in_flight.store(false, Ordering::Release);
                return false;
            }
            return true;
        }
        false
    }

    /// Returns `true` when any briefing preview or queued generation is actively being polled.
    pub fn has_active_briefing_poll(&self) -> bool {
        !self
            .shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .briefing_polls
            .is_empty()
    }

    /// Returns `true` when at least one active briefing poll is due now (not in error backoff).
    pub fn has_due_briefing_poll(&self) -> bool {
        let now = Instant::now();
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .briefing_polls
            .values()
            .any(|p| p.next_poll_at().is_none_or(|at| now >= at))
    }

    /// Returns the remaining duration until the earliest backed-off briefing poll becomes due.
    pub fn next_briefing_poll_in(&self) -> Option<Duration> {
        let now = Instant::now();
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .briefing_polls
            .values()
            .filter_map(|p| p.next_poll_at())
            .map(|at| at.saturating_duration_since(now))
            .min()
    }

    /// Attempts to schedule ONE in-flight briefing preview/queue poll; returns `false` if busy.
    pub fn try_request_briefing_poll(&self) -> bool {
        if !self.has_due_briefing_poll() {
            return false;
        }
        if self
            .briefing_poll_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            if self.tx.send(WorkerMsg::PollBriefing).is_err() {
                self.briefing_poll_in_flight.store(false, Ordering::Release);
                return false;
            }
            return true;
        }
        false
    }

    /// Returns `true` when background `/api/activity` polling is not currently in error backoff.
    pub fn is_activity_poll_due(&self) -> bool {
        let now = Instant::now();
        self.shared
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .next_activity_poll_at
            .is_none_or(|at| now >= at)
    }

    /// Clears any activity poll error backoff (called on foreground/resume).
    pub fn reset_activity_poll_backoff(&self) {
        let mut s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        s.activity_poll_failures = 0;
        s.next_activity_poll_at = None;
    }

    /// Attempts to schedule ONE in-flight `/api/activity` poll; returns `false` if busy or
    /// still in error backoff (unless `force` is true, e.g. on app foreground/resume).
    pub fn try_request_activity_poll(&self, force: bool) -> bool {
        if force {
            self.reset_activity_poll_backoff();
        } else if !self.is_activity_poll_due() {
            return false;
        }
        if self
            .activity_poll_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            if self.tx.send(WorkerMsg::PollActivity).is_err() {
                self.activity_poll_in_flight.store(false, Ordering::Release);
                return false;
            }
            return true;
        }
        false
    }

    /// Returns the remaining duration until the next automatic offline bootstrap retry, if active.
    pub fn next_offline_retry_in(&self) -> Option<Duration> {
        let shared = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        let retry_at = shared.next_offline_retry_at?;
        Some(retry_at.saturating_duration_since(Instant::now()))
    }

    /// Triggers an offline bootstrap retry if the backoff deadline has elapsed.
    pub fn check_offline_retry_due(&self) -> bool {
        let due = {
            let mut shared = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(retry_at) = shared.next_offline_retry_at
                && Instant::now() >= retry_at
            {
                shared.next_offline_retry_at = None;
                true
            } else {
                false
            }
        };
        if due {
            self.send(WorkerMsg::RetryBootstrapIfOffline);
        }
        due
    }

    /// Returns the remaining duration until the next post-pairing `/api/app/links` poll, if active.
    pub fn next_post_link_poll_in(&self) -> Option<Duration> {
        let shared = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        let at = shared.next_link_poll_at?;
        Some(at.saturating_duration_since(Instant::now()))
    }

    /// Triggers a bounded `/api/app/links` refresh poll after phone pairing if due.
    pub fn check_post_link_poll_due(&self) -> bool {
        let due = {
            let mut shared = self.shared.lock().unwrap_or_else(|p| p.into_inner());
            if shared.post_link_poll_remaining > 0
                && let Some(at) = shared.next_link_poll_at
                && Instant::now() >= at
            {
                shared.next_link_poll_at = None;
                true
            } else {
                false
            }
        };
        if due {
            self.send(WorkerMsg::PollLinkedPhones);
        }
        due
    }
}

/// Applies a warm deep-link target onto [`GoodMorningAppState`] WITHOUT dropping unrelated queued
/// commands (preserving `StartInitializeChat` and any prior pending mutations).
pub fn apply_deep_link_to_state(state: &mut GoodMorningAppState, target: &DeepLinkTarget) {
    match target {
        DeepLinkTarget::Route(route) => {
            state.navigate(*route);
        }
        DeepLinkTarget::Edition { date, kind } => {
            let route = match kind {
                EditionKind::Gm => AppRoute::Morning,
                EditionKind::Gn => AppRoute::Evening,
            };
            if state.route != route {
                state.navigate(route);
            } else {
                state.close_overlay();
            }
            if date.is_some() {
                state.push_command(AppCommand::FetchEdition {
                    date: date.clone(),
                    kind: *kind,
                });
            }
        }
        DeepLinkTarget::Chat { chat_id } => {
            if state.route != AppRoute::Chat {
                state.navigate(AppRoute::Chat);
            } else {
                state.close_overlay();
            }
            state.chat.select_chat(chat_id);
            state.push_command(AppCommand::OpenChat {
                chat_id: chat_id.clone(),
            });
        }
        DeepLinkTarget::LinkPhone { code } => {
            state.open_phone_link_code(code);
        }
        DeepLinkTarget::Initialize => {
            state.start_initialize_chat();
        }
    }
}

struct WorkerFlags {
    shutdown: Arc<AtomicBool>,
    chat_poll_in_flight: Arc<AtomicBool>,
    briefing_poll_in_flight: Arc<AtomicBool>,
    activity_poll_in_flight: Arc<AtomicBool>,
}

fn run_worker_loop(
    rx: Receiver<WorkerMsg>,
    worker_tx: Sender<WorkerMsg>,
    upload_tx: Sender<WorkerMsg>,
    transport: AndroidHttpTransport,
    handle: AppHandle<GoodMorningAppState>,
    shared: Arc<Mutex<WorkerShared>>,
    flags: WorkerFlags,
) {
    let WorkerFlags {
        shutdown,
        chat_poll_in_flight,
        briefing_poll_in_flight,
        activity_poll_in_flight,
    } = flags;
    let mut client = GoodMorningClient::new(transport);
    while !shutdown.load(Ordering::Acquire)
        && let Ok(msg) = rx.recv()
    {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        match msg {
            WorkerMsg::Shutdown => break,
            WorkerMsg::BootstrapInitial {
                route,
                initial_target,
            } => {
                {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    s.last_route = Some(route);
                }
                let ok = handle_bootstrap(&mut client, &handle, &shared, route.bootstrap_page());
                if !ok {
                    continue;
                }
                match initial_target {
                    Some(DeepLinkTarget::Edition { date, kind }) => {
                        fetch_edition(&client, &handle, &shared, date, kind);
                    }
                    Some(DeepLinkTarget::Chat { chat_id }) => {
                        fetch_chat_list(&client, &handle, &shared, &worker_tx, Some(&chat_id));
                    }
                    Some(DeepLinkTarget::Initialize) => {
                        // Trigger setup conversation immediately on cold-start `/initialize` or
                        // `/chat?mode=initialize` links.
                        handle.update_if(|s, _| {
                            s.start_initialize_chat();
                            true
                        });
                    }
                    Some(DeepLinkTarget::LinkPhone { code }) => {
                        fetch_route_data(&client, &handle, &shared, &worker_tx, route);
                        handle.update_if(move |s, _| {
                            s.open_phone_link_code(&code);
                            true
                        });
                    }
                    Some(DeepLinkTarget::Route(r)) => {
                        fetch_route_data(&client, &handle, &shared, &worker_tx, r);
                    }
                    None => {
                        fetch_route_data(&client, &handle, &shared, &worker_tx, route);
                    }
                }
                let (prefetch_gen, should_prefetch) = {
                    let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    (
                        s.session_gen,
                        s.bootstrap_succeeded
                            && !matches!(route, AppRoute::Offline(_))
                            && s.prefetched_gen != s.session_gen,
                    )
                };
                if should_prefetch {
                    shared
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .prefetched_gen = prefetch_gen;
                    let _ = worker_tx.send(WorkerMsg::PrefetchSiblingRoutes {
                        session_gen: prefetch_gen,
                        step: 0,
                        force: false,
                    });
                }
            }
            WorkerMsg::DeepLink {
                server_override,
                target,
            } => {
                if let Some(origin) = server_override
                    && client.transport().set_base_url(&origin)
                {
                    client.set_csrf(None);
                    invalidate_worker_session(&shared);
                    let _ = handle_bootstrap(&mut client, &handle, &shared, None);
                }
                let target_for_ui = target.clone();
                handle.update_if(move |s, _| {
                    apply_deep_link_to_state(s, &target_for_ui);
                    true
                });
            }
            WorkerMsg::RefreshChat { chat_id } => {
                poll_chat(&client, &handle, &shared, &worker_tx, &chat_id);
                chat_poll_in_flight.store(false, Ordering::Release);
            }
            WorkerMsg::MarkChatSeen {
                chat_id,
                session_gen,
                background_refresh,
            } => {
                if should_apply_chat_detail(&shared, session_gen, &chat_id, background_refresh) {
                    let _ = block_on_immediate(client.mark_chat_seen(&chat_id));
                }
            }
            WorkerMsg::PollBriefing => {
                poll_active_briefings(&client, &handle, &shared);
                briefing_poll_in_flight.store(false, Ordering::Release);
            }
            WorkerMsg::PollActivity => {
                fetch_activity(&client, &handle, &shared, true);
                activity_poll_in_flight.store(false, Ordering::Release);
            }
            WorkerMsg::AuthComplete { session_cookie } => {
                client.transport().install_session_cookie(&session_cookie);
                invalidate_worker_session(&shared);
                let route = shared
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .last_route
                    .unwrap_or(AppRoute::Morning);
                if handle_bootstrap(&mut client, &handle, &shared, route.bootstrap_page()) {
                    fetch_route_data(&client, &handle, &shared, &worker_tx, route);
                }
            }
            WorkerMsg::RetryBootstrapIfOffline => {
                let (needs_retry, route, bootstrapped) = {
                    let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    (
                        !s.bootstrap_succeeded || s.offline_failures > 0,
                        s.last_route.unwrap_or(AppRoute::Morning),
                        s.bootstrap_succeeded,
                    )
                };
                if needs_retry {
                    if handle_bootstrap(&mut client, &handle, &shared, route.bootstrap_page()) {
                        fetch_route_data(&client, &handle, &shared, &worker_tx, route);
                    }
                } else if bootstrapped && !matches!(route, AppRoute::Offline(_)) {
                    {
                        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                        s.activity_poll_failures = 0;
                        s.next_activity_poll_at = None;
                    }
                    fetch_activity(&client, &handle, &shared, true);
                }
            }
            WorkerMsg::SyncCsrf(csrf) => {
                if !csrf.trim().is_empty() {
                    client.set_csrf(Some(csrf.clone()));
                    shared.lock().unwrap_or_else(|p| p.into_inner()).csrf = Some(csrf);
                }
            }
            WorkerMsg::UploadAttachment {
                origin_chat_id,
                upload_id,
                filename,
                bytes,
            } => {
                let err_uid = upload_id.clone();
                let err_origin = origin_chat_id.clone();
                if upload_tx
                    .send(WorkerMsg::UploadAttachment {
                        origin_chat_id,
                        upload_id,
                        filename,
                        bytes,
                    })
                    .is_err()
                {
                    handle.update_if(move |s, _| {
                        let msg = gm_app::tr_or(
                            s.locale,
                            "Could not start the upload. Try again.",
                            "无法开始上传，请再试一次。",
                        );
                        s.chat
                            .on_upload_failed(err_origin.as_deref(), &err_uid, msg);
                        true
                    });
                }
            }
            WorkerMsg::UploadAvatar { variant, bytes } => {
                match block_on_immediate(client.upload_avatar(variant, bytes)) {
                    Ok(resp) => {
                        let avatars = resp.avatars.clone();
                        handle.update_if(move |s, _| {
                            s.apply_avatar_upload_complete(resp);
                            true
                        });
                        sync_custom_avatar_images(&client, &handle, &shared, &avatars);
                        refresh_widgets_via_sync();
                    }
                    Err(err) => {
                        let raw_msg = match &err {
                            ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                                Some(message.clone())
                            }
                            _ => None,
                        };
                        report_global_error(&handle, &shared, err);
                        handle.update_if(move |s, _| {
                            let localized = match raw_msg {
                                Some(ref m) => gm_app::tr(s.locale, m),
                                None => gm_app::tr(
                                    s.locale,
                                    "Avatar could not be uploaded. Use a PNG, JPEG or WebP image up to 5 MB.",
                                ),
                            };
                            s.apply_avatar_failed(localized);
                            true
                        });
                    }
                }
            }
            WorkerMsg::PrefetchSiblingRoutes {
                session_gen,
                step,
                force,
            } => {
                let (still_valid, today_opt, last_route) = {
                    let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    (
                        s.session_gen == session_gen && s.bootstrap_succeeded,
                        s.today.clone(),
                        s.last_route,
                    )
                };
                if still_valid {
                    match step {
                        0 => {
                            if let Some(day) = today_opt.as_deref()
                                && !matches!(last_route, Some(AppRoute::Morning))
                                && let Ok(resp) =
                                    block_on_immediate(client.edition(day, EditionKind::Gm))
                            {
                                let shared_ui = Arc::clone(&shared);
                                handle.update_if(move |s, _| {
                                    if force
                                        || matches!(
                                            s.morning.source,
                                            BriefingSource::WaitingRoom { .. }
                                        )
                                    {
                                        s.apply_edition(resp);
                                        queue_briefing_media_after_apply(
                                            s,
                                            &shared_ui,
                                            EditionKind::Gm,
                                            false,
                                        );
                                        true
                                    } else {
                                        false
                                    }
                                });
                            }
                        }
                        1 => {
                            if let Some(day) = today_opt.as_deref()
                                && !matches!(last_route, Some(AppRoute::Evening))
                                && let Ok(resp) =
                                    block_on_immediate(client.edition(day, EditionKind::Gn))
                            {
                                let shared_ui = Arc::clone(&shared);
                                handle.update_if(move |s, _| {
                                    if force
                                        || matches!(
                                            s.evening.source,
                                            BriefingSource::WaitingRoom { .. }
                                        )
                                    {
                                        s.apply_edition(resp);
                                        queue_briefing_media_after_apply(
                                            s,
                                            &shared_ui,
                                            EditionKind::Gn,
                                            false,
                                        );
                                        true
                                    } else {
                                        false
                                    }
                                });
                            }
                        }
                        2 => {
                            if !matches!(last_route, Some(AppRoute::Schedule))
                                && let Ok(resp) = block_on_immediate(client.schedule_week(0))
                            {
                                handle.update_if(move |s, _| {
                                    if force || s.schedule.schedule.is_none() {
                                        s.apply_schedule(resp);
                                        true
                                    } else {
                                        false
                                    }
                                });
                            }
                        }
                        3 => {
                            if !matches!(last_route, Some(AppRoute::Chat)) {
                                let (already, existing_active, activity_urls, setup_incomplete) = {
                                    let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                                    (
                                        s.loaded_chats,
                                        s.active_chat_id.clone(),
                                        s.active_activity_urls.clone(),
                                        s.setup_incomplete,
                                    )
                                };
                                if !already
                                    && let Ok(list) = block_on_immediate(client.list_chats())
                                {
                                    let now = now_epoch_secs();
                                    let auto_first = list
                                        .chats
                                        .iter()
                                        .max_by(|a, b| a.active.total_cmp(&b.active))
                                        .and_then(|top| {
                                            let is_act =
                                                is_url_active_in_activity(&activity_urls, &top.id);
                                            should_auto_resume_chat(
                                                top,
                                                now,
                                                is_act,
                                                setup_incomplete,
                                            )
                                            .then(|| top.id.clone())
                                        });
                                    shared
                                        .lock()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .loaded_chats = true;
                                    // List-only + read-only detail prefetch: never call mark_chat_seen.
                                    handle.update_if(move |s, _| {
                                        s.apply_chat_list(list);
                                        true
                                    });
                                    let target = existing_active.or(auto_first);
                                    if !force && let Some(cid) = target {
                                        match block_on_immediate(client.get_chat(&cid, Some(100))) {
                                            Ok(mut detail) => {
                                                let check_reply =
                                                    detail.reservation_required == Some(false);
                                                let check_followup = detail.state
                                                    == gm_core::chat::ChatRunState::Idle;
                                                let mut queued_update: Option<(bool, u32, u32)> =
                                                    None;
                                                if (check_reply || check_followup)
                                                    && let Ok(q) =
                                                        block_on_immediate(client.get_queue())
                                                {
                                                    if check_reply
                                                        && let Some(entry) =
                                                            q.find_chat_reply_entry(&cid)
                                                    {
                                                        queued_update = Some((
                                                            true,
                                                            entry.position,
                                                            q.normalized_depth(entry.position),
                                                        ));
                                                    } else if check_followup
                                                        && let Some(entry) = q.find_chat_entry(&cid)
                                                    {
                                                        queued_update = Some((
                                                            false,
                                                            entry.position,
                                                            q.normalized_depth(entry.position),
                                                        ));
                                                    } else if check_followup
                                                        && q.active == Some(true)
                                                        && let Ok(refreshed) = block_on_immediate(
                                                            client.get_chat(&cid, Some(100)),
                                                        )
                                                    {
                                                        detail = refreshed;
                                                    }
                                                }
                                                let shared_ui = Arc::clone(&shared);
                                                let cid_ui = cid.clone();
                                                handle.update_if(move |s, _| {
                                                    if current_session_gen(&shared_ui)
                                                        != session_gen
                                                        || s.route == AppRoute::Chat
                                                        || s.chat.detail.is_some()
                                                    {
                                                        return false;
                                                    }
                                                    if s.chat.active_chat_id.is_some()
                                                        && s.chat.active_chat_id.as_deref()
                                                            != Some(cid_ui.as_str())
                                                    {
                                                        return false;
                                                    }
                                                    if s.chat.active_chat_id.is_none() {
                                                        s.chat.select_chat(&cid_ui);
                                                    }
                                                    let applied = s.chat.set_detail(detail);
                                                    match queued_update {
                                                        Some((true, pos, depth)) => {
                                                            s.chat.on_queued_reply_detected(
                                                                &cid_ui, pos, depth,
                                                            );
                                                        }
                                                        Some((false, pos, depth)) => {
                                                            s.chat.update_queued_position(
                                                                &cid_ui, pos, depth,
                                                            );
                                                        }
                                                        None => {}
                                                    }
                                                    let mut sh = shared_ui
                                                        .lock()
                                                        .unwrap_or_else(|p| p.into_inner());
                                                    if sh.session_gen == session_gen {
                                                        if sh.active_chat_id.is_none() {
                                                            sh.active_chat_id =
                                                                Some(cid_ui.clone());
                                                        }
                                                        if queued_update.is_some() {
                                                            sh.chat_poll = Some(ActiveChatPoll {
                                                                chat_id: cid_ui,
                                                                queued: true,
                                                                dispatch_404_grace: 0,
                                                                idle_recheck_grace: 0,
                                                                consecutive_errors: 0,
                                                                next_poll_at: None,
                                                            });
                                                        }
                                                    }
                                                    applied || queued_update.is_some()
                                                });
                                            }
                                            Err(err) if err.is_not_found() => {
                                                if let Ok(q) =
                                                    block_on_immediate(client.get_queue())
                                                    && let Some(entry) = q.find_chat_entry(&cid)
                                                {
                                                    let pos = entry.position;
                                                    let depth = q.normalized_depth(pos);
                                                    let shared_ui = Arc::clone(&shared);
                                                    let cid_ui = cid.clone();
                                                    handle.update_if(move |s, _| {
                                                        if current_session_gen(&shared_ui)
                                                            != session_gen
                                                            || s.route == AppRoute::Chat
                                                        {
                                                            return false;
                                                        }
                                                        if s.chat.active_chat_id.is_some()
                                                            && s.chat.active_chat_id.as_deref()
                                                                != Some(cid_ui.as_str())
                                                        {
                                                            return false;
                                                        }
                                                        if s.chat.active_chat_id.is_none() {
                                                            s.chat.select_chat(&cid_ui);
                                                        }
                                                        let changed =
                                                            s.chat.update_queued_position(
                                                                &cid_ui, pos, depth,
                                                            );
                                                        let mut sh = shared_ui
                                                            .lock()
                                                            .unwrap_or_else(|p| p.into_inner());
                                                        if sh.session_gen == session_gen {
                                                            if sh.active_chat_id.is_none() {
                                                                sh.active_chat_id =
                                                                    Some(cid_ui.clone());
                                                            }
                                                            sh.chat_poll = Some(ActiveChatPoll {
                                                                chat_id: cid_ui,
                                                                queued: true,
                                                                dispatch_404_grace: 0,
                                                                idle_recheck_grace: 0,
                                                                consecutive_errors: 0,
                                                                next_poll_at: None,
                                                            });
                                                        }
                                                        changed
                                                    });
                                                }
                                            }
                                            Err(_) => {}
                                        }
                                    }
                                }
                            }
                        }
                        4 => {
                            if !matches!(last_route, Some(AppRoute::Letters))
                                && let Ok(resp) = block_on_immediate(client.letters(None))
                            {
                                handle.update_if(move |s, _| {
                                    if force || s.letters.data.is_none() {
                                        s.apply_letters(resp);
                                        true
                                    } else {
                                        false
                                    }
                                });
                            }
                        }
                        5 => {
                            if !matches!(last_route, Some(AppRoute::AboutMe))
                                && let Ok(resp) = block_on_immediate(client.about_me())
                            {
                                handle.update_if(move |s, _| {
                                    if force || s.about_me.data.is_none() {
                                        s.apply_about_me(resp);
                                        true
                                    } else {
                                        false
                                    }
                                });
                            }
                        }
                        6 => {
                            if let Ok(resp) = block_on_immediate(client.release_info()) {
                                handle.update_if(move |s, _| {
                                    s.apply_release_info(resp);
                                    true
                                });
                            }
                        }
                        _ => {}
                    }
                    if step < 6 {
                        let _ = worker_tx.send(WorkerMsg::PrefetchSiblingRoutes {
                            session_gen,
                            step: step + 1,
                            force,
                        });
                    }
                }
            }
            WorkerMsg::PollLinkedPhones => {
                let (remaining, initial_count) = {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    let rem = s.post_link_poll_remaining;
                    if rem > 0 {
                        s.post_link_poll_remaining = rem - 1;
                    }
                    (s.post_link_poll_remaining, s.post_link_initial_count)
                };
                let mut found = false;
                if let Ok(resp) = block_on_immediate(client.get_app_links())
                    && resp.links.len() > initial_count
                {
                    found = true;
                    {
                        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                        s.post_link_poll_remaining = 0;
                        s.next_link_poll_at = None;
                    }
                    let overview = block_on_immediate(client.get_push_overview()).ok();
                    handle.update_if(move |s, _| {
                        s.apply_app_links(resp.links);
                        if let Some(ov) = overview {
                            s.apply_push_overview(ov);
                        }
                        true
                    });
                }
                if !found && remaining > 0 {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    s.next_link_poll_at = Some(Instant::now() + Duration::from_secs(3));
                }
            }
            WorkerMsg::Command(cmd) => {
                dispatch_command(&mut client, &handle, &shared, &worker_tx, cmd);
            }
        }
    }
}

fn run_upload_loop(
    rx: Receiver<WorkerMsg>,
    worker_tx: Sender<WorkerMsg>,
    transport: AndroidHttpTransport,
    handle: AppHandle<GoodMorningAppState>,
    shared: Arc<Mutex<WorkerShared>>,
    shutdown: Arc<AtomicBool>,
) {
    while !shutdown.load(Ordering::Acquire)
        && let Ok(msg) = rx.recv()
    {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        match msg {
            WorkerMsg::Shutdown => break,
            WorkerMsg::UploadAttachment {
                origin_chat_id,
                upload_id,
                filename,
                bytes,
            } => {
                let (session_gen, csrf) = {
                    let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    (s.session_gen, s.csrf.clone())
                };
                let origin_p = origin_chat_id.clone();
                let uid_p = upload_id.clone();
                let handle_p = handle.clone();
                let shared_p = Arc::clone(&shared);
                match transport.upload_chat_attachment_with_progress(
                    &upload_id,
                    &filename,
                    csrf.as_deref(),
                    &bytes,
                    Some(Arc::clone(&shutdown)),
                    move |progress| {
                        if current_session_gen(&shared_p) != session_gen {
                            return;
                        }
                        let origin_cb = origin_p.clone();
                        let uid_cb = uid_p.clone();
                        let shared_cb = Arc::clone(&shared_p);
                        handle_p.update_if(move |s, _| {
                            if current_session_gen(&shared_cb) != session_gen {
                                return false;
                            }
                            s.chat
                                .on_upload_progress(origin_cb.as_deref(), &uid_cb, progress)
                        });
                    },
                ) {
                    Ok((uploaded, refreshed_csrf)) => {
                        if current_session_gen(&shared) != session_gen {
                            continue;
                        }
                        if let Some(new_csrf) = refreshed_csrf {
                            {
                                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                                if s.session_gen == session_gen {
                                    s.csrf = Some(new_csrf.clone());
                                }
                            }
                            let _ = worker_tx.send(WorkerMsg::SyncCsrf(new_csrf));
                        }
                        let shared_ok = Arc::clone(&shared);
                        handle.update_if(move |s, _| {
                            if current_session_gen(&shared_ok) != session_gen {
                                return false;
                            }
                            s.chat
                                .on_upload_completed(origin_chat_id.as_deref(), &uploaded);
                            true
                        });
                    }
                    Err(err) => {
                        if current_session_gen(&shared) != session_gen {
                            continue;
                        }
                        let msg = err.to_string();
                        let shared_err = Arc::clone(&shared);
                        handle.update_if(move |s, _| {
                            if current_session_gen(&shared_err) != session_gen {
                                return false;
                            }
                            s.chat
                                .on_upload_failed(origin_chat_id.as_deref(), &upload_id, msg);
                            true
                        });
                        report_global_error(&handle, &shared, err);
                    }
                }
            }
            _ => {}
        }
    }
}

fn is_terminal_job_state(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_lowercase().as_str(),
        "complete" | "completed" | "ready" | "done" | "failed" | "error" | "cancelled" | "canceled"
    )
}

fn current_session_gen(shared: &Arc<Mutex<WorkerShared>>) -> u64 {
    shared.lock().unwrap_or_else(|p| p.into_inner()).session_gen
}

fn invalidate_worker_session(shared: &Arc<Mutex<WorkerShared>>) {
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    s.session_gen = s.session_gen.wrapping_add(1);
    s.csrf = None;
    s.briefing_polls.clear();
    s.loaded_chats = false;
    s.prefetched_gen = 0;
    s.active_chat_id = None;
    s.chat_poll = None;
    s.bootstrap_succeeded = false;
    s.activity_poll_failures = 0;
    s.next_activity_poll_at = None;
    s.post_link_poll_remaining = 0;
    s.next_link_poll_at = None;
    s.custom_avatar_cache = Default::default();
    s.setup_incomplete = false;
    s.active_activity_urls.clear();
    s.chat_away_since_secs = None;
    s.media_bytes.clear();
    s.media_in_flight.clear();
    s.media_failed.clear();
}

fn report_global_error(
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    err: ApiError,
) {
    if matches!(err, ApiError::Unauthorized) {
        invalidate_worker_session(shared);
    }
    if matches!(
        err,
        ApiError::Unauthorized | ApiError::PasswordChangeRequired | ApiError::Maintenance { .. }
    ) {
        handle.update_if(move |s, _| {
            s.apply_api_error(&err);
            true
        });
    }
}

fn record_offline_bootstrap_error(
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    message: String,
) {
    let retry_secs = {
        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
        let idx = (s.offline_failures as usize).min(OFFLINE_BACKOFF_SECS.len() - 1);
        let secs = OFFLINE_BACKOFF_SECS[idx];
        s.offline_failures = s.offline_failures.saturating_add(1);
        s.next_offline_retry_at = Some(Instant::now() + Duration::from_secs(secs));
        secs
    };
    handle.update_if(move |s, _| {
        if s.bootstrap.is_none() {
            s.maintenance = Some(MaintenanceOverlay {
                message: Some(format!("Unable to reach GoodMorning server: {message}")),
                retry_after: Some(retry_secs),
            });
            s.morning.set_source(BriefingSource::Error {
                kind: EditionKind::Gm,
                date: None,
                message: message.clone(),
            });
            s.evening.set_source(BriefingSource::Error {
                kind: EditionKind::Gn,
                date: None,
                message,
            });
        }
        true
    });
}

fn handle_bootstrap(
    client: &mut GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    page: Option<&str>,
) -> bool {
    let worker_gen = current_session_gen(shared);
    match block_on_immediate(client.bootstrap(page)) {
        Ok(resp) => {
            if current_session_gen(shared) != worker_gen {
                return false;
            }
            if !resp.csrf.trim().is_empty() {
                client.set_csrf(Some(resp.csrf.clone()));
                shared.lock().unwrap_or_else(|p| p.into_inner()).csrf = Some(resp.csrf.clone());
            }
            let active_jobs: Vec<(EditionKind, String, String)> = resp
                .briefings
                .editions
                .values()
                .filter_map(|ed| {
                    let job_id = ed.job.as_deref()?.trim();
                    let jstate = ed.job_state.as_deref().unwrap_or("");
                    if !job_id.is_empty() && !is_terminal_job_state(jstate) {
                        Some((ed.kind, ed.date.clone(), job_id.to_string()))
                    } else {
                        None
                    }
                })
                .collect();

            {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                if s.session_gen != worker_gen {
                    return false;
                }
                s.today = resp.briefings.today.clone().or_else(|| resp.today.clone());
                s.offline_failures = 0;
                s.next_offline_retry_at = None;
                s.bootstrap_succeeded = true;
                s.hosted = resp.gateway.hosted;
                s.setup_incomplete = !resp.initialized;
                for (kind, date, job_id) in active_jobs {
                    s.briefing_polls
                        .entry(kind)
                        .or_insert(ActiveBriefingPoll::Preview {
                            job_id,
                            kind,
                            date,
                            held: None,
                            consecutive_errors: 0,
                            next_poll_at: None,
                        });
                }
            }
            let resp_avatars = resp.secretary.avatars.clone();
            let resp_clone = resp.clone();
            let shared_ui = Arc::clone(shared);
            handle.update_if(move |s, _| {
                if current_session_gen(&shared_ui) != worker_gen {
                    return false;
                }
                s.apply_bootstrap(resp_clone);
                // Keep Android's real OS notification toggle synchronized after bootstrap.
                let os_notifs = jni_bridge::are_notifications_enabled();
                s.settings.push_enabled = os_notifs;
                s.settings.confirmed_push_enabled = os_notifs;
                s.settings.push_pending = false;
                true
            });
            sync_custom_avatar_images(client, handle, shared, &resp_avatars);
            fetch_activity(client, handle, shared, true);
            true
        }
        Err(err) => {
            eprintln!("gm_android: bootstrap failed: {err}");
            if matches!(
                err,
                ApiError::Unauthorized
                    | ApiError::PasswordChangeRequired
                    | ApiError::Maintenance { .. }
            ) {
                {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    s.next_offline_retry_at = None;
                    if matches!(
                        err,
                        ApiError::Unauthorized | ApiError::PasswordChangeRequired
                    ) {
                        s.briefing_polls.clear();
                    }
                }
                report_global_error(handle, shared, err);
            } else {
                record_offline_bootstrap_error(handle, shared, err.to_string());
            }
            false
        }
    }
}

fn sync_custom_avatar_images(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    avatars: &[gm_core::chat::AvatarOption],
) {
    let custom = avatars.iter().find(|a| a.id == "custom");
    let sanitize = |opt: Option<&str>| -> Option<String> {
        let u = opt?.trim();
        if u.starts_with('/') && !u.starts_with("//") {
            Some(u.to_string())
        } else {
            None
        }
    };
    let desired = [
        custom.and_then(|c| sanitize(c.day.as_deref())),
        custom.and_then(|c| sanitize(c.night.as_deref())),
        custom.and_then(|c| sanitize(c.profile.as_deref())),
    ];
    if desired.iter().all(Option::is_none) {
        let had_prev = {
            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
            let prev = s.custom_avatar_cache.iter().any(Option::is_some);
            s.custom_avatar_cache = Default::default();
            prev
        };
        if had_prev {
            handle.update_if(|s, _| {
                s.set_custom_avatar_images(None, None, None, (None, None, None));
                true
            });
        }
        return;
    }

    let prev_urls = {
        let s = shared.lock().unwrap_or_else(|p| p.into_inner());
        if (0..3).all(|i| desired[i].as_deref() == s.custom_avatar_cache[i].as_deref()) {
            return;
        }
        s.custom_avatar_cache.clone()
    };

    // Only fetch URLs that are missing or changed compared to each slot's cached URL.
    let mut to_fetch: Vec<String> = Vec::new();
    for (i, want) in desired.iter().enumerate() {
        let Some(url) = want.as_ref() else {
            continue;
        };
        let already_have = prev_urls[i].as_deref() == Some(url.as_str());
        if !already_have && !to_fetch.iter().any(|x| x == url) {
            to_fetch.push(url.clone());
        }
    }

    let mut fetched: HashMap<String, Arc<[u8]>> = HashMap::new();
    for url in to_fetch {
        match client.transport().fetch_bytes(&url) {
            Ok(bytes) if !bytes.is_empty() => {
                fetched.insert(url, Arc::from(bytes));
            }
            Ok(_) => {}
            Err(err) => {
                eprintln!("gm_android: fetch custom avatar {url} failed: {err}");
            }
        }
    }

    let mut next_urls: [Option<String>; 3] = Default::default();
    let mut next_bytes: [Option<Arc<[u8]>>; 3] = Default::default();
    let mut changed = false;
    for i in 0..3 {
        match desired[i].as_ref() {
            None => {
                if prev_urls[i].is_some() {
                    changed = true;
                }
            }
            Some(url) => {
                if let Some(bytes) = fetched.get(url) {
                    changed = true;
                    next_urls[i] = Some(url.clone());
                    next_bytes[i] = Some(bytes.clone());
                } else if prev_urls[i].as_deref() == Some(url.as_str()) {
                    next_urls[i] = Some(url.clone());
                } else {
                    // Transient failure for this slot: retain any previously loaded slot URL/image
                    // so we never blank it, while keeping its old URL so the next sync retries.
                    next_urls[i] = prev_urls[i].clone();
                }
            }
        }
    }

    if !changed {
        return;
    }

    {
        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
        s.custom_avatar_cache = next_urls.clone();
    }

    let cached_urls = (
        next_urls[0].clone(),
        next_urls[1].clone(),
        next_urls[2].clone(),
    );
    handle.update_if(move |s, _| {
        let (day_img, night_img, profile_img) = {
            let Some(reg) = s.assets.as_ref() else {
                return false;
            };
            let decode_or_keep = |bytes: Option<Arc<[u8]>>,
                                  existing: Option<&rune::Image>,
                                  existing_url: Option<&str>,
                                  target_url: Option<&str>,
                                  pt: f32|
             -> Option<rune::Image> {
                if let Some(raw) = bytes {
                    Some(reg.cache.load_scaled(raw, pt, 2.0))
                } else if target_url.is_some() && existing_url == target_url {
                    existing.cloned()
                } else {
                    None
                }
            };
            (
                decode_or_keep(
                    next_bytes[0].take(),
                    s.settings.custom_avatar_day.as_ref(),
                    s.settings.custom_avatar_urls.0.as_deref(),
                    cached_urls.0.as_deref(),
                    256.0,
                ),
                decode_or_keep(
                    next_bytes[1].take(),
                    s.settings.custom_avatar_night.as_ref(),
                    s.settings.custom_avatar_urls.1.as_deref(),
                    cached_urls.1.as_deref(),
                    256.0,
                ),
                decode_or_keep(
                    next_bytes[2].take(),
                    s.settings.custom_avatar_profile.as_ref(),
                    s.settings.custom_avatar_urls.2.as_deref(),
                    cached_urls.2.as_deref(),
                    128.0,
                ),
            )
        };
        s.set_custom_avatar_images(day_img, night_img, profile_img, cached_urls);
        true
    });
}

fn fetch_route_data(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    route: AppRoute,
) {
    match route {
        AppRoute::Morning => fetch_edition(client, handle, shared, None, EditionKind::Gm),
        AppRoute::Evening => fetch_edition(client, handle, shared, None, EditionKind::Gn),
        AppRoute::Offline(kind) => fetch_offline(client, handle, shared, kind),
        AppRoute::Schedule => fetch_schedule(client, handle, shared, ScheduleMode::Week, 0),
        AppRoute::Chat => fetch_chat_list(client, handle, shared, worker_tx, None),
        AppRoute::Letters => fetch_letters(client, handle, shared, None),
        AppRoute::AboutMe => fetch_about_me(client, handle, shared),
        AppRoute::Initialize => {}
    }
}

fn resolve_date(shared: &Arc<Mutex<WorkerShared>>, explicit: Option<String>) -> Option<String> {
    if let Some(d) = explicit.filter(|s| !s.trim().is_empty()) {
        return Some(d);
    }
    shared
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .today
        .clone()
}

fn fetch_edition(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    date: Option<String>,
    kind: EditionKind,
) {
    let Some(date_str) = resolve_date(shared, date) else {
        return;
    };
    match block_on_immediate(client.edition(&date_str, kind)) {
        Ok(ed) => {
            if let Some(job_id) = ed.job.as_deref().filter(|id| !id.is_empty())
                && ed
                    .status
                    .as_ref()
                    .map_or(!is_terminal_job_state(&ed.state), |st| {
                        !is_terminal_job_state(&st.state)
                    })
            {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                s.briefing_polls.insert(
                    kind,
                    ActiveBriefingPoll::Preview {
                        job_id: job_id.to_string(),
                        kind,
                        date: ed.date.clone(),
                        held: None,
                        consecutive_errors: 0,
                        next_poll_at: None,
                    },
                );
            } else if !ed.missing {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                s.briefing_polls.remove(&kind);
            }
            clear_briefing_media_failures(shared, kind, false);
            let shared_ui = Arc::clone(shared);
            handle.update_if(move |s, _| {
                s.apply_edition(ed);
                evict_errored_briefing_media(s, &shared_ui, kind, false, false);
                queue_briefing_media_after_apply(s, &shared_ui, kind, false);
                true
            });
        }
        Err(err) => {
            eprintln!("gm_android: edition({date_str}, {kind:?}) failed: {err}");
            let msg = err.to_string();
            if matches!(
                err,
                ApiError::Unauthorized
                    | ApiError::PasswordChangeRequired
                    | ApiError::Maintenance { .. }
            ) {
                report_global_error(handle, shared, err);
            } else {
                handle.update_if(move |s, _| {
                    let target = match kind {
                        EditionKind::Gm => &mut s.morning,
                        EditionKind::Gn => &mut s.evening,
                    };
                    target.set_source(BriefingSource::Error {
                        kind,
                        date: Some(date_str),
                        message: msg,
                    });
                    true
                });
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BriefingPollErrorAction {
    ClearedAll,
    FetchEdition { date: String },
    BackedOff(Duration),
}

fn record_briefing_poll_error(
    shared: &Arc<Mutex<WorkerShared>>,
    kind: EditionKind,
    err: &ApiError,
) -> BriefingPollErrorAction {
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if matches!(
        err,
        ApiError::Unauthorized | ApiError::PasswordChangeRequired
    ) {
        s.briefing_polls.clear();
        return BriefingPollErrorAction::ClearedAll;
    }
    if matches!(
        err,
        ApiError::HttpStatus {
            status: 404 | 410,
            ..
        }
    ) {
        let date = s
            .briefing_polls
            .remove(&kind)
            .map(|p| p.date().to_string())
            .unwrap_or_default();
        return BriefingPollErrorAction::FetchEdition { date };
    }
    let delay = match s.briefing_polls.get_mut(&kind) {
        Some(ActiveBriefingPoll::Preview {
            consecutive_errors,
            next_poll_at,
            ..
        })
        | Some(ActiveBriefingPoll::Queued {
            consecutive_errors,
            next_poll_at,
            ..
        }) => {
            let idx = (*consecutive_errors as usize).min(BRIEFING_POLL_BACKOFF_SECS.len() - 1);
            let secs = BRIEFING_POLL_BACKOFF_SECS[idx];
            *consecutive_errors = consecutive_errors.saturating_add(1);
            let d = Duration::from_secs(secs);
            *next_poll_at = Some(Instant::now() + d);
            d
        }
        None => Duration::from_secs(BRIEFING_POLL_BACKOFF_SECS[0]),
    };
    BriefingPollErrorAction::BackedOff(delay)
}

fn poll_active_briefings(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
) {
    let now = Instant::now();
    let snapshot: Vec<(EditionKind, ActiveBriefingPoll)> = shared
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .briefing_polls
        .iter()
        .filter(|(_, v)| v.next_poll_at().is_none_or(|at| now >= at))
        .map(|(k, v)| (*k, v.clone()))
        .collect();

    for (kind, poll) in snapshot {
        match poll {
            ActiveBriefingPoll::Preview {
                job_id, date, held, ..
            } => {
                let after = held.as_ref().map_or(-1, |h| h.resolved as i32);
                match block_on_immediate(client.preview(&job_id, after)) {
                    Ok(mut update) => {
                        let initial_finished = is_terminal_job_state(&update.job.state);
                        let prev_image_rev = held.as_ref().and_then(|h| h.image_revision.clone());
                        let needs_image_refresh = after >= 0
                            && update.sections.is_none()
                            && !initial_finished
                            && held.as_ref().is_some_and(|existing| {
                                existing.image_revision != update.image_revision
                            });
                        let effective_update = if needs_image_refresh {
                            match block_on_immediate(client.preview(&job_id, -1)) {
                                Ok(full) => full,
                                Err(_) => {
                                    // Preserve prior image_revision so the next poll retries `after = -1`.
                                    update.image_revision = prev_image_rev;
                                    update
                                }
                            }
                        } else {
                            update
                        };
                        let finished = is_terminal_job_state(&effective_update.job.state);
                        let merged = {
                            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            // Stale guard: ensure the active poll still matches (job_id, kind, date).
                            let Some(ActiveBriefingPoll::Preview {
                                job_id: cur_id,
                                kind: cur_kind,
                                date: cur_date,
                                held: cur_held,
                                consecutive_errors,
                                next_poll_at,
                            }) = s.briefing_polls.get_mut(&kind)
                            else {
                                continue;
                            };
                            if *cur_id != job_id
                                || *cur_kind != effective_update.kind
                                || *cur_date != date
                            {
                                continue;
                            }
                            *consecutive_errors = 0;
                            *next_poll_at = None;
                            if let Some(existing) = cur_held.as_deref_mut() {
                                existing.apply_preview_update(effective_update);
                            } else {
                                *cur_held = Some(Box::new(effective_update));
                            }
                            let snapshot_merged = cur_held.as_deref().cloned();
                            if finished {
                                s.briefing_polls.remove(&kind);
                            }
                            snapshot_merged
                        };
                        if let Some(prev) = merged {
                            let shared_ui = Arc::clone(shared);
                            handle.update_if(move |s, _| {
                                s.apply_preview(prev);
                                queue_briefing_media_after_apply(s, &shared_ui, kind, false);
                                true
                            });
                        }
                        if finished {
                            fetch_edition(client, handle, shared, Some(date), kind);
                            fetch_activity(client, handle, shared, true);
                            refresh_widgets_via_sync();
                        }
                    }
                    Err(err) => {
                        let action = record_briefing_poll_error(shared, kind, &err);
                        report_global_error(handle, shared, err);
                        if let BriefingPollErrorAction::FetchEdition { date } = action {
                            let refresh_date = (!date.is_empty()).then_some(date);
                            fetch_edition(client, handle, shared, refresh_date, kind);
                        }
                    }
                }
            }
            ActiveBriefingPoll::Queued { date, .. } => {
                let mut tick_error: Option<ApiError> = None;
                match block_on_immediate(client.get_queue()) {
                    Ok(q) => {
                        let queued_match = q
                            .queue
                            .iter()
                            .find(|item| item.edition == Some(kind))
                            .cloned();
                        let depth = q.depth;
                        if let Some(item) = queued_match {
                            let pos = item.position;
                            let d_clone = date.clone();
                            handle.update_if(move |s, _| {
                                let target = match kind {
                                    EditionKind::Gm => &mut s.morning,
                                    EditionKind::Gn => &mut s.evening,
                                };
                                target.set_source(BriefingSource::WaitingRoom {
                                    kind,
                                    date: d_clone,
                                    job: None,
                                    queued_position: Some(pos),
                                    queued_depth: Some(depth),
                                    can_generate: false,
                                });
                                true
                            });
                        }
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            ApiError::Unauthorized
                                | ApiError::PasswordChangeRequired
                                | ApiError::HttpStatus {
                                    status: 404 | 410,
                                    ..
                                }
                        ) {
                            let action = record_briefing_poll_error(shared, kind, &err);
                            report_global_error(handle, shared, err);
                            if let BriefingPollErrorAction::FetchEdition { date } = action {
                                let refresh_date = (!date.is_empty()).then_some(date);
                                fetch_edition(client, handle, shared, refresh_date, kind);
                            }
                            continue;
                        }
                        tick_error = Some(err);
                    }
                }
                // Check edition endpoint to see if a job started or the edition is now ready.
                match block_on_immediate(client.edition(&date, kind)) {
                    Ok(ed) => {
                        if let Some(job_id) = ed.job.as_deref().filter(|id| !id.is_empty())
                            && ed
                                .status
                                .as_ref()
                                .map_or(!is_terminal_job_state(&ed.state), |st| {
                                    !is_terminal_job_state(&st.state)
                                })
                        {
                            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            s.briefing_polls.insert(
                                kind,
                                ActiveBriefingPoll::Preview {
                                    job_id: job_id.to_string(),
                                    kind,
                                    date: ed.date.clone(),
                                    held: None,
                                    consecutive_errors: 0,
                                    next_poll_at: None,
                                },
                            );
                        } else if !ed.missing {
                            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            s.briefing_polls.remove(&kind);
                            drop(s);
                            handle.update_if(move |s, _| {
                                s.apply_edition(ed);
                                true
                            });
                            fetch_activity(client, handle, shared, true);
                            refresh_widgets_via_sync();
                        } else if let Some(err) = tick_error {
                            let _ = record_briefing_poll_error(shared, kind, &err);
                            report_global_error(handle, shared, err);
                        } else {
                            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            if let Some(ActiveBriefingPoll::Queued {
                                consecutive_errors,
                                next_poll_at,
                                ..
                            }) = s.briefing_polls.get_mut(&kind)
                            {
                                *consecutive_errors = 0;
                                *next_poll_at = None;
                            }
                        }
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let action = record_briefing_poll_error(shared, kind, &err);
                        report_global_error(handle, shared, err);
                        if let BriefingPollErrorAction::FetchEdition { date } = action {
                            handle.update_if(move |s, _| {
                                let target = match kind {
                                    EditionKind::Gm => &mut s.morning,
                                    EditionKind::Gn => &mut s.evening,
                                };
                                target.set_source(BriefingSource::Error {
                                    kind,
                                    date: (!date.is_empty()).then_some(date),
                                    message: msg,
                                });
                                true
                            });
                        }
                    }
                }
            }
        }
    }
}

fn fetch_offline(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    kind: EditionKind,
) {
    match block_on_immediate(client.offline_snapshot(kind)) {
        Ok(resp) => {
            clear_briefing_media_failures(shared, kind, true);
            let shared_ui = Arc::clone(shared);
            handle.update_if(move |s, _| {
                s.apply_offline(resp);
                evict_errored_briefing_media(s, &shared_ui, kind, true, false);
                queue_briefing_media_after_apply(s, &shared_ui, kind, true);
                true
            });
        }
        Err(err) => {
            eprintln!("gm_android: offline({kind:?}) failed: {err}");
            report_global_error(handle, shared, err);
        }
    }
}

fn fetch_schedule(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    mode: ScheduleMode,
    offset: i32,
) {
    let res = match mode {
        ScheduleMode::Week => block_on_immediate(client.schedule_week(offset)),
        ScheduleMode::Day => block_on_immediate(client.schedule_day(offset)),
    };
    match res {
        Ok(resp) => {
            handle.update_if(move |s, _| {
                s.apply_schedule(resp);
                true
            });
        }
        Err(err) => {
            eprintln!("gm_android: schedule({mode:?}, {offset}) failed: {err}");
            report_global_error(handle, shared, err);
        }
    }
}

fn ensure_chat_page_token(shared: &Arc<Mutex<WorkerShared>>) -> String {
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.chat_page_token.is_empty() {
        s.chat_page_token = gm_chat::state::generate_page_token();
    }
    s.chat_page_token.clone()
}

fn arm_chat_poll(shared: &Arc<Mutex<WorkerShared>>, worker_gen: u64, chat_id: &str, queued: bool) {
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.session_gen != worker_gen {
        return;
    }
    s.chat_poll = Some(ActiveChatPoll {
        chat_id: chat_id.to_string(),
        queued,
        dispatch_404_grace: 0,
        idle_recheck_grace: 0,
        consecutive_errors: 0,
        next_poll_at: None,
    });
}

fn clear_chat_poll_if_matches(shared: &Arc<Mutex<WorkerShared>>, worker_gen: u64, chat_id: &str) {
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.session_gen != worker_gen {
        return;
    }
    if s.chat_poll.as_ref().is_some_and(|p| p.chat_id == chat_id) {
        s.chat_poll = None;
    }
}

fn clear_chat_poll_if_different(shared: &Arc<Mutex<WorkerShared>>, chat_id: &str) {
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.chat_poll.as_ref().is_some_and(|p| p.chat_id != chat_id) {
        s.chat_poll = None;
    }
}

fn record_chat_poll_backoff(
    shared: &Arc<Mutex<WorkerShared>>,
    worker_gen: u64,
    chat_id: &str,
    queued_fallback: bool,
) -> Option<Duration> {
    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.session_gen != worker_gen {
        return None;
    }
    if let Some(p) = s.chat_poll.as_mut().filter(|p| p.chat_id == chat_id) {
        p.consecutive_errors = p.consecutive_errors.saturating_add(1);
        let delay = chat_poll_backoff_duration(p.consecutive_errors);
        p.next_poll_at = Some(Instant::now() + delay);
        Some(delay)
    } else if s.active_chat_id.as_deref() == Some(chat_id) {
        let delay = chat_poll_backoff_duration(1);
        s.chat_poll = Some(ActiveChatPoll {
            chat_id: chat_id.to_string(),
            queued: queued_fallback,
            dispatch_404_grace: 0,
            idle_recheck_grace: 0,
            consecutive_errors: 1,
            next_poll_at: Some(Instant::now() + delay),
        });
        Some(delay)
    } else {
        None
    }
}

fn update_active_chat_with_departure(shared: &Arc<Mutex<WorkerShared>>, next_chat: Option<String>) {
    let departed = {
        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
        let prev = s.active_chat_id.clone();
        s.active_chat_id = next_chat.clone();
        if s.chat_poll
            .as_ref()
            .is_some_and(|p| next_chat.as_deref() != Some(p.chat_id.as_str()))
        {
            s.chat_poll = None;
        }
        prev.filter(|p| next_chat.as_deref() != Some(p.as_str()))
    };
    if let Some(prev_id) = departed {
        notify_chat_departed(&prev_id);
    }
}

fn try_update_active_chat_with_departure(
    shared: &Arc<Mutex<WorkerShared>>,
    worker_gen: u64,
    next_chat: Option<String>,
) -> bool {
    let departed = {
        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
        if s.session_gen != worker_gen {
            return false;
        }
        let prev = s.active_chat_id.clone();
        s.active_chat_id = next_chat.clone();
        if s.chat_poll
            .as_ref()
            .is_some_and(|p| next_chat.as_deref() != Some(p.chat_id.as_str()))
        {
            s.chat_poll = None;
        }
        prev.filter(|p| next_chat.as_deref() != Some(p.as_str()))
    };
    if let Some(prev_id) = departed {
        notify_chat_departed(&prev_id);
    }
    true
}

fn should_apply_chat_detail(
    shared: &Arc<Mutex<WorkerShared>>,
    worker_gen: u64,
    cid: &str,
    background_refresh: bool,
) -> bool {
    let s = shared.lock().unwrap_or_else(|p| p.into_inner());
    if s.session_gen != worker_gen {
        return false;
    }
    if background_refresh && s.active_chat_id.as_deref() != Some(cid) {
        return false;
    }
    true
}

fn fetch_chat_list(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    select_chat_id: Option<&str>,
) {
    match block_on_immediate(client.list_chats()) {
        Ok(list) => {
            let (existing_active, activity_urls, setup_incomplete) = {
                let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                (
                    s.active_chat_id.clone(),
                    s.active_activity_urls.clone(),
                    s.setup_incomplete,
                )
            };
            let now = now_epoch_secs();
            let preferred_id = select_chat_id
                .map(str::to_string)
                .or(existing_active)
                .or_else(|| {
                    list.chats
                        .iter()
                        .max_by(|a, b| a.active.total_cmp(&b.active))
                        .and_then(|top| {
                            let is_act = is_url_active_in_activity(&activity_urls, &top.id);
                            should_auto_resume_chat(top, now, is_act, setup_incomplete)
                                .then(|| top.id.clone())
                        })
                });

            {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                s.loaded_chats = true;
            }
            if let Some(cid) = preferred_id.as_ref() {
                update_active_chat_with_departure(shared, Some(cid.clone()));
            } else {
                update_active_chat_with_departure(shared, None);
            }

            handle.update_if(move |s, _| {
                s.apply_chat_list(list);
                true
            });

            if let Some(cid) = preferred_id {
                fetch_chat_detail(client, handle, shared, worker_tx, &cid, None, false);
            }
        }
        Err(err) => {
            eprintln!("gm_android: list_chats failed: {err}");
            report_global_error(handle, shared, err);
        }
    }
}

/// Applies a fetched chat detail on the UI thread and schedules `MarkChatSeen` ONLY when the UI
/// actually accepts the detail (preventing stale refreshes from marking unseen chats as read after
/// the user opened New Chat or switched chats before the worker processed the switch command).
fn apply_chat_detail_if_accepted(
    state: &mut GoodMorningAppState,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_gen: u64,
    detail: gm_core::chat::ChatDetailResponse,
    background_refresh: bool,
    mark_seen_tx: &Sender<WorkerMsg>,
) -> bool {
    let cid = detail.chat.clone();
    if current_session_gen(shared) != worker_gen {
        return false;
    }
    if background_refresh && state.chat.active_chat_id.as_deref() != Some(cid.as_str()) {
        return false;
    }
    state.apply_chat_detail(detail);
    let _ = mark_seen_tx.send(WorkerMsg::MarkChatSeen {
        chat_id: cid,
        session_gen: worker_gen,
        background_refresh,
    });
    true
}

fn poll_chat(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    chat_id: &str,
) {
    let is_queued = {
        let s = shared.lock().unwrap_or_else(|p| p.into_inner());
        s.chat_poll
            .as_ref()
            .is_some_and(|p| p.chat_id == chat_id && p.queued)
    };
    if is_queued {
        poll_queued_chat(client, handle, shared, worker_tx, chat_id);
    } else {
        fetch_chat_detail(client, handle, shared, worker_tx, chat_id, None, true);
    }
}

fn poll_queued_chat(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    chat_id: &str,
) {
    let worker_gen = current_session_gen(shared);
    if !should_apply_chat_detail(shared, worker_gen, chat_id, true) {
        return;
    }
    match block_on_immediate(client.get_queue()) {
        Ok(q) => {
            if !should_apply_chat_detail(shared, worker_gen, chat_id, true) {
                return;
            }
            if let Some(entry) = q.find_chat_entry(chat_id) {
                let pos = entry.position;
                let depth = q.normalized_depth(pos);
                {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    if s.session_gen != worker_gen {
                        return;
                    }
                    if let Some(p) = s.chat_poll.as_mut().filter(|p| p.chat_id == chat_id) {
                        p.queued = true;
                        p.dispatch_404_grace = 0;
                        p.consecutive_errors = 0;
                        p.next_poll_at = None;
                    }
                }
                let cid = chat_id.to_string();
                let shared_ui = Arc::clone(shared);
                handle.update_if(move |s, _| {
                    if current_session_gen(&shared_ui) != worker_gen {
                        return false;
                    }
                    s.chat.update_queued_position(&cid, pos, depth)
                });
            } else {
                let grace = if q.active == Some(true) { 2 } else { 0 };
                {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    if s.session_gen != worker_gen {
                        return;
                    }
                    s.chat_poll = Some(ActiveChatPoll {
                        chat_id: chat_id.to_string(),
                        queued: false,
                        dispatch_404_grace: grace,
                        idle_recheck_grace: 0,
                        consecutive_errors: 0,
                        next_poll_at: None,
                    });
                }
                let cid = chat_id.to_string();
                let shared_ui = Arc::clone(shared);
                handle.update_if(move |s, _| {
                    if current_session_gen(&shared_ui) != worker_gen {
                        return false;
                    }
                    s.chat.clear_queued_for_dispatch(&cid)
                });
                fetch_chat_detail(client, handle, shared, worker_tx, chat_id, None, true);
            }
        }
        Err(err) => {
            if current_session_gen(shared) != worker_gen {
                return;
            }
            if matches!(
                err,
                ApiError::Unauthorized
                    | ApiError::PasswordChangeRequired
                    | ApiError::Maintenance { .. }
            ) {
                clear_chat_poll_if_matches(shared, worker_gen, chat_id);
                report_global_error(handle, shared, err);
            } else if err.is_not_found() {
                if !should_apply_chat_detail(shared, worker_gen, chat_id, true) {
                    return;
                }
                {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    if s.session_gen != worker_gen {
                        return;
                    }
                    s.chat_poll = Some(ActiveChatPoll {
                        chat_id: chat_id.to_string(),
                        queued: false,
                        dispatch_404_grace: 0,
                        idle_recheck_grace: 0,
                        consecutive_errors: 0,
                        next_poll_at: None,
                    });
                }
                let cid = chat_id.to_string();
                let shared_ui = Arc::clone(shared);
                handle.update_if(move |s, _| {
                    if current_session_gen(&shared_ui) != worker_gen {
                        return false;
                    }
                    s.chat.clear_queued_for_dispatch(&cid)
                });
                fetch_chat_detail(client, handle, shared, worker_tx, chat_id, None, true);
            } else {
                eprintln!("gm_android: get_queue for chat {chat_id} failed: {err}");
                let _ = record_chat_poll_backoff(shared, worker_gen, chat_id, true);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_chat_detail_ok(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    worker_gen: u64,
    mut detail: gm_core::chat::ChatDetailResponse,
    limit: Option<u32>,
    background_refresh: bool,
) {
    let mut cid = detail.chat.clone();
    if !should_apply_chat_detail(shared, worker_gen, &cid, background_refresh) {
        return;
    }
    let has_pending_recheck = {
        let s = shared.lock().unwrap_or_else(|p| p.into_inner());
        s.session_gen == worker_gen
            && s.chat_poll
                .as_ref()
                .is_some_and(|p| p.chat_id == cid && p.idle_recheck_grace > 0)
    };
    let check_queue_for_reply = detail.reservation_required == Some(false);
    let check_queue_for_followup = (!background_refresh || has_pending_recheck)
        && detail.state == gm_core::chat::ChatRunState::Idle;
    let mut queued_reply: Option<(u32, u32)> = None;
    let mut queued_chat: Option<(u32, u32)> = None;
    let mut idle_recheck_grace: u8 = 0;
    let mut backoff_recheck = false;
    if check_queue_for_reply || check_queue_for_followup {
        match block_on_immediate(client.get_queue()) {
            Ok(q) => {
                if check_queue_for_reply && let Some(entry) = q.find_chat_reply_entry(&cid) {
                    queued_reply = Some((entry.position, q.normalized_depth(entry.position)));
                } else if check_queue_for_reply && q.active == Some(true) {
                    if let Ok(refreshed) = block_on_immediate(client.get_chat(&cid, limit)) {
                        cid = refreshed.chat.clone();
                        detail = refreshed;
                    }
                    if !has_pending_recheck
                        && detail.state == gm_core::chat::ChatRunState::Waiting
                        && detail.reservation_required == Some(false)
                    {
                        // Concurrent gateway dispatch may still be forwarding a queued reply POST.
                        idle_recheck_grace = 2;
                    }
                } else if check_queue_for_followup && let Some(entry) = q.find_chat_entry(&cid) {
                    queued_chat = Some((entry.position, q.normalized_depth(entry.position)));
                } else if check_queue_for_followup && q.active == Some(true) {
                    if let Ok(refreshed) = block_on_immediate(client.get_chat(&cid, limit)) {
                        cid = refreshed.chat.clone();
                        detail = refreshed;
                    }
                    if !has_pending_recheck && detail.state == gm_core::chat::ChatRunState::Idle {
                        // Concurrent gateway dispatch may still be forwarding the POST to the viewer.
                        idle_recheck_grace = 2;
                    }
                }
            }
            Err(q_err) => {
                if matches!(
                    q_err,
                    ApiError::Unauthorized
                        | ApiError::PasswordChangeRequired
                        | ApiError::Maintenance { .. }
                ) {
                    clear_chat_poll_if_matches(shared, worker_gen, &cid);
                    report_global_error(handle, shared, q_err);
                    return;
                }
                if !q_err.is_not_found() {
                    if !has_pending_recheck {
                        idle_recheck_grace = 2;
                    }
                    backoff_recheck = true;
                }
            }
        }
    }
    if !should_apply_chat_detail(shared, worker_gen, &cid, background_refresh) {
        return;
    }
    if !background_refresh
        && !try_update_active_chat_with_departure(shared, worker_gen, Some(cid.clone()))
    {
        return;
    }
    let queued_update = if let Some((pos, depth)) = queued_reply {
        Some((true, pos, depth))
    } else if let Some((pos, depth)) = queued_chat {
        Some((false, pos, depth))
    } else {
        None
    };
    if queued_update.is_some() {
        arm_chat_poll(shared, worker_gen, &cid, true);
    } else if idle_recheck_grace > 0 {
        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
        if s.session_gen == worker_gen {
            let (consecutive_errors, next_poll_at) = if backoff_recheck {
                (1, Some(Instant::now() + chat_poll_backoff_duration(1)))
            } else {
                (0, None)
            };
            s.chat_poll = Some(ActiveChatPoll {
                chat_id: cid.clone(),
                queued: false,
                dispatch_404_grace: 0,
                idle_recheck_grace,
                consecutive_errors,
                next_poll_at,
            });
        }
    } else {
        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
        if s.session_gen == worker_gen
            && let Some(p) = s.chat_poll.as_mut().filter(|p| p.chat_id == cid)
        {
            if backoff_recheck {
                p.consecutive_errors = p.consecutive_errors.saturating_add(1);
                p.next_poll_at =
                    Some(Instant::now() + chat_poll_backoff_duration(p.consecutive_errors));
            } else {
                p.consecutive_errors = 0;
                p.next_poll_at = None;
            }
            p.dispatch_404_grace = 0;
        }
    }
    let shared_ui = Arc::clone(shared);
    let shared_poll = Arc::clone(shared);
    let mark_seen_tx = worker_tx.clone();
    let cid_for_poll = cid.clone();
    handle.update_if(move |s, _| {
        let applied = apply_chat_detail_if_accepted(
            s,
            &shared_ui,
            worker_gen,
            detail,
            background_refresh,
            &mark_seen_tx,
        );
        if !applied {
            return false;
        }
        match queued_update {
            Some((true, pos, depth)) => {
                s.chat.on_queued_reply_detected(&cid_for_poll, pos, depth);
            }
            Some((false, pos, depth)) => {
                s.chat.update_queued_position(&cid_for_poll, pos, depth);
            }
            None => {
                let settled_idle =
                    !s.chat.turn_status.is_busy() && !s.chat.is_queued_for(&cid_for_poll);
                if settled_idle {
                    let mut sh = shared_poll.lock().unwrap_or_else(|p| p.into_inner());
                    let mut keep_rechecking = false;
                    if sh.session_gen == worker_gen
                        && let Some(p) = sh
                            .chat_poll
                            .as_mut()
                            .filter(|p| p.chat_id == cid_for_poll && !p.queued)
                    {
                        if idle_recheck_grace > 0 {
                            keep_rechecking = true;
                        } else if p.idle_recheck_grace > 0 {
                            p.idle_recheck_grace -= 1;
                            if p.idle_recheck_grace > 0 {
                                keep_rechecking = true;
                            } else {
                                sh.chat_poll = None;
                            }
                        } else {
                            sh.chat_poll = None;
                        }
                    }
                    drop(sh);
                    if background_refresh && !keep_rechecking {
                        let _ = mark_seen_tx.send(WorkerMsg::PollActivity);
                    }
                } else {
                    let mut sh = shared_poll.lock().unwrap_or_else(|p| p.into_inner());
                    if sh.session_gen == worker_gen
                        && let Some(p) = sh.chat_poll.as_mut().filter(|p| p.chat_id == cid_for_poll)
                    {
                        p.idle_recheck_grace = 0;
                    }
                }
            }
        }
        true
    });
}

fn fetch_chat_detail(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    chat_id: &str,
    limit: Option<u32>,
    background_refresh: bool,
) {
    let worker_gen = current_session_gen(shared);
    match block_on_immediate(client.get_chat(chat_id, limit)) {
        Ok(detail) => {
            handle_chat_detail_ok(
                client,
                handle,
                shared,
                worker_tx,
                worker_gen,
                detail,
                limit,
                background_refresh,
            );
        }
        Err(err) if err.is_not_found() => {
            let cid = chat_id.to_string();
            let queue_res = block_on_immediate(client.get_queue());
            if !should_apply_chat_detail(shared, worker_gen, &cid, background_refresh) {
                return;
            }
            match queue_res {
                Ok(q) => {
                    if let Some(entry) = q.find_chat_entry(&cid) {
                        let pos = entry.position;
                        let depth = q.normalized_depth(pos);
                        if !background_refresh
                            && !try_update_active_chat_with_departure(
                                shared,
                                worker_gen,
                                Some(cid.clone()),
                            )
                        {
                            return;
                        }
                        arm_chat_poll(shared, worker_gen, &cid, true);
                        let shared_ui = Arc::clone(shared);
                        handle.update_if(move |s, _| {
                            if current_session_gen(&shared_ui) != worker_gen {
                                return false;
                            }
                            s.chat.update_queued_position(&cid, pos, depth)
                        });
                        return;
                    }
                    // GET /api/queue calls pump_queue(), which may have just dispatched this chat.
                    match block_on_immediate(client.get_chat(&cid, limit)) {
                        Ok(detail) => {
                            handle_chat_detail_ok(
                                client,
                                handle,
                                shared,
                                worker_tx,
                                worker_gen,
                                detail,
                                limit,
                                background_refresh,
                            );
                            return;
                        }
                        Err(re_err) if !re_err.is_not_found() => {
                            eprintln!(
                                "gm_android: get_chat({cid}) re-check after queue lookup failed: {re_err}"
                            );
                            if !should_apply_chat_detail(
                                shared,
                                worker_gen,
                                &cid,
                                background_refresh,
                            ) {
                                return;
                            }
                            if background_refresh {
                                if matches!(
                                    re_err,
                                    ApiError::Unauthorized
                                        | ApiError::PasswordChangeRequired
                                        | ApiError::Maintenance { .. }
                                ) {
                                    clear_chat_poll_if_matches(shared, worker_gen, &cid);
                                } else {
                                    let _ =
                                        record_chat_poll_backoff(shared, worker_gen, &cid, false);
                                }
                            }
                            report_global_error(handle, shared, re_err);
                            return;
                        }
                        Err(_) => {
                            if !should_apply_chat_detail(
                                shared,
                                worker_gen,
                                &cid,
                                background_refresh,
                            ) {
                                return;
                            }
                        }
                    }
                    if q.active == Some(true) {
                        let needs_reload_grace = {
                            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            if s.session_gen != worker_gen {
                                return;
                            }
                            if let Some(p) = s
                                .chat_poll
                                .as_mut()
                                .filter(|p| p.chat_id == cid && p.dispatch_404_grace > 0)
                            {
                                p.dispatch_404_grace -= 1;
                                p.consecutive_errors = 0;
                                p.next_poll_at = None;
                                return;
                            }
                            !background_refresh
                                && s.chat_poll.as_ref().is_none_or(|p| p.chat_id != cid)
                        };
                        if needs_reload_grace {
                            if !try_update_active_chat_with_departure(
                                shared,
                                worker_gen,
                                Some(cid.clone()),
                            ) {
                                return;
                            }
                            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            if s.session_gen != worker_gen {
                                return;
                            }
                            // Reload/open hit 404 while another request's pump_queue() may be
                            // mid-dispatch; arm bounded delayed retries before declaring unavailable.
                            s.chat_poll = Some(ActiveChatPoll {
                                chat_id: cid.clone(),
                                queued: false,
                                dispatch_404_grace: 2,
                                idle_recheck_grace: 0,
                                consecutive_errors: 0,
                                next_poll_at: None,
                            });
                            return;
                        }
                    }
                }
                Err(q_err) => {
                    if matches!(
                        q_err,
                        ApiError::Unauthorized
                            | ApiError::PasswordChangeRequired
                            | ApiError::Maintenance { .. }
                    ) {
                        clear_chat_poll_if_matches(shared, worker_gen, &cid);
                        report_global_error(handle, shared, q_err);
                        return;
                    }
                    if !q_err.is_not_found() {
                        eprintln!(
                            "gm_android: get_queue after 404 for chat {cid} failed transiently: {q_err}"
                        );
                        if !background_refresh
                            && !try_update_active_chat_with_departure(
                                shared,
                                worker_gen,
                                Some(cid.clone()),
                            )
                        {
                            return;
                        }
                        let was_queued = {
                            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            if s.session_gen != worker_gen {
                                return;
                            }
                            if let Some(p) = s.chat_poll.as_ref().filter(|p| p.chat_id == cid) {
                                p.queued
                            } else {
                                s.chat_poll = Some(ActiveChatPoll {
                                    chat_id: cid.clone(),
                                    queued: false,
                                    dispatch_404_grace: 0,
                                    idle_recheck_grace: 0,
                                    consecutive_errors: 0,
                                    next_poll_at: None,
                                });
                                false
                            }
                        };
                        let _ = record_chat_poll_backoff(shared, worker_gen, &cid, was_queued);
                        report_global_error(handle, shared, q_err);
                        return;
                    }
                }
            }
            let departed = {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                if s.session_gen != worker_gen {
                    return;
                }
                if s.chat_poll.as_ref().is_some_and(|p| p.chat_id == cid) {
                    s.chat_poll = None;
                }
                if s.active_chat_id.as_deref() == Some(cid.as_str()) {
                    s.active_chat_id = None;
                    Some(cid.clone())
                } else {
                    None
                }
            };
            if let Some(prev_id) = departed {
                notify_chat_departed(&prev_id);
            }
            let shared_ui = Arc::clone(shared);
            handle.update_if(move |s, _| {
                if current_session_gen(&shared_ui) != worker_gen {
                    return false;
                }
                let locale = s.locale;
                s.chat.on_conversation_unavailable(&cid, locale)
            });
        }
        Err(err) => {
            eprintln!("gm_android: get_chat({chat_id}) failed: {err}");
            if background_refresh {
                if matches!(
                    err,
                    ApiError::Unauthorized
                        | ApiError::PasswordChangeRequired
                        | ApiError::Maintenance { .. }
                ) {
                    clear_chat_poll_if_matches(shared, worker_gen, chat_id);
                } else {
                    let _ = record_chat_poll_backoff(shared, worker_gen, chat_id, false);
                }
            }
            report_global_error(handle, shared, err);
        }
    }
}

fn fetch_activity(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    background_poll: bool,
) {
    let worker_gen = current_session_gen(shared);
    match block_on_immediate(client.activity()) {
        Ok(resp) => {
            if current_session_gen(shared) != worker_gen {
                return;
            }
            {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                s.activity_poll_failures = 0;
                s.next_activity_poll_at = None;
                s.active_activity_urls = resp.activity.iter().map(|a| a.url.clone()).collect();
            }
            let shared_ui = Arc::clone(shared);
            handle.update_if(move |s, _| {
                if current_session_gen(&shared_ui) != worker_gen || s.is_offline_route() {
                    return false;
                }
                if s.activity.items == resp.activity
                    && !s.activity.loading
                    && s.activity.error.is_none()
                {
                    return false;
                }
                s.apply_activity(resp);
                true
            });
        }
        Err(err) => {
            if current_session_gen(shared) != worker_gen {
                return;
            }
            if matches!(
                err,
                ApiError::Unauthorized | ApiError::PasswordChangeRequired
            ) {
                report_global_error(handle, shared, err);
                return;
            }
            if background_poll {
                let failures = {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    s.activity_poll_failures = s.activity_poll_failures.saturating_add(1);
                    let idx = (s.activity_poll_failures.saturating_sub(1) as usize)
                        .min(ACTIVITY_POLL_BACKOFF_SECS.len() - 1);
                    s.next_activity_poll_at =
                        Some(Instant::now() + Duration::from_secs(ACTIVITY_POLL_BACKOFF_SECS[idx]));
                    s.activity_poll_failures
                };
                if failures >= 2 {
                    let shared_ui = Arc::clone(shared);
                    handle.update_if(move |s, _| {
                        if current_session_gen(&shared_ui) != worker_gen
                            || s.activity.items.is_empty()
                        {
                            return false;
                        }
                        s.activity.mark_items_unavailable()
                    });
                }
            } else {
                let msg = err.to_string();
                handle.update_if(move |s, _| {
                    s.apply_activity_error(msg);
                    true
                });
            }
        }
    }
}

fn fetch_letters(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    week: Option<&str>,
) {
    match block_on_immediate(client.letters(week)) {
        Ok(resp) => {
            handle.update_if(move |s, _| {
                s.apply_letters(resp);
                true
            });
        }
        Err(err) => {
            eprintln!("gm_android: letters failed: {err}");
            let msg = err.to_string();
            report_global_error(handle, shared, err);
            handle.update_if(move |s, _| {
                s.letters.set_error(msg);
                true
            });
        }
    }
}

fn fetch_about_me(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
) {
    match block_on_immediate(client.about_me()) {
        Ok(resp) => {
            handle.update_if(move |s, _| {
                s.apply_about_me(resp);
                true
            });
        }
        Err(err) => {
            eprintln!("gm_android: about_me failed: {err}");
            let msg = err.to_string();
            report_global_error(handle, shared, err);
            handle.update_if(move |s, _| {
                s.about_me.loading = false;
                s.about_me.error = Some(msg);
                true
            });
        }
    }
}

fn dispatch_command(
    client: &mut GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    cmd: AppCommand,
) {
    match cmd {
        AppCommand::Navigate(route) => {
            let departed = {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                let prev_route = s.last_route;
                s.last_route = Some(route);
                if prev_route == Some(AppRoute::Chat) && route != AppRoute::Chat {
                    if s.chat_away_since_secs.is_none() {
                        s.chat_away_since_secs = Some(now_epoch_secs());
                    }
                    s.active_chat_id.clone()
                } else {
                    None
                }
            };
            if let Some(chat_id) = departed {
                notify_chat_departed(&chat_id);
            }
            if route == AppRoute::Chat {
                let now = now_epoch_secs();
                let (already_loaded, active_chat_id, away_since) = {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    (
                        s.loaded_chats,
                        s.active_chat_id.clone(),
                        s.chat_away_since_secs.take(),
                    )
                };
                if !already_loaded {
                    fetch_chat_list(client, handle, shared, worker_tx, None);
                } else if let Some(cid) = active_chat_id {
                    let reset_slot = Arc::new(AtomicBool::new(false));
                    let reset_cb = Arc::clone(&reset_slot);
                    let shared_ui = Arc::clone(shared);
                    let cid_ui = cid.clone();
                    handle.update_if(move |s, _| {
                        let active_in_act = s.is_chat_active_in_activity(&cid_ui);
                        let setup_incomplete = s.is_setup_incomplete();
                        if s.chat.should_reset_to_fresh_after_idle(
                            now,
                            away_since,
                            active_in_act,
                            setup_incomplete,
                        ) {
                            s.chat.start_new_chat();
                            s.chat_away_since_secs = None;
                            reset_cb.store(true, Ordering::Release);
                            let mut sh = shared_ui.lock().unwrap_or_else(|p| p.into_inner());
                            sh.active_chat_id = None;
                            sh.chat_poll = None;
                            true
                        } else {
                            s.chat_away_since_secs = None;
                            false
                        }
                    });
                    if reset_slot.load(Ordering::Acquire) {
                        notify_chat_departed(&cid);
                    } else {
                        // Refresh silently without clearing any prefetched detail so unread gets
                        // marked seen and active turns resume polling.
                        fetch_chat_detail(client, handle, shared, worker_tx, &cid, None, false);
                    }
                } else {
                    fetch_chat_list(client, handle, shared, worker_tx, None);
                }
            }
        }
        AppCommand::StartInitializeChat => {
            let worker_gen = current_session_gen(shared);
            let req = ChatStartRequest {
                id: gm_chat::state::generate_page_token(),
                mode: ChatMode::Initialize,
                text: String::new(),
                attachments: Vec::new(),
                page: None,
            };
            match block_on_immediate(client.start_chat(&req)) {
                Ok(receipt) => {
                    if current_session_gen(shared) != worker_gen {
                        return;
                    }
                    let chat_id = receipt.chat.clone();
                    let queued = receipt.queued;
                    handle.update_if(move |s, _| {
                        s.chat.on_send_succeeded_for_origin(None, &receipt);
                        true
                    });
                    if !chat_id.is_empty()
                        && try_update_active_chat_with_departure(
                            shared,
                            worker_gen,
                            Some(chat_id.clone()),
                        )
                    {
                        arm_chat_poll(shared, worker_gen, &chat_id, queued);
                        if !queued {
                            fetch_chat_detail(
                                client, handle, shared, worker_tx, &chat_id, None, false,
                            );
                        }
                    }
                }
                Err(err) => report_global_error(handle, shared, err),
            }
        }
        AppCommand::OpenChat { chat_id } => {
            clear_chat_poll_if_different(shared, &chat_id);
            fetch_chat_list(client, handle, shared, worker_tx, Some(&chat_id));
        }
        AppCommand::FetchBootstrap { page } => {
            let route = shared
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .last_route
                .unwrap_or(AppRoute::Morning);
            if handle_bootstrap(client, handle, shared, page.as_deref()) {
                fetch_route_data(client, handle, shared, worker_tx, route);
            }
        }
        AppCommand::FetchEdition { date, kind } => {
            fetch_edition(client, handle, shared, date, kind);
        }
        AppCommand::FetchPreview { job_id, after } => {
            let after_i32 = after.map_or(-1, |n| n as i32);
            match block_on_immediate(client.preview(&job_id, after_i32)) {
                Ok(resp) => {
                    let kind = resp.kind;
                    let date = resp.date.clone();
                    let finished = is_terminal_job_state(&resp.job.state);
                    {
                        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                        if finished {
                            s.briefing_polls.remove(&kind);
                        } else {
                            s.briefing_polls.insert(
                                kind,
                                ActiveBriefingPoll::Preview {
                                    job_id,
                                    kind,
                                    date: date.clone(),
                                    held: Some(Box::new(resp.clone())),
                                    consecutive_errors: 0,
                                    next_poll_at: None,
                                },
                            );
                        }
                    }
                    let shared_ui = Arc::clone(shared);
                    handle.update_if(move |s, _| {
                        s.apply_preview(resp);
                        queue_briefing_media_after_apply(s, &shared_ui, kind, false);
                        true
                    });
                    if finished {
                        fetch_edition(client, handle, shared, Some(date), kind);
                        refresh_widgets_via_sync();
                    }
                }
                Err(err) => report_global_error(handle, shared, err),
            }
        }
        AppCommand::FetchOffline(kind) => {
            fetch_offline(client, handle, shared, kind);
        }
        AppCommand::FetchSchedule { mode, offset } => {
            fetch_schedule(client, handle, shared, mode, offset);
        }
        AppCommand::SubmitScheduleTick(req) => {
            let date = req.date.clone();
            let id = req.id.clone();
            let key = req.key.clone();
            match block_on_immediate(client.tick_schedule(&req)) {
                Ok(resp) => {
                    handle.update_if(move |s, _| {
                        s.apply_schedule_tick_confirmed_for_key(&key, &resp);
                        true
                    });
                    refresh_widgets_via_sync();
                }
                Err(ApiError::Conflict { .. }) => {
                    handle.update_if(move |s, _| {
                        s.apply_schedule_tick_conflict_for_key(&key, &date, &id);
                        true
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.apply_schedule_tick_failed_for_key(&key, &date, &id, Some(msg));
                        true
                    });
                }
            }
        }
        AppCommand::FetchLetters => fetch_letters(client, handle, shared, None),
        AppCommand::FetchLetter { week } => fetch_letters(client, handle, shared, Some(&week)),
        AppCommand::FetchAboutMe => fetch_about_me(client, handle, shared),
        AppCommand::SaveAboutMe(req) => {
            let field = req.field.clone();
            match block_on_immediate(client.patch_about_me(&req)) {
                Ok(resp) => {
                    handle.update_if(move |s, _| {
                        s.apply_about_me_saved(resp);
                        true
                    });
                    refresh_widgets_via_sync();
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.apply_about_me_failed(&field, msg);
                        true
                    });
                }
            }
        }
        AppCommand::FetchActivity => {
            fetch_activity(client, handle, shared, false);
        }
        AppCommand::SearchLocation { query } => {
            match block_on_immediate(client.search_locations(&query)) {
                Ok(resp) => {
                    handle.update_if(move |s, _| {
                        s.apply_location_search_for(&query, resp);
                        true
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.apply_location_search_error(msg);
                        true
                    });
                }
            }
        }
        AppCommand::SaveLocation(req) => match block_on_immediate(client.set_location(&req)) {
            Ok(resp) => {
                let (session_gen, active_route) = {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    s.today = Some(resp.date.clone());
                    (s.session_gen, s.last_route.unwrap_or(AppRoute::Morning))
                };
                handle.update_if(move |s, _| {
                    s.apply_location_saved(resp);
                    true
                });
                if matches!(
                    active_route,
                    AppRoute::Morning | AppRoute::Evening | AppRoute::Schedule
                ) {
                    fetch_route_data(client, handle, shared, worker_tx, active_route);
                }
                let _ = worker_tx.send(WorkerMsg::PrefetchSiblingRoutes {
                    session_gen,
                    step: 0,
                    force: true,
                });
                refresh_widgets_via_sync();
            }
            Err(err) => {
                let msg = err.to_string();
                report_global_error(handle, shared, err);
                handle.update_if(move |s, _| {
                    s.apply_location_save_error(msg);
                    true
                });
            }
        },
        AppCommand::SaveAppearance(appearance) => {
            match block_on_immediate(client.set_color_schemes(&appearance)) {
                Ok(saved) => {
                    handle.update_if(move |s, _| {
                        s.apply_appearance_saved(saved);
                        true
                    });
                    refresh_widgets_via_sync();
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.apply_appearance_failed(msg);
                        true
                    });
                }
            }
        }
        AppCommand::SaveLanguage(locale) => match block_on_immediate(client.set_language(locale)) {
            Ok(saved) => {
                let (session_gen, active_route) = {
                    let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    (s.session_gen, s.last_route.unwrap_or(AppRoute::Morning))
                };
                handle.update_if(move |s, _| {
                    s.apply_language_saved(saved.language);
                    true
                });
                fetch_route_data(client, handle, shared, worker_tx, active_route);
                let _ = worker_tx.send(WorkerMsg::PrefetchSiblingRoutes {
                    session_gen,
                    step: 0,
                    force: true,
                });
                refresh_widgets_via_sync();
            }
            Err(err) => {
                let msg = err.to_string();
                report_global_error(handle, shared, err);
                handle.update_if(move |s, _| {
                    s.apply_language_failed(msg);
                    true
                });
            }
        },
        AppCommand::SaveTemperatureUnit(unit) => {
            save_temperature_unit(app_files_dir().as_deref(), unit);
        }
        AppCommand::FetchReleaseInfo => match block_on_immediate(client.release_info()) {
            Ok(resp) => {
                handle.update_if(move |s, _| {
                    s.apply_release_info(resp);
                    true
                });
            }
            Err(err) => {
                let msg = err.to_string();
                report_global_error(handle, shared, err);
                handle.update_if(move |s, _| {
                    s.apply_release_info_failed(msg);
                    true
                });
            }
        },
        AppCommand::MarkReleaseSeen { version } => {
            if let Ok(resp) = block_on_immediate(client.acknowledge_release(&version)) {
                handle.update_if(move |s, _| {
                    s.apply_release_seen(resp);
                    true
                });
            }
        }
        AppCommand::SignOut => {
            let csrf = client.csrf().map(str::to_string);
            match client.transport().logout(csrf.as_deref()) {
                Ok(()) => {
                    client.set_csrf(None);
                    let base = client.transport().base_url();
                    jni_bridge::on_signed_out(&base);
                    invalidate_worker_session(shared);
                    handle.update_if(|s, _| {
                        s.apply_api_error(&ApiError::Unauthorized);
                        true
                    });
                }
                Err(err) => {
                    eprintln!("gm_android: logout failed: {err}");
                    let msg = format!("Sign out failed: {err}");
                    handle.update_if(move |s, _| {
                        s.maintenance = Some(MaintenanceOverlay {
                            message: Some(msg),
                            retry_after: None,
                        });
                        true
                    });
                }
            }
        }
        AppCommand::TogglePushNotifications(_) => {
            // Honest native notification control: open Android system notification settings and
            // reflect the real OS permission state instead of faking success in Rust.
            jni_bridge::open_notification_settings();
            let actual = jni_bridge::are_notifications_enabled();
            handle.update_if(move |s, _| {
                s.settings.push_enabled = actual;
                s.settings.confirmed_push_enabled = actual;
                s.settings.push_pending = false;
                s.settings.push_feedback = Some((
                    gm_app::tr_or(
                        s.locale,
                        "Manage GoodMorning notifications in Android system settings.",
                        "请在 Android 系统设置中管理 GoodMorning 通知。",
                    ),
                    false,
                ));
                true
            });
        }
        AppCommand::FetchSettingsOverview => {
            match block_on_immediate(client.get_avatar_settings()) {
                Ok(resp) => {
                    let avatars = resp.avatars.clone();
                    handle.update_if(move |s, _| {
                        s.apply_avatar_overview(resp);
                        true
                    });
                    sync_custom_avatar_images(client, handle, shared, &avatars);
                }
                Err(err) => {
                    report_global_error(handle, shared, err);
                    handle.update_if(|s, _| {
                        s.settings.loading_overview = false;
                        true
                    });
                }
            }
            let hosted = shared.lock().unwrap_or_else(|p| p.into_inner()).hosted;
            if hosted {
                match block_on_immediate(client.get_push_overview()) {
                    Ok(resp) => {
                        handle.update_if(move |s, _| {
                            s.apply_push_overview(resp);
                            true
                        });
                    }
                    Err(err) => report_global_error(handle, shared, err),
                }
            }
        }
        AppCommand::SelectAvatar(id) => match block_on_immediate(client.select_avatar(&id)) {
            Ok(resp) => {
                handle.update_if(move |s, _| {
                    s.apply_avatar_saved(resp.avatar);
                    true
                });
                refresh_widgets_via_sync();
            }
            Err(err) => {
                report_global_error(handle, shared, err);
                handle.update_if(move |s, _| {
                    let msg = gm_app::tr(s.locale, "Avatar could not be saved. Try again.");
                    s.apply_avatar_failed(msg);
                    true
                });
            }
        },
        AppCommand::PickAvatarUpload { variant } => {
            jni_bridge::open_avatar_picker(variant.as_str());
        }
        AppCommand::SavePushSettings { target, settings } => {
            match block_on_immediate(client.save_push_settings(&target, &settings)) {
                Ok(resp) => {
                    handle.update_if(move |s, _| {
                        s.apply_push_settings_saved(&target, resp.settings);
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
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        let localized = match raw_msg {
                            Some(ref m) => gm_app::tr(s.locale, m),
                            None => gm_app::tr(
                                s.locale,
                                "Notification settings could not be saved. Try again.",
                            ),
                        };
                        s.apply_push_settings_failed(localized);
                        true
                    });
                }
            }
        }
        AppCommand::RemovePushDevice { target, .. } => {
            let res = match &target {
                PushTarget::Device(id) => {
                    block_on_immediate(client.remove_push_device(id)).map(|_| ())
                }
                PushTarget::Link(id) => {
                    let disabled = block_on_immediate(client.get_push_overview())
                        .ok()
                        .and_then(|ov| ov.links.into_iter().find(|l| l.id == *id))
                        .map(|l| l.settings.with_all_disabled())
                        .unwrap_or_else(|| PushNotificationSettings::default().with_all_disabled());
                    block_on_immediate(client.save_push_settings(&target, &disabled)).map(|_| ())
                }
            };
            match res {
                Ok(()) => match block_on_immediate(client.get_push_overview()) {
                    Ok(ov) => {
                        handle.update_if(move |s, _| {
                            s.apply_push_overview(ov);
                            s.apply_push_device_removed(None);
                            true
                        });
                    }
                    Err(err) => {
                        report_global_error(handle, shared, err);
                        handle.update_if(move |s, _| {
                            s.apply_push_device_removed(None);
                            true
                        });
                    }
                },
                Err(err) => {
                    let raw_msg = match &err {
                        ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                            Some(message.clone())
                        }
                        _ => None,
                    };
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        let localized = match raw_msg {
                            Some(ref m) => gm_app::tr(s.locale, m),
                            None => gm_app::tr(
                                s.locale,
                                "Notification settings could not be saved. Try again.",
                            ),
                        };
                        s.apply_push_device_remove_failed(localized);
                        true
                    });
                }
            }
        }
        AppCommand::LinkPhone { code } => match block_on_immediate(client.link_phone(&code)) {
            Ok(resp) => {
                let initial_count = resp.links.len();
                {
                    let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                    s.post_link_initial_count = initial_count;
                    s.post_link_poll_remaining = 8;
                    s.next_link_poll_at = Some(Instant::now() + Duration::from_secs(3));
                }
                handle.update_if(move |s, _| {
                    s.apply_phone_linked(resp);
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
                report_global_error(handle, shared, err);
                handle.update_if(move |s, _| {
                    let localized = match raw_msg {
                        Some(ref m) => gm_app::tr(s.locale, m),
                        None => gm_app::tr(
                            s.locale,
                            "Phone request could not be read. Update the app or try again.",
                        ),
                    };
                    s.apply_phone_link_failed(localized);
                    true
                });
            }
        },
        AppCommand::UnlinkPhone { id } => match block_on_immediate(client.unlink_phone(&id)) {
            Ok(resp) => {
                let overview = block_on_immediate(client.get_push_overview()).ok();
                handle.update_if(move |s, _| {
                    s.apply_phone_unlinked(resp.links);
                    if let Some(ov) = overview {
                        s.apply_push_overview(ov);
                    }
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
                report_global_error(handle, shared, err);
                handle.update_if(move |s, _| {
                    let localized = match raw_msg {
                        Some(ref m) => gm_app::tr(s.locale, m),
                        None => gm_app::tr(
                            s.locale,
                            "Phone request could not be read. Update the app or try again.",
                        ),
                    };
                    s.apply_phone_unlink_failed(localized);
                    true
                });
            }
        },
        AppCommand::SaveWidgetTheme { link_id, theme } => {
            match block_on_immediate(client.save_widget_theme(&link_id, theme)) {
                Ok(resp) => {
                    handle.update_if(move |s, _| {
                        s.apply_widget_theme_saved(resp.theme);
                        true
                    });
                    // Trigger Sync.inBackground immediately so home-screen widgets pick up the new theme!
                    refresh_widgets_via_sync();
                }
                Err(err) => {
                    let raw_msg = match &err {
                        ApiError::HttpStatus { message, .. } if !message.trim().is_empty() => {
                            Some(message.clone())
                        }
                        _ => None,
                    };
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        let localized = match raw_msg {
                            Some(ref m) => gm_app::tr(s.locale, m),
                            None => {
                                gm_app::tr(s.locale, "Widget theme could not be saved. Try again.")
                            }
                        };
                        s.apply_widget_theme_failed(localized);
                        true
                    });
                }
            }
        }
        AppCommand::Briefing(action) => dispatch_briefing_action(client, handle, shared, action),
        AppCommand::Chat(action) => dispatch_chat_action(client, handle, shared, worker_tx, action),
        AppCommand::OpenExternalUrl(_) | AppCommand::OpenAuthRoute(_) => {}
    }
}

struct BriefingTrackRequest {
    date: String,
    kind: EditionKind,
    job_id: Option<String>,
    queued: bool,
    position: Option<u32>,
    depth: Option<u32>,
}

fn start_briefing_tracking(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    req: BriefingTrackRequest,
) {
    let BriefingTrackRequest {
        date,
        kind,
        job_id,
        queued,
        position,
        depth,
    } = req;
    if let Some(jid) = job_id.filter(|id| !id.trim().is_empty()) {
        {
            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
            s.briefing_polls.insert(
                kind,
                ActiveBriefingPoll::Preview {
                    job_id: jid.clone(),
                    kind,
                    date: date.clone(),
                    held: None,
                    consecutive_errors: 0,
                    next_poll_at: None,
                },
            );
        }
        if let Ok(prev) = block_on_immediate(client.preview(&jid, -1)) {
            let finished = is_terminal_job_state(&prev.job.state);
            {
                let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                if finished {
                    s.briefing_polls.remove(&kind);
                } else if let Some(ActiveBriefingPoll::Preview { held, .. }) =
                    s.briefing_polls.get_mut(&kind)
                {
                    *held = Some(Box::new(prev.clone()));
                }
            }
            let shared_ui = Arc::clone(shared);
            handle.update_if(move |s, _| {
                s.apply_preview(prev);
                queue_briefing_media_after_apply(s, &shared_ui, kind, false);
                true
            });
            if finished {
                fetch_edition(client, handle, shared, Some(date), kind);
                refresh_widgets_via_sync();
            }
        }
    } else if queued {
        {
            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
            s.briefing_polls.insert(
                kind,
                ActiveBriefingPoll::Queued {
                    date: date.clone(),
                    consecutive_errors: 0,
                    next_poll_at: None,
                },
            );
        }
        handle.update_if(move |s, _| {
            let target = match kind {
                EditionKind::Gm => &mut s.morning,
                EditionKind::Gn => &mut s.evening,
            };
            target.set_source(BriefingSource::WaitingRoom {
                kind,
                date,
                job: None,
                queued_position: position,
                queued_depth: depth,
                can_generate: false,
            });
            true
        });
    } else {
        fetch_edition(client, handle, shared, Some(date), kind);
    }
}

fn dispatch_briefing_action(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    action: BriefingAction,
) {
    match action {
        BriefingAction::Generate { kind } => {
            if let Some(date) = resolve_date(shared, None) {
                match block_on_immediate(client.generate_briefing(&date, kind)) {
                    Ok(resp) => {
                        start_briefing_tracking(
                            client,
                            handle,
                            shared,
                            BriefingTrackRequest {
                                date,
                                kind,
                                job_id: resp.job,
                                queued: resp.queued,
                                position: resp.position,
                                depth: resp.depth,
                            },
                        );
                    }
                    Err(err) => report_global_error(handle, shared, err),
                }
            }
        }
        BriefingAction::Regenerate { date, kind } => {
            let req = BriefingRegenerateRequest {
                date: date.clone(),
                kind,
                id: gm_chat::state::generate_page_token(),
                previous: None,
            };
            match block_on_immediate(client.regenerate_briefing(&req)) {
                Ok(resp) => {
                    start_briefing_tracking(
                        client,
                        handle,
                        shared,
                        BriefingTrackRequest {
                            date,
                            kind,
                            job_id: resp.job,
                            queued: resp.queued,
                            position: resp.position,
                            depth: resp.depth,
                        },
                    );
                }
                Err(err) => report_global_error(handle, shared, err),
            }
        }
        BriefingAction::Recover { job_id } => {
            let req_id = gm_chat::state::generate_page_token();
            match block_on_immediate(client.recover_job(&job_id, &req_id)) {
                Ok(resp) => {
                    let kind = resp.edition.unwrap_or(EditionKind::Gm);
                    let date = resp
                        .date
                        .or_else(|| resolve_date(shared, None))
                        .unwrap_or_default();
                    start_briefing_tracking(
                        client,
                        handle,
                        shared,
                        BriefingTrackRequest {
                            date,
                            kind,
                            job_id: resp.job.or(Some(job_id)),
                            queued: resp.queued,
                            position: resp.position,
                            depth: resp.depth,
                        },
                    );
                }
                Err(err) => report_global_error(handle, shared, err),
            }
        }
        BriefingAction::SubmitCheckin {
            job_id,
            request_id,
            answers,
        } => {
            let req = FormReplyRequest {
                answer: answers,
                page: None,
            };
            match block_on_immediate(client.reply_job_form(&job_id, &request_id, &req)) {
                Ok(_) => {
                    handle.update_if(move |s, _| s.evening.on_checkin_succeeded(&request_id));
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| s.evening.on_checkin_failed(&request_id, msg));
                }
            }
        }
        BriefingAction::SubmitForm {
            job_id,
            request_id,
            answers,
        } => {
            let req = FormReplyRequest {
                answer: answers,
                page: None,
            };
            match block_on_immediate(client.reply_job_form(&job_id, &request_id, &req)) {
                Ok(_) => {
                    handle.update_if(move |s, _| {
                        s.morning.on_job_form_succeeded(&request_id);
                        s.evening.on_job_form_succeeded(&request_id);
                        true
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.morning.on_job_form_failed(&request_id, msg.clone());
                        s.evening.on_job_form_failed(&request_id, msg);
                        true
                    });
                }
            }
        }
        BriefingAction::SubmitPermissionReply {
            job_id,
            request_id,
            decision,
        } => {
            match block_on_immediate(client.reply_job_permission(&job_id, &request_id, decision)) {
                Ok(_) => {
                    handle.update_if(move |s, _| {
                        s.morning.on_permission_succeeded(&request_id);
                        s.evening.on_permission_succeeded(&request_id);
                        true
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.morning.on_permission_failed(&request_id, msg.clone());
                        s.evening.on_permission_failed(&request_id, msg);
                        true
                    });
                }
            }
        }
        BriefingAction::CloseIdea { entry_id, revision } => {
            let req = IdeaCloseRequest {
                id: entry_id.clone(),
                revision,
                closed: true,
                key: gm_chat::state::generate_page_token(),
            };
            match block_on_immediate(client.close_idea(&req)) {
                Ok(_) => {
                    handle.update_if(move |s, _| {
                        s.morning.on_close_idea_succeeded(&entry_id);
                        s.evening.on_close_idea_succeeded(&entry_id);
                        true
                    });
                    refresh_widgets_via_sync();
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.morning.on_close_idea_failed(&entry_id, msg.clone());
                        s.evening.on_close_idea_failed(&entry_id, msg);
                        true
                    });
                }
            }
        }
        BriefingAction::SelectWeekDay { .. }
        | BriefingAction::Reload { .. }
        | BriefingAction::OpenExternalUrl(_)
        | BriefingAction::Navigate(_)
        | BriefingAction::OpenQuickChat { .. }
        | BriefingAction::ScrollToSection(_)
        | BriefingAction::CloseSectionPicker => {}
    }
}

fn dispatch_chat_action(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    shared: &Arc<Mutex<WorkerShared>>,
    worker_tx: &Sender<WorkerMsg>,
    action: ChatAction,
) {
    match action {
        ChatAction::SelectChat(chat_id) => {
            clear_chat_poll_if_different(shared, &chat_id);
            fetch_chat_detail(client, handle, shared, worker_tx, &chat_id, None, false);
        }
        ChatAction::StartNewChat => {
            update_active_chat_with_departure(shared, None);
        }
        ChatAction::LoadOlderMessages { chat_id, limit } => {
            match block_on_immediate(client.get_chat(&chat_id, Some(limit))) {
                Ok(detail) => {
                    handle.update_if(move |s, _| {
                        s.apply_chat_detail(detail);
                        true
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.chat.on_load_older_failed(msg);
                        true
                    });
                }
            }
        }
        ChatAction::SendMessage {
            chat_id,
            text,
            attachment_ids,
        } => {
            let worker_gen = current_session_gen(shared);
            let page_token = ensure_chat_page_token(shared);
            let msg_id = gm_chat::state::generate_page_token();
            let origin_chat_id = chat_id.clone();
            let result = match chat_id {
                Some(cid) => {
                    let req = ChatSendRequest {
                        id: msg_id,
                        text,
                        attachments: attachment_ids,
                        page: Some(page_token),
                    };
                    block_on_immediate(client.send_chat_message(&cid, &req))
                }
                None => {
                    let req = ChatStartRequest {
                        id: msg_id,
                        mode: ChatMode::Secretary,
                        text,
                        attachments: attachment_ids,
                        page: Some(page_token),
                    };
                    block_on_immediate(client.start_chat(&req))
                }
            };
            match result {
                Ok(receipt) => {
                    if current_session_gen(shared) != worker_gen {
                        return;
                    }
                    let cid = if !receipt.chat.is_empty() {
                        receipt.chat.clone()
                    } else {
                        origin_chat_id.clone().unwrap_or_default()
                    };
                    let queued = receipt.queued;
                    let origin_for_ui = origin_chat_id.clone();
                    handle.update_if(move |s, _| {
                        s.chat
                            .on_send_succeeded_for_origin(origin_for_ui.as_deref(), &receipt);
                        true
                    });
                    let still_on_origin = {
                        let active = shared
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .active_chat_id
                            .clone();
                        active == origin_chat_id || active.as_deref() == Some(cid.as_str())
                    };
                    if !cid.is_empty() && still_on_origin {
                        if !try_update_active_chat_with_departure(
                            shared,
                            worker_gen,
                            Some(cid.clone()),
                        ) {
                            return;
                        }
                        arm_chat_poll(shared, worker_gen, &cid, queued);
                        if !queued {
                            fetch_chat_detail(client, handle, shared, worker_tx, &cid, None, false);
                        }
                    }
                    refresh_widgets_via_sync();
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.chat
                            .on_send_failed_for_origin(origin_chat_id.as_deref(), msg);
                        true
                    });
                }
            }
        }
        ChatAction::SubmitFormReply {
            chat_id,
            request_id,
            answers,
        } => {
            let worker_gen = current_session_gen(shared);
            let page_token = ensure_chat_page_token(shared);
            let req = FormReplyRequest {
                answer: answers,
                page: Some(page_token),
            };
            match block_on_immediate(client.reply_chat_form(&chat_id, &request_id, &req)) {
                Ok(receipt) => {
                    if current_session_gen(shared) != worker_gen {
                        return;
                    }
                    let queued = receipt.queued;
                    let cid_ui = chat_id.clone();
                    let req_id_ui = request_id.clone();
                    let shared_ui = Arc::clone(shared);
                    handle.update_if(move |s, _| {
                        if current_session_gen(&shared_ui) != worker_gen {
                            return false;
                        }
                        s.chat
                            .on_form_reply_succeeded_with_receipt(&cid_ui, &req_id_ui, &receipt);
                        true
                    });
                    let still_active = {
                        let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                        s.session_gen == worker_gen
                            && s.active_chat_id.as_deref() == Some(chat_id.as_str())
                    };
                    if still_active {
                        arm_chat_poll(shared, worker_gen, &chat_id, queued);
                        if !queued {
                            fetch_chat_detail(
                                client, handle, shared, worker_tx, &chat_id, None, false,
                            );
                        }
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.chat.on_form_reply_failed(&request_id, msg);
                        true
                    });
                }
            }
        }
        ChatAction::SubmitPermissionReply {
            chat_id,
            request_id,
            decision,
        } => {
            let worker_gen = current_session_gen(shared);
            match block_on_immediate(client.reply_chat_permission(&chat_id, &request_id, decision))
            {
                Ok(receipt) => {
                    if current_session_gen(shared) != worker_gen {
                        return;
                    }
                    let queued = receipt.queued;
                    let cid_ui = chat_id.clone();
                    let req_id_ui = request_id.clone();
                    let shared_ui = Arc::clone(shared);
                    handle.update_if(move |s, _| {
                        if current_session_gen(&shared_ui) != worker_gen {
                            return false;
                        }
                        s.chat.on_permission_reply_succeeded_with_receipt(
                            &cid_ui, &req_id_ui, &receipt,
                        );
                        true
                    });
                    let still_active = {
                        let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                        s.session_gen == worker_gen
                            && s.active_chat_id.as_deref() == Some(chat_id.as_str())
                    };
                    if still_active {
                        arm_chat_poll(shared, worker_gen, &chat_id, queued);
                        if !queued {
                            fetch_chat_detail(
                                client, handle, shared, worker_tx, &chat_id, None, false,
                            );
                        }
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.chat.on_permission_reply_failed(&request_id, msg);
                        true
                    });
                }
            }
        }
        ChatAction::ClaimSetting {
            chat_id,
            seq,
            setting,
            page,
            tap,
        } => {
            let req = ChatSettingClaimRequest { setting, page, tap };
            match block_on_immediate(client.claim_chat_setting(&chat_id, seq, &req)) {
                Ok(_) => {
                    fetch_chat_detail(client, handle, shared, worker_tx, &chat_id, None, false);
                    refresh_widgets_via_sync();
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, shared, err);
                    handle.update_if(move |s, _| {
                        s.chat.on_setting_claim_failed(&chat_id, seq, msg);
                        true
                    });
                }
            }
        }
        ChatAction::RequestFilePicker => {
            jni_bridge::open_file_picker();
        }
        ChatAction::RemoveAttachment(_)
        | ChatAction::OpenExternalUrl(_)
        | ChatAction::CloseQuickChat => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::appearance::{Appearance, Locale};

    #[test]
    fn deep_link_initialize_preserves_prior_and_setup_commands() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        state.push_command(AppCommand::FetchActivity);

        apply_deep_link_to_state(&mut state, &DeepLinkTarget::Initialize);

        assert_eq!(state.route, AppRoute::Chat);
        assert!(state.initialize_chat_active);
        let cmds = state.drain_commands();
        assert!(
            cmds.contains(&AppCommand::FetchActivity),
            "prior queued commands must not be dropped: {cmds:?}"
        );
        assert!(
            cmds.contains(&AppCommand::StartInitializeChat),
            "Initialize deep link must emit StartInitializeChat: {cmds:?}"
        );
    }

    #[test]
    fn deep_link_route_preserves_unrelated_queued_commands() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        state.push_command(AppCommand::FetchActivity);

        apply_deep_link_to_state(&mut state, &DeepLinkTarget::Route(AppRoute::Schedule));

        assert_eq!(state.route, AppRoute::Schedule);
        let cmds = state.drain_commands();
        assert!(cmds.contains(&AppCommand::FetchActivity));
        assert!(cmds.contains(&AppCommand::Navigate(AppRoute::Schedule)));
    }

    #[test]
    fn briefing_poll_backs_off_transient_errors_and_clears_terminal_errors() {
        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        {
            let mut s = shared.lock().unwrap();
            s.briefing_polls.insert(
                EditionKind::Gm,
                ActiveBriefingPoll::Preview {
                    job_id: "job-gm".to_string(),
                    kind: EditionKind::Gm,
                    date: "2026-10-13".to_string(),
                    held: None,
                    consecutive_errors: 0,
                    next_poll_at: None,
                },
            );
            s.briefing_polls.insert(
                EditionKind::Gn,
                ActiveBriefingPoll::Queued {
                    date: "2026-10-13".to_string(),
                    consecutive_errors: 0,
                    next_poll_at: None,
                },
            );
        }

        // 404 removes only the affected kind and asks caller to refresh the edition.
        assert_eq!(
            record_briefing_poll_error(
                &shared,
                EditionKind::Gm,
                &ApiError::HttpStatus {
                    status: 404,
                    message: "Not found".to_string(),
                }
            ),
            BriefingPollErrorAction::FetchEdition {
                date: "2026-10-13".to_string(),
            }
        );
        {
            let s = shared.lock().unwrap();
            assert!(!s.briefing_polls.contains_key(&EditionKind::Gm));
            assert!(s.briefing_polls.contains_key(&EditionKind::Gn));
        }

        // Transient errors do NOT delete the poll; instead they apply capped exponential backoff.
        for expected_secs in [3u64, 6, 12, 30, 30] {
            assert_eq!(
                record_briefing_poll_error(
                    &shared,
                    EditionKind::Gn,
                    &ApiError::Network("timeout".to_string())
                ),
                BriefingPollErrorAction::BackedOff(Duration::from_secs(expected_secs))
            );
            let s = shared.lock().unwrap();
            let poll = s
                .briefing_polls
                .get(&EditionKind::Gn)
                .expect("transient outage must keep poll alive for auto-recovery");
            assert!(poll.next_poll_at().is_some());
        }

        // 410 removes entry and requests edition refresh; Unauthorized clears all polls.
        {
            let mut s = shared.lock().unwrap();
            s.briefing_polls.insert(
                EditionKind::Gm,
                ActiveBriefingPoll::Queued {
                    date: "2026-10-14".to_string(),
                    consecutive_errors: 0,
                    next_poll_at: None,
                },
            );
        }
        assert_eq!(
            record_briefing_poll_error(
                &shared,
                EditionKind::Gm,
                &ApiError::HttpStatus {
                    status: 410,
                    message: "Gone".to_string(),
                }
            ),
            BriefingPollErrorAction::FetchEdition {
                date: "2026-10-14".to_string(),
            }
        );
        assert_eq!(shared.lock().unwrap().briefing_polls.len(), 1);
        assert_eq!(
            record_briefing_poll_error(&shared, EditionKind::Gn, &ApiError::Unauthorized),
            BriefingPollErrorAction::ClearedAll
        );
        assert!(shared.lock().unwrap().briefing_polls.is_empty());
    }

    #[test]
    fn custom_avatar_slot_cache_retains_loaded_slots_and_404_preview_refreshes_edition() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let origin = format!("http://{addr}");

        let gone_job_id = "a".repeat(32);
        let gone_job_path = format!("GET /api/jobs/{gone_job_id}/preview?format=json&after=-1 ");

        let server = std::thread::spawn(move || {
            let serve_one = |expected_path: &str, status: &str, body: &[u8]| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.contains(expected_path),
                    "expected request for {expected_path}, got: {req}"
                );
                let hdr = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(hdr.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            };

            // Sync 1: day succeeds, night fails transiently (503).
            serve_one("GET /api/avatar/image/day.png ", "200 OK", b"PNGDAY");
            serve_one(
                "GET /api/avatar/image/night.png ",
                "503 Service Unavailable",
                b"err",
            );
            // Sync 2: ONLY missing night is fetched (day is retained from cache without re-fetching).
            serve_one("GET /api/avatar/image/night.png ", "200 OK", b"PNGNIGHT");
            // Sync 3: day URL changes to day_v2 and fails transiently -> old day + night remain retained.
            serve_one(
                "GET /api/avatar/image/day_v2.png ",
                "503 Service Unavailable",
                b"err",
            );
            // Preview 404 -> poll removed AND fetch_edition called once to refresh UI.
            serve_one(&gone_job_path, "404 Not Found", br#"{"error":"Gone"}"#);
            serve_one(
                "GET /api/edition/2026-10-13/gm?format=json ",
                "200 OK",
                br#"{"date":"2026-10-13","kind":"gm","state":"complete","missing":false}"#,
            );
            // Bootstrap 401 -> clears active briefing_polls.
            serve_one(
                "GET /api/ui/bootstrap?page=gm ",
                "401 Unauthorized",
                br#"{"error":"Login required"}"#,
            );
        });

        let app = rune::App::new(crate::build_android_spec());
        let handle = app.handle();
        let transport = AndroidHttpTransport::with_persist_hook(
            &origin,
            "UA".to_string(),
            None,
            None,
            false,
            Arc::new(|_, _| {}),
        );
        let mut client = GoodMorningClient::new(transport);
        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        let avatars = vec![gm_core::chat::AvatarOption {
            id: "custom".to_string(),
            day: Some("/api/avatar/image/day.png".to_string()),
            night: Some("/api/avatar/image/night.png".to_string()),
            profile: None,
            night_animated: None,
            day_animated: None,
        }];

        // Sync 1: night failed -> only day cached.
        sync_custom_avatar_images(&client, &handle, &shared, &avatars);
        {
            let s = shared.lock().unwrap();
            assert_eq!(
                s.custom_avatar_cache[0].as_deref(),
                Some("/api/avatar/image/day.png")
            );
            assert!(s.custom_avatar_cache[1].is_none());
        }

        // Sync 2: fetches ONLY night; day is retained from cache.
        sync_custom_avatar_images(&client, &handle, &shared, &avatars);
        {
            let s = shared.lock().unwrap();
            assert_eq!(
                s.custom_avatar_cache[0].as_deref(),
                Some("/api/avatar/image/day.png")
            );
            assert_eq!(
                s.custom_avatar_cache[1].as_deref(),
                Some("/api/avatar/image/night.png")
            );
        }

        // Sync 2b: both cached -> zero HTTP calls.
        sync_custom_avatar_images(&client, &handle, &shared, &avatars);

        // Sync 3: day changes to day_v2 and fails transiently -> previously loaded day & night are NOT blanked.
        let avatars_v2 = vec![gm_core::chat::AvatarOption {
            id: "custom".to_string(),
            day: Some("/api/avatar/image/day_v2.png".to_string()),
            night: Some("/api/avatar/image/night.png".to_string()),
            profile: None,
            night_animated: None,
            day_animated: None,
        }];
        sync_custom_avatar_images(&client, &handle, &shared, &avatars_v2);
        {
            let s = shared.lock().unwrap();
            assert_eq!(
                s.custom_avatar_cache[0].as_deref(),
                Some("/api/avatar/image/day.png")
            );
            assert_eq!(
                s.custom_avatar_cache[1].as_deref(),
                Some("/api/avatar/image/night.png")
            );
        }

        // Preview 404 removes poll and triggers edition fetch.
        shared.lock().unwrap().briefing_polls.insert(
            EditionKind::Gm,
            ActiveBriefingPoll::Preview {
                job_id: gone_job_id,
                kind: EditionKind::Gm,
                date: "2026-10-13".to_string(),
                held: None,
                consecutive_errors: 0,
                next_poll_at: None,
            },
        );
        poll_active_briefings(&client, &handle, &shared);
        assert!(shared.lock().unwrap().briefing_polls.is_empty());

        // Seed active briefing poll, then bootstrap 401 -> must clear briefing_polls.
        shared.lock().unwrap().briefing_polls.insert(
            EditionKind::Gm,
            ActiveBriefingPoll::Queued {
                date: "2026-10-13".to_string(),
                consecutive_errors: 0,
                next_poll_at: None,
            },
        );
        assert!(!handle_bootstrap(&mut client, &handle, &shared, Some("gm")));
        assert!(shared.lock().unwrap().briefing_polls.is_empty());

        server.join().unwrap();
    }

    #[test]
    fn fetch_chat_detail_ignores_stale_session_and_switched_chat_on_refresh() {
        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        {
            let mut s = shared.lock().unwrap();
            s.session_gen = 3;
            s.active_chat_id = Some("chat-a".to_string());
        }

        // Matching generation and active chat are accepted for background refresh.
        assert!(should_apply_chat_detail(&shared, 3, "chat-a", true));
        // Background refresh for another chat or when user opened New Chat must be rejected.
        assert!(!should_apply_chat_detail(&shared, 3, "chat-b", true));
        shared.lock().unwrap().active_chat_id = None;
        assert!(!should_apply_chat_detail(&shared, 3, "chat-a", true));
        // Explicit user selection still works within the current session generation.
        assert!(should_apply_chat_detail(&shared, 3, "chat-b", false));
        assert!(try_update_active_chat_with_departure(
            &shared,
            3,
            Some("chat-b".to_string())
        ));
        assert_eq!(
            shared.lock().unwrap().active_chat_id.as_deref(),
            Some("chat-b")
        );

        // Session invalidation bumps session_gen and rejects both explicit and refresh responses.
        invalidate_worker_session(&shared);
        assert!(!should_apply_chat_detail(&shared, 3, "chat-b", false));
        assert!(!should_apply_chat_detail(&shared, 3, "chat-b", true));
        assert!(!try_update_active_chat_with_departure(
            &shared,
            3,
            Some("chat-c".to_string())
        ));
        assert!(shared.lock().unwrap().active_chat_id.is_none());
    }

    #[test]
    fn stale_refresh_rejected_by_ui_never_emits_mark_chat_seen() {
        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        {
            let mut s = shared.lock().unwrap();
            s.session_gen = 5;
            // Worker still thinks chat-a is active (StartNewChat hasn't been processed yet).
            s.active_chat_id = Some("chat-a".to_string());
        }
        let detail: gm_core::chat::ChatDetailResponse = serde_json::from_value(serde_json::json!({
            "chat": "chat-a",
            "mode": "secretary",
            "state": "idle",
            "unread": true,
            "messages": []
        }))
        .unwrap();
        let (tx, rx) = mpsc::channel();

        // UI already cleared active_chat_id when the user tapped New Chat.
        let mut ui_state =
            GoodMorningAppState::new(AppRoute::Chat, Appearance::default(), Locale::En);
        assert!(!apply_chat_detail_if_accepted(
            &mut ui_state,
            &shared,
            5,
            detail.clone(),
            true,
            &tx,
        ));
        assert!(
            ui_state.chat.active_chat_id.is_none(),
            "stale refresh must not hijack New Chat"
        );
        assert!(
            rx.try_recv().is_err(),
            "rejected refresh must not emit MarkChatSeen"
        );

        // When UI switched to chat-b before the worker caught up, MarkChatSeen is still suppressed.
        ui_state.chat.select_chat("chat-b");
        assert!(!apply_chat_detail_if_accepted(
            &mut ui_state,
            &shared,
            5,
            detail.clone(),
            true,
            &tx,
        ));
        assert_eq!(ui_state.chat.active_chat_id.as_deref(), Some("chat-b"));
        assert!(rx.try_recv().is_err());

        // When UI is still viewing chat-a, detail is applied and MarkChatSeen is dispatched.
        ui_state.chat.select_chat("chat-a");
        assert!(apply_chat_detail_if_accepted(
            &mut ui_state,
            &shared,
            5,
            detail,
            true,
            &tx,
        ));
        match rx
            .try_recv()
            .expect("accepted refresh must emit MarkChatSeen")
        {
            WorkerMsg::MarkChatSeen {
                chat_id,
                session_gen,
                background_refresh,
            } => {
                assert_eq!(chat_id, "chat-a");
                assert_eq!(session_gen, 5);
                assert!(background_refresh);
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }

    #[test]
    fn dropping_android_worker_exits_worker_loop_promptly() {
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let worker_tx = tx.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_worker = shutdown.clone();
        let exited = Arc::new(AtomicBool::new(false));
        let exited_flag = exited.clone();
        let app = rune::App::new(crate::build_android_spec());
        let handle = app.handle();
        let transport = AndroidHttpTransport::with_persist_hook(
            "http://127.0.0.1:1",
            "UA".to_string(),
            None,
            None,
            false,
            Arc::new(|_, _| {}),
        );
        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        let chat_flag = Arc::new(AtomicBool::new(false));
        let briefing_flag = Arc::new(AtomicBool::new(false));
        let activity_flag = Arc::new(AtomicBool::new(false));
        let (upload_tx, _upload_rx) = mpsc::channel();
        let worker_upload_tx = upload_tx.clone();
        let jh = std::thread::spawn(move || {
            run_worker_loop(
                rx,
                worker_tx,
                worker_upload_tx,
                transport,
                handle,
                shared,
                WorkerFlags {
                    shutdown: shutdown_worker,
                    chat_poll_in_flight: chat_flag,
                    briefing_poll_in_flight: briefing_flag,
                    activity_poll_in_flight: activity_flag,
                },
            );
            exited_flag.store(true, Ordering::Release);
        });

        let (media_tx, _media_rx) = mpsc::channel();
        let worker = AndroidWorker {
            tx,
            upload_tx,
            media_tx,
            shutdown,
            transport: AndroidHttpTransport::with_persist_hook(
                "http://127.0.0.1:1",
                "UA".to_string(),
                None,
                None,
                false,
                Arc::new(|_, _| {}),
            ),
            shared: Arc::new(Mutex::new(WorkerShared::default())),
            chat_poll_in_flight: Arc::new(AtomicBool::new(false)),
            briefing_poll_in_flight: Arc::new(AtomicBool::new(false)),
            activity_poll_in_flight: Arc::new(AtomicBool::new(false)),
        };
        drop(worker);

        jh.join().expect("worker thread must exit cleanly on drop");
        assert!(exited.load(Ordering::Acquire));
    }

    #[test]
    fn activity_poll_respects_single_in_flight_gate_and_backoff_force_override() {
        let (tx, rx) = mpsc::channel();
        let (upload_tx, _upload_rx) = mpsc::channel();
        let (media_tx, _media_rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        let worker = AndroidWorker {
            tx,
            upload_tx,
            media_tx,
            shutdown: Arc::new(AtomicBool::new(false)),
            transport: AndroidHttpTransport::with_persist_hook(
                "http://127.0.0.1:1",
                "UA".to_string(),
                None,
                None,
                false,
                Arc::new(|_, _| {}),
            ),
            shared: shared.clone(),
            chat_poll_in_flight: Arc::new(AtomicBool::new(false)),
            briefing_poll_in_flight: Arc::new(AtomicBool::new(false)),
            activity_poll_in_flight: Arc::new(AtomicBool::new(false)),
        };

        // First poll succeeds and enqueues PollActivity; second concurrent poll is gated.
        assert!(worker.try_request_activity_poll(false));
        assert!(matches!(rx.try_recv(), Ok(WorkerMsg::PollActivity)));
        assert!(!worker.try_request_activity_poll(false));

        // Clear in-flight gate and simulate error backoff.
        worker
            .activity_poll_in_flight
            .store(false, Ordering::Release);
        {
            let mut s = shared.lock().unwrap();
            s.activity_poll_failures = 2;
            s.next_activity_poll_at = Some(Instant::now() + Duration::from_secs(30));
        }
        assert!(!worker.is_activity_poll_due());
        assert!(!worker.try_request_activity_poll(false));

        // Forced foreground/resume refresh clears backoff and dispatches immediately.
        assert!(worker.try_request_activity_poll(true));
        assert!(matches!(rx.try_recv(), Ok(WorkerMsg::PollActivity)));
        assert!(worker.is_activity_poll_due());
    }

    #[test]
    fn collect_briefing_media_urls_deduplicates_and_prefers_small_src() {
        let json = serde_json::json!([
            {
                "index": 0,
                "number": 1,
                "id": "sec-news",
                "type": "news",
                "title": "News",
                "title_base": "News",
                "layout_hint": "column",
                "blocks": [
                    {
                        "type": "news",
                        "category": "AI",
                        "stories": [
                            {
                                "headline": "One",
                                "summary": "Summary",
                                "image": {
                                    "src": "/media/full1.webp",
                                    "small_src": "/media/thumb-v1/a.webp",
                                    "alt": "a"
                                }
                            },
                            {
                                "headline": "Dup",
                                "summary": "Summary",
                                "image": {
                                    "src": "/media/full1.webp",
                                    "small_src": "/media/thumb-v1/a.webp"
                                }
                            },
                            {
                                "headline": "Remote ignored",
                                "summary": "Summary",
                                "image": {
                                    "src": "https://evil.example/x.png"
                                }
                            }
                        ]
                    }
                ]
            }
        ]);
        let sections: Vec<BriefingSection> = serde_json::from_value(json).expect("sections");
        assert_eq!(
            collect_briefing_media_urls(&sections),
            vec!["/media/thumb-v1/a.webp".to_string()]
        );
    }

    #[test]
    fn media_loop_fetches_authenticated_thumbnail_and_drops_stale_session() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        // Minimal valid 1x1 PNG bytes.
        let png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
            0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let body = png_bytes.to_vec();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).expect("read");
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(req.contains("GET /media/thumb-v1/abc.webp "));
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(hdr.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        });

        let transport = AndroidHttpTransport::with_persist_hook(
            &format!("http://127.0.0.1:{port}"),
            "UA".to_string(),
            None,
            Some("goodmorning_session=test".to_string()),
            false,
            Arc::new(|_, _| {}),
        );
        let shared = Arc::new(Mutex::new(WorkerShared {
            session_gen: 7,
            ..WorkerShared::default()
        }));
        let (media_tx, media_rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let app = rune::App::new(crate::build_android_spec());
        let app_handle = app.handle();
        let shared_bg = shared.clone();
        let shutdown_bg = shutdown.clone();
        let t = std::thread::spawn(move || {
            run_media_loop(media_rx, transport, app_handle, shared_bg, shutdown_bg);
        });

        // Stale session task is skipped without hitting the server.
        media_tx
            .send(MediaTask::Fetch {
                session_gen: 6,
                kind: EditionKind::Gm,
                offline: false,
                url: "/media/thumb-v1/stale.webp".to_string(),
                fallback_url: None,
            })
            .unwrap();
        // Current session task fetches and caches bytes.
        media_tx
            .send(MediaTask::Fetch {
                session_gen: 7,
                kind: EditionKind::Gm,
                offline: false,
                url: "/media/thumb-v1/abc.webp".to_string(),
                fallback_url: None,
            })
            .unwrap();
        media_tx.send(MediaTask::Shutdown).unwrap();
        t.join().unwrap();
        server.join().unwrap();

        let sh = shared.lock().unwrap();
        assert!(sh.media_bytes.contains_key("/media/thumb-v1/abc.webp"));
        assert!(!sh.media_bytes.contains_key("/media/thumb-v1/stale.webp"));
    }

    #[test]
    fn media_loop_falls_back_to_full_src_when_small_src_fails_or_returns_invalid_bytes() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let png_bytes: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
            0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let body = png_bytes.to_vec();
        let server = std::thread::spawn(move || {
            for _ in 0..6 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).expect("read");
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                if req.contains("GET /media/thumb-v1/err500.webp ") {
                    stream
                        .write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                } else if req.contains("GET /media/thumb-v1/badbytes.webp ") {
                    let html = b"<html>error</html>";
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        html.len()
                    );
                    stream.write_all(hdr.as_bytes()).unwrap();
                    stream.write_all(html).unwrap();
                } else if req.contains("GET /media/thumb-v1/truncated.webp ") {
                    // Valid RIFF/WEBP signature prefix but truncated/corrupt WebP payload.
                    let corrupt_webp = b"RIFF\x14\x00\x00\x00WEBPVP8 \x08\x00\x00\x00badbytes";
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/webp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        corrupt_webp.len()
                    );
                    stream.write_all(hdr.as_bytes()).unwrap();
                    stream.write_all(corrupt_webp).unwrap();
                } else if req.contains("GET /media/full1.webp ")
                    || req.contains("GET /media/full2.webp ")
                    || req.contains("GET /media/full3.webp ")
                {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(hdr.as_bytes()).unwrap();
                    stream.write_all(&body).unwrap();
                } else {
                    panic!("unexpected media request: {req}");
                }
            }
        });

        let transport = AndroidHttpTransport::with_persist_hook(
            &format!("http://127.0.0.1:{port}"),
            "UA".to_string(),
            None,
            Some("goodmorning_session=test".to_string()),
            false,
            Arc::new(|_, _| {}),
        );
        let shared = Arc::new(Mutex::new(WorkerShared {
            session_gen: 1,
            ..WorkerShared::default()
        }));
        let (media_tx, media_rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let app = rune::App::new(crate::build_android_spec());
        let app_handle = app.handle();
        let shared_bg = shared.clone();
        let shutdown_bg = shutdown.clone();
        let t = std::thread::spawn(move || {
            run_media_loop(media_rx, transport, app_handle, shared_bg, shutdown_bg);
        });

        media_tx
            .send(MediaTask::Fetch {
                session_gen: 1,
                kind: EditionKind::Gm,
                offline: false,
                url: "/media/thumb-v1/err500.webp".to_string(),
                fallback_url: Some("/media/full1.webp".to_string()),
            })
            .unwrap();
        media_tx
            .send(MediaTask::Fetch {
                session_gen: 1,
                kind: EditionKind::Gm,
                offline: false,
                url: "/media/thumb-v1/badbytes.webp".to_string(),
                fallback_url: Some("/media/full2.webp".to_string()),
            })
            .unwrap();
        media_tx
            .send(MediaTask::Fetch {
                session_gen: 1,
                kind: EditionKind::Gm,
                offline: false,
                url: "/media/thumb-v1/truncated.webp".to_string(),
                fallback_url: Some("/media/full3.webp".to_string()),
            })
            .unwrap();
        media_tx.send(MediaTask::Shutdown).unwrap();
        t.join().unwrap();
        server.join().unwrap();

        {
            let sh = shared.lock().unwrap();
            assert!(sh.media_bytes.contains_key("/media/full1.webp"));
            assert!(sh.media_bytes.contains_key("/media/full2.webp"));
            assert!(sh.media_bytes.contains_key("/media/full3.webp"));
            assert!(!sh.media_bytes.contains_key("/media/thumb-v1/err500.webp"));
            assert!(!sh.media_bytes.contains_key("/media/thumb-v1/badbytes.webp"));
            assert!(
                !sh.media_bytes
                    .contains_key("/media/thumb-v1/truncated.webp")
            );
            assert!(sh.media_failed.contains(&(
                1,
                EditionKind::Gm,
                false,
                "/media/thumb-v1/err500.webp".to_string()
            )));
            assert!(sh.media_failed.contains(&(
                1,
                EditionKind::Gm,
                false,
                "/media/thumb-v1/badbytes.webp".to_string()
            )));
            assert!(sh.media_failed.contains(&(
                1,
                EditionKind::Gm,
                false,
                "/media/thumb-v1/truncated.webp".to_string()
            )));
        }

        // Clearing failures for Gm online clears Gm online entries without touching Gn.
        shared.lock().unwrap().media_failed.insert((
            1,
            EditionKind::Gn,
            false,
            "/media/thumb-v1/keep.webp".to_string(),
        ));
        clear_briefing_media_failures(&shared, EditionKind::Gm, false);
        let sh = shared.lock().unwrap();
        assert!(
            !sh.media_failed
                .iter()
                .any(|(_, k, off, _)| *k == EditionKind::Gm && !*off)
        );
        assert!(sh.media_failed.contains(&(
            1,
            EditionKind::Gn,
            false,
            "/media/thumb-v1/keep.webp".to_string()
        )));
    }

    #[test]
    fn poll_active_briefings_refreshes_full_preview_when_image_revision_changes() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let job_id = "0123456789abcdef0123456789abcdef";
        let server = std::thread::spawn(move || {
            let mut seen_paths = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).expect("read");
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let first_line = req.lines().next().unwrap_or_default().to_string();
                let path = first_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                seen_paths.push(path.clone());
                let body = if path.contains("after=1") {
                    serde_json::json!({
                        "schema_version": 1,
                        "date": "2026-10-13",
                        "kind": "gm",
                        "revision": "rev-2",
                        "image_revision": "100:200",
                        "resolved": 1,
                        "planned": 2,
                        "lang": "en",
                        "greeting": "Good morning",
                        "changes": [],
                        "job": { "id": job_id, "state": "running" }
                    })
                } else if path.contains("after=-1") {
                    serde_json::json!({
                        "schema_version": 1,
                        "date": "2026-10-13",
                        "kind": "gm",
                        "revision": "rev-2",
                        "image_revision": "100:200",
                        "resolved": 1,
                        "planned": 2,
                        "lang": "en",
                        "greeting": "Good morning",
                        "changes": [],
                        "sections": [
                            {
                                "index": 0,
                                "number": 1,
                                "id": "sec-news",
                                "type": "news",
                                "title": "News",
                                "title_base": "News",
                                "layout_hint": "column",
                                "blocks": [
                                    {
                                        "type": "news",
                                        "category": "AI",
                                        "stories": [
                                            {
                                                "headline": "Fresh thumb",
                                                "summary": "Summary",
                                                "image": {
                                                    "src": "/media/fresh.webp",
                                                    "small_src": "/media/thumb-v1/fresh.webp"
                                                }
                                            }
                                        ]
                                    }
                                ]
                            }
                        ],
                        "job": { "id": job_id, "state": "running" }
                    })
                } else {
                    panic!("unexpected preview path: {path}");
                };
                let body_str = body.to_string();
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body_str.len()
                );
                stream.write_all(hdr.as_bytes()).unwrap();
                stream.write_all(body_str.as_bytes()).unwrap();
            }
            seen_paths
        });

        let transport = AndroidHttpTransport::with_persist_hook(
            &format!("http://127.0.0.1:{port}"),
            "UA".to_string(),
            None,
            Some("goodmorning_session=test".to_string()),
            false,
            Arc::new(|_, _| {}),
        );
        let client = GoodMorningClient::new(transport);
        let initial_preview: PreviewResponse = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "date": "2026-10-13",
            "kind": "gm",
            "revision": "rev-1",
            "image_revision": null,
            "resolved": 1,
            "planned": 2,
            "lang": "en",
            "greeting": "Good morning",
            "sections": [
                {
                    "index": 0,
                    "number": 1,
                    "id": "sec-news",
                    "type": "news",
                    "title": "News",
                    "title_base": "News",
                    "layout_hint": "column",
                    "blocks": [
                        {
                            "type": "news",
                            "category": "AI",
                            "stories": [
                                {
                                    "headline": "Fresh thumb",
                                    "summary": "Summary",
                                    "image": null
                                }
                            ]
                        }
                    ]
                }
            ],
            "job": { "id": job_id, "state": "running" }
        }))
        .expect("initial preview");

        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        shared.lock().unwrap().briefing_polls.insert(
            EditionKind::Gm,
            ActiveBriefingPoll::Preview {
                job_id: job_id.to_string(),
                kind: EditionKind::Gm,
                date: "2026-10-13".to_string(),
                held: Some(Box::new(initial_preview)),
                consecutive_errors: 0,
                next_poll_at: None,
            },
        );
        let app = rune::App::new(crate::build_android_spec());
        let handle = app.handle();

        poll_active_briefings(&client, &handle, &shared);

        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(
            seen[0].contains("after=1"),
            "first poll should be incremental: {seen:?}"
        );
        assert!(
            seen[1].contains("after=-1"),
            "second poll should be full refresh: {seen:?}"
        );

        let sh = shared.lock().unwrap();
        let Some(ActiveBriefingPoll::Preview {
            held: Some(held), ..
        }) = sh.briefing_polls.get(&EditionKind::Gm)
        else {
            panic!("expected active preview poll");
        };
        assert_eq!(held.image_revision.as_deref(), Some("100:200"));
        let targets = collect_briefing_media_targets(held.resolved_sections());
        assert_eq!(
            targets,
            vec![BriefingMediaTarget {
                primary: "/media/thumb-v1/fresh.webp".to_string(),
                fallback: Some("/media/fresh.webp".to_string()),
            }]
        );
    }

    #[test]
    fn queue_briefing_media_evicts_errored_handle_and_enqueues_fallback() {
        let mut state = GoodMorningAppState::new(
            AppRoute::Morning,
            gm_core::appearance::Appearance::default(),
            gm_core::appearance::Locale::En,
        );
        let reg = gm_ui::assets::AssetRegistry::load(Arc::new(|| {}), "");
        let corrupt: Arc<[u8]> =
            Arc::from(b"RIFF\x14\x00\x00\x00WEBPVP8 \x08\x00\x00\x00badbytes".to_vec());
        let bad_img = reg.cache.load_scaled(Arc::clone(&corrupt), 180.0, 2.0);
        let _ = bad_img.wait();
        assert!(bad_img.error().is_some());
        state.assets = Some(reg);

        let edition: gm_core::briefing::EditionResponse =
            serde_json::from_value(serde_json::json!({
                "schema_version": 1,
                "date": "2026-10-13",
                "today": "2026-10-13",
                "kind": "gm",
                "state": "ready",
                "missing": false,
                "initialized": true,
                "can_generate": true,
                "can_regenerate": true,
                "lang": "en",
                "greeting": "Good morning",
                "sections": [
                    {
                        "index": 0,
                        "number": 1,
                        "id": "sec-news",
                        "type": "news",
                        "title": "News",
                        "title_base": "News",
                        "layout_hint": "column",
                        "blocks": [
                            {
                                "type": "news",
                                "category": "AI",
                                "stories": [
                                    {
                                        "headline": "Corrupt thumb",
                                        "summary": "Summary",
                                        "image": {
                                            "src": "/media/full-ok.webp",
                                            "small_src": "/media/thumb-v1/corrupt.webp"
                                        }
                                    }
                                ]
                            }
                        ]
                    }
                ]
            }))
            .expect("edition");
        state.apply_edition(edition);
        state
            .morning
            .loaded_media
            .insert("/media/thumb-v1/corrupt.webp".to_string(), bad_img);

        let (media_tx, media_rx) = mpsc::channel();
        let shared = Arc::new(Mutex::new(WorkerShared {
            session_gen: 2,
            media_tx: Some(media_tx),
            ..WorkerShared::default()
        }));
        shared
            .lock()
            .unwrap()
            .media_bytes
            .insert("/media/thumb-v1/corrupt.webp".to_string(), corrupt);

        queue_briefing_media_after_apply(&mut state, &shared, EditionKind::Gm, false);

        assert!(
            !state
                .morning
                .loaded_media
                .contains_key("/media/thumb-v1/corrupt.webp")
        );
        {
            let sh = shared.lock().unwrap();
            assert!(!sh.media_bytes.contains_key("/media/thumb-v1/corrupt.webp"));
            assert!(sh.media_failed.contains(&(
                2,
                EditionKind::Gm,
                false,
                "/media/thumb-v1/corrupt.webp".to_string()
            )));
        }
        match media_rx
            .try_recv()
            .expect("fallback fetch must be enqueued")
        {
            MediaTask::Fetch {
                url, fallback_url, ..
            } => {
                assert_eq!(url, "/media/full-ok.webp");
                assert_eq!(fallback_url, None);
            }
            MediaTask::Shutdown => panic!("unexpected shutdown"),
        }
    }

    fn make_chat_test_harness(
        origin: &str,
    ) -> (
        GoodMorningClient<AndroidHttpTransport>,
        AppHandle<GoodMorningAppState>,
        rune::Runtime<GoodMorningAppState>,
        Arc<Mutex<WorkerShared>>,
        Sender<WorkerMsg>,
        Receiver<WorkerMsg>,
    ) {
        let spec = rune::AppSpec::new(
            "ChatTest",
            (390.0, 844.0),
            || GoodMorningAppState::new(AppRoute::Chat, Appearance::default(), Locale::En),
            |_, _| rune::el(),
        );
        let app = rune::App::new(spec);
        let handle = app.handle();
        let rt = app.headless_runtime((390.0, 844.0), rune::Env::default());
        let transport = AndroidHttpTransport::with_persist_hook(
            origin,
            "UA".to_string(),
            None,
            Some("goodmorning_session=test".to_string()),
            false,
            Arc::new(|_, _| {}),
        );
        let client = GoodMorningClient::new(transport);
        let shared = Arc::new(Mutex::new(WorkerShared::default()));
        let (tx, rx) = mpsc::channel();
        (client, handle, rt, shared, tx, rx)
    }

    fn serve_http_sequence(
        listener: std::net::TcpListener,
        responses: Vec<(&'static str, &'static str, String)>,
    ) -> std::thread::JoinHandle<Vec<String>> {
        use std::io::{ErrorKind, Read, Write};
        listener
            .set_nonblocking(true)
            .expect("set mock listener nonblocking");
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (expected, status, body) in responses {
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(err) if err.kind() == ErrorKind::WouldBlock => {
                            assert!(
                                Instant::now() < deadline,
                                "timed out waiting for mock HTTP request matching {expected:?} (already saw: {seen:?})"
                            );
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(err) => panic!("mock HTTP accept failed: {err}"),
                    }
                };
                stream
                    .set_nonblocking(false)
                    .expect("set accepted stream blocking");
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("set mock stream read timeout");
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).expect("read");
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let first_line = req.lines().next().unwrap_or_default().to_string();
                assert!(
                    first_line.contains(expected),
                    "expected request matching {expected:?}, got: {first_line}"
                );
                seen.push(first_line);
                let hdr = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(hdr.as_bytes()).unwrap();
                stream.write_all(body.as_bytes()).unwrap();
            }
            seen
        })
    }

    #[test]
    fn queued_new_chat_polls_queue_then_transitions_to_detail() {
        use std::net::TcpListener;

        let chat_id = "a".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let post_body = serde_json::json!({
            "chat": chat_id,
            "queued": true,
            "position": 2,
            "depth": 3
        })
        .to_string();
        let queue_still_in = serde_json::json!({
            "queue": [{ "work": "chat", "position": 1, "chat": chat_id }],
            "depth": 2,
            "active": true
        })
        .to_string();
        let queue_dispatched = serde_json::json!({
            "queue": [],
            "depth": 0,
            "active": true
        })
        .to_string();
        let detail_ready = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "idle",
            "messages": [{ "id": "m1", "role": "assistant", "text": "Hello back!" }]
        })
        .to_string();
        let activity_empty = serde_json::json!({ "activity": [] }).to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                ("POST /api/chats ", "202 Accepted", post_body),
                ("GET /api/queue ", "200 OK", queue_still_in),
                ("GET /api/queue ", "200 OK", queue_dispatched),
                ("GET /api/chats/", "200 OK", detail_ready),
                ("GET /api/activity ", "200 OK", activity_empty),
            ],
        );

        let (client, handle, mut rt, shared, tx, rx) = make_chat_test_harness(&origin);
        dispatch_chat_action(
            &client,
            &handle,
            &shared,
            &tx,
            ChatAction::SendMessage {
                chat_id: None,
                text: "Hi!".to_string(),
                attachment_ids: Vec::new(),
            },
        );
        rt.frame(0.0);
        assert_eq!(
            rt.state.chat.active_chat_id.as_deref(),
            Some(chat_id.as_str())
        );
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Queued {
                position: 2,
                depth: 3,
            }
        );
        {
            let sh = shared.lock().unwrap();
            assert_eq!(sh.active_chat_id.as_deref(), Some(chat_id.as_str()));
            let poll = sh.chat_poll.as_ref().expect("chat_poll must be armed");
            assert!(poll.queued);
            assert_eq!(poll.chat_id, chat_id);
        }

        // Poll 1: still queued -> updates position/depth via GET /api/queue without hitting GET /api/chats/<id>.
        poll_chat(&client, &handle, &shared, &tx, &chat_id);
        rt.frame(0.1);
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Queued {
                position: 1,
                depth: 2,
            }
        );
        assert!(rt.state.chat.error_banner.is_none());

        // Poll 2: left queue -> clears queued flag, fetches GET /api/chats/<id>, applies messages, clears chat_poll, emits PollActivity.
        poll_chat(&client, &handle, &shared, &tx, &chat_id);
        rt.frame(0.2);
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Idle
        );
        assert!(
            rt.state
                .chat
                .detail
                .as_ref()
                .is_some_and(|d| d.messages.len() == 1)
        );
        assert!(shared.lock().unwrap().chat_poll.is_none());
        let mut saw_poll_activity = false;
        while let Ok(msg) = rx.try_recv() {
            if matches!(msg, WorkerMsg::PollActivity) {
                saw_poll_activity = true;
                fetch_activity(&client, &handle, &shared, true);
            }
        }
        assert!(saw_poll_activity, "settled idle must trigger PollActivity");

        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 5);
    }

    #[test]
    fn fetch_chat_detail_404_while_queued_restores_queue_state_without_error() {
        use std::net::TcpListener;

        let chat_id = "b".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let queue_body = serde_json::json!({
            "queue": [{ "work": "chat", "position": 2, "chat": chat_id }],
            "depth": 4,
            "active": true
        })
        .to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                (
                    "GET /api/chats/",
                    "404 Not Found",
                    r#"{"error":"Edition or request unavailable"}"#.to_string(),
                ),
                ("GET /api/queue ", "200 OK", queue_body),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        shared.lock().unwrap().active_chat_id = Some(chat_id.clone());

        fetch_chat_detail(&client, &handle, &shared, &tx, &chat_id, None, true);
        rt.frame(0.0);

        assert_eq!(
            rt.state.chat.active_chat_id.as_deref(),
            Some(chat_id.as_str())
        );
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Queued {
                position: 2,
                depth: 4,
            }
        );
        assert!(
            rt.state.chat.error_banner.is_none(),
            "404 while queued must not surface an error banner"
        );
        let sh = shared.lock().unwrap();
        assert_eq!(
            sh.chat_poll.as_ref().map(|p| (&p.chat_id, p.queued)),
            Some((&chat_id, true))
        );

        server.join().unwrap();
    }

    #[test]
    fn fetch_chat_detail_404_when_absent_from_queue_resets_chat_with_unavailable_banner() {
        use std::net::TcpListener;

        let chat_id = "c".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let server = serve_http_sequence(
            listener,
            vec![
                (
                    "GET /api/chats/",
                    "404 Not Found",
                    r#"{"error":"Edition or request unavailable"}"#.to_string(),
                ),
                (
                    "GET /api/queue ",
                    "200 OK",
                    r#"{"queue":[],"depth":0,"active":false}"#.to_string(),
                ),
                (
                    "GET /api/chats/",
                    "404 Not Found",
                    r#"{"error":"Edition or request unavailable"}"#.to_string(),
                ),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        rt.state.chat.update_queued_position(&chat_id, 1, 1);
        {
            let mut sh = shared.lock().unwrap();
            sh.active_chat_id = Some(chat_id.clone());
            sh.chat_poll = Some(ActiveChatPoll {
                chat_id: chat_id.clone(),
                queued: false,
                dispatch_404_grace: 0,
                idle_recheck_grace: 0,
                consecutive_errors: 0,
                next_poll_at: None,
            });
        }

        fetch_chat_detail(&client, &handle, &shared, &tx, &chat_id, None, true);
        rt.frame(0.0);

        assert!(rt.state.chat.active_chat_id.is_none());
        assert!(!rt.state.chat.is_queued_for(&chat_id));
        assert_eq!(
            rt.state.chat.error_banner.as_deref(),
            Some("This conversation is no longer available. Start a new one.")
        );
        let sh = shared.lock().unwrap();
        assert!(sh.active_chat_id.is_none());
        assert!(sh.chat_poll.is_none());

        server.join().unwrap();
    }

    #[test]
    fn queued_form_and_permission_replies_and_reservation_false_detection() {
        use std::net::TcpListener;

        let chat_id = "d".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let form_202 = serde_json::json!({
            "chat": chat_id,
            "queued": true,
            "position": 1,
            "depth": 2
        })
        .to_string();
        let perm_202 = serde_json::json!({
            "chat": chat_id,
            "queued": true,
            "position": 3,
            "depth": 4
        })
        .to_string();
        let detail_with_form = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "idle",
            "reservation_required": false,
            "messages": [],
            "forms": [{
                "id": "form1",
                "title": "Pick one",
                "questions": []
            }]
        })
        .to_string();
        let queue_reply = serde_json::json!({
            "queue": [{ "work": "reply", "position": 2, "chat": chat_id }],
            "depth": 3,
            "active": true
        })
        .to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                ("POST /api/chats/", "202 Accepted", form_202),
                ("POST /api/chats/", "202 Accepted", perm_202),
                ("GET /api/chats/", "200 OK", detail_with_form),
                ("GET /api/queue ", "200 OK", queue_reply),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        shared.lock().unwrap().active_chat_id = Some(chat_id.clone());

        // 1. Queued form reply (202) arms queued polling and enters Queued state.
        dispatch_chat_action(
            &client,
            &handle,
            &shared,
            &tx,
            ChatAction::SubmitFormReply {
                chat_id: chat_id.clone(),
                request_id: "form1".to_string(),
                answers: std::collections::BTreeMap::from([(
                    "choice".to_string(),
                    serde_json::json!("a"),
                )]),
            },
        );
        rt.frame(0.0);
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Queued {
                position: 1,
                depth: 2,
            }
        );
        assert!(
            shared
                .lock()
                .unwrap()
                .chat_poll
                .as_ref()
                .is_some_and(|p| p.chat_id == chat_id && p.queued)
        );

        // 2. Queued permission reply (202) arms queued polling and updates position/depth.
        dispatch_chat_action(
            &client,
            &handle,
            &shared,
            &tx,
            ChatAction::SubmitPermissionReply {
                chat_id: chat_id.clone(),
                request_id: "perm1".to_string(),
                decision: gm_core::chat::PermissionDecision::Once,
            },
        );
        rt.frame(0.1);
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Queued {
                position: 3,
                depth: 4,
            }
        );

        // 3. Detail with reservation_required == false + queued reply hides pending form & enters Queued.
        shared.lock().unwrap().chat_poll = None;
        fetch_chat_detail(&client, &handle, &shared, &tx, &chat_id, None, true);
        rt.frame(0.2);
        assert!(
            rt.state
                .chat
                .detail
                .as_ref()
                .is_some_and(|d| d.forms.is_empty()),
            "pending form must be hidden when reply is already queued"
        );
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Queued {
                position: 2,
                depth: 3,
            }
        );
        assert!(
            shared
                .lock()
                .unwrap()
                .chat_poll
                .as_ref()
                .is_some_and(|p| p.chat_id == chat_id && p.queued)
        );

        server.join().unwrap();
    }

    #[test]
    fn post_dequeue_unchanged_idle_and_waiting_keep_polling_until_running() {
        use std::net::TcpListener;

        // 1. Existing Idle chat: unchanged Idle right after dequeue keeps turn_status busy,
        //    chat_poll alive, and does NOT emit PollActivity until a Running/settled response arrives.
        let chat_id = "e".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let idle_detail = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "idle",
            "messages": [{ "id": "m1", "role": "assistant", "text": "Old" }]
        })
        .to_string();
        let running_detail = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "running",
            "messages": [{ "id": "m1", "role": "assistant", "text": "Old" }]
        })
        .to_string();
        let settled_detail = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "idle",
            "messages": [
                { "id": "m1", "role": "assistant", "text": "Old" },
                { "id": "m2", "role": "assistant", "text": "New reply" }
            ]
        })
        .to_string();
        let queue_empty = serde_json::json!({
            "queue": [],
            "depth": 0,
            "active": true
        })
        .to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                ("GET /api/queue ", "200 OK", queue_empty.clone()),
                ("GET /api/chats/", "200 OK", idle_detail),
                ("GET /api/chats/", "200 OK", running_detail),
                ("GET /api/chats/", "200 OK", settled_detail),
            ],
        );

        let (client, handle, mut rt, shared, tx, rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        let baseline_detail: gm_core::chat::ChatDetailResponse =
            serde_json::from_value(serde_json::json!({
                "chat": chat_id,
                "mode": "secretary",
                "state": "idle",
                "messages": [{ "id": "m1", "role": "assistant", "text": "Old" }]
            }))
            .unwrap();
        rt.state.chat.set_detail(baseline_detail);
        rt.state.chat.update_queued_position(&chat_id, 1, 1);
        {
            let mut sh = shared.lock().unwrap();
            sh.active_chat_id = Some(chat_id.clone());
            sh.chat_poll = Some(ActiveChatPoll {
                chat_id: chat_id.clone(),
                queued: true,
                dispatch_404_grace: 0,
                idle_recheck_grace: 0,
                consecutive_errors: 0,
                next_poll_at: None,
            });
        }

        // Dequeue triggers GET /api/chats/<id> which returns unchanged Idle -> must stay busy & polling.
        poll_chat(&client, &handle, &shared, &tx, &chat_id);
        rt.frame(0.0);
        assert!(rt.state.chat.turn_status.is_busy());
        assert!(
            shared
                .lock()
                .unwrap()
                .chat_poll
                .as_ref()
                .is_some_and(|p| p.chat_id == chat_id && !p.queued),
            "chat_poll must stay alive while pending_dispatch keeps turn_status busy"
        );
        while let Ok(msg) = rx.try_recv() {
            assert!(
                !matches!(msg, WorkerMsg::PollActivity),
                "PollActivity must not fire while pending_dispatch is still busy"
            );
        }

        // Running response arrives -> clears pending_dispatch, keeps polling.
        poll_chat(&client, &handle, &shared, &tx, &chat_id);
        rt.frame(0.1);
        assert!(rt.state.chat.turn_status.is_busy());
        assert!(rt.state.chat.pending_dispatch.is_none());
        assert!(shared.lock().unwrap().chat_poll.is_some());

        // Settled Idle with new message -> clears chat_poll and emits PollActivity.
        poll_chat(&client, &handle, &shared, &tx, &chat_id);
        rt.frame(0.2);
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Idle
        );
        assert!(shared.lock().unwrap().chat_poll.is_none());
        let mut saw_poll_activity = false;
        while let Ok(msg) = rx.try_recv() {
            if matches!(msg, WorkerMsg::PollActivity) {
                saw_poll_activity = true;
            }
        }
        assert!(saw_poll_activity, "settled idle must emit PollActivity");
        server.join().unwrap();

        // 2. Queued reply: unchanged Waiting response right after dequeue stays busy,
        //    hides stale form, and keeps chat_poll alive.
        let reply_chat_id = "f".repeat(32);
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin2 = format!("http://{}", listener2.local_addr().unwrap());
        let waiting_detail = serde_json::json!({
            "chat": reply_chat_id,
            "mode": "secretary",
            "state": "waiting",
            "reservation_required": false,
            "messages": [],
            "forms": [{
                "id": "form_wait",
                "title": "Confirm",
                "questions": []
            }]
        })
        .to_string();
        let server2 = serve_http_sequence(
            listener2,
            vec![
                ("GET /api/queue ", "200 OK", queue_empty.clone()),
                ("GET /api/chats/", "200 OK", waiting_detail),
                ("GET /api/queue ", "200 OK", queue_empty),
            ],
        );

        let (client2, handle2, mut rt2, shared2, tx2, rx2) = make_chat_test_harness(&origin2);
        rt2.state.chat.select_chat(&reply_chat_id);
        let initial_waiting: gm_core::chat::ChatDetailResponse =
            serde_json::from_value(serde_json::json!({
                "chat": reply_chat_id,
                "mode": "secretary",
                "state": "waiting",
                "reservation_required": false,
                "messages": [],
                "forms": [{
                    "id": "form_wait",
                    "title": "Confirm",
                    "questions": []
                }]
            }))
            .unwrap();
        rt2.state.chat.set_detail(initial_waiting);
        rt2.state
            .chat
            .on_queued_reply_detected(&reply_chat_id, 1, 1);
        {
            let mut sh = shared2.lock().unwrap();
            sh.active_chat_id = Some(reply_chat_id.clone());
            sh.chat_poll = Some(ActiveChatPoll {
                chat_id: reply_chat_id.clone(),
                queued: true,
                dispatch_404_grace: 0,
                idle_recheck_grace: 0,
                consecutive_errors: 0,
                next_poll_at: None,
            });
        }

        poll_chat(&client2, &handle2, &shared2, &tx2, &reply_chat_id);
        rt2.frame(0.0);
        assert!(rt2.state.chat.turn_status.is_busy());
        assert!(
            rt2.state
                .chat
                .detail
                .as_ref()
                .is_some_and(|d| d.forms.is_empty()),
            "stale form must stay hidden while post-dequeue Waiting settles"
        );
        assert!(
            shared2
                .lock()
                .unwrap()
                .chat_poll
                .as_ref()
                .is_some_and(|p| p.chat_id == reply_chat_id && !p.queued),
            "chat_poll must stay alive while reply pending_dispatch keeps turn_status busy"
        );
        while let Ok(msg) = rx2.try_recv() {
            assert!(!matches!(msg, WorkerMsg::PollActivity));
        }

        server2.join().unwrap();
    }

    #[test]
    fn reload_404_pump_queue_dispatch_race_recovers_on_recheck() {
        use std::net::TcpListener;

        let chat_id = "1".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let detail_dispatched = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "running",
            "messages": [{ "id": "m1", "role": "user", "text": "Hello" }]
        })
        .to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                (
                    "GET /api/chats/",
                    "404 Not Found",
                    r#"{"error":"Not found yet"}"#.to_string(),
                ),
                (
                    "GET /api/queue ",
                    "200 OK",
                    r#"{"queue":[],"depth":0,"active":true}"#.to_string(),
                ),
                ("GET /api/chats/", "200 OK", detail_dispatched),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        shared.lock().unwrap().active_chat_id = Some(chat_id.clone());

        fetch_chat_detail(&client, &handle, &shared, &tx, &chat_id, None, false);
        rt.frame(0.0);

        assert_eq!(
            rt.state.chat.active_chat_id.as_deref(),
            Some(chat_id.as_str())
        );
        assert!(rt.state.chat.error_banner.is_none());
        assert!(rt.state.chat.turn_status.is_busy());
        assert!(
            rt.state
                .chat
                .detail
                .as_ref()
                .is_some_and(|d| d.messages.len() == 1)
        );
        assert_eq!(
            shared.lock().unwrap().active_chat_id.as_deref(),
            Some(chat_id.as_str())
        );

        server.join().unwrap();
    }

    #[test]
    fn reload_404_with_transient_queue_500_preserves_conversation_and_backs_off() {
        use std::net::TcpListener;

        let chat_id = "2".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let server = serve_http_sequence(
            listener,
            vec![
                (
                    "GET /api/chats/",
                    "404 Not Found",
                    r#"{"error":"Not found"}"#.to_string(),
                ),
                (
                    "GET /api/queue ",
                    "500 Internal Server Error",
                    r#"{"error":"Queue temporary failure"}"#.to_string(),
                ),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        shared.lock().unwrap().active_chat_id = Some(chat_id.clone());

        fetch_chat_detail(&client, &handle, &shared, &tx, &chat_id, None, false);
        rt.frame(0.0);

        assert_eq!(
            rt.state.chat.active_chat_id.as_deref(),
            Some(chat_id.as_str()),
            "transient /api/queue 500 must never call on_conversation_unavailable"
        );
        assert!(rt.state.chat.error_banner.is_none());
        let sh = shared.lock().unwrap();
        assert_eq!(sh.active_chat_id.as_deref(), Some(chat_id.as_str()));
        let poll = sh.chat_poll.as_ref().expect("chat_poll must be armed");
        assert_eq!(poll.chat_id, chat_id);
        assert!(!poll.queued);
        assert_eq!(poll.consecutive_errors, 1);
        assert!(poll.next_poll_at.is_some());

        server.join().unwrap();
    }

    #[test]
    fn reselect_idle_chat_with_queued_followup_restores_queued_and_arms_polling() {
        use std::net::TcpListener;

        let chat_id = "3".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let detail_idle = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "idle",
            "messages": [{ "id": "m1", "role": "assistant", "text": "Previous" }]
        })
        .to_string();
        let queue_followup = serde_json::json!({
            "queue": [{ "work": "chat", "position": 2, "chat": chat_id }],
            "depth": 3,
            "active": true
        })
        .to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                ("GET /api/chats/", "200 OK", detail_idle),
                ("GET /api/queue ", "200 OK", queue_followup),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);

        fetch_chat_detail(&client, &handle, &shared, &tx, &chat_id, None, false);
        rt.frame(0.0);

        assert_eq!(
            rt.state.chat.active_chat_id.as_deref(),
            Some(chat_id.as_str())
        );
        assert_eq!(
            rt.state.chat.turn_status,
            gm_chat::state::ChatTurnStatus::Queued {
                position: 2,
                depth: 3,
            }
        );
        assert!(
            shared
                .lock()
                .unwrap()
                .chat_poll
                .as_ref()
                .is_some_and(|p| p.chat_id == chat_id && p.queued),
            "reselecting an Idle chat with queued follow-up must arm queued polling"
        );

        server.join().unwrap();
    }

    #[test]
    fn poll_queued_chat_queue_endpoint_404_transitions_to_detail_fetch() {
        use std::net::TcpListener;

        let chat_id = "4".repeat(32);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let detail_running = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "running",
            "messages": [{ "id": "m1", "role": "user", "text": "Hi" }]
        })
        .to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                (
                    "GET /api/queue ",
                    "404 Not Found",
                    r#"{"error":"Not found"}"#.to_string(),
                ),
                ("GET /api/chats/", "200 OK", detail_running),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        rt.state.chat.update_queued_position(&chat_id, 1, 1);
        {
            let mut sh = shared.lock().unwrap();
            sh.active_chat_id = Some(chat_id.clone());
            sh.chat_poll = Some(ActiveChatPoll {
                chat_id: chat_id.clone(),
                queued: true,
                dispatch_404_grace: 2,
                idle_recheck_grace: 0,
                consecutive_errors: 2,
                next_poll_at: None,
            });
        }

        poll_chat(&client, &handle, &shared, &tx, &chat_id);
        rt.frame(0.0);

        assert!(rt.state.chat.turn_status.is_busy());
        assert!(!rt.state.chat.turn_status.is_queued());
        assert!(rt.state.chat.pending_dispatch.is_none());
        let sh = shared.lock().unwrap();
        let poll = sh.chat_poll.as_ref().expect("chat_poll must remain armed");
        assert_eq!(poll.chat_id, chat_id);
        assert!(!poll.queued);
        assert_eq!(poll.dispatch_404_grace, 0);
        assert_eq!(poll.consecutive_errors, 0);
        assert!(poll.next_poll_at.is_none());

        server.join().unwrap();
    }

    #[test]
    fn select_chat_404_reload_grace_updates_active_chat_id_so_background_retry_runs() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("addr").port();
        let origin = format!("http://127.0.0.1:{port}");
        let chat_id = "f1f2f3f4f5f60708090a0b0c0d0e0f10".to_string();

        let detail_running = serde_json::json!({
            "chat": chat_id,
            "mode": "secretary",
            "state": "running",
            "label": "Working",
            "forms": [],
            "permissions": [],
            "unread": false,
            "messages": [{ "id": "m1", "role": "user", "text": "Hi" }]
        })
        .to_string();

        let server = serve_http_sequence(
            listener,
            vec![
                // Initial SelectChat hits 404 while another request is mid-dispatch (active: true)
                (
                    "GET /api/chats/",
                    "404 Not Found",
                    r#"{"error":"Edition or request unavailable"}"#.to_string(),
                ),
                (
                    "GET /api/queue ",
                    "200 OK",
                    r#"{"queue":[],"depth":0,"active":true}"#.to_string(),
                ),
                // Immediate re-check also returns 404 -> arms reload grace AND updates active_chat_id
                (
                    "GET /api/chats/",
                    "404 Not Found",
                    r#"{"error":"Edition or request unavailable"}"#.to_string(),
                ),
                // Background RefreshChat retry succeeds now that active_chat_id matches!
                ("GET /api/chats/", "200 OK", detail_running),
            ],
        );

        let (client, handle, mut rt, shared, tx, _rx) = make_chat_test_harness(&origin);
        rt.state.chat.select_chat(&chat_id);
        // Deliberately leave shared.active_chat_id = None (exact SelectChat state).
        assert!(shared.lock().unwrap().active_chat_id.is_none());

        fetch_chat_detail(&client, &handle, &shared, &tx, &chat_id, None, false);
        rt.frame(0.0);
        {
            let sh = shared.lock().unwrap();
            assert_eq!(sh.active_chat_id.as_deref(), Some(chat_id.as_str()));
            let poll = sh
                .chat_poll
                .as_ref()
                .expect("reload grace must arm chat_poll");
            assert_eq!(poll.chat_id, chat_id);
            assert_eq!(poll.dispatch_404_grace, 2);
        }

        // Next background RefreshChat must NOT be dropped as stale.
        poll_chat(&client, &handle, &shared, &tx, &chat_id);
        rt.frame(0.0);
        assert!(rt.state.chat.turn_status.is_busy());
        assert_eq!(
            rt.state.chat.detail.as_ref().map(|d| d.messages.len()),
            Some(1)
        );

        server.join().unwrap();
    }
}
