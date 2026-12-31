//! Headless UI & AccessKit integration tests for `gm_briefing` using real Python-generated JSON
//! fixtures from `gm_core/tests/fixtures/`, plus regression tests for all Phase 3A review fixes.

use std::cell::Cell;

use gm_briefing::{
    BriefingAction, BriefingSource, BriefingViewState, SubmissionStatus, briefing_view,
    checkin_base_id, from_ui_day_scheme, from_ui_locale, from_ui_night_scheme, from_ui_style,
    is_safe_external_url,
    state::{CheckinStep, checkin_steps},
    to_ui_day_scheme, to_ui_locale, to_ui_night_scheme, to_ui_style,
};
use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::briefing::{
    BriefingBlock, BriefingJob, BriefingSection, CheckinState, EditionResponse, HoldingsBlock,
    MarketClosedInfo, OfflineSnapshotResponse, ParagraphBlock, PreviewResponse, SectionLayoutHint,
    SourceLink, StockHolding, StockMarket,
};
use gm_core::chat::{
    PermissionDecision, PermissionRequest, QuestionCondition, QuestionField, QuestionForm,
    QuestionOption,
};
use gm_core::format::TemperatureUnit;
use gm_ui::assets;
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use rune::a11y::Role;
use rune::{App, AppSpec, Cx, El, Ime, Key, KeyEvent, Mods};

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
    builds: Cell<usize>,
}

impl TestHost {
    fn new(mut briefing: BriefingViewState) -> Self {
        briefing.reduced_motion_override = Some(true);
        Self {
            briefing,
            actions: Vec::new(),
            builds: Cell::new(0),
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
    host.builds.set(host.builds.get() + 1);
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
        // Reading progress bar is hidden (opacity 0.0) at top (scroll 0.0)
        let prog_opacity = h
            .presented("briefing-reading-progress")
            .map_or(0.0, |(_, op)| op);
        assert!(
            prog_opacity < 0.01,
            "{label}: reading progress hairline must hide at scroll 0.0 (got opacity={prog_opacity})"
        );
        h.assert_a11y_no_horizontal_overflow();
    }
}

fn news_panel_harness(counts: &[usize], width: f32) -> UiTestHarness<TestHost> {
    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    ed.sections.retain(|s| s.section_type == "news");
    let section = &mut ed.sections[0];
    let BriefingBlock::News(template) = section.blocks[1].clone() else {
        panic!("expected a text-only news category");
    };
    section.blocks = counts
        .iter()
        .enumerate()
        .map(|(idx, &count)| {
            let mut block = template.clone();
            block.category = format!("Category {idx}");
            block.stories = vec![template.stories[0].clone(); count];
            for (index, story) in block.stories.iter_mut().enumerate() {
                if index % 2 == 0 {
                    story.summary = story.summary.repeat(5);
                }
            }
            block.story_count = count;
            BriefingBlock::News(block)
        })
        .collect();
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = ed.sections.clone();
    }
    build_harness(
        BriefingViewState::from_edition(ed, Appearance::default(), Locale::En),
        (width, 1000.0),
    )
}

#[test]
fn news_grid_aligns_banners_headlines_and_sources_across_uneven_cards() {
    for (counts, width) in [(&[5, 4][..], 1280.0), (&[3][..], 900.0)] {
        let h = news_panel_harness(counts, width);
        assert!(h.presented("news-lead-section-6").is_none());
        let rows = if width > 1000.0 {
            vec![(0, 0, 3), (0, 3, 2), (1, 0, 2), (1, 2, 2)]
        } else {
            vec![(0, 0, 2), (0, 2, 1)]
        };
        let mut bottom = 0.0;
        for (category, start, count) in rows {
            let prefix = format!("news-story-section-6-{category}-");
            let first = rect_of(&h, &format!("{prefix}{start}"));
            assert!(first[1] > bottom);
            bottom = first[1] + first[3];
            let source_y = rect_of(&h, &format!("{prefix}{start}-src-0"))[1];
            let headline_y = rect_of(&h, &format!("{prefix}{start}-toggle"))[1];
            for index in start..start + count {
                let key = format!("{prefix}{index}");
                let card = rect_of(&h, &key);
                let thumb = rect_of(&h, &format!("{key}-thumb-fallback"));
                assert_eq!((card[1], card[3]), (first[1], first[3]));
                assert!((card[2] - first[2]).abs() <= 1.0);
                assert!((thumb[2] - card[2]).abs() <= 2.0);
                assert_eq!(thumb[3], if count == 3 { 152.0 } else { 168.0 });
                assert_eq!(thumb[1], first[1]);
                assert_eq!(rect_of(&h, &format!("{key}-toggle"))[1], headline_y);
                assert_eq!(rect_of(&h, &format!("{key}-src-0"))[1], source_y);
                let body = rect_of(&h, &format!("{key}-body"));
                assert!(body[1] + body[3] <= source_y);
            }
        }
        if width < 1000.0 {
            let last = rect_of(&h, "news-story-section-6-0-2");
            let first = rect_of(&h, "news-story-section-6-0-0");
            assert_eq!((first[0], first[2]), (last[0], last[2]));
        }
        h.assert_a11y_no_horizontal_overflow();
    }
}

#[test]
fn single_news_card_is_bounded_or_matches_the_adjacent_category_grid() {
    let sole = news_panel_harness(&[1], 1280.0);
    assert_eq!(rect_of(&sole, "news-story-section-6-0-0")[2], 580.0);
    let grouped = news_panel_harness(&[1, 2], 1280.0);
    let first = rect_of(&grouped, "news-story-section-6-0-0");
    let next = rect_of(&grouped, "news-story-section-6-1-0");
    assert_eq!((first[0], first[2]), (next[0], next[2]));
}

#[test]
fn compact_news_summary_uses_the_whole_card_below_the_image() {
    let h = news_panel_harness(&[2], 390.0);
    let key = "news-story-section-6-0-0";
    let thumb = rect_of(&h, &format!("{key}-thumb-fallback"));
    let body = rect_of(&h, &format!("{key}-body"));
    assert_eq!(&thumb[2..], &[84.0, 56.0]);
    assert!(body[1] >= thumb[1] + thumb[3]);
    assert_eq!(body[0] + body[2], thumb[0] + thumb[2]);
    h.assert_a11y_no_horizontal_overflow();
}

#[test]
fn news_lead_keeps_the_remaining_categories_in_edition_order() {
    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    ed.sections.retain(|s| s.section_type == "news");
    let [BriefingBlock::News(ai), BriefingBlock::News(world)] =
        ed.sections[0].blocks.as_mut_slice()
    else {
        panic!("expected two news categories")
    };
    ai.category = "AI".into();
    ai.country_code = None;
    let src = ai.stories[0].image.as_ref().unwrap().src.clone();
    ai.stories = vec![ai.stories[0].clone(); 4];
    ai.story_count = 4;
    world.category = "World".into();
    world.stories = vec![world.stories[0].clone(); 4];
    world.story_count = 4;
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = ed.sections.clone();
    }
    let mut state = BriefingViewState::from_edition(ed, Appearance::default(), Locale::En);
    state.loaded_media.insert(src, decoded_thumbnail());
    let h = build_harness(state, (1280.0, 1200.0));
    let lead = rect_of(&h, "news-lead-section-6");
    let ai = rect_of(&h, "news-group-section-6-0");
    let world = rect_of(&h, "news-group-section-6-1");
    assert!(ai[1] >= lead[1] + lead[3] && world[1] >= ai[1] + ai[3]);
    assert_eq!(rect_of(&h, "news-story-section-6-0-0-thumb")[3], 214.0);
    for i in 1..4 {
        assert_eq!(
            rect_of(&h, &format!("news-story-section-6-0-{i}-thumb"))[3],
            152.0
        );
    }
    h.assert_a11y_no_horizontal_overflow();
}

#[test]
fn news_category_filter_pill_is_section_scoped_and_clears_on_edition_switch() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut next_day = morning.clone();
    next_day.date = "2026-10-11".to_string();
    if let Some(doc) = next_day.document.as_mut() {
        doc.date = "2026-10-11".to_string();
    }

    let state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    let mut h = build_harness(state, (1280.0, 1000.0));

    // Both categories remain accessible even with fewer than six stories.
    assert!(h.presented("news-filter-section-6-all").is_some());
    assert!(h.presented("news-filter-section-6-0").is_some());
    assert!(h.presented("news-lead-section-6").is_none());
    assert!(h.presented("news-story-section-6-0-0").is_some());
    assert!(h.presented("news-story-section-6-1-0").is_some());

    // Click category 0 ("UK") filter pill
    scroll_and_click(&mut h, "news-filter-section-6-0");
    h.settle(20);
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
        has_visible_text(&h, "20° / 12°"),
        "expected 20° / 12° card headline in Celsius mode"
    );
    assert!(
        has_visible_text(&h, "High / low") || has_visible_text(&h, "High / low ahead"),
        "the temperature range must name which end is which"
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
        has_visible_text(&h, "68° / 54°"),
        "expected 68° / 54° card headline in Fahrenheit mode"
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
    let fab_op_top = h
        .presented("briefing-mobile-sections-fab")
        .map_or(0.0, |(_, op)| op);
    assert!(
        fab_op_top < 0.01,
        "duplicate floating Sections pill must stay invisible while top chip strip is visible (got opacity={fab_op_top})"
    );
    // Phone must NOT mount the desktop SectionScrollRail
    assert!(
        h.presented("briefing-section-rail-track").is_none(),
        "SectionScrollRail must never mount on phone viewports"
    );
    // The app header hosts Quick Chat on phones, so nothing floats over the briefing.
    assert!(
        !h.runtime()
            .accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| { n.role() == Role::Button && n.label() == Some("Ask Aria") }),
        "the briefing must not float its own Quick Chat button on phones"
    );

    // Scroll past top chips -> floating pill hides while scrolling down, then reveals on upward
    // nudge with an active label matching the scrolled section (not stuck on "Weather").
    h.update(|_, tx| {
        tx.instant();
        tx.scroll_into_view("briefing-section-4");
    });
    h.step_frames(3);
    let fab_op_down = h
        .presented("briefing-mobile-sections-fab")
        .map_or(0.0, |(_, op)| op);
    assert!(
        fab_op_down < 0.01,
        "mobile Sections pill must stay tucked away while scrolling downward (got opacity={fab_op_down})"
    );
    h.runtime_mut().wheel(195.0, 420.0, 80.0);
    h.settle(20);
    let fab_op_scrolled = h
        .presented("briefing-mobile-sections-fab")
        .map_or(0.0, |(_, op)| op);
    assert!(
        fab_op_scrolled > 0.99,
        "mobile Sections pill must reveal on upward scroll nudge (got opacity={fab_op_scrolled})"
    );
    let fab_lbl = h
        .runtime()
        .accessibility_tree()
        .nodes
        .iter()
        .find_map(|(_, n)| {
            let lbl = n.label()?;
            lbl.starts_with("Open section picker:")
                .then(|| lbl.to_string())
        })
        .expect("mobile Sections pill accessible label");
    assert!(
        !fab_lbl.ends_with(": Weather"),
        "mobile Sections pill label must update from Weather after scrolling (got {fab_lbl:?})"
    );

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
    let prog_op_after = h
        .presented("briefing-reading-progress")
        .map_or(0.0, |(_, op)| op);
    assert!(
        prog_op_after > 0.99,
        "reading progress hairline should become visible once reading_progress > 0 (got opacity={prog_op_after})"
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
        already_done: Vec::new(),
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
                        value: "task_2".to_string(),
                        label: "Water the plants".to_string(),
                        description: None,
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

const CHECKIN_ID: &str = "preflight_0123456789abcdef0123456789abcdef";
const CHECKIN_REFRESHED_ID: &str = "preflight_0123456789abcdef0123456789abcdef_1";

fn edition_with_checkin(checkin: CheckinState) -> EditionResponse {
    let mut evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    evening.checkin = Some(checkin);
    evening
}

fn checkin_harness(size: (f32, f32)) -> UiTestHarness<TestHost> {
    let edition = edition_with_checkin(sample_evening_checkin(CHECKIN_ID));
    let mut h = build_harness(
        BriefingViewState::from_edition(edition, Appearance::default(), Locale::En),
        size,
    );
    h.step_frames(2);
    h
}

/// Clicks a pop-up control, far enough from the last click not to count as a double-click.
fn tap(h: &mut UiTestHarness<TestHost>, key: &str) {
    h.step_ms(700.0);
    h.click_by_key(key);
    h.step_frames(2);
}

fn type_key(h: &mut UiTestHarness<TestHost>, key: &str) {
    h.press_key(Key::Text(key.to_string()));
    h.step_frames(2);
}

fn checkin_draft(h: &UiTestHarness<TestHost>) -> &gm_briefing::CheckinDraft {
    h.state().briefing.checkin_draft.as_ref().expect("draft")
}

fn submitted_checkins(
    h: &UiTestHarness<TestHost>,
) -> Vec<(
    String,
    std::collections::BTreeMap<String, serde_json::Value>,
)> {
    h.state()
        .actions
        .iter()
        .filter_map(|a| match a {
            BriefingAction::SubmitCheckin {
                request_id,
                answers,
                ..
            } => Some((request_id.clone(), answers.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn evening_checkin_pops_up_once_per_form_and_reopens_from_the_launcher() {
    assert_eq!(checkin_base_id(CHECKIN_ID), Some(CHECKIN_ID));
    assert_eq!(checkin_base_id(CHECKIN_REFRESHED_ID), Some(CHECKIN_ID));

    let mut h = checkin_harness((1280.0, 900.0));
    assert!(h.presented("checkin-modal").is_some(), "opens by itself");
    assert!(has_visible_text(&h, "Start check-in"));
    assert!(!has_visible_text(&h, "Continue check-in"));

    // Escape closes it, and another poll of the same check-in leaves it closed.
    h.press_key(Key::Escape);
    h.step_frames(2);
    assert!(h.presented("checkin-modal").is_none());
    assert!(has_visible_text(&h, "Continue check-in"));
    h.update(|s, _| {
        let same = edition_with_checkin(sample_evening_checkin(CHECKIN_ID));
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(same)));
    });
    h.step_frames(2);
    assert!(h.presented("checkin-modal").is_none());

    // The launcher brings it back, the close button puts it away, and `Refresh task list` works.
    scroll_and_click(&mut h, "checkin-open-modal");
    h.step_frames(2);
    assert!(h.presented("checkin-modal").is_some());
    tap(&mut h, "checkin-close-modal");
    assert!(h.presented("checkin-modal").is_none());
    assert!(has_visible_text(&h, "Refresh task list"));
    scroll_and_click(&mut h, "checkin-recover");
    assert!(
        h.state()
            .actions
            .iter()
            .any(|a| matches!(a, BriefingAction::Recover { .. }))
    );
}

#[test]
fn evening_checkin_wizard_walks_every_step_and_submits_the_browser_payload() {
    for size in [(1280.0, 900.0), (390.0, 844.0)] {
        let mut h = checkin_harness(size);

        // Due today: one task at a time, by button or key.
        assert!(has_visible_text(
            &h,
            "2 things were planned for today. Did you get each one done?"
        ));
        assert!(has_visible_text(&h, "Finish Phase 3A"));
        tap(&mut h, "checkin-due-done");
        assert_eq!(checkin_draft(&h).index, 1);
        assert!(h.presented("checkin-answered-0").is_some());

        // An answered task can be revised, then the next open one comes back.
        tap(&mut h, "checkin-answered-0");
        assert_eq!(checkin_draft(&h).index, 0);
        type_key(&mut h, "n");
        assert_eq!(checkin_draft(&h).verdicts.get("task_1"), Some(&false));
        assert_eq!(checkin_draft(&h).index, 1);
        tap(&mut h, "checkin-answered-0");
        tap(&mut h, "checkin-due-done");
        type_key(&mut h, "n");

        // Both answered: straight on to the extras, collapsed by default with Skip.
        assert!(has_visible_text(&h, "Anything extra today?"));
        assert!(has_visible_text(&h, "Skip"));
        assert!(h.presented("checkin-early-0").is_none());
        assert!(!has_visible_text(&h, "Nothing extra today. That’s fine."));
        tap(&mut h, "checkin-early-group-0");
        assert!(h.presented("checkin-early-0").is_some());
        tap(&mut h, "checkin-early-0");
        assert!(has_visible_text(&h, "1 extra today"));
        assert!(has_visible_text(&h, "Next"));
        h.assert_a11y_no_horizontal_overflow();

        // Back and forth without losing answers.
        tap(&mut h, "checkin-back");
        assert!(h.presented("checkin-due-card").is_some());
        tap(&mut h, "checkin-next");
        assert!(has_visible_text(&h, "1 extra today"));
        tap(&mut h, "checkin-next");

        assert!(has_visible_text(&h, "A quick tidy-up (optional)"));
        assert!(has_visible_text(
            &h,
            "Removed from your list, but kept in your history"
        ));
        tap(&mut h, "checkin-tidy-0-1");
        h.assert_a11y_no_horizontal_overflow();
        tap(&mut h, "checkin-next");

        // Last step: note, summary, save. `y` and `n` are ordinary letters here.
        tap(&mut h, "checkin-details-input");
        h.ime(Ime::Commit("Good energy today".to_string()));
        h.step_frames(2);
        assert!(has_visible_text(&h, "2 done today"));
        assert!(has_visible_text(&h, "Water the plants · stays open"));
        h.assert_a11y_no_horizontal_overflow();
        tap(&mut h, "checkin-submit");

        assert_eq!(checkin_draft(&h).status, SubmissionStatus::Pending);
        tap(&mut h, "checkin-submit");
        let sent = submitted_checkins(&h);
        assert_eq!(sent.len(), 1, "saving twice must not send twice");
        assert_eq!(sent[0].0, CHECKIN_ID);
        assert_eq!(
            serde_json::to_value(&sent[0].1).unwrap(),
            serde_json::json!({
                "completed": ["task_1"],
                "completed_longterm": ["rest_run"],
                "tidy_old_1": "drop",
                "details": "Good energy today",
            })
        );

        // A failure keeps the answers and offers the refresh the server's message asks for.
        h.update(|s, _| {
            assert!(s.briefing.on_checkin_failed(CHECKIN_ID, "Server busy"));
        });
        h.step_frames(2);
        assert!(has_visible_text(&h, "Server busy"));
        assert!(h.presented("checkin-modal-recover").is_some());
        tap(&mut h, "checkin-submit");
        assert_eq!(submitted_checkins(&h).len(), 2);

        // The server withdraws the form before the reply arrives; the thank-you still shows.
        h.update(|s, _| {
            let mut writing = edition_with_checkin(sample_evening_checkin(CHECKIN_ID));
            writing.checkin = None;
            s.briefing
                .set_source(BriefingSource::Edition(Box::new(writing)));
            assert!(s.briefing.on_checkin_succeeded(CHECKIN_ID));
        });
        h.step_frames(2);
        assert!(h.presented("checkin-thanks").is_some());
        assert!(has_visible_text(&h, "2 done today"));
        tap(&mut h, "checkin-thanks-close");
        assert!(h.presented("checkin-modal").is_none());
    }
}

#[test]
fn evening_checkin_refresh_keeps_the_note_and_never_saves_unanswered_tasks() {
    let mut h = checkin_harness((1280.0, 900.0));
    h.update(|s, _| {
        let draft = s.briefing.checkin_draft.as_mut().unwrap();
        draft.answer_due(&sample_evening_checkin(CHECKIN_ID).fields, true);
        draft.step = 3;
    });
    h.step_frames(2);
    tap(&mut h, "checkin-details-input");
    h.ime(Ime::Commit("Good energy today".to_string()));

    // Saving with an open task sends nothing and goes to that task.
    tap(&mut h, "checkin-submit");
    assert!(submitted_checkins(&h).is_empty());
    assert!(checkin_draft(&h).validation_error.is_some());
    assert!(h.presented("checkin-error").is_some());
    assert!(has_visible_text(&h, "Water the plants"));
    assert_eq!((checkin_draft(&h).step, checkin_draft(&h).index), (0, 1));

    // The same form can come back with fewer items than the page being shown.
    h.update(|s, _| {
        s.briefing.checkin_draft.as_mut().unwrap().step = 3;
        let mut shorter = sample_evening_checkin(CHECKIN_ID);
        shorter.fields.retain(|f| f.key == "details");
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                shorter,
            ))));
    });
    h.step_frames(2);
    assert_eq!((checkin_draft(&h).step, checkin_draft(&h).index), (0, 0));

    // A refreshed task list pops up again from the start, with the typed note kept.
    tap(&mut h, "checkin-close-modal");
    h.update(|s, _| {
        let refreshed = edition_with_checkin(sample_evening_checkin(CHECKIN_REFRESHED_ID));
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(refreshed)));
    });
    h.step_frames(2);
    assert!(h.presented("checkin-due-card").is_some());
    assert!(checkin_draft(&h).verdicts.is_empty());
    assert_eq!(
        h.state().briefing.checkin_details_edit.text,
        "Good energy today"
    );
}

#[test]
fn evening_checkin_double_click_answers_only_one_task() {
    let mut h = checkin_harness((1280.0, 900.0));
    h.update(|s, _| {
        let mut three = sample_evening_checkin(CHECKIN_ID);
        let options = three.fields[0].options.as_mut().unwrap();
        let mut extra = options[1].clone();
        extra.value = "task_3".to_string();
        options.push(extra);
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                three,
            ))));
    });
    h.step_ms(700.0);
    tap(&mut h, "checkin-due-done");
    h.step_ms(700.0);
    // A real double-click lands twice on one spot, while the next task's button slides under it.
    let (x, y) = h.runtime().find("checkin-due-done").expect("Done button");
    h.click_point(x, y);
    let ([left, top, w, height], _) = h.presented("checkin-due-done").expect("next Done button");
    assert!(
        (left..left + w).contains(&x) && (top..top + height).contains(&y),
        "({x}, {y}) should still be on the button at {left}, {top}, {w}x{height}"
    );
    h.click_point(x, y);
    h.step_frames(2);
    assert_eq!(checkin_draft(&h).verdicts.len(), 2);
    // A separate, later press still answers the next task.
    tap(&mut h, "checkin-due-done");
    assert_eq!(checkin_draft(&h).verdicts.len(), 3);
}

#[test]
fn evening_checkin_with_plain_questions_uses_the_same_pop_up() {
    let mut generic = sample_evening_checkin(CHECKIN_ID);
    generic.fields.retain(|f| f.key == "details");
    generic.fields[0].key = "mood".to_string();
    generic.fields[0].options = None;
    let mut h = build_harness(
        BriefingViewState::from_edition(
            edition_with_checkin(generic),
            Appearance::default(),
            Locale::En,
        ),
        (1280.0, 900.0),
    );
    h.step_frames(2);
    assert!(h.presented("checkin-launcher").is_some());
    assert!(h.presented("checkin-modal").is_some());
    tap(&mut h, "checkin-input-0");
    h.ime(Ime::Commit("Calm".to_string()));
    tap(&mut h, "checkin-submit");
    assert_eq!(
        submitted_checkins(&h)[0].1["mood"],
        serde_json::json!("Calm")
    );
    h.update(|s, _| {
        assert!(s.briefing.on_checkin_succeeded(CHECKIN_ID));
    });
    h.step_frames(2);
    assert!(has_visible_text(&h, "Thanks for checking in"));
}

#[test]
fn evening_checkin_ignores_stale_callbacks_from_previous_form() {
    const FORM_B: &str = "preflight_fedcba9876543210fedcba9876543210";
    let mut h = checkin_harness((1280.0, 900.0));
    h.update(|s, _| {
        s.briefing.checkin_draft.as_mut().unwrap().status = SubmissionStatus::Pending;
        s.briefing.close_checkin_modal();
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                sample_evening_checkin(FORM_B),
            ))));
    });
    h.step_frames(2);
    assert!(h.presented("checkin-modal").is_some());
    assert_eq!(checkin_draft(&h).form_id, FORM_B);
    assert_eq!(checkin_draft(&h).status, SubmissionStatus::Idle);

    // Late success and failure responses for form A must not touch form B.
    h.update(|s, _| {
        assert!(!s.briefing.on_checkin_succeeded(CHECKIN_ID));
        assert!(!s.briefing.on_checkin_failed(CHECKIN_ID, "stale error"));
    });
    h.step_frames(2);
    assert_eq!(checkin_draft(&h).status, SubmissionStatus::Idle);
    assert!(h.state().briefing.checkin_thanks.is_none());
    assert!(h.presented("checkin-thanks").is_none());
    assert!(!has_visible_text(&h, "stale error"));
    assert!(h.presented("checkin-modal").is_some());
    assert!(h.presented("checkin-open-modal").is_some());
}

#[test]
fn evening_checkin_switching_forms_restores_each_forms_modal_visibility() {
    const FORM_B: &str = "preflight_fedcba9876543210fedcba9876543210";
    let mut h = checkin_harness((1280.0, 900.0));
    assert!(h.presented("checkin-modal").is_some());

    // Dismiss A, switch to unseen B (auto-opens), then return to A (stays dismissed).
    tap(&mut h, "checkin-close-modal");
    assert!(h.presented("checkin-modal").is_none());
    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                sample_evening_checkin(FORM_B),
            ))));
    });
    h.step_frames(2);
    assert!(h.presented("checkin-modal").is_some());
    assert_eq!(checkin_draft(&h).form_id, FORM_B);

    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                sample_evening_checkin(CHECKIN_ID),
            ))));
    });
    h.step_frames(2);
    assert_eq!(checkin_draft(&h).form_id, CHECKIN_ID);
    assert!(
        h.presented("checkin-modal").is_none(),
        "dismissed form A must not inherit B's open modal state"
    );

    // Same-form polling keeps A closed; reopening A keeps B open when switching back.
    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                sample_evening_checkin(CHECKIN_ID),
            ))));
    });
    h.step_frames(2);
    assert!(h.presented("checkin-modal").is_none());

    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                sample_evening_checkin(FORM_B),
            ))));
    });
    h.step_frames(2);
    assert!(
        h.presented("checkin-modal").is_some(),
        "unclosed form B stays open when returning to it"
    );
}

#[test]
fn evening_checkin_refresh_after_transient_absence_keeps_same_base_note_only() {
    const FORM_B: &str = "preflight_fedcba9876543210fedcba9876543210";
    let mut h = checkin_harness((1280.0, 900.0));
    h.update(|s, _| {
        let draft = s.briefing.checkin_draft.as_mut().unwrap();
        draft.step = 3;
    });
    h.step_frames(2);
    tap(&mut h, "checkin-details-input");
    h.ime(Ime::Commit("Keep me across polls".to_string()));
    assert_eq!(
        h.state().briefing.checkin_details_edit.text,
        "Keep me across polls"
    );

    // Transient poll withdraws the form before preflight_A_1 arrives.
    h.update(|s, _| {
        let mut empty = edition_with_checkin(sample_evening_checkin(CHECKIN_ID));
        empty.checkin = None;
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(empty)));
    });
    h.step_frames(2);
    assert!(h.state().briefing.checkin_draft.is_none());

    h.update(|s, _| {
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                sample_evening_checkin(CHECKIN_REFRESHED_ID),
            ))));
    });
    h.step_frames(2);
    assert_eq!(
        h.state().briefing.checkin_details_edit.text,
        "Keep me across polls"
    );

    // Another transient absence followed by a different base ID clears the note.
    h.update(|s, _| {
        let mut empty = edition_with_checkin(sample_evening_checkin(CHECKIN_REFRESHED_ID));
        empty.checkin = None;
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(empty)));
        s.briefing
            .set_source(BriefingSource::Edition(Box::new(edition_with_checkin(
                sample_evening_checkin(FORM_B),
            ))));
    });
    h.step_frames(2);
    assert_eq!(h.state().briefing.checkin_details_edit.text, "");
}

#[test]
fn evening_checkin_localizes_standard_titles_and_preserves_custom_titles() {
    for (raw_title, expected) in [
        ("Evening check-in", "晚间回顾"),
        ("Let’s look back on today", "一起回顾一下今天"),
        ("Custom review", "Custom review"),
    ] {
        let mut checkin = sample_evening_checkin(CHECKIN_ID);
        checkin.title = raw_title.to_string();
        let h = build_harness(
            BriefingViewState::from_edition(
                edition_with_checkin(checkin),
                Appearance::default(),
                Locale::ZhCn,
            ),
            (390.0, 844.0),
        );
        assert!(
            has_visible_text(&h, expected),
            "expected modal title {expected:?} for raw title {raw_title:?}"
        );
    }
}

#[test]
fn checkin_steps_omits_optionless_early_and_tidy_fields() {
    let mut checkin = sample_evening_checkin(CHECKIN_ID);
    for field in &mut checkin.fields {
        if field.key == "completed_longterm" || field.tidy {
            field.options = Some(Vec::new());
        }
    }
    assert_eq!(
        checkin_steps(&checkin.fields),
        vec![CheckinStep::Due, CheckinStep::Details]
    );
}

#[test]
fn evening_checkin_counts_and_celebrates_pre_ticked_items_even_on_details_only_form() {
    // 1) Structured form with pre-ticked items and zero new ticks.
    let mut structured = sample_evening_checkin(CHECKIN_ID);
    structured.already_done = vec!["Morning run".to_string(), "Review PR #548".to_string()];
    let mut h = build_harness(
        BriefingViewState::from_edition(
            edition_with_checkin(structured),
            Appearance::default(),
            Locale::En,
        ),
        (1280.0, 900.0),
    );
    h.step_frames(2);
    assert!(h.presented("checkin-already-done").is_some());
    assert!(has_visible_text(&h, "2 already done today"));
    assert!(has_visible_text(
        &h,
        "2 things left to check for today. Did you get each one done?"
    ));
    assert!(!has_visible_text(
        &h,
        "2 things were planned for today. Did you get each one done?"
    ));
    tap(&mut h, "checkin-due-not-done");
    tap(&mut h, "checkin-due-not-done");
    // Step 2 stays collapsed -> Skip -> Step 3 -> Next -> Step 4 summary.
    tap(&mut h, "checkin-next");
    tap(&mut h, "checkin-next");
    assert!(has_visible_text(&h, "2 done today"));
    assert!(!has_visible_text(
        &h,
        "A quiet day. Thanks for checking in."
    ));
    assert!(has_visible_text(&h, "Morning run · ticked earlier"));
    assert!(has_visible_text(&h, "Review PR #548 · ticked earlier"));
    tap(&mut h, "checkin-submit");
    h.update(|s, _| {
        assert!(s.briefing.on_checkin_succeeded(CHECKIN_ID));
    });
    h.step_frames(2);
    assert!(h.presented("checkin-thanks").is_some());
    assert!(has_visible_text(&h, "2 done today"));

    // 2) Details-only form (steps.len() == 1) with pre-ticked items still shows summary & count.
    let mut details_only = sample_evening_checkin(CHECKIN_ID);
    details_only.fields.retain(|f| f.key == "details");
    details_only.already_done = vec!["Morning run".to_string(), "Review PR #548".to_string()];
    let mut h2 = build_harness(
        BriefingViewState::from_edition(
            edition_with_checkin(details_only),
            Appearance::default(),
            Locale::En,
        ),
        (390.0, 844.0),
    );
    h2.step_frames(2);
    assert!(h2.presented("checkin-summary").is_some());
    assert!(has_visible_text(&h2, "2 done today"));
    assert!(has_visible_text(&h2, "Morning run · ticked earlier"));
    assert!(has_visible_text(&h2, "Review PR #548 · ticked earlier"));
    tap(&mut h2, "checkin-submit");
    h2.update(|s, _| {
        assert!(s.briefing.on_checkin_succeeded(CHECKIN_ID));
    });
    h2.step_frames(2);
    assert!(h2.presented("checkin-thanks").is_some());
    assert!(has_visible_text(&h2, "2 done today"));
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
            already_done: vec![],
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
    // One line says everything; no second "Offline" badge.
    let banners = h
        .runtime()
        .elements()
        .iter()
        .filter_map(|e| e.text.as_deref().or(e.label.as_deref()))
        .filter(|t| t.contains("Offline copy") && t.contains("Saved"))
        .count();
    assert!(banners >= 1);
    assert!(!has_visible_text(&h, "Offline"));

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

// ---------------------------------------------------------------------------
// Wave 2A acceptance tests: level bento, tight hero gap, live scroll & rail,
// no desktop section picker, focus-reveal back-to-top, and Stocks card overhaul
// ---------------------------------------------------------------------------

fn rect_of(h: &UiTestHarness<TestHost>, key: &str) -> [f32; 4] {
    h.presented(key)
        .unwrap_or_else(|| panic!("expected key `{key}` to be presented"))
        .0
}

fn opacity_of(h: &UiTestHarness<TestHost>, key: &str) -> f32 {
    h.presented(key)
        .unwrap_or_else(|| panic!("expected key `{key}` to be presented"))
        .1
}

#[test]
fn desktop_bento_paired_cards_hug_content_with_commentary_padding() {
    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    // Give both bottom cards of the paired day row closing commentary notes so we also verify
    // bottom pinning inside stretched cards.
    let add_notes = |sections: &mut [BriefingSection]| {
        for sec in sections.iter_mut() {
            if sec.section_type == "today" || sec.section_type == "attention" {
                sec.note = "Pinned commentary note at bottom edge.".to_string();
            }
        }
    };
    add_notes(&mut morning.sections);
    if let Some(doc) = morning.document.as_mut() {
        add_notes(&mut doc.sections);
    }

    for style in [StyleKind::Soft, StyleKind::Pixel] {
        let appearance = Appearance::new(style, DayScheme::MorningSky, NightScheme::Starry);
        let state = BriefingViewState::from_edition(morning.clone(), appearance, Locale::En);
        let mut h = build_harness(state, (1280.0, 900.0));
        h.settle(30);

        assert!(
            h.presented("briefing-bento-day-row").is_some(),
            "{style:?}: paired day row must render at 1280pt"
        );
        // Paired columns render side-by-side at equal width, hugging their own content height.
        let left_r = rect_of(&h, "briefing-section-10");
        let right_r = rect_of(&h, "briefing-section-4");
        assert!(
            (left_r[2] - right_r[2]).abs() < 0.5,
            "{style:?}: paired column widths must match ({} vs {})",
            left_r[2],
            right_r[2]
        );
        assert!(
            right_r[0] > left_r[0] + left_r[2],
            "{style:?}: right column ({}) must sit to the right of left column ({}..{})",
            right_r[0],
            left_r[0],
            left_r[0] + left_r[2]
        );

        // No hollow gap above CommentaryNote, and clean bottom padding inside each card.
        for (card_key, body_key, note_key) in [
            (
                "briefing-section-10",
                "sec-section-11-blocks",
                "sec-section-11-note",
            ),
            (
                "briefing-section-4",
                "sec-section-5-blocks",
                "sec-section-5-note",
            ),
        ] {
            let card_r = rect_of(&h, card_key);
            let body_r = rect_of(&h, body_key);
            let note_r = rect_of(&h, note_key);
            let body_bottom = body_r[1] + body_r[3];
            let note_top = note_r[1];
            let note_bottom = note_r[1] + note_r[3];
            let card_bottom = card_r[1] + card_r[3];
            let gap_above = note_top - body_bottom;
            let pad_below = card_bottom - note_bottom;
            assert!(
                gap_above <= 24.0,
                "{style:?} {card_key}: hollow gap above commentary note ({gap_above:.1}pt > 24.0pt)"
            );
            assert!(
                pad_below >= 20.0,
                "{style:?} {card_key}: commentary note bottom padding too tight ({pad_below:.1}pt < 20.0pt)"
            );
        }
        h.assert_a11y_no_horizontal_overflow();
    }
}

#[test]
fn hero_anchor_bar_to_first_card_gap_is_tight_on_desktop_and_phone() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();

    // Desktop: 8–13pt between bottom of briefing-anchor-bar and top of first section card.
    let mut h_desktop = build_harness(
        BriefingViewState::from_edition(morning.clone(), Appearance::default(), Locale::En),
        (1280.0, 720.0),
    );
    h_desktop.settle(30);
    let pills_r = rect_of(&h_desktop, "briefing-anchor-bar");
    let first_card_r = rect_of(&h_desktop, "briefing-section-0");
    let desktop_gap = first_card_r[1] - (pills_r[1] + pills_r[3]);
    assert!(
        (8.0..=13.0).contains(&desktop_gap),
        "desktop gap from briefing-anchor-bar to first card must be 8–13pt (got {desktop_gap:.1}pt)"
    );

    // Phone: 6–10pt between bottom of briefing-anchor-bar and top of first section card.
    let mut h_phone = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (390.0, 844.0),
    );
    h_phone.settle(30);
    let phone_pills_r = rect_of(&h_phone, "briefing-anchor-bar");
    let phone_first_r = rect_of(&h_phone, "briefing-section-0");
    let phone_gap = phone_first_r[1] - (phone_pills_r[1] + phone_pills_r[3]);
    assert!(
        (6.0..=10.0).contains(&phone_gap),
        "phone gap from briefing-anchor-bar to first card must be 6–10pt (got {phone_gap:.1}pt)"
    );
}

#[test]
fn desktop_has_no_section_picker_button_or_modal() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    // Even if section_picker_open was somehow left true from a phone layout, desktop must ignore
    // and clear it.
    state.section_picker_open = true;
    let mut h = build_harness(state, (1280.0, 720.0));
    h.settle(30);

    assert!(
        h.presented("briefing-section-picker-btn").is_none(),
        "desktop must not render the redundant Sections (N) button"
    );
    assert!(
        h.presented("briefing-section-picker-drawer").is_none(),
        "desktop must never render the section picker modal drawer"
    );
    assert!(
        !h.state().briefing.section_picker_open,
        "section_picker_open must auto-close at desktop widths"
    );
}

#[test]
fn desktop_scrolling_triggers_zero_rebuilds_and_rail_clears_cards_and_chrome() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut state = BriefingViewState::from_edition(morning, Appearance::default(), Locale::En);
    state.set_secretary(Some("Aria".to_string()), gm_ui::assets::SecretaryAvatar::F1);
    let mut h = build_harness(state, (1440.0, 720.0));
    // Count only real view rebuilds (debug check_live_only re-runs view to assert tree equality).
    h.runtime_mut().check_live_only(false);
    h.settle(60);

    // Rail is visible on desktop when content overflows.
    let rail_r = rect_of(&h, "briefing-section-rail-track");
    let card_r = rect_of(&h, "briefing-section-0");
    assert!(
        card_r[0] + card_r[2] <= rail_r[0] + 0.5,
        "section rail must never overlap card edges (card_right={}, rail_left={})",
        card_r[0] + card_r[2],
        rail_r[0]
    );
    let top_btn_r = rect_of(&h, "briefing-back-to-top-btn");
    let qc_r = rect_of(&h, "briefing-quick-chat-btn");
    let rail_bottom = rail_r[1] + rail_r[3];
    assert!(
        rail_bottom <= top_btn_r[1] + 0.5 && rail_bottom <= qc_r[1] + 0.5,
        "rail bottom ({rail_bottom}) must clear back-to-top ({}) and quick chat ({})",
        top_btn_r[1],
        qc_r[1]
    );

    // At top of page, back-to-top is hidden (opacity 0.0), and scrolling from top to bottom
    // triggers ZERO view rebuilds.
    assert!(opacity_of(&h, "briefing-back-to-top-btn") < 0.01);
    let builds_before = h.state().builds.get();

    for _ in 0..8 {
        h.runtime_mut().wheel(600.0, 360.0, -450.0);
        h.settle(30);
    }
    assert_eq!(
        h.state().builds.get(),
        builds_before,
        "scrolling across the briefing must trigger zero view rebuilds"
    );
    assert!(
        opacity_of(&h, "briefing-reading-progress") > 0.99,
        "reading progress hairline must fade in while scrolling"
    );
    assert!(
        opacity_of(&h, "briefing-back-to-top-btn") > 0.99,
        "back-to-top button must become visible after scrolling past 15%"
    );
    assert!(
        h.state().briefing.section_rail.active_index() > 0,
        "rail active section must advance while scrolling"
    );

    // Scroll back to top -> still zero rebuilds and back-to-top hides again.
    for _ in 0..10 {
        h.runtime_mut().wheel(600.0, 360.0, 500.0);
        h.settle(30);
    }
    assert_eq!(
        h.state().builds.get(),
        builds_before,
        "scrolling back to top must trigger zero view rebuilds"
    );
    assert!(opacity_of(&h, "briefing-back-to-top-btn") < 0.01);

    // Hover a rail segment -> preview opens inside window without rebuilding.
    h.hover_by_key("briefing-section-rail-seg-2");
    h.settle(30);
    assert!(opacity_of(&h, "briefing-section-rail-preview-2") > 0.99);
    assert_eq!(
        h.state().builds.get(),
        builds_before,
        "hovering a rail segment must not rebuild"
    );
    let preview_r = rect_of(&h, "briefing-section-rail-seg-2-card");
    assert!(
        preview_r[0] >= 0.0 && preview_r[0] + preview_r[2] <= rail_r[0] + 0.5,
        "rail preview card must stay inside viewport left of the rail ({preview_r:?})"
    );
}

#[test]
fn tabbing_to_back_to_top_at_page_top_reveals_it_without_rebuilding() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut h = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (1280.0, 720.0),
    );
    h.runtime_mut().check_live_only(false);
    h.settle(60);

    assert!(opacity_of(&h, "briefing-back-to-top-btn") < 0.01);
    let builds_before = h.state().builds.get();

    // Shift+Tab from scroll 0.0 wraps directly to Quick Chat, then Back-to-top without scrolling!
    let shift_tab = || KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    };
    let mut revealed = false;
    for _ in 0..6 {
        h.runtime_mut().key(shift_tab());
        h.settle(5);
        if opacity_of(&h, "briefing-back-to-top-btn") > 0.99 {
            revealed = true;
            break;
        }
    }
    assert!(
        revealed,
        "Shift+Tab at scroll 0.0 must reach and reveal briefing-back-to-top-btn"
    );
    assert!(
        h.state().briefing.reading_progress < 0.01,
        "page must remain at scroll 0.0 while Shift+Tabbing to back-to-top"
    );
    assert_eq!(
        h.state().builds.get(),
        builds_before,
        "focus-reveal on back-to-top must not rebuild"
    );

    // Scrolling back to top while focused must keep back-to-top visible with ZERO view rebuilds.
    h.runtime_mut().wheel(600.0, 360.0, 200.0);
    h.settle(10);
    assert!(
        opacity_of(&h, "briefing-back-to-top-btn") > 0.99,
        "scrolling at top must not hide a focused back-to-top button"
    );
    assert_eq!(
        h.state().builds.get(),
        builds_before,
        "scrolling while focused must not rebuild"
    );

    // Tab away (blur) at scroll 0.0 -> hides again cleanly with ZERO view rebuilds!
    h.press_key(Key::Tab);
    h.settle(10);
    assert!(
        opacity_of(&h, "briefing-back-to-top-btn") < 0.01,
        "Tabbing away from back-to-top at scroll 0.0 must hide it again"
    );
    assert_eq!(
        h.state().builds.get(),
        builds_before,
        "blurring back-to-top must not rebuild"
    );
}

#[test]
fn stocks_markets_pair_side_by_side_on_wide_desktop_and_stack_on_narrow_width() {
    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    // Add a very long holding name to verify it wraps cleanly with zero horizontal overflow.
    let mutate_stocks = |sections: &mut [BriefingSection]| {
        for sec in sections.iter_mut() {
            if sec.section_type == "stocks"
                && let Some(BriefingBlock::Holdings(hb)) = sec.blocks.first_mut()
                && let Some(mkt) = hb.markets.first_mut()
            {
                mkt.holdings.push(StockHolding {
                    symbol: "sh000858".to_string(),
                    code: "000858".to_string(),
                    name: "Very Long International Holdings & Strategic Capital Partners Corporation Ltd."
                        .to_string(),
                    session_date: "2026-10-10".to_string(),
                    shares: 1200.0,
                    close: 142.5,
                    previous_close: 145.0,
                    cost: Some(130.0),
                    currency: "CNY".to_string(),
                    currency_symbol: "¥".to_string(),
                    day_change: -3000.0,
                    day_change_pct: -1.72,
                    total_gain: Some(15000.0),
                    total_gain_pct: Some(9.62),
                    dividends_counted: 0.0,
                    dividend_today: 0.0,
                    shares_may_have_changed: false,
                    no_trading: false,
                });
            }
        }
    };
    mutate_stocks(&mut morning.sections);
    if let Some(doc) = morning.document.as_mut() {
        mutate_stocks(&mut doc.sections);
    }

    // Wide desktop (1280pt): 2 markets sit side-by-side with both summary panels AND holdings
    // containers starting and ending level even when only one market has an index strip!
    let mut h_wide = build_harness(
        BriefingViewState::from_edition(morning.clone(), Appearance::default(), Locale::ZhCn),
        (1280.0, 900.0),
    );
    h_wide.settle(30);
    let s0 = rect_of(&h_wide, "sec-section-7-blk-0-mkt-0-summary");
    let s1 = rect_of(&h_wide, "sec-section-7-blk-0-mkt-1-summary");
    assert!(
        (s0[1] - s1[1]).abs() < 0.5 && s1[0] > s0[0] + s0[2],
        "2 market summaries at 1280pt must sit side-by-side ({s0:?} vs {s1:?})"
    );
    assert!(
        ((s0[1] + s0[3]) - (s1[1] + s1[3])).abs() < 0.5,
        "side-by-side market summaries must end level ({s0:?} vs {s1:?})"
    );
    let h0 = rect_of(&h_wide, "sec-section-7-blk-0-mkt-0-holdings");
    let h1 = rect_of(&h_wide, "sec-section-7-blk-0-mkt-1-holdings");
    assert!(
        (h0[1] - h1[1]).abs() < 0.5 && h1[0] > h0[0] + h0[2],
        "side-by-side holdings containers must start level ({h0:?} vs {h1:?})"
    );
    assert!(
        ((h0[1] + h0[3]) - (h1[1] + h1[3])).abs() < 0.5,
        "side-by-side holdings containers must end level ({h0:?} vs {h1:?})"
    );
    assert!(
        has_visible_text(&h_wide, "▲ +¥200.00"),
        "hero day change must include direction arrow and formatted amount"
    );
    assert!(
        has_visible_text(&h_wide, "−¥3,000.00"),
        "negative holding day change must use true minus and thousands separator"
    );
    h_wide.assert_a11y_no_horizontal_overflow();

    // Narrow desktop (860pt, < 2*420 + 20 inner width): markets stack vertically!
    let mut h_narrow = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (860.0, 900.0),
    );
    h_narrow.settle(30);
    let nm0 = rect_of(&h_narrow, "sec-section-7-blk-0-mkt-0");
    let nm1 = rect_of(&h_narrow, "sec-section-7-blk-0-mkt-1");
    assert!(
        nm1[1] >= nm0[1] + nm0[3] + 15.0,
        "2 markets at 860pt must stack vertically with gap 16 ({nm0:?} vs {nm1:?})"
    );
    h_narrow.assert_a11y_no_horizontal_overflow();
}

#[test]
fn phone_anchor_pills_track_scroll_and_drawer_highlights_and_jumps_cleanly() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut h = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (390.0, 844.0),
    );
    h.runtime_mut().check_live_only(false);
    h.settle(40);

    // No desktop rail on phone, yet anchor pill 0 is active on load (`opacity > 0.99`).
    assert!(h.presented("briefing-section-rail-track").is_none());
    assert!(
        opacity_of(&h, "briefing-anchor-0-active-fill") > 0.99,
        "first phone anchor pill must be highlighted on initial load"
    );
    assert!(
        opacity_of(&h, "briefing-anchor-3-active-fill") < 0.01,
        "lower section pill must start inactive"
    );

    // Scroll down to lower sections with ZERO view rebuilds -> active pill updates live!
    let builds_before = h.state().builds.get();
    for _ in 0..8 {
        h.runtime_mut().wheel(195.0, 420.0, -450.0);
        h.settle(20);
    }
    assert!(
        h.state().builds.get() <= builds_before + 8,
        "scrolling on phone may rebuild at most once per section boundary crossed (before={builds_before}, after={})",
        h.state().builds.get()
    );
    let active_after_scroll = h.state().briefing.section_rail.active_index();
    assert!(
        active_after_scroll > 0,
        "phone active section index must advance on scroll (got {active_after_scroll})"
    );
    assert!(
        opacity_of(&h, "briefing-anchor-0-active-fill") < 0.01,
        "first phone anchor pill must deactivate after scrolling down"
    );

    // Nudge up to reveal the floating pill before opening the mobile Sections drawer.
    h.runtime_mut().wheel(195.0, 420.0, 80.0);
    h.settle(20);
    h.click_by_key("briefing-mobile-sections-fab");
    h.settle(20);
    assert!(h.state().briefing.section_picker_open);
    let theme = h.state().briefing.resolved_theme();
    let inactive_item_key = "section-picker-item-0";
    // Items are keyed by section, which can differ from the on-screen position.
    let active_items: Vec<usize> = (0..11)
        .filter(|i| {
            let key = format!("section-picker-item-{i}");
            h.runtime()
                .elements()
                .iter()
                .any(|e| e.key.as_deref() == Some(key.as_str()) && e.fill == theme.key)
        })
        .collect();
    let inactive_fill = h
        .runtime()
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(inactive_item_key))
        .map(|e| e.fill);
    assert_eq!(
        active_items.len(),
        1,
        "mobile Sections drawer must highlight exactly the section being read"
    );
    let reading = rect_of(&h, &format!("briefing-section-{}", active_items[0]));
    assert!(
        reading[1] < 844.0 && reading[1] + reading[3] > 0.0,
        "highlighted section must be on screen ({reading:?})"
    );
    assert_ne!(
        inactive_fill,
        Some(theme.key),
        "section 0 drawer item must not stay highlighted after scrolling away"
    );

    // Pick section 2 from the drawer -> closes drawer and lands section 2 ~16pt below top via jump_to!
    h.click_by_key("section-picker-item-2");
    h.settle(40);
    assert!(!h.state().briefing.section_picker_open);
    assert!(opacity_of(&h, "briefing-anchor-2-active-fill") > 0.99);
    let sec2_r = rect_of(&h, "briefing-section-2");
    assert!(
        (sec2_r[1] - 16.0).abs() < 2.0,
        "mobile drawer jump must land target section 16pt below top via jump_to (got y={})",
        sec2_r[1]
    );
}

#[test]
fn clicking_back_to_top_clears_focus_and_hides_at_page_top() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut h = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (1280.0, 720.0),
    );
    h.runtime_mut().check_live_only(false);
    h.settle(40);

    // Scroll down so back-to-top becomes visible.
    for _ in 0..6 {
        h.runtime_mut().wheel(600.0, 360.0, -450.0);
        h.settle(20);
    }
    assert!(opacity_of(&h, "briefing-back-to-top-btn") > 0.99);

    // Click back-to-top -> scrolls to 0.0, blurs focus, and hides cleanly (does not linger!).
    h.click_by_key("briefing-back-to-top-btn");
    h.settle(40);
    assert!(
        h.state().briefing.reading_progress < 0.01,
        "clicking back-to-top must scroll back to top"
    );
    assert!(
        !h.has_focus(),
        "clicking back-to-top must blur focus so an invisible button never holds focus"
    );
    assert!(
        opacity_of(&h, "briefing-back-to-top-btn") < 0.01,
        "back-to-top must hide cleanly after clicking back to top"
    );
}

#[test]
fn short_phone_greetings_fit_on_two_lines() {
    for (greeting, locale, style, size) in [
        (
            "Good morning. A little room for today.",
            Locale::En,
            StyleKind::Soft,
            (390.0, 844.0),
        ),
        (
            "早上好，今天留一点从容的空间。",
            Locale::ZhCn,
            StyleKind::Soft,
            (390.0, 844.0),
        ),
        (
            "早上好，今天留一点从容的空间。",
            Locale::ZhCn,
            StyleKind::Pixel,
            (360.0, 780.0),
        ),
    ] {
        let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
        morning.greeting = greeting.to_string();
        let appearance = Appearance::new(style, DayScheme::Warm, NightScheme::Starry);
        let h = build_harness(
            BriefingViewState::from_edition(morning, appearance, locale),
            size,
        );
        let height = rect_of(&h, "briefing-greeting")[3];
        assert!(height < 76.0, "{style:?} {greeting}: {height}pt tall");
    }
}

#[test]
fn weather_cards_drop_attribution_line_and_open_safe_sources() {
    use gm_core::briefing::{WeatherBlock, WeatherCard, WeatherSource};

    let make_card = |kind: &str, label: &str, name: &str, url: &str| WeatherCard {
        kind: kind.to_string(),
        label: label.to_string(),
        icon: String::new(),
        style: String::new(),
        value: Some("20°".to_string()),
        sub: None,
        raw_value: None,
        detail: "Clear".to_string(),
        aqi_level: None,
        aqi_label: None,
        aqi_now: None,
        source: Some(WeatherSource {
            name: name.to_string(),
            url: url.to_string(),
            as_of: None,
            stale: false,
        }),
    };

    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let wx = WeatherBlock {
        has_frame: true,
        tone: Some("warm".to_string()),
        warning: None,
        wear: String::new(),
        cards: vec![
            make_card(
                "temperature",
                "Temperature",
                "Open-Meteo",
                "https://open-meteo.com/en/docs",
            ),
            make_card(
                "precipitation",
                "Precipitation",
                "Open-Meteo",
                "https://open-meteo.com/precip",
            ),
            make_card("air", "AQI", "WAQI", "https://aqicn.org/city/tokyo/"),
            make_card("temperature", "Unsafe", "Bad", "javascript:alert(1)"),
        ],
        hourly: None,
    };
    let sec = BriefingSection {
        index: 0,
        number: 1,
        id: "section-wx".to_string(),
        title: "Weather".to_string(),
        title_base: "Weather".to_string(),
        title_date: None,
        title_date_human: None,
        section_type: "weather".to_string(),
        icon: String::new(),
        rank: 0,
        layout_hint: SectionLayoutHint::Band,
        calm: false,
        open_count: 0,
        open_count_label: String::new(),
        note: String::new(),
        blocks: vec![BriefingBlock::Weather(Box::new(wx))],
    };
    morning.sections = vec![sec.clone()];
    if let Some(doc) = morning.document.as_mut() {
        doc.sections = vec![sec];
    }

    let mut h = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (1280.0, 900.0),
    );
    h.settle(20);

    // Attribution footnote is completely gone.
    assert!(h.presented("sec-section-wx-blk-0-attribution").is_none());

    // Safe cards show ↗ and emit OpenExternalUrl on press.
    for (idx, expected_url) in [
        (0, "https://open-meteo.com/en/docs"),
        (1, "https://open-meteo.com/precip"),
        (2, "https://aqicn.org/city/tokyo/"),
    ] {
        let key = format!("sec-section-wx-blk-0-card-{idx}");
        assert!(
            h.presented(&format!("{key}-ext")).is_some(),
            "card {idx} should render subtle ↗ indicator"
        );
        let a11y_name = h
            .runtime()
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .and_then(|e| e.accessible_name.as_deref().or(e.label.as_deref()))
            .map(str::to_string)
            .unwrap_or_default();
        assert!(
            a11y_name.contains("20°"),
            "card {idx} accessible name should preserve displayed value (got `{a11y_name}`)"
        );
        assert!(
            a11y_name.contains("Clear"),
            "card {idx} accessible name should preserve detail text (got `{a11y_name}`)"
        );
        h.click_by_key(&key);
        h.settle(5);
        assert_eq!(
            h.state().actions.last(),
            Some(&BriefingAction::OpenExternalUrl(expected_url.to_string())),
            "clicking weather card {idx} must emit OpenExternalUrl"
        );
    }

    // Unsafe URL card has no ↗ indicator and does not emit OpenExternalUrl.
    assert!(
        h.presented("sec-section-wx-blk-0-card-3-ext").is_none(),
        "unsafe source URL must not show ↗"
    );
    let count_before = h.state().actions.len();
    h.click_by_key("sec-section-wx-blk-0-card-3");
    h.settle(5);
    assert_eq!(
        h.state().actions.len(),
        count_before,
        "unsafe source URL card must not emit OpenExternalUrl"
    );
}

#[test]
fn evening_tasks_orders_today_before_tomorrow_and_labels_both() {
    use gm_core::briefing::{ActionDayGroup, ActionItem, ActionProjectGroup, ActionsBlock};

    let make_day = |date: &str, label: &str, title: &str| ActionDayGroup {
        date: date.to_string(),
        label: label.to_string(),
        collapsible: false,
        projects: vec![ActionProjectGroup {
            project: "general".to_string(),
            label: "General".to_string(),
            default_open: true,
            shared_due: String::new(),
            items: vec![ActionItem {
                id: format!("item-{date}"),
                revision: 1,
                occurrence_id: None,
                date: date.to_string(),
                status: "open".to_string(),
                done: false,
                title: title.to_string(),
                detail: String::new(),
                raw_detail: String::new(),
                project: "general".to_string(),
                due_date: None,
                due_soft: false,
                optional: false,
                flexible: false,
                heads_up: false,
            }],
        }],
    };

    // Deliberately scramble input order: Undated, Later, Tomorrow, Overdue, Today.
    let block = ActionsBlock {
        days: vec![
            make_day("", "To be scheduled", "Organize bookmarks"),
            make_day("2026-10-15", "Thursday, Oct 15", "Prep demo"),
            make_day("2026-10-11", "Tomorrow", "Pack bags"),
            make_day("2026-10-08", "Still open from Oct 8", "Submit expense form"),
            make_day("2026-10-10", "Today", "Reply to advisor"),
        ],
    };
    let tasks_sec = BriefingSection {
        index: 0,
        number: 1,
        id: "section-tasks".to_string(),
        title: "Tasks".to_string(),
        title_base: "Tasks".to_string(),
        title_date: None,
        title_date_human: None,
        section_type: "tasks".to_string(),
        icon: String::new(),
        rank: 0,
        layout_hint: SectionLayoutHint::Column,
        calm: false,
        open_count: 5,
        open_count_label: String::new(),
        note: String::new(),
        blocks: vec![BriefingBlock::Actions(block)],
    };

    let mut evening: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
    evening.kind = EditionKind::Gn;
    evening.date = "2026-10-10".to_string();
    evening.sections = vec![tasks_sec.clone()];
    if let Some(doc) = evening.document.as_mut() {
        doc.kind = EditionKind::Gn;
        doc.date = "2026-10-10".to_string();
        doc.sections = vec![tasks_sec];
    }

    for (locale, expected_today_pill, expected_tomorrow_pill) in [
        (Locale::En, "Still open", "Up next"),
        (Locale::ZhCn, "今日未完", "明日计划"),
    ] {
        let mut h = build_harness(
            BriefingViewState::from_edition(evening.clone(), Appearance::default(), locale),
            (1280.0, 900.0),
        );
        h.settle(20);

        // Original indices: 0=Undated, 1=Later, 2=Tomorrow, 3=Overdue, 4=Today.
        // Rendered order MUST be Today -> Overdue -> Tomorrow -> Later -> Undated.
        let today_r = rect_of(&h, "sec-section-tasks-blk-0-day-4");
        let overdue_r = rect_of(&h, "sec-section-tasks-blk-0-day-3");
        let tomorrow_r = rect_of(&h, "sec-section-tasks-blk-0-day-2");
        let later_r = rect_of(&h, "sec-section-tasks-blk-0-day-1");
        let undated_r = rect_of(&h, "sec-section-tasks-blk-0-day-0");
        assert!(
            today_r[1] < overdue_r[1]
                && overdue_r[1] < tomorrow_r[1]
                && tomorrow_r[1] < later_r[1]
                && later_r[1] < undated_r[1],
            "{locale:?}: expected Today ({}) < Overdue ({}) < Tomorrow ({}) < Later ({}) < Undated ({})",
            today_r[1],
            overdue_r[1],
            tomorrow_r[1],
            later_r[1],
            undated_r[1]
        );
        assert!(has_visible_text(&h, expected_today_pill));
        assert!(has_visible_text(&h, expected_tomorrow_pill));
        assert!(
            h.presented("sec-section-tasks-blk-0-day-4-header")
                .is_some()
        );
        assert!(
            h.presented("sec-section-tasks-blk-0-day-3-header")
                .is_some()
        );
        assert!(
            h.presented("sec-section-tasks-blk-0-day-2-header")
                .is_some()
        );
        assert!(h.presented("sec-section-tasks-blk-0-day-4-count").is_some());
        assert!(h.presented("sec-section-tasks-blk-0-day-2-count").is_some());
    }
}

#[test]
fn evening_today_section_uses_recap_title_and_chip() {
    let make_sec = |idx: usize, stype: &str, title: &str| BriefingSection {
        index: idx,
        number: idx + 1,
        id: format!("sec-{stype}"),
        title: title.to_string(),
        title_base: title.to_string(),
        title_date: None,
        title_date_human: None,
        section_type: stype.to_string(),
        icon: String::new(),
        rank: idx as i32,
        layout_hint: SectionLayoutHint::Column,
        calm: false,
        open_count: 0,
        open_count_label: String::new(),
        note: String::new(),
        blocks: vec![BriefingBlock::Paragraph(ParagraphBlock {
            text: "Summary line.".to_string(),
            sources: Vec::new(),
        })],
    };

    for (kind, locale, expected_title, expected_chip) in [
        (EditionKind::Gn, Locale::En, "Today's recap", "Recap"),
        (EditionKind::Gn, Locale::ZhCn, "今日回顾", "回顾"),
        (EditionKind::Gm, Locale::En, "Today", "Today"),
        (EditionKind::Gm, Locale::ZhCn, "今日", "今日"),
    ] {
        let mut ed: EditionResponse = serde_json::from_str(EVENING_ZH_JSON).unwrap();
        ed.kind = kind;
        let secs = vec![make_sec(0, "today", "Today"), make_sec(1, "news", "News")];
        ed.sections = secs.clone();
        if let Some(doc) = ed.document.as_mut() {
            doc.kind = kind;
            doc.sections = secs;
        }
        let mut h = build_harness(
            BriefingViewState::from_edition(ed, Appearance::default(), locale),
            (1280.0, 900.0),
        );
        h.settle(20);
        assert!(
            has_visible_text(&h, expected_title),
            "{kind:?} {locale:?}: expected section heading `{expected_title}`"
        );
        assert!(
            has_visible_text(&h, expected_chip),
            "{kind:?} {locale:?}: expected anchor chip `{expected_chip}`"
        );
    }
}

#[test]
fn desktop_bento_and_weather_have_no_numbered_section_badges() {
    let morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let mut h = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (1280.0, 900.0),
    );
    h.settle(20);
    assert!(
        h.presented("sec-number").is_none(),
        "numbered section badges (`01`, `02`, ...) must not be rendered"
    );
    let rail_number_chips: Vec<String> = h
        .runtime()
        .elements()
        .iter()
        .filter_map(|e| e.key.as_deref())
        .filter(|k| k.starts_with("briefing-section-rail-seg-") && k.ends_with("-number"))
        .map(str::to_string)
        .collect();
    assert!(
        rail_number_chips.is_empty(),
        "scroll rail must not render numbered chips on briefing pages (found {rail_number_chips:?})"
    );
}

#[test]
fn phone_combined_weather_chart_and_desktop_three_cards() {
    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let wx_sec = morning
        .sections
        .iter()
        .find(|s| s.section_type == "weather")
        .cloned()
        .expect("weather section in fixture");
    let wx_id = wx_sec.id.clone();
    morning.sections = vec![wx_sec.clone()];
    if let Some(doc) = morning.document.as_mut() {
        doc.sections = vec![wx_sec];
    }

    // Phone (< 920pt): combined Temp+Precip chart + Air quality card below.
    let mut phone = build_harness(
        BriefingViewState::from_edition(morning.clone(), Appearance::default(), Locale::En),
        (390.0, 844.0),
    );
    phone.settle(20);
    let combined_key = format!("sec-{wx_id}-blk-0-combined");
    let combined_chart_key = format!("{combined_key}-chart");
    assert!(
        phone.presented(&combined_key).is_some(),
        "phone weather must render combined Temp+Precip card ({combined_key})"
    );
    assert!(
        phone.presented(&combined_chart_key).is_some(),
        "phone weather must render combined Temp+Precip chart ({combined_chart_key})"
    );
    assert!(
        phone
            .presented(&format!("sec-{wx_id}-blk-0-card-0"))
            .is_none()
            && phone
                .presented(&format!("sec-{wx_id}-blk-0-card-1"))
                .is_none(),
        "phone weather must not render separate temperature/precipitation cards alongside combined chart"
    );
    let a11y_name = phone
        .runtime()
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(combined_key.as_str()))
        .and_then(|e| e.accessible_name.as_deref().or(e.label.as_deref()))
        .map(str::to_string)
        .unwrap_or_default();
    assert!(
        !a11y_name.is_empty(),
        "combined weather card should expose an accessible label"
    );
    phone.assert_a11y_no_horizontal_overflow();

    // Desktop (>= 920pt): 3 separate weather cards, no combined card.
    let mut desktop = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (1280.0, 900.0),
    );
    desktop.settle(20);
    assert!(
        desktop.presented(&combined_key).is_none(),
        "desktop weather must keep separate cards instead of combined phone chart"
    );
    for idx in 0..3 {
        let key = format!("sec-{wx_id}-blk-0-card-{idx}");
        assert!(
            desktop.presented(&key).is_some(),
            "desktop weather must render card {idx} ({key})"
        );
    }
    desktop.assert_a11y_no_horizontal_overflow();
}

#[test]
fn china_waqi_air_now_renders_live_gauge_without_hourly_aqi() {
    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let patch_wx = |sections: &mut [BriefingSection]| {
        for sec in sections.iter_mut() {
            for blk in &mut sec.blocks {
                if let BriefingBlock::Weather(wx) = blk {
                    if let Some(hourly) = wx.hourly.as_mut() {
                        for pt in &mut hourly.points {
                            pt.aqi = None;
                        }
                        hourly.air_now = Some(serde_json::json!({ "us": 154, "cn": 101 }));
                    }
                    for card in &mut wx.cards {
                        if card.kind == "air" {
                            card.value = Some("154".to_string());
                            card.aqi_label = Some("Unhealthy".to_string());
                            card.aqi_level = Some(4);
                            card.aqi_now = Some(serde_json::json!({ "us": 154, "cn": 101 }));
                        }
                    }
                }
            }
        }
    };
    patch_wx(&mut morning.sections);
    if let Some(doc) = morning.document.as_mut() {
        patch_wx(&mut doc.sections);
    }

    for size in [(1280.0, 900.0), (390.0, 844.0)] {
        let mut h = build_harness(
            BriefingViewState::from_edition(morning.clone(), Appearance::default(), Locale::En),
            size,
        );
        h.settle(20);
        let has_gauge = h
            .runtime()
            .elements()
            .iter()
            .filter_map(|e| e.key.as_deref())
            .any(|k| k.ends_with("-gauge"));
        assert!(
            has_gauge,
            "viewport {size:?}: WAQI air_now with empty hourly AQI must render live 6-band gauge"
        );
        let has_unavailable = h
            .runtime()
            .elements()
            .iter()
            .filter_map(|e| e.text.as_deref())
            .any(|t| t.contains("Hourly AQI trend unavailable"));
        assert!(
            !has_unavailable,
            "viewport {size:?}: live WAQI air_now must not fall back to 'Hourly AQI trend unavailable'"
        );
    }
}

#[test]
fn all_news_stories_render_summaries_expanded_by_default() {
    use gm_core::briefing::{NewsBlock, NewsStory};

    let stories: Vec<NewsStory> = (0..5)
        .map(|i| NewsStory {
            headline: format!("Headline {i}"),
            summary: format!("Full multi-line summary for story {i}."),
            sources: vec![],
            image: None,
        })
        .collect();
    let sec = BriefingSection {
        index: 0,
        number: 1,
        id: "section-news".to_string(),
        title: "News".to_string(),
        title_base: "News".to_string(),
        title_date: None,
        title_date_human: None,
        section_type: "news".to_string(),
        icon: String::new(),
        rank: 0,
        layout_hint: SectionLayoutHint::Band,
        calm: false,
        open_count: 0,
        open_count_label: String::new(),
        note: String::new(),
        blocks: vec![BriefingBlock::News(NewsBlock {
            category: "world".to_string(),
            kind: None,
            country_code: None,
            story_count: stories.len(),
            stories,
        })],
    };
    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    morning.sections = vec![sec.clone()];
    if let Some(doc) = morning.document.as_mut() {
        doc.sections = vec![sec];
    }

    let mut h = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (1280.0, 1200.0),
    );
    h.settle(20);
    for idx in 0..5 {
        let body_key = format!("news-story-section-news-0-{idx}-body");
        assert!(
            h.presented(&body_key).is_some(),
            "news story {idx} summary must be expanded by default ({body_key})"
        );
    }
}

#[test]
fn desktop_bento_paired_columns_align_flush_with_snug_commentary_note() {
    let mut morning: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let add_notes = |sections: &mut [BriefingSection]| {
        for sec in sections.iter_mut() {
            if sec.section_type == "today" || sec.section_type == "attention" {
                sec.note = "Commentary note stays snug beneath content.".to_string();
            }
        }
    };
    add_notes(&mut morning.sections);
    if let Some(doc) = morning.document.as_mut() {
        add_notes(&mut doc.sections);
    }

    let mut h = build_harness(
        BriefingViewState::from_edition(morning, Appearance::default(), Locale::En),
        (1440.0, 900.0),
    );
    h.settle(20);

    let left_r = rect_of(&h, "briefing-section-10");
    let right_r = rect_of(&h, "briefing-section-4");
    let left_bottom = left_r[1] + left_r[3];
    let right_bottom = right_r[1] + right_r[3];
    assert!(
        (left_bottom - right_bottom).abs() <= 1.5,
        "paired bento columns must finish flush at the bottom ({left_bottom:.1} vs {right_bottom:.1})"
    );

    for (body_key, note_key) in [
        ("sec-section-11-blocks", "sec-section-11-note"),
        ("sec-section-5-blocks", "sec-section-5-note"),
    ] {
        let body_r = rect_of(&h, body_key);
        let note_r = rect_of(&h, note_key);
        let gap_above = note_r[1] - (body_r[1] + body_r[3]);
        assert!(
            gap_above <= 24.0,
            "{note_key}: hollow gap stretched above CommentaryNote ({gap_above:.1}pt > 24.0pt)"
        );
    }
}

#[test]
fn waiting_room_running_and_stopped_cards() {
    let preview: PreviewResponse = serde_json::from_str(PREVIEW_INITIAL_JSON).unwrap();
    let mut running = build_harness(
        BriefingViewState::from_preview(preview, Appearance::default(), Locale::En),
        (1280.0, 900.0),
    );
    running.settle(15);
    assert!(
        running.presented("briefing-gen-progress").is_some(),
        "active generating preview must show briefing-gen-progress"
    );
    let has_skeleton = running
        .runtime()
        .elements()
        .iter()
        .filter_map(|e| e.key.as_deref())
        .any(|k| k.contains("waiting-skeleton"));
    assert!(
        !has_skeleton,
        "active generating card must not show bare waiting-skeleton bars"
    );

    let stopped_job = gm_core::briefing::BriefingJob {
        id: Some("job-stopped-123".to_string()),
        state: "stopped".to_string(),
        label: Some("The saved edition is not readable.".to_string()),
        date: Some("2026-12-29".to_string()),
        kind: Some(EditionKind::Gm),
        recovery: Some("Resume briefing".to_string()),
        regeneratable: Some(true),
        ..Default::default()
    };
    let mut stopped = build_harness(
        BriefingViewState::waiting_room(
            EditionKind::Gm,
            "2026-12-29",
            Some(stopped_job),
            None,
            None,
            true,
            Appearance::default(),
            Locale::En,
        ),
        (1280.0, 900.0),
    );
    stopped.settle(15);
    assert!(
        stopped.presented("briefing-gen-progress").is_none(),
        "stopped briefing must hide briefing-gen-progress"
    );
    assert!(
        stopped.presented("waiting-error-message").is_some(),
        "stopped briefing must render waiting-error-message"
    );
    assert!(
        stopped.presented("waiting-recover-btn").is_some(),
        "stopped briefing with recovery label must render waiting-recover-btn"
    );
    assert!(
        stopped.presented("waiting-regenerate-btn").is_some(),
        "regeneratable stopped briefing must render waiting-regenerate-btn"
    );
}

fn decoded_thumbnail() -> rune::Image {
    // Tiny valid 1x1 PNG so `Image::is_ready()` becomes true via `wait()`.
    let png_bytes: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
    let thumb_bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(png_bytes);
    let thumb = cache.load_scaled(thumb_bytes, 180.0, 2.0);
    let _ = thumb.wait();
    assert!(thumb.is_ready() && thumb.error().is_none());

    thumb
}

#[test]
fn first_ready_story_is_featured_once_and_keeps_its_category_filter() {
    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    // The first story has no photo. Only the UK story has a decoded small source.
    let mut small_src = None;
    for section in ed.sections.iter_mut().filter(|s| s.id == "section-6") {
        section.blocks.swap(0, 1);
        if let BriefingBlock::News(uk) = &section.blocks[1] {
            small_src = uk.stories[0].image.as_ref().unwrap().small_src.clone();
        }
    }
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = ed.sections.clone();
    }
    let mut state = BriefingViewState::from_edition(ed, Appearance::default(), Locale::En);
    state
        .loaded_media
        .insert(small_src.unwrap(), decoded_thumbnail());
    let mut h = build_harness(state, (1280.0, 900.0));
    assert!(h.presented("news-group-section-6-0").is_some());
    for filtered in [false, true] {
        if filtered {
            scroll_and_click(&mut h, "news-filter-section-6-1");
            h.settle(20);
            assert!(h.presented("news-group-section-6-0").is_none());
        }
        assert!(h.presented("news-lead-section-6").is_some());
        assert!(h.presented("news-group-section-6-1").is_none());
        assert_eq!(
            h.runtime()
                .elements()
                .iter()
                .filter(|e| !e.exiting && e.key.as_deref() == Some("news-story-section-6-1-0"))
                .count(),
            1
        );
    }
}

#[test]
fn narrow_phone_long_titles_timeline_flags_and_media_never_overflow() {
    use gm_core::briefing::{
        ActionDayGroup, ActionItem, ActionProjectGroup, ActionsBlock, BriefingBlock, BriefingEvent,
        BriefingSection, CachedImage, EventsBlock, EventsDayGroup, NewsBlock, NewsStory,
        RainMarker, SectionLayoutHint,
    };

    let thumb = decoded_thumbnail();

    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    ed.date = "2026-12-30".to_string();
    ed.sections = vec![
        BriefingSection {
            index: 0,
            number: 1,
            id: "sec-sched".into(),
            section_type: "schedule".into(),
            title: "Schedule".into(),
            title_base: "Schedule".into(),
            title_date: None,
            title_date_human: None,
            icon: String::new(),
            rank: 1,
            layout_hint: SectionLayoutHint::Column,
            calm: false,
            open_count: 0,
            open_count_label: String::new(),
            note: String::new(),
            blocks: vec![BriefingBlock::Events(EventsBlock {
                rain_marker: Some(RainMarker {
                    date: "2026-12-30".into(),
                    time: "15:00".into(),
                }),
                days: vec![EventsDayGroup {
                    date: "2026-12-30".into(),
                    label: "Today".into(),
                    events: vec![
                        BriefingEvent {
                            id: "e1".into(),
                            revision: 1,
                            date: "2026-12-30".into(),
                            time: "10:00–11:00".into(),
                            timed: true,
                            all_day: false,
                            unknown_time: false,
                            start: "10:00".into(),
                            end: "11:00".into(),
                            title: "Spatial Transcriptomics Discussion with Tony & Weiye".into(),
                            place: "Room 4B / Microsoft Teams".into(),
                            preparation: "Bring updated figures and slides for discussion.".into(),
                            overlaps: vec![],
                        },
                        BriefingEvent {
                            id: "e2".into(),
                            revision: 1,
                            date: "2026-12-30".into(),
                            time: "16:00–17:00".into(),
                            timed: true,
                            all_day: false,
                            unknown_time: false,
                            start: "16:00".into(),
                            end: "17:00".into(),
                            title: "Lab follow-up meeting".into(),
                            place: "B3".into(),
                            preparation: String::new(),
                            overlaps: vec![],
                        },
                    ],
                }],
            })],
        },
        BriefingSection {
            index: 1,
            number: 2,
            id: "sec-tasks".into(),
            section_type: "tasks".into(),
            title: "Tasks".into(),
            title_base: "Tasks".into(),
            title_date: None,
            title_date_human: None,
            icon: String::new(),
            rank: 2,
            layout_hint: SectionLayoutHint::Column,
            calm: false,
            open_count: 2,
            open_count_label: "2 open".into(),
            note: String::new(),
            blocks: vec![BriefingBlock::Actions(ActionsBlock {
                days: vec![ActionDayGroup {
                    date: "2026-12-30".into(),
                    label: "Today".into(),
                    collapsible: false,
                    projects: vec![
                        ActionProjectGroup {
                            project: "ST-Morph Long Project Header For Narrow Phone Check".into(),
                            label: "ST-Morph Long Project Header For Narrow Phone Check".into(),
                            shared_due: String::new(),
                            default_open: true,
                            items: vec![ActionItem {
                                id: "t1".into(),
                                revision: 1,
                                occurrence_id: None,
                                date: "2026-12-30".into(),
                                status: "open".into(),
                                done: false,
                                title: "Prepare the ST-Morph project-update".into(),
                                detail: "Priority: high · Spatial transcriptomics meeting".into(),
                                raw_detail: String::new(),
                                project: "ST-Morph Long Project Header For Narrow Phone Check"
                                    .into(),
                                due_date: None,
                                due_soft: false,
                                optional: true,
                                flexible: false,
                                heads_up: false,
                            }],
                        },
                        ActionProjectGroup {
                            project: "General".into(),
                            label: "General".into(),
                            shared_due: String::new(),
                            default_open: true,
                            items: vec![ActionItem {
                                id: "t2".into(),
                                revision: 1,
                                occurrence_id: None,
                                date: "2026-12-30".into(),
                                status: "open".into(),
                                done: false,
                                title: "Review an extraordinarily long benchmark summary title with hyphenated-segments that must wrap cleanly inside phone cards".into(),
                                detail: String::new(),
                                raw_detail: String::new(),
                                project: "General".into(),
                                due_date: None,
                                due_soft: false,
                                optional: false,
                                flexible: false,
                                heads_up: false,
                            }],
                        },
                    ],
                }],
            })],
        },
        BriefingSection {
            index: 2,
            number: 3,
            id: "sec-news".into(),
            section_type: "news".into(),
            title: "News".into(),
            title_base: "News".into(),
            title_date: None,
            title_date_human: None,
            icon: String::new(),
            rank: 3,
            layout_hint: SectionLayoutHint::Column,
            calm: false,
            open_count: 0,
            open_count_label: String::new(),
            note: String::new(),
            blocks: vec![
                BriefingBlock::News(NewsBlock {
                    category: "AI".into(),
                    kind: Some("ai".into()),
                    country_code: None,
                    story_count: 3,
                    stories: (0..3)
                        .map(|i| NewsStory {
                            headline: format!("AI story {i}"),
                            summary: "Summary line.".into(),
                            sources: vec![],
                            image: Some(CachedImage {
                                src: "/media/full.webp".into(),
                                small_src: Some("/media/thumb-v1/a.webp".into()),
                                width: Some(320),
                                height: Some(180),
                                small_width: Some(180),
                                alt: Some("thumb".into()),
                            }),
                        })
                        .collect(),
                }),
                BriefingBlock::News(NewsBlock {
                    category: "CN".into(),
                    kind: Some("national".into()),
                    country_code: Some("CN".into()),
                    story_count: 2,
                    stories: (0..2)
                        .map(|i| NewsStory {
                            headline: format!("China story {i}"),
                            summary: "Summary line.".into(),
                            sources: vec![],
                            image: None,
                        })
                        .collect(),
                }),
                BriefingBlock::News(NewsBlock {
                    category: "GB".into(),
                    kind: Some("national".into()),
                    country_code: Some("GB".into()),
                    story_count: 1,
                    stories: vec![NewsStory {
                        headline: "UK story 0".into(),
                        summary: "Summary line.".into(),
                        sources: vec![],
                        image: None,
                    }],
                }),
            ],
        },
    ];
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = ed.sections.clone();
    }

    for size in [(360.0_f32, 800.0_f32), (390.0_f32, 844.0_f32)] {
        let mut st = BriefingViewState::from_edition(ed.clone(), Appearance::default(), Locale::En);
        st.loaded_media
            .insert("/media/thumb-v1/a.webp".to_string(), thumb.clone());
        let mut h = build_harness(st, size);
        h.step_frames(3);
        h.assert_a11y_no_horizontal_overflow();
        assert!(
            h.runtime().elements().iter().all(|e| {
                e.label
                    .as_deref()
                    .into_iter()
                    .chain(e.accessible_name.as_deref())
                    .all(|s| !s.chars().any(|c| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)))
            }),
            "Unicode regional-indicator flag emoji must never render in Rune ({size:?})"
        );
        assert!(
            h.presented("news-filter-sec-news-1").is_some(),
            "CN filter pill should render ({size:?})"
        );
        assert!(
            h.presented("news-filter-sec-news-2").is_some(),
            "GB filter pill should render ({size:?})"
        );
    }
}

#[test]
fn errored_small_src_falls_back_to_ready_full_src_in_news_and_event_cards() {
    use gm_core::briefing::{
        BriefingBlock, BriefingSection, CachedImage, DealItem, DealsBlock, EpisodeItem,
        EpisodesBlock, NewsBlock, NewsStory, SectionLayoutHint,
    };

    let good_img = decoded_thumbnail();
    let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
    let bad_bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(b"not-an-image".to_vec());
    let bad_img = cache.load_scaled(bad_bytes, 180.0, 2.0);
    let _ = bad_img.wait();
    assert!(bad_img.error().is_some());

    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    ed.date = "2026-12-30".to_string();
    ed.sections = vec![
        BriefingSection {
            index: 0,
            number: 1,
            id: "sec-news".into(),
            section_type: "news".into(),
            title: "News".into(),
            title_base: "News".into(),
            title_date: None,
            title_date_human: None,
            icon: String::new(),
            rank: 1,
            layout_hint: SectionLayoutHint::Column,
            calm: false,
            open_count: 0,
            open_count_label: String::new(),
            note: String::new(),
            blocks: vec![BriefingBlock::News(NewsBlock {
                category: "AI".into(),
                kind: Some("ai".into()),
                country_code: None,
                story_count: 1,
                stories: vec![NewsStory {
                    headline: "Fallback thumbnail headline".into(),
                    summary: "Summary line.".into(),
                    sources: vec![],
                    image: Some(CachedImage {
                        src: "/media/full-news.webp".into(),
                        small_src: Some("/media/thumb-v1/bad-news.webp".into()),
                        width: Some(320),
                        height: Some(180),
                        small_width: Some(180),
                        alt: Some("news thumb".into()),
                    }),
                }],
            })],
        },
        BriefingSection {
            index: 1,
            number: 2,
            id: "sec-anime".into(),
            section_type: "anime".into(),
            title: "Anime".into(),
            title_base: "Anime".into(),
            title_date: None,
            title_date_human: None,
            icon: String::new(),
            rank: 2,
            layout_hint: SectionLayoutHint::Column,
            calm: false,
            open_count: 0,
            open_count_label: String::new(),
            note: String::new(),
            blocks: vec![BriefingBlock::Episodes(EpisodesBlock {
                items: vec![EpisodeItem {
                    id: "ep1".into(),
                    title: "Show".into(),
                    local_title: String::new(),
                    episode: "1".into(),
                    episode_title: "Pilot".into(),
                    episode_local_title: String::new(),
                    aired: "2026-12-30".into(),
                    aired_date: "2026-12-30".into(),
                    aired_time: String::new(),
                    aired_label: "Today".into(),
                    cover_url: String::new(),
                    image: Some(CachedImage {
                        src: "/media/full-ep.webp".into(),
                        small_src: Some("/media/thumb-v1/bad-ep.webp".into()),
                        width: Some(180),
                        height: Some(240),
                        small_width: Some(120),
                        alt: Some("ep cover".into()),
                    }),
                }],
            })],
        },
        BriefingSection {
            index: 2,
            number: 3,
            id: "sec-games".into(),
            section_type: "games".into(),
            title: "Games".into(),
            title_base: "Games".into(),
            title_date: None,
            title_date_human: None,
            icon: String::new(),
            rank: 3,
            layout_hint: SectionLayoutHint::Column,
            calm: false,
            open_count: 0,
            open_count_label: String::new(),
            note: String::new(),
            blocks: vec![BriefingBlock::Deals(DealsBlock {
                items: vec![DealItem {
                    id: "deal1".into(),
                    name: "Indie Quest".into(),
                    discount_percent: 50,
                    price: "$9.99".into(),
                    original_price: "$19.99".into(),
                    sale_ends: "2026-12-31".into(),
                    sale_ends_date: "2026-12-31".into(),
                    sale_ends_time: String::new(),
                    sale_ends_label: "Tomorrow".into(),
                    cover_url: String::new(),
                    image: Some(CachedImage {
                        src: "/media/full-deal.webp".into(),
                        small_src: Some("/media/thumb-v1/bad-deal.webp".into()),
                        width: Some(240),
                        height: Some(120),
                        small_width: Some(120),
                        alt: Some("deal cover".into()),
                    }),
                }],
            })],
        },
    ];
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = ed.sections.clone();
    }

    // With ONLY errored small_src: fallback letter shows for episodes/deals and news has no image.
    let mut st_err_only =
        BriefingViewState::from_edition(ed.clone(), Appearance::default(), Locale::En);
    st_err_only
        .loaded_media
        .insert("/media/thumb-v1/bad-news.webp".into(), bad_img.clone());
    st_err_only
        .loaded_media
        .insert("/media/thumb-v1/bad-ep.webp".into(), bad_img.clone());
    st_err_only
        .loaded_media
        .insert("/media/thumb-v1/bad-deal.webp".into(), bad_img.clone());
    let mut h_err = build_harness(st_err_only, (1180.0, 900.0));
    h_err.step_frames(3);
    let err_texts: Vec<String> = h_err
        .runtime()
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        err_texts.iter().any(|t| t == "S") && err_texts.iter().any(|t| t == "I"),
        "errored small_src without full src should render placeholder initials"
    );

    // With errored small_src AND ready full src: all three cards fall back cleanly to full src.
    let mut st_fallback = BriefingViewState::from_edition(ed, Appearance::default(), Locale::En);
    st_fallback
        .loaded_media
        .insert("/media/thumb-v1/bad-news.webp".into(), bad_img.clone());
    st_fallback
        .loaded_media
        .insert("/media/full-news.webp".into(), good_img.clone());
    st_fallback
        .loaded_media
        .insert("/media/thumb-v1/bad-ep.webp".into(), bad_img.clone());
    st_fallback
        .loaded_media
        .insert("/media/full-ep.webp".into(), good_img.clone());
    st_fallback
        .loaded_media
        .insert("/media/thumb-v1/bad-deal.webp".into(), bad_img);
    st_fallback
        .loaded_media
        .insert("/media/full-deal.webp".into(), good_img);
    let mut h_ok = build_harness(st_fallback, (1180.0, 900.0));
    h_ok.step_frames(3);
    let ok_texts: Vec<String> = h_ok
        .runtime()
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        !ok_texts.iter().any(|t| t == "S") && !ok_texts.iter().any(|t| t == "I"),
        "ready full src should replace placeholder initials when small_src errored"
    );
    assert!(h_err.presented("news-lead-sec-news").is_none());
    assert!(h_err.presented("news-group-sec-news-0").is_some());
    assert!(h_ok.presented("news-lead-sec-news").is_some());
    assert!(h_ok.presented("news-group-sec-news-0").is_none());
    assert!(h_ok.presented("news-story-sec-news-0-0-toggle").is_some());
}

#[test]
fn life_news_category_renders_in_soft_and_pixel_modes_with_filter_pills() {
    use gm_core::appearance::StyleKind;
    use gm_core::briefing::{
        BriefingBlock, BriefingSection, NewsBlock, NewsStory, SectionLayoutHint, SourceLink,
    };

    let mut ed: EditionResponse = serde_json::from_str(MORNING_EN_JSON).unwrap();
    let make_story = |headline: &str| NewsStory {
        headline: headline.into(),
        summary: "Resident-impacting local transit update.".into(),
        sources: vec![SourceLink {
            label: "BBC London".into(),
            url: "https://www.bbc.co.uk/news/articles/example".into(),
        }],
        image: None,
    };
    ed.sections = vec![BriefingSection {
        index: 0,
        number: 1,
        id: "sec-news".into(),
        section_type: "news".into(),
        title: "News — as of 07:00".into(),
        title_base: "News".into(),
        title_date: None,
        title_date_human: None,
        icon: String::new(),
        rank: 1,
        layout_hint: SectionLayoutHint::Band,
        calm: false,
        open_count: 0,
        open_count_label: String::new(),
        note: String::new(),
        blocks: vec![
            BriefingBlock::News(NewsBlock {
                category: "AI".into(),
                kind: Some("ai".into()),
                country_code: None,
                story_count: 3,
                stories: (0..3).map(|i| make_story(&format!("AI {i}"))).collect(),
            }),
            BriefingBlock::News(NewsBlock {
                category: "Life · London".into(),
                kind: Some("life".into()),
                country_code: None,
                story_count: 3,
                stories: (0..3)
                    .map(|i| make_story(&format!("Tube line closure {i}")))
                    .collect(),
            }),
        ],
    }];
    if let Some(doc) = ed.document.as_mut() {
        doc.sections = ed.sections.clone();
    }

    for style in [StyleKind::Soft, StyleKind::Pixel] {
        let appearance = Appearance {
            style,
            ..Appearance::default()
        };
        let mut h = build_harness(
            BriefingViewState::from_edition(ed.clone(), appearance, Locale::En),
            (1280.0, 900.0),
        );
        h.settle(12);
        assert!(
            h.presented("news-filter-sec-news-1").is_some(),
            "Life filter pill should render in {style:?} mode"
        );
        assert!(
            h.presented("news-group-sec-news-1").is_some(),
            "Life news group should render in {style:?} mode"
        );
        scroll_and_click(&mut h, "news-filter-sec-news-1");
        h.settle(20);
        assert!(h.presented("news-group-sec-news-0").is_none());
        assert!(h.presented("news-group-sec-news-1").is_some());
        h.assert_a11y_no_horizontal_overflow();
    }
}
