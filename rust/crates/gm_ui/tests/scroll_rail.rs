//! Behavior of `SectionScrollRail` / `SectionRailState` and flush stretched cards.

use std::cell::Cell;

use gm_ui::assets;
use gm_ui::testing::{HarnessConfig, UiTestHarness};
use gm_ui::theme::{DayScheme, Locale, NightScheme, StyleKind, Theme};
use gm_ui::widgets::{
    SectionRailItem, SectionRailState, SectionScrollRail, SurfaceCard, ThemedScrollPane,
};
use rune::{App, AppSpec, Cx, El, Key, ScrollSpec, Tx, col, el, row, spacer};

const SIZE: (f32, f32) = (1200.0, 800.0);

struct Page {
    style: StyleKind,
    night: bool,
    /// Heights of the page's stacked sections.
    sections: Vec<f32>,
    rail: SectionRailState,
    jumps: Vec<usize>,
    builds: Cell<usize>,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            style: StyleKind::Soft,
            night: false,
            sections: vec![300.0, 900.0, 500.0, 700.0],
            rail: SectionRailState::new(),
            jumps: Vec::new(),
            builds: Cell::new(0),
        }
    }
}

fn page_view(s: &Page, cx: &mut Cx<Page>) -> El {
    s.builds.set(s.builds.get() + 1);
    let t = Theme::resolve(s.style, DayScheme::MorningSky, NightScheme::Starry, s.night);
    let items: Vec<_> = s
        .sections
        .iter()
        .enumerate()
        .map(|(i, h)| {
            SectionRailItem::new(i, format!("sec-{i}"), format!("Section {i}"))
                .eyebrow(format!("SECTION {:02} / MORNING EDITION", i + 1))
                .excerpt("A long excerpt that must wrap inside the card instead of widening it past the window.")
                .weight(*h)
        })
        .collect();
    let doc = col().key("page-doc").w_full().children(
        s.sections
            .iter()
            .enumerate()
            .map(|(i, h)| el().key(format!("sec-{i}")).w_full().h(*h)),
    );
    let scroller = col()
        .key("page-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .on_scroll_offset_state(|s: &mut Page, pos, tx: &mut Tx| {
            if !s.rail.update_scroll(pos, tx).needs_rebuild() {
                tx.live_only();
            }
        })
        .child(doc);
    let rail = SectionScrollRail::new(
        "rail",
        "page-scroll",
        "page-doc",
        &items,
        &s.rail,
        &t,
        Locale::En,
    )
    .viewport_height(SIZE.1)
    .reduced_motion(cx.system_reduced_motion())
    .build(|s: &mut Page, i, tx| {
        s.jumps.push(i);
        s.rail.jump_to(i, tx);
    });
    col()
        .key("page")
        .size(SIZE.0, SIZE.1)
        .child(scroller)
        .child(rail)
}

fn harness(page: Page, reduced: bool) -> UiTestHarness<Page> {
    let mut spec = AppSpec::new("rail", SIZE, Page::default, page_view);
    assets::apply_spec_fonts(&mut spec);
    let app = App::new(spec).init(move || page);
    let mut h = UiTestHarness::layout_only(
        app,
        HarnessConfig {
            reduced_motion: reduced,
            ..HarnessConfig::default().size(SIZE.0, SIZE.1)
        },
    );
    // Debug builds re-run the view to verify `live_only` handlers; count only real rebuilds.
    h.runtime_mut().check_live_only(false);
    h.settle(120);
    h
}

fn rect(h: &UiTestHarness<impl Sized>, key: &str) -> [f32; 4] {
    h.presented(key)
        .unwrap_or_else(|| panic!("{key} missing"))
        .0
}

fn opacity(h: &UiTestHarness<impl Sized>, key: &str) -> f32 {
    h.presented(key)
        .unwrap_or_else(|| panic!("{key} missing"))
        .1
}

fn wheel(h: &mut UiTestHarness<Page>, dy: f32) {
    h.runtime_mut().wheel(500.0, 400.0, dy);
    h.settle(240);
}

#[test]
fn scrolling_moves_active_section_and_fill_without_rebuilding() {
    let mut h = harness(Page::default(), false);
    let builds = h.state().builds.get();
    assert_eq!(h.state().rail.active_index(), 0);
    wheel(&mut h, -700.0);
    // Offset 700 of 1600 reads 1050pt down the 2400pt page: 750pt into the 900pt second section.
    assert_eq!(h.state().rail.active_index(), 1);
    let (track, read) = (rect(&h, "rail-seg-1-bar"), rect(&h, "rail-seg-1-read"));
    assert!(
        (read[3] / track[3] - 750.0 / 900.0).abs() < 0.02,
        "{read:?} vs {track:?}"
    );
    assert!((rect(&h, "rail-seg-0-read")[3] - rect(&h, "rail-seg-0-bar")[3]).abs() < 0.5);
    assert!(rect(&h, "rail-seg-2-read")[3] < 0.5);
    assert!(rect(&h, "rail-seg-1-bar")[2] > rect(&h, "rail-seg-2-bar")[2] + 3.0);
    wheel(&mut h, -9000.0);
    assert_eq!(h.state().rail.active_index(), 3);
    assert_eq!(h.state().builds.get(), builds, "scrolling must not rebuild");
}

#[test]
fn hover_and_focus_preview_jump_and_escape() {
    for style in [StyleKind::Soft, StyleKind::Pixel] {
        for (night, reduced) in [(false, false), (true, true)] {
            let mut h = harness(
                Page {
                    style,
                    night,
                    ..Page::default()
                },
                reduced,
            );
            let builds = h.state().builds.get();
            assert!(opacity(&h, "rail-preview-2") < 0.01);
            h.hover_by_key("rail-seg-2");
            h.settle(120);
            assert!(opacity(&h, "rail-preview-2") > 0.99);
            assert!(opacity(&h, "rail-preview-1") < 0.01);
            // The pointer can cross the gap onto the card without it closing.
            h.hover_by_key("rail-seg-2-card");
            h.settle(120);
            assert!(opacity(&h, "rail-preview-2") > 0.99);
            assert_eq!(h.state().builds.get(), builds, "hover must not rebuild");
            for i in 0..4 {
                let [x, y, w, ht] = rect(&h, &format!("rail-seg-{i}-card"));
                assert!(x >= 0.0 && x + w <= rect(&h, "rail-track")[0]);
                assert!(y >= 0.0 && y + ht <= SIZE.1);
            }

            h.click_by_key("rail-seg-2-card");
            h.settle(240);
            assert_eq!(h.state().jumps, [2]);
            assert_eq!(h.state().rail.active_index(), 2);
            assert!((rect(&h, "sec-2")[1] - 16.0).abs() < 1.0);
            assert!(opacity(&h, "rail-preview-2") < 0.01);
            // The last section cannot reach the top, yet still counts as the one jumped to.
            h.click_by_key("rail-seg-3");
            h.settle(240);
            assert_eq!(h.state().rail.active_index(), 3);

            h.hover_by_key("sec-3");
            h.press_key(Key::Up);
            h.settle(120);
            assert!(
                opacity(&h, "rail-preview-2") > 0.99,
                "arrow keys rove previews"
            );
            h.press_key(Key::Escape);
            h.settle(120);
            assert!(opacity(&h, "rail-preview-2") < 0.01);
        }
    }
}

#[test]
fn sections_trading_height_are_measured_again() {
    let mut h = harness(Page::default(), false);
    wheel(&mut h, -700.0);
    assert_eq!(h.state().rail.active_index(), 1);
    // Same 2400pt total, but the reading line near 1050pt now falls in the third section.
    h.update(|s, _| s.sections = vec![300.0, 300.0, 1100.0, 700.0]);
    h.settle(60);
    let builds = h.state().builds.get();
    wheel(&mut h, -1.0);
    assert_eq!(h.state().rail.active_index(), 2);
    assert_eq!(h.state().builds.get(), builds, "measuring must not rebuild");
}

#[test]
fn slow_scrolling_releases_the_jumped_section() {
    let mut h = harness(Page::default(), false);
    h.click_by_key("rail-seg-2");
    h.settle(240);
    assert_eq!(h.state().rail.active_index(), 2);
    // Trackpad-sized steps, each under a point, must still hand over to the last section.
    for _ in 0..500 {
        h.runtime_mut().wheel(500.0, 400.0, -0.8);
        h.step_frames(1);
    }
    h.settle(120);
    assert_eq!(h.state().rail.active_index(), 3);
}

#[test]
fn dragging_the_rail_scrubs_without_rebuilding_or_jumping() {
    let mut h = harness(Page::default(), false);
    let builds = h.state().builds.get();
    let [x, y, w, rail_h] = rect(&h, "rail-track");
    let (cx, y0) = (x + w * 0.5, y + 20.0);
    h.runtime_mut().pointer_down(cx, y0);
    for step in 1..=10 {
        h.runtime_mut()
            .pointer_move(cx, y0 + rail_h * 0.05 * step as f32);
        h.step_frames(1);
    }
    h.runtime_mut().pointer_up(cx, y0 + rail_h * 0.5);
    h.settle(120);
    // Half the rail is half the 1600pt scroll range.
    assert!(
        (rect(&h, "page-doc")[1] + 800.0).abs() < 2.0,
        "{:?}",
        rect(&h, "page-doc")
    );
    assert!(h.state().jumps.is_empty());
    assert_eq!(h.state().builds.get(), builds);
}

#[test]
fn rail_hides_when_the_page_fits() {
    let mut h = harness(
        Page {
            sections: vec![200.0, 300.0],
            ..Page::default()
        },
        false,
    );
    assert!(h.presented("rail-seg-0").is_none());
    h.update(|s, _| s.sections = vec![600.0, 900.0]);
    h.settle(120);
    assert!(h.presented("rail-seg-1").is_some());
    assert!(
        h.find_by_role_and_name(rune::a11y::Role::Navigation, "Page sections")
            .is_some(),
        "scroll rail track must expose navigation role"
    );
    assert!(
        h.find_by_role_and_name(rune::a11y::Role::Button, "01 Section 0")
            .is_some(),
        "scroll rail segment must expose button role"
    );
}

struct Cards(StyleKind);

fn cards_view(s: &Cards, _: &mut Cx<Cards>) -> El {
    let t = Theme::resolve(s.0, DayScheme::MorningSky, NightScheme::Starry, false);
    let card = |key: &'static str, h: f32| {
        SurfaceCard::new(&t).key(key).stretch(true).build_with(
            col()
                .w_full()
                .grow(1.0)
                .child(el().w_full().h(h))
                .child(spacer())
                .child(el().key(format!("{key}-note")).w_full().h(20.0)),
        )
    };
    let column = || col().w(0.0).grow(1.0).gap(18.0);
    let long = col()
        .key("long")
        .w_full()
        .children((0..30).map(|_| el().w_full().h(20.0)));
    col()
        .size(900.0, 700.0)
        .child(
            row()
                .w_full()
                .gap(18.0)
                .child(column().child(card("a", 120.0)))
                .child(column().child(card("b", 200.0)).child(card("c", 60.0))),
        )
        .child(
            col()
                .w_full()
                .h(200.0)
                .child(ThemedScrollPane::new("pane", &t).build(long)),
        )
        .child(
            col()
                .w_full()
                .h(80.0)
                .child(ThemedScrollPane::new("fits", &t).build(el().w_full().h(80.0))),
        )
}

#[test]
fn stretched_cards_end_flush_and_scrollbar_widens_or_hides() {
    for style in [StyleKind::Soft, StyleKind::Pixel] {
        let app = App::new(AppSpec::new(
            "cards",
            (900.0, 700.0),
            || Cards(StyleKind::Soft),
            cards_view,
        ))
        .init(move || Cards(style));
        let mut h = UiTestHarness::layout_only(app, HarnessConfig::default().size(900.0, 700.0));
        h.settle(60);
        let bottom = |k: &str| {
            let r = rect(&h, k);
            r[1] + r[3]
        };
        assert_eq!(bottom("a"), bottom("c"));
        assert_eq!(
            bottom("a-note"),
            bottom("c-note"),
            "closing notes stay pinned"
        );
        assert!(
            rect(&h, "b")[3] >= 220.0 && rect(&h, "c")[3] >= 80.0,
            "no content overflow"
        );

        assert!(opacity(&h, "fits-scrollbar-hit") < 0.01);
        let rest = rect(&h, "pane-scrollbar-thumb");
        assert!((rest[2] - 6.0).abs() < 0.1, "{rest:?}");
        h.hover_by_key("pane-scrollbar-hit");
        h.settle(60);
        let wide = rect(&h, "pane-scrollbar-thumb");
        assert!((wide[2] - 9.0).abs() < 0.1, "{wide:?}");
    }
}
