//! Unified open-air GoodMorning Rune application shell (`gm_app::shell`).
//!
//! Matches GoodMorning's authentic top chrome across desktop (`assets/readme/weekly-schedule.png`,
//! `assets/readme/evening.png`) and phone (`assets/readme/morning-mobile.png`,
//! `assets/readme/secretary-mobile.png`):
//! - Open-air warm editorial serif `GoodMorning` wordmark + italic `Lora` subtitle directly on
//!   the scenic sky/parchment/cosmos backdrop (no cold grey header box),
//! - Subtle top-right utility pills (`⚙ Settings ▾`, `✦ What's new`) with unseen dots,
//! - Cute kawaii icon navigation pills (`Morning`, `Evening`, `Schedule`, `Secretary`, plus
//!   `Letters` and `About Me` on desktop and in Settings on phone),
//! - Solid 100%-opacity zero-ghosting `gm_ui::motion::screen_enter` route transitions,
//! - Single shared `SceneBackdrop` and coordinated Floating Quick Chat (never double-rendering
//!   overlapping `QuickChatPill`s, and hiding mutating chrome & Quick Chat on `Offline` routes),
//! - Global HTTP 503 Maintenance and HTTP 401/403 Auth overlays, plus a cozy desk-secretary
//!   Initialize welcome screen.

use gm_briefing::checkin::render_checkin_modal;
use gm_briefing::{BriefingAction, BriefingViewState, briefing_view_with_chrome};
use gm_chat::{
    FullChatView, QuickChatView, quick_chat_dot_color, quick_chat_drawer, quick_chat_label,
    quick_chat_launcher,
};
use gm_core::appearance::{AppRoute, EditionKind, Locale};
use gm_schedule::schedule_view_with_chrome;
use gm_ui::assets::{self, AssetRegistry, DeskIcon, PixelIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, SceneKind, StyleKind, Theme};
use gm_ui::widgets::{
    ButtonKind, DrawerSheet, PortraitAvatar, QUICK_CHAT_FLOAT_MIN_W, SceneBackdrop,
    SpeechBubbleCard, SurfaceCard, TactileButton, attach_flat_notched_frame, attach_notched_frame,
    disclosure_chevron, scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, Cx, El, Shape, SurfaceFit, canvas_with, col, el, row, spacer, text};

use crate::state::{ActiveOverlay, AuthPromptKind, GoodMorningAppState, MaintenanceOverlay};
use crate::views::{
    about_me_view, floating_activity_window, letters_view, location_modal, patch_notes_modal,
    settings_modal,
};
use crate::{tr, tr_args, tr_or};

/// Viewport width (logical points) separating desktop open-air nav chrome from phone 4-col bar.
pub const DESKTOP_NAV_BREAKPOINT: f32 = 760.0;

/// Viewport width (logical points) at which secondary desktop nav links (`Letters`, `About me`)
/// show inline in the top bar rather than inside the compact desktop `More` overflow drawer.
pub const SECONDARY_NAV_BREAKPOINT: f32 = 1020.0;

/// Renders the complete unified GoodMorning Rune application.
pub fn app_view(state: &GoodMorningAppState, cx: &mut Cx<GoodMorningAppState>) -> El {
    let viewport = cx.window_size();
    let is_desktop = viewport.0 >= DESKTOP_NAV_BREAKPOINT;
    let system_reduced = cx.is_reduced_motion();
    state.sync_system_reduced_motion(system_reduced);
    let reduced_motion = state.effective_reduced_motion();
    let is_cpu_painter = gm_ui::theme::is_wasm_cpu_painter(cx);
    let theme = state.resolved_theme().with_cpu_painter(is_cpu_painter);
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let assets = state.assets.as_ref();
    let is_offline = state.is_offline_route();

    state.sync_desk_animation(reduced_motion);

    cx.foreground(theme.ink);
    cx.focus_ring(2.0, 2.0, theme.focus_ring);
    cx.press_on_return();

    // 1. Open-air top chrome (brand + utility pills + kawaii nav pills)
    let top_chrome = render_top_chrome(
        state,
        &theme,
        locale,
        ui_locale,
        assets,
        is_desktop,
        viewport.0,
        reduced_motion,
    );

    // 2. Active route body wrapped in zero-ghosting solid-opacity `screen_enter` transition
    //    with explicit `Anim::INSTANT` removal so `Effect::kit_rules` never fades an outgoing
    //    route on top of the incoming screen, and `.mount_whole().instant_changes()` so inner
    //    subtrees mount cleanly as a single unit without cross-fade ghosting.
    let route_key = route_container_key(state.route);
    let route_body = render_active_route(state, cx, &theme, assets, viewport, reduced_motion);
    let skip_route_anim = reduced_motion || state.transition_dir == motion::SlideDirection::None;
    let enter_anim = if skip_route_anim {
        rune::Anim::INSTANT
    } else {
        rune::Anim::from(rune::Spring::new(0.30, 0.0))
    };
    let mut route_slot = col()
        .key(route_key)
        .w_full()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .min_h(0.0);
    if !skip_route_anim {
        route_slot = route_slot
            .animated_changes()
            .transition(motion::screen_enter(state.transition_dir, reduced_motion))
            .transition_motion(enter_anim, rune::Anim::INSTANT);
    }
    let route_slot = route_slot.child(route_body.mount_whole().instant_changes());

    let main_shell = col()
        .key("gm-app-shell")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .child(top_chrome)
        .child(route_slot);

    let is_briefing_route = matches!(
        state.route,
        AppRoute::Morning | AppRoute::Evening | AppRoute::Offline(_)
    );
    let mut root = el()
        .key("gm-app-root")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(theme.canvas);
    root = root.instant_changes().motion(rune::Spring::NONE);
    let stale_phone_more = is_desktop && state.phone_more_open;
    let stale_desktop_more =
        (!is_desktop || viewport.0 >= SECONDARY_NAV_BREAKPOINT) && state.desktop_more_open;
    if stale_phone_more || stale_desktop_more {
        let vw = viewport.0;
        root = root.child(
            el().key("responsive-nav-drawer-cleanup")
                .a11y_hidden()
                .absolute(0.0, 0.0)
                .size(0.0, 0.0)
                .on_layout_tx(move |s: &mut GoodMorningAppState, _, tx| {
                    if !s.sync_viewport_width(vw) {
                        tx.live_only();
                    }
                }),
        );
    }
    root = root
        .child(
            SceneBackdrop::new(&theme, assets)
                .briefing_sky(is_briefing_route)
                .viewport(viewport)
                .build(),
        )
        .child(main_shell);

    // 3. Coordinated Floating Quick Chat (only from `QUICK_CHAT_FLOAT_MIN_W`, where the page
    //    gutter holds the whole portrait; narrower windows get the top-bar button instead):
    // - Hidden on Chat and Offline routes.
    // - `Morning`/`Evening` (`gm_briefing`) and `Schedule` (`gm_schedule`) already render their
    //   own single floating pill, so `gm_app` mounts `quick_chat_launcher` ONLY on `Letters`,
    //   `AboutMe`, and `Initialize` (never double-rendering two overlapping pills!).
    // - Whenever Quick Chat is opened from ANY non-Chat/non-Offline route, `gm_app` mounts the
    //   single shared `quick_chat_drawer` modal above the shell.
    let phone_more_active = !is_desktop && state.phone_more_open;
    let desktop_more_active =
        is_desktop && viewport.0 < SECONDARY_NAV_BREAKPOINT && state.desktop_more_open;
    if !is_offline && state.route != AppRoute::Chat {
        let qc_props = QuickChatView::new(&theme, ui_locale, viewport)
            .assets(assets)
            .reduced_motion(reduced_motion)
            .overlay_covering(
                state.overlay != ActiveOverlay::None
                    || phone_more_active
                    || desktop_more_active
                    || state.has_blocking_overlay()
                    || state.is_checkin_modal_visible()
                    || state.is_overlay_closing(),
            )
            .avatar_ready(state.is_desk_avatar_ready(theme.is_night))
            .user_name(
                state
                    .about_me
                    .data
                    .as_ref()
                    .map(|d| d.profile.user_name.as_str())
                    .filter(|s| !s.trim().is_empty()),
            )
            .launcher_key(if viewport.0 < QUICK_CHAT_FLOAT_MIN_W {
                "top-quick-chat-btn"
            } else {
                match state.route {
                    AppRoute::Morning | AppRoute::Evening => "briefing-quick-chat-btn",
                    AppRoute::Schedule => "schedule-quick-chat-pill",
                    _ => "quick-chat-launcher",
                }
            });
        let route_owns_launcher = matches!(
            state.route,
            AppRoute::Morning | AppRoute::Evening | AppRoute::Schedule
        );
        if viewport.0 >= QUICK_CHAT_FLOAT_MIN_W
            && !route_owns_launcher
            && !state.is_quick_chat_open()
            && state.overlay == ActiveOverlay::None
            && !phone_more_active
            && !desktop_more_active
        {
            root = root.child(
                quick_chat_launcher(&state.chat, qc_props, |s: &mut GoodMorningAppState| {
                    &mut s.chat
                })
                .transition(rune::Transition::none()),
            );
        }
        if state.is_quick_chat_open() {
            root = root.child(quick_chat_drawer(
                &state.chat,
                qc_props,
                |s: &mut GoodMorningAppState| &mut s.chat,
                |s: &mut GoodMorningAppState, act| s.handle_chat_action(act),
            ));
        }
    }

    // Evening check-in pop-up, above the header so its backdrop dims the whole window.
    if state.is_checkin_modal_visible() {
        let (briefing, lens): (_, fn(&mut GoodMorningAppState) -> &mut BriefingViewState) =
            if state.route == AppRoute::Morning {
                (&state.morning, |s| &mut s.morning)
            } else {
                (&state.evening, |s| &mut s.evening)
            };
        root = root.children(render_checkin_modal(
            briefing,
            assets,
            &theme,
            viewport.0,
            reduced_motion,
            lens,
            |s: &mut GoodMorningAppState, act: BriefingAction| s.handle_briefing_action(act),
        ));
    }

    // 3b. Floating Activity Window (mounted only when active and unobscured)
    if !is_offline
        && state.activity.total_active() > 0
        && !state.has_blocking_overlay()
        && state.overlay == ActiveOverlay::None
        && !phone_more_active
        && !desktop_more_active
        && !state.is_quick_chat_open()
        && !state.is_checkin_modal_visible()
        && !state.is_section_picker_open()
        && !(state.route == AppRoute::Chat && state.chat.mobile_sidebar_open)
    {
        root = root.child(floating_activity_window(
            state,
            &theme,
            assets,
            viewport,
            reduced_motion,
        ));
    }

    // 4. Active Modal DrawerSheet (`Settings`, `Location`, `PatchNotes`, Phone/Desktop `More`)
    // Suppressed whenever a blocking global overlay (Maintenance 503 or Auth 401/403) is active.
    if !state.has_blocking_overlay() {
        if phone_more_active {
            root = root.child(render_phone_more_drawer(
                state,
                &theme,
                locale,
                ui_locale,
                assets,
                viewport,
                reduced_motion,
            ));
        } else if desktop_more_active {
            root = root.child(render_desktop_more_drawer(
                state,
                &theme,
                locale,
                ui_locale,
                assets,
                viewport,
                reduced_motion,
            ));
        }
        if state.route == AppRoute::Chat
            && viewport.0 < gm_chat::full_chat::DESKTOP_SIDEBAR_BREAKPOINT
            && state.chat.mobile_sidebar_open
        {
            let today_iso = state
                .schedule
                .schedule
                .as_ref()
                .and_then(|s| s.today.as_deref())
                .filter(|d| !d.is_empty())
                .or_else(|| {
                    let d = state.morning.date();
                    (!d.is_empty()).then_some(d)
                })
                .or_else(|| {
                    let d = state.evening.date();
                    (!d.is_empty()).then_some(d)
                });
            root = root.child(gm_chat::full_chat::full_chat_mobile_drawer(
                &state.chat,
                FullChatView::new(&theme, ui_locale, viewport)
                    .assets(assets)
                    .reduced_motion(reduced_motion)
                    .today_iso(today_iso),
                |s: &mut GoodMorningAppState| &mut s.chat,
                |s: &mut GoodMorningAppState, act| s.handle_chat_action(act),
            ));
        }
        match state.overlay {
            ActiveOverlay::None => {}
            ActiveOverlay::Settings => {
                root = root.child(settings_modal(
                    state,
                    &theme,
                    assets,
                    viewport,
                    reduced_motion,
                ));
            }
            ActiveOverlay::Location => {
                root = root.child(location_modal(
                    state,
                    &theme,
                    assets,
                    viewport,
                    reduced_motion,
                ));
            }
            ActiveOverlay::PatchNotes => {
                root = root.child(patch_notes_modal(
                    state,
                    &theme,
                    assets,
                    viewport,
                    reduced_motion,
                ));
            }
        }
    }

    // 5. Global HTTP 503 Maintenance overlay
    if let Some(maint) = state.maintenance.as_ref() {
        root = root.child(render_maintenance_overlay(
            state,
            assets,
            maint,
            &theme,
            locale,
            ui_locale,
            reduced_motion,
        ));
    }

    // 6. Global HTTP 401/403 Auth required overlay
    if let Some(auth) = state.auth_required {
        root = root.child(render_auth_overlay(
            state,
            assets,
            auth,
            &theme,
            locale,
            ui_locale,
            reduced_motion,
        ));
    }

    root
}

fn route_container_key(route: AppRoute) -> &'static str {
    match route {
        AppRoute::Morning => "route-morning",
        AppRoute::Evening => "route-evening",
        AppRoute::Schedule => "route-schedule",
        AppRoute::Chat => "route-chat",
        AppRoute::Letters => "route-letters",
        AppRoute::AboutMe => "route-about-me",
        AppRoute::Initialize => "route-initialize",
        AppRoute::Offline(EditionKind::Gm) => "route-offline-gm",
        AppRoute::Offline(EditionKind::Gn) => "route-offline-gn",
    }
}

fn render_active_route(
    state: &GoodMorningAppState,
    cx: &mut Cx<GoodMorningAppState>,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let phone_more_active = viewport.0 < DESKTOP_NAV_BREAKPOINT && state.phone_more_open;
    let desktop_more_active = viewport.0 >= DESKTOP_NAV_BREAKPOINT
        && viewport.0 < SECONDARY_NAV_BREAKPOINT
        && state.desktop_more_open;
    let overlay_covering = state.is_quick_chat_open()
        || state.overlay != ActiveOverlay::None
        || phone_more_active
        || desktop_more_active
        || state.has_blocking_overlay()
        || state.is_checkin_modal_visible()
        || state.is_overlay_closing();
    let show_floating_controls = !overlay_covering;

    match state.route {
        AppRoute::Morning => briefing_view_with_chrome(
            &state.morning,
            assets,
            show_floating_controls,
            cx,
            |s: &mut GoodMorningAppState| &mut s.morning,
            |s: &mut GoodMorningAppState, act| s.handle_briefing_action(act),
        ),
        AppRoute::Evening => briefing_view_with_chrome(
            &state.evening,
            assets,
            show_floating_controls,
            cx,
            |s: &mut GoodMorningAppState| &mut s.evening,
            |s: &mut GoodMorningAppState, act| s.handle_briefing_action(act),
        ),
        AppRoute::Offline(kind) => briefing_view_with_chrome(
            state.offline_for(kind),
            assets,
            false,
            cx,
            move |s: &mut GoodMorningAppState| s.offline_for_mut(kind),
            |s: &mut GoodMorningAppState, act| s.handle_briefing_action(act),
        ),
        AppRoute::Schedule => {
            schedule_view_with_chrome(&state.schedule, cx, assets, show_floating_controls, |s| {
                &mut s.schedule
            })
        }
        AppRoute::Chat => {
            // Adjust height passed to FullChatView for top chrome while keeping viewport width exact
            let chat_vp = (viewport.0, (viewport.1 - 112.0).max(320.0));
            let today_iso = state
                .schedule
                .schedule
                .as_ref()
                .and_then(|s| s.today.as_deref())
                .filter(|d| !d.is_empty())
                .or_else(|| {
                    let d = state.morning.date();
                    (!d.is_empty()).then_some(d)
                })
                .or_else(|| {
                    let d = state.evening.date();
                    (!d.is_empty()).then_some(d)
                });
            let chat_act_bar = if !overlay_covering
                && !state.is_section_picker_open()
                && !state.chat.mobile_sidebar_open
            {
                crate::views::activity::chat_docked_activity_pill(
                    state,
                    theme,
                    viewport,
                    reduced_motion,
                )
            } else {
                None
            };
            FullChatView::new(theme, state.ui_locale(), chat_vp)
                .assets(assets)
                .reduced_motion(reduced_motion)
                .overlay_covering(overlay_covering)
                .avatar_ready(state.is_desk_avatar_ready(theme.is_night))
                .today_iso(today_iso)
                .defer_mobile_drawer(true)
                .user_name(
                    state
                        .about_me
                        .data
                        .as_ref()
                        .map(|d| d.profile.user_name.as_str())
                        .filter(|s| !s.trim().is_empty()),
                )
                .build_with_activity(
                    &state.chat,
                    chat_act_bar,
                    |s: &mut GoodMorningAppState| &mut s.chat,
                    |s: &mut GoodMorningAppState, act| s.handle_chat_action(act),
                )
        }
        AppRoute::Letters => letters_view(state, theme, assets, viewport, reduced_motion),
        AppRoute::AboutMe => about_me_view(state, theme, assets, viewport, reduced_motion),
        AppRoute::Initialize => render_initialize_view(
            state,
            theme,
            assets,
            viewport,
            reduced_motion,
            !overlay_covering && !reduced_motion,
            state.is_desk_avatar_ready(theme.is_night),
        ),
    }
}

// ---------------------------------------------------------------------------
// Authentic Cute Open-Air Top Chrome (Desktop & Phone)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_top_chrome(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_desktop: bool,
    viewport_w: f32,
    reduced_motion: bool,
) -> El {
    let is_offline = state.is_offline_route();
    let show_docked_chat = viewport_w < QUICK_CHAT_FLOAT_MIN_W
        && !is_offline
        && state.route != AppRoute::Chat
        && !state.is_quick_chat_open();
    let max_w = 1360.0;
    let pad_x = if viewport_w >= 1200.0 {
        48.0
    } else if is_desktop {
        32.0
    } else {
        16.0
    };

    let mut inner = col()
        .key("gm-top-chrome-inner")
        .w_full()
        .max_w(max_w)
        .min_w(0.0)
        .px(pad_x)
        .pt(if is_desktop { 12.0 } else { 8.0 })
        .pb(if is_desktop { 8.0 } else { 6.0 })
        .gap(if is_desktop { 8.0 } else { 6.0 });

    if is_desktop {
        // Row 1: Right-aligned calm utility pills (Settings, compact What's new icon)
        let mut util_row = row()
            .key("gm-utility-row")
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(8.0)
            .child(spacer());

        if !is_offline {
            if show_docked_chat {
                util_row = util_row.child(render_docked_chat_btn(
                    state,
                    theme,
                    ui_locale,
                    assets,
                    false,
                    reduced_motion,
                ));
            }
            util_row = util_row
                .child(render_settings_pill(
                    theme,
                    locale,
                    ui_locale,
                    assets,
                    false,
                    reduced_motion,
                ))
                .child(render_whats_new_pill(
                    state,
                    theme,
                    locale,
                    false,
                    reduced_motion,
                ));
        }

        // Row 2: Open-air brand left (warm editorial serif wordmark + subtle italic tagline on
        // desktop matching `evening.png`, backed on Grass Block Day for >= 7:1 contrast) + nav pills right.
        let tagline = tr_or(
            locale,
            "A personal secretary just for you",
            "专属你的温暖私人秘书",
        );
        let wordmark_style =
            theme
                .font_wordmark(ui_locale)
                .lh(if theme.is_pixel() { 34.0 } else { 32.0 });
        let tagline_style = match (theme.style, ui_locale) {
            (StyleKind::Soft, UiLocale::En) => rune::tok::TextStyle::new(13.0, 400.0)
                .italic()
                .family(gm_ui::theme::FAMILY_LORA)
                .lh(17.0),
            (StyleKind::Soft, UiLocale::Zh) => rune::tok::TextStyle::new(12.5, 400.0)
                .family(gm_ui::theme::FAMILY_SANS)
                .lh(17.0),
            (StyleKind::Pixel, _) => theme.font_subtitle(ui_locale),
        };
        let brand = scenic_header_panel(
            "gm-brand-backing",
            theme,
            10.0,
            col()
                .key("gm-brand")
                .min_w(0.0)
                .gap(1.0)
                .child(text("GoodMorning").font(wordmark_style).color(theme.ink))
                .child(text(tagline).font(tagline_style).color(theme.muted)),
        );

        let nav_row = if is_offline {
            render_offline_edition_pills(
                state.route,
                theme,
                locale,
                ui_locale,
                assets,
                reduced_motion,
            )
        } else {
            render_desktop_nav_pills(
                state,
                theme,
                locale,
                ui_locale,
                assets,
                viewport_w,
                reduced_motion,
            )
        };

        let brand_and_nav = row()
            .key("gm-brand-nav-row")
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(12.0)
            .child(brand)
            .child(spacer())
            .child(nav_row);

        // Offline pages have no utilities: the banner on the page itself says it is offline.
        if !is_offline {
            inner = inner.child(util_row);
        }
        inner = inner.child(brand_and_nav);
    } else {
        // Phone (`< 760pt`): ONE crisp top header row (brand logo + compact What's new & Settings
        // icon buttons), followed by the compact icon nav bar — saving substantial above-the-fold height!
        let title_size = if theme.is_pixel() { 20.0 } else { 23.0 };
        let brand = scenic_header_panel(
            "gm-phone-brand-backing",
            theme,
            8.0,
            text("GoodMorning")
                .font(theme.font_display(ui_locale, title_size))
                .color(theme.ink),
        );

        let mut header_row = row()
            .key("gm-phone-brand-row")
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(6.0)
            .child(el().key("gm-phone-brand-box").child(brand))
            .child(spacer());

        if !is_offline {
            if show_docked_chat {
                header_row = header_row.child(render_docked_chat_btn(
                    state,
                    theme,
                    ui_locale,
                    assets,
                    true,
                    reduced_motion,
                ));
            }
            header_row = header_row
                .child(render_whats_new_pill(
                    state,
                    theme,
                    locale,
                    true,
                    reduced_motion,
                ))
                .child(render_settings_pill(
                    theme,
                    locale,
                    ui_locale,
                    assets,
                    true,
                    reduced_motion,
                ));
        }

        let nav_bar = if is_offline {
            render_offline_edition_pills(
                state.route,
                theme,
                locale,
                ui_locale,
                assets,
                reduced_motion,
            )
        } else {
            render_phone_nav_bar(state, theme, locale, ui_locale, assets, reduced_motion)
        };

        inner = inner.child(header_row).child(nav_bar);
    }

    let mut top_chrome = col()
        .key("gm-top-chrome")
        .role("navigation")
        .label(tr_or(locale, "GoodMorning navigation", "GoodMorning 导航"))
        .w_full()
        .min_w(0.0)
        .items_center()
        .child(inner);
    if reduced_motion {
        top_chrome = top_chrome.instant_changes().motion(rune::Spring::NONE);
    }
    top_chrome
}

fn utility_pill_frame(
    key: &str,
    a11y_label: String,
    theme: &Theme,
    min_h: f32,
    reduced_motion: bool,
    content: El,
    on_click: impl Fn(&mut GoodMorningAppState) + 'static,
) -> El {
    let mut base = el()
        .key(key)
        .role("button")
        .label(a11y_label)
        .focusable(true)
        .min_h(min_h)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, theme.focus_ring);

    if reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        base = base
            .hover_scale(1.02)
            .hover_border(theme.accent)
            .hover_motion(motion::SNAP, motion::SNAP)
            .press_offset(0.0, 1.5)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let framed = match theme.style {
        StyleKind::Soft => base
            .px(12.0)
            .py(6.0)
            .fill(if theme.is_night {
                theme.surface.alpha(0.76)
            } else {
                theme.surface_elevated.alpha(0.86)
            })
            .border(1.0, theme.line)
            .radius(theme.pill_radius)
            .box_shadow(theme.button_shadow(false)),
        StyleKind::Pixel => attach_notched_frame(
            base.px(10.0 + theme.pixel_unit).py(5.0 + theme.pixel_unit),
            theme.button_fill,
            theme.button_high,
            theme.button_low,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            true,
        ),
    };

    // Omit `.on_a11y_action` so Rune's web a11y mirror emits a native `<button>` wired directly
    // to `on_press` in `[data-rune-a11y]`.
    framed
        .on_press(move |s: &mut GoodMorningAppState| on_click(s))
        .child(content)
}

/// Quick Chat portrait docked in the top bar on windows too narrow for the floating one.
fn render_docked_chat_btn(
    state: &GoodMorningAppState,
    theme: &Theme,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let size = if is_phone { 44.0 } else { 34.0 };
    let mut face = el().size(size - 8.0, size - 8.0).center();
    if let Some(reg) = assets {
        face = face.child(
            PortraitAvatar::new(reg, state.secretary_avatar(), size - 8.0, theme)
                .custom_image(state.active_custom_avatar_profile())
                .build()
                .a11y_hidden(),
        );
    }
    if let Some(dot) = quick_chat_dot_color(&state.chat, theme) {
        face = face.child(corner_dot("top-quick-chat-dot", dot, theme));
    }
    let label = match state.secretary_name() {
        Some(name) => tr_args(state.locale, "Ask {name}", &[("name", name)]),
        None => quick_chat_label(&state.chat, ui_locale),
    };
    utility_pill_frame(
        "top-quick-chat-btn",
        label,
        theme,
        size,
        reduced_motion,
        face,
        |s| s.open_quick_chat(None),
    )
    .px(0.0)
    .py(0.0)
    .w(size)
    .shrink_by(0.0)
}

/// Small status dot overlapping the top-right corner of an icon, so it never widens the button.
fn corner_dot(key: &str, color: Color, theme: &Theme) -> El {
    el().key(key)
        .a11y_hidden()
        .size(10.0, 10.0)
        .fill(color)
        .border(1.5, theme.surface_elevated)
        .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
        .pin(None, Some(-2.0), Some(-2.0), None)
}

/// Crisp sparkle vector/pixel icon for the compact "What's new" utility button (never relies
/// on Unicode `✦` which renders as a tofu box in Pixel fonts).
fn sparkle_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(6)
                .view_box(16.0, 16.0)
                .rect([7.0, 2.0, 2.0, 12.0], color)
                .rect([2.0, 7.0, 12.0, 2.0], color)
                .rect([5.0, 5.0, 6.0, 6.0], color)
        } else {
            Shape::with_capacity(2).view_box(16.0, 16.0).fill_svg(
                "M8 1.5 Q8.8 6.4 14.5 8 Q8.8 9.6 8 14.5 Q7.2 9.6 1.5 8 Q7.2 6.4 8 1.5 Z",
                color,
            )
        }
    })
    .a11y_hidden()
    .size(15.0, 15.0)
}

/// Crisp 3-dot overflow icon for the Phone "More" nav tab (zero font-glyph dependency).
fn more_dots_icon(color: Color, is_pixel: bool) -> El {
    let r = if is_pixel { 0.0 } else { 999.0 };
    row()
        .a11y_hidden()
        .size(18.0, 18.0)
        .center()
        .items_center()
        .gap(2.5)
        .child(el().size(3.5, 3.5).fill(color).radius(r))
        .child(el().size(3.5, 3.5).fill(color).radius(r))
        .child(el().size(3.5, 3.5).fill(color).radius(r))
}

/// Crisp drawn gear icon for the top-right Settings button (vector SVG in Soft mode matching
/// `language.py`'s `GEAR` silhouette, crisp pixel gear in Pixel mode).
fn settings_gear_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(14)
                .view_box(16.0, 16.0)
                // Teeth: four wide ones on the sides, four small ones on the corners
                .rect([6.0, 0.0, 4.0, 3.0], color)
                .rect([6.0, 13.0, 4.0, 3.0], color)
                .rect([0.0, 6.0, 3.0, 4.0], color)
                .rect([13.0, 6.0, 3.0, 4.0], color)
                .rect([2.0, 2.0, 2.0, 2.0], color)
                .rect([12.0, 2.0, 2.0, 2.0], color)
                .rect([2.0, 12.0, 2.0, 2.0], color)
                .rect([12.0, 12.0, 2.0, 2.0], color)
                // Body ring around a 4x4 opening
                .rect([4.0, 3.0, 8.0, 3.0], color)
                .rect([4.0, 10.0, 8.0, 3.0], color)
                .rect([3.0, 4.0, 3.0, 8.0], color)
                .rect([10.0, 4.0, 3.0, 8.0], color)
        } else {
            Shape::with_capacity(3)
                .view_box(24.0, 24.0)
                .stroke_svg(
                    "M9.3 5.3 L10.1 2.7 H13.9 L14.7 5.3 L17.2 4.0 L19.9 6.7 L18.6 9.2 L21.2 10.0 V13.8 L18.6 14.6 L19.9 17.1 L17.2 19.8 L14.7 18.5 L13.9 21.1 H10.1 L9.3 18.5 L6.8 19.8 L4.1 17.1 L5.4 14.6 L2.8 13.8 V10.0 L5.4 9.2 L4.1 6.7 L6.8 4.0 Z",
                    1.7,
                    rune::LineCap::Round,
                    color,
                )
                .stroke_svg(
                    "M12 9 A3 3 0 1 0 12 15 A3 3 0 1 0 12 9 Z",
                    1.7,
                    rune::LineCap::Round,
                    color,
                )
        }
    })
    .a11y_hidden()
    .size(16.0, 16.0)
}

fn render_settings_pill(
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    _assets: Option<&AssetRegistry>,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let label = tr_or(locale, "Settings", "设置");
    let mut content = row()
        .items_center()
        .gap(6.0)
        .child(settings_gear_icon(theme.ink, theme.is_pixel()));
    if !is_phone {
        content = content
            .child(
                text(label.clone())
                    .font(theme.font_button(ui_locale, true))
                    .color(theme.ink),
            )
            .child(disclosure_chevron(true, theme));
    }
    let pill = utility_pill_frame(
        "top-settings-btn",
        label,
        theme,
        if is_phone { 44.0 } else { 32.0 },
        reduced_motion,
        content,
        |s| s.open_settings(),
    );
    if is_phone { pill.min_w(44.0) } else { pill }
}

fn render_whats_new_pill(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let label = tr_or(locale, "What's new", "更新日志");
    let has_unseen = state.patch_notes.release_status.has_unseen;
    let size = if is_phone { 44.0 } else { 32.0 };
    let icon_color = if has_unseen { theme.accent } else { theme.ink };
    let content = sparkle_icon(icon_color, theme.is_pixel());
    let mut pill = utility_pill_frame(
        "top-whats-new-btn",
        label,
        theme,
        size,
        reduced_motion,
        content,
        |s| s.open_patch_notes(),
    )
    .px(0.0)
    .py(0.0)
    .w(size)
    .shrink_by(0.0);
    if has_unseen {
        if theme.style == StyleKind::Soft {
            pill = pill.border(1.0, theme.accent.alpha(0.45));
        }
        // Pin the refined unread dot onto the outer circular button rim so it never collides with
        // the centered 15x15 sparkle icon.
        let (dot_sz, inset) = if is_phone { (9.5, 4.0) } else { (8.5, 0.5) };
        let coral_dot = Color::srgb_u8(224, 96, 74);
        pill = pill.child(
            el().key("top-whats-new-dot")
                .a11y_hidden()
                .size(dot_sz, dot_sz)
                .fill(coral_dot)
                .border(1.5, theme.surface_elevated)
                .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                .pin(None, Some(inset), Some(inset), None),
        );
    }
    pill
}

fn active_evening_moon_icon(color: Color, is_pixel: bool, size: f32) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(8)
                .view_box(16.0, 16.0)
                .rect([5.0, 2.0, 5.0, 2.0], color)
                .rect([3.0, 4.0, 4.0, 2.0], color)
                .rect([2.0, 6.0, 4.0, 4.0], color)
                .rect([3.0, 10.0, 4.0, 2.0], color)
                .rect([5.0, 12.0, 6.0, 2.0], color)
                .rect([10.0, 11.0, 3.0, 2.0], color)
                .rect([11.0, 4.0, 2.0, 2.0], color)
                .rect([12.0, 3.0, 1.0, 4.0], color)
        } else {
            Shape::with_capacity(2)
                .view_box(24.0, 24.0)
                .fill_svg(
                    "M15.4 3.5 A8.8 8.8 0 1 0 20.5 16.4 A7.1 7.1 0 1 1 15.4 3.5 Z",
                    color,
                )
                .fill_svg(
                    "M17.8 4.4 L18.35 6.05 L20.0 6.6 L18.35 7.15 L17.8 8.8 L17.25 7.15 L15.6 6.6 L17.25 6.05 Z",
                    color,
                )
        }
    })
    .a11y_hidden()
    .size(size, size)
}

fn nav_item_icon(
    route: AppRoute,
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    size: f32,
    active: bool,
) -> Option<El> {
    if active && matches!(route, AppRoute::Evening | AppRoute::Offline(EditionKind::Gn)) {
        return Some(active_evening_moon_icon(theme.key_ink, theme.is_pixel(), size));
    }
    let reg = assets?;
    Some(match route {
        AppRoute::Morning | AppRoute::Offline(EditionKind::Gm) => {
            assets::desk_icon_el(reg, DeskIcon::Morning, size)
        }
        AppRoute::Evening | AppRoute::Offline(EditionKind::Gn) => {
            assets::desk_icon_el(reg, DeskIcon::Evening, size)
        }
        AppRoute::Schedule => assets::desk_icon_el(reg, DeskIcon::Schedule, size),
        AppRoute::Chat | AppRoute::Initialize => {
            // Distinct smiling secretary portrait in BOTH Soft and Pixel modes so Secretary
            // never shares the notebook/tasks clipboard icon with Activity or Tasks.
            PortraitAvatar::new(reg, state.secretary_avatar(), size, theme)
                .custom_image(state.active_custom_avatar_profile())
                .ring(theme.line)
                .build()
                .a11y_hidden()
        }
        AppRoute::Letters => assets::desk_icon_el(reg, DeskIcon::Letters, size),
        AppRoute::AboutMe => {
            let person = state
                .bootstrap
                .as_ref()
                .map(|b| b.secretary.person_icon.as_str())
                .unwrap_or("neutral");
            let p_icon = match person {
                "woman" => PixelIcon::PersonWoman,
                "man" => PixelIcon::PersonMan,
                _ => PixelIcon::PersonNeutral,
            };
            el().size(size, size).child(assets::smooth_image_el(
                reg.pixel_icon(p_icon).pixels(),
                SurfaceFit::Fit,
            ))
        }
    })
}

fn nav_label(route: AppRoute, locale: Locale) -> String {
    match route {
        AppRoute::Morning | AppRoute::Offline(EditionKind::Gm) => tr_or(locale, "Morning", "早报"),
        AppRoute::Evening | AppRoute::Offline(EditionKind::Gn) => tr_or(locale, "Evening", "晚报"),
        AppRoute::Schedule => tr_or(locale, "Schedule", "日程"),
        AppRoute::Chat | AppRoute::Initialize => tr_or(locale, "Secretary", "秘书"),
        AppRoute::Letters => tr_or(locale, "Letters", "来信"),
        AppRoute::AboutMe => tr_or(locale, "About me", "关于我"),
    }
}

fn nav_key(route: AppRoute) -> &'static str {
    match route {
        AppRoute::Morning | AppRoute::Offline(EditionKind::Gm) => "nav-morning",
        AppRoute::Evening | AppRoute::Offline(EditionKind::Gn) => "nav-evening",
        AppRoute::Schedule => "nav-schedule",
        AppRoute::Chat | AppRoute::Initialize => "nav-chat",
        AppRoute::Letters => "nav-letters",
        AppRoute::AboutMe => "nav-about-me",
    }
}

fn render_desktop_nav_pills(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    viewport_w: f32,
    reduced_motion: bool,
) -> El {
    let show_secondary_in_bar = viewport_w >= SECONDARY_NAV_BREAKPOINT;
    let routes: &[AppRoute] = if show_secondary_in_bar {
        &[
            AppRoute::Morning,
            AppRoute::Evening,
            AppRoute::Schedule,
            AppRoute::Chat,
            AppRoute::Letters,
            AppRoute::AboutMe,
        ]
    } else {
        &[
            AppRoute::Morning,
            AppRoute::Evening,
            AppRoute::Schedule,
            AppRoute::Chat,
        ]
    };

    let pill_ready = state.nav_pill_ready.get();
    let active_in_bar = routes
        .iter()
        .any(|&t| state.route == t || (t == AppRoute::Chat && state.route == AppRoute::Initialize));

    let is_scenic = matches!(
        theme.scene,
        SceneKind::WarmDay
            | SceneKind::MorningSky
            | SceneKind::FirstLight
            | SceneKind::Starry
            | SceneKind::CityLights
            | SceneKind::MidnightViolet
            | SceneKind::GrassBlockDay
            | SceneKind::GrassBlockNight
            | SceneKind::PicnicDay
            | SceneKind::PicnicNight
    );

    let mut bar = row()
        .key("gm-desktop-nav-pills")
        .items_center()
        .gap(if show_secondary_in_bar { 6.0 } else { 4.0 })
        .on_layout_tx(move |s: &mut GoodMorningAppState, rect, tx| {
            let rm = s.effective_reduced_motion();
            if s.record_nav_bar_rect(rect, rm) {
                tx.live_only();
            }
        });
    bar = match theme.style {
        StyleKind::Soft if is_scenic => bar
            .padding(3.0)
            .fill(theme.surface.alpha(0.55))
            .border(1.0, theme.line)
            .radius(theme.pill_radius),
        StyleKind::Soft => bar,
        StyleKind::Pixel => attach_flat_notched_frame(
            bar.padding(3.0 + theme.pixel_unit),
            if theme.needs_scenic_text_backing() {
                theme.surface
            } else {
                theme.surface.alpha(0.88)
            },
            theme.outline,
            theme.pixel_unit,
        ),
    };

    if pill_ready && active_in_bar {
        let mut pill = el()
            .key("gm-desktop-nav-active-pill")
            .a11y_hidden()
            .absolute(0.0, 0.0);
        pill = if reduced_motion {
            pill.live_rect(&state.nav_pill_rect)
        } else {
            pill.live_rect(state.nav_pill_rect.smooth(motion::NAV_GLIDE))
        };
        let framed_pill = match theme.style {
            StyleKind::Soft => pill
                .fill(theme.key)
                .radius(999.0)
                .box_shadow(theme.button_shadow(false)),
            StyleKind::Pixel => pill.fill(theme.key).border(theme.pixel_unit, theme.outline),
        };
        bar = bar.child(framed_pill);
    }

    for &target in routes {
        let active = state.route == target
            || (target == AppRoute::Chat && state.route == AppRoute::Initialize);
        let label = nav_label(target, locale);
        let key = nav_key(target);
        // Between the phone layout and 840pt the bar has room for the labels but not the icons.
        let icon = if viewport_w >= 840.0 {
            nav_item_icon(target, state, theme, assets, 20.0, active)
        } else {
            None
        };
        bar = bar.child(render_desktop_nav_pill(
            key,
            &label,
            icon,
            active,
            pill_ready && active_in_bar,
            theme,
            ui_locale,
            reduced_motion,
            target,
        ));
    }
    if !show_secondary_in_bar {
        // Solid only for a page that lives under More; merely open gets a light tint, so the
        // current page stays the one filled pill.
        let more_active = matches!(state.route, AppRoute::Letters | AppRoute::AboutMe);
        let more_open = state.desktop_more_open && !more_active;
        let more_label = tr_or(locale, "More", "更多");
        let more_ink = if more_active {
            theme.key_ink
        } else {
            theme.ink
        };
        let mut more_btn = el()
            .key("nav-desktop-more")
            .role("button")
            .label(tr_or(locale, "More sections", "更多栏目"))
            .expanded(state.desktop_more_open)
            .focusable(true)
            .min_h(40.0)
            .px(12.0)
            .py(6.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, theme.focus_ring);
        more_btn = match theme.style {
            StyleKind::Soft => {
                if more_active {
                    more_btn
                        .fill(theme.key)
                        .radius(999.0)
                        .box_shadow(theme.button_shadow(false))
                } else if more_open {
                    more_btn
                        .fill(theme.tint_fill(theme.key))
                        .border(1.0, theme.tint_line(theme.key))
                        .radius(999.0)
                } else {
                    more_btn.radius(999.0)
                }
            }
            StyleKind::Pixel => {
                if more_active {
                    more_btn
                        .fill(theme.key)
                        .border(theme.pixel_unit, theme.outline)
                } else if more_open {
                    more_btn
                        .fill(theme.tint_fill(theme.key))
                        .border(theme.pixel_unit, theme.tint_line(theme.key))
                } else {
                    more_btn
                }
            }
        };
        if reduced_motion {
            more_btn = more_btn
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        }
        bar = bar.child(
            more_btn
                .on_press(|s: &mut GoodMorningAppState| s.open_desktop_more())
                .on_a11y_action(|s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        s.open_desktop_more();
                        true
                    } else {
                        false
                    }
                })
                .child(
                    text(format!("{more_label} ▾"))
                        .font(theme.font_label(ui_locale))
                        .color(more_ink),
                ),
        );
    }
    if !reduced_motion {
        bar = bar.animated_changes().motion(motion::SWITCH);
    }
    bar
}

#[allow(clippy::too_many_arguments)]
fn render_desktop_nav_pill(
    key: &str,
    label: &str,
    icon: Option<El>,
    active: bool,
    glide_active: bool,
    theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    target: AppRoute,
) -> El {
    let ink = if active { theme.key_ink } else { theme.ink };
    let mut inner = row().items_center().gap(6.0);
    if let Some(ic) = icon {
        inner = inner.child(ic);
    }
    let mut label_el = text(label).font(theme.font_label(ui_locale)).color(ink);
    if active && glide_active && !reduced_motion {
        label_el = label_el.animated_changes().motion(motion::NAV_GLIDE);
    }
    inner = inner.child(label_el);

    let mut base = el()
        .key(key)
        .role("tab")
        .label(label.to_string())
        .checked(active)
        .focusable(true)
        .min_h(40.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(if active { 1.04 } else { 1.06 })
        .press_brightness(0.94)
        .focus_ring(2.0, 2.0, theme.focus_ring)
        .on_layout_tx(move |s: &mut GoodMorningAppState, rect, tx| {
            let rm = s.effective_reduced_motion();
            if s.record_nav_tab_rect(target, rect, rm) {
                tx.live_only();
            }
        });

    if reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        base = base
            .animated_changes()
            .motion(motion::SWITCH)
            .hover_scale(1.02)
            .hover_motion(motion::HOVER_SPRING, motion::HOVER_SPRING)
            .press_offset(0.0, 1.5)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    // Uniform horizontal padding across active/inactive tabs prevents sibling jitter while the
    // floating dark pill glides between tabs. When `glide_active` is true, the floating pill
    // behind the tabs owns the active fill/shadow; before the first layout measurement arrives,
    // keep the static active fill so there is zero flash.
    let show_static_active = active && !glide_active;
    let styled = match (theme.style, show_static_active) {
        (StyleKind::Soft, true) => base
            .px(14.0)
            .py(8.0)
            .fill(theme.key)
            .radius(theme.pill_radius)
            .box_shadow(theme.button_shadow(false)),
        (StyleKind::Soft, false) => base
            .px(14.0)
            .py(8.0)
            .fill(Color::TRANSPARENT)
            .hover_fill(if active {
                Color::TRANSPARENT
            } else {
                theme.surface.alpha(0.70)
            })
            .radius(theme.pill_radius),
        (StyleKind::Pixel, true) => attach_notched_frame(
            base.px(12.0 + theme.pixel_unit).py(7.0 + theme.pixel_unit),
            theme.key,
            theme.key_high,
            theme.key_low,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            true,
        ),
        (StyleKind::Pixel, false) => base
            .px(12.0 + theme.pixel_unit)
            .py(7.0 + theme.pixel_unit)
            .fill(Color::TRANSPARENT)
            .hover_fill(if active {
                Color::TRANSPARENT
            } else {
                theme.wash.alpha(0.75)
            }),
    };

    styled
        .on_press(move |s: &mut GoodMorningAppState, tx: &mut rune::Tx| {
            if reduced_motion {
                tx.color_motion(rune::Spring::NONE);
            }
            s.navigate(target);
        })
        .on_a11y_action(
            move |s: &mut GoodMorningAppState, _, action: A11yAction, tx: &mut rune::Tx| {
                if action == A11yAction::Click {
                    if reduced_motion {
                        tx.color_motion(rune::Spring::NONE);
                    }
                    s.navigate(target);
                    true
                } else {
                    false
                }
            },
        )
        .child(inner)
}

/// Phone 5-column kawaii icon pill bar (`Morning`, `Evening`, `Schedule`, `Secretary`, `More`)
/// keeping `Letters`, `About me`, and `Location` one tap away on mobile with `>= 44pt` touch
/// targets and zero horizontal overflow at `390×844`.
fn render_phone_nav_bar(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    reduced_motion: bool,
) -> El {
    let routes = [
        AppRoute::Morning,
        AppRoute::Evening,
        AppRoute::Schedule,
        AppRoute::Chat,
    ];
    let mut bar = row()
        .key("gm-phone-nav-bar")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(3.0);

    for target in routes {
        let active = state.route == target
            || (target == AppRoute::Chat && state.route == AppRoute::Initialize);
        let label = nav_label(target, locale);
        let key = nav_key(target);
        let ink = if active { theme.key_ink } else { theme.ink };

        let mut stack = col().items_center().gap(2.0);
        if let Some(ic) = nav_item_icon(target, state, theme, assets, 18.0, active) {
            stack = stack.child(ic);
        }
        stack = stack.child(
            text(label.clone())
                .font(theme.font_badge(ui_locale))
                .color(ink),
        );

        let mut base = el()
            .key(key)
            .role("tab")
            .label(label)
            .checked(active)
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .min_h(46.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, theme.focus_ring);

        if reduced_motion {
            base = base
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            base = base
                .press_offset(0.0, 1.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        let styled = match (theme.style, active) {
            (StyleKind::Soft, true) => base
                .px(3.0)
                .py(5.0)
                .fill(theme.key)
                .radius(22.0)
                .box_shadow(theme.button_shadow(false)),
            (StyleKind::Soft, false) => base.px(3.0).py(5.0).radius(22.0),
            (StyleKind::Pixel, true) => attach_notched_frame(
                base.px(3.0 + theme.pixel_unit).py(4.0 + theme.pixel_unit),
                theme.key,
                theme.key_high,
                theme.key_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                true,
            ),
            (StyleKind::Pixel, false) if theme.needs_scenic_text_backing() => {
                attach_flat_notched_frame(
                    base.px(3.0 + theme.pixel_unit).py(4.0 + theme.pixel_unit),
                    theme.button_fill.alpha(0.92),
                    theme.outline,
                    theme.pixel_unit,
                )
            }
            (StyleKind::Pixel, false) => base.px(3.0).py(5.0),
        };

        let item = styled
            .on_press(move |s: &mut GoodMorningAppState, tx: &mut rune::Tx| {
                tx.color_motion(rune::Spring::NONE);
                s.navigate(target);
            })
            .on_a11y_action(
                move |s: &mut GoodMorningAppState, _, action: A11yAction, tx: &mut rune::Tx| {
                    if action == A11yAction::Click {
                        tx.color_motion(rune::Spring::NONE);
                        s.navigate(target);
                        true
                    } else {
                        false
                    }
                },
            )
            .child(stack);

        bar = bar.child(item);
    }

    // 5th compact "More" button surfacing Letters, About me & Location in 1 tap.
    // Solid only for a page that lives under More; merely open gets a light tint.
    let more_active = matches!(state.route, AppRoute::Letters | AppRoute::AboutMe);
    let more_open = state.phone_more_open && !more_active;
    let more_label = tr_or(locale, "More", "更多");
    let more_ink = if more_active {
        theme.key_ink
    } else {
        theme.ink
    };
    let more_stack = col()
        .items_center()
        .gap(2.0)
        .child(more_dots_icon(more_ink, theme.is_pixel()))
        .child(
            text(more_label.clone())
                .font(theme.font_badge(ui_locale))
                .color(more_ink),
        );

    let mut more_base = el()
        .key("nav-more")
        .role("button")
        .label(more_label)
        .expanded(state.phone_more_open)
        .focusable(true)
        .grow(0.85)
        .min_w(46.0)
        .min_h(46.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.94)
        .focus_ring(2.0, 2.0, theme.focus_ring);
    if reduced_motion {
        more_base = more_base.instant_changes();
    } else {
        more_base = more_base
            .press_offset(0.0, 1.0)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let more_styled = match (theme.style, more_active) {
        (StyleKind::Soft, true) => more_base
            .px(3.0)
            .py(5.0)
            .fill(theme.key)
            .radius(22.0)
            .box_shadow(theme.button_shadow(false)),
        (StyleKind::Soft, false) if more_open => more_base
            .px(3.0)
            .py(5.0)
            .fill(theme.tint_fill(theme.key))
            .border(1.0, theme.tint_line(theme.key))
            .radius(22.0),
        (StyleKind::Soft, false) => more_base.px(3.0).py(5.0).radius(22.0),
        (StyleKind::Pixel, true) => attach_notched_frame(
            more_base
                .px(3.0 + theme.pixel_unit)
                .py(4.0 + theme.pixel_unit),
            theme.key,
            theme.key_high,
            theme.key_low,
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            true,
        ),
        (StyleKind::Pixel, false) if more_open => attach_flat_notched_frame(
            more_base
                .px(3.0 + theme.pixel_unit)
                .py(4.0 + theme.pixel_unit),
            theme.tint_fill(theme.key),
            theme.tint_line(theme.key),
            theme.pixel_unit,
        ),
        (StyleKind::Pixel, false) if theme.needs_scenic_text_backing() => {
            attach_flat_notched_frame(
                more_base
                    .px(3.0 + theme.pixel_unit)
                    .py(4.0 + theme.pixel_unit),
                theme.button_fill.alpha(0.92),
                theme.outline,
                theme.pixel_unit,
            )
        }
        (StyleKind::Pixel, false) => more_base.px(3.0).py(5.0),
    };

    // Omit `.on_a11y_action` so Rune emits a native `<button>` for More in `[data-rune-a11y]`.
    bar.child(
        more_styled
            .on_press(|s: &mut GoodMorningAppState| s.open_phone_more())
            .child(more_stack),
    )
}

fn render_phone_more_drawer(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let max_w = (viewport.0 - 24.0).clamp(260.0, 440.0);
    let title = tr_or(locale, "More", "更多页面");
    let loc_summary = state.location.current_summary();
    let loc_sub = if loc_summary.is_empty() {
        tr_or(locale, "Set city & time zone", "设置城市与时区")
    } else {
        crate::views::wrappable_zone(&loc_summary)
    };

    let make_row = |key: &str,
                    item_title: String,
                    subtitle: String,
                    icon: Option<El>,
                    on_click: fn(&mut GoodMorningAppState)| {
        let mut inner = row().w_full().min_w(0.0).items_center().gap(10.0);
        if let Some(ic) = icon {
            inner = inner.child(ic);
        }
        inner = inner.child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(item_title.clone())
                        .font(theme.font_body_strong())
                        .color(theme.ink),
                )
                .child(
                    text(subtitle)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .wrap(),
                ),
        );
        let mut base = el()
            .key(key)
            .role("button")
            .label(item_title)
            .focusable(true)
            .w_full()
            .min_h(50.0)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 2.0, theme.focus_ring);
        if reduced_motion {
            base = base.instant_changes();
        }
        let styled = match theme.style {
            StyleKind::Soft => base
                .px(12.0)
                .py(10.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(12.0),
            StyleKind::Pixel => attach_flat_notched_frame(
                base.px(12.0 + theme.pixel_unit).py(9.0 + theme.pixel_unit),
                theme.field,
                theme.outline,
                theme.pixel_unit,
            ),
        };
        styled
            .on_press(move |s: &mut GoodMorningAppState| on_click(s))
            .on_a11y_action(
                move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        on_click(s);
                        true
                    } else {
                        false
                    }
                },
            )
            .child(inner)
    };

    let body = col()
        .key("phone-more-list")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(make_row(
            "phone-more-letters",
            tr_or(locale, "Weekly letters", "每周来信"),
            tr_or(locale, "Read Sunday recap letters", "阅读往期周记来信"),
            nav_item_icon(AppRoute::Letters, state, theme, assets, 20.0, false),
            |s| s.navigate(AppRoute::Letters),
        ))
        .child(make_row(
            "phone-more-about-me",
            tr_or(locale, "About me", "关于我"),
            tr_or(
                locale,
                "Profile, memory, extras & holidays",
                "资料、记忆与拓展",
            ),
            nav_item_icon(AppRoute::AboutMe, state, theme, assets, 20.0, false),
            |s| s.navigate(AppRoute::AboutMe),
        ))
        .child(make_row(
            "phone-more-location",
            tr_or(locale, "Location", "位置与时区"),
            loc_sub,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Location, 20.0)),
            |s| s.open_location_from("nav-more"),
        ));

    DrawerSheet::new("phone-more-drawer", &title, theme, ui_locale)
        .max_w(max_w)
        .focus_return("nav-more")
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.close_overlay(), body)
}

#[allow(clippy::too_many_arguments)]
fn render_desktop_more_drawer(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let title = tr_or(locale, "More", "更多");
    let max_w = (viewport.0 - 24.0).clamp(280.0, 400.0);
    let chevron = if theme.is_pixel() { ">" } else { "›" };

    let make_row = |key: &'static str,
                    label: String,
                    sub: String,
                    icon: Option<El>,
                    on_click: fn(&mut GoodMorningAppState)| {
        let mut inner = row().w_full().min_w(0.0).items_center().gap(10.0);
        if let Some(ic) = icon {
            inner = inner.child(ic);
        }
        inner = inner
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(label.clone())
                            .font(theme.font_body_strong())
                            .color(theme.ink),
                    )
                    .child(
                        text(sub)
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .wrap(),
                    ),
            )
            .child(text(chevron).font(theme.font_body()).color(theme.muted));

        let base = el()
            .key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .w_full()
            .min_h(52.0)
            .px(12.0)
            .py(10.0)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 1.0, theme.focus_ring);
        let styled = match theme.style {
            StyleKind::Soft => base
                .fill(theme.surface)
                .border(1.0, theme.line)
                .radius(theme.card_radius.min(14.0)),
            StyleKind::Pixel => {
                attach_flat_notched_frame(base, theme.surface, theme.outline, theme.pixel_unit)
            }
        };
        styled
            .on_press(move |s: &mut GoodMorningAppState| on_click(s))
            .on_a11y_action(
                move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        on_click(s);
                        true
                    } else {
                        false
                    }
                },
            )
            .child(inner)
    };

    let body = col()
        .key("desktop-more-list")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(make_row(
            "desktop-more-letters",
            tr_or(locale, "Weekly letters", "每周来信"),
            tr_or(locale, "Read Sunday recap letters", "阅读往期周记来信"),
            nav_item_icon(AppRoute::Letters, state, theme, assets, 20.0, false),
            |s| s.navigate(AppRoute::Letters),
        ))
        .child(make_row(
            "desktop-more-about-me",
            tr_or(locale, "About me", "关于我"),
            tr_or(
                locale,
                "Profile, memory, extras & holidays",
                "资料、记忆与拓展",
            ),
            nav_item_icon(AppRoute::AboutMe, state, theme, assets, 20.0, false),
            |s| s.navigate(AppRoute::AboutMe),
        ));

    DrawerSheet::new("desktop-more-drawer", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(true)
        .focus_return("nav-desktop-more")
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.close_overlay(), body)
}

fn render_offline_edition_pills(
    current: AppRoute,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    reduced_motion: bool,
) -> El {
    let mut bar = row().key("gm-offline-nav").items_center().gap(6.0);
    if theme.is_pixel() {
        bar = attach_flat_notched_frame(
            bar.padding(3.0 + theme.pixel_unit),
            if theme.needs_scenic_text_backing() {
                theme.surface
            } else {
                theme.surface.alpha(0.88)
            },
            theme.outline,
            theme.pixel_unit,
        );
    }
    for (route, desk, label) in [
        (
            AppRoute::Offline(EditionKind::Gm),
            DeskIcon::Morning,
            tr_or(locale, "Morning", "早报"),
        ),
        (
            AppRoute::Offline(EditionKind::Gn),
            DeskIcon::Evening,
            tr_or(locale, "Evening", "晚报"),
        ),
    ] {
        let active = current == route;
        let icon = if active && route == AppRoute::Offline(EditionKind::Gn) {
            Some(active_evening_moon_icon(theme.key_ink, theme.is_pixel(), 18.0))
        } else {
            assets.map(|reg| assets::desk_icon_el(reg, desk, 18.0))
        };
        bar = bar.child(render_desktop_nav_pill(
            nav_key(route),
            &label,
            icon,
            active,
            false,
            theme,
            ui_locale,
            reduced_motion,
            route,
        ));
    }
    bar
}

// ---------------------------------------------------------------------------
// Welcoming Cute Desk-Secretary Initialize Screen
// ---------------------------------------------------------------------------

fn render_initialize_view(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
    allow_web_apng: bool,
    avatar_ready: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_phone = viewport.0 < DESKTOP_NAV_BREAKPOINT;

    let heading = tr_or(locale, "Welcome to GoodMorning", "欢迎来到 GoodMorning");
    let intro = tr_or(
        locale,
        "Let’s set up your desk together — your city, schedule rhythm, and how you’d like your personal secretary to write.",
        "让我们一起布置你的专属书桌——设定所在城市、作息节奏，以及你喜欢的私人秘书风格。",
    );
    let cta_label = tr_or(
        locale,
        "Start setup with your secretary",
        "与秘书开始初始化设置",
    );

    let mut hero = col().w_full().min_w(0.0).items_center().gap(16.0);

    let sz = if is_phone { 128.0 } else { 156.0 };
    if let Some(custom_scene) = state.active_custom_desk_image(theme.is_night) {
        let r = if theme.is_pixel() { 0.0 } else { 18.0 };
        hero = hero.child(
            el().key("init-desk-custom")
                .size(sz, sz)
                .radius(r)
                .clip_rounded(r)
                .child(assets::smooth_image_el(
                    custom_scene.pixels(),
                    SurfaceFit::Fit,
                )),
        );
    } else if !avatar_ready {
        hero = hero.child(el().key("init-desk-placeholder").size(sz, sz));
    } else if let Some(reg) = assets
        && let Some(desk_el) = reg.desk_scene_el(
            gm_ui::assets::DeskVariant::from_avatar(state.secretary_avatar()),
            theme.is_night,
            SurfaceFit::Fit,
            allow_web_apng,
        )
    {
        hero = hero.child(el().key("init-desk-scene").size(sz, sz).child(desk_el));
    }

    hero = hero
        .child(
            text(heading)
                .font(theme.font_display(ui_locale, if is_phone { 26.0 } else { 32.0 }))
                .color(theme.ink)
                .w_full()
                .wrap(),
        )
        .child(
            text(tr_or(
                locale,
                "A personal secretary just for you",
                "专属你的温暖私人秘书",
            ))
            .font(theme.font_subtitle(ui_locale))
            .color(theme.muted)
            .w_full()
            .wrap(),
        )
        .child(
            SpeechBubbleCard::new(theme)
                .key("init-speech-bubble")
                .pointer_x(if is_phone { 120.0 } else { 220.0 })
                .padding(18.0)
                .build(
                    text(intro)
                        .font(theme.font_commentary(ui_locale))
                        .color(theme.ink)
                        .w_full()
                        .wrap(),
                )
                .w_full()
                .min_w(0.0)
                .max_w(520.0),
        )
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .flex_wrap()
                .child(
                    TactileButton::new("init-start-btn", &cta_label, theme, ui_locale)
                        .kind(ButtonKind::Primary)
                        .reduced_motion(reduced_motion)
                        .build(|s: &mut GoodMorningAppState| {
                            s.start_initialize_chat();
                        }),
                )
                .child(
                    TactileButton::new(
                        "init-location-btn",
                        &tr_or(locale, "Set location first", "先设置城市与时区"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Secondary)
                    .reduced_motion(reduced_motion)
                    .build(|s: &mut GoodMorningAppState| {
                        s.open_location_from("init-location-btn")
                    }),
                ),
        );

    let card = SurfaceCard::new(theme)
        .key("initialize-welcome-card")
        .padding(if is_phone { 20.0 } else { 32.0 })
        .elevated(true)
        .build_with(hero)
        .w_full()
        .min_w(0.0)
        .max_w(640.0);

    col()
        .key("initialize-page")
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .items_center()
        .padding(if is_phone { 14.0 } else { 28.0 })
        .child(card)
}

// ---------------------------------------------------------------------------
// Global Maintenance (503) & Auth Required (401/403) Overlays
// ---------------------------------------------------------------------------

/// Secretary portrait beside the title of a blocking overlay.
fn overlay_title_row(
    state: &GoodMorningAppState,
    assets: Option<&AssetRegistry>,
    title: String,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let mut r = row().w_full().min_w(0.0).items_center().gap(14.0);
    if let Some(reg) = assets {
        r = r.child(
            PortraitAvatar::new(reg, state.secretary_avatar(), 56.0, theme)
                .custom_image(state.active_custom_avatar_profile())
                .ring(theme.line)
                .build()
                .shrink_by(0.0),
        );
    }
    r.child(
        text(title)
            .font(theme.font_heading(ui_locale, 20.0))
            .color(theme.ink)
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_maintenance_overlay(
    state: &GoodMorningAppState,
    assets: Option<&AssetRegistry>,
    maint: &MaintenanceOverlay,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
) -> El {
    let title = tr_or(
        locale,
        "GoodMorning is taking a short break",
        "GoodMorning 正在短暂休息",
    );
    let body = maint
        .message
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            tr_or(
                locale,
                "GoodMorning is momentarily unavailable while updates finish. Your saved records are safe.",
                "GoodMorning 正在完成更新，暂时无法访问，你的记录安全无虞。",
            )
        });

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(overlay_title_row(state, assets, title, theme, ui_locale));

    content = content.child(
        text(body)
            .w_full()
            .min_w(0.0)
            .font(theme.font_body())
            .color(theme.muted)
            .wrap(),
    );

    if let Some(secs) = maint.retry_after {
        let retry_str = match locale {
            Locale::En => format!("Try again in about {secs} seconds."),
            Locale::ZhCn => format!("大约 {secs} 秒后再试试。"),
        };
        content = content.child(
            text(retry_str)
                .font(theme.font_caption())
                .color(theme.accent_badge_ink),
        );
    }

    content = content.child(
        row()
            .w_full()
            .items_center()
            .gap(10.0)
            .child(
                TactileButton::new(
                    "maintenance-retry-btn",
                    &tr_or(locale, "Try again", "重新连接"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Primary)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.retry_from_maintenance()),
            )
            .child(
                TactileButton::new(
                    "maintenance-dismiss-btn",
                    &tr(locale, "Dismiss"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Secondary)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| {
                    s.maintenance = None;
                }),
            ),
    );

    let card = SurfaceCard::new(theme)
        .key("maintenance-overlay-card")
        .padding(22.0)
        .elevated(true)
        .accent_bar(theme.warning)
        .build_with(content)
        .role("alertdialog")
        .label(tr_or(locale, "Maintenance pause", "系统维护提示"))
        .modal(true, |_: &mut GoodMorningAppState| {})
        .w_full()
        .max_w(460.0);

    el().key("maintenance-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(theme.scrim)
        .center()
        .padding(16.0)
        .child(card)
}

fn render_auth_overlay(
    state: &GoodMorningAppState,
    assets: Option<&AssetRegistry>,
    auth: AuthPromptKind,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
) -> El {
    let (title, detail, cta_lbl, target_route) = match auth {
        AuthPromptKind::Unauthorized => (
            tr_or(
                locale,
                "Welcome back! Please sign in",
                "欢迎回来，请重新登录",
            ),
            tr_or(
                locale,
                "You were signed out after a while away. Sign in again to pick up where you left off.",
                "离开了一段时间，登录已过期。重新登录就能接着刚才的继续。",
            ),
            tr_or(locale, "Sign in", "前往登录"),
            "/login",
        ),
        AuthPromptKind::PasswordChangeRequired => (
            tr_or(locale, "Choose your own password", "设置你自己的密码"),
            tr_or(
                locale,
                "You signed in with a temporary password. You can finish reading what's on screen first, but anything new needs a password of your own.",
                "你现在用的是临时密码。可以先看完当前页面，不过要继续操作，需要先换成自己的密码。",
            ),
            tr_or(locale, "Change password", "修改密码"),
            "/change-password",
        ),
    };

    let mut actions = row().w_full().items_center().gap(10.0).child(
        TactileButton::new("auth-action-btn", &cta_lbl, theme, ui_locale)
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut GoodMorningAppState| {
                let _ = s.open_auth_route(target_route);
            }),
    );
    if auth != AuthPromptKind::Unauthorized {
        actions = actions.child(
            TactileButton::new(
                "auth-dismiss-btn",
                &tr_or(locale, "Later", "稍后"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Secondary)
            .reduced_motion(reduced_motion)
            .build(|s: &mut GoodMorningAppState| {
                s.auth_required = None;
            }),
        );
    }

    let content = col()
        .w_full()
        .gap(12.0)
        .child(overlay_title_row(
            state,
            assets,
            title.clone(),
            theme,
            ui_locale,
        ))
        .child(
            text(detail)
                .font(theme.font_body())
                .color(theme.muted)
                .wrap(),
        )
        .child(actions);

    let card = SurfaceCard::new(theme)
        .key("auth-overlay-card")
        .padding(22.0)
        .elevated(true)
        .accent_bar(theme.accent)
        .build_with(content)
        .role("alertdialog")
        .label(title)
        .modal(true, |_: &mut GoodMorningAppState| {})
        .w_full()
        .max_w(460.0);

    el().key("auth-overlay")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(theme.scrim)
        .center()
        .padding(16.0)
        .child(card)
}
