//! `gm_android`: Native Android Rune host library (`libgoodmorning_android.so`).
//!
//! Exports `JNI_OnLoad` (delegating to `rune::__android::jni_on_load`) so GoodMorning's Android
//! `WebActivity` (subclassing `dev.rune.RuneActivity`) renders the full unified [`gm_app`]
//! interface natively over `SurfaceView` + `ANativeWindow`, while preserving 100% of GoodMorning's
//! Java home-screen widgets, background sync, notifications, reminders, and self-update flows.

pub mod config;
pub mod jni_bridge;
pub mod transport;
pub mod widgets;
pub mod worker;

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use gm_app::{ActiveOverlay, AppCommand, GoodMorningAppState, app_view};
use gm_core::appearance::{AppRoute, Appearance, Locale};
use gm_ui::assets::{self, AssetRegistry};
use rune::{App, AppHandle, AppSpec, Cx, El, Key, KeyEvent, Tx, Waker, el};

use crate::config::{
    DeepLinkTarget, app_files_dir, canonical_auth_path, load_temperature_unit, parse_deep_link,
    remove_legacy_auth_file,
};
#[cfg(debug_assertions)]
use crate::config::{is_loopback_origin, normalize_origin};
use crate::jni_bridge::take_in_memory_launch;
use crate::worker::{AndroidWorker, WorkerMsg};

const POLL_INTERVAL_SECS: f64 = 1.5;
const QUEUE_POLL_INTERVAL_SECS: f64 = 2.5;
const ACTIVITY_POLL_ACTIVE_SECS: f64 = 2.5;
const ACTIVITY_POLL_IDLE_SECS: f64 = 10.0;

struct RuntimeSlot {
    worker: Option<AndroidWorker>,
    handle: Option<AppHandle<GoodMorningAppState>>,
    last_poll_secs: f64,
    last_chat_poll_secs: f64,
    last_briefing_poll_secs: f64,
    last_activity_poll_secs: f64,
    last_light_system_bars: Option<bool>,
}

impl Default for RuntimeSlot {
    fn default() -> Self {
        Self {
            worker: None,
            handle: None,
            last_poll_secs: 0.0,
            last_chat_poll_secs: 0.0,
            last_briefing_poll_secs: 0.0,
            last_activity_poll_secs: 0.0,
            last_light_system_bars: None,
        }
    }
}

/// Returns whether Android system bars should use dark icons on a light canvas (`true` for Day
/// themes, `false` for Night themes where crisp white icons are needed).
pub fn light_system_bars_for_state(state: &GoodMorningAppState) -> bool {
    !state.effective_is_night()
}

fn sync_system_bars(state: &GoodMorningAppState) {
    let light = light_system_bars_for_state(state);
    let changed = {
        let mut slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        if slot.last_light_system_bars != Some(light) {
            slot.last_light_system_bars = Some(light);
            true
        } else {
            false
        }
    };
    if changed {
        jni_bridge::set_light_system_bars(light);
    }
}

static RUNTIME: OnceLock<Mutex<RuntimeSlot>> = OnceLock::new();

fn runtime_slot() -> &'static Mutex<RuntimeSlot> {
    RUNTIME.get_or_init(|| Mutex::new(RuntimeSlot::default()))
}

/// Renders [`gm_app::app_view`] inside Android's edge-to-edge safe area and soft keyboard inset.
pub fn android_view(state: &GoodMorningAppState, cx: &mut Cx<GoodMorningAppState>) -> El {
    sync_system_bars(state);
    let [top, right, bottom, left] = cx.safe_area();
    let bottom_pad = bottom.max(cx.keyboard_inset());
    let theme = state.resolved_theme();

    el().key("gm-android-safe-root")
        .instant_changes()
        .motion(rune::Spring::NONE)
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(theme.canvas)
        .pt(top)
        .pr(right)
        .pb(bottom_pad)
        .pl(left)
        .child(app_view(state, cx))
}

/// Handles Android system Back (mapped by `RuneActivity` to `Key::Escape`).
///
/// Consumes Back to dismiss active overlays, More drawers, Quick Chat, the briefing Sections
/// picker, the evening check-in, or inline About Me edits, or to return from a secondary route
/// back to Morning Briefing. Returns `false` when at the root screen so `RuneActivity` moves the
/// task to the background while preserving live app state.
pub fn android_on_key(state: &mut GoodMorningAppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Escape {
        return false;
    }
    if state.overlay != ActiveOverlay::None || state.phone_more_open || state.desktop_more_open {
        state.close_overlay();
        return true;
    }
    if state.is_quick_chat_open() {
        state.close_quick_chat();
        return true;
    }
    if state.is_section_picker_open() {
        match state.route {
            AppRoute::Morning => state.morning.section_picker_open = false,
            AppRoute::Evening => state.evening.section_picker_open = false,
            AppRoute::Offline(gm_core::appearance::EditionKind::Gm) => {
                state.offline_morning.section_picker_open = false;
            }
            AppRoute::Offline(gm_core::appearance::EditionKind::Gn) => {
                state.offline_evening.section_picker_open = false;
            }
            _ => {}
        }
        return true;
    }
    if state.is_checkin_modal_visible() {
        state.close_checkin_modal();
        return true;
    }
    if state.about_me.active_edit.is_some() {
        state.about_me.cancel_edit();
        return true;
    }
    if !state.has_blocking_overlay() && state.route != AppRoute::Morning {
        tx.color_motion(rune::Spring::NONE);
        state.navigate(AppRoute::Morning);
        return true;
    }
    false
}

/// Computes the next idle wake duration required for active background work (location search
/// debounce, busy chat turn, briefing generation/queue poll, or offline reconnect backoff) and
/// registers it via `tx.wake_after(...)` so Rune wakes even when idle with reduced-motion enabled.
///
/// Returns `None` without scheduling a timer when the activity is backgrounded (`!host_visible`)
/// or completely idle so Android battery usage stays at 0 wakes/sec.
pub fn schedule_idle_wake(
    state: &GoodMorningAppState,
    has_active_briefing_poll: bool,
    offline_retry_in: Option<Duration>,
    tx: &mut Tx,
) -> Option<Duration> {
    let chat_active = !state.has_blocking_overlay()
        && !state.is_offline_route()
        && state.chat.turn_status.is_busy();
    schedule_idle_wake_with_chat(
        state,
        chat_active,
        true,
        has_active_briefing_poll,
        offline_retry_in,
        tx,
    )
}

fn schedule_idle_wake_with_chat(
    state: &GoodMorningAppState,
    chat_poll_active: bool,
    chat_poll_due: bool,
    has_active_briefing_poll: bool,
    offline_retry_in: Option<Duration>,
    tx: &mut Tx,
) -> Option<Duration> {
    if !state.host_visible {
        return None;
    }
    let mut next: Option<Duration> = None;
    let mut consider = |d: Duration| {
        let clamped = d.max(Duration::from_millis(50));
        next = Some(match next {
            Some(cur) => cur.min(clamped),
            None => clamped,
        });
    };

    if state.location.debounce_remaining_ms > 0 {
        consider(Duration::from_millis(
            u64::from(state.location.debounce_remaining_ms).min(150),
        ));
    }
    if chat_poll_active && chat_poll_due {
        let interval_ms = if state.chat.turn_status.is_queued() {
            (QUEUE_POLL_INTERVAL_SECS * 1000.0) as u64
        } else {
            (POLL_INTERVAL_SECS * 1000.0) as u64
        };
        consider(Duration::from_millis(interval_ms));
    }
    if has_active_briefing_poll {
        consider(Duration::from_millis((POLL_INTERVAL_SECS * 1000.0) as u64));
    }
    if !state.is_offline_route() && !state.is_unauthorized() {
        if state.activity.total_active() > 0 {
            consider(Duration::from_millis(2500));
        } else if state.bootstrap.is_some() {
            consider(Duration::from_secs(10));
        }
    }
    if let Some(d) = offline_retry_in {
        consider(d);
    }

    if let Some(d) = next {
        tx.wake_after(d);
    }
    next
}

/// Handles Android lifecycle visibility changes (`App::on_visibility`), pausing the desk APNG
/// animation and stopping background poll wakes whenever the activity goes offscreen.
pub fn android_on_visibility(state: &mut GoodMorningAppState, visible: bool, tx: &mut Tx) {
    let was_visible = state.host_visible;
    state.host_visible = visible;
    state.sync_desk_animation(state.effective_reduced_motion());
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    if was_visible && !visible {
        if state.route == AppRoute::Chat || state.is_quick_chat_open() {
            state.mark_chat_away(now_secs);
            let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
            if let Some(worker) = slot.worker.as_ref() {
                worker.mark_chat_away(now_secs);
            }
        }
        return;
    }
    if !was_visible && visible {
        let reset_chat = if state.route == AppRoute::Chat || state.is_quick_chat_open() {
            state.maybe_reset_idle_chat_on_enter(now_secs)
        } else {
            false
        };
        let (chat_poll_active, chat_due, has_briefing_poll, offline_retry_in) = {
            let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
            if let Some(worker) = slot.worker.as_ref() {
                if reset_chat {
                    worker.clear_active_chat_after_idle_reset();
                } else if state.route == AppRoute::Chat || state.is_quick_chat_open() {
                    worker.clear_chat_away();
                }
            }
            if !state.is_offline_route()
                && !state.is_unauthorized()
                && state.bootstrap.is_some()
                && let Some(worker) = slot.worker.as_ref()
            {
                let _ = worker.try_request_activity_poll(true);
            }
            let chat_blocked = state.has_blocking_overlay() || state.is_offline_route();
            let has_worker_chat_poll = state.chat.active_chat_id.as_deref().is_some_and(|cid| {
                slot.worker
                    .as_ref()
                    .is_some_and(|w| w.has_pending_chat_poll(cid))
            });
            let chat_active = !chat_blocked
                && state.chat.active_chat_id.is_some()
                && (state.chat.turn_status.is_busy() || has_worker_chat_poll);
            let chat_due = slot
                .worker
                .as_ref()
                .is_none_or(AndroidWorker::is_chat_poll_due);
            let has_briefing = slot
                .worker
                .as_ref()
                .is_some_and(AndroidWorker::has_due_briefing_poll);
            let offline_in = slot.worker.as_ref().and_then(|w| {
                let chat_backoff = if !chat_active || chat_due {
                    None
                } else {
                    w.next_chat_poll_in()
                };
                let briefing_backoff = if has_briefing {
                    None
                } else {
                    w.next_briefing_poll_in()
                };
                [
                    w.next_offline_retry_in(),
                    w.next_post_link_poll_in(),
                    chat_backoff,
                    briefing_backoff,
                ]
                .into_iter()
                .flatten()
                .min()
            });
            (chat_active, chat_due, has_briefing, offline_in)
        };
        let _ = schedule_idle_wake_with_chat(
            state,
            chat_poll_active,
            chat_due,
            has_briefing_poll,
            offline_retry_in,
            tx,
        );
    }
}

fn android_setup(state: &mut GoodMorningAppState, waker: Waker) {
    state.assets = Some(AssetRegistry::load(waker, ""));

    let files_dir = app_files_dir();
    // Clean up any legacy plaintext auth file from earlier builds.
    remove_legacy_auth_file(files_dir.as_deref());

    let staged = take_in_memory_launch().unwrap_or_default();
    let temp_unit = load_temperature_unit(files_dir.as_deref());
    state.set_temperature_unit(temp_unit, false);
    state.settings.is_android_host = true;
    state.set_device_id(staged.launch.device_id.clone());
    state.settings.push_enabled = staged.notifications_enabled;
    state.settings.confirmed_push_enabled = staged.notifications_enabled;

    let initial_target = staged
        .launch
        .initial_url
        .as_deref()
        .and_then(parse_deep_link);
    let initial_route = match &initial_target {
        Some(DeepLinkTarget::Route(r)) => *r,
        Some(DeepLinkTarget::Edition { kind, .. }) => match kind {
            gm_core::appearance::EditionKind::Gm => AppRoute::Morning,
            gm_core::appearance::EditionKind::Gn => AppRoute::Evening,
        },
        Some(DeepLinkTarget::Chat { .. }) => AppRoute::Chat,
        Some(DeepLinkTarget::LinkPhone { .. }) => AppRoute::Morning,
        Some(DeepLinkTarget::Initialize) => AppRoute::Initialize,
        None => AppRoute::Morning,
    };
    if initial_route != state.route {
        state.route = initial_route;
    }
    if let Some(DeepLinkTarget::Chat { ref chat_id }) = initial_target {
        state.chat.select_chat(chat_id);
    }
    if let Some(DeepLinkTarget::LinkPhone { ref code }) = initial_target {
        state.open_phone_link_code(code);
    }
    sync_system_bars(state);

    let mut slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(handle) = slot.handle.clone() {
        let worker = AndroidWorker::spawn(staged.launch, staged.auth, handle);
        worker.send(WorkerMsg::BootstrapInitial {
            route: initial_route,
            initial_target,
        });
        slot.worker = Some(worker);
    }
}

fn android_poll(state: &mut GoodMorningAppState, now_secs: f64, tx: &mut Tx) -> bool {
    sync_system_bars(state);
    state.sync_desk_animation(state.effective_reduced_motion());
    let mut changed = false;

    if state.overlay == ActiveOverlay::Location && state.location.sync_query_from_edit() {
        changed = true;
    }

    let visible = state.host_visible;
    let (
        dt_ms,
        chat_poll_active,
        chat_due,
        should_poll_chat,
        should_poll_briefing,
        should_poll_activity,
        has_briefing_poll,
        offline_retry_in,
    ) = {
        let mut slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        let dt = if slot.last_poll_secs > 0.0 && now_secs >= slot.last_poll_secs {
            ((now_secs - slot.last_poll_secs) * 1000.0).min(1000.0) as u32
        } else {
            0
        };
        slot.last_poll_secs = now_secs;

        if !visible {
            (0, false, true, false, false, false, false, None)
        } else {
            let chat_blocked = state.has_blocking_overlay() || state.is_offline_route();
            let has_worker_chat_poll = state.chat.active_chat_id.as_deref().is_some_and(|cid| {
                slot.worker
                    .as_ref()
                    .is_some_and(|w| w.has_pending_chat_poll(cid))
            });
            let chat_active = !chat_blocked
                && state.chat.active_chat_id.is_some()
                && (state.chat.turn_status.is_busy() || has_worker_chat_poll);
            let chat_due = slot
                .worker
                .as_ref()
                .is_none_or(AndroidWorker::is_chat_poll_due);
            let chat_interval = if state.chat.turn_status.is_queued() {
                QUEUE_POLL_INTERVAL_SECS
            } else {
                POLL_INTERVAL_SECS
            };
            let poll_chat = if chat_active
                && chat_due
                && now_secs - slot.last_chat_poll_secs >= chat_interval
            {
                slot.last_chat_poll_secs = now_secs;
                true
            } else {
                false
            };

            let has_briefing = slot
                .worker
                .as_ref()
                .is_some_and(AndroidWorker::has_due_briefing_poll);
            let poll_briefing =
                if has_briefing && now_secs - slot.last_briefing_poll_secs >= POLL_INTERVAL_SECS {
                    slot.last_briefing_poll_secs = now_secs;
                    true
                } else {
                    false
                };

            let activity_interval = if state.activity.total_active() > 0 {
                ACTIVITY_POLL_ACTIVE_SECS
            } else {
                ACTIVITY_POLL_IDLE_SECS
            };
            let activity_eligible = !state.is_offline_route()
                && !state.is_unauthorized()
                && (state.activity.total_active() > 0 || state.bootstrap.is_some())
                && slot
                    .worker
                    .as_ref()
                    .is_some_and(AndroidWorker::is_activity_poll_due);
            let poll_activity = if activity_eligible
                && now_secs - slot.last_activity_poll_secs >= activity_interval
            {
                slot.last_activity_poll_secs = now_secs;
                true
            } else {
                false
            };

            let offline_in = slot.worker.as_ref().and_then(|w| {
                let _ = w.check_offline_retry_due();
                let _ = w.check_post_link_poll_due();
                let chat_backoff = if !chat_active || chat_due {
                    None
                } else {
                    w.next_chat_poll_in()
                };
                let briefing_backoff = if has_briefing {
                    None
                } else {
                    w.next_briefing_poll_in()
                };
                [
                    w.next_offline_retry_in(),
                    w.next_post_link_poll_in(),
                    chat_backoff,
                    briefing_backoff,
                ]
                .into_iter()
                .flatten()
                .min()
            });

            (
                dt,
                chat_active,
                chat_due,
                poll_chat,
                poll_briefing,
                poll_activity,
                has_briefing,
                offline_in,
            )
        }
    };

    if dt_ms > 0 && state.location.pending_debounce_query.is_some() {
        state.tick_location_debounce(dt_ms);
    }

    if should_poll_chat && let Some(chat_id) = state.chat.active_chat_id.clone() {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(worker) = slot.worker.as_ref() {
            let _ = worker.try_request_chat_poll(chat_id);
        }
    }

    if should_poll_briefing {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(worker) = slot.worker.as_ref() {
            let _ = worker.try_request_briefing_poll();
        }
    }

    if should_poll_activity {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(worker) = slot.worker.as_ref() {
            let _ = worker.try_request_activity_poll(false);
        }
    }

    let commands = state.drain_commands();
    if !commands.is_empty() {
        changed = true;
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        let base_url = slot
            .worker
            .as_ref()
            .map(AndroidWorker::base_url)
            .unwrap_or_else(|| config::DEFAULT_SERVER_URL.to_string());

        for cmd in commands {
            match cmd {
                AppCommand::OpenExternalUrl(url) => {
                    let _ = tx.open_url(&url);
                }
                AppCommand::OpenAuthRoute(route) => {
                    if let Some(path) = canonical_auth_path(&route) {
                        // Open dedicated in-app same-origin AuthWebActivity so the resulting
                        // session cookie is captured directly into Keystore + Rust memory.
                        jni_bridge::open_auth_web(&base_url, path);
                    } else if route == "/logout"
                        && let Some(worker) = slot.worker.as_ref()
                    {
                        worker.send(WorkerMsg::Command(AppCommand::SignOut));
                    }
                }
                other => {
                    if let Some(worker) = slot.worker.as_ref() {
                        worker.send(WorkerMsg::Command(other));
                    }
                }
            }
        }
    }

    let _ = schedule_idle_wake_with_chat(
        state,
        chat_poll_active,
        chat_due,
        has_briefing_poll,
        offline_retry_in,
        tx,
    );
    changed
}

fn android_on_open_url(_state: &mut GoodMorningAppState, url: &str, _tx: &mut Tx) {
    let Some(target) = parse_deep_link(url) else {
        return;
    };
    // Only accept a different loopback origin in debug builds; release builds stay pinned to the
    // configured server in `Server.get`.
    #[cfg(debug_assertions)]
    let candidate_origin = normalize_origin(url);
    let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(worker) = slot.worker.as_ref() {
        #[cfg(debug_assertions)]
        let server_override = {
            let current = worker.base_url();
            candidate_origin.filter(|orig| orig != &current && is_loopback_origin(orig))
        };
        #[cfg(not(debug_assertions))]
        let server_override: Option<String> = None;
        worker.send(WorkerMsg::DeepLink {
            server_override,
            target,
        });
    }
}

/// Called via JNI (`GmBridge.nativeOnAuthComplete`) when `AuthWebActivity` finishes sign-in or
/// password update and delivers the fresh session cookie in memory.
pub fn on_auth_complete(session_cookie: String) {
    let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(worker) = slot.worker.as_ref() {
        worker.send(WorkerMsg::AuthComplete { session_cookie });
    }
}

/// Called via JNI (`GmBridge.nativeOnResumed`) on `WebActivity.onResume`.
pub fn on_activity_resumed(notifications_enabled: bool, device_id: Option<String>) {
    let (handle, worker_present) = {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(worker) = slot.worker.as_ref() {
            worker.send(WorkerMsg::RetryBootstrapIfOffline);
            (slot.handle.clone(), true)
        } else {
            (slot.handle.clone(), false)
        }
    };
    if worker_present && let Some(handle) = handle {
        handle.update_if(move |s, _| {
            let prev_dev = s.settings.device_id.clone();
            let next_dev = device_id.filter(|d| !d.trim().is_empty());
            let changed = s.settings.push_enabled != notifications_enabled
                || s.settings.confirmed_push_enabled != notifications_enabled
                || prev_dev != next_dev;
            s.settings.push_enabled = notifications_enabled;
            s.settings.confirmed_push_enabled = notifications_enabled;
            s.settings.push_pending = false;
            if prev_dev != next_dev {
                s.set_device_id(next_dev);
            }
            changed
        });
    }
}

const MAX_THUMBNAIL_DECODE_BYTES: usize = 12 * 1024 * 1024;

fn is_image_attachment(mime: Option<&str>, bytes: &[u8]) -> bool {
    if mime.is_some_and(|m| m.trim().to_ascii_lowercase().starts_with("image/")) {
        return true;
    }
    bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF8")
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

/// Stages a picked attachment (with optional decoded thumbnail) onto `state.chat` and dispatches
/// `WorkerMsg::UploadAttachment` using the exact `active_chat_id` observed at staging time.
fn stage_attachment_with_preview_and_dispatch(
    state: &mut GoodMorningAppState,
    upload_id: String,
    filename: String,
    mime: Option<String>,
    bytes: Vec<u8>,
    preview: Option<rune::Image>,
    worker_tx: &std::sync::mpsc::Sender<WorkerMsg>,
) {
    let size = bytes.len() as u64;
    let origin_chat_id = state.chat.active_chat_id.clone();
    state
        .chat
        .stage_upload(upload_id.clone(), filename.clone(), size, mime, preview);
    if worker_tx
        .send(WorkerMsg::UploadAttachment {
            origin_chat_id: origin_chat_id.clone(),
            upload_id: upload_id.clone(),
            filename,
            bytes,
        })
        .is_err()
    {
        let msg = gm_app::tr_or(
            state.locale,
            "Could not start the upload. Try again.",
            "无法开始上传，请再试一次。",
        );
        state
            .chat
            .on_upload_failed(origin_chat_id.as_deref(), &upload_id, msg);
    }
}

/// Stages a picked attachment onto `state.chat` and dispatches `WorkerMsg::UploadAttachment`
/// using the exact `active_chat_id` observed on the UI thread at staging time.
#[cfg(test)]
fn stage_attachment_and_dispatch(
    state: &mut GoodMorningAppState,
    upload_id: String,
    filename: String,
    mime: Option<String>,
    bytes: Vec<u8>,
    worker_tx: &std::sync::mpsc::Sender<WorkerMsg>,
) {
    stage_attachment_with_preview_and_dispatch(
        state, upload_id, filename, mime, bytes, None, worker_tx,
    );
}

/// Called via JNI (`GmBridge.nativeOnAttachmentPicked`) after the user picks a file in Android's
/// `ACTION_OPEN_DOCUMENT` picker.
pub fn on_attachment_picked(filename: String, mime: Option<String>, bytes: Vec<u8>) {
    let upload_id = gm_chat::state::generate_page_token();
    let (handle, upload_tx) = {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        let Some(handle) = slot.handle.clone() else {
            return;
        };
        let Some(worker) = slot.worker.as_ref() else {
            return;
        };
        (handle, worker.upload_sender())
    };
    let mut pending = Some((upload_id, filename, mime, bytes));

    handle.update_if(move |s, _| {
        let Some((upload_id, filename, mime, bytes)) = pending.take() else {
            return false;
        };
        let preview = if is_image_attachment(mime.as_deref(), &bytes)
            && bytes.len() <= MAX_THUMBNAIL_DECODE_BYTES
        {
            s.assets.as_ref().map(|reg| {
                reg.cache
                    .load_scaled(std::sync::Arc::<[u8]>::from(bytes.as_slice()), 64.0, 2.0)
            })
        } else {
            None
        };
        stage_attachment_with_preview_and_dispatch(
            s, upload_id, filename, mime, bytes, preview, &upload_tx,
        );
        true
    });
}

/// Surfaces an attachment read/size error in the chat error banner without mutating any
/// concurrent in-flight message send (`sending` / `in_flight_send_chat`).
fn apply_attachment_failure(
    state: &mut GoodMorningAppState,
    filename: &str,
    error_code: Option<&str>,
) {
    let msg = match error_code {
        Some("too_large") => gm_app::tr_or(
            state.locale,
            "Files must be 50 MB or smaller.",
            "文件大小不能超过 50 MB。",
        ),
        _ if !filename.trim().is_empty() => match state.locale {
            Locale::ZhCn => format!("没能读取“{}”。请重新添加一次。", filename.trim()),
            Locale::En => format!(
                "Couldn't read \"{}\". Try attaching it again.",
                filename.trim()
            ),
        },
        _ => gm_app::tr_or(
            state.locale,
            "Could not read the selected file. Try again.",
            "无法读取所选文件，请再试一次。",
        ),
    };
    state.chat.error_banner = Some(msg);
}

/// Called via JNI (`GmBridge.nativeOnAttachmentFailed`) when Android rejects or cannot read a
/// picked attachment (e.g. `too_large` or `unreadable`).
pub fn on_attachment_failed(filename: String, error_code: Option<String>) {
    let handle = {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        let Some(handle) = slot.handle.clone() else {
            return;
        };
        handle
    };
    handle.update_if(move |s, _| {
        apply_attachment_failure(s, &filename, error_code.as_deref());
        true
    });
}

/// Called via JNI (`GmBridge.nativeOnAvatarPicked`) after the user picks an avatar image in
/// Android's `ACTION_OPEN_DOCUMENT` picker.
pub fn on_avatar_picked(variant_raw: String, bytes: Vec<u8>, error_code: Option<String>) {
    let (handle, worker_tx) = {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        let Some(handle) = slot.handle.clone() else {
            return;
        };
        let Some(worker) = slot.worker.as_ref() else {
            return;
        };
        (handle, worker.sender())
    };
    let Some(variant) = gm_core::secondary::AvatarUploadVariant::from_str_code(&variant_raw) else {
        return;
    };
    match error_code.as_deref() {
        Some("too_large") => {
            handle.update_if(|s, _| {
                let msg = gm_app::tr(s.locale, "Avatar images must be 5 MB or smaller.");
                s.apply_avatar_failed(msg);
                true
            });
            return;
        }
        Some("unreadable") => {
            handle.update_if(|s, _| {
                let msg = gm_app::tr_or(
                    s.locale,
                    "Could not read the selected image. Try again.",
                    "无法读取所选图片，请再试一次。",
                );
                s.apply_avatar_failed(msg);
                true
            });
            return;
        }
        _ => {}
    }
    if bytes.is_empty() {
        handle.update_if(|s, _| {
            let msg = gm_app::tr_or(
                s.locale,
                "Could not read the selected image. Try again.",
                "无法读取所选图片，请再试一次。",
            );
            s.apply_avatar_failed(msg);
            true
        });
        return;
    }
    if bytes.len() > gm_core::secondary::MAX_AVATAR_UPLOAD_BYTES {
        handle.update_if(|s, _| {
            let msg = gm_app::tr(s.locale, "Avatar images must be 5 MB or smaller.");
            s.apply_avatar_failed(msg);
            true
        });
        return;
    }
    handle.update_if(|s, _| {
        s.mark_avatar_uploading();
        true
    });
    let _ = worker_tx.send(WorkerMsg::UploadAvatar { variant, bytes });
}

/// Builds the Android [`AppSpec`] with bundled WOFF2 fonts, safe-area wrapper, Back key handler,
/// and live HTTP command polling.
pub fn build_android_spec() -> AppSpec<GoodMorningAppState> {
    let mut spec = AppSpec::new(
        "GoodMorning",
        (390.0, 844.0),
        || GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En),
        android_view,
    );
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(android_setup);
    spec.poll = Some(android_poll);
    spec.on_key = Some(android_on_key);
    spec
}

/// Android native entry point invoked by `dev.rune.RuneActivity` via `JNI_OnLoad`.
pub fn start() {
    let app = App::new(build_android_spec())
        .on_open_url(android_on_open_url)
        .on_visibility(android_on_visibility);
    {
        let mut slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        slot.handle = Some(app.handle());
    }
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_chat::state::ChatTurnStatus;
    use rune::{Env, Mods, Runtime};

    #[test]
    fn android_view_applies_safe_area_keyboard_inset_and_back_key_dismissal() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        state.open_settings();
        assert_eq!(state.overlay, ActiveOverlay::Settings);

        let mut rt = Runtime::new(
            state,
            android_view,
            (411.43, 914.29),
            Env::new(false, 2.625),
        );
        rt.set_safe_area([48.76, 0.0, 24.0, 0.0]);
        rt.set_keyboard_inset(0.0);
        rt.frame(0.0);
        rt.frame(0.5);

        // Verify touch tap at Settings Pixel segment switches style even with non-zero safe_area.
        let pixel_rect = rt
            .presented("settings-style-control-1")
            .expect("settings-style-control-1 must be presented inside safe_area")
            .0;
        let px = pixel_rect[0] + pixel_rect[2] * 0.5;
        let py = pixel_rect[1] + pixel_rect[3] * 0.5;
        rt.touch(1, rune::TouchPhase::Started, px, py, 1.0);
        rt.frame(1.016);
        rt.touch(1, rune::TouchPhase::Ended, px, py, 1.05);
        rt.frame(1.066);
        assert_eq!(
            rt.state.appearance.style,
            gm_core::appearance::StyleKind::Pixel,
            "touch tap on Pixel inside android_view safe_area must switch style (rect={pixel_rect:?}, phys=({:.0}, {:.0}))",
            px * 2.625,
            py * 2.625
        );

        rt.set_keyboard_inset(280.0);
        rt.frame(1.1);

        let mut tx = Tx::default();
        let consumed = android_on_key(
            &mut rt.state,
            &KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
            &mut tx,
        );
        assert!(consumed, "Escape must dismiss Settings overlay");
        assert_eq!(rt.state.overlay, ActiveOverlay::None);

        // Back puts the evening check-in away before it leaves the page.
        rt.state.navigate(AppRoute::Evening);
        rt.state.evening.checkin_thanks = Some(1);
        let consumed_checkin = android_on_key(
            &mut rt.state,
            &KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
            &mut tx,
        );
        assert!(consumed_checkin && !rt.state.is_checkin_modal_visible());
        assert_eq!(rt.state.route, AppRoute::Evening);

        rt.state.navigate(AppRoute::Schedule);
        let consumed_nav = android_on_key(
            &mut rt.state,
            &KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
            &mut tx,
        );
        assert!(consumed_nav, "Escape on Schedule must return to Morning");
        assert_eq!(rt.state.route, AppRoute::Morning);

        let consumed_root = android_on_key(
            &mut rt.state,
            &KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
            &mut tx,
        );
        assert!(
            !consumed_root,
            "Escape on root Morning screen must delegate to Android"
        );
    }

    #[test]
    fn idle_wake_schedules_for_busy_chat_briefing_debounce_and_offline() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        let mut tx = Tx::default();
        assert_eq!(schedule_idle_wake(&state, false, None, &mut tx), None);

        state.chat.turn_status = ChatTurnStatus::Running { label: None };
        assert_eq!(
            schedule_idle_wake(&state, false, None, &mut tx),
            Some(Duration::from_millis(1500))
        );

        state.chat.turn_status = ChatTurnStatus::Idle;
        assert_eq!(
            schedule_idle_wake(&state, true, None, &mut tx),
            Some(Duration::from_millis(1500))
        );

        assert_eq!(
            schedule_idle_wake(&state, false, Some(Duration::from_secs(3)), &mut tx),
            Some(Duration::from_secs(3))
        );

        state.location.debounce_remaining_ms = 120;
        assert_eq!(
            schedule_idle_wake(&state, true, Some(Duration::from_secs(3)), &mut tx),
            Some(Duration::from_millis(120))
        );

        // Backgrounding suppresses all idle wake timers and pauses desk animation.
        android_on_visibility(&mut state, false, &mut tx);
        assert!(!state.host_visible);
        assert!(!state.should_play_desk_animation(false));
        assert_eq!(
            schedule_idle_wake(&state, true, Some(Duration::from_secs(3)), &mut tx),
            None
        );

        // Returning to foreground restores visibility and desk animation playback.
        android_on_visibility(&mut state, true, &mut tx);
        assert!(state.host_visible);
        assert!(state.should_play_desk_animation(false));
        assert_eq!(
            schedule_idle_wake(&state, false, None, &mut tx),
            Some(Duration::from_millis(120))
        );
    }

    #[test]
    fn android_poll_returns_false_when_idle_and_pauses_when_backgrounded() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        let _ = state.drain_commands();
        let mut tx = Tx::default();

        assert!(
            !android_poll(&mut state, 1.0, &mut tx),
            "idle android_poll must return false"
        );
        assert!(
            !android_poll(&mut state, 2.5, &mut tx),
            "subsequent idle android_poll must return false"
        );

        android_on_visibility(&mut state, false, &mut tx);
        assert!(
            !android_poll(&mut state, 5.0, &mut tx),
            "backgrounded android_poll must return false"
        );
        assert!(!state.should_play_desk_animation(false));
    }

    #[test]
    fn activity_refresh_wakes_while_visible_and_pauses_when_backgrounded_offline_or_signed_out() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        let mut tx = Tx::default();

        // Active activity schedules 2.5s wake while visible and online.
        state.apply_activity(gm_core::secondary::ActivityResponse {
            activity: vec![gm_core::secondary::ActivityItem {
                mode: "gm".to_string(),
                state: "working".to_string(),
                url: "/d/2026-10-13/gm".to_string(),
            }],
        });
        assert_eq!(
            schedule_idle_wake(&state, false, None, &mut tx),
            Some(Duration::from_millis(2500))
        );

        // Backgrounding pauses activity wake immediately.
        android_on_visibility(&mut state, false, &mut tx);
        assert_eq!(schedule_idle_wake(&state, false, None, &mut tx), None);

        // Foregrounding restores the 2.5s active wake.
        android_on_visibility(&mut state, true, &mut tx);
        assert_eq!(
            schedule_idle_wake(&state, false, None, &mut tx),
            Some(Duration::from_millis(2500))
        );

        // Offline route pauses activity wake completely.
        state.navigate(AppRoute::Offline(gm_core::appearance::EditionKind::Gm));
        assert_eq!(schedule_idle_wake(&state, false, None, &mut tx), None);

        // Returning online with bootstrap loaded and idle activity schedules 10s periodic wake.
        state.navigate(AppRoute::Morning);
        state.apply_activity(gm_core::secondary::ActivityResponse::default());
        let bs: gm_core::bootstrap::BootstrapResponse = serde_json::from_str(include_str!(
            "../../gm_core/tests/fixtures/bootstrap_gm.json"
        ))
        .expect("bootstrap_gm.json");
        state.apply_bootstrap(bs);
        assert_eq!(
            schedule_idle_wake(&state, false, None, &mut tx),
            Some(Duration::from_secs(10))
        );

        // Unauthorized (401) stops activity wake completely.
        state.apply_api_error(&gm_core::client::ApiError::Unauthorized);
        assert_eq!(schedule_idle_wake(&state, false, None, &mut tx), None);
    }

    #[test]
    fn system_bars_switch_to_white_icons_on_night_themes() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        assert!(
            light_system_bars_for_state(&state),
            "Morning Day theme should use dark status-bar icons (light=true)"
        );
        state.navigate(AppRoute::Evening);
        assert!(
            !light_system_bars_for_state(&state),
            "Evening Night theme should use white status-bar icons (light=false)"
        );
    }

    #[test]
    fn stage_attachment_captures_active_chat_id_atomically_for_worker() {
        let mut state = GoodMorningAppState::new(AppRoute::Chat, Appearance::default(), Locale::En);
        let chat_id = "b".repeat(32);
        state.chat.select_chat(&chat_id);

        let (tx, rx) = std::sync::mpsc::channel();
        stage_attachment_and_dispatch(
            &mut state,
            "upload-1".to_string(),
            "photo.png".to_string(),
            Some("image/png".to_string()),
            vec![1, 2, 3, 4],
            &tx,
        );

        let msg = rx
            .try_recv()
            .expect("UploadAttachment must be dispatched from UI closure");
        match msg {
            WorkerMsg::UploadAttachment {
                origin_chat_id,
                upload_id,
                filename,
                bytes,
            } => {
                assert_eq!(origin_chat_id.as_deref(), Some(chat_id.as_str()));
                assert_eq!(upload_id, "upload-1");
                assert_eq!(filename, "photo.png");
                assert_eq!(bytes, vec![1, 2, 3, 4]);
            }
            other => panic!("unexpected WorkerMsg: {other:?}"),
        }
        assert!(
            state
                .chat
                .pending_attachments
                .iter()
                .any(|a| a.id == "upload-1"),
            "attachment must be staged on chat state"
        );
    }

    #[test]
    fn stage_attachment_marks_failed_when_upload_channel_closed() {
        let mut state = GoodMorningAppState::new(AppRoute::Chat, Appearance::default(), Locale::En);
        let chat_id = "d".repeat(32);
        state.chat.select_chat(&chat_id);

        let (tx, rx) = std::sync::mpsc::channel();
        drop(rx);
        stage_attachment_and_dispatch(
            &mut state,
            "upload-closed".to_string(),
            "photo.png".to_string(),
            Some("image/png".to_string()),
            vec![1, 2, 3, 4],
            &tx,
        );

        let att = state
            .chat
            .pending_attachments
            .iter()
            .find(|a| a.id == "upload-closed")
            .expect("attachment stays visible in Failed state");
        assert!(matches!(
            att.state,
            gm_chat::state::AttachmentUploadState::Failed(_)
        ));
        assert!(state.chat.error_banner.is_some());
    }

    #[test]
    fn attachment_failure_sets_error_banner_without_unlocking_inflight_send() {
        let mut state = GoodMorningAppState::new(AppRoute::Chat, Appearance::default(), Locale::En);
        let chat_id = "c".repeat(32);
        state.chat.select_chat(&chat_id);
        state.chat.sending = true;

        apply_attachment_failure(&mut state, "video.mp4", Some("too_large"));

        assert_eq!(
            state.chat.error_banner.as_deref(),
            Some("Files must be 50 MB or smaller.")
        );
        assert!(
            state.chat.sending,
            "attachment error must not clear concurrent sending flag"
        );
    }

    #[test]
    fn back_key_closes_more_drawers_and_section_picker_before_checkin_or_nav() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Evening, Appearance::default(), Locale::En);
        let mut tx = Tx::default();
        let esc = KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        };

        // Phone More drawer closes before check-in or route navigation.
        state.evening.checkin_thanks = Some(1);
        state.phone_more_open = true;
        assert!(android_on_key(&mut state, &esc, &mut tx));
        assert!(!state.phone_more_open);
        assert_eq!(state.route, AppRoute::Evening);
        assert_eq!(state.evening.checkin_thanks, Some(1));

        // Desktop More drawer closes before check-in or route navigation.
        state.desktop_more_open = true;
        assert!(android_on_key(&mut state, &esc, &mut tx));
        assert!(!state.desktop_more_open);
        assert_eq!(state.route, AppRoute::Evening);
        assert_eq!(state.evening.checkin_thanks, Some(1));

        // Briefing Sections picker closes before check-in modal or route navigation.
        state.evening.section_picker_open = true;
        assert!(android_on_key(&mut state, &esc, &mut tx));
        assert!(!state.evening.section_picker_open);
        assert_eq!(state.route, AppRoute::Evening);
        assert_eq!(state.evening.checkin_thanks, Some(1));

        // Back key closes the now-visible check-in modal.
        assert!(android_on_key(&mut state, &esc, &mut tx));
        assert!(!state.is_checkin_modal_visible());
        assert_eq!(state.route, AppRoute::Evening);

        // Offline briefing Sections picker also closes before navigating back to Morning.
        state.navigate(AppRoute::Offline(gm_core::appearance::EditionKind::Gn));
        state.offline_evening.section_picker_open = true;
        assert!(android_on_key(&mut state, &esc, &mut tx));
        assert!(!state.offline_evening.section_picker_open);
        assert_eq!(
            state.route,
            AppRoute::Offline(gm_core::appearance::EditionKind::Gn)
        );
    }

    #[test]
    fn idle_wake_uses_queue_interval_and_respects_chat_backoff() {
        let mut state = GoodMorningAppState::new(AppRoute::Chat, Appearance::default(), Locale::En);
        let mut tx = Tx::default();

        state.chat.turn_status = ChatTurnStatus::Queued {
            position: 2,
            depth: 3,
        };
        assert_eq!(
            schedule_idle_wake_with_chat(&state, true, true, false, None, &mut tx),
            Some(Duration::from_millis(2500))
        );

        // When chat polling is backed off, wake at the backoff deadline instead of 2.5s.
        assert_eq!(
            schedule_idle_wake_with_chat(
                &state,
                true,
                false,
                false,
                Some(Duration::from_secs(10)),
                &mut tx
            ),
            Some(Duration::from_secs(10))
        );

        // Reload retry while UI is still Idle wakes at the chat interval once due.
        state.chat.turn_status = ChatTurnStatus::Idle;
        assert_eq!(
            schedule_idle_wake_with_chat(&state, true, true, false, None, &mut tx),
            Some(Duration::from_millis(1500))
        );

        // Blocking overlays (Maintenance / Auth) stop chat wake scheduling even if turn_status is busy.
        state.chat.turn_status = ChatTurnStatus::Running { label: None };
        state.apply_api_error(&gm_core::client::ApiError::Maintenance {
            retry_after: Some(60),
            message: None,
        });
        assert_eq!(schedule_idle_wake(&state, false, None, &mut tx), None);
    }
}
