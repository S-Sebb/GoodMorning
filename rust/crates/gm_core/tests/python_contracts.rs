//! Python-to-Rust contract integration tests verifying `gm_core` deserializes real payloads
//! generated directly from `src/goodmorning/web/ui_json.py`, `briefing_server.py`,
//! `briefing_chat.py`, `schedule.py`, `about_me.py`, `activity.py`, `location.py`, and
//! `assets/web/patch-notes.json` with zero dropped critical fields.

use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::bootstrap::{BootstrapPageContext, BootstrapResponse};
use gm_core::briefing::{
    BriefingBlock, BriefingJobTriggerResponse, EditionResponse, MarketClosedInfo,
    OfflineSnapshotResponse, PreviewResponse, SectionLayoutHint,
};
use gm_core::chat::{
    ChatDetailResponse, ChatListResponse, ChatMessageKind, ChatMessagePart, ChatMode,
    ChatRefResponse, ChatRole, ChatRunState, ChatSettingClaimResponse, ChatUploadResponse,
    QuestionForm, ReplyResponse,
};
use gm_core::format::compute_weather_y_scale;
use gm_core::i18n::Translator;
use gm_core::schedule::{
    ScheduleMode, ScheduleResponse, ScheduleTickController, ScheduleTickResponse,
};
use gm_core::secondary::{
    AboutMeResponse, ActivitySnapshot, LettersResponse, LocationSaveRequest,
    LocationSearchResponse, PatchNotesDocument, QueueStatusResponse,
};
use std::collections::BTreeSet;

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed reading {path}: {e}"))
}

#[test]
fn bootstrap_local_and_gateway_contracts() {
    let local: BootstrapResponse = serde_json::from_str(&fixture("bootstrap_gm.json")).unwrap();
    assert_eq!(local.schema_version, 1);
    assert_eq!(local.page.as_deref(), Some("gm"));
    assert_eq!(local.language, Locale::En);
    assert_eq!(local.languages.len(), 2);
    assert_eq!(
        local.appearance.current(),
        Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry)
    );
    assert_eq!(local.appearance.options.style.len(), 2);
    assert_eq!(local.appearance.options.day.len(), 6);
    assert_eq!(local.appearance.options.night.len(), 6);
    assert!(local.initialized);
    assert_eq!(local.default_mode, "secretary");
    assert!(local.connected);
    assert_eq!(local.max_upload_bytes, 50 * 1024 * 1024);
    assert!(local.max_avatar_bytes > 0);
    assert_eq!(local.today.as_deref(), Some("2026-10-10"));
    assert_eq!(local.timezone.as_deref(), Some("Europe/London"));
    assert!(local.location.initialized);
    assert!(!local.secretary.avatars.is_empty());
    assert!(!local.model.id.is_empty());
    assert!(!local.gen_icons.is_empty());
    assert!(local.briefings.editions.contains_key("gm"));
    assert!(local.briefings.editions.contains_key("gn"));
    assert_eq!(local.owner.account_mode, "local");
    assert!(!local.gateway.hosted);
    assert!(matches!(
        local.page_context,
        Some(BootstrapPageContext::Briefing {
            kind: EditionKind::Gm,
            ..
        })
    ));

    let gw: BootstrapResponse = serde_json::from_str(&fixture("bootstrap_gateway.json")).unwrap();
    assert_eq!(gw.owner.account_mode, "hosted");
    assert_eq!(gw.owner.username.as_deref(), Some("sam"));
    assert!(gw.gateway.hosted);
    assert_eq!(gw.gateway.hosts, vec!["https://gm.example.test"]);
    assert!(gw.gateway.push.enabled);
    assert_eq!(
        gw.gateway.push.public_key.as_deref(),
        Some("BPubKeyExample123")
    );
    assert_eq!(gw.gateway.app_link_id.as_deref(), Some("link_01"));
    assert!(gw.gateway.can_change_password);
    assert!(gw.gateway.can_logout);
}

#[test]
fn edition_morning_evening_and_v1_cover_all_18_briefing_blocks() {
    let morning: EditionResponse =
        serde_json::from_str(&fixture("edition_morning_en.json")).unwrap();
    let v1: EditionResponse = serde_json::from_str(&fixture("edition_v1_legacy.json")).unwrap();
    let evening: EditionResponse =
        serde_json::from_str(&fixture("edition_evening_zh.json")).unwrap();

    assert_eq!(morning.schema_version, 1);
    assert_eq!(morning.kind, EditionKind::Gm);
    assert_eq!(morning.state, "ready");
    assert!(!morning.missing);
    assert_eq!(morning.week_days.len(), 7);
    assert!(morning.document.is_some());

    assert_eq!(evening.kind, EditionKind::Gn);
    assert_eq!(evening.state, "ready");

    let mut seen_blocks = BTreeSet::new();
    for edition in [&morning, &v1, &evening] {
        for section in &edition.sections {
            for block in &section.blocks {
                assert!(
                    !matches!(block, BriefingBlock::Unknown { .. }),
                    "unexpected Unknown block: {block:?}"
                );
                seen_blocks.insert(block.block_type().to_string());
            }
        }
    }

    let expected: BTreeSet<String> = [
        "weather",
        "outlook",
        "news",
        "actions",
        "tasks",
        "flexible",
        "events",
        "agenda",
        "decisions",
        "errands",
        "holdings",
        "episodes",
        "deals",
        "celebration",
        "letter",
        "p",
        "list",
        "table",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    assert_eq!(
        seen_blocks, expected,
        "every single ui_json block type must deserialize"
    );

    // Verify weather hourly series & y_scale parity with Python's briefing_glance.y_scale.
    let weather_sec = morning
        .sections
        .iter()
        .find(|s| s.section_type == "weather")
        .unwrap();
    assert_eq!(weather_sec.layout_hint, SectionLayoutHint::Band);
    let BriefingBlock::Weather(wx) = &weather_sec.blocks[0] else {
        panic!("expected Weather block");
    };
    assert!(wx.has_frame);
    let hourly = wx.hourly.as_ref().expect("hourly frame");
    assert_eq!(hourly.points.len(), 18);
    assert_eq!(hourly.sun.len(), 2);
    assert_eq!(hourly.night.len(), 2);
    let temps: Vec<i32> = hourly
        .points
        .iter()
        .map(|p| p.temperature_rounded)
        .collect();
    assert_eq!(compute_weather_y_scale(&temps), Some(hourly.y_scale));

    // Verify news cached image, events overlaps, holdings CNY+USD, and evening outlook summaries.
    let news_sec = morning
        .sections
        .iter()
        .find(|s| s.section_type == "news")
        .unwrap();
    let BriefingBlock::News(uk_news) = &news_sec.blocks[0] else {
        panic!("expected News block");
    };
    let cached_img = uk_news.stories[0].image.as_ref().expect("cached image");
    assert!(cached_img.src.starts_with("/media/"));
    assert!(
        cached_img
            .small_src
            .as_deref()
            .is_some_and(|s| s.starts_with("/media/thumb-v1/"))
    );
    assert!(cached_img.small_width.is_some());
    assert_eq!(cached_img.width, Some(600));
    assert_eq!(cached_img.height, Some(400));

    let sched_sec = morning
        .sections
        .iter()
        .find(|s| s.section_type == "schedule")
        .unwrap();
    let BriefingBlock::Events(events_block) = &sched_sec.blocks[0] else {
        panic!("expected Events block");
    };
    let sync_ev = events_block.days[0]
        .events
        .iter()
        .find(|e| e.title == "Architecture Sync")
        .unwrap();
    assert!(sync_ev.overlaps.iter().any(|o| o == "Design Review"));

    let stocks_sec = morning
        .sections
        .iter()
        .find(|s| s.section_type == "stocks")
        .unwrap();
    let BriefingBlock::Holdings(holdings) = &stocks_sec.blocks[0] else {
        panic!("expected Holdings block");
    };
    assert_eq!(holdings.markets.len(), 2);
    assert_eq!(holdings.markets[0].currency, "CNY");
    assert_eq!(holdings.markets[1].currency, "USD");
    assert!(holdings.markets[1].closed.is_some());

    let BriefingBlock::Outlook(outlook) = &evening.sections[0].blocks[0] else {
        panic!("expected Outlook block");
    };
    assert!(outlook.hourly.is_some());
    assert!(outlook.rain_summary.is_some());
    assert!(outlook.air_summary.is_some());
}

#[test]
fn offline_snapshot_and_streaming_preview_merge_contracts() {
    let offline: OfflineSnapshotResponse =
        serde_json::from_str(&fixture("offline_morning.json")).unwrap();
    assert!(offline.offline);
    assert_eq!(offline.kind, EditionKind::Gm);
    assert_eq!(offline.appearance, Appearance::default());
    assert!(!offline.sections.is_empty());

    let mut preview: PreviewResponse =
        serde_json::from_str(&fixture("preview_initial.json")).unwrap();
    assert_eq!(preview.resolved, 1);
    assert_eq!(preview.planned, 2);
    assert_eq!(preview.resolved_sections().len(), 1);
    assert_eq!(
        preview.job.id.as_deref(),
        Some("11223344556677889900aabbccddeeff")
    );

    let delta: PreviewResponse = serde_json::from_str(&fixture("preview_delta.json")).unwrap();
    assert!(delta.sections.is_none());
    assert_eq!(delta.changes.len(), 1);
    assert_eq!(delta.changes[0].index, 1);

    preview.apply_preview_update(delta);
    assert_eq!(preview.resolved, 2);
    assert_eq!(preview.greeting, "Clear skies tomorrow");
    assert_eq!(preview.closing, "Rest well tonight.");
    assert_eq!(preview.resolved_sections().len(), 2);
    assert_eq!(preview.resolved_sections()[0].section_type, "weather");
    assert_eq!(preview.resolved_sections()[1].section_type, "today");
}

#[test]
fn schedule_week_day_and_tick_controller_contract() {
    let week: ScheduleResponse = serde_json::from_str(&fixture("schedule_week.json")).unwrap();
    assert!(week.ready);
    assert_eq!(week.mode, ScheduleMode::Week);
    assert_eq!(week.days.len(), 7);

    let mut day: ScheduleResponse = serde_json::from_str(&fixture("schedule_day.json")).unwrap();
    assert!(day.ready);
    assert_eq!(day.mode, ScheduleMode::Day);
    assert_eq!(day.days.len(), 1);
    let today = &day.days[0];
    assert!(today.events.iter().any(|e| e.all_day));
    assert!(today.events.iter().any(|e| e.tbc));
    assert!(today.events.iter().any(|e| !e.overlaps.is_empty()));

    let triggered = today
        .tasks
        .iter()
        .find(|t| t.title == "Take vitamins")
        .expect("morning_before habit");
    assert_eq!(
        triggered
            .when
            .as_ref()
            .and_then(|w| w.morning_before.as_deref()),
        Some("08:00")
    );
    assert!(!triggered.trigger_label.is_empty());
    assert!(!triggered.cadence.is_empty());

    // Replay real Python tick receipt through ScheduleTickController.
    let tick_resp: ScheduleTickResponse =
        serde_json::from_str(&fixture("schedule_tick.json")).unwrap();
    assert!(tick_resp.saved);
    assert!(tick_resp.done);

    let mut ctrl = ScheduleTickController::new();
    let req = ctrl
        .begin_tick(
            &mut day,
            &tick_resp.date,
            &tick_resp.id,
            "contract_retry_key_123",
        )
        .unwrap();
    assert_eq!(req.id, tick_resp.id);
    ctrl.confirm_tick(&mut day, &tick_resp);
    assert_eq!(
        ctrl.undo_banner().map(|b| b.revision),
        Some(tick_resp.revision)
    );
}

#[test]
fn letters_about_me_chat_activity_location_and_patch_notes_contracts() {
    let letters: LettersResponse = serde_json::from_str(&fixture("letters.json")).unwrap();
    assert!(letters.enabled);
    assert_eq!(letters.latest_week.as_deref(), Some("2026-10-05"));
    let letter = letters.letter.as_ref().expect("selected letter");
    assert_eq!(letter.counts.finished, 3);
    assert_eq!(letter.counts.habits, 1);
    assert_eq!(letter.counts.ideas, 1);
    assert_eq!(letter.next.items.len(), 4);

    let about: AboutMeResponse = serde_json::from_str(&fixture("about_me.json")).unwrap();
    assert!(about.ready);
    assert!(!about.readonly);
    assert_eq!(about.profile.birthday.value, "07-15");
    assert_eq!(about.profile.gender.value, "woman");
    assert_eq!(about.news.countries, vec!["GB", "US"]);
    assert_eq!(about.memory.projects.len(), 1);
    assert!(about.extras.stock_report.enabled);
    assert_eq!(about.extras.stock_report.holdings.len(), 2);
    assert!(!about.calendar.holiday_regions.is_empty());
    assert!(!about.fields.is_empty());

    let chat_list: ChatListResponse = serde_json::from_str(&fixture("chat_list.json")).unwrap();
    assert!(chat_list.connected);
    assert_eq!(chat_list.chats.len(), 1);
    assert_eq!(chat_list.chats[0].mode, ChatMode::Secretary);

    let chat_detail: ChatDetailResponse =
        serde_json::from_str(&fixture("chat_detail.json")).unwrap();
    assert_eq!(chat_detail.state, ChatRunState::Waiting);
    assert_eq!(chat_detail.forms.len(), 1);
    assert_eq!(chat_detail.permissions.len(), 1);
    assert!(
        chat_detail
            .messages
            .iter()
            .any(|m| m.role == ChatRole::User && !m.attachments.is_empty())
    );
    assert!(chat_detail.messages.iter().any(|m| {
        m.kind == Some(ChatMessageKind::Action)
            && m.parts()
                .iter()
                .any(|p| matches!(p, ChatMessagePart::ActionChip { .. }))
    }));

    let upload: ChatUploadResponse = serde_json::from_str(&fixture("chat_upload.json")).unwrap();
    assert_eq!(upload.name, "notes.txt");
    assert_eq!(upload.size, 11);

    let activity: ActivitySnapshot =
        serde_json::from_str(&fixture("activity_snapshot.json")).unwrap();
    assert_eq!(activity.mode, "secretary");
    assert_eq!(activity.state, "waiting");

    let loc: LocationSearchResponse =
        serde_json::from_str(&fixture("location_search.json")).unwrap();
    assert_eq!(loc.results.len(), 1);
    assert_eq!(loc.results[0].country_code, "GB");
    let save_req = LocationSaveRequest::from_candidate(&loc.results[0]);
    let save_json = serde_json::to_value(&save_req).unwrap();
    assert_eq!(save_json["timezone"], "Europe/London");

    // Verify real repo `assets/web/patch-notes.json` deserializes cleanly.
    let patch_notes_path = format!(
        "{}/../../../assets/web/patch-notes.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let patch_notes_raw = std::fs::read_to_string(&patch_notes_path).unwrap();
    let patch_notes: PatchNotesDocument = serde_json::from_str(&patch_notes_raw).unwrap();
    assert!(!patch_notes.notes.is_empty());
    let latest = &patch_notes.notes[0];
    assert!(!latest.title_for(Locale::En).is_empty());
    assert!(!latest.title_for(Locale::ZhCn).is_empty());
    assert!(!latest.changes[0].bullets_for(Locale::En).is_empty());
    assert!(!latest.changes[0].bullets_for(Locale::ZhCn).is_empty());

    // Sanity check Translator::embedded() against real repo `assets/web/translations.json`.
    let tr = Translator::embedded();
    assert_eq!(tr.t(Locale::ZhCn, "Calendar"), "日历");
    assert_eq!(tr.t(Locale::En, "Calendar"), "Calendar");
}

#[test]
fn gateway_queued_202_receipts_nullable_closed_market_and_evening_checkin_metadata() {
    // 1. Nullable `MarketClosedInfo.next_trading_day` when unknown.
    let closed_unknown: MarketClosedInfo = serde_json::from_str(
        r#"{"closed_date":"2026-10-10","closed_today":true,"next_trading_day":null}"#,
    )
    .unwrap();
    assert!(closed_unknown.closed_today);
    assert_eq!(closed_unknown.next_trading_day, None);

    // 2. Hosted gateway HTTP 202 queued receipts across generate, chat send, and form/permission reply.
    let queued_gen: BriefingJobTriggerResponse = serde_json::from_str(
        r#"{"queued":true,"position":1,"depth":2,"date":"2026-10-10","edition":"gm"}"#,
    )
    .unwrap();
    assert!(queued_gen.queued);
    assert_eq!(queued_gen.position, Some(1));
    assert_eq!(queued_gen.depth, Some(2));
    assert_eq!(queued_gen.date.as_deref(), Some("2026-10-10"));
    assert_eq!(queued_gen.edition, Some(EditionKind::Gm));
    assert_eq!(queued_gen.job, None);

    let queued_chat: ChatRefResponse = serde_json::from_str(
        r#"{"queued":true,"position":2,"depth":3,"chat":"abcdef0123456789abcdef0123456789"}"#,
    )
    .unwrap();
    assert!(queued_chat.queued);
    assert_eq!(queued_chat.position, Some(2));
    assert_eq!(queued_chat.depth, Some(3));
    assert_eq!(queued_chat.chat, "abcdef0123456789abcdef0123456789");

    // Queued / duplicate reply receipts omit `answered`.
    let queued_chat_reply: ReplyResponse = serde_json::from_str(
        r#"{"queued":true,"position":1,"depth":2,"chat":"abcdef0123456789abcdef0123456789"}"#,
    )
    .unwrap();
    assert!(queued_chat_reply.queued);
    assert_eq!(queued_chat_reply.answered, None);
    assert_eq!(
        queued_chat_reply.chat.as_deref(),
        Some("abcdef0123456789abcdef0123456789")
    );

    let queued_job_reply: ReplyResponse = serde_json::from_str(
        r#"{"queued":true,"position":1,"depth":1,"job":"11223344556677889900aabbccddeeff"}"#,
    )
    .unwrap();
    assert!(queued_job_reply.queued);
    assert_eq!(queued_job_reply.answered, None);
    assert_eq!(
        queued_job_reply.job.as_deref(),
        Some("11223344556677889900aabbccddeeff")
    );

    let queue_standalone: QueueStatusResponse =
        serde_json::from_str(r#"{"queue":[],"depth":0}"#).unwrap();
    assert_eq!(queue_standalone.depth, 0);
    assert_eq!(queue_standalone.active, None);

    let queue_hosted: QueueStatusResponse = serde_json::from_str(
        r#"{
            "queue": [
                {"work":"chat","position":1,"chat":"abcdef0123456789abcdef0123456789"},
                {"work":"regenerate","position":2,"date":"2026-10-10","edition":"gn","previous":"prev_job"}
            ],
            "depth": 2,
            "active": true
        }"#,
    )
    .unwrap();
    assert_eq!(queue_hosted.depth, 2);
    assert_eq!(queue_hosted.active, Some(true));
    assert_eq!(queue_hosted.queue[1].edition, Some(EditionKind::Gn));
    assert_eq!(queue_hosted.queue[1].previous.as_deref(), Some("prev_job"));

    let unclaimed: ChatSettingClaimResponse =
        serde_json::from_str(r#"{"claimed":false,"state":"running"}"#).unwrap();
    assert!(!unclaimed.claimed);
    assert_eq!(unclaimed.state.as_deref(), Some("running"));

    // 3. Evening check-in `tidy` field and `rest` option metadata (`briefing_preflight.py` + `browser.js`).
    let checkin_form: QuestionForm = serde_json::from_str(
        r#"{
            "id": "preflight_gn_20261010",
            "title": "Before your evening briefing",
            "checkin": true,
            "fields": [
                {
                    "key": "completed_longterm",
                    "type": "multiselect",
                    "required": false,
                    "options": [
                        {"value": "t1", "label": "Gym session", "group": "Rest days", "rest": true},
                        {"value": "t2", "label": "Draft slides", "group": "Work"}
                    ]
                },
                {
                    "key": "tidy_task_1",
                    "title": "Clean garage",
                    "type": "string",
                    "required": false,
                    "tidy": true,
                    "options": [
                        {"value": "snooze", "label": "Not this week"},
                        {"value": "done", "label": "It’s done"}
                    ]
                }
            ]
        }"#,
    )
    .unwrap();
    assert!(checkin_form.checkin);
    let early_opts = checkin_form.fields[0].options.as_ref().unwrap();
    assert!(early_opts[0].rest);
    assert!(!early_opts[1].rest);
    assert!(!checkin_form.fields[0].tidy);
    assert!(checkin_form.fields[1].tidy);
}
