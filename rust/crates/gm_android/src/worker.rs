//! Dedicated blocking HTTP worker thread driving [`GoodMorningClient`] and updating
//! [`GoodMorningAppState`] on Rune's UI thread via [`rune::AppHandle::update_if`].

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use gm_app::{AppCommand, GoodMorningAppState};
use gm_briefing::{BriefingAction, BriefingSource};
use gm_chat::ChatAction;
use gm_core::appearance::{AppRoute, Appearance, EditionKind, Locale};
use gm_core::briefing::BriefingRegenerateRequest;
use gm_core::chat::{
    ChatMode, ChatSendRequest, ChatSettingClaimRequest, ChatStartRequest, FormReplyRequest,
};
use gm_core::client::{ApiError, GoodMorningClient};
use gm_core::format::TemperatureUnit;
use gm_core::schedule::ScheduleMode;
use gm_core::secondary::IdeaCloseRequest;
use rune::AppHandle;

use crate::config::{
    AuthConfig, DeepLinkTarget, LaunchConfig, app_files_dir, clear_auth_cookie,
    save_temperature_unit,
};
use crate::transport::{AndroidHttpTransport, block_on_immediate};
use crate::widgets::{WidgetSnapshot, publish_widget_snapshot};

/// Messages sent from Rune's UI thread to the background HTTP worker thread.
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
}

/// Snapshot of lightweight UI metadata mirrored into the worker so it can resolve implicit dates
/// (`today`) and publish widget snapshots without locking the UI thread.
#[derive(Debug, Default)]
struct WorkerMeta {
    today: Option<String>,
    appearance: Appearance,
    locale: Locale,
    temp_unit: TemperatureUnit,
    secretary_name: Option<String>,
    chat_page_token: String,
    active_chat_id: Option<String>,
    loaded_chats: bool,
}

/// Handle to the single background HTTP worker owned by the Android runtime.
pub struct AndroidWorker {
    tx: Sender<WorkerMsg>,
    transport: AndroidHttpTransport,
}

impl AndroidWorker {
    /// Spawns the background HTTP worker thread and returns its command handle.
    pub fn spawn(
        launch: LaunchConfig,
        auth: AuthConfig,
        initial_temp_unit: TemperatureUnit,
        handle: AppHandle<GoodMorningAppState>,
    ) -> Self {
        let base_url = launch.normalized_server_url();
        let ua = launch.user_agent();
        let transport = AndroidHttpTransport::new(&base_url, ua, auth.app_token, auth.cookie);
        let worker_transport = transport.clone();

        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let meta = Arc::new(Mutex::new(WorkerMeta {
            temp_unit: initial_temp_unit,
            ..WorkerMeta::default()
        }));

        let _ = std::thread::Builder::new()
            .name("gm-android-http".to_string())
            .spawn(move || {
                run_worker_loop(rx, worker_transport, handle, meta);
            });

        Self { tx, transport }
    }

    pub fn send(&self, msg: WorkerMsg) {
        let _ = self.tx.send(msg);
    }

    pub fn base_url(&self) -> String {
        self.transport.base_url()
    }
}

fn run_worker_loop(
    rx: Receiver<WorkerMsg>,
    transport: AndroidHttpTransport,
    handle: AppHandle<GoodMorningAppState>,
    meta: Arc<Mutex<WorkerMeta>>,
) {
    let mut client = GoodMorningClient::new(transport);
    while let Ok(msg) = rx.recv() {
        match msg {
            WorkerMsg::BootstrapInitial {
                route,
                initial_target,
            } => {
                handle_bootstrap(&mut client, &handle, &meta, route.bootstrap_page(), true);
                match initial_target {
                    Some(DeepLinkTarget::Edition { date, kind }) => {
                        fetch_edition(&client, &handle, &meta, date, kind);
                    }
                    Some(DeepLinkTarget::Chat { chat_id }) => {
                        fetch_chat_list(&client, &handle, &meta, Some(&chat_id));
                    }
                    Some(DeepLinkTarget::Initialize) => {
                        fetch_chat_list(&client, &handle, &meta, None);
                    }
                    Some(DeepLinkTarget::Route(r)) => {
                        fetch_route_data(&client, &handle, &meta, r);
                    }
                    None => {
                        fetch_route_data(&client, &handle, &meta, route);
                    }
                }
            }
            WorkerMsg::DeepLink {
                server_override,
                target,
            } => {
                if let Some(origin) = server_override {
                    client.transport().set_base_url(&origin);
                    handle_bootstrap(&mut client, &handle, &meta, None, false);
                }
                match target {
                    DeepLinkTarget::Route(route) => {
                        handle.update_if(move |s, _| {
                            s.navigate(route);
                            // Drain commands generated by navigate so we don't double-fetch.
                            let _ = s.drain_commands();
                            true
                        });
                        fetch_route_data(&client, &handle, &meta, route);
                    }
                    DeepLinkTarget::Edition { date, kind } => {
                        let route = match kind {
                            EditionKind::Gm => AppRoute::Morning,
                            EditionKind::Gn => AppRoute::Evening,
                        };
                        handle.update_if(move |s, _| {
                            s.navigate(route);
                            let _ = s.drain_commands();
                            true
                        });
                        fetch_edition(&client, &handle, &meta, date, kind);
                    }
                    DeepLinkTarget::Chat { chat_id } => {
                        let cid = chat_id.clone();
                        handle.update_if(move |s, _| {
                            s.navigate(AppRoute::Chat);
                            s.chat.select_chat(&cid);
                            let _ = s.drain_commands();
                            true
                        });
                        fetch_chat_list(&client, &handle, &meta, Some(&chat_id));
                    }
                    DeepLinkTarget::Initialize => {
                        handle.update_if(move |s, _| {
                            s.start_initialize_chat();
                            let _ = s.drain_commands();
                            true
                        });
                        fetch_chat_list(&client, &handle, &meta, None);
                    }
                }
            }
            WorkerMsg::RefreshChat { chat_id } => {
                fetch_chat_detail(&client, &handle, &meta, &chat_id, None);
            }
            WorkerMsg::Command(cmd) => {
                dispatch_command(&mut client, &handle, &meta, cmd);
            }
        }
    }
}

fn report_global_error(handle: &AppHandle<GoodMorningAppState>, err: ApiError) {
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

fn push_widget_snapshot_from_meta(meta: &Arc<Mutex<WorkerMeta>>) {
    let snap = {
        let m = meta.lock().unwrap_or_else(|p| p.into_inner());
        WidgetSnapshot::new(
            m.appearance,
            m.locale,
            m.temp_unit,
            m.today.clone(),
            m.secretary_name.clone(),
        )
    };
    let _ = publish_widget_snapshot(&snap);
}

fn handle_bootstrap(
    client: &mut GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    meta: &Arc<Mutex<WorkerMeta>>,
    page: Option<&str>,
    notify_widgets: bool,
) {
    match block_on_immediate(client.bootstrap(page)) {
        Ok(resp) => {
            if !resp.csrf.trim().is_empty() {
                client.set_csrf(Some(resp.csrf.clone()));
            }
            {
                let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                m.today = resp.briefings.today.clone().or_else(|| resp.today.clone());
                m.appearance = resp.appearance.current();
                m.locale = resp.language;
                m.secretary_name = resp.secretary.name.clone();
            }
            let resp_clone = resp.clone();
            handle.update_if(move |s, _| {
                s.apply_bootstrap(resp_clone);
                true
            });
            if notify_widgets {
                push_widget_snapshot_from_meta(meta);
            }
        }
        Err(err) => {
            eprintln!("gm_android: bootstrap failed: {err}");
            report_global_error(handle, err);
        }
    }
}

fn fetch_route_data(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    meta: &Arc<Mutex<WorkerMeta>>,
    route: AppRoute,
) {
    match route {
        AppRoute::Morning => fetch_edition(client, handle, meta, None, EditionKind::Gm),
        AppRoute::Evening => fetch_edition(client, handle, meta, None, EditionKind::Gn),
        AppRoute::Offline(kind) => fetch_offline(client, handle, kind),
        AppRoute::Schedule => fetch_schedule(client, handle, ScheduleMode::Week, 0),
        AppRoute::Chat => fetch_chat_list(client, handle, meta, None),
        AppRoute::Letters => fetch_letters(client, handle, None),
        AppRoute::AboutMe => fetch_about_me(client, handle),
        AppRoute::Initialize => {}
    }
}

fn resolve_date(meta: &Arc<Mutex<WorkerMeta>>, explicit: Option<String>) -> Option<String> {
    if let Some(d) = explicit.filter(|s| !s.trim().is_empty()) {
        return Some(d);
    }
    meta.lock().unwrap_or_else(|p| p.into_inner()).today.clone()
}

fn fetch_edition(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    meta: &Arc<Mutex<WorkerMeta>>,
    date: Option<String>,
    kind: EditionKind,
) {
    let Some(date_str) = resolve_date(meta, date) else {
        return;
    };
    match block_on_immediate(client.edition(&date_str, kind)) {
        Ok(ed) => {
            handle.update_if(move |s, _| {
                s.apply_edition(ed);
                true
            });
        }
        Err(err) => {
            eprintln!("gm_android: edition({date_str}, {:?}) failed: {err}", kind);
            let msg = err.to_string();
            let is_global = matches!(
                err,
                ApiError::Unauthorized
                    | ApiError::PasswordChangeRequired
                    | ApiError::Maintenance { .. }
            );
            if is_global {
                report_global_error(handle, err);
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

fn fetch_offline(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    kind: EditionKind,
) {
    match block_on_immediate(client.offline_snapshot(kind)) {
        Ok(resp) => {
            handle.update_if(move |s, _| {
                s.apply_offline(resp);
                true
            });
        }
        Err(err) => {
            eprintln!("gm_android: offline({kind:?}) failed: {err}");
            report_global_error(handle, err);
        }
    }
}

fn fetch_schedule(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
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
            report_global_error(handle, err);
        }
    }
}

fn fetch_chat_list(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    meta: &Arc<Mutex<WorkerMeta>>,
    select_chat_id: Option<&str>,
) {
    match block_on_immediate(client.list_chats()) {
        Ok(list) => {
            let preferred_id = select_chat_id
                .map(str::to_string)
                .or_else(|| {
                    meta.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .active_chat_id
                        .clone()
                })
                .or_else(|| list.chats.first().map(|c| c.id.clone()));

            {
                let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                m.loaded_chats = true;
                if preferred_id.is_some() {
                    m.active_chat_id = preferred_id.clone();
                }
            }

            handle.update_if(move |s, _| {
                s.apply_chat_list(list);
                true
            });

            if let Some(cid) = preferred_id {
                fetch_chat_detail(client, handle, meta, &cid, None);
            }
        }
        Err(err) => {
            eprintln!("gm_android: list_chats failed: {err}");
            report_global_error(handle, err);
        }
    }
}

fn fetch_chat_detail(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    meta: &Arc<Mutex<WorkerMeta>>,
    chat_id: &str,
    limit: Option<u32>,
) {
    match block_on_immediate(client.get_chat(chat_id, limit)) {
        Ok(detail) => {
            {
                let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                m.active_chat_id = Some(detail.chat.clone());
            }
            let cid = detail.chat.clone();
            handle.update_if(move |s, _| {
                s.apply_chat_detail(detail);
                true
            });
            let _ = block_on_immediate(client.mark_chat_seen(&cid));
        }
        Err(err) => {
            eprintln!("gm_android: get_chat({chat_id}) failed: {err}");
            report_global_error(handle, err);
        }
    }
}

fn fetch_letters(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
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
            report_global_error(handle, err);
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
            report_global_error(handle, err);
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
    meta: &Arc<Mutex<WorkerMeta>>,
    cmd: AppCommand,
) {
    match cmd {
        AppCommand::Navigate(route) => {
            if route == AppRoute::Chat {
                let already_loaded = meta.lock().unwrap_or_else(|p| p.into_inner()).loaded_chats;
                if !already_loaded {
                    fetch_chat_list(client, handle, meta, None);
                }
            }
        }
        AppCommand::StartInitializeChat => {
            let req = ChatStartRequest {
                id: gm_chat::state::generate_page_token(),
                mode: ChatMode::Initialize,
                text: String::new(),
                attachments: Vec::new(),
                page: None,
            };
            match block_on_immediate(client.start_chat(&req)) {
                Ok(receipt) => {
                    let chat_id = receipt.chat.clone();
                    handle.update_if(move |s, _| {
                        s.chat.apply_send_receipt(&receipt);
                        true
                    });
                    if !chat_id.is_empty() {
                        fetch_chat_detail(client, handle, meta, &chat_id, None);
                    }
                }
                Err(err) => report_global_error(handle, err),
            }
        }
        AppCommand::OpenChat { chat_id } => {
            fetch_chat_list(client, handle, meta, Some(&chat_id));
        }
        AppCommand::FetchBootstrap { page } => {
            handle_bootstrap(client, handle, meta, page.as_deref(), true);
        }
        AppCommand::FetchEdition { date, kind } => {
            fetch_edition(client, handle, meta, date, kind);
        }
        AppCommand::FetchPreview { job_id, after } => {
            let after_i32 = after.map_or(-1, |n| n as i32);
            match block_on_immediate(client.preview(&job_id, after_i32)) {
                Ok(resp) => {
                    handle.update_if(move |s, _| {
                        s.apply_preview(resp);
                        true
                    });
                }
                Err(err) => report_global_error(handle, err),
            }
        }
        AppCommand::FetchOffline(kind) => {
            fetch_offline(client, handle, kind);
        }
        AppCommand::FetchSchedule { mode, offset } => {
            fetch_schedule(client, handle, mode, offset);
        }
        AppCommand::SubmitScheduleTick(req) => {
            let date = req.date.clone();
            let id = req.id.clone();
            match block_on_immediate(client.tick_schedule(&req)) {
                Ok(resp) => {
                    handle.update_if(move |s, _| {
                        s.apply_schedule_tick_confirmed(&resp);
                        true
                    });
                    push_widget_snapshot_from_meta(meta);
                }
                Err(ApiError::Conflict { .. }) => {
                    handle.update_if(move |s, _| {
                        s.apply_schedule_tick_conflict(&date, &id);
                        true
                    });
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, err);
                    handle.update_if(move |s, _| {
                        s.apply_schedule_tick_failed(&date, &id, Some(msg));
                        true
                    });
                }
            }
        }
        AppCommand::FetchLetters => fetch_letters(client, handle, None),
        AppCommand::FetchLetter { week } => fetch_letters(client, handle, Some(&week)),
        AppCommand::FetchAboutMe => fetch_about_me(client, handle),
        AppCommand::SaveAboutMe(req) => {
            let field = req.field.clone();
            match block_on_immediate(client.patch_about_me(&req)) {
                Ok(resp) => {
                    if resp.field == "secretary_name" {
                        let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                        let trimmed = resp.value.trim();
                        m.secretary_name = (!trimmed.is_empty()).then(|| trimmed.to_string());
                    }
                    handle.update_if(move |s, _| {
                        s.apply_about_me_saved(resp);
                        true
                    });
                    push_widget_snapshot_from_meta(meta);
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, err);
                    handle.update_if(move |s, _| {
                        s.apply_about_me_failed(&field, msg);
                        true
                    });
                }
            }
        }
        AppCommand::FetchActivity => match block_on_immediate(client.activity()) {
            Ok(resp) => {
                handle.update_if(move |s, _| {
                    s.apply_activity(resp);
                    true
                });
            }
            Err(err) => report_global_error(handle, err),
        },
        AppCommand::FetchQueue => match block_on_immediate(client.get_queue()) {
            Ok(resp) => {
                handle.update_if(move |s, _| {
                    s.apply_queue(resp);
                    true
                });
            }
            Err(err) => report_global_error(handle, err),
        },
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
                    report_global_error(handle, err);
                    handle.update_if(move |s, _| {
                        s.apply_location_search_error(msg);
                        true
                    });
                }
            }
        }
        AppCommand::SaveLocation(req) => match block_on_immediate(client.set_location(&req)) {
            Ok(resp) => {
                {
                    let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                    m.today = Some(resp.date.clone());
                }
                handle.update_if(move |s, _| {
                    s.apply_location_saved(resp);
                    true
                });
                push_widget_snapshot_from_meta(meta);
            }
            Err(err) => {
                let msg = err.to_string();
                report_global_error(handle, err);
                handle.update_if(move |s, _| {
                    s.apply_location_save_error(msg);
                    true
                });
            }
        },
        AppCommand::SaveAppearance(appearance) => {
            match block_on_immediate(client.set_color_schemes(&appearance)) {
                Ok(saved) => {
                    {
                        let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                        m.appearance = saved;
                    }
                    handle.update_if(move |s, _| {
                        s.apply_appearance_saved(saved);
                        true
                    });
                    push_widget_snapshot_from_meta(meta);
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, err);
                    handle.update_if(move |s, _| {
                        s.apply_appearance_failed(msg);
                        true
                    });
                }
            }
        }
        AppCommand::SaveLanguage(locale) => match block_on_immediate(client.set_language(locale)) {
            Ok(saved) => {
                {
                    let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                    m.locale = saved.language;
                }
                handle.update_if(move |s, _| {
                    s.apply_language_saved(saved.language);
                    true
                });
                push_widget_snapshot_from_meta(meta);
            }
            Err(err) => {
                let msg = err.to_string();
                report_global_error(handle, err);
                handle.update_if(move |s, _| {
                    s.apply_language_failed(msg);
                    true
                });
            }
        },
        AppCommand::SaveTemperatureUnit(unit) => {
            {
                let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                m.temp_unit = unit;
            }
            save_temperature_unit(app_files_dir().as_deref(), unit);
            push_widget_snapshot_from_meta(meta);
        }
        AppCommand::MarkReleaseSeen { version } => {
            if let Ok(resp) = block_on_immediate(client.acknowledge_release(&version)) {
                handle.update_if(move |s, _| {
                    s.apply_release_seen(resp);
                    true
                });
            }
        }
        AppCommand::SignOut => {
            client.transport().clear_cookies();
            clear_auth_cookie(app_files_dir().as_deref());
            handle.update_if(|s, _| {
                s.apply_api_error(&ApiError::Unauthorized);
                true
            });
        }
        AppCommand::TogglePushNotifications(enabled) => {
            // Native Android notifications are delivered via Java `SyncJob` / `Reminders`.
            handle.update_if(move |s, _| {
                s.apply_push_saved(enabled);
                true
            });
        }
        AppCommand::Briefing(action) => dispatch_briefing_action(client, handle, meta, action),
        AppCommand::Chat(action) => dispatch_chat_action(client, handle, meta, action),
        AppCommand::OpenExternalUrl(_) | AppCommand::OpenAuthRoute(_) => {}
    }
}

fn dispatch_briefing_action(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    meta: &Arc<Mutex<WorkerMeta>>,
    action: BriefingAction,
) {
    match action {
        BriefingAction::Generate { kind } => {
            if let Some(date) = resolve_date(meta, None) {
                match block_on_immediate(client.generate_briefing(&date, kind)) {
                    Ok(resp) => {
                        if let Some(job_id) = resp.job {
                            if let Ok(prev) = block_on_immediate(client.preview(&job_id, -1)) {
                                handle.update_if(move |s, _| {
                                    s.apply_preview(prev);
                                    true
                                });
                            }
                        } else {
                            fetch_edition(client, handle, meta, Some(date), kind);
                        }
                    }
                    Err(err) => report_global_error(handle, err),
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
                    if let Some(job_id) = resp.job
                        && let Ok(prev) = block_on_immediate(client.preview(&job_id, -1))
                    {
                        handle.update_if(move |s, _| {
                            s.apply_preview(prev);
                            true
                        });
                    }
                }
                Err(err) => report_global_error(handle, err),
            }
        }
        BriefingAction::Recover { job_id } => {
            let req_id = gm_chat::state::generate_page_token();
            if let Err(err) = block_on_immediate(client.recover_job(&job_id, &req_id)) {
                report_global_error(handle, err);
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
            if let Err(err) = block_on_immediate(client.reply_job_form(&job_id, &request_id, &req))
            {
                let msg = err.to_string();
                report_global_error(handle, err);
                handle.update_if(move |s, _| {
                    s.evening.on_checkin_failed(msg);
                    true
                });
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
            if let Err(err) = block_on_immediate(client.reply_job_form(&job_id, &request_id, &req))
            {
                let msg = err.to_string();
                report_global_error(handle, err);
                handle.update_if(move |s, _| {
                    s.morning.on_job_form_failed(&request_id, msg.clone());
                    s.evening.on_job_form_failed(&request_id, msg);
                    true
                });
            }
        }
        BriefingAction::SubmitPermissionReply {
            job_id,
            request_id,
            decision,
        } => {
            if let Err(err) =
                block_on_immediate(client.reply_job_permission(&job_id, &request_id, decision))
            {
                let msg = err.to_string();
                report_global_error(handle, err);
                handle.update_if(move |s, _| {
                    s.morning.on_permission_failed(&request_id, msg.clone());
                    s.evening.on_permission_failed(&request_id, msg);
                    true
                });
            }
        }
        BriefingAction::CloseIdea { entry_id, revision } => {
            let req = IdeaCloseRequest {
                id: entry_id.clone(),
                revision,
                closed: true,
                key: gm_chat::state::generate_page_token(),
            };
            if let Err(err) = block_on_immediate(client.close_idea(&req)) {
                let msg = err.to_string();
                report_global_error(handle, err);
                handle.update_if(move |s, _| {
                    s.morning.on_close_idea_failed(&entry_id, msg.clone());
                    s.evening.on_close_idea_failed(&entry_id, msg);
                    true
                });
            }
        }
        BriefingAction::SelectWeekDay { .. }
        | BriefingAction::Reload { .. }
        | BriefingAction::OpenExternalUrl(_)
        | BriefingAction::Navigate(_)
        | BriefingAction::OpenQuickChat { .. }
        | BriefingAction::ScrollToSection(_) => {}
    }
}

fn dispatch_chat_action(
    client: &GoodMorningClient<AndroidHttpTransport>,
    handle: &AppHandle<GoodMorningAppState>,
    meta: &Arc<Mutex<WorkerMeta>>,
    action: ChatAction,
) {
    match action {
        ChatAction::SelectChat(chat_id) => {
            fetch_chat_detail(client, handle, meta, &chat_id, None);
        }
        ChatAction::StartNewChat => {
            let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
            m.active_chat_id = None;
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
                    report_global_error(handle, err);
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
            let page_token = {
                let mut m = meta.lock().unwrap_or_else(|p| p.into_inner());
                if m.chat_page_token.is_empty() {
                    m.chat_page_token = gm_chat::state::generate_page_token();
                }
                m.chat_page_token.clone()
            };
            let msg_id = gm_chat::state::generate_page_token();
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
                    let cid = receipt.chat.clone();
                    handle.update_if(move |s, _| {
                        s.chat.apply_send_receipt(&receipt);
                        true
                    });
                    if !cid.is_empty() {
                        fetch_chat_detail(client, handle, meta, &cid, None);
                    }
                    push_widget_snapshot_from_meta(meta);
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, err);
                    handle.update_if(move |s, _| {
                        s.chat.on_send_failed(msg);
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
            let req = FormReplyRequest {
                answer: answers,
                page: None,
            };
            match block_on_immediate(client.reply_chat_form(&chat_id, &request_id, &req)) {
                Ok(_) => fetch_chat_detail(client, handle, meta, &chat_id, None),
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, err);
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
            match block_on_immediate(client.reply_chat_permission(&chat_id, &request_id, decision))
            {
                Ok(_) => fetch_chat_detail(client, handle, meta, &chat_id, None),
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, err);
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
                    fetch_chat_detail(client, handle, meta, &chat_id, None);
                    push_widget_snapshot_from_meta(meta);
                }
                Err(err) => {
                    let msg = err.to_string();
                    report_global_error(handle, err);
                    handle.update_if(move |s, _| {
                        s.chat.on_setting_claim_failed(&chat_id, seq, msg);
                        true
                    });
                }
            }
        }
        ChatAction::RequestFilePicker
        | ChatAction::RemoveAttachment(_)
        | ChatAction::OpenExternalUrl(_)
        | ChatAction::CloseQuickChat => {}
    }
}
