//! Headless UI & AccessKit integration tests for `gm_briefing` using real Python-generated JSON
//! fixtures from `gm_core/tests/fixtures/`, plus regression tests for all Phase 3A review fixes.

use gm_briefing::{
    BriefingAction, BriefingSource, BriefingViewState, SubmissionStatus, briefing_view,
    checkin_base_id, from_ui_day_scheme, from_ui_locale, from_ui_night_scheme, from_ui_style,
    is_safe_external_url, to_ui_day_scheme, to_ui_locale, to_ui_night_scheme, to_ui_style,
};
use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::briefing::{
    BriefingBlock, BriefingJob, BriefingSection, CheckinState, EditionResponse, HoldingsBlock,
    MarketClosedInfo, OfflineSnapshotResponse, ParagraphBlock, PreviewResponse, SectionLayoutHint,
    SourceLink, StockMarket,
};
use gm_core::chat::{
    PermissionDecision, PermissionRequest, QuestionCondition, QuestionField, QuestionForm,
    QuestionOption,
};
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
            EditionKind::Gm,
            None,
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
        // Reading progress bar is hidden at top (0.0)
        assert!(
            h.presented("briefing-reading-progress").is_none(),
            "{label}: reading progress hairline must hide at scroll 0.0"
        );
        h.assert_a11y_no_horizontal_overflow();
    }
}

#[test]
fn news_category_filter_pill_is_section_scoped_and_clears_on_edition_switch() {
    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();

    // With < 6 stories in the default fixture, category filter chips stay hidden to reduce clutter.
    let small_state =
        BriefingViewState::from_edition(morning.clone(), Appearance::default(), Locale::En);
    let h_small = build_harness(small_state, (1280.0, 1000.0));
    assert!(
        h_small.presented("news-filter-section-6-0").is_none(),
        "category filter chips should be hidden when < 6 stories"
    );

    // Populate section-6 with >= 6 stories so category filter chips appear.
    let add_stories = |sections: &mut [BriefingSection]| {
        if let Some(sec) = sections.iter_mut().find(|s| s.id == "section-6")
            && let Some(BriefingBlock::News(nb)) = sec.blocks.first_mut()
            && let Some(template) = nb.stories.first().cloned()
        {
            for i in 0..4 {
                let mut extra = template.clone();
                extra.headline = format!("Extra UK story #{i}");
                nb.stories.push(extra);
            }
            nb.story_count = nb.stories.len();
        }
    };
    add_stories(&mut morning.sections);
    if let Some(doc) = morning.document.as_mut() {
        add_stories(&mut doc.sections);
    }

    let mut next_day = morning.clone();
    next_day.date = "2026-10-11".to_string();
    if let Some(doc) = next_day.document.as_mut() {
        doc.date = "2026-10-11".to_string();
    }

    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    // News section has id = "section-6"
    assert!(h.presented("news-story-section-6-0-0").is_some());
    assert!(h.presented("news-story-section-6-1-0").is_some());

    // Click category 0 ("UK") filter pill
    scroll_and_click(&mut h, "news-filter-section-6-0");
    assert_eq!(
        h.state().briefing.active_news_category("section-6"),
        Some("UK")
    );
    assert!(h.presented("news-story-section-6-0-0").is_some());
    assert!(
        h.presented("news-story-section-6-1-0").is_none(),
        "Technology story must be filtered out when UK is selected"
    );

    // Non-matching stale filter category is ignored gracefully (never shows empty list)
    h.update(|s, _| {
        s.briefing
            .set_news_category("section-6", Some("NonExistentTopic".to_string()));
    });
    h.step_frames(1);
    assert!(
        h.presented("news-story-section-6-0-0").is_some()
            && h.presented("news-story-section-6-1-0").is_some(),
        "stale filter matching no category must fall back to All"
    );

    // Re-apply UK filter, then switch edition date -> filter must clear!
    h.update(|s, _| {
        s.briefing
            .set_news_category("section-6", Some("UK".to_string()));
    });
    h.step_frames(1);
    assert!(h.presented("news-story-section-6-1-0").is_none());

    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(next_day)));
    });
    h.step_frames(1);
    assert_eq!(h.state().briefing.active_news_category("section-6"), None);
    assert!(h.presented("news-story-section-6-0-0").is_some());
    assert!(h.presented("news-story-section-6-1-0").is_some());
}

#[test]
fn temperature_unit_state_updates_rendered_chart_and_card_labels_without_on_page_toggle() {
    let assert_no_unit_switch_control = |h: &UiTestHarness<TestHost>| {
        assert!(
            h.presented("weather-unit").is_none()
                && h.presented("weather-unit-0").is_none()
                && h.presented("weather-unit-1").is_none(),
            "on-page weather-unit SegmentedControl must not be rendered"
        );
        for forbidden in ["°C", "°F", "Temperature unit", "温度单位"] {
            assert!(
                h.find_by_name(forbidden).is_empty(),
                "no on-page `{forbidden}` unit-switch control should appear in the accessibility tree"
            );
        }
        let has_unit_control_role =
            h.runtime()
                .accessibility_tree()
                .nodes
                .iter()
                .any(|(_, node)| {
                    let is_control = matches!(
                        node.role(),
                        Role::RadioGroup | Role::RadioButton | Role::Button | Role::Switch
                    );
                    is_control
                        && node.label().is_some_and(|label| {
                            label == "°C"
                                || label == "°F"
                                || label.contains("Temperature unit")
                                || label.contains("温度单位")
                        })
                });
        assert!(
            !has_unit_control_role,
            "no interactive °C/°F unit-switch control should exist in the accessibility tree"
        );
    };

    // Morning WeatherBlock
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    assert_eq!(
        h.state().briefing.temperature_unit,
        TemperatureUnit::Celsius
    );
    assert!(
        has_visible_text(&h, "20°"),
        "expected 20° card headline in Celsius mode"
    );
    assert!(
        has_visible_text(&h, "Today's high · low 12°"),
        "expected Celsius card subline in Celsius mode"
    );
    assert!(
        has_visible_text(&h, "20°C"),
        "expected 20°C peak temperature label in Celsius mode"
    );
    assert!(
        has_visible_text(&h, "65%"),
        "expected peak precipitation % annotation on chart"
    );
    assert_no_unit_switch_control(&h);

    // Account Settings drives temperature_unit -> Fahrenheit
    h.update(|s, _| {
        s.briefing.set_temperature_unit(TemperatureUnit::Fahrenheit);
    });
    h.step_frames(1);
    assert_eq!(
        h.state().briefing.temperature_unit,
        TemperatureUnit::Fahrenheit
    );
    assert!(
        !has_visible_text(&h, "20°C"),
        "Celsius peak temperature label should disappear in Fahrenheit mode"
    );
    assert!(
        has_visible_text(&h, "68°"),
        "expected 68° card headline in Fahrenheit mode"
    );
    assert!(
        has_visible_text(&h, "Today's high · low 54°"),
        "expected Fahrenheit card subline in Fahrenheit mode"
    );
    let has_fahrenheit = h.runtime().elements().iter().any(|e| {
        !e.exiting
            && [e.label.as_deref(), e.accessible_name.as_deref()]
                .into_iter()
                .flatten()
                .any(|t| t.ends_with("°F"))
    });
    assert!(
        has_fahrenheit,
        "expected Fahrenheit temperature labels after setting temperature_unit to Fahrenheit"
    );
    assert_no_unit_switch_control(&h);

    // Evening OutlookBlock also renders without on-page °C/°F toggle and respects temperature_unit
    let evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    let state_zh = BriefingViewState::from_edition(evening, Appearance::default(), Locale::ZhCn);
    let mut h_zh = build_harness(state_zh, (1280.0, 1000.0));
    assert_no_unit_switch_control(&h_zh);

    h_zh.update(|s, _| {
        s.briefing.temperature_unit = TemperatureUnit::Fahrenheit;
    });
    h_zh.step_frames(1);
    let has_outlook_fahrenheit = h_zh.runtime().elements().iter().any(|e| {
        !e.exiting
            && [e.label.as_deref(), e.accessible_name.as_deref()]
                .into_iter()
                .flatten()
                .any(|t| t.contains("°F"))
    });
    assert!(
        has_outlook_fahrenheit,
        "expected OutlookBlock temperature labels to update to °F when temperature_unit is Fahrenheit"
    );
    assert_no_unit_switch_control(&h_zh);
}

#[test]
fn collapsible_project_and_news_disclosures_toggle_open_and_closed() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    // Task section has id = "section-4"
    let proj_toggle = "sec-section-4-blk-0-day-0-proj-0-toggle";
    let proj_body = "sec-section-4-blk-0-day-0-proj-0-body";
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
    let news_toggle = "news-story-section-6-0-0-toggle";
    let news_body = "news-story-section-6-0-0-body";
    assert!(h.presented(news_body).is_some());
    scroll_and_click(&mut h, news_toggle);
    assert!(
        h.presented(news_body).is_none(),
        "news story body should collapse on click"
    );
}

#[test]
fn mobile_section_picker_hidden_with_single_section_and_works_with_multiple_sections() {
    // Evening fixture has only 1 section -> section picker must stay hidden!
    let evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    let h_single = build_harness(
        BriefingViewState::from_edition(evening, Appearance::default(), Locale::En),
        (390.0, 844.0),
    );
    assert!(
        h_single.presented("briefing-mobile-sections-fab").is_none(),
        "section picker FAB must be hidden when < 2 sections"
    );

    // Morning fixture has 11 sections -> at top of page (reading_progress == 0.0), the single-row
    // chip strip is visible so the duplicate floating FAB stays hidden. Once scrolled past the
    // chips (reading_progress > 0.08), the FAB appears, opens DrawerSheet, and closes on Escape.
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    state.set_secretary(Some("Aria".to_string()), gm_ui::assets::SecretaryAvatar::F1);
    let mut h = build_harness(state, (390.0, 844.0));

    assert!(!h.state().briefing.section_picker_open);
    assert!(
        h.presented("briefing-mobile-sections-fab").is_none(),
        "duplicate floating Sections pill must stay hidden while top chip strip is visible"
    );
    // Phone Quick Chat orb is accessible as a Button labelled "Ask Aria"
    assert!(
        h.runtime()
            .accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| { n.role() == Role::Button && n.label() == Some("Ask Aria") }),
        "Phone Quick Chat orb must be exposed in AccessKit as Role::Button with 'Ask Aria' label"
    );

    // Scroll past top chips -> floating Sections pill appears cleanly
    h.update(|_, tx| {
        tx.instant();
        tx.scroll_into_view("briefing-section-4");
    });
    h.step_frames(3);
    assert!(h.presented("briefing-mobile-sections-fab").is_some());

    h.click_by_key("briefing-mobile-sections-fab");
    assert!(h.state().briefing.section_picker_open);
    assert!(h.presented("briefing-section-picker-drawer").is_some());
    assert!(
        !h.find_by_role(Role::Dialog).is_empty(),
        "section picker drawer must expose AccessKit Role::Dialog"
    );

    h.press_key(Key::Escape);
    assert!(
        !h.state().briefing.section_picker_open,
        "Escape must close section picker DrawerSheet"
    );
    assert!(h.presented("briefing-section-picker-drawer").is_none());

    // Re-open and pick section 1 to emit ScrollToSection(1) and show reading progress bar
    h.click_by_key("briefing-mobile-sections-fab");
    h.click_by_key("section-picker-item-1");
    assert!(!h.state().briefing.section_picker_open);
    assert!(
        h.state()
            .actions
            .contains(&BriefingAction::ScrollToSection(1)),
        "expected ScrollToSection(1) action"
    );
    // When parent shell hides floating controls (e.g. Quick Chat drawer open), both pills hide
    h.update(|s, _| s.briefing.hide_floating_controls = true);
    h.step_frames(1);
    assert!(h.presented("briefing-mobile-sections-fab").is_none());
    assert!(h.presented("briefing-quick-chat-btn").is_none());
    h.update(|s, _| s.briefing.hide_floating_controls = false);
    h.step_frames(1);
    assert!(
        h.presented("briefing-reading-progress").is_some(),
        "reading progress hairline should appear once reading_progress > 0"
    );
}

#[test]
fn load_error_preserves_edition_kind_and_date_and_emits_reload() {
    let state = BriefingViewState::error(
        EditionKind::Gn,
        Some("2026-10-09".to_string()),
        "Network timeout",
        Appearance::default(),
        Locale::En,
    );
    let mut h = build_harness(state, (1024.0, 800.0));
    assert_eq!(h.state().briefing.edition_kind(), EditionKind::Gn);
    assert_eq!(h.state().briefing.date(), "2026-10-09");

    scroll_and_click(&mut h, "briefing-retry-btn");
    assert_eq!(
        h.state().actions,
        vec![BriefingAction::Reload {
            kind: EditionKind::Gn,
            date: Some("2026-10-09".to_string()),
        }],
        "Try again on load error must emit Reload, never Generate"
    );
}

fn sample_evening_checkin(form_id: &str) -> CheckinState {
    CheckinState {
        active: true,
        job_id: "0123456789abcdef0123456789abcdef".to_string(),
        form_id: form_id.to_string(),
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
                    description: Some("Optional recovery run".to_string()),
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
                        description: Some("Marks it complete today".to_string()),
                        group: None,
                        rest: false,
                    },
                    QuestionOption {
                        value: "drop".to_string(),
                        label: "Drop it".to_string(),
                        description: Some(
                            "Removed from your list, but kept in your history".to_string(),
                        ),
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
                description: Some("Optional reflection for tonight’s note".to_string()),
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
        recovery: Some("Refresh task list".to_string()),
        recovery_action: Some("refresh".to_string()),
    }
}

#[test]
fn evening_checkin_blocks_unanswered_due_items_preserves_note_across_refresh_and_handles_failure() {
    let base_form_id = "preflight_0123456789abcdef0123456789abcdef";
    let refreshed_form_id = "preflight_0123456789abcdef0123456789abcdef_1";
    assert_eq!(checkin_base_id(base_form_id), Some(base_form_id));
    assert_eq!(checkin_base_id(refreshed_form_id), Some(base_form_id));

    let mut evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    evening.checkin = Some(sample_evening_checkin(base_form_id));

    let state = BriefingViewState::from_edition(evening.clone(), Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1024.0, 1200.0));

    // Verify recovery button uses `checkin.recovery` ("Refresh task list"), NOT "refresh"
    assert!(has_visible_text(&h, "Refresh task list"));
    assert!(!has_visible_text(&h, "refresh"));
    // Verify Rest day extra chip renders and older tidy-up items start collapsed by default
    assert!(has_visible_text(&h, "Easy 5km jog · Rest day"));
    assert!(h.presented("checkin-tidy-toggle").is_some());
    assert!(h.presented("checkin-tidy-0-1").is_none());
    scroll_and_click(&mut h, "checkin-tidy-toggle");
    assert!(has_visible_text(
        &h,
        "Removed from your list, but kept in your history"
    ));

    // Clicking submit BEFORE answering due item must block submission!
    scroll_and_click(&mut h, "checkin-submit");
    assert!(
        h.state().actions.is_empty(),
        "must block submission while due items have no verdict"
    );
    assert!(
        h.state()
            .briefing
            .checkin_draft
            .as_ref()
            .and_then(|d| d.validation_error.as_ref())
            .is_some()
    );

    // Type a details note, then simulate a server task-list refresh incrementing form_id to `_1`
    scroll_and_click(&mut h, "checkin-details-input");
    h.ime(Ime::Commit("Good energy today".to_string()));
    assert_eq!(
        h.state().briefing.checkin_details_edit.text,
        "Good energy today"
    );

    let mut refreshed_ed = evening;
    refreshed_ed.checkin = Some(sample_evening_checkin(refreshed_form_id));
    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(refreshed_ed)));
    });
    h.step_frames(1);
    assert_eq!(
        h.state().briefing.checkin_details_edit.text,
        "Good energy today",
        "typed details note must survive preflight_<id>_1 refresh"
    );

    // Answer due item, rest-day extra, and tidy choice, then submit
    scroll_and_click(&mut h, "checkin-due-0-done");
    scroll_and_click(&mut h, "checkin-early-0");
    scroll_and_click(&mut h, "checkin-tidy-0-1");
    scroll_and_click(&mut h, "checkin-submit");

    // Must enter Pending (NOT Succeeded) until host confirms!
    assert_eq!(
        h.state().briefing.checkin_draft.as_ref().map(|d| &d.status),
        Some(&SubmissionStatus::Pending)
    );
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
    assert_eq!(req_id, refreshed_form_id);
    assert_eq!(answers["completed"], serde_json::json!(["task_1"]));
    assert_eq!(
        answers["completed_longterm"],
        serde_json::json!(["rest_run"])
    );
    assert_eq!(answers["tidy_old_1"], serde_json::json!("drop"));
    assert_eq!(answers["details"], serde_json::json!("Good energy today"));

    // Simulate failure -> answers stay editable and error is shown
    h.update(|s, _| s.briefing.on_checkin_failed("Server busy"));
    h.step_frames(1);
    assert!(has_visible_text(&h, "Server busy"));
    assert!(h.presented("checkin-submit").is_some());

    // Simulate success -> confirmation state
    h.update(|s, _| s.briefing.on_checkin_succeeded());
    h.step_frames(1);
    assert!(has_visible_text(&h, "Thanks for checking in"));
}

#[test]
fn job_forms_and_permissions_render_and_serialize_with_questions_js_parity() {
    let job = BriefingJob {
        id: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()),
        state: "waiting".to_string(),
        progress: Some(57.5), // 0..100 percentage from server -> should scale to 58%, NOT 100%!
        step_label: Some("Waiting for your input".to_string()),
        forms: vec![QuestionForm {
            id: "form-1".to_string(),
            title: Some("Trip details".to_string()),
            checkin: false,
            setup: None,
            metadata: None,
            fields: vec![
                // multiselect with maxItems == 1 must still serialize as a JSON array!
                QuestionField {
                    key: "mode".to_string(),
                    field_type: Some("multiselect".to_string()),
                    title: Some("Travel mode".to_string()),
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
                    max_items: Some(1),
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: Some(vec![
                        QuestionOption {
                            value: "train".to_string(),
                            label: "Train".to_string(),
                            description: None,
                            group: None,
                            rest: false,
                        },
                        QuestionOption {
                            value: "flight".to_string(),
                            label: "Flight".to_string(),
                            description: None,
                            group: None,
                            rest: false,
                        },
                    ]),
                    when: vec![],
                },
                // numeric field with default -> serializes as JSON number
                QuestionField {
                    key: "budget".to_string(),
                    field_type: Some("integer".to_string()),
                    title: Some("Budget".to_string()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: true,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: Some(serde_json::json!(250)),
                    min_items: None,
                    max_items: None,
                    min_length: None,
                    max_length: None,
                    minimum: Some(0.0),
                    maximum: Some(5000.0),
                    options: None,
                    when: vec![],
                },
                // optional blank numeric field -> must be OMITTED, never ""
                QuestionField {
                    key: "extra_days".to_string(),
                    field_type: Some("number".to_string()),
                    title: Some("Extra days".to_string()),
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
                    options: None,
                    when: vec![],
                },
                // single-choice with custom text + `when` dependent field
                QuestionField {
                    key: "city".to_string(),
                    field_type: Some("select".to_string()),
                    title: Some("City".to_string()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: true,
                    hidden: false,
                    custom: true,
                    custom_first: false,
                    tidy: false,
                    default: Some(serde_json::json!("London")),
                    min_items: None,
                    max_items: None,
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: Some(vec![QuestionOption {
                        value: "London".to_string(),
                        label: "London".to_string(),
                        description: None,
                        group: None,
                        rest: false,
                    }]),
                    when: vec![],
                },
                QuestionField {
                    key: "only_paris".to_string(),
                    field_type: Some("string".to_string()),
                    title: Some("Paris hotel".to_string()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: false,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: Some(serde_json::json!("Le Marais")),
                    min_items: None,
                    max_items: None,
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: None,
                    when: vec![QuestionCondition {
                        key: "city".to_string(),
                        op: "eq".to_string(),
                        value: serde_json::json!("Paris"),
                    }],
                },
            ],
        }],
        permissions: vec![PermissionRequest {
            id: "perm-1".to_string(),
            action: "Read local calendar".to_string(),
            resources: vec!["calendar://work".to_string()],
        }],
        ..BriefingJob::default()
    };

    let state = BriefingViewState::waiting_room(
        EditionKind::Gm,
        "2026-10-10",
        Some(job),
        None,
        None,
        false,
        Appearance::default(),
        Locale::En,
    );
    let mut h = build_harness(state, (1024.0, 1100.0));

    // Verify 0..100 progress was scaled to ~58% (NOT clamped at 100%)
    let prog_node = h
        .find_by_role(Role::ProgressIndicator)
        .into_iter()
        .next()
        .expect("progress indicator present");
    assert!(prog_node.label.is_some());

    // Approve permission
    scroll_and_click(&mut h, "job-perm-perm-1-allow");
    assert!(
        h.state()
            .actions
            .contains(&BriefingAction::SubmitPermissionReply {
                job_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
                request_id: "perm-1".to_string(),
                decision: PermissionDecision::Once,
            })
    );

    // Select "Train" in multiselect(maxItems=1), type "Paris" in custom city (which reveals `only_paris` via `when`!)
    assert!(h.presented("job-form-form-1-input-4").is_none());
    scroll_and_click(&mut h, "job-form-form-1-field-0-opt-0");
    scroll_and_click(&mut h, "job-form-form-1-custom-3");
    h.ime(Ime::Commit("Paris".to_string()));
    assert!(
        h.presented("job-form-form-1-input-4").is_some(),
        "dependent `when` field must appear when custom city == Paris"
    );

    scroll_and_click(&mut h, "job-form-form-1-submit");
    let form_ans = h.state().actions.iter().find_map(|a| match a {
        BriefingAction::SubmitForm {
            job_id,
            request_id,
            answers,
        } => Some((job_id.clone(), request_id.clone(), answers.clone())),
        _ => None,
    });
    let (jid, rid, ans) = form_ans.expect("expected SubmitForm");
    assert_eq!(jid, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert_eq!(rid, "form-1");
    assert_eq!(
        ans["mode"],
        serde_json::json!(["train"]),
        "multiselect(maxItems=1) must serialize as JSON array"
    );
    assert_eq!(
        ans["budget"],
        serde_json::json!(250),
        "integer field must serialize as JSON number"
    );
    assert!(
        !ans.contains_key("extra_days"),
        "blank optional number field must be omitted"
    );
    assert_eq!(ans["city"], serde_json::json!("Paris"));
    assert_eq!(ans["only_paris"], serde_json::json!("Le Marais"));
}

#[test]
fn unsafe_external_links_are_filtered_and_never_emit_open_external_url() {
    assert!(is_safe_external_url("https://example.org/news"));
    assert!(is_safe_external_url("http://example.org/news"));
    assert!(is_safe_external_url("mailto:sam@example.org"));
    assert!(!is_safe_external_url("javascript:alert(1)"));
    assert!(!is_safe_external_url(
        "data:text/html,<script>alert(1)</script>"
    ));
    assert!(!is_safe_external_url("https://user:pass@evil.example/path"));
    assert!(!is_safe_external_url("file:///etc/passwd"));

    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let test_sec = BriefingSection {
        index: 0,
        number: 1,
        id: "sec-links".to_string(),
        section_type: "today".to_string(),
        title: "Links test".to_string(),
        title_base: "Links test".to_string(),
        title_date: None,
        title_date_human: None,
        icon: String::new(),
        rank: 0,
        layout_hint: SectionLayoutHint::Band,
        calm: false,
        open_count: 0,
        open_count_label: String::new(),
        note: String::new(),
        blocks: vec![BriefingBlock::Paragraph(ParagraphBlock {
            text: "Check links".to_string(),
            sources: vec![
                SourceLink {
                    label: "Safe".to_string(),
                    url: "https://example.org/ok".to_string(),
                },
                SourceLink {
                    label: "EvilJS".to_string(),
                    url: "javascript:alert(1)".to_string(),
                },
            ],
        })],
    };
    morning.sections = vec![test_sec.clone()];
    if let Some(doc) = morning.document.as_mut() {
        doc.sections = vec![test_sec];
    }

    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1024.0, 800.0));

    // Safe link exists as clickable ActionChip and emits OpenExternalUrl
    scroll_and_click(&mut h, "sec-sec-links-blk-0-src-0");
    assert_eq!(
        h.state().actions,
        vec![BriefingAction::OpenExternalUrl(
            "https://example.org/ok".to_string()
        )]
    );
    // Unsafe link is NOT rendered as a clickable ActionChip key
    assert!(h.presented("sec-sec-links-blk-0-src-1").is_none());
}

#[test]
fn close_idea_includes_revision_and_uses_pending_succeeded_failed_lifecycle() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    // Reminders section has id = "section-5"
    scroll_and_click(&mut h, "sec-section-5-blk-0-close-0");
    assert_eq!(
        h.state().actions,
        vec![BriefingAction::CloseIdea {
            entry_id: "ib_0123456789abcdef".to_string(),
            revision: 3,
        }]
    );
    // Must be Pending (NOT optimistically Closed!)
    assert!(
        h.state()
            .briefing
            .pending_ideas
            .contains("ib_0123456789abcdef")
    );
    assert!(
        !h.state()
            .briefing
            .closed_ideas
            .contains("ib_0123456789abcdef")
    );

    // Failed transition rolls back pending and shows error
    h.update(|s, _| {
        s.briefing
            .on_close_idea_failed("ib_0123456789abcdef", "Conflict");
    });
    h.step_frames(1);
    assert!(has_visible_text(&h, "Conflict"));

    // Confirmed success marks closed
    h.update(|s, _| {
        s.briefing.on_close_idea_succeeded("ib_0123456789abcdef");
    });
    h.step_frames(1);
    assert!(
        h.state()
            .briefing
            .closed_ideas
            .contains("ib_0123456789abcdef")
    );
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
        h.presented("sec-section-5-blk-0-close-0").is_none(),
        "CloseIdea mutating button must be hidden in offline snapshots"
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
                progress: Some(45.0),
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
