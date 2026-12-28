//! Comprehensive headless UI, interaction, IME, modal focus-trap, URL policy, server-contract,
//! short-viewport Quick Chat, dynamic card, and responsive overflow test suite for `gm_chat`.

use gm_chat::{
    ActivityKind, ActivityPill, AttachmentUploadState, ChatAction, ChatTurnStatus, ChatViewState,
    FullChatView, PendingAttachment, PermissionDecision, QuickChatView,
};
use gm_core::chat::{
    ChatActionReceipt, ChatDetailResponse, ChatListResponse, ChatMessage, ChatMessageKind,
    ChatMode, ChatRefResponse, ChatRole, ChatRunState, ChatSummary, ChatUploadResponse,
    MAX_CHAT_LIMIT, PermissionRequest, QuestionField, QuestionForm, QuestionOption,
};
use gm_ui::assets;
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use gm_ui::theme::{DayScheme, Locale, NightScheme, StyleKind, Theme};
use gm_ui::widgets::{ButtonKind, TactileButton};
use rune::{App, AppSpec, Cx, El, Ime, Key, TextEdit, col, el, text};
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
    // 1. Desktop 1280x900 with real fixtures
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

    // Selecting another chat saves draft, clears old detail while loading, and emits SelectChat
    phone.click_by_key("chat-mobile-item-11112222333344445555666677778888");
    phone.settle(10);
    assert!(!phone.state().chat.mobile_sidebar_open);
    assert!(
        phone.state().chat.detail.is_none(),
        "switching chats must clear previous detail while loading"
    );
    assert_eq!(
        phone.state().chat.pending_actions.last(),
        Some(&ChatAction::SelectChat(
            "11112222333344445555666677778888".into()
        ))
    );
}

#[test]
fn cjk_ime_preedit_commit_recoverable_send_and_clear_on_success() {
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

    // Click Send -> emits SendMessage, sets sending=true, keeps draft recoverable until confirmed
    h.click_by_key("chat-send");
    assert!(h.state().chat.sending);
    assert_eq!(
        h.state().chat.composer.text,
        "帮我安排明天的晨跑和会议",
        "draft must stay recoverable while send is in-flight"
    );
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::SendMessage {
            chat_id: Some("abcdef0123456789abcdef0123456789".into()),
            text: "帮我安排明天的晨跑和会议".into(),
            attachment_ids: vec!["fedcba9876543210fedcba9876543210".into()],
        }]
    );

    // Simulated failure preserves draft + attachments so user can retry immediately
    h.update(|st, _| st.chat.on_send_failed("Connection interrupted."));
    h.step_frames(2);
    assert!(!h.state().chat.sending);
    assert_eq!(h.state().chat.composer.text, "帮我安排明天的晨跑和会议");
    assert_eq!(h.state().chat.pending_attachments.len(), 1);
    assert!(h.presented("chat-composer-error").is_some());

    // Retry succeeds -> clears draft and uploaded attachments
    h.click_by_key("chat-send");
    let _ = h.state_mut().chat.take_actions();
    h.update(|st, _| {
        st.chat.on_send_succeeded(&ChatRefResponse {
            chat: "abcdef0123456789abcdef0123456789".into(),
            queued: false,
            position: None,
            depth: None,
        });
    });
    h.step_frames(2);
    assert_eq!(h.state().chat.composer.text, "");
    assert!(h.state().chat.pending_attachments.is_empty());
}

#[test]
fn interactive_form_permission_lock_and_chat_settings_contract() {
    let mut chat = fixture_chat_state();
    chat.remember_owned_turn("turn_owned");
    let expected_page = chat.page_token.clone();

    if let Some(detail) = chat.detail.as_mut() {
        detail.state = ChatRunState::Idle;
        detail.messages.push(ChatMessage {
            id: "action:setting:7".into(),
            role: ChatRole::Assistant,
            text: String::new(),
            kind: Some(ChatMessageKind::Action),
            language: None,
            attachments: Vec::new(),
            turn: None,
            from_turn: Some("turn_owned".into()),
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
        detail.messages.push(ChatMessage {
            id: "action:setting:8".into(),
            role: ChatRole::Assistant,
            text: String::new(),
            kind: Some(ChatMessageKind::Action),
            language: None,
            attachments: Vec::new(),
            turn: None,
            from_turn: Some("turn_owned".into()),
            reason: None,
            action: Some(ChatActionReceipt {
                operation: "updated".into(),
                target: "setting".into(),
                setting: Some("link_phone".into()),
                value: Some(json!("482-910")),
                seq: Some(8),
                state: Some("open".into()),
                source: None,
                target_ref: None,
            }),
            at: None,
        });
        detail.messages.push(ChatMessage {
            id: "action:setting:9".into(),
            role: ChatRole::Assistant,
            text: String::new(),
            kind: Some(ChatMessageKind::Action),
            language: None,
            attachments: Vec::new(),
            turn: None,
            from_turn: Some("turn_owned".into()),
            reason: None,
            action: Some(ChatActionReceipt {
                operation: "updated".into(),
                target: "setting".into(),
                setting: Some("sign_out".into()),
                value: None,
                seq: Some(9),
                state: Some("failed".into()),
                source: None,
                target_ref: None,
            }),
            at: None,
        });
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
            already_done: vec![],
            metadata: None,
        }];
        detail.permissions = vec![PermissionRequest {
            id: "per_cal".into(),
            action: "Add Saturday Architecture Sync to your calendar".into(),
            resources: vec!["calendar.sqlite · 2026-10-10".into()],
        }];
    }
    chat.form_drafts.clear();
    if let Some(detail) = chat.detail.clone() {
        assert!(chat.set_detail(detail));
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

    // 1. Ordinary `style` setting has NO manual tap button (must auto-claim with tap: false),
    //    `failed` setting has NO active claim button, while owned tap-only `link_phone` DOES.
    assert!(h.presented("chat-setting-7-claim").is_none());
    assert!(h.presented("chat-setting-9-claim").is_none());
    assert!(h.presented("chat-setting-8-claim").is_some());

    let auto = h.state_mut().chat.pending_auto_claims();
    assert_eq!(
        auto,
        vec![ChatAction::ClaimSetting {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            seq: 7,
            setting: "style".into(),
            page: expected_page.clone(),
            tap: false,
        }]
    );

    assert!(h.a11y_click("chat-setting-8-claim"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::ClaimSetting {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            seq: 8,
            setting: "link_phone".into(),
            page: expected_page,
            tap: true,
        }]
    );

    // 2. QuestionForm validation + capacity-aware "Pick min–max" range + submit + failure recovery
    let has_text = |needle: &str| {
        h.runtime().elements().iter().any(|e| {
            !e.exiting
                && (e.text.as_deref().is_some_and(|t| t.contains(needle))
                    || e.label.as_deref().is_some_and(|l| l.contains(needle))
                    || e.accessible_name
                        .as_deref()
                        .is_some_and(|n| n.contains(needle)))
        })
    };
    // `done_tasks` has 2 preset options + `custom: true` (+1 capacity = 3), so `max_items=3` stays `Pick 1–3`.
    assert!(
        has_text("Pick 1–3"),
        "QuestionForm with 2 options + custom:true and max_items=3 must allow 'Pick 1–3'"
    );

    // When `custom: false` with only 2 options, `max_items=3` caps cleanly at `Pick 1–2`.
    let mut non_custom_chat = fixture_chat_state();
    if let Some(detail) = non_custom_chat.detail.as_mut() {
        detail.forms = vec![QuestionForm {
            id: "frm_cap".into(),
            title: Some("Cap check".into()),
            fields: vec![
                QuestionField {
                    key: "two_only".into(),
                    field_type: Some("multiselect".into()),
                    title: Some("Pick from two".into()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: true,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: None,
                    min_items: Some(1),
                    max_items: Some(3),
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: Some(vec![
                        QuestionOption {
                            value: "a".into(),
                            label: "Alpha".into(),
                            description: None,
                            group: None,
                            rest: false,
                        },
                        QuestionOption {
                            value: "b".into(),
                            label: "Beta".into(),
                            description: None,
                            group: None,
                            rest: false,
                        },
                    ]),
                    when: Vec::new(),
                },
                QuestionField {
                    key: "floor_check".into(),
                    field_type: Some("multiselect".into()),
                    title: Some("Floor check".into()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: true,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: None,
                    min_items: Some(3),
                    max_items: Some(4),
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: Some(vec![
                        QuestionOption {
                            value: "x".into(),
                            label: "X".into(),
                            description: None,
                            group: None,
                            rest: false,
                        },
                        QuestionOption {
                            value: "y".into(),
                            label: "Y".into(),
                            description: None,
                            group: None,
                            rest: false,
                        },
                    ]),
                    when: Vec::new(),
                },
            ],
            setup: None,
            checkin: false,
            already_done: vec![],
            metadata: None,
        }];
    }
    non_custom_chat.form_drafts.clear();
    if let Some(detail) = non_custom_chat.detail.clone() {
        assert!(non_custom_chat.set_detail(detail));
    }
    let mut cap_h = UiTestHarness::layout_only(
        build_app(
            HostAppState {
                chat: non_custom_chat,
                ..HostAppState::default()
            },
            (1280.0, 900.0),
        ),
        HarnessConfig::default()
            .size(1280.0, 900.0)
            .reduced_motion(true),
    );
    cap_h.settle(8);
    let cap_has_text = |needle: &str| {
        cap_h.runtime().elements().iter().any(|e| {
            !e.exiting
                && (e.text.as_deref().is_some_and(|t| t.contains(needle))
                    || e.label.as_deref().is_some_and(|l| l.contains(needle))
                    || e.accessible_name
                        .as_deref()
                        .is_some_and(|n| n.contains(needle)))
        })
    };
    assert!(
        cap_has_text("Pick 1–2"),
        "custom:false with 2 options and max_items=3 must cap at 'Pick 1–2'"
    );
    assert!(
        !cap_has_text("Pick 1–3"),
        "custom:false with 2 options must never display 'Pick 1–3'"
    );
    assert!(
        cap_has_text("Pick 3"),
        "min_items=3 must preserve validation minimum rather than silently lowering it"
    );

    // A waiting permission request blocks the form until it is answered.
    assert!(!h.a11y_click("chat-q-frm_evening-submit"));
    let waiting = h.state_mut().chat.detail.as_mut().map(|d| {
        let permissions = std::mem::take(&mut d.permissions);
        assert!(!permissions.is_empty());
        permissions
    });
    h.update(|_, _| {});
    h.step_frames(2);

    // Without an answer the form still refuses to send.
    assert!(h.a11y_click("chat-q-frm_evening-submit"));
    assert!(h.state().chat.pending_actions.is_empty());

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
    assert_eq!(
        form_action,
        ChatAction::SubmitFormReply {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            request_id: "frm_evening".into(),
            answers: [("done_tasks".into(), json!(["pr", "stretch"]))].into(),
        }
    );
    // Failure unlocks form so user can resubmit
    h.update(|st, _| st.chat.on_form_reply_failed("frm_evening", "Try again"));
    h.step_frames(2);
    assert!(!h.state().chat.form_drafts["frm_evening"].submitting);
    h.update(move |st, _| {
        if let (Some(d), Some(p)) = (st.chat.detail.as_mut(), waiting) {
            d.permissions = p;
        }
    });
    h.step_frames(2);

    // 3. PermissionRequest: ONLY Allow once & Decline (no Always), locks both buttons while in-flight
    assert!(h.presented("chat-perm-per_cal-once").is_some());
    assert!(h.presented("chat-perm-per_cal-reject").is_some());
    assert!(h.presented("chat-perm-per_cal-always").is_none());

    assert!(h.a11y_click("chat-perm-per_cal-once"));
    // Second click while in-flight must be ignored (buttons disabled)
    assert!(!h.a11y_click("chat-perm-per_cal-reject"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::SubmitPermissionReply {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            request_id: "per_cal".into(),
            decision: PermissionDecision::Once,
        }]
    );

    // Failure unlocks both permission buttons so Decline can now be clicked
    h.update(|st, _| {
        st.chat
            .on_permission_reply_failed("per_cal", "Network timeout")
    });
    h.step_frames(2);
    assert!(h.a11y_click("chat-perm-per_cal-reject"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::SubmitPermissionReply {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            request_id: "per_cal".into(),
            decision: PermissionDecision::Reject,
        }]
    );
}

#[test]
fn pagination_limit_send_while_running_uncertain_block_and_markdown_url_policy() {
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
        d.messages.push(ChatMessage {
            id: "msg_links".into(),
            role: ChatRole::Assistant,
            text: "Check [evil](javascript:alert(1)) or [safe](https://example.com).".into(),
            kind: None,
            language: Some("en".into()),
            attachments: Vec::new(),
            turn: None,
            from_turn: None,
            reason: None,
            action: None,
            at: None,
        });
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

    // 1. Load older messages steps limit from 100 -> 200; failure re-enables; MAX_CHAT_LIMIT hides it
    assert!(h.a11y_click("chat-load-older"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::LoadOlderMessages {
            chat_id: "abcdef0123456789abcdef0123456789".into(),
            limit: 200,
        }]
    );
    h.update(|st, _| st.chat.on_load_older_failed("Temporary error"));
    h.step_frames(2);
    assert!(!h.state().chat.loading_older);

    h.update(|st, _| st.chat.history_limit = MAX_CHAT_LIMIT);
    h.step_frames(2);
    assert!(
        h.presented("chat-load-older").is_none(),
        "Load older messages button must hide once at MAX_CHAT_LIMIT"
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

    // 3. Send stays enabled while reply is Running (interrupts cleanly on server; no dead Stop)
    h.update(|st, _| {
        st.chat.turn_status = ChatTurnStatus::Running {
            label: Some("Updating calendar…".into()),
        };
        st.chat.composer = TextEdit::new("Actually make it 10am");
    });
    h.step_frames(2);
    assert!(h.presented("chat-stop").is_none());
    assert!(h.presented("chat-send").is_some());
    assert!(h.state().chat.can_send());
    assert!(h.a11y_click("chat-send"));
    assert_eq!(
        h.state_mut().chat.take_actions(),
        vec![ChatAction::SendMessage {
            chat_id: Some("abcdef0123456789abcdef0123456789".into()),
            text: "Actually make it 10am".into(),
            attachment_ids: Vec::new(),
        }]
    );

    // 4. Uncertain renders calm neutral status (not red error) and blocks Send
    h.update(|st, _| {
        st.chat.sending = false;
        st.chat.turn_status = ChatTurnStatus::Uncertain { label: None };
    });
    h.step_frames(2);
    assert!(h.presented("chat-uncertain-status").is_some());
    assert!(h.presented("chat-turn-error").is_none());
    assert!(!h.state().chat.can_send());

    // 5. Clicking javascript: link in Markdown emits ZERO OpenExternalUrl actions
    h.click_by_name("evil");
    assert!(
        !h.state()
            .chat
            .pending_actions
            .iter()
            .any(|a| matches!(a, ChatAction::OpenExternalUrl(_))),
        "javascript: link must never emit OpenExternalUrl"
    );
    h.click_by_name("safe");
    assert_eq!(
        h.state().chat.pending_actions.last(),
        Some(&ChatAction::OpenExternalUrl("https://example.com".into()))
    );
}

#[test]
fn floating_quick_chat_focus_trap_escape_and_short_viewport_safety() {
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

    assert!(h.presented("quick-chat-launcher").is_some());
    assert!(h.presented("quick-chat-dot").is_some());
    assert!(h.presented("quick-chat-drawer").is_none());

    h.click_by_key("quick-chat-launcher");
    h.settle(10);
    assert!(h.state().chat.quick_chat_open);
    assert!(!h.state().chat.quick_chat_unread);
    assert!(h.presented("quick-chat-drawer").is_some());
    h.assert_a11y_no_horizontal_overflow();

    // Phone touch target check: Close, New, Attach, Send >= 44pt height
    for key in [
        "quick-chat-drawer-close",
        "qc-new-btn",
        "qc-attach",
        "qc-send",
    ] {
        let (rect, _) = h
            .presented(key)
            .unwrap_or_else(|| panic!("expected {key} to be presented"));
        assert!(
            rect[3] >= 43.5,
            "phone touch target {key} should be >= 44pt tall, got {}",
            rect[3]
        );
    }

    // Focus trap: background button must be inert while modal drawer is open
    let bg_before = h.state().background_clicks;
    assert!(!h.a11y_click("host-bg-btn"));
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

    // Short viewports (844x390 landscape & 390x480 keyboard-open): composer MUST stay inside viewport
    for (label, size) in [
        ("landscape-844x390", (844.0, 390.0)),
        ("keyboard-390x480", (390.0, 480.0)),
    ] {
        let mut short_chat = fixture_chat_state();
        short_chat.quick_chat_open = true;
        let st = HostAppState {
            style: StyleKind::Soft,
            night: NightScheme::Starry,
            is_night: true,
            locale: Locale::En,
            chat: short_chat,
            show_quick_chat: true,
            ..HostAppState::default()
        };
        let mut sh = UiTestHarness::layout_only(
            build_app(st, size),
            HarnessConfig::default()
                .size(size.0, size.1)
                .dark(true)
                .reduced_motion(true),
        );
        sh.settle(10);
        sh.assert_a11y_no_horizontal_overflow();
        let (input_rect, _) = sh
            .presented("qc-input")
            .unwrap_or_else(|| panic!("{label}: qc-input must be presented"));
        let (send_rect, _) = sh
            .presented("qc-send")
            .unwrap_or_else(|| panic!("{label}: qc-send must be presented"));
        assert!(
            input_rect[1] >= 0.0 && input_rect[1] + input_rect[3] <= size.1 + 1.5,
            "{label}: qc-input overflows vertically (rect={input_rect:?}, vh={})",
            size.1
        );
        assert!(
            send_rect[1] >= 0.0 && send_rect[1] + send_rect[3] <= size.1 + 1.5,
            "{label}: qc-send overflows vertically (rect={send_rect:?}, vh={})",
            size.1
        );
    }
}

#[test]
fn theme_sweep_soft_morning_en_pixel_grass_zh_soft_starry_and_pixel_night() {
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
            "pixel-night-en",
            StyleKind::Pixel,
            DayScheme::GrassBlock,
            NightScheme::GrassBlock,
            true,
            Locale::En,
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

#[test]
fn desktop_scrollbar_drag_reveals_jump_to_latest() {
    let mut chat = fixture_chat_state();
    if let Some(d) = chat.detail.as_mut() {
        for i in 0..16 {
            let mut m = d.messages[i % 2].clone();
            m.id = format!("scroll_filler_{i}");
            d.messages.insert(0, m);
        }
    }
    let state = HostAppState {
        style: StyleKind::Soft,
        day: DayScheme::Warm,
        night: NightScheme::Starry,
        is_night: false,
        locale: Locale::En,
        chat,
        ..HostAppState::default()
    };
    let mut h = UiTestHarness::layout_only(
        build_app(state, (1280.0, 900.0)),
        HarnessConfig::default()
            .size(1280.0, 900.0)
            .reduced_motion(true),
    );
    h.settle(15);

    assert!(h.presented("chat-jump-latest").is_none());
    let hit = h
        .presented("chat-transcript-scroll-scrollbar-hit")
        .expect("desktop chat scrollbar hit strip")
        .0;
    let cx = hit[0] + hit[2] * 0.5;
    let near_top = hit[1] + 24.0;
    // Track click near the top jumps up via `tx.scroll_bar_to` (classified as `Direct`).
    h.runtime_mut().pointer_down(cx, near_top);
    h.settle(10);
    h.runtime_mut().pointer_up(cx, near_top);
    h.settle(15);

    assert!(
        h.state().chat.transcript_scrolled_up,
        "dragging/clicking desktop scrollbar upward must set transcript_scrolled_up"
    );
    assert!(
        h.presented("chat-jump-latest").is_some(),
        "desktop scrollbar jump must reveal chat-jump-latest"
    );
}

#[test]
fn help_pill_guide_and_jump_to_latest_pill_work_without_overflow() {
    // 1. On phone (`390x844`) with active messages, the intro prompt & "What can I ask?" pill
    //    collapse so messages start higher above the fold, while Jump to latest works cleanly.
    let mut chat = fixture_chat_state();
    if let Some(d) = chat.detail.as_mut() {
        for i in 0..12 {
            let mut m = d.messages[i % 2].clone();
            m.id = format!("filler_{i}");
            d.messages.insert(0, m);
        }
    }
    let state = HostAppState {
        style: StyleKind::Soft,
        day: DayScheme::Warm,
        night: NightScheme::Starry,
        is_night: false,
        locale: Locale::En,
        chat,
        ..HostAppState::default()
    };
    let mut h = UiTestHarness::layout_only(
        build_app(state, (390.0, 844.0)),
        HarnessConfig::default()
            .size(390.0, 844.0)
            .reduced_motion(true),
    );
    h.settle(10);

    assert!(h.presented("chat-help-btn").is_some());
    assert!(
        h.presented("chat-jump-latest").is_none(),
        "the pill must stay away while the newest message is on screen"
    );
    for _ in 0..3 {
        h.runtime_mut().wheel(195.0, 400.0, 300.0);
        h.settle(10);
    }
    assert!(h.state().chat.transcript_scrolled_up);
    assert!(h.presented("chat-jump-latest").is_some());
    h.assert_a11y_no_horizontal_overflow();

    // Clicking Jump to latest dismisses the pill cleanly
    h.click_by_key("chat-jump-latest");
    h.settle(30);
    assert!(!h.state().chat.transcript_scrolled_up);
    assert!(
        h.presented("chat-jump-latest").is_none(),
        "expected chat-jump-latest gone, got {:?}",
        h.presented("chat-jump-latest"),
    );

    // 2. On phone with an empty conversation (and on desktop), (? What can I ask?) renders,
    //    reveals starter chips, and clicking a starter populates composer and closes the guide.
    let mut empty_chat = ChatViewState::new();
    empty_chat.list.connected = true;
    let empty_state = HostAppState {
        style: StyleKind::Soft,
        day: DayScheme::Warm,
        night: NightScheme::Starry,
        is_night: false,
        locale: Locale::En,
        chat: empty_chat,
        ..HostAppState::default()
    };
    let mut eh = UiTestHarness::layout_only(
        build_app(empty_state, (390.0, 844.0)),
        HarnessConfig::default()
            .size(390.0, 844.0)
            .reduced_motion(true),
    );
    eh.settle(10);

    assert!(eh.presented("chat-help-btn").is_some());
    assert!(eh.presented("chat-help-guide").is_none());
    eh.assert_a11y_no_horizontal_overflow();

    assert!(eh.a11y_click("chat-help-btn"));
    eh.settle(6);
    assert!(eh.state().chat.help_guide_open);
    assert!(eh.presented("chat-help-guide").is_some());
    assert!(eh.presented("chat-guide-starter-0").is_some());
    eh.assert_a11y_no_horizontal_overflow();

    assert!(eh.a11y_click("chat-guide-starter-0"));
    eh.settle(6);
    assert!(!eh.state().chat.help_guide_open);
    assert_eq!(eh.state().chat.composer.text, "Plan my day");
}

#[test]
fn secretary_speech_bubble_tails_render_for_messages_forms_permissions_and_cards_without_overflow()
{
    let build_rich_chat = || {
        let mut chat = fixture_chat_state();
        if let Some(d) = chat.detail.as_mut() {
            d.messages.push(ChatMessage {
                id: "act_task_1".into(),
                role: ChatRole::Assistant,
                text: "Prepare Atlas slides".into(),
                kind: Some(ChatMessageKind::Action),
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: Some("t1".into()),
                reason: None,
                action: Some(ChatActionReceipt {
                    operation: "added".into(),
                    target: "task".into(),
                    setting: None,
                    value: None,
                    seq: None,
                    state: None,
                    source: None,
                    target_ref: None,
                }),
                at: None,
            });
            d.messages.push(ChatMessage {
                id: "act_setting_4".into(),
                role: ChatRole::Assistant,
                text: String::new(),
                kind: Some(ChatMessageKind::Action),
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: Some("t1".into()),
                reason: None,
                action: Some(ChatActionReceipt {
                    operation: "updated".into(),
                    target: "setting".into(),
                    setting: Some("day_scheme".into()),
                    value: Some(json!("picnic")),
                    seq: Some(4),
                    state: Some("saved".into()),
                    source: None,
                    target_ref: None,
                }),
                at: None,
            });
            d.forms = vec![QuestionForm {
                id: "frm_tail".into(),
                title: Some("Tidy up this week's tasks".into()),
                fields: vec![QuestionField {
                    key: "choice".into(),
                    field_type: Some("select".into()),
                    title: Some("Pick one".into()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: true,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: None,
                    min_items: None,
                    max_items: None,
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: Some(vec![QuestionOption {
                        value: "walk".into(),
                        label: "Gentle walk".into(),
                        description: None,
                        group: None,
                        rest: false,
                    }]),
                    when: Vec::new(),
                }],
                setup: None,
                checkin: false,
                already_done: vec![],
                metadata: None,
            }];
            d.permissions = vec![PermissionRequest {
                id: "per_tail".into(),
                action: "Add Atlas Review to your calendar".into(),
                resources: vec!["calendar.sqlite · 2026-10-14".into()],
            }];
        }
        chat
    };

    let viewports = [
        ("soft-desktop", StyleKind::Soft, (1280.0, 900.0), false),
        ("pixel-desktop", StyleKind::Pixel, (1280.0, 900.0), false),
        ("soft-phone", StyleKind::Soft, (390.0, 844.0), false),
        ("pixel-phone", StyleKind::Pixel, (390.0, 844.0), false),
        ("soft-quick-390x480", StyleKind::Soft, (390.0, 480.0), true),
        (
            "pixel-quick-844x390",
            StyleKind::Pixel,
            (844.0, 390.0),
            true,
        ),
    ];

    for (label, style, size, quick) in viewports {
        let mut chat = build_rich_chat();
        chat.quick_chat_open = quick;
        let prefix = if quick { "qc" } else { "chat" };
        let state = HostAppState {
            style,
            day: if style == StyleKind::Pixel {
                DayScheme::Picnic
            } else {
                DayScheme::Warm
            },
            night: NightScheme::Starry,
            is_night: false,
            locale: Locale::En,
            chat,
            show_quick_chat: quick,
            ..HostAppState::default()
        };
        let mut h = UiTestHarness::layout_only(
            build_app(state, size),
            HarnessConfig::default()
                .size(size.0, size.1)
                .reduced_motion(true),
        );
        h.settle(10);
        h.assert_a11y_no_horizontal_overflow();

        // Avatar-paired speech-bubble rows must be mounted for QuestionForm, PermissionRequest,
        // ChatSettings claim card, ActionReceipt card, and secretary Markdown message.
        for key in [
            format!("{prefix}-msg-msg_md"),
            format!("{prefix}-action-act_task_1"),
            format!("{prefix}-setting-4"),
            format!("{prefix}-form-row-frm_tail"),
            format!("{prefix}-q-frm_tail"),
            format!("{prefix}-perm-row-per_tail"),
            format!("{prefix}-perm-per_tail"),
        ] {
            assert!(
                h.presented(&key).is_some(),
                "{label}: expected speech-bubble element `{key}` to be presented"
            );
        }
    }
}

#[test]
fn wave_2c_chat_bubble_widths_spacing_accent_bar_and_send_heights() {
    let build_sample = || {
        let mut chat = ChatViewState::new();
        chat.apply_list(serde_json::from_str(CHAT_LIST_FIXTURE).expect("parse chat_list.json"));
        chat.apply_detail(ChatDetailResponse {
            chat: "abcdef0123456789abcdef0123456789".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Idle,
            label: String::new(),
            language: Some("en".into()),
            secretary_name: Some("Aria".into()),
            unread: false,
            reservation_required: None,
            action_history_unavailable: false,
            history_limited: false,
            messages: vec![
                ChatMessage {
                    id: "u1".into(),
                    role: ChatRole::User,
                    text: "Quick note one for today with enough words to stay readable.".into(),
                    kind: None,
                    language: Some("en".into()),
                    attachments: Vec::new(),
                    turn: None,
                    from_turn: None,
                    reason: None,
                    action: None,
                    at: None,
                },
                ChatMessage {
                    id: "u2".into(),
                    role: ChatRole::User,
                    text: "Second consecutive note from me.".into(),
                    kind: None,
                    language: Some("en".into()),
                    attachments: Vec::new(),
                    turn: None,
                    from_turn: None,
                    reason: None,
                    action: None,
                    at: None,
                },
                ChatMessage {
                    id: "a1".into(),
                    role: ChatRole::Assistant,
                    text: "Got both! Here is a longer reply from your secretary so we can verify the 540pt desktop bubble width cap stays enforced cleanly across wide screens.".into(),
                    kind: None,
                    language: Some("en".into()),
                    attachments: Vec::new(),
                    turn: None,
                    from_turn: None,
                    reason: None,
                    action: None,
                    at: None,
                },
            ],
            forms: Vec::new(),
            permissions: Vec::new(),
        });
        chat
    };

    let mut desktop = UiTestHarness::layout_only(
        build_app(
            HostAppState {
                chat: build_sample(),
                ..HostAppState::default()
            },
            (1280.0, 720.0),
        ),
        HarnessConfig::default()
            .size(1280.0, 720.0)
            .reduced_motion(true),
    );
    desktop.settle(8);

    // 1. Selected sidebar row carries a 3pt accent leading bar.
    let (accent_bar, _) = desktop
        .presented("chat-item-accent-bar")
        .expect("chat-item-accent-bar");
    assert!(
        (accent_bar[2] - 3.0).abs() < 0.25,
        "selected sidebar row leading bar should be 3pt wide, got {}",
        accent_bar[2]
    );

    // 2. Grouped same-speaker bubbles sit 6pt apart; speaker changes sit 16pt apart.
    let (u1, _) = desktop.presented("chat-msg-u1").expect("u1");
    let (u2, _) = desktop.presented("chat-msg-u2").expect("u2");
    let (a1, _) = desktop.presented("chat-msg-a1").expect("a1");
    let same_gap = u2[1] - (u1[1] + u1[3]);
    let speaker_gap = a1[1] - (u2[1] + u2[3]);
    assert!(
        (same_gap - 6.0).abs() < 0.5,
        "expected 6pt gap between consecutive user bubbles, got {same_gap}"
    );
    assert!(
        (speaker_gap - 16.0).abs() < 0.5,
        "expected 16pt gap between speakers, got {speaker_gap}"
    );

    // 3. Desktop Send button is 40pt high and short exchange shows no phantom scrollbar.
    let (send_d, _) = desktop.presented("chat-send").expect("chat-send");
    assert!(
        send_d[3] >= 40.0,
        "desktop send button should be >= 40pt high, got {}",
        send_d[3]
    );
    if let Some((_, op)) = desktop.presented("chat-transcript-scroll-scrollbar-hit") {
        assert!(
            op < 0.01,
            "short chat exchange must not show a phantom scrollbar (opacity={op})"
        );
    }

    // 4. Phone Send button is 44pt high.
    let mut phone = UiTestHarness::layout_only(
        build_app(
            HostAppState {
                chat: build_sample(),
                ..HostAppState::default()
            },
            (390.0, 844.0),
        ),
        HarnessConfig::default()
            .size(390.0, 844.0)
            .reduced_motion(true),
    );
    phone.settle(8);
    let (send_p, _) = phone.presented("chat-send").expect("phone chat-send");
    assert!(
        send_p[3] >= 44.0,
        "phone send button should be >= 44pt high, got {}",
        send_p[3]
    );
}
