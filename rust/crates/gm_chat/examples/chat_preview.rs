//! GoodMorning Secretary Chat & Floating Quick Chat 2x HiDPI Preview Renderer (`gm_chat`).
//!
//! Renders 5 crisp 2x HiDPI showcase PNGs into an output directory passed as CLI argument 1
//! (defaults to `$TMPDIR/gm-chat-previews`):
//!   1. `chat-desktop-soft-morning-en.png` (`1280x900`, Full Chat with sidebar, Markdown,
//!      QuestionForm with checkmark & Extra badge, Permission card with neutral Decline & friendly
//!      resource label, Soft Morning Sky Day, EN)
//!   2. `chat-desktop-pixel-picnic-zh.png` (`1280x900`, Full Chat with attachments, high-contrast
//!      status labels, uploading hint & queued banner, Pixel Picnic Day, `zh-CN`)
//!   3. `chat-quick-drawer-soft-starry-en.png` (`390x844`, Phone Quick Chat drawer open with
//!      merged single header row & 44pt touch targets, Soft Starry Night, EN)
//!   4. `chat-phone-full-soft-morning-en.png` (`390x844`, Phone Full Chat with Question &
//!      Permission cards, Soft Morning Sky Day, EN)
//!   5. `chat-desktop-pixel-night-en.png` (`1280x900`, Pixel Grass Block Night Full Chat with
//!      pending tap-confirm Settings card, EN)
//!
//! Usage:
//!   WGPU_ADAPTER_NAME=llvmpipe cargo run --manifest-path rust/Cargo.toml -p gm_chat \
//!     --features tooling --example chat_preview -- "$OUT_DIR"

use std::path::{Path, PathBuf};

use gm_chat::{
    ActivityKind, ActivityPill, AttachmentUploadState, ChatTurnStatus, ChatViewState, FullChatView,
    PendingAttachment, QuickChatView, SettingClaimStatus,
};
use gm_core::appearance::EditionKind;
use gm_core::chat::{
    ChatActionReceipt, ChatAttachment, ChatDetailResponse, ChatListResponse, ChatMessage,
    ChatMessageKind, ChatMode, ChatRole, ChatRunState, ChatSummary, PermissionRequest,
    QuestionField, QuestionForm, QuestionOption,
};
use gm_ui::assets::{self, AssetRegistry};
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use gm_ui::theme::{DayScheme, Locale, NightScheme, StyleKind, Theme};
use gm_ui::widgets::{Badge, BadgeTone, BentoCard};
use rune::{App, AppSpec, Cx, El, TextEdit, col, el, row, spacer, text};
use serde_json::json;

enum PreviewMode {
    FullChat,
    QuickChatOverBriefing,
}

struct PreviewState {
    mode: PreviewMode,
    style: StyleKind,
    day: DayScheme,
    night: NightScheme,
    is_night: bool,
    locale: Locale,
    chat: ChatViewState,
    assets: Option<AssetRegistry>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            mode: PreviewMode::FullChat,
            style: StyleKind::Soft,
            day: DayScheme::MorningSky,
            night: NightScheme::Starry,
            is_night: false,
            locale: Locale::En,
            chat: ChatViewState::new(),
            assets: None,
        }
    }
}

fn preview_view(s: &PreviewState, cx: &mut Cx<PreviewState>) -> El {
    let theme = Theme::resolve(s.style, s.day, s.night, s.is_night);
    let viewport = cx.window_size();
    let reg = s.assets.as_ref();

    match s.mode {
        PreviewMode::FullChat => FullChatView::new(&theme, s.locale, viewport)
            .assets(reg)
            .reduced_motion(true)
            .build(
                &s.chat,
                |st: &mut PreviewState| &mut st.chat,
                |st: &mut PreviewState, act| st.chat.push_action(act),
            ),
        PreviewMode::QuickChatOverBriefing => {
            let bg = col()
                .key("briefing-backdrop")
                .w_full()
                .h_full()
                .padding(16.0)
                .gap(12.0)
                .fill(theme.canvas)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .child(
                            text("GoodNight")
                                .font(theme.font_wordmark(s.locale))
                                .color(theme.ink),
                        )
                        .child(spacer())
                        .child(
                            Badge::new("Starry", &theme, s.locale)
                                .tone(BadgeTone::Accent)
                                .build(),
                        ),
                )
                .child(
                    BentoCard::new("Evening Weather", &theme, s.locale)
                        .eyebrow("LONDON · 21:30")
                        .badge("14°C Clear", BadgeTone::Success)
                        .accent_bar(theme.accent)
                        .build(
                            text("Calm starry evening with light breeze. Tomorrow morning starts bright at 11°C.")
                                .font(theme.font_body())
                                .color(theme.muted)
                                .wrap(),
                        )
                        .w_full(),
                )
                .child(
                    BentoCard::new("Tomorrow's First Block", &theme, s.locale)
                        .eyebrow("09:30 – 10:30")
                        .badge("2 tasks", BadgeTone::Neutral)
                        .build(
                            text("Architecture Sync & review Rune UI polish notes.")
                                .font(theme.font_body())
                                .color(theme.muted)
                                .wrap(),
                        )
                        .w_full(),
                );

            let overlay = QuickChatView::new(&theme, s.locale, viewport)
                .assets(reg)
                .reduced_motion(true)
                .build_overlay(
                    &s.chat,
                    |st: &mut PreviewState| &mut st.chat,
                    |st: &mut PreviewState, act| st.chat.push_action(act),
                );

            el().w_full().h_full().child(bg).child(overlay)
        }
    }
}

fn state_soft_morning_en() -> PreviewState {
    let mut chat = ChatViewState::new();
    chat.apply_list(ChatListResponse {
        default_mode: "secretary".into(),
        connected: true,
        timezone: Some("Europe/London".into()),
        theme: EditionKind::Gm,
        secretary_name: Some("Clara".into()),
        avatar: "f1".into(),
        avatars: Vec::new(),
        chats: vec![
            ChatSummary {
                id: "chat_sat_plan".into(),
                mode: ChatMode::Secretary,
                title: "Plan Saturday & review tasks".into(),
                title_pending: false,
                unread: false,
                created: Some(1_791_619_200.0),
                active: 1_791_619_200.0,
            },
            ChatSummary {
                id: "chat_evening_checkin".into(),
                mode: ChatMode::Secretary,
                title: "Friday evening check-in".into(),
                title_pending: false,
                unread: true,
                created: Some(1_791_560_400.0),
                active: 1_791_560_400.0,
            },
            ChatSummary {
                id: "chat_theme".into(),
                mode: ChatMode::Secretary,
                title: "Morning Sky theme tweak".into(),
                title_pending: false,
                unread: false,
                created: Some(1_791_482_100.0),
                active: 1_791_482_100.0,
            },
        ],
    });

    chat.apply_detail(ChatDetailResponse {
        chat: "chat_sat_plan".into(),
        mode: ChatMode::Secretary,
        state: ChatRunState::Waiting,
        label: "Clara needs your answer".into(),
        language: Some("en".into()),
        secretary_name: Some("Clara".into()),
        unread: false,
        reservation_required: Some(false),
        action_history_unavailable: false,
        history_limited: true,
        messages: vec![ChatMessage {
            id: "m2".into(),
            role: ChatRole::Assistant,
            text: "### Saturday Draft\n\n- **09:30** Park run while skies are clear (`17°C`)\n- **11:00** Review `gm_chat` Rune views & 2x previews".into(),
            kind: None,
            language: Some("en".into()),
            attachments: Vec::new(),
            turn: Some("t1".into()),
            from_turn: None,
            reason: None,
            action: None,
            at: None,
        }],
        forms: vec![QuestionForm {
            id: "frm_sat".into(),
            title: Some("Tidy up this week's tasks".into()),
            fields: vec![QuestionField {
                key: "keep".into(),
                field_type: Some("multiselect".into()),
                title: Some("Which items should stay on Saturday?".into()),
                description: None,
                placeholder: Some("Or add another Saturday errand…".into()),
                format: None,
                required: true,
                hidden: false,
                custom: true,
                custom_first: false,
                tidy: true,
                default: Some(json!(["groceries"])),
                min_items: Some(1),
                max_items: Some(3),
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: Some(vec![
                    QuestionOption {
                        value: "groceries".into(),
                        label: "Farmers market & coffee beans".into(),
                        description: Some("Morning errand before 11:00".into()),
                        group: None,
                        rest: false,
                    },
                    QuestionOption {
                        value: "gym".into(),
                        label: "Strength training".into(),
                        description: Some("Marked as optional recovery".into()),
                        group: None,
                        rest: true,
                    },
                ]),
                when: Vec::new(),
            }],
            setup: None,
            checkin: true,
            metadata: None,
        }],
        permissions: vec![PermissionRequest {
            id: "per_cal".into(),
            action: "Add \"Saturday Park Run\" (09:30–10:15) to your approved calendar".into(),
            resources: vec!["calendar.sqlite · 2026-10-10".into()],
        }],
    });

    chat.activities.push(ActivityPill {
        id: "act1".into(),
        kind: ActivityKind::Calendar,
        label: "Checked calendar".into(),
        detail: Some("Found 0 conflicts on Saturday morning".into()),
        active: false,
    });
    chat.activities.push(ActivityPill {
        id: "act2".into(),
        kind: ActivityKind::Tasks,
        label: "Reviewed 4 open tasks".into(),
        detail: None,
        active: false,
    });

    PreviewState {
        mode: PreviewMode::FullChat,
        style: StyleKind::Soft,
        day: DayScheme::MorningSky,
        night: NightScheme::Starry,
        is_night: false,
        locale: Locale::En,
        chat,
        assets: None,
    }
}

fn state_desktop_pixel_picnic_zh() -> PreviewState {
    let mut chat = ChatViewState::new();
    chat.apply_list(ChatListResponse {
        default_mode: "secretary".into(),
        connected: true,
        timezone: Some("Asia/Shanghai".into()),
        theme: EditionKind::Gm,
        secretary_name: Some("小安".into()),
        avatar: "f1".into(),
        avatars: Vec::new(),
        chats: vec![
            ChatSummary {
                id: "chat_picnic_zh".into(),
                mode: ChatMode::Secretary,
                title: "周末野餐清单与行程".into(),
                title_pending: false,
                unread: false,
                created: Some(1_791_620_000.0),
                active: 1_791_620_000.0,
            },
            ChatSummary {
                id: "chat_zh_2".into(),
                mode: ChatMode::Secretary,
                title: "切换为野餐像素主题".into(),
                title_pending: false,
                unread: true,
                created: Some(1_791_530_000.0),
                active: 1_791_530_000.0,
            },
            ChatSummary {
                id: "chat_zh_3".into(),
                mode: ChatMode::Secretary,
                title: "每周复盘与待办整理".into(),
                title_pending: false,
                unread: false,
                created: Some(1_791_450_000.0),
                active: 1_791_450_000.0,
            },
        ],
    });

    chat.apply_detail(ChatDetailResponse {
        chat: "chat_picnic_zh".into(),
        mode: ChatMode::Secretary,
        state: ChatRunState::Idle,
        label: String::new(),
        language: Some("zh-CN".into()),
        secretary_name: Some("小安".into()),
        unread: false,
        reservation_required: Some(false),
        action_history_unavailable: false,
        history_limited: true,
        messages: vec![
            ChatMessage {
                id: "zh_1".into(),
                role: ChatRole::User,
                text: "帮我整理周日野餐的食材清单，顺便看看这份预算表。".into(),
                kind: None,
                language: Some("zh-CN".into()),
                attachments: vec![
                    ChatAttachment {
                        id: "att_menu_1".into(),
                        name: "周末野餐预算.pdf".into(),
                        size: 245_760,
                        mime: Some("application/pdf".into()),
                        removed: false,
                    },
                    ChatAttachment {
                        id: "att_note_2".into(),
                        name: "公园路线备注.txt".into(),
                        size: 3_420,
                        mime: Some("text/plain".into()),
                        removed: false,
                    },
                ],
                turn: Some("zt1".into()),
                from_turn: None,
                reason: None,
                action: None,
                at: None,
            },
            ChatMessage {
                id: "zh_2".into(),
                role: ChatRole::Assistant,
                text: "### 野餐准备清单\n\n- **饮品与水果：** 气泡水、草莓、冰镇乌龙茶\n- **装备检查：** 野餐垫、防晒喷雾、垃圾袋（预计 `21°C` 晴朗微风）\n\n> 已同步加入待办，并为你准备好主题切换确认卡片！".into(),
                kind: None,
                language: Some("zh-CN".into()),
                attachments: Vec::new(),
                turn: Some("zt1".into()),
                from_turn: None,
                reason: None,
                action: None,
                at: None,
            },
            ChatMessage {
                id: "zh_setting_1".into(),
                role: ChatRole::Assistant,
                text: String::new(),
                kind: Some(ChatMessageKind::Action),
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: Some("zt1".into()),
                reason: None,
                action: Some(ChatActionReceipt {
                    operation: "updated".into(),
                    target: "setting".into(),
                    setting: Some("day_scheme".into()),
                    value: Some(json!("picnic")),
                    seq: Some(3),
                    state: Some("saved".into()),
                    source: None,
                    target_ref: None,
                }),
                at: None,
            },
        ],
        forms: Vec::new(),
        permissions: Vec::new(),
    });

    chat.setting_claims.insert(
        ("chat_picnic_zh".into(), 3),
        SettingClaimStatus::Claimed("Done on this device.".into()),
    );
    chat.turn_status = ChatTurnStatus::Queued {
        position: 1,
        depth: 2,
    };
    chat.pending_attachments.push(PendingAttachment {
        id: "staged_photo".into(),
        name: "公园草坪照片.png".into(),
        size: 1_640_000,
        mime: Some("image/png".into()),
        state: AttachmentUploadState::Uploading { progress: 0.68 },
        preview: None,
    });
    chat.pending_attachments.push(PendingAttachment {
        id: "staged_list".into(),
        name: "零食补货.txt".into(),
        size: 1_850,
        mime: Some("text/plain".into()),
        state: AttachmentUploadState::Uploaded,
        preview: None,
    });
    chat.composer = TextEdit::new("再加一项：带蓝牙小音箱和湿纸巾");

    PreviewState {
        mode: PreviewMode::FullChat,
        style: StyleKind::Pixel,
        day: DayScheme::Picnic,
        night: NightScheme::Picnic,
        is_night: false,
        locale: Locale::Zh,
        chat,
        assets: None,
    }
}

fn state_quick_drawer_soft_starry_en() -> PreviewState {
    let mut chat = ChatViewState::new();
    chat.quick_chat_open = true;
    chat.apply_list(ChatListResponse {
        default_mode: "secretary".into(),
        connected: true,
        timezone: Some("Europe/London".into()),
        theme: EditionKind::Gn,
        secretary_name: Some("Clara".into()),
        avatar: "f1".into(),
        avatars: Vec::new(),
        chats: vec![ChatSummary {
            id: "qc_night".into(),
            mode: ChatMode::Secretary,
            title: "Quick evening check".into(),
            title_pending: false,
            unread: false,
            created: Some(1_791_640_000.0),
            active: 1_791_640_000.0,
        }],
    });
    chat.apply_detail(ChatDetailResponse {
        chat: "qc_night".into(),
        mode: ChatMode::Secretary,
        state: ChatRunState::Idle,
        label: String::new(),
        language: Some("en".into()),
        secretary_name: Some("Clara".into()),
        unread: false,
        reservation_required: Some(false),
        action_history_unavailable: false,
        history_limited: false,
        messages: vec![
            ChatMessage {
                id: "qm1".into(),
                role: ChatRole::User,
                text: "Remind me to pack my umbrella for tomorrow morning.".into(),
                kind: None,
                language: Some("en".into()),
                attachments: Vec::new(),
                turn: Some("qt1".into()),
                from_turn: None,
                reason: None,
                action: None,
                at: None,
            },
            ChatMessage {
                id: "qm2".into(),
                role: ChatRole::Assistant,
                text: "All set! Added **Pack umbrella** for `08:15` tomorrow before your commute."
                    .into(),
                kind: None,
                language: Some("en".into()),
                attachments: Vec::new(),
                turn: Some("qt1".into()),
                from_turn: None,
                reason: None,
                action: None,
                at: None,
            },
            ChatMessage {
                id: "qm3".into(),
                role: ChatRole::Assistant,
                text: "Pack umbrella".into(),
                kind: Some(ChatMessageKind::Action),
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: Some("qt1".into()),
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
            },
        ],
        forms: Vec::new(),
        permissions: Vec::new(),
    });
    chat.starter_prompts = vec!["Tomorrow's weather".into(), "Sleep reminder".into()];

    PreviewState {
        mode: PreviewMode::QuickChatOverBriefing,
        style: StyleKind::Soft,
        day: DayScheme::MorningSky,
        night: NightScheme::Starry,
        is_night: true,
        locale: Locale::En,
        chat,
        assets: None,
    }
}

fn state_desktop_pixel_night_en() -> PreviewState {
    let mut chat = ChatViewState::new();
    chat.remember_owned_turn("turn_night_1");
    chat.apply_list(ChatListResponse {
        default_mode: "secretary".into(),
        connected: true,
        timezone: Some("Europe/London".into()),
        theme: EditionKind::Gn,
        secretary_name: Some("Clara".into()),
        avatar: "f1".into(),
        avatars: Vec::new(),
        chats: vec![
            ChatSummary {
                id: "chat_night_link".into(),
                mode: ChatMode::Secretary,
                title: "Link Android phone & night theme".into(),
                title_pending: false,
                unread: false,
                created: Some(1_791_650_000.0),
                active: 1_791_650_000.0,
            },
            ChatSummary {
                id: "chat_night_prev".into(),
                mode: ChatMode::Secretary,
                title: "Weekly letter recap".into(),
                title_pending: false,
                unread: true,
                created: Some(1_791_590_000.0),
                active: 1_791_590_000.0,
            },
        ],
    });
    chat.apply_detail(ChatDetailResponse {
        chat: "chat_night_link".into(),
        mode: ChatMode::Secretary,
        state: ChatRunState::Idle,
        label: String::new(),
        language: Some("en".into()),
        secretary_name: Some("Clara".into()),
        unread: false,
        reservation_required: Some(false),
        action_history_unavailable: false,
        history_limited: false,
        messages: vec![
            ChatMessage {
                id: "pn1".into(),
                role: ChatRole::User,
                text: "Switch my night theme to Grass Block Pixel and link my Pixel phone with code 482-910.".into(),
                kind: None,
                language: Some("en".into()),
                attachments: Vec::new(),
                turn: Some("turn_night_1".into()),
                from_turn: None,
                reason: None,
                action: None,
                at: None,
            },
            ChatMessage {
                id: "pn2".into(),
                role: ChatRole::Assistant,
                text: "Done switching your night scheme to **Grass Block**! Tap the confirmation card below when you're ready to link your phone.".into(),
                kind: None,
                language: Some("en".into()),
                attachments: Vec::new(),
                turn: Some("turn_night_1".into()),
                from_turn: None,
                reason: None,
                action: None,
                at: None,
            },
            ChatMessage {
                id: "pn_s1".into(),
                role: ChatRole::Assistant,
                text: String::new(),
                kind: Some(ChatMessageKind::Action),
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: Some("turn_night_1".into()),
                reason: None,
                action: Some(ChatActionReceipt {
                    operation: "updated".into(),
                    target: "setting".into(),
                    setting: Some("night_scheme".into()),
                    value: Some(json!("grass-block")),
                    seq: Some(1),
                    state: Some("saved".into()),
                    source: None,
                    target_ref: None,
                }),
                at: None,
            },
            ChatMessage {
                id: "pn_s2".into(),
                role: ChatRole::Assistant,
                text: String::new(),
                kind: Some(ChatMessageKind::Action),
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: Some("turn_night_1".into()),
                reason: None,
                action: Some(ChatActionReceipt {
                    operation: "updated".into(),
                    target: "setting".into(),
                    setting: Some("link_phone".into()),
                    value: Some(json!("482-910")),
                    seq: Some(2),
                    state: Some("open".into()),
                    source: None,
                    target_ref: None,
                }),
                at: None,
            },
        ],
        forms: Vec::new(),
        permissions: Vec::new(),
    });

    PreviewState {
        mode: PreviewMode::FullChat,
        style: StyleKind::Pixel,
        day: DayScheme::GrassBlock,
        night: NightScheme::GrassBlock,
        is_night: true,
        locale: Locale::En,
        chat,
        assets: None,
    }
}

fn render_preview(
    out_dir: &Path,
    filename: &str,
    size: (f32, f32),
    build_state: impl FnOnce() -> PreviewState + 'static,
) {
    let mut spec = AppSpec::new(
        "GoodMorning Chat Preview",
        size,
        PreviewState::default,
        preview_view,
    );
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(|s: &mut PreviewState, waker| {
        s.assets = Some(AssetRegistry::load(waker, ""));
    });

    let state = build_state();
    let is_night = state.is_night;
    let app = App::new(spec).init(move || state);
    let mut harness = UiTestHarness::new(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .scale(2.0)
            .dark(is_night)
            .reduced_motion(true),
    )
    .expect("create UiTestHarness for chat preview");

    if let Some(reg) = &harness.state().assets {
        reg.wait_ready();
        reg.desk_anim.pause();
        reg.desk_anim.seek_frame(12);
    }
    harness.step_frames(6);

    let out_path = out_dir.join(filename);
    let (w, h, bytes) = harness.save_png(&out_path).expect("save chat preview PNG");
    println!("rendered {} ({w}x{h}, {bytes} bytes)", out_path.display());
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-chat-previews"));
    std::fs::create_dir_all(&out_dir).expect("create preview output dir");

    render_preview(
        &out_dir,
        "chat-desktop-soft-morning-en.png",
        (1280.0, 900.0),
        state_soft_morning_en,
    );
    render_preview(
        &out_dir,
        "chat-desktop-pixel-picnic-zh.png",
        (1280.0, 900.0),
        state_desktop_pixel_picnic_zh,
    );
    render_preview(
        &out_dir,
        "chat-quick-drawer-soft-starry-en.png",
        (390.0, 844.0),
        state_quick_drawer_soft_starry_en,
    );
    render_preview(
        &out_dir,
        "chat-phone-full-soft-morning-en.png",
        (390.0, 844.0),
        state_soft_morning_en,
    );
    render_preview(
        &out_dir,
        "chat-desktop-pixel-night-en.png",
        (1280.0, 900.0),
        state_desktop_pixel_night_en,
    );
}
