//! `gm_android`: Native Android Rune host library (`libgoodmorning_android.so`).
//!
//! Exports `JNI_OnLoad` via `rune::android_main!(start)` so GoodMorning's Android `WebActivity`
//! (subclassing `dev.rune.RuneActivity`) renders the full unified [`gm_app`] interface natively
//! over `SurfaceView` + `ANativeWindow`, while preserving 100% of GoodMorning's Java home-screen
//! widgets, background sync, notifications, reminders, and self-update flows.

pub mod config;
pub mod transport;
pub mod widgets;
pub mod worker;

use std::sync::{Mutex, OnceLock};

use gm_app::{ActiveOverlay, AppCommand, GoodMorningAppState, app_view};
use gm_core::appearance::{AppRoute, Appearance, Locale};
use gm_ui::assets::{self, AssetRegistry};
use rune::{App, AppHandle, AppSpec, Cx, El, Key, KeyEvent, Tx, Waker, el};

use crate::config::{
    DeepLinkTarget, app_files_dir, load_auth_config, load_launch_config, load_temperature_unit,
    normalize_origin, parse_deep_link,
};
use crate::worker::{AndroidWorker, WorkerMsg};

struct RuntimeSlot {
    worker: Option<AndroidWorker>,
    handle: Option<AppHandle<GoodMorningAppState>>,
    last_poll_secs: f64,
    last_chat_poll_secs: f64,
}

impl Default for RuntimeSlot {
    fn default() -> Self {
        Self {
            worker: None,
            handle: None,
            last_poll_secs: 0.0,
            last_chat_poll_secs: 0.0,
        }
    }
}

static RUNTIME: OnceLock<Mutex<RuntimeSlot>> = OnceLock::new();

fn runtime_slot() -> &'static Mutex<RuntimeSlot> {
    RUNTIME.get_or_init(|| Mutex::new(RuntimeSlot::default()))
}

/// Renders [`gm_app::app_view`] inside Android's edge-to-edge safe area and soft keyboard inset.
pub fn android_view(state: &GoodMorningAppState, cx: &mut Cx<GoodMorningAppState>) -> El {
    let [top, right, bottom, left] = cx.safe_area();
    let bottom_pad = bottom.max(cx.keyboard_inset());
    let theme = state.resolved_theme();

    el().key("gm-android-safe-root")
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
/// Consumes Back to dismiss active overlays, Quick Chat, or inline About Me edits, or to return
/// from a secondary route back to Morning Briefing. Returns `false` when at the root screen so
/// `RuneActivity` moves the task to the background while preserving live app state.
pub fn android_on_key(state: &mut GoodMorningAppState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if ev.key != Key::Escape {
        return false;
    }
    if state.overlay != ActiveOverlay::None {
        state.close_overlay();
        return true;
    }
    if state.is_quick_chat_open() {
        state.close_quick_chat();
        return true;
    }
    if state.about_me.active_edit.is_some() {
        state.about_me.cancel_edit();
        return true;
    }
    if !state.has_blocking_overlay() && state.route != AppRoute::Morning {
        state.navigate(AppRoute::Morning);
        return true;
    }
    false
}

fn android_setup(state: &mut GoodMorningAppState, waker: Waker) {
    state.assets = Some(AssetRegistry::load(waker, ""));

    let files_dir = app_files_dir();
    let launch = load_launch_config(files_dir.as_deref());
    let auth = load_auth_config(files_dir.as_deref());
    let temp_unit = load_temperature_unit(files_dir.as_deref());
    state.set_temperature_unit(temp_unit, false);

    let initial_target = launch.initial_url.as_deref().and_then(parse_deep_link);
    let initial_route = match &initial_target {
        Some(DeepLinkTarget::Route(r)) => *r,
        Some(DeepLinkTarget::Edition { kind, .. }) => match kind {
            gm_core::appearance::EditionKind::Gm => AppRoute::Morning,
            gm_core::appearance::EditionKind::Gn => AppRoute::Evening,
        },
        Some(DeepLinkTarget::Chat { .. }) => AppRoute::Chat,
        Some(DeepLinkTarget::Initialize) => AppRoute::Initialize,
        None => AppRoute::Morning,
    };
    if initial_route != state.route {
        state.route = initial_route;
    }
    if let Some(DeepLinkTarget::Chat { ref chat_id }) = initial_target {
        state.chat.select_chat(chat_id);
    }

    let mut slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(handle) = slot.handle.clone() {
        let worker = AndroidWorker::spawn(launch, auth, temp_unit, handle);
        worker.send(WorkerMsg::BootstrapInitial {
            route: initial_route,
            initial_target,
        });
        slot.worker = Some(worker);
    }
}

fn android_poll(state: &mut GoodMorningAppState, now_secs: f64, tx: &mut Tx) -> bool {
    let mut changed = false;

    let (dt_ms, should_poll_chat) = {
        let mut slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        let dt = if slot.last_poll_secs > 0.0 && now_secs >= slot.last_poll_secs {
            ((now_secs - slot.last_poll_secs) * 1000.0).min(1000.0) as u32
        } else {
            0
        };
        slot.last_poll_secs = now_secs;

        let poll_chat =
            if state.chat.turn_status.is_busy() && now_secs - slot.last_chat_poll_secs >= 1.5 {
                slot.last_chat_poll_secs = now_secs;
                true
            } else {
                false
            };
        (dt, poll_chat)
    };

    if dt_ms > 0 {
        state.tick_location_debounce(dt_ms);
    }

    if should_poll_chat && let Some(chat_id) = state.chat.active_chat_id.clone() {
        let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(worker) = slot.worker.as_ref() {
            worker.send(WorkerMsg::RefreshChat { chat_id });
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
                    let full = format!("{base_url}{route}");
                    let _ = tx.open_url(&full);
                }
                other => {
                    if let Some(worker) = slot.worker.as_ref() {
                        worker.send(WorkerMsg::Command(other));
                    }
                }
            }
        }
    }

    changed
}

fn android_on_open_url(_state: &mut GoodMorningAppState, url: &str, _tx: &mut Tx) {
    let Some(target) = parse_deep_link(url) else {
        return;
    };
    let server_override = normalize_origin(url);
    let slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(worker) = slot.worker.as_ref() {
        worker.send(WorkerMsg::DeepLink {
            server_override,
            target,
        });
    }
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
    let app = App::new(build_android_spec()).on_open_url(android_on_open_url);
    {
        let mut slot = runtime_slot().lock().unwrap_or_else(|p| p.into_inner());
        slot.handle = Some(app.handle());
    }
    app.run();
}

rune::android_main!(start);

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods, Runtime};

    #[test]
    fn android_view_applies_safe_area_keyboard_inset_and_back_key_dismissal() {
        let mut state =
            GoodMorningAppState::new(AppRoute::Morning, Appearance::default(), Locale::En);
        state.open_settings();
        assert_eq!(state.overlay, ActiveOverlay::Settings);

        let mut rt = Runtime::new(state, android_view, (411.0, 914.0), Env::new(false, 2.625));
        rt.set_safe_area([36.0, 0.0, 24.0, 0.0]);
        rt.set_keyboard_inset(280.0);
        rt.frame(0.0);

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
}
