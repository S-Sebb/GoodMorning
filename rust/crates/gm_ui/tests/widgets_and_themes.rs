//! Comprehensive headless UI, interaction, modal trap, entrance animation, theme, asset, and
//! reduced-motion test suite for `gm_ui` (Phase 2B).

use gm_ui::assets::{self, AssetRegistry, DeskIcon, PixelIcon, SceneArt, SecretaryAvatar};
use gm_ui::testing::{HarnessConfig, PixelRect, UiTestHarness, assert_region_pixels_differ};
use gm_ui::theme::{DayScheme, Locale, NightScheme, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, BentoCard, ButtonKind, CollapsibleSection, CommentaryNote,
    DrawerSheet, EditorialSectionHeader, EmptyState, FilterPill, HeroSkyEmblem, HoverHint,
    LoadingSkeleton, PortraitAvatar, ProgressBar, QuickChatPill, SceneBackdrop, SectionHeaderIcon,
    SegmentOption, SegmentedControl, SpeechBubbleCard, TactileButton, TactileSwitch,
    TaskCheckMarker, TaskMarkerStatus, TextInputBox, ThemedScrollPane, ToastBanner,
};
use rune::a11y::{Role, Toggled};
use rune::{App, AppSpec, Cx, El, Ime, Key, TextEdit, col, el, row, spacer, text};

struct KitchenSinkState {
    style: StyleKind,
    day: DayScheme,
    night: NightScheme,
    is_night: bool,
    locale: Locale,
    primary_clicks: usize,
    danger_clicks: usize,
    switch_on: bool,
    filter_world: bool,
    filter_tech: bool,
    chip_clicks: usize,
    section_open: bool,
    toast_visible: bool,
    toast_undone: bool,
    drawer_open: bool,
    hover_hint_visible: bool,
    composer: TextEdit,
    submitted: Vec<String>,
}

impl Default for KitchenSinkState {
    fn default() -> Self {
        Self {
            style: StyleKind::Soft,
            day: DayScheme::MorningSky,
            night: NightScheme::Starry,
            is_night: false,
            locale: Locale::En,
            primary_clicks: 0,
            danger_clicks: 0,
            switch_on: false,
            filter_world: true,
            filter_tech: false,
            chip_clicks: 0,
            section_open: false,
            toast_visible: true,
            toast_undone: false,
            drawer_open: false,
            hover_hint_visible: false,
            composer: TextEdit::new(""),
            submitted: Vec::new(),
        }
    }
}

fn kitchen_sink_view(s: &KitchenSinkState, cx: &mut Cx<KitchenSinkState>) -> El {
    let theme = Theme::resolve(s.style, s.day, s.night, s.is_night);
    let reduced = cx.system_reduced_motion();
    let (vw, _vh) = cx.window_size();
    let narrow = vw < 680.0;
    let l = s.locale;

    let style_options = [
        SegmentOption::new("Soft", StyleKind::Soft),
        SegmentOption::new("Pixel", StyleKind::Pixel),
    ];

    let header = col().key("ks-header").w_full().gap(10.0).child(
        row()
            .w_full()
            .items_center()
            .gap(10.0)
            .child(
                text("GoodMorning UI")
                    .font(theme.font_wordmark(l))
                    .color(theme.ink),
            )
            .child(spacer())
            .child(
                SegmentedControl::new(
                    "ks-style-seg",
                    "Chrome style",
                    &style_options,
                    s.style,
                    &theme,
                    l,
                )
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState, chosen| st.style = chosen),
            ),
    );

    let buttons_row = row()
        .key("ks-buttons")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            TactileButton::new("ks-btn-primary", "Save", &theme, l)
                .kind(ButtonKind::Primary)
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState| {
                    st.primary_clicks += 1;
                    st.toast_visible = true;
                }),
        )
        .child(
            TactileButton::new("ks-btn-danger", "Delete", &theme, l)
                .kind(ButtonKind::Danger)
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState| st.danger_clicks += 1),
        )
        .child(
            TactileButton::new("ks-btn-drawer", "Open Drawer", &theme, l)
                .kind(ButtonKind::Compact)
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState| st.drawer_open = true),
        );

    let switch_and_pills = row()
        .key("ks-controls")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            TactileSwitch::new("ks-switch", "Night edition", s.switch_on, &theme)
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState| st.switch_on = !st.switch_on),
        )
        .child(
            FilterPill::new("ks-pill-world", "World", s.filter_world, &theme, l)
                .count(4)
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState| st.filter_world = !st.filter_world),
        )
        .child(
            FilterPill::new("ks-pill-tech", "Tech", s.filter_tech, &theme, l)
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState| st.filter_tech = !st.filter_tech),
        );

    let chip_and_progress = col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    ActionChip::new("ks-chip-ask", "Summarize today", &theme, l)
                        .reduced_motion(reduced)
                        .build(|st: &mut KitchenSinkState| st.chip_clicks += 1),
                )
                .child(
                    Badge::new("Live", &theme, l)
                        .tone(BadgeTone::Success)
                        .build(),
                ),
        )
        .child(
            ProgressBar::flex(0.65, &theme)
                .key("ks-progress")
                .label("Briefing progress")
                .height(10.0)
                .build(),
        );

    let controls_card = BentoCard::new("Controls", &theme, l)
        .key("ks-card-controls")
        .eyebrow("TACTILE")
        .badge("Phase 2B", BadgeTone::Accent)
        .accent_bar(theme.accent)
        .build(
            col()
                .w_full()
                .gap(10.0)
                .child(buttons_row)
                .child(switch_and_pills)
                .child(chip_and_progress),
        );

    let collapsible = CollapsibleSection::new(
        "ks-collapsible",
        "Morning News Digest",
        s.section_open,
        &theme,
        l,
    )
    .subtitle("Tap to expand stories")
    .count_badge("3")
    .reduced_motion(reduced)
    .build(
        |st: &mut KitchenSinkState| st.section_open = !st.section_open,
        || {
            text("Expanded briefing story details rendered inside CollapsibleSection.")
                .key("ks-collapsible-content")
                .font(theme.font_body())
                .color(theme.ink)
                .wrap()
        },
    );

    let input_row = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(
            el().grow(1.0).min_w(0.0).child(
                TextInputBox::new(
                    "ks-input",
                    "Quick note",
                    "Write a quick reminder…",
                    &s.composer,
                    &theme,
                )
                .build_with_submit(
                    |st: &mut KitchenSinkState| &mut st.composer,
                    |st: &mut KitchenSinkState, _| {
                        let t = st.composer.text.trim().to_string();
                        if !t.is_empty() {
                            st.submitted.push(t);
                            st.composer = TextEdit::new("");
                        }
                    },
                ),
            ),
        )
        .child(
            TactileButton::new("ks-send", "Send", &theme, l)
                .kind(ButtonKind::Primary)
                .reduced_motion(reduced)
                .build(|st: &mut KitchenSinkState| {
                    let t = st.composer.text.trim().to_string();
                    if !t.is_empty() {
                        st.submitted.push(t);
                        st.composer = TextEdit::new("");
                    }
                }),
        );

    let right_col = col()
        .key("ks-card-right")
        .w_full()
        .gap(12.0)
        .child(collapsible)
        .child(
            BentoCard::new("Quick Input", &theme, l)
                .key("ks-card-input")
                .build(
                    col()
                        .w_full()
                        .gap(8.0)
                        .child(input_row)
                        .child(LoadingSkeleton::new("ks-skeleton", 2, &theme).build()),
                ),
        )
        .child(
            EmptyState::new(
                "ks-empty",
                "All caught up",
                "No overdue items left for today.",
                &theme,
                l,
            )
            .build(None, None),
        );

    let body = if narrow {
        col()
            .w_full()
            .gap(12.0)
            .child(controls_card.w_full())
            .child(right_col)
    } else {
        row()
            .w_full()
            .gap(14.0)
            .child(controls_card.w(460.0))
            .child(el().grow(1.0).min_w(0.0).child(right_col))
    };

    let page_content = col()
        .w_full()
        .padding(if narrow { 12.0 } else { 18.0 })
        .gap(12.0)
        .child(header)
        .child(body);

    let mut root = el()
        .key("ks-root")
        .w_full()
        .h_full()
        .fill(theme.canvas)
        .child(
            ThemedScrollPane::new("ks-scroll", &theme)
                .show_scrollbar(!narrow)
                .build(page_content),
        );

    let mut toast_slot = el()
        .key("ks-toast-slot")
        .pin(Some(16.0), None, Some(16.0), Some(16.0))
        .max_w(480.0);
    if s.toast_visible {
        toast_slot = toast_slot.child(
            ToastBanner::new("ks-toast", "Task completed: Morning stretch", &theme, l)
                .tone(BadgeTone::Success)
                .action("Undo")
                .reduced_motion(reduced)
                .build(
                    Some(|st: &mut KitchenSinkState| {
                        st.toast_undone = true;
                        st.toast_visible = false;
                    }),
                    Some(|st: &mut KitchenSinkState| st.toast_visible = false),
                ),
        );
    }
    root = root.child(toast_slot);

    if s.hover_hint_visible {
        root = root.child(
            HoverHint::new("ks-hint", "Shortcut: press Enter to save", &theme)
                .reduced_motion(reduced)
                .build(),
        );
    }

    if s.drawer_open {
        root = root.child(
            DrawerSheet::new("ks-drawer", "Quick Chat", &theme, l)
                .focus_return("ks-btn-drawer")
                .reduced_motion(reduced)
                .build(
                    |st: &mut KitchenSinkState| st.drawer_open = false,
                    text("Secretary is ready for a quick question.")
                        .key("ks-drawer-body")
                        .font(theme.font_body())
                        .color(theme.ink)
                        .wrap(),
                ),
        );
    }

    root
}

fn build_kitchen_sink(initial: KitchenSinkState, size: (f32, f32)) -> App<KitchenSinkState> {
    let mut spec = AppSpec::new(
        "gm_ui Kitchen Sink",
        size,
        KitchenSinkState::default,
        kitchen_sink_view,
    );
    assets::apply_spec_fonts(&mut spec);
    App::new(spec).init(move || initial)
}

#[test]
fn all_12_themes_soft_and_pixel_render_without_overflow_or_panic() {
    for style in StyleKind::ALL {
        for day in DayScheme::ALL {
            let state = KitchenSinkState {
                style,
                day,
                is_night: false,
                ..KitchenSinkState::default()
            };
            let h = UiTestHarness::layout_only(
                build_kitchen_sink(state, (1024.0, 720.0)),
                HarnessConfig::default().size(1024.0, 720.0),
            );
            h.assert_no_horizontal_overflow(&[
                "ks-header",
                "ks-card-controls",
                "ks-card-right",
                "ks-toast",
            ]);
            h.assert_a11y_no_horizontal_overflow();
        }
        for night in NightScheme::ALL {
            let state = KitchenSinkState {
                style,
                night,
                is_night: true,
                ..KitchenSinkState::default()
            };
            let h = UiTestHarness::layout_only(
                build_kitchen_sink(state, (1024.0, 720.0)),
                HarnessConfig::default().size(1024.0, 720.0).dark(true),
            );
            h.assert_no_horizontal_overflow(&[
                "ks-header",
                "ks-card-controls",
                "ks-card-right",
                "ks-toast",
            ]);
            h.assert_a11y_no_horizontal_overflow();
        }
    }
}

#[test]
fn tactile_widgets_state_toggling_roving_focus_modal_trap_and_style_switch() {
    let mut h = UiTestHarness::layout_only(
        build_kitchen_sink(KitchenSinkState::default(), (1024.0, 720.0)),
        HarnessConfig::default().size(1024.0, 720.0),
    );

    // 1. TactileButton click by accessible name + on_a11y_action
    assert!(h.find_by_role_and_name(Role::Button, "Save").is_some());
    h.click_by_name("Save");
    assert_eq!(h.state().primary_clicks, 1);
    assert!(h.a11y_click("ks-btn-primary"));
    assert_eq!(h.state().primary_clicks, 2);
    assert!(h.a11y_click("ks-btn-danger"));
    assert_eq!(h.state().danger_clicks, 1);

    // 2. TactileSwitch: Role::Switch + checked toggled state
    let sw_before = h
        .find_by_role_and_name(Role::Switch, "Night edition")
        .expect("switch node");
    assert_eq!(sw_before.toggled, Some(Toggled::False));
    assert!(h.a11y_click("ks-switch"));
    h.settle(20);
    assert!(h.state().switch_on);
    let sw_after = h
        .find_by_role_and_name(Role::Switch, "Night edition")
        .expect("switch node");
    assert_eq!(sw_after.toggled, Some(Toggled::True));

    // 3. SegmentedControl true roving focus: Tab enters once at active segment, Left/Right rove
    //    focus AND auto-activate selection cleanly.
    assert_eq!(h.state().style, StyleKind::Soft);
    h.click_by_key("ks-style-seg-1");
    assert_eq!(h.state().style, StyleKind::Pixel);
    h.press_key(Key::Left);
    assert_eq!(h.state().style, StyleKind::Soft);
    h.press_key(Key::Right);
    assert_eq!(h.state().style, StyleKind::Pixel);

    // 4. FilterPill & ActionChip
    let world_before = h
        .find_by_role_and_name(Role::Button, "World")
        .expect("World filter pill");
    assert_eq!(world_before.toggled, Some(Toggled::True));
    h.click_by_key("ks-pill-world");
    assert!(!h.state().filter_world);
    let world_after = h
        .find_by_role_and_name(Role::Button, "World")
        .expect("World filter pill");
    assert_eq!(world_after.toggled, Some(Toggled::False));

    h.click_by_key("ks-chip-ask");
    assert_eq!(h.state().chip_clicks, 1);

    // 5. CollapsibleSection disclosure state
    let col_before = h
        .find_by_role_and_name(Role::Button, "Morning News Digest")
        .expect("collapsible toggle");
    assert_eq!(col_before.expanded, Some(false));
    assert!(h.presented("ks-collapsible-content").is_none());
    h.click_by_key("ks-collapsible-toggle");
    h.settle(20);
    assert!(h.state().section_open);
    assert!(h.presented("ks-collapsible-content").is_some());
    let col_after = h
        .find_by_role_and_name(Role::Button, "Morning News Digest")
        .expect("collapsible toggle");
    assert_eq!(col_after.expanded, Some(true));

    // 6. ToastBanner Undo action
    assert!(h.presented("ks-toast").is_some());
    h.click_by_key("ks-toast-action");
    assert!(h.state().toast_undone);
    assert!(!h.state().toast_visible);
    h.settle(20);
    assert!(h.presented("ks-toast").is_none());

    // 7. DrawerSheet true modal trap:
    //    (a) Opening via button -> pressing Escape IMMEDIATELY (without clicking inside drawer!)
    //        must close the drawer cleanly.
    h.click_by_key("ks-btn-drawer");
    h.settle(20);
    assert!(h.state().drawer_open);
    assert!(h.presented("ks-drawer").is_some());
    assert!(
        h.find_by_role_and_name(Role::Dialog, "Quick Chat")
            .is_some()
    );

    //    (b) Background button MUST be inert while drawer is open (pointer click at its coords
    //        dismisses outside-click modal instead of firing background `Save`, and a11y click
    //        cannot invoke the inert background button!).
    let clicks_before_modal = h.state().primary_clicks;
    assert!(
        !h.a11y_click("ks-btn-primary"),
        "inert background button must reject a11y actions while modal drawer is open"
    );
    assert_eq!(h.state().primary_clicks, clicks_before_modal);

    //    (c) Immediate Escape closes the modal drawer without clicking inside first!
    h.press_key(Key::Escape);
    h.settle(20);
    assert!(
        !h.state().drawer_open,
        "Escape must close DrawerSheet immediately after opening"
    );
    assert!(h.presented("ks-drawer").is_none());

    //    (d) Reopen and verify clicking outside over a background button dismisses the modal
    //        WITHOUT activating the background button!
    let (save_x, save_y) = h.find_key("ks-btn-primary").expect("save button coords");
    h.click_by_key("ks-btn-drawer");
    h.settle(20);
    assert!(h.state().drawer_open);
    h.click_point(save_x, save_y);
    h.settle(20);
    assert!(
        !h.state().drawer_open,
        "outside click must dismiss modal drawer"
    );
    assert_eq!(
        h.state().primary_clicks,
        clicks_before_modal,
        "clicking over background Save while modal is open must NOT fire Save"
    );

    // 8. TextInputBox CJK IME commit + live Soft <-> Pixel switch preserves focus & editor state!
    h.click_by_key("ks-input");
    assert!(h.has_focus());
    h.ime(Ime::Enabled);
    h.ime(Ime::Preedit("zaoan".into(), Some((0, 5)), Vec::new()));
    assert!(h.state().composer.is_composing());
    h.ime(Ime::Commit("早安计划".into()));
    assert_eq!(h.state().composer.text, "早安计划");

    // Flip Soft <-> Pixel while input is focused -> keyed card wrapper preserves focus & text!
    h.update(|st, _| st.style = StyleKind::Soft);
    h.step_frames(1);
    assert!(
        h.has_focus(),
        "live Pixel -> Soft switch must preserve nested TextInputBox focus without remounting"
    );
    assert_eq!(h.state().composer.text, "早安计划");

    h.press_key(Key::Escape);
    assert!(!h.has_focus(), "Escape must blur TextInputBox");
    h.click_by_key("ks-send");
    assert_eq!(
        h.state().submitted.last().map(String::as_str),
        Some("早安计划")
    );
}

#[test]
fn entrance_animations_run_intermediate_frames_when_motion_enabled() {
    // Start with toast hidden so we can mount CollapsibleSection, ToastBanner, and DrawerSheet
    // dynamically with `reduced_motion = false` and verify entrance transitions actually animate!
    let initial = KitchenSinkState {
        toast_visible: false,
        section_open: false,
        drawer_open: false,
        ..KitchenSinkState::default()
    };
    let mut h = UiTestHarness::layout_only(
        build_kitchen_sink(initial, (1024.0, 720.0)),
        HarnessConfig::default()
            .size(1024.0, 720.0)
            .reduced_motion(false),
    );
    h.settle(15);

    // 1. CollapsibleSection (`inline_reveal`): slides upward across intermediate frames before settling.
    assert!(h.a11y_click("ks-collapsible-toggle"));
    let (col_f1, _) = h
        .presented("ks-collapsible-body")
        .expect("collapsible body mounted");
    assert!(
        h.is_animating(),
        "CollapsibleSection inline_reveal must animate when reduced_motion is false"
    );
    let col_frames = h.settle(60);
    let (col_settled, _) = h
        .presented("ks-collapsible-body")
        .expect("collapsible body settled");
    assert!(
        col_frames >= 2 && (col_f1[1] - col_settled[1]).abs() > 0.5,
        "CollapsibleSection should travel vertically during inline_reveal (f1={}, settled={}, frames={col_frames})",
        col_f1[1],
        col_settled[1]
    );

    // 2. ToastBanner (`toast_pop`): triggered interactively by clicking Save, rises & scales at
    //    solid 100% opacity across intermediate frames before settling.
    assert!(h.a11y_click("ks-btn-primary"));
    let (toast_f1, toast_op_f1) = h.presented("ks-toast").expect("toast mounted");
    assert!(
        (toast_op_f1 - 1.0).abs() < 1e-3,
        "toast_pop must enter at solid 100% opacity (got {toast_op_f1})"
    );
    assert!(
        h.is_animating(),
        "ToastBanner toast_pop must animate when reduced_motion is false"
    );
    let toast_frames = h.settle(60);
    let (toast_settled, _) = h.presented("ks-toast").expect("toast settled");
    assert!(
        toast_frames >= 2 && (toast_f1[1] - toast_settled[1]).abs() > 0.5,
        "ToastBanner should travel upward during toast_pop (f1={}, settled={}, frames={toast_frames})",
        toast_f1[1],
        toast_settled[1]
    );

    // 3. DrawerSheet (`drawer_rise`): rises upward across intermediate frames before settling.
    assert!(h.a11y_click("ks-btn-drawer"));
    let (drawer_f1, _) = h.presented("ks-drawer").expect("drawer mounted");
    assert!(
        h.is_animating(),
        "DrawerSheet drawer_rise must animate when reduced_motion is false"
    );
    let drawer_frames = h.settle(60);
    let (drawer_settled, _) = h.presented("ks-drawer").expect("drawer settled");
    assert!(
        drawer_frames >= 2 && drawer_f1[1] > drawer_settled[1] + 0.5,
        "DrawerSheet should rise upward during drawer_rise (f1={}, settled={}, frames={drawer_frames})",
        drawer_f1[1],
        drawer_settled[1]
    );
}

#[test]
fn reduced_motion_settles_immediately_without_hanging_springs() {
    // 1. Normal motion: switch thumb travels smoothly over multiple frames via motion::SWITCH.
    let mut normal = UiTestHarness::layout_only(
        build_kitchen_sink(KitchenSinkState::default(), (1024.0, 720.0)),
        HarnessConfig::default()
            .size(1024.0, 720.0)
            .reduced_motion(false),
    );
    assert!(!normal.runtime().reduced_motion());
    let (knob_off_n, _) = normal.presented("ks-switch-knob").expect("knob off");
    assert!(normal.a11y_click("ks-switch"));
    let (knob_mid_n, _) = normal.presented("ks-switch-knob").expect("knob mid");
    let normal_frames = normal.settle(60);
    let (knob_on_n, _) = normal.presented("ks-switch-knob").expect("knob settled on");
    assert!(
        normal_frames >= 3 && !normal.is_animating(),
        "normal motion switch spring should settle cleanly across multiple frames (got {normal_frames})"
    );
    assert!(
        knob_on_n[0] > knob_off_n[0] + 15.0 && knob_mid_n[0] < knob_on_n[0] - 1.0,
        "normal motion knob should still be mid-travel on frame 1 (off={}, mid={}, on={})",
        knob_off_n[0],
        knob_mid_n[0],
        knob_on_n[0]
    );

    // 2. Reduced motion: switch thumb, collapsible reveal, drawer sheet, and hover hint snap
    //    immediately to their final geometry & opacity on frame 1 with zero hanging springs.
    let mut h = UiTestHarness::layout_only(
        build_kitchen_sink(KitchenSinkState::default(), (1024.0, 720.0)),
        HarnessConfig::default()
            .size(1024.0, 720.0)
            .reduced_motion(true),
    );
    assert!(h.runtime().reduced_motion());

    assert!(h.a11y_click("ks-switch"));
    let (knob_on_r, _) = h.presented("ks-switch-knob").expect("reduced knob on");
    assert!(
        (knob_on_r[0] - knob_on_n[0]).abs() < 0.5,
        "reduced-motion switch knob must jump directly to final X on frame 1 ({} vs {})",
        knob_on_r[0],
        knob_on_n[0]
    );
    h.settle(20);
    assert!(!h.is_animating(), "switch must not leave hanging springs");

    assert!(h.a11y_click("ks-collapsible-toggle"));
    let (col_rect_f1, col_op_f1) = h
        .presented("ks-collapsible-content")
        .expect("collapsible body visible immediately");
    assert!((col_op_f1 - 1.0).abs() < 1e-3);
    h.settle(20);
    let (col_rect_settled, _) = h
        .presented("ks-collapsible-content")
        .expect("collapsible body settled");
    assert!((col_rect_f1[1] - col_rect_settled[1]).abs() < 0.5);
    assert!(
        !h.is_animating(),
        "collapsible reveal must not leave hanging springs"
    );

    assert!(h.a11y_click("ks-btn-drawer"));
    let (drawer_f1, drawer_op_f1) = h
        .presented("ks-drawer")
        .expect("drawer visible immediately");
    assert!((drawer_op_f1 - 1.0).abs() < 1e-3);
    h.settle(20);
    let (drawer_settled, _) = h.presented("ks-drawer").expect("drawer settled");
    assert!(
        (drawer_f1[1] - drawer_settled[1]).abs() < 0.5,
        "reduced-motion drawer must land at final Y immediately ({} vs {})",
        drawer_f1[1],
        drawer_settled[1]
    );
    assert!(!h.is_animating(), "drawer must not leave hanging springs");

    h.update(|st, _| st.hover_hint_visible = true);
    h.step_frames(1);
    assert!(h.presented("ks-hint").is_some());
    h.settle(20);
    assert!(
        !h.is_animating(),
        "hover hint must not leave hanging springs"
    );
}

#[test]
fn narrow_390x844_phone_layout_stacks_with_zero_horizontal_overflow() {
    for style in StyleKind::ALL {
        let state = KitchenSinkState {
            style,
            section_open: true,
            ..KitchenSinkState::default()
        };
        let h = UiTestHarness::layout_only(
            build_kitchen_sink(state, (390.0, 844.0)),
            HarnessConfig::default().size(390.0, 844.0).scale(2.0),
        );
        let (ctrl_r, _) = h
            .presented("ks-card-controls")
            .expect("controls card presented");
        let (right_r, _) = h
            .presented("ks-card-right")
            .expect("right column presented");
        assert!(
            right_r[1] >= ctrl_r[1] + ctrl_r[3] - 1.0,
            "narrow 390pt viewport must stack right column below controls card ({ctrl_r:?} vs {right_r:?})"
        );
        h.assert_no_horizontal_overflow(&[
            "ks-header",
            "ks-card-controls",
            "ks-card-right",
            "ks-collapsible",
            "ks-toast",
        ]);
        h.assert_a11y_no_horizontal_overflow();
    }
}

#[test]
fn tactile_button_press_offset_shifts_presented_rect_and_pixels_from_hover_state() {
    let state = KitchenSinkState {
        style: StyleKind::Pixel,
        day: DayScheme::Picnic,
        ..KitchenSinkState::default()
    };
    let mut h = UiTestHarness::new(
        build_kitchen_sink(state, (920.0, 620.0)),
        HarnessConfig::default().size(920.0, 620.0).scale(1.0),
    )
    .expect("create GPU/llvmpipe UiTestHarness");
    h.settle(12);

    // Hover the button FIRST and let hover settle so the "before" frame already includes hover
    // brightening — ensuring the press diff isolates downward `press_offset(0, 2)` + press state.
    h.hover_by_key("ks-btn-primary");
    h.settle(15);
    let (hovered_rect, _) = h
        .presented("ks-btn-primary")
        .expect("hovered primary button presented");
    let hovered_frame = h.capture_rgba().expect("capture hovered frame");

    // Hold pointer down and advance 60ms (`PRESS_DOWN` is 50ms ease-out).
    h.pointer_down_on_key("ks-btn-primary");
    h.step_ms(60.0);
    let (pressed_rect, _) = h
        .presented("ks-btn-primary")
        .expect("pressed primary button presented");
    let pressed_frame = h.capture_rgba().expect("capture pressed frame");

    // Verify downward press travel (`press_offset(0.0, 2.0)`) shifted the presented Y coordinate!
    assert!(
        pressed_rect[1] >= hovered_rect[1] + 1.5,
        "holding pointer down must shift button downward via press_offset (hovered_y={}, pressed_y={})",
        hovered_rect[1],
        pressed_rect[1]
    );

    let region = PixelRect::from_logical(
        [
            hovered_rect[0] - 4.0,
            hovered_rect[1] - 4.0,
            hovered_rect[2] + 8.0,
            hovered_rect[3] + 10.0,
        ],
        1.0,
    );
    assert_region_pixels_differ(&hovered_frame, &pressed_frame, region, 40);

    h.pointer_up_on_key("ks-btn-primary");
    assert_eq!(h.state().primary_clicks, 1);
}

#[test]
fn asset_registry_decodes_54f_apng_webp_clouds_all_scenes_svg_and_nearest_icons() {
    let reg = AssetRegistry::load(std::sync::Arc::new(|| {}), "");
    reg.wait_ready();

    let day_apng = reg.desk_apng(false).expect("day APNG loaded");
    assert!(day_apng.is_animated());
    assert_eq!(day_apng.frame_count(), 54);
    assert_eq!(day_apng.size(), Some([240, 240]));

    let night_apng = reg.desk_apng(true).expect("night APNG loaded");
    assert!(night_apng.is_animated());
    assert_eq!(night_apng.frame_count(), 54);
    assert_eq!(night_apng.size(), Some([240, 240]));

    let clouds_sz = reg
        .scene_art(SceneArt::MorningCloudsWebp)
        .size()
        .expect("morning-clouds.webp decoded via rune-webp");
    assert!(clouds_sz[0] > 0 && clouds_sz[1] > 0);

    let icon_sz = reg
        .pixel_icon(PixelIcon::PersonWoman)
        .size()
        .expect("pixel icon decoded");
    assert!(icon_sz[0] > 0 && icon_sz[1] > 0);

    let svg_sz = reg
        .desk_icon(DeskIcon::Morning)
        .size()
        .expect("SVG icon decoded");
    assert!(svg_sz[0] > 0 && svg_sz[1] > 0);

    for (name, art) in [
        ("first-light.svg", SceneArt::FirstLightSvg),
        ("starry-sky.svg", SceneArt::StarrySkySvg),
        ("city-lights.svg", SceneArt::CityLightsSvg),
        ("grass-block-day.svg", SceneArt::GrassBlockDaySvg),
        ("grass-block-night.svg", SceneArt::GrassBlockNightSvg),
        ("picnic-day.svg", SceneArt::PicnicDaySvg),
        ("picnic-night.svg", SceneArt::PicnicNightSvg),
    ] {
        let sz = reg
            .scene_art(art)
            .size()
            .unwrap_or_else(|| panic!("{name} must decode cleanly"));
        assert!(sz[0] > 0 && sz[1] > 0, "{name} has zero size: {sz:?}");
    }
}

#[derive(Default)]
struct CozyPrimitivesState {
    style: StyleKind,
    day: DayScheme,
    night: NightScheme,
    is_night: bool,
    quick_chat_clicks: usize,
    assets: Option<AssetRegistry>,
}

fn cozy_primitives_view(s: &CozyPrimitivesState, _cx: &mut Cx<CozyPrimitivesState>) -> El {
    let t = Theme::resolve(s.style, s.day, s.night, s.is_night);
    let reg = s.assets.as_ref();
    let icon = reg.map(|r| SectionHeaderIcon::Desk(r.desk_icon(DeskIcon::Morning)));

    let mut content = col()
        .key("cozy-body")
        .w_full()
        .padding(16.0)
        .gap(12.0)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(12.0)
                .child(HeroSkyEmblem::new(&t, s.is_night).build())
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        SpeechBubbleCard::new(&t).key("cozy-speech").build(
                            text("Good morning.")
                                .font(t.font_commentary(Locale::En))
                                .color(t.ink),
                        ),
                    ),
                ),
        )
        .child(EditorialSectionHeader::new("01", "Weather", icon, &t, Locale::En).build())
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(TaskCheckMarker::new(TaskMarkerStatus::Open, &t).build())
                .child(TaskCheckMarker::new(TaskMarkerStatus::Partial, &t).build())
                .child(TaskCheckMarker::new(TaskMarkerStatus::Done, &t).build())
                .child(TaskCheckMarker::new(TaskMarkerStatus::Blocked, &t).build()),
        )
        .child(
            CommentaryNote::new("Atlas is the main thread today.", &t, Locale::En)
                .key("cozy-note")
                .build(),
        );

    if let Some(r) = reg {
        content = content.child(
            row()
                .items_center()
                .gap(10.0)
                .child(PortraitAvatar::new(r, SecretaryAvatar::F1, 36.0, &t).build())
                .child(
                    QuickChatPill::new(
                        "cozy-qc",
                        r,
                        SecretaryAvatar::F1,
                        "Ask Aria",
                        &t,
                        Locale::En,
                    )
                    .unread(true)
                    .build(|st: &mut CozyPrimitivesState| st.quick_chat_clicks += 1),
                ),
        );
    }

    el().w_full()
        .h_full()
        .child(SceneBackdrop::new(&t, reg).build())
        .child(content)
}

#[test]
fn cozy_goodmorning_primitives_render_across_all_scenes_and_quick_chat_pill_clicks() {
    for (style, day, night, is_night) in [
        (StyleKind::Soft, DayScheme::Warm, NightScheme::Starry, false),
        (
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::Starry,
            false,
        ),
        (
            StyleKind::Soft,
            DayScheme::FirstLight,
            NightScheme::Starry,
            false,
        ),
        (
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::Starry,
            true,
        ),
        (
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::CityLights,
            true,
        ),
        (
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::MidnightViolet,
            true,
        ),
        (
            StyleKind::Pixel,
            DayScheme::Picnic,
            NightScheme::Picnic,
            false,
        ),
        (
            StyleKind::Pixel,
            DayScheme::GrassBlock,
            NightScheme::GrassBlock,
            true,
        ),
    ] {
        let mut spec = AppSpec::new(
            "Cozy Primitives",
            (720.0, 480.0),
            CozyPrimitivesState::default,
            cozy_primitives_view,
        );
        assets::apply_spec_fonts(&mut spec);
        spec.setup = Some(|s: &mut CozyPrimitivesState, waker| {
            s.assets = Some(AssetRegistry::load(waker, ""));
        });
        let app = App::new(spec).init(move || CozyPrimitivesState {
            style,
            day,
            night,
            is_night,
            quick_chat_clicks: 0,
            assets: None,
        });
        let mut h = UiTestHarness::layout_only(app, HarnessConfig::default().size(720.0, 480.0));
        if let Some(reg) = &h.state().assets {
            reg.wait_ready();
        }
        h.step_frames(3);
        h.assert_no_horizontal_overflow(&["cozy-body", "cozy-speech", "cozy-note", "cozy-qc"]);
        h.click_by_key("cozy-qc");
        assert_eq!(h.state().quick_chat_clicks, 1);
    }
}

#[test]
fn editorial_section_header_long_status_pill_does_not_overflow_phone() {
    #[derive(Clone)]
    struct HeaderCase {
        style: StyleKind,
        locale: Locale,
        status: &'static str,
        compact: bool,
    }

    impl Default for HeaderCase {
        fn default() -> Self {
            Self {
                style: StyleKind::Pixel,
                locale: Locale::En,
                status: "2 done · 1 partial · 1 blocked · 3 open",
                compact: true,
            }
        }
    }

    for (name, case, w) in [
        (
            "pixel en phone 390",
            HeaderCase {
                style: StyleKind::Pixel,
                locale: Locale::En,
                status: "2 done · 1 partial · 1 blocked · 3 open",
                compact: true,
            },
            390.0_f32,
        ),
        (
            "soft zh phone 360",
            HeaderCase {
                style: StyleKind::Soft,
                locale: Locale::Zh,
                status: "2 项完成 · 1 项部分完成 · 1 项受阻 · 3 项未完成",
                compact: true,
            },
            360.0_f32,
        ),
        (
            "pixel en paired desktop 440",
            HeaderCase {
                style: StyleKind::Pixel,
                locale: Locale::En,
                status: "2 done · 1 partial · 1 blocked · 3 open",
                compact: false,
            },
            440.0_f32,
        ),
    ] {
        let mut spec = AppSpec::new(
            "Header Status",
            (w, 480.0),
            HeaderCase::default,
            |s: &HeaderCase, _cx| {
                let t = Theme::resolve(s.style, DayScheme::MorningSky, NightScheme::Starry, true);
                el().key("hdr-card").w_full().padding(16.0).child(
                    EditorialSectionHeader::new("01", "Today", None, &t, s.locale)
                        .tint(t.section_tints.today)
                        .status(s.status)
                        .compact(s.compact)
                        .build(),
                )
            },
        );
        assets::apply_spec_fonts(&mut spec);
        let init = case.clone();
        let app = App::new(spec).init(move || init.clone());
        let mut h = UiTestHarness::layout_only(app, HarnessConfig::default().size(w, 480.0));
        h.step_frames(3);
        let card = h.presented("hdr-card").expect("hdr-card missing").0;
        let pill = h
            .presented("sec-status-pill")
            .expect("sec-status-pill missing")
            .0;
        let num = h.presented("sec-number").expect("sec-number missing").0;
        assert!(
            pill[0] >= card[0] - 0.5 && pill[0] + pill[2] <= card[0] + card[2] + 0.5,
            "{name}: status pill {pill:?} overflows card {card:?}"
        );
        assert!(
            pill[1] >= num[1] + num[3] - 1.0,
            "{name}: status pill {pill:?} overlaps top row number badge {num:?}"
        );
    }
}

#[test]
fn progress_bar_sanitizes_non_finite_and_drawer_sheet_constrains_short_viewport() {
    #[derive(Clone, Default)]
    struct ShortSheetState;

    let mut spec = AppSpec::new(
        "Short Sheet",
        (390.0, 320.0),
        ShortSheetState::default,
        |_: &ShortSheetState, _cx| {
            let t = Theme::resolve(
                StyleKind::Soft,
                DayScheme::MorningSky,
                NightScheme::Starry,
                false,
            );
            let mut tall_body = col().w_full().gap(8.0).child(
                ProgressBar::flex(f32::NAN, &t)
                    .key("nan-bar")
                    .label("NaN progress")
                    .build(),
            );
            for i in 0..20 {
                tall_body = tall_body.child(
                    el().key(format!("row-{i}"))
                        .w_full()
                        .h(32.0)
                        .fill(t.wash),
                );
            }
            el().w_full().h_full().child(
                DrawerSheet::new("short-drawer", "Short Sheet", &t, Locale::En)
                    .reduced_motion(true)
                    .build(|_: &mut ShortSheetState| {}, tall_body),
            )
        },
    );
    assets::apply_spec_fonts(&mut spec);
    let app = App::new(spec);
    let mut h = UiTestHarness::layout_only(app, HarnessConfig::default().size(390.0, 320.0));
    h.step_frames(3);

    let (bar_rect, _) = h.presented("nan-bar").expect("nan-bar mounted");
    assert!(
        bar_rect.iter().all(|v| v.is_finite()),
        "NaN progress bar must produce finite rect: {bar_rect:?}"
    );
    let (drawer_rect, _) = h.presented("short-drawer").expect("short-drawer mounted");
    assert!(
        drawer_rect[3] <= 320.0 - 30.0,
        "DrawerSheet height must fit inside short 320pt viewport (got {drawer_rect:?})"
    );
}
