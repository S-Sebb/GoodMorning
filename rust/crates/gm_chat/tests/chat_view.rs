//! Comprehensive headless UI, interaction, IME, modal focus-trap, dynamic card, and
//! responsive overflow test suite for `gm_chat` (Phase 3C).

use gm_chat::{
    ActivityKind, ActivityPill, AttachmentUploadState, ChatAction, ChatTurnStatus, ChatViewState,
    FullChatView, PendingAttachment, PermissionReplyDecision, QuickChatView,
};
use gm_core::chat::{
    ChatActionReceipt, ChatDetailResponse, ChatListResponse, ChatMessage, ChatMessageKind,
    ChatMode, ChatRefResponse, ChatRole, ChatRunState, ChatSummary, ChatUploadResponse,
    PermissionRequest, QuestionField, QuestionForm, QuestionOption,
};
use gm_ui::assets;
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use gm_ui::theme::{DayScheme, Locale, NightScheme, StyleKind, Theme};
use gm_ui::widgets::{ButtonKind, TactileButton};
use rune::{App, AppSpec, Cx, El, Ime, Key, col, el, text};
use serde_json::json;

const CHAT_LIST_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/chat_list.json");
const CHAT_DETAIL_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/chat_detail.json");
const CHAT_UPLOAD_FIXTURE: &str = include_str!("../../gm_core/tests/fixtures/chat_upload.json");

struct HostAppState {
    style: StyleKind,
    day: DayScheme,
    night: NightScheme,
    is_night: bool,
    locale: Locale,
    chat: ChatViewState,
    background_clicks: usize,
    show_quick_chat: bool,
}

impl Default for HostAppState {
    fn default() -> Self {
        Self {
            style: StyleKind::Soft,
            day: DayScheme::MorningSky,
            night: NightScheme::Starry,
            is_night: false,
            locale: Locale::En,
            chat: ChatViewState::new(),
            background_clicks: 0,
            show_quick_chat: false,
        }
    }
}

fn host_view(s: &HostAppState, cx: &mut Cx<HostAppState>) -> El {
    let theme = Theme::resolve(s.style, s.day, s.night, s.is_night);
    let viewport = cx.window_size();
    let reduced = cx.system_reduced_motion();

    if s.show_quick_chat {
        let bg = col()
            .key("qc-host-page")
            .w_full()
            .h_full()
            .padding(16.0)
            .gap(12.0)
            .fill(theme.canvas)
            .child(
                text("Morning Briefing Host Screen")
                    .font(theme.font_heading(s.locale, 18.0))
                    .color(theme.ink),
            )
            .child(
                TactileButton::new("host-bg-btn", "Background Action", &theme, s.locale)
                    .kind(ButtonKind::Secondary)
                    .reduced_motion(reduced)
                    .build(|st: &mut HostAppState| st.background_clicks += 1),
            );
        let overlay = QuickChatView::new(&theme, s.locale, viewport)
            .reduced_motion(reduced)
            .build_overlay(
                &s.chat,
                |st: &mut HostAppState| &mut st.chat,
                |st: &mut HostAppState, act| st.chat.push_action(act),
            );
        return el().w_full().h_full().child(bg).child(overlay);
    }

    FullChatView::new(&theme, s.locale, viewport)
        .reduced_motion(reduced)
        .build(
            &s.chat,
            |st: &mut HostAppState| &mut st.chat,
            |st: &mut HostAppState, act| st.chat.push_action(act),
        )
}

fn build_app(initial: HostAppState, size: (f32, f32)) -> App<HostAppState> {
    let mut spec = AppSpec::new("gm_chat_test", size, HostAppState::default, host_view);
    assets::apply_spec_fonts(&mut spec);
    App::new(spec).init(move || initial)
}

fn fixture_chat_state() -> ChatViewState {
    let list: ChatListResponse =
        serde_json::from_str(CHAT_LIST_FIXTURE).expect("parse chat_list.json");
    let mut detail: ChatDetailResponse =
        serde_json::from_str(CHAT_DETAIL_FIXTURE).expect("parse chat_detail.json");
    detail.history_limited = true;
    detail.messages.push(ChatMessage {
        id: "msg_md".into(),
        role: ChatRole::Assistant,
        text: "### Weekend Plan\n\n- **09:30** Morning run\n- **14:00** Review `gm_chat` PR\n\n> Enjoy a calm Saturday!".into(),
        kind: None,
        language: Some("en".into()),
        attachments: Vec::new(),
        turn: None,
        from_turn: None,
        reason: None,
        action: None,
        at: None,
    });
    detail.messages.push(ChatMessage {
        id: "action:setting:7".into(),
        role: ChatRole::Assistant,
        text: String::new(),
        kind: Some(ChatMessageKind::Action),
        language: None,
        attachments: Vec::new(),
        turn: None,
        from_turn: Some("turn_1".into()),
        reason: None,
        action: Some(ChatActionReceipt {
            operation: "updated".into(),
            target: "setting".into(),
            setting: Some("style".into()),
            value: Some(json!("pixel")),
            seq: Some(7),
            state: Some("open".into()),
            source: None,
            target_ref: None,
        }),
        at: None,
    });

    let mut st = ChatViewState::new();
    st.apply_list(list);
    st.apply_detail(detail);
    st.list.chats.push(ChatSummary {
        id: "11112222333344445555666677778888".into(),
        mode: ChatMode::Secretary,
        title: "Evening Check-in".into(),
        title_pending: false,
        unread: true,
        created: Some(1_791_622_800.0),
        active: 1_791_622_800.0,
    });
    st
}

#[test]
fn full_chat_renders_fixtures_markdown_attachments_and_starters_with_zero_overflow() {
    // 1. Desktop 1280x900 with real fixtures (conversation list, Markdown, attachment, forms, permissions)
    let state = HostAppState {
        chat: fixture_chat_state(),
        ..HostAppState::default()
    };
    let mut desktop = UiTestHarness::layout_only(
        build_app(state, (1280.0, 900.0)),
        HarnessConfig::default()
            .size(1280.0, 900.0)
            .reduced_motion(true),
    );
    desktop.settle(10);
    assert!(desktop.presented("chat-sidebar").is_some());
    assert!(desktop.presented("chat-main-pane").is_some());
    assert!(desktop.presented("chat-load-older").is_some());
    desktop.assert_a11y_no_horizontal_overflow();

    // 2. Empty chat state renders starter ActionChips and populates composer on click
    let mut empty_state = HostAppState::default();
    empty_state
        .chat
        .apply_list(serde_json::from_str(CHAT_LIST_FIXTURE).expect("parse chat_list.json"));
    let mut empty_h = UiTestHarness::layout_only(
        build_app(empty_state, (1280.0, 900.0)),
        HarnessConfig::default()
            .size(1280.0, 900.0)
            .reduced_motion(true),
    );
    empty_h.settle(10);
    assert!(empty_h.presented("chat-empty").is_some());
    assert!(empty_h.presented("chat-starter-0").is_some());
    empty_h.click_by_key("chat-starter-0");
    assert_eq!(empty_h.state().chat.composer.text, "Plan my day");
    empty_h.assert_a11y_no_horizontal_overflow();

    // 3. Phone 390x844 switches sidebar into slide-over DrawerSheet with zero overflow
    let phone_state = HostAppState {
        chat: fixture_chat_state(),
        ..HostAppState::default()
    };
    let mut phone = UiTestHarness::layout_only(
        build_app(phone_state, (390.0, 844.0)),
        HarnessConfig::default()
            .size(390.0, 844.0)
            .reduced_motion(true),
    );
    phone.settle(10);
    assert!(phone.presented("chat-sidebar").is_none());
    assert!(phone.presented("chat-mobile-sidebar-btn").is_some());
    phone.assert_a11y_no_horizontal_overflow();

    phone.click_by_key("chat-mobile-sidebar-btn");
    phone.settle(10);
    assert!(phone.state().chat.mobile_sidebar_open);
    assert!(phone.presented("chat-mobile-sidebar-drawer").is_some());
    phone.assert_a11y_no_horizontal_overflow();

    // Selecting a chat inside the mobile drawer emits SelectChat and closes the drawer
    phone.click_by_key("chat-mobile-item-11112222333344445555666677778888");
    phone.settle(10);
    assert!(!phone.state().chat.mobile_sidebar_open);
    assert_eq!(
        phone.state().chat.pending_actions.last(),
        Some(&ChatAction::SelectChat(
            "11112222333344445555666677778888".into()
        ))
    );
}

#[test]
fn cjk_ime_preedit_commit_and_send_emits_exact_utf8_and_clears_draft() {
    let mut initial = HostAppState {
        locale: Locale::Zh,
        style: StyleKind::Pixel,
        day: DayScheme::GrassBlock,
        ..HostAppState::default()
    };
    let upload: ChatUploadResponse =
        serde_json::from_str(CHAT_UPLOAD_FIXTURE).expect("parse chat_upload.json");
    initial.chat.apply_upload_response(&upload);
    initial.chat.active_chat_id = Some("abcdef0123456789abcdef0123456789".into());

    let mut h = UiTestHarness::layout_only(
        build_app(initial, (1280.0, 900.0)),
        HarnessConfig::default()
            .size(1280.0, 900.0)
            .reduced_motion(true),
    );
    h.settle(8);

    // Focus composer and run CJK IME Preedit -> Commit
    h.click_by_key("chat-input");
    assert!(h.has_focus(), "composer TextInputBox should be focused");
    h.ime(Ime::Enabled);
    h.ime(Ime::Preedit("mingtian".into(), Some((0, 8)), Vec::new()));
    assert!(h.state().chat.composer.is_composing());
    h.ime(Ime::Commit("帮我安排明天的晨跑和会议".into()));
    assert_eq!(h.state().chat.composer.text, "帮我安排明天的晨跑和会议");

    // Escape blurs composer cleanly
    h.press_key(Key::Escape);
    assert!(!h.has_focus(), "Escape must blur composer TextInputBox");

    // Click Send -> emits ChatAction::SendMessage with exact UTF-8 text & uploaded attachment ID
    h.click_by_key("chat-send");
    assert_eq!(
        h.state().chat.composer.text,
        "",
        "sending must clear composer draft"
    );
    assert!(
        h.state().chat.pending_attachments.is_empty(),
        "sending must clear uploaded attachments"
    );
    assert_eq!(
        h.state().chat.pending_actions,
        vec![ChatAction::SendMessage {
            chat_id: Some("abcdef0123456789abcdef0123456789".into()),
            text: "帮我安排明天的晨跑和会议".into(),
            attachment_ids: vec!["fedcba9876543210fedcba9876543210".into()],
        }]
    );
}

#[test]
fn interactive_question_form_permission_and_setting_claim_emit_typed_actions() {
    let mut chat = fixture_chat_state();
    // Replace fixture form with one exercising multi-select + tidy + rest + min_items validation
    if let Some(detail) = chat.detail.as_mut() {
        detail.forms = vec![QuestionForm {
            id: "frm_evening".into(),
            title: Some("Evening wrap-up".into()),
            fields: vec![QuestionField {
                key: "done_tasks".into(),
                field_type: Some("multiselect".into()),
                title: Some("Which tasks did you finish?".into()),
                description: Some("Pick at least one or write a quick note.".into()),
                placeholder: None,
                format: None,
                required: true,
                hidden: false,
                custom: true,
                custom_first: false,
                tidy: true,
                default: None,
                min_items: Some(1),
                max_items: Some(3),
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: Some(vec![
                    QuestionOption {
                        value: "pr".into(),
                        label: "Review gm_chat PR".into(),
                        description: Some("Code review & visual check".into()),
                        group: Some("Work".into()),
                        rest: false,
                    },
                    QuestionOption {
                        value: "stretch".into(),
                        label: "Evening stretch".into(),
                        description: Some("Optional recovery".into()),
                        group: Some("Health".into()),
                        rest: true,
                    },
                ]),
                when: Vec::new(),
            }],
            setup: None,
            checkin: true,
            metadata: None,
        }];
        detail.permissions = vec![PermissionRequest {
            id: "per_cal".into(),
            action: "Add Saturday Architecture Sync to your calendar".into(),
            resources: vec!["calendar.sqlite".into()],
        }];
    }
    chat.form_drafts.clear();
    if let Some(detail) = chat.detail.clone() {
        chat.apply_detail(detail);
    }

    let initial = HostAppState {
        chat,
        ..HostAppState::default()
    };
    let mut h = UiTestHarness::layout_only(
        build_app(initial, (1280.0, 900.0)),
        HarnessConfig::default()
            .size(1280.0, 900.0)
            .reduced_motion(true),
    );
    h.settle(10);

    // 1. Submitting empty QuestionForm triggers min_items validation without emitting SubmitFormReply
    assert!(h.a11y_click("chat-q-frm_evening-submit"));
    assert!(
        h.state()
            .chat
            .form_drafts
            .get("frm_evening")
            .and_then(|d| d.validation_error.as_ref())
            .is_some(),
        "empty required multiselect must set validation_error"
    );
    assert!(h.state().chat.pending_actions.is_empty());

    // 2. Select two options and submit -> emits SubmitFormReply with both answers
    assert!(h.a11y_click("chat-q-frm_evening-done_tasks-opt-0"));
    assert!(h.a11y_click("chat-q-frm_evening-done_tasks-opt-1"));
    assert!(h.a11y_click("chat-q-frm_evening-submit"));

    let form_action = h
        .state_mut()
        .chat
        .take_actions()
        .into_iter()
        .find(|a| matches!(a, ChatAction::SubmitFormReply { .. }))
        .expect("SubmitFormReply must be emitted");
    match form_action {
        ChatAction::SubmitFormReply {
            chat_id,
            request_id,
            answers,
        } => {
            assert_eq!(chat_id, "abcdef0123456789abcdef0123456789");
            assert_eq!(request_id, "frm_evening");
            assert_eq!(answers.get("done_tasks"), Some(&json!(["pr", "stretch"])));
        }
        other => panic!("unexpected action: {other:?}"),
    }

    // 3. PermissionRequest: Allow once / Always allow / Deny emit exact decisions
    assert!(h.a11y_click("chat-perm-per_cal-once"));
    assert!(h.a11y_click("chat-perm-per_cal-always"));
    assert!(h.a11y_click("chat-perm-per_cal-deny"));
    let perm_actions = h.state_mut().chat.take_actions();
    assert_eq!(
        perm_actions,
        vec![
            ChatAction::SubmitPermissionReply {
                chat_id: "abcdef0123456789abcdef0123456789".into(),
                request_id: "per_cal".into(),
                decision: PermissionReplyDecision::Once,
            },
            ChatAction::SubmitPermissionReply {
                chat_id: "abcdef0123456789abcdef0123456789".into(),
                request_id: "per_cal".into(),
                decision: PermissionReplyDecision::Always,
            },
            ChatAction::SubmitPermissionReply {
                chat_id: "abcdef0123456789abcdef0123456789".into(),
                request_id: "per_cal".into(),
                decision: PermissionReplyDecision::Deny,
            },
        ]
    );

    // 4. Setting Claim card emits ClaimSetting
    assert!(h.a11y_click("chat-setting-7-claim"));
    let claim_actions = h.state_mut().chat.take_actions();
    assert_eq!(
        claim_actions,
        vec![ChatAction::ClaimSetting {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            seq: 7,
            setting: "style".into(),
            page: "gm-page-local".into(),
            tap: true,
        }]
    );
}

#[test]
fn load_older_messages_abort_turn_and_attachments_emit_expected_actions() {
    let mut chat = fixture_chat_state();
    chat.has_more = true;
    chat.pending_attachments.push(PendingAttachment {
        id: "att_demo".into(),
        name: "agenda.pdf".into(),
        size: 148_200,
        mime: Some("application/pdf".into()),
        state: AttachmentUploadState::Uploaded,
        preview: None,
    });
    if let Some(d) = chat.detail.as_mut() {
        d.permissions.clear();
    }

    let initial = HostAppState {
        chat,
        ..HostAppState::default()
    };
    let mut h = UiTestHarness::layout_only(
        build_app(initial, (1280.0, 900.0)),
        HarnessConfig::default()
            .size(1280.0, 900.0)
            .reduced_motion(true),
    );
    h.settle(8);

    // 1. Load older messages
    assert!(h.a11y_click("chat-load-older"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::LoadOlderMessages {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            before: Some("msg_1".into()),
        }]
    );

    // 2. Request file picker + remove pending attachment
    assert!(h.a11y_click("chat-attach"));
    assert!(h.a11y_click("chat-att-remove-att_demo"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![
            ChatAction::RequestFilePicker,
            ChatAction::RemoveAttachment("att_demo".into()),
        ]
    );
    assert!(h.state().chat.pending_attachments.is_empty());

    // 3. Running turn switches composer Send -> Stop and emits AbortTurn
    h.update(|st, _| {
        st.chat.turn_status = ChatTurnStatus::Running {
            label: Some("Updating calendar…".into()),
        };
    });
    h.step_frames(2);
    assert!(h.presented("chat-stop").is_some());
    assert!(h.presented("chat-streaming-indicator").is_some());
    assert!(h.a11y_click("chat-stop"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::AbortTurn {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
        }]
    );

    // 4. Queued HTTP 202 receipt renders queued banner
    h.update(|st, _| {
        st.chat.apply_send_receipt(&ChatRefResponse {
            chat: "abcdef0123456789abcdef0123456789".into(),
            queued: true,
            position: Some(1),
            depth: Some(2),
        });
    });
    h.step_frames(2);
    assert!(h.presented("chat-queued-banner").is_some());
}

#[test]
fn floating_quick_chat_drawer_opens_traps_focus_and_closes_on_escape() {
    let mut chat = fixture_chat_state();
    chat.quick_chat_open = false;
    chat.quick_chat_unread = true;
    chat.activities.push(ActivityPill {
        id: "act_cal".into(),
        kind: ActivityKind::Calendar,
        label: "Checking calendar".into(),
        detail: Some("Read 3 events for tomorrow".into()),
        active: false,
    });

    let initial = HostAppState {
        style: StyleKind::Soft,
        night: NightScheme::Starry,
        is_night: true,
        locale: Locale::En,
        chat,
        show_quick_chat: true,
        ..HostAppState::default()
    };

    let mut h = UiTestHarness::layout_only(
        build_app(initial, (390.0, 844.0)),
        HarnessConfig::default()
            .size(390.0, 844.0)
            .dark(true)
            .reduced_motion(true),
    );
    h.settle(10);

    // Launcher is visible and unread dot is shown; drawer is initially closed.
    assert!(h.presented("quick-chat-launcher").is_some());
    assert!(h.presented("quick-chat-dot").is_some());
    assert!(h.presented("quick-chat-drawer").is_none());

    // Open Quick Chat drawer via launcher
    h.click_by_key("quick-chat-launcher");
    h.settle(10);
    assert!(h.state().chat.quick_chat_open);
    assert!(!h.state().chat.quick_chat_unread);
    assert!(h.presented("quick-chat-drawer").is_some());
    h.assert_a11y_no_horizontal_overflow();

    // Focus trap: background button must be inert while modal Quick Chat drawer is open!
    let bg_before = h.state().background_clicks;
    assert!(
        !h.a11y_click("host-bg-btn"),
        "background host button must be inert while Quick Chat modal drawer is open"
    );
    assert_eq!(h.state().background_clicks, bg_before);

    // Collapsible activity pill toggles detail inside drawer
    assert!(h.a11y_click("qc-activity-act_cal"));
    h.settle(4);
    assert!(h.presented("qc-activity-detail-act_cal").is_some());

    // Pressing Escape closes Quick Chat drawer and emits CloseQuickChat
    h.press_key(Key::Escape);
    h.settle(10);
    assert!(!h.state().chat.quick_chat_open);
    assert!(h.presented("quick-chat-drawer").is_none());
    assert_eq!(
        h.state().chat.pending_actions.last(),
        Some(&ChatAction::CloseQuickChat)
    );
}

#[test]
fn theme_sweep_soft_morning_en_pixel_grass_zh_and_soft_starry_en() {
    let cases = [
        (
            "soft-morning-en",
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::Starry,
            false,
            Locale::En,
            (1280.0, 900.0),
            false,
        ),
        (
            "pixel-grass-zh",
            StyleKind::Pixel,
            DayScheme::GrassBlock,
            NightScheme::GrassBlock,
            false,
            Locale::Zh,
            (1280.0, 900.0),
            false,
        ),
        (
            "soft-starry-en-quick",
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::Starry,
            true,
            Locale::En,
            (390.0, 844.0),
            true,
        ),
    ];

    for (name, style, day, night, is_night, locale, size, quick) in cases {
        let mut chat = fixture_chat_state();
        chat.quick_chat_open = quick;
        chat.turn_status = ChatTurnStatus::Queued {
            position: 1,
            depth: 2,
        };
        if let Some(d) = chat.detail.as_mut() {
            d.state = ChatRunState::Idle;
        }
        let state = HostAppState {
            style,
            day,
            night,
            is_night,
            locale,
            chat,
            show_quick_chat: quick,
            ..HostAppState::default()
        };
        let mut h = UiTestHarness::layout_only(
            build_app(state, size),
            HarnessConfig::default()
                .size(size.0, size.1)
                .dark(is_night)
                .reduced_motion(true),
        );
        h.settle(10);
        if quick {
            assert!(
                h.presented("quick-chat-drawer").is_some(),
                "{name}: quick chat drawer must render"
            );
        } else {
            assert!(
                h.presented("chat-main-pane").is_some(),
                "{name}: full chat main pane must render"
            );
        }
        h.assert_a11y_no_horizontal_overflow();
    }
}
