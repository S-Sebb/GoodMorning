//! Headless UI & AccessKit integration tests for `gm_briefing` using real Python-generated JSON
//! fixtures from `gm_core/tests/fixtures/`.

use gm_briefing::{
    BriefingAction, BriefingSource, BriefingViewState, briefing_view, from_ui_day_scheme,
    from_ui_locale, from_ui_night_scheme, from_ui_style, to_ui_day_scheme, to_ui_locale,
    to_ui_night_scheme, to_ui_style,
};
use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::briefing::{
    BriefingBlock, BriefingJob, BriefingSection, CheckinState, EditionResponse, HoldingsBlock,
    MarketClosedInfo, OfflineSnapshotResponse, PreviewResponse, SectionLayoutHint, StockMarket,
};
use gm_core::chat::{QuestionField, QuestionOption};
use gm_core::format::TemperatureUnit;
use gm_ui::assets;
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::a11y::Role;
use rune::{App, AppSpec, Cx, El, Ime, Key};

const MORNING_EN_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_morning_en.json");
const EVENING_ZH_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_evening_zh.json");
const V1_LEGACY_JSON: &str = include_str!("../../gm_core/tests/fixtures/edition_v1_legacy.json");
const OFFLINE_MORNING_JSON: &str =
    include_str!("../../gm_core/tests/fixtures/offline_morning.json");
const PREVIEW_INITIAL_JSON: &str =
    include_str!("../../gm_core/tests/fixtures/preview_initial.json");
const PREVIEW_DELTA_JSON: &str = include_str!("../../gm_core/tests/fixtures/preview_delta.json");

struct TestHost {
    briefing: BriefingViewState,
    actions: Vec<BriefingAction>,
}

impl TestHost {
    fn new(mut briefing: BriefingViewState) -> Self {
        briefing.reduced_motion_override = Some(true);
        Self {
            briefing,
            actions: Vec::new(),
        }
    }
}

impl Default for TestHost {
    fn default() -> Self {
        Self::new(BriefingViewState::error(
            "uninitialized",
            Appearance::default(),
            Locale::En,
        ))
    }
}

fn host_view(host: &TestHost, cx: &mut Cx<TestHost>) -> El {
    briefing_view(
        &host.briefing,
        None,
        cx,
        |s: &mut TestHost| &mut s.briefing,
        |s: &mut TestHost, action| s.actions.push(action),
    )
}

fn build_harness(briefing: BriefingViewState, size: (f32, f32)) -> UiTestHarness<TestHost> {
    let mut spec = AppSpec::new("GoodMorning Briefing", size, TestHost::default, host_view);
    assets::apply_spec_fonts(&mut spec);
    let app = App::new_with(spec, move || TestHost::new(briefing));
    UiTestHarness::layout_only(
        app,
        HarnessConfig::default()
            .size(size.0, size.1)
            .reduced_motion(true),
    )
}

#[test]
fn theme_and_locale_conversions_roundtrip_all_variants() {
    for style in StyleKind::ALL {
        assert_eq!(from_ui_style(to_ui_style(style)), style);
    }
    for day in DayScheme::ALL {
        assert_eq!(from_ui_day_scheme(to_ui_day_scheme(day)), day);
    }
    for night in NightScheme::ALL {
        assert_eq!(from_ui_night_scheme(to_ui_night_scheme(night)), night);
    }
    for locale in Locale::ALL {
        assert_eq!(from_ui_locale(to_ui_locale(locale)), locale);
    }
}

#[test]
fn morning_briefing_renders_all_blocks_across_styles_and_locales_with_zero_overflow() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let v1_legacy: EditionResponse = serde_json::from_str(V1_LEGACY_JSON).unwrap();

    // Combine morning fixture + v1 legacy blocks + Unknown block + MarketClosedInfo(next_trading_day: None)
    let mut combined = morning;
    let base_len = combined.sections.len();
    for (offset, mut sec) in v1_legacy.sections.into_iter().enumerate() {
        sec.index = base_len + offset;
        sec.number = sec.index + 1;
        combined.sections.push(sec);
    }
    combined.sections.push(BriefingSection {
        index: combined.sections.len(),
        number: combined.sections.len() + 1,
        id: "section-extra".to_string(),
        section_type: "stocks".to_string(),
        title: "Holiday Market & Future Block".to_string(),
        title_base: "Holiday Market & Future Block".to_string(),
        title_date: None,
        title_date_human: None,
        icon: String::new(),
        rank: 99,
        layout_hint: SectionLayoutHint::Column,
        calm: false,
        open_count: 0,
        open_count_label: String::new(),
        note: String::new(),
        blocks: vec![
            BriefingBlock::Holdings(HoldingsBlock {
                markets: vec![StockMarket {
                    currency: "GBP".to_string(),
                    currency_symbol: "£".to_string(),
                    label: "LSE".to_string(),
                    session_date: "2026-10-10".to_string(),
                    closed: Some(MarketClosedInfo {
                        closed_date: "2026-10-10".to_string(),
                        closed_today: true,
                        next_trading_day: None,
                    }),
                    market_value: 5000.0,
                    day_change: 0.0,
                    day_change_pct: 0.0,
                    total_gain: None,
                    costed_count: 0,
                    holding_count: 0,
                    indices: vec![],
                    holdings: vec![],
                }],
            }),
            BriefingBlock::Unknown {
                block_type: "future_widget".to_string(),
                raw: serde_json::json!({"type": "future_widget", "v": 1}),
            },
        ],
    });
    if let Some(doc) = combined.document.as_mut() {
        doc.sections = combined.sections.clone();
    }

    let cases = [
        (
            "Soft Day EN",
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::En,
            EditionKind::Gm,
        ),
        (
            "Pixel Day zh-CN",
            Appearance::new(
                StyleKind::Pixel,
                DayScheme::GrassBlock,
                NightScheme::GrassBlock,
            ),
            Locale::ZhCn,
            EditionKind::Gm,
        ),
        (
            "Soft Night EN",
            Appearance::new(StyleKind::Soft, DayScheme::MorningSky, NightScheme::Starry),
            Locale::En,
            EditionKind::Gn,
        ),
    ];

    for (label, appearance, locale, kind) in cases {
        let mut ed = combined.clone();
        ed.kind = kind;
        let state = BriefingViewState::from_edition(ed, appearance, locale);
        let mut h = build_harness(state, (1280.0, 1000.0));
        h.step_frames(2);
        assert!(
            h.presented("briefing-hero-card").is_some(),
            "{label}: hero card must render"
        );
        assert!(
            h.presented("briefing-section-1").is_some(),
            "{label}: weather section must render"
        );
        assert!(
            h.presented("briefing-section-5").is_some(),
            "{label}: news section must render"
        );
        h.assert_a11y_no_horizontal_overflow();
    }
}

fn has_visible_text(h: &UiTestHarness<TestHost>, expected: &str) -> bool {
    h.runtime().elements().iter().any(|e| {
        !e.exiting
            && (e.label.as_deref() == Some(expected)
                || e.accessible_name.as_deref() == Some(expected))
    })
}

fn scroll_and_click(h: &mut UiTestHarness<TestHost>, key: &str) {
    let k = key.to_string();
    h.update(|_, tx| {
        tx.instant();
        tx.scroll_into_view(k);
    });
    h.step_frames(2);
    h.click_by_key(key);
}

#[test]
fn news_category_filter_pill_filters_stories_and_restores_all() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    // Initially both categories' stories are mounted
    assert!(h.presented("news-story-0-0").is_some());
    assert!(h.presented("news-story-1-0").is_some());

    // Scroll to and click category 0 ("UK") filter pill
    scroll_and_click(&mut h, "news-filter-0");
    assert_eq!(
        h.state().briefing.active_news_category.as_deref(),
        Some("UK")
    );
    assert!(h.presented("news-story-0-0").is_some());
    assert!(
        h.presented("news-story-1-0").is_none(),
        "Technology story must be filtered out when UK is selected"
    );

    // Click "All" pill to restore both categories
    scroll_and_click(&mut h, "news-filter-all");
    assert_eq!(h.state().briefing.active_news_category, None);
    assert!(h.presented("news-story-0-0").is_some());
    assert!(h.presented("news-story-1-0").is_some());
}

#[test]
fn temperature_unit_toggle_updates_rendered_chart_and_card_labels() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    assert_eq!(
        h.state().briefing.temperature_unit,
        TemperatureUnit::Celsius
    );
    assert!(
        has_visible_text(&h, "20°C"),
        "expected 20°C y-axis label in Celsius mode"
    );

    // Scroll to and toggle to Fahrenheit
    scroll_and_click(&mut h, "weather-unit-toggle");
    assert_eq!(
        h.state().briefing.temperature_unit,
        TemperatureUnit::Fahrenheit
    );
    assert!(
        !has_visible_text(&h, "20°C"),
        "Celsius y-axis tick should disappear in Fahrenheit mode"
    );
    let has_fahrenheit = h
        .runtime()
        .elements()
        .iter()
        .any(|e| !e.exiting && e.label.as_deref().is_some_and(|l| l.ends_with("°F")));
    assert!(
        has_fahrenheit,
        "expected Fahrenheit temperature labels after toggle"
    );
}

#[test]
fn collapsible_project_and_news_disclosures_toggle_open_and_closed() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    // Task project group starts open (`default_open: true`)
    let proj_toggle = "sec-3-blk-0-day-0-proj-0-toggle";
    let proj_body = "sec-3-blk-0-day-0-proj-0-body";
    assert!(h.presented(proj_body).is_some());
    scroll_and_click(&mut h, proj_toggle);
    assert!(
        h.presented(proj_body).is_none(),
        "project body should collapse after clicking toggle"
    );
    scroll_and_click(&mut h, proj_toggle);
    assert!(
        h.presented(proj_body).is_some(),
        "project body should re-open on second click"
    );

    // News story disclosure toggles open/closed
    let news_toggle = "news-story-0-0-toggle";
    let news_body = "news-story-0-0-body";
    assert!(h.presented(news_body).is_some());
    scroll_and_click(&mut h, news_toggle);
    assert!(
        h.presented(news_body).is_none(),
        "news story body should collapse on click"
    );
}

#[test]
fn mobile_section_picker_opens_drawer_and_closes_on_escape() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (390.0, 844.0));

    assert!(!h.state().briefing.section_picker_open);
    assert!(h.presented("briefing-mobile-sections-fab").is_some());

    // Open DrawerSheet via floating mobile jump button
    h.click_by_key("briefing-mobile-sections-fab");
    assert!(h.state().briefing.section_picker_open);
    assert!(h.presented("briefing-section-picker-drawer").is_some());
    assert!(
        !h.find_by_role(Role::Dialog).is_empty(),
        "section picker drawer must expose AccessKit Role::Dialog"
    );

    // Press Escape to dismiss modal DrawerSheet
    h.press_key(Key::Escape);
    assert!(
        !h.state().briefing.section_picker_open,
        "Escape must close section picker DrawerSheet"
    );
    assert!(h.presented("briefing-section-picker-drawer").is_none());

    // Re-open and pick section 1 to emit ScrollToSection(1)
    h.click_by_key("briefing-mobile-sections-fab");
    h.click_by_key("section-picker-item-1");
    assert!(!h.state().briefing.section_picker_open);
    assert!(
        h.state()
            .actions
            .contains(&BriefingAction::ScrollToSection(1)),
        "expected ScrollToSection(1) action"
    );
}

#[test]
fn evening_checkin_selects_due_rest_tidy_options_and_emits_submit() {
    let mut evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    evening.checkin = Some(CheckinState {
        active: true,
        job_id: "0123456789abcdef0123456789abcdef".to_string(),
        form_id: "preflight_0123456789abcdef0123456789abcdef".to_string(),
        title: "Evening check-in".to_string(),
        fields: vec![
            QuestionField {
                key: "completed".to_string(),
                field_type: Some("multiselect".to_string()),
                title: Some("Due today".to_string()),
                description: None,
                placeholder: None,
                format: None,
                required: false,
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
                options: Some(vec![
                    QuestionOption {
                        value: "task_1".to_string(),
                        label: "Finish Phase 3A".to_string(),
                        description: Some("Rust Rune briefing view".to_string()),
                        group: None,
                        rest: false,
                    },
                    QuestionOption {
                        value: "none".to_string(),
                        label: "None".to_string(),
                        description: None,
                        group: None,
                        rest: false,
                    },
                ]),
                when: vec![],
            },
            QuestionField {
                key: "completed_longterm".to_string(),
                field_type: Some("multiselect".to_string()),
                title: Some("Extras".to_string()),
                description: None,
                placeholder: None,
                format: None,
                required: false,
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
                    value: "rest_run".to_string(),
                    label: "Easy 5km jog".to_string(),
                    description: None,
                    group: Some("Fitness".to_string()),
                    rest: true,
                }]),
                when: vec![],
            },
            QuestionField {
                key: "tidy_old_1".to_string(),
                field_type: Some("select".to_string()),
                title: Some("Archive old receipts".to_string()),
                description: Some("Open for 21 days".to_string()),
                placeholder: None,
                format: None,
                required: false,
                hidden: false,
                custom: false,
                custom_first: false,
                tidy: true,
                default: None,
                min_items: None,
                max_items: None,
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: Some(vec![
                    QuestionOption {
                        value: "done".to_string(),
                        label: "Done".to_string(),
                        description: None,
                        group: None,
                        rest: false,
                    },
                    QuestionOption {
                        value: "drop".to_string(),
                        label: "Drop it".to_string(),
                        description: None,
                        group: None,
                        rest: false,
                    },
                ]),
                when: vec![],
            },
            QuestionField {
                key: "details".to_string(),
                field_type: Some("string".to_string()),
                title: Some("Anything else?".to_string()),
                description: None,
                placeholder: Some("Quick note...".to_string()),
                format: None,
                required: false,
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
                    value: "nothing".to_string(),
                    label: "Nothing".to_string(),
                    description: None,
                    group: None,
                    rest: false,
                }]),
                when: vec![],
            },
        ],
        recovery: None,
        recovery_action: None,
    });

    let state = BriefingViewState::from_edition(evening, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1024.0, 1000.0));

    // Rest-day badge must be visible for `rest: true` option
    assert!(has_visible_text(&h, "Rest day"));

    // Select due item "Done", rest-day extra, and tidy item "Drop it"
    scroll_and_click(&mut h, "checkin-due-0-done");
    scroll_and_click(&mut h, "checkin-early-0");
    scroll_and_click(&mut h, "checkin-tidy-0-1");

    // Type a quick details note
    scroll_and_click(&mut h, "checkin-details-input");
    h.ime(Ime::Commit("Good energy today".to_string()));

    // Submit check-in
    scroll_and_click(&mut h, "checkin-submit");

    let submitted = h.state().actions.iter().find_map(|a| match a {
        BriefingAction::SubmitCheckin {
            job_id,
            request_id,
            answers,
        } => Some((job_id.clone(), request_id.clone(), answers.clone())),
        _ => None,
    });
    let (job_id, req_id, answers) =
        submitted.expect("expected BriefingAction::SubmitCheckin to be emitted");
    assert_eq!(job_id, "0123456789abcdef0123456789abcdef");
    assert_eq!(req_id, "preflight_0123456789abcdef0123456789abcdef");
    assert_eq!(answers["completed"], serde_json::json!(["task_1"]));
    assert_eq!(
        answers["completed_longterm"],
        serde_json::json!(["rest_run"])
    );
    assert_eq!(answers["tidy_old_1"], serde_json::json!("drop"));
    assert_eq!(answers["details"], serde_json::json!("Good energy today"));
}

#[test]
fn offline_snapshot_hides_mutating_controls_and_shows_offline_badge() {
    let offline: OfflineSnapshotResponse = serde_json::from_str(OFFLINE_MORNING_JSON).unwrap();
    let state = BriefingViewState::from_offline(offline, Locale::En);
    let h = build_harness(state, (1280.0, 1000.0));

    assert!(h.presented("briefing-offline-banner").is_some());
    assert!(has_visible_text(&h, "Offline"));
    assert!(has_visible_text(&h, "Read-only"));

    // Zero mutating controls in offline snapshot
    assert!(h.presented("briefing-generate-btn").is_none());
    assert!(h.presented("briefing-regenerate-btn").is_none());
    assert!(h.presented("briefing-recover-btn").is_none());
    assert!(h.presented("briefing-quick-chat-btn").is_none());
    assert!(h.presented("briefing-week-days").is_none());
    assert!(
        h.presented("sec-4-blk-0-close-0").is_none(),
        "CloseIdea mutating chip must be hidden in offline snapshots"
    );
    h.assert_a11y_no_horizontal_overflow();
}

#[test]
fn narrow_phone_layout_390x844_has_zero_horizontal_overflow() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    let offline: OfflineSnapshotResponse = serde_json::from_str(OFFLINE_MORNING_JSON).unwrap();

    for state in [
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        BriefingViewState::from_edition(
            evening,
            Appearance::new(StyleKind::Pixel, DayScheme::GrassBlock, NightScheme::Starry),
            Locale::ZhCn,
        ),
        BriefingViewState::from_offline(offline, Locale::En),
        BriefingViewState::waiting_room(
            EditionKind::Gm,
            "2026-10-10",
            Some(BriefingJob {
                id: Some("0123456789abcdef0123456789abcdef".to_string()),
                state: "running".to_string(),
                progress: Some(0.45),
                step_label: Some("Checking weather and schedule...".to_string()),
                ..BriefingJob::default()
            }),
            Some(2),
            Some(4),
            false,
            Appearance::default(),
            Locale::En,
        ),
    ] {
        let mut h = build_harness(state, (390.0, 844.0));
        h.step_frames(2);
        h.assert_a11y_no_horizontal_overflow();
    }
}

#[test]
fn live_preview_merges_delta_and_reveals_planned_sections_progressively() {
    let mut preview: PreviewResponse = serde_json::from_str(PREVIEW_INITIAL_JSON).unwrap();
    let delta: PreviewResponse = serde_json::from_str(PREVIEW_DELTA_JSON).unwrap();

    let state = BriefingViewState::from_preview(preview.clone(), Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    assert!(h.presented("briefing-waiting-card").is_some());
    assert!(h.presented("briefing-section-0").is_some());
    assert!(h.presented("briefing-section-1").is_none());

    // Apply incremental preview delta
    preview.apply_preview_update(delta);
    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::LivePreview(Box::new(preview)));
    });
    h.step_frames(2);

    assert!(h.presented("briefing-section-0").is_some());
    assert!(
        h.presented("briefing-section-1").is_some(),
        "second section should appear after delta merge"
    );
    h.assert_a11y_no_horizontal_overflow();
}
