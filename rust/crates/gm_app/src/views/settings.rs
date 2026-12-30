//! 4-Tab Full Settings Modal (`Appearance · Notifications · Phones · Account`) (`gm_app::views::settings`).
//!
//! Renders inside a `DrawerSheet` (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss):
//! - Horizontal top tab bar showing only applicable tabs (`Appearance · Notifications · Phones · Account`
//!   in hosted mode; `Appearance · Account` in standalone web/desktop; `Appearance · Notifications · Account`
//!   in standalone Android),
//! - **Appearance:** Style (`Soft` / `Pixel`), 6 Day color scheme swatches, 6 Night color scheme
//!   swatches (with a single quiet `"Pixel themes"` label for Grass Block & Picnic), and Android
//!   Widget Theme when a linked phone `device_id` is available,
//! - **Notifications:** Push toggle, 4 event/briefing notification toggles, event lead time pills
//!   (`5m`–`60m`), morning/evening briefing reminder toggles + `HH:MM` time inputs, and the active
//!   `"Devices with notifications"` list with per-device `"Remove"` actions,
//! - **Phones:** `"Link a phone"` pairing code input (`ABCD-2345`) + `"Link phone"` action, and
//!   `"Linked phones"` list with `"Remove"` actions,
//! - **Account:** Clean rows for Language, Location, and Temperature unit (`°C`/`°F`),
//!   visual Secretary avatar portrait picker (`f1`, `f2`, `m1`, `m2`, plus `custom`) with `"Upload your own"`
//!   buttons (`Day scene`, `Night scene`, `Profile`), and hosted `Change password` / `Sign out` actions.

use gm_core::appearance::{Appearance, DayScheme, Locale, NightScheme, StyleKind};
use gm_core::format::TemperatureUnit;
use gm_core::secondary::{AvatarUploadVariant, PUSH_LEAD_OPTIONS, PushTarget, WidgetTheme};
use gm_ui::assets::{self, AssetRegistry, SecretaryAvatar};
use gm_ui::motion;
use gm_ui::theme::{FAMILY_SANS, Locale as UiLocale, SceneKind, StyleKind as UiStyleKind, Theme};
use gm_ui::widgets::{
    Badge, ButtonKind, DrawerSheet, HeroSkyEmblem, PortraitAvatar, SegmentOption, SegmentedControl,
    TactileButton, TactileSwitch, ThemedScrollPane, attach_flat_notched_frame,
    attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::tok::TextStyle;
use rune::{
    Color, Cursor, El, LineCap, Shape, SurfaceFit, canvas_with, col, el, row, spacer, text,
    text_input,
};

use crate::state::{GoodMorningAppState, SettingsTab};
use crate::{resolve_theme, to_ui_day_scheme, to_ui_night_scheme, tr_args, tr_or};

/// Room for the scrollbar. The scroll pane reaches this far into the sheet's own padding, so tabs
/// that fit without scrolling show no empty strip on their right.
const SCROLL_GUTTER: f32 = 14.0;

/// Renders the 4-tab Settings modal (`DrawerSheet`).
pub fn settings_modal(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_phone = viewport.0 < 560.0;
    let max_w = (viewport.0 - 24.0).clamp(280.0, 640.0);
    // Compute body max height from actual window height minus DrawerSheet chrome, header,
    // shell gap, and 40pt/44pt tab bar so short tabs never show a phantom scrollbar.
    let tabs = state.visible_settings_tabs();
    let extra_tab_rows = if is_phone {
        tabs.len().div_ceil(2).saturating_sub(1) as f32
    } else {
        0.0
    };
    let chrome_h = if is_phone { 188.0 } else { 176.0 }
        + extra_tab_rows * if theme.is_pixel() { 50.0 } else { 48.0 }
        + if theme.is_pixel() {
            theme.pixel_unit * 2.0 + 4.0
        } else {
            0.0
        };
    let body_max_h = (viewport.1 - chrome_h).max(160.0);

    let title = tr_or(locale, "Settings", "设置");
    let active_tab = if tabs.contains(&state.settings.active_tab) {
        state.settings.active_tab
    } else {
        SettingsTab::Appearance
    };

    let tab_bar = render_tab_bar(
        &tabs,
        active_tab,
        locale,
        ui_locale,
        theme,
        is_phone,
        reduced_motion,
    );

    let panel_w = max_w.min((viewport.0 - 32.0).max(240.0));
    let tab_body = match active_tab {
        SettingsTab::Appearance => render_appearance_tab(
            state,
            theme,
            locale,
            ui_locale,
            is_phone,
            panel_w,
            body_max_h,
            reduced_motion,
        ),
        SettingsTab::Notifications => {
            render_notifications_tab(state, theme, locale, ui_locale, is_phone, reduced_motion)
        }
        SettingsTab::Phones => {
            render_phones_tab(state, theme, locale, ui_locale, is_phone, reduced_motion)
        }
        SettingsTab::Account => render_account_tab(
            state,
            theme,
            assets,
            locale,
            ui_locale,
            is_phone,
            reduced_motion,
        ),
    };

    let tab_slot = {
        let mut slot = col()
            .key(format!("settings-tab-panel-{}", active_tab.key_suffix()))
            .w_full()
            .min_w(0.0);
        if !reduced_motion {
            slot = slot
                .animated_changes()
                .transition(motion::inline_reveal(reduced_motion))
                .transition_motion(rune::Anim::from(motion::ENTER_TWEEN), rune::Anim::INSTANT);
        }
        slot.child(tab_body.mount_whole().instant_changes())
    };

    let scroll = ThemedScrollPane::new("settings-modal-scroll", theme)
        .max_h(body_max_h)
        .edge_fade(28.0)
        .reduced_motion(reduced_motion)
        .build(tab_slot)
        .w(sheet_inner_width(panel_w, theme) + SCROLL_GUTTER);

    let sheet_body = col()
        .key("settings-modal-shell")
        .w_full()
        .shrink()
        .min_h(0.0)
        .min_w(0.0)
        .gap(12.0)
        .child(tab_bar)
        .child(scroll);

    DrawerSheet::new("settings-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
        .focus_return("top-settings-btn")
        .body_scrolls(false)
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.close_overlay(), sheet_body)
}

// ---------------------------------------------------------------------------
// Top Horizontal Tab Bar
// ---------------------------------------------------------------------------

/// Width inside the `DrawerSheet` padding (`18` each side, plus the frame in Pixel).
fn sheet_inner_width(panel_w: f32, theme: &Theme) -> f32 {
    let frame = if theme.is_pixel() {
        theme.pixel_unit * 2.0
    } else {
        0.0
    };
    panel_w - 36.0 - frame
}

fn tab_label(tab: SettingsTab, locale: Locale) -> String {
    match tab {
        SettingsTab::Appearance => tr_or(locale, "Appearance", "外观"),
        SettingsTab::Notifications => tr_or(locale, "Notifications", "通知"),
        SettingsTab::Phones => tr_or(locale, "Phones", "手机"),
        SettingsTab::Account => tr_or(locale, "Account", "账号"),
    }
}

fn render_tab_bar(
    tabs: &[SettingsTab],
    active: SettingsTab,
    locale: Locale,
    ui_locale: UiLocale,
    theme: &Theme,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    // Phones stack the tabs two per row so every destination stays readable without scrolling.
    let gap = if theme.is_pixel() { 6.0 } else { 4.0 };
    let mut cells = Vec::with_capacity(tabs.len());

    for &tab in tabs {
        let selected = tab == active;
        let label = tab_label(tab, locale);
        let key = format!("settings-tab-{}", tab.key_suffix());
        let font = theme.font_button(ui_locale, true);

        let mut btn = el()
            .key(key)
            .role("tab")
            .label(label.clone())
            .a11y_selected(selected)
            .focusable(true)
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .min_h(if is_phone { 44.0 } else { 40.0 })
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.96)
            .focus_ring(2.0, 1.0, theme.focus_ring);

        if reduced_motion {
            btn = btn
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            btn = btn
                .animated_changes()
                .motion(motion::SWITCH)
                .hover_scale(1.015)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        let styled = match (theme.style, selected) {
            (UiStyleKind::Soft, true) => btn
                .px(if is_phone { 6.5 } else { 10.0 })
                .py(6.0)
                .fill(theme.surface_elevated)
                .border(1.0, theme.line)
                .radius(9.0)
                .box_shadow(theme.button_shadow(false)),
            (UiStyleKind::Soft, false) => btn
                .px(if is_phone { 6.5 } else { 10.0 })
                .py(6.0)
                .radius(9.0),
            (UiStyleKind::Pixel, true) => attach_notched_frame(
                btn.px(if is_phone { 7.0 } else { 6.0 } + theme.pixel_unit)
                    .py(5.0 + theme.pixel_unit),
                theme.accent_wash,
                theme.accent_high,
                theme.accent_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                false,
            ),
            (UiStyleKind::Pixel, false) => attach_flat_notched_frame(
                btn.px(if is_phone { 7.0 } else { 6.0 } + theme.pixel_unit)
                    .py(5.0 + theme.pixel_unit),
                theme.field,
                theme.outline,
                theme.pixel_unit,
            ),
        };

        let item = styled
            .on_press(move |s: &mut GoodMorningAppState| s.select_settings_tab(tab))
            .on_a11y_action(
                move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        s.select_settings_tab(tab);
                        true
                    } else {
                        false
                    }
                },
            )
            .child(text(label).font(font).color(if selected {
                theme.accent_badge_ink
            } else {
                theme.muted
            }));
        cells.push(item);
    }

    let per_row = if is_phone { 2 } else { cells.len().max(1) };
    let mut bar = col()
        .key("settings-tab-bar")
        .role("tablist")
        .label(tr_or(locale, "Settings sections", "设置分组"))
        .w_full()
        .min_w(0.0)
        .gap(gap);
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        bar = bar.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(gap)
                .children(cells.by_ref().take(per_row)),
        );
    }

    let frame = el().key("settings-tab-frame").w_full().min_w(0.0);
    if theme.is_pixel() {
        frame.child(bar)
    } else {
        frame
            .padding(3.0)
            .fill(theme.field)
            .border(1.0, theme.line)
            .radius(12.0)
            .child(bar)
    }
}

// ---------------------------------------------------------------------------
// Tab 1 — Appearance (`Style`, 6 Day thumbnails, 6 Night thumbnails, Android Widget Theme)
// ---------------------------------------------------------------------------

/// Trims the 16:10 thumbnails slightly when that lets the next part of the Appearance tab (a second
/// row of night schemes, or else the night heading) show above the fold, so the list never looks
/// finished at the bottom edge.
fn appearance_thumb_h(ideal: f32, body_h: f32, cols: usize, row_gap: f32, pixel: bool) -> f32 {
    /// Space the next part needs to be readable above the bottom fade.
    const PEEK: f32 = 48.0;
    let heading_h = if pixel { 27.0 } else { 24.5 };
    let label_h = if pixel { 38.0 } else { 33.0 };
    let day_rows = DayScheme::ALL.len().div_ceil(cols) as f32;
    // Everything above the night heading: the style row, the day rows and two section gaps.
    let rows = 1.0 + day_rows;
    let above_night = 2.0 * (heading_h + 18.0) + rows * label_h + (day_rows - 1.0) * row_gap;
    let above_second_night_row = above_night + heading_h + label_h + row_gap;
    let second_row = (body_h - PEEK - above_second_night_row) / (rows + 1.0);
    let heading = (body_h - PEEK - above_night) / rows;
    for (fitted, least) in [(second_row, 0.84), (heading, 0.7)] {
        if fitted >= ideal * least {
            return fitted.min(ideal).floor();
        }
    }
    ideal
}

#[allow(clippy::too_many_arguments)]
fn render_appearance_tab(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_phone: bool,
    panel_w: f32,
    body_h: f32,
    reduced_motion: bool,
) -> El {
    let app = state.appearance;
    let cols = if is_phone { 2 } else { 3 };
    let col_gap = if is_phone { 8.0 } else { 10.0 };
    // Divide the sheet's inner width by the column count and subtract the swatch's inner padding
    // (`4` each side) to derive the exact 16:10 thumbnail height from the rendered card width.
    let content_w = sheet_inner_width(panel_w, theme).max(200.0);
    let card_outer_w = (content_w - col_gap * (cols as f32 - 1.0)) / cols as f32;
    let thumb_w = (card_outer_w - 8.0).max(80.0);
    let thumb_h = appearance_thumb_h(
        (thumb_w * 10.0 / 16.0).round(),
        body_h,
        cols,
        col_gap,
        theme.is_pixel(),
    );

    let mut content = col()
        .key("settings-tab-body-appearance")
        .w_full()
        .min_w(0.0)
        .pr(SCROLL_GUTTER)
        .pb(2.0)
        .gap(18.0);

    // 1. Style visual mini-page preview cards (`Soft` / `Pixel`, drawn in active theme colors!)
    content = content.child(
        col()
            .key("settings-style-section")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(section_heading(
                &tr_or(locale, "Style", "样式"),
                theme,
                ui_locale,
            ))
            .child(render_style_preview_section(
                app,
                theme,
                locale,
                ui_locale,
                is_phone,
                col_gap,
                thumb_h,
                reduced_motion,
            )),
    );

    // 2. Day color scheme (6 visual 16:10 mini-page preview thumbnails)
    content = content.child(
        col()
            .key("settings-day-schemes")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(section_heading(
                &tr_or(locale, "Day color scheme", "日间配色"),
                theme,
                ui_locale,
            ))
            .child(render_day_scheme_section(
                app,
                locale,
                theme,
                ui_locale,
                cols,
                col_gap,
                thumb_h,
                reduced_motion,
            )),
    );

    // 3. Night color scheme (6 visual 16:10 mini-page preview thumbnails)
    content = content.child(
        col()
            .key("settings-night-schemes")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(section_heading(
                &tr_or(locale, "Night color scheme", "夜间配色"),
                theme,
                ui_locale,
            ))
            .child(render_night_scheme_section(
                app,
                locale,
                theme,
                ui_locale,
                cols,
                col_gap,
                thumb_h,
                reduced_motion,
            )),
    );

    if let Some((msg, is_err)) = state.settings.appearance_feedback.as_ref() {
        content = content.child(feedback_text(
            "settings-appearance-feedback",
            msg,
            *is_err,
            theme,
        ));
    }

    // 4. Android Widget Theme (shown strictly when this phone's `device_id` is in `app_links`)
    if state.active_linked_phone().is_some() {
        content = content.child(render_widget_theme_section(
            state,
            theme,
            locale,
            ui_locale,
            reduced_motion,
        ));
    }

    content
}

#[allow(clippy::too_many_arguments)]
fn render_style_preview_section(
    current: Appearance,
    host_theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_phone: bool,
    col_gap: f32,
    thumb_h: f32,
    reduced_motion: bool,
) -> El {
    let soft_preview = resolve_theme(
        Appearance::new(StyleKind::Soft, current.day, current.night),
        host_theme.is_night,
    );
    let pixel_preview = resolve_theme(
        Appearance::new(StyleKind::Pixel, current.day, current.night),
        host_theme.is_night,
    );

    let soft_lbl = tr_or(locale, "Soft", "柔和");
    let pixel_lbl = tr_or(locale, "Pixel", "像素");

    let mut strip = row()
        .key("settings-style-control")
        .role("radiogroup")
        .label(tr_or(locale, "Style", "样式"))
        .w_full()
        .min_w(0.0)
        .gap(col_gap)
        .child(render_mini_page_swatch(
            "settings-style-control-0",
            &soft_lbl,
            None,
            &soft_preview,
            false,
            current.style == StyleKind::Soft,
            host_theme,
            ui_locale,
            thumb_h,
            reduced_motion,
            |s: &mut GoodMorningAppState| {
                let mut next = s.appearance;
                next.style = StyleKind::Soft;
                s.set_appearance(next, true);
            },
        ))
        .child(render_mini_page_swatch(
            "settings-style-control-1",
            &pixel_lbl,
            None,
            &pixel_preview,
            true,
            current.style == StyleKind::Pixel,
            host_theme,
            ui_locale,
            thumb_h,
            reduced_motion,
            |s: &mut GoodMorningAppState| {
                let mut next = s.appearance;
                next.style = StyleKind::Pixel;
                s.set_appearance(next, true);
            },
        ));
    // Match the 3-column grid width of Day/Night thumbnails on desktop so Style cards keep exact
    // 16:10 proportions instead of stretching into wide horizontal strips.
    if !is_phone {
        strip = strip.child(el().a11y_hidden().grow(1.0).min_w(0.0));
    }
    strip
}

#[allow(clippy::too_many_arguments)]
fn render_day_scheme_section(
    current: Appearance,
    locale: Locale,
    theme: &Theme,
    ui_locale: UiLocale,
    cols: usize,
    col_gap: f32,
    thumb_h: f32,
    reduced_motion: bool,
) -> El {
    let all = [
        (DayScheme::Classic, false),
        (DayScheme::Warm, false),
        (DayScheme::MorningSky, false),
        (DayScheme::FirstLight, false),
        (DayScheme::GrassBlock, true),
        (DayScheme::Picnic, true),
    ];

    let pixel_tag = tr_or(locale, "Pixel", "像素");
    let mut wrap = col().w_full().min_w(0.0).gap(10.0);

    for chunk in all.chunks(cols) {
        let mut r = row().w_full().min_w(0.0).gap(col_gap);
        for &(scheme, is_pixel_scene) in chunk {
            let preview_style = if is_pixel_scene {
                StyleKind::Pixel
            } else {
                current.style
            };
            let preview_theme =
                resolve_theme(Appearance::new(preview_style, scheme, current.night), false);
            let label = to_ui_day_scheme(scheme).label(ui_locale);
            let tag = is_pixel_scene.then_some(pixel_tag.as_str());
            r = r.child(render_mini_page_swatch(
                &format!("swatch-day-{}", scheme.as_str()),
                label,
                tag,
                &preview_theme,
                preview_style == StyleKind::Pixel,
                current.day == scheme,
                theme,
                ui_locale,
                thumb_h,
                reduced_motion,
                move |s: &mut GoodMorningAppState| {
                    let mut next = s.appearance;
                    next.day = scheme;
                    s.set_appearance(next, true);
                },
            ));
        }
        wrap = wrap.child(r);
    }

    wrap
}

#[allow(clippy::too_many_arguments)]
fn render_night_scheme_section(
    current: Appearance,
    locale: Locale,
    theme: &Theme,
    ui_locale: UiLocale,
    cols: usize,
    col_gap: f32,
    thumb_h: f32,
    reduced_motion: bool,
) -> El {
    let all = [
        (NightScheme::Classic, false),
        (NightScheme::Starry, false),
        (NightScheme::CityLights, false),
        (NightScheme::MidnightViolet, false),
        (NightScheme::GrassBlock, true),
        (NightScheme::Picnic, true),
    ];

    let pixel_tag = tr_or(locale, "Pixel", "像素");
    let mut wrap = col().w_full().min_w(0.0).gap(10.0);

    for chunk in all.chunks(cols) {
        let mut r = row().w_full().min_w(0.0).gap(col_gap);
        for &(scheme, is_pixel_scene) in chunk {
            let preview_style = if is_pixel_scene {
                StyleKind::Pixel
            } else {
                current.style
            };
            let preview_theme =
                resolve_theme(Appearance::new(preview_style, current.day, scheme), true);
            let label = to_ui_night_scheme(scheme).label(ui_locale);
            let tag = is_pixel_scene.then_some(pixel_tag.as_str());
            r = r.child(render_mini_page_swatch(
                &format!("swatch-night-{}", scheme.as_str()),
                label,
                tag,
                &preview_theme,
                preview_style == StyleKind::Pixel,
                current.night == scheme,
                theme,
                ui_locale,
                thumb_h,
                reduced_motion,
                move |s: &mut GoodMorningAppState| {
                    let mut next = s.appearance;
                    next.night = scheme;
                    s.set_appearance(next, true);
                },
            ));
        }
        wrap = wrap.child(r);
    }

    wrap
}

/// Renders a 16:10 visual mini-page preview thumbnail matching `assets/web/color-schemes.css:256-297`:
/// real miniature scenery + top header bar (wordmark + accent pill) + 2 headline lines + subtitle
/// speech bubble + bottom section card, plus crisp top-left active check badge.
#[allow(clippy::too_many_arguments)]
fn render_mini_page_swatch(
    key: &str,
    label: &str,
    sub_tag: Option<&str>,
    swatch_theme: &Theme,
    pixel_preview: bool,
    active: bool,
    host_theme: &Theme,
    ui_locale: UiLocale,
    thumb_h: f32,
    reduced_motion: bool,
    on_pick: impl Fn(&mut GoodMorningAppState) + Clone + 'static,
) -> El {
    let mini_radius = if pixel_preview || host_theme.is_pixel() {
        0.0
    } else {
        8.0
    };
    let border_w = if active { 2.5 } else { 1.0 };
    let border_c = if active {
        host_theme.accent
    } else {
        swatch_theme.line
    };

    let mut preview_box = el()
        .a11y_hidden()
        .w_full()
        .h(thumb_h)
        .fill(swatch_theme.canvas)
        .border(border_w, border_c)
        .radius(mini_radius)
        .clip_rounded(mini_radius)
        .child(mini_page_preview_canvas(swatch_theme, pixel_preview))
        .child(
            // The same pixel sun or moon as the briefing's hero.
            el().a11y_hidden()
                .pin(None, Some(thumb_h * 0.22), Some(4.0), None)
                .child(
                    HeroSkyEmblem::new(swatch_theme, swatch_theme.is_night)
                        .size(thumb_h * 0.64, thumb_h * 0.46)
                        .build(),
                ),
        );

    if active {
        let badge_r = if host_theme.is_pixel() { 0.0 } else { 999.0 };
        preview_box = preview_box.child(
            el().key("swatch-active-check")
                .a11y_hidden()
                .pin(None, None, Some(5.0), Some(5.0))
                .size(18.0, 18.0)
                .center()
                .fill(host_theme.accent)
                .border(1.5, host_theme.surface_elevated)
                .radius(badge_r)
                .child(settings_check_icon(
                    host_theme.accent_ink,
                    host_theme.is_pixel(),
                )),
        );
    }

    let label_font = if host_theme.is_pixel() {
        host_theme.font_label(ui_locale)
    } else {
        TextStyle::new(13.5, if active { 600.0 } else { 500.0 }).family(FAMILY_SANS)
    };
    let mut lbl_row = row().w_full().min_w(0.0).items_center().gap(4.0).child(
        text(label)
            .font(label_font)
            .color(if active {
                host_theme.ink
            } else {
                host_theme.muted
            })
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
    );
    if let Some(tag) = sub_tag {
        lbl_row = lbl_row.child(
            Badge::new(tag, host_theme, ui_locale)
                .build()
                .shrink_by(0.0),
        );
    }

    let inner = col()
        .w_full()
        .min_w(0.0)
        .gap(5.0)
        .child(preview_box)
        .child(lbl_row);

    let mut base = el()
        .key(key)
        .role("radio")
        .label(label.to_string())
        .checked(active)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .padding(4.0)
        .radius(if host_theme.is_pixel() { 0.0 } else { 10.0 })
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.96)
        .focus_ring(2.0, 2.0, host_theme.focus_ring);

    if active {
        base = base.fill(host_theme.accent_wash.alpha(0.55));
    }
    if reduced_motion {
        base = base
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        base = base
            .hover_scale(1.02)
            .hover_motion(motion::HOVER_SPRING, motion::HOVER_SPRING)
            .press_offset(0.0, 1.5)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let cb_press = on_pick.clone();
    base.on_press(move |s: &mut GoodMorningAppState| cb_press(s))
        .on_a11y_action(
            move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                if action == A11yAction::Click {
                    on_pick(s);
                    true
                } else {
                    false
                }
            },
        )
        .child(inner)
}

fn render_widget_theme_section(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
) -> El {
    let rows: [[(WidgetTheme, String); 2]; 2] = [
        [
            (WidgetTheme::Day, tr_or(locale, "Day", "日间")),
            (WidgetTheme::Night, tr_or(locale, "Night", "夜间")),
        ],
        [
            (
                WidgetTheme::Clock,
                tr_or(locale, "Follow system clock", "跟随系统时间"),
            ),
            (
                WidgetTheme::Phone,
                tr_or(locale, "Follow system theme", "跟随系统主题"),
            ),
        ],
    ];

    let mut section = col()
        .key("settings-widget-theme-section")
        .role("radiogroup")
        .label(tr_or(locale, "Android widget theme", "小组件主题"))
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(section_heading(
            &tr_or(locale, "Android widget theme", "小组件主题"),
            theme,
            ui_locale,
        ));

    let mut grid = col().w_full().min_w(0.0).gap(8.0);
    for pair in rows {
        let mut r = row().w_full().min_w(0.0).gap(8.0);
        for (wt, lbl) in pair {
            let selected = state.settings.widget_theme == wt;
            let key = format!("settings-widget-theme-{}", wt.as_str());
            let mut btn = el()
                .key(key)
                .role("radio")
                .label(lbl.clone())
                .checked(selected)
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .min_h(42.0)
                .px(12.0)
                .py(8.0)
                .center()
                .hit()
                .cursor(Cursor::Pointer)
                .hover_brightness(1.04)
                .press_brightness(0.95)
                .focus_ring(2.0, 1.0, theme.focus_ring);
            if reduced_motion {
                btn = btn
                    .instant_changes()
                    .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                    .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
            } else {
                btn = btn
                    .hover_scale(1.015)
                    .hover_motion(motion::HOVER_SPRING, motion::HOVER_SPRING)
                    .press_offset(0.0, 1.0)
                    .press_motion(motion::PRESS_DOWN, motion::SNAP);
            }

            let styled = match (theme.style, selected) {
                (UiStyleKind::Soft, true) => btn
                    .fill(theme.accent_wash)
                    .border(1.5, theme.accent)
                    .radius(10.0),
                (UiStyleKind::Soft, false) => {
                    btn.fill(theme.field).border(1.0, theme.line).radius(10.0)
                }
                (UiStyleKind::Pixel, true) => attach_notched_frame(
                    btn,
                    theme.accent_wash,
                    theme.accent_high,
                    theme.accent_low,
                    theme.outline,
                    theme.drop_shadow,
                    theme.pixel_unit,
                    false,
                ),
                (UiStyleKind::Pixel, false) => {
                    attach_flat_notched_frame(btn, theme.field, theme.outline, theme.pixel_unit)
                }
            };

            let chip_font = if theme.is_pixel() {
                theme.font_label(ui_locale)
            } else {
                TextStyle::new(13.5, if selected { 600.0 } else { 500.0 }).family(FAMILY_SANS)
            };
            let mut chip_content = row().min_w(0.0).items_center().gap(6.0).child(
                text(lbl)
                    .shrink()
                    .min_w(0.0)
                    .font(chip_font)
                    .color(if selected {
                        theme.accent_badge_ink
                    } else {
                        theme.ink
                    })
                    .wrap(),
            );
            if selected {
                chip_content =
                    chip_content.child(settings_check_icon(theme.accent, theme.is_pixel()));
            }

            r = r.child(
                styled
                    .on_press(move |s: &mut GoodMorningAppState| s.select_widget_theme(wt))
                    .on_a11y_action(
                        move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                            if action == A11yAction::Click {
                                s.select_widget_theme(wt);
                                true
                            } else {
                                false
                            }
                        },
                    )
                    .child(chip_content),
            );
        }
        grid = grid.child(r);
    }

    section = section.child(grid);

    if let Some((msg, is_err)) = state.settings.widget_theme_feedback.as_ref() {
        section = section.child(feedback_text(
            "settings-widget-theme-feedback",
            msg,
            *is_err,
            theme,
        ));
    }

    section
}

// ---------------------------------------------------------------------------
// Tab 2 — Notifications (Push toggle, Preferences, Lead time, Briefing reminders, Devices)
// ---------------------------------------------------------------------------

fn render_notifications_tab(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let mut content = col()
        .key("settings-tab-body-notifications")
        .w_full()
        .min_w(0.0)
        .pr(SCROLL_GUTTER)
        .pb(2.0)
        .gap(12.0);

    // 1. Primary Push Notifications toggle row
    let push_row = settings_group_box(
        "settings-push-group",
        theme,
        row()
            .key("settings-push-row")
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(10.0)
            .py(2.0)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(tr_or(locale, "Push notifications", "推送通知"))
                            .font(theme.font_body_strong())
                            .color(theme.ink),
                    )
                    .child(
                        text(tr_or(
                            locale,
                            "When briefings or replies are ready",
                            "简报或回复准备好时提醒",
                        ))
                        .w_full()
                        .min_w(0.0)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .wrap(),
                    ),
            )
            .child(
                TactileSwitch::new(
                    "settings-push-switch",
                    &tr_or(locale, "Push notifications", "推送通知"),
                    state.settings.push_enabled,
                    theme,
                )
                .mobile_touch(is_phone)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.toggle_push_notifications()),
            ),
    );
    content = content.child(push_row);

    if let Some((msg, is_err)) = state.settings.push_feedback.as_ref() {
        content = content.child(feedback_text("settings-push-feedback", msg, *is_err, theme));
    }

    // 2. Detailed per-device / per-link notification preferences strictly when matched
    let active_target = state.current_push_target();
    if active_target.is_some() {
        let prefs = &state.settings.push_settings;
        let disabled = state.settings.push_settings_pending;

        let toggle_rows: [(&'static str, String, bool); 4] = [
            (
                "briefing",
                tr_or(locale, "Briefing ready", "简报准备好了"),
                prefs.briefing,
            ),
            (
                "waiting",
                {
                    let sec_name = state
                        .bootstrap
                        .as_ref()
                        .and_then(|b| b.secretary.name.as_deref())
                        .map(str::trim)
                        .filter(|n| !n.is_empty());
                    match (sec_name, locale) {
                        (Some(n), Locale::En) => format!("{n} has a question"),
                        (Some(n), Locale::ZhCn) => format!("{n} 有个问题等你回复"),
                        (None, Locale::En) => "Your secretary needs an answer".to_string(),
                        (None, Locale::ZhCn) => "秘书等我的回答".to_string(),
                    }
                },
                prefs.waiting,
            ),
            (
                "chat",
                tr_or(locale, "A chat reply is ready", "对话回复写好了"),
                prefs.chat,
            ),
            (
                "events",
                tr_or(locale, "Event starting soon", "日程快要开始了"),
                prefs.events,
            ),
        ];

        let mut kinds_col = col()
            .key("settings-notify-kinds")
            .w_full()
            .min_w(0.0)
            .child(section_heading(
                &tr_or(locale, "Notify me when", "什么时候通知我"),
                theme,
                ui_locale,
            ));

        for (kind_key, lbl, checked) in toggle_rows {
            let r = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .py(8.0)
                .child(
                    text(lbl.clone())
                        .font(theme.font_body())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    TactileSwitch::new(
                        &format!("settings-notify-{kind_key}"),
                        &lbl,
                        checked,
                        theme,
                    )
                    .mobile_touch(is_phone)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut GoodMorningAppState| {
                        if !disabled {
                            s.toggle_push_kind(kind_key);
                        }
                    }),
                );
            kinds_col = kinds_col.child(r);
        }
        let kinds_group = settings_group_box("settings-notify-kinds-group", theme, kinds_col);

        // Event reminder lead time pills (5m · 10m · 15m · 30m · 60m)
        let mut lead_row = row().w_full().min_w(0.0).gap(6.0);
        for minutes in PUSH_LEAD_OPTIONS {
            let selected = prefs.lead == minutes;
            let (pill_lbl, pill_a11y) = if locale == Locale::ZhCn {
                (format!("{minutes} 分"), format!("{minutes} 分钟"))
            } else {
                (format!("{minutes}m"), format!("{minutes} minutes"))
            };
            let mut pill = el()
                .key(format!("settings-notify-lead-{minutes}"))
                .role("radio")
                .label(pill_a11y)
                .checked(selected)
                .focusable(!disabled)
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .min_h(if is_phone { 40.0 } else { 34.0 })
                .py(6.0)
                .center()
                .hit()
                .cursor(if disabled {
                    Cursor::Default
                } else {
                    Cursor::Pointer
                })
                .focus_ring(2.0, 1.0, theme.focus_ring);
            if reduced_motion {
                pill = pill.instant_changes();
            }
            let styled = match (theme.style, selected) {
                (UiStyleKind::Soft, true) => pill
                    .fill(theme.accent_wash)
                    .border(1.5, theme.accent)
                    .radius(999.0),
                (UiStyleKind::Soft, false) => {
                    pill.fill(theme.field).border(1.0, theme.line).radius(999.0)
                }
                (UiStyleKind::Pixel, true) => attach_notched_frame(
                    pill,
                    theme.accent_wash,
                    theme.accent_high,
                    theme.accent_low,
                    theme.outline,
                    theme.drop_shadow,
                    theme.pixel_unit,
                    false,
                ),
                (UiStyleKind::Pixel, false) => {
                    attach_flat_notched_frame(pill, theme.field, theme.outline, theme.pixel_unit)
                }
            };
            let item = styled
                .on_press(move |s: &mut GoodMorningAppState| {
                    if !disabled {
                        s.set_push_lead(minutes);
                    }
                })
                .on_a11y_action(
                    move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                        if !disabled && action == A11yAction::Click {
                            s.set_push_lead(minutes);
                            true
                        } else {
                            false
                        }
                    },
                )
                .child(
                    text(pill_lbl)
                        .font(theme.font_badge(ui_locale))
                        .color(if selected {
                            theme.accent_badge_ink
                        } else {
                            theme.ink
                        }),
                );
            lead_row = lead_row.child(item);
        }

        let lead_section = settings_group_box(
            "settings-notify-lead-section",
            theme,
            col()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(
                    text(tr_or(locale, "Remind before events", "日程开始前提醒"))
                        .font(theme.font_body_strong())
                        .color(theme.ink),
                )
                .child(lead_row),
        );

        // Morning & Evening briefing reminder toggles + HH:MM time inputs
        let gm_row = render_briefing_reminder_row(
            "gm",
            &tr_or(locale, "Morning briefing", "早报提醒"),
            prefs.gm,
            &state.settings.gm_time_edit,
            disabled,
            is_phone,
            theme,
            reduced_motion,
            |s| Some(&mut s.settings.gm_time_edit),
        );
        let gn_row = render_briefing_reminder_row(
            "gn",
            &tr_or(locale, "Evening briefing", "晚报提醒"),
            prefs.gn,
            &state.settings.gn_time_edit,
            disabled,
            is_phone,
            theme,
            reduced_motion,
            |s| Some(&mut s.settings.gn_time_edit),
        );

        let times_dirty = state.settings.has_unsaved_reminder_times();
        let save_times_lbl = if state.settings.push_settings_pending {
            tr_or(locale, "Saving…", "正在保存…")
        } else {
            tr_or(locale, "Save reminder times", "保存提醒时间")
        };

        let save_times_btn = TactileButton::new(
            "settings-notify-save-times",
            &save_times_lbl,
            theme,
            ui_locale,
        )
        .kind(if times_dirty {
            ButtonKind::Primary
        } else {
            ButtonKind::Secondary
        })
        .enabled(!disabled)
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.save_push_reminder_times());

        let reminder_note = text(tr_or(
            locale,
            "I'll only nudge you if your briefing isn't ready.",
            "只有简报还没准备好时我才会提醒你。",
        ))
        .font(theme.font_caption())
        .color(theme.muted)
        .w_full()
        .min_w(0.0)
        .wrap();

        let reminder_footer = if is_phone {
            col()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(reminder_note)
                .child(row().w_full().child(spacer()).child(save_times_btn))
        } else {
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(col().grow(1.0).min_w(0.0).child(reminder_note))
                .child(save_times_btn)
        };

        let mut reminders_col = col()
            .key("settings-notify-reminders")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(section_heading(
                &tr_or(locale, "Briefing reminders", "简报提醒"),
                theme,
                ui_locale,
            ))
            .child(gm_row)
            .child(gn_row)
            .child(reminder_footer);

        if let Some((msg, is_err)) = state.settings.push_settings_feedback.as_ref() {
            reminders_col = reminders_col.child(feedback_text(
                "settings-push-settings-feedback",
                msg,
                *is_err,
                theme,
            ));
        }

        let reminders_group =
            settings_group_box("settings-notify-reminders-group", theme, reminders_col);

        content = content
            .child(kinds_group)
            .child(lead_section)
            .child(reminders_group);
    } else if state.is_hosted() {
        let hint = if state.settings.push_enabled {
            tr_or(
                locale,
                "Notifications are on! Link this device in Phones or enable browser permission to pick what you hear about.",
                "通知已开启！在“手机”页关联此设备或允许浏览器通知后，即可选择提醒项与时间。",
            )
        } else {
            tr_or(
                locale,
                "Turn on notifications above (or link this device in Phones) to choose what you hear about.",
                "在上方开启通知（或在“手机”页关联此设备）后，即可自定义提醒项与时间。",
            )
        };
        content = content.child(
            text(hint)
                .w_full()
                .min_w(0.0)
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    // 3. Devices with notifications list
    let active_devices = collect_notifying_devices(state);
    if !active_devices.is_empty() {
        let current_id = active_target.as_ref().map(|t| t.id().to_string());
        let mut dev_col = col()
            .key("settings-push-devices-section")
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .child(section_heading(
                &tr_or(locale, "Devices with notifications", "已开启通知的设备"),
                theme,
                ui_locale,
            ));

        for (target, label, created) in active_devices {
            let is_mine = current_id.as_deref() == Some(target.id());
            let display_name = if is_mine {
                tr_args(locale, "{name} (this device)", &[("name", &label)])
            } else {
                label
            };
            let subtitle = created.map(|ts| {
                let date_str = format_unix_date(ts, locale);
                tr_args(locale, "Added {date}", &[("date", &date_str)])
            });
            let removing = state.settings.removing_push_id.as_deref() == Some(target.id());
            let target_id = target.id().to_string();
            let target_for_cb = target.clone();

            let mut info = col().grow(1.0).min_w(0.0).gap(2.0).child(
                text(display_name)
                    .font(theme.font_body())
                    .color(theme.ink)
                    .wrap(),
            );
            if let Some(sub) = subtitle {
                info = info.child(text(sub).font(theme.font_caption()).color(theme.muted));
            }

            let r = row()
                .key(format!("settings-push-device-{target_id}"))
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .py(8.0)
                .child(info)
                .child(
                    TactileButton::new(
                        &format!("settings-push-remove-{target_id}"),
                        &tr_or(locale, "Turn off", "关闭"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Secondary)
                    .enabled(!removing)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut GoodMorningAppState| {
                        s.remove_push_device(target_for_cb.clone());
                    }),
                );
            dev_col = dev_col.child(r);
        }

        if let Some((msg, is_err)) = state.settings.push_devices_feedback.as_ref() {
            dev_col = dev_col.child(feedback_text(
                "settings-push-devices-feedback",
                msg,
                *is_err,
                theme,
            ));
        }

        content = content.child(settings_group_box(
            "settings-push-devices-group",
            theme,
            dev_col,
        ));
    }

    content
}

#[allow(clippy::too_many_arguments)]
fn render_briefing_reminder_row(
    kind: &'static str,
    label: &str,
    enabled: bool,
    time_edit: &rune::TextEdit,
    disabled: bool,
    is_phone: bool,
    theme: &Theme,
    reduced_motion: bool,
    edit_accessor: fn(&mut GoodMorningAppState) -> Option<&mut rune::TextEdit>,
) -> El {
    let time_disabled = disabled || !enabled;
    let raw_input = text_input(time_edit, theme.font_body())
        .key(format!("settings-notify-{kind}-time"))
        .label(format!("{label} HH:MM"))
        .placeholder("07:00", theme.placeholder)
        .color(if time_disabled {
            theme.muted
        } else {
            theme.ink
        })
        .no_focus_ring()
        .single_line()
        .w_full()
        .on_edit_opt(move |s: &mut GoodMorningAppState| {
            if time_disabled {
                None
            } else {
                edit_accessor(s)
            }
        })
        .on_submit(|s: &mut GoodMorningAppState, _| s.save_push_reminder_times());

    let time_box = themed_input_frame(raw_input, theme, if is_phone { 76.0 } else { 84.0 });

    row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .py(4.0)
        .child(
            text(label)
                .font(theme.font_body())
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(time_box)
        .child(
            TactileSwitch::new(&format!("settings-notify-{kind}"), label, enabled, theme)
                .mobile_touch(is_phone)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut GoodMorningAppState| {
                    if !disabled {
                        s.toggle_push_kind(kind);
                    }
                }),
        )
}

fn collect_notifying_devices(
    state: &GoodMorningAppState,
) -> Vec<(PushTarget, String, Option<f64>)> {
    let mut items = Vec::new();
    for dev in &state.settings.push_devices {
        items.push((
            PushTarget::Device(dev.id.clone()),
            if dev.label.trim().is_empty() {
                "Browser".to_string()
            } else {
                dev.label.clone()
            },
            dev.created,
        ));
    }
    for link in &state.settings.app_links {
        if link.notifies && link.settings.any_enabled() {
            items.push((
                PushTarget::Link(link.id.clone()),
                if link.label.trim().is_empty() {
                    "Android phone".to_string()
                } else {
                    link.label.clone()
                },
                link.created,
            ));
        }
    }
    items
}

// ---------------------------------------------------------------------------
// Tab 3 — Phones (`Link a phone` + `Linked phones`)
// ---------------------------------------------------------------------------

fn render_phones_tab(
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let mut content = col()
        .key("settings-tab-body-phones")
        .w_full()
        .min_w(0.0)
        .pr(SCROLL_GUTTER)
        .pb(2.0)
        .gap(12.0);

    // 1. Link a phone
    let raw_code = text_input(&state.settings.phone_code_edit, theme.font_body())
        .key("settings-phone-code-input")
        .label(tr_or(locale, "Code from the app", "应用显示的代码"))
        .placeholder("ABCD-2345", theme.placeholder)
        .color(if state.settings.link_phone_pending {
            theme.muted
        } else {
            theme.ink
        })
        .no_focus_ring()
        .single_line()
        .w_full()
        .on_edit_opt(|s: &mut GoodMorningAppState| {
            if s.settings.link_phone_pending {
                None
            } else {
                Some(&mut s.settings.phone_code_edit)
            }
        })
        .on_submit(|s: &mut GoodMorningAppState, _| s.submit_link_phone());

    let code_box = themed_input_frame(raw_code, theme, 0.0);
    let link_btn_lbl = if state.settings.link_phone_pending {
        tr_or(locale, "Linking…", "关联中…")
    } else {
        tr_or(locale, "Link phone", "关联手机")
    };
    let link_btn = TactileButton::new("settings-link-phone-btn", &link_btn_lbl, theme, ui_locale)
        .kind(ButtonKind::Primary)
        .enabled(!state.settings.link_phone_pending)
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.submit_link_phone());

    let input_row = if is_phone {
        col()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(code_box)
            .child(row().w_full().child(spacer()).child(link_btn))
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(8.0)
            .child(col().grow(1.0).min_w(0.0).child(code_box))
            .child(link_btn)
    };

    let mut link_section = col()
        .key("settings-link-phone-section")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(section_heading(
            &tr_or(locale, "Link a phone", "关联手机"),
            theme,
            ui_locale,
        ))
        .child(
            text(tr_or(
                locale,
                "Open Link this phone in the Android app and enter its 8-character code.",
                "在 Android 应用中打开「关联这台手机」，然后输入显示的 8 位代码。",
            ))
            .w_full()
            .min_w(0.0)
            .font(theme.font_caption())
            .color(theme.muted)
            .wrap(),
        )
        .child(input_row);

    if let Some((msg, is_err)) = state.settings.phones_feedback.as_ref() {
        link_section = link_section.child(feedback_text(
            "settings-phones-feedback",
            msg,
            *is_err,
            theme,
        ));
    }

    content = content.child(settings_group_box(
        "settings-link-phone-group",
        theme,
        link_section,
    ));

    // 2. Linked phones list
    let mut linked_col = col()
        .key("settings-linked-phones-section")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(section_heading(
            &tr_or(locale, "Linked phones", "已关联的手机"),
            theme,
            ui_locale,
        ));

    if state.settings.app_links.is_empty() {
        linked_col = linked_col.child(
            text(tr_or(locale, "No phones linked yet.", "还没有关联的手机。"))
                .font(theme.font_caption())
                .color(theme.muted),
        );
    } else {
        for link in &state.settings.app_links {
            let link_id = link.id.clone();
            let unlinking = state.settings.unlinking_phone_id.as_deref() == Some(link.id.as_str());
            let mut info = col().grow(1.0).min_w(0.0).gap(2.0).child(
                text(if link.label.trim().is_empty() {
                    "Android phone"
                } else {
                    &link.label
                })
                .font(theme.font_body_strong())
                .color(theme.ink)
                .wrap(),
            );
            if let Some(created) = link.created {
                let date_str = format_unix_date(created, locale);
                info = info.child(
                    text(tr_args(locale, "Linked {date}", &[("date", &date_str)]))
                        .font(theme.font_caption())
                        .color(theme.muted),
                );
            }

            let r = row()
                .key(format!("settings-linked-phone-{link_id}"))
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .py(8.0)
                .child(info)
                .child(
                    TactileButton::new(
                        &format!("settings-unlink-phone-{link_id}"),
                        &tr_or(locale, "Unlink", "取消关联"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Secondary)
                    .enabled(!unlinking)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut GoodMorningAppState| s.unlink_phone(&link_id)),
                );
            linked_col = linked_col.child(r);
        }
    }

    content.child(settings_group_box(
        "settings-linked-phones-group",
        theme,
        linked_col,
    ))
}

// ---------------------------------------------------------------------------
// Tab 4 — Account (`Language`, `Location`, `Temperature unit`, `Secretary avatar`, Account actions)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_account_tab(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    locale: Locale,
    ui_locale: UiLocale,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let mut content = col()
        .key("settings-tab-body-account")
        .w_full()
        .min_w(0.0)
        .pr(SCROLL_GUTTER)
        .pb(2.0)
        .gap(12.0);

    // 1. Clean grouped rows: Language, Location, Temperature unit
    let lang_opts = [
        SegmentOption {
            value: Locale::En,
            label: "English",
        },
        SegmentOption {
            value: Locale::ZhCn,
            label: "简体中文",
        },
    ];
    let lang_row = row()
        .key("settings-language-section")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .py(9.0)
        .child(
            text(tr_or(locale, "Language", "语言"))
                .font(theme.font_body_strong())
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            SegmentedControl::new(
                "settings-lang-control",
                &tr_or(locale, "Language", "语言"),
                &lang_opts,
                locale,
                theme,
                ui_locale,
            )
            .reduced_motion(reduced_motion)
            .build(|s: &mut GoodMorningAppState, chosen: Locale| {
                s.set_locale(chosen, true);
            }),
        );

    let loc_summary = state.location.current_summary();
    let loc_val = if loc_summary.is_empty() {
        tr_or(locale, "Add your city", "添加所在城市")
    } else {
        loc_summary
    };
    // Narrow sheets put the time zone under the city so neither runs into the chevron.
    let (loc_main, loc_zone) = match loc_val.split_once(" · ") {
        Some((city, zone)) if is_phone => (city.to_string(), Some(zone.to_string())),
        _ => (loc_val.clone(), None),
    };
    let mut loc_value = col()
        .key("settings-location-value")
        .grow(1.0)
        .min_w(0.0)
        .items_end()
        .gap(1.0)
        .child(
            text(loc_main)
                .font(theme.font_body())
                .color(theme.muted)
                .align(rune::Align::End)
                .wrap(),
        );
    if let Some(zone) = loc_zone {
        loc_value = loc_value.child(
            text(super::wrappable_zone(&zone))
                .font(theme.font_caption())
                .color(theme.muted)
                .align(rune::Align::End)
                .wrap(),
        );
    }
    let mut loc_btn = el()
        .key("settings-link-location")
        .role("button")
        .label(format!("{}: {loc_val}", tr_or(locale, "Location", "位置")))
        .focusable(true)
        .w_full()
        .min_h(44.0)
        .py(9.0)
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.03)
        .press_brightness(0.96)
        .focus_ring(2.0, 1.0, theme.focus_ring);
    if reduced_motion {
        loc_btn = loc_btn.instant_changes();
    }
    let location_row = loc_btn
        .on_press(|s: &mut GoodMorningAppState| s.open_location_from("top-settings-btn"))
        .on_a11y_action(|s: &mut GoodMorningAppState, _, action: A11yAction, _| {
            if action == A11yAction::Click {
                s.open_location_from("top-settings-btn");
                true
            } else {
                false
            }
        })
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(
                    text(tr_or(locale, "Location", "位置"))
                        .font(theme.font_body_strong())
                        .color(theme.ink)
                        .shrink_by(0.0),
                )
                .child(loc_value)
                .child(settings_chevron_icon(theme.muted, theme.is_pixel()).shrink_by(0.0)),
        );

    let temp_opts = [
        SegmentOption {
            value: TemperatureUnit::Celsius,
            label: "°C",
        },
        SegmentOption {
            value: TemperatureUnit::Fahrenheit,
            label: "°F",
        },
    ];
    let temp_row = row()
        .key("settings-temp-unit-section")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .py(9.0)
        .child(
            text(tr_or(locale, "Temperature unit", "温度单位"))
                .font(theme.font_body_strong())
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(
            SegmentedControl::new(
                "settings-temp-unit-control",
                &tr_or(locale, "Temperature unit", "温度单位"),
                &temp_opts,
                state.temp_unit,
                theme,
                ui_locale,
            )
            .reduced_motion(reduced_motion)
            .build(|s: &mut GoodMorningAppState, chosen: TemperatureUnit| {
                s.set_temperature_unit(chosen, true);
            }),
        );

    let mut grouped = col()
        .key("settings-account-rows")
        .w_full()
        .min_w(0.0)
        .child(lang_row)
        .child(location_row)
        .child(temp_row);
    if let Some((msg, is_err)) = state.settings.language_feedback.as_ref() {
        grouped = grouped.child(feedback_text(
            "settings-language-feedback",
            msg,
            *is_err,
            theme,
        ));
    }
    content = content.child(settings_group_box("settings-account-group", theme, grouped));

    // 2. Secretary avatar picker + "Upload your own" buttons
    content = content.child(settings_group_box(
        "settings-avatar-group",
        theme,
        render_avatar_section(
            state,
            theme,
            assets,
            locale,
            ui_locale,
            is_phone,
            reduced_motion,
        ),
    ));

    // 3. Hosted account actions (`Change password`, `Sign out`) — hidden in standalone mode
    let can_change_pw = state
        .bootstrap
        .as_ref()
        .is_some_and(|b| b.gateway.hosted && b.gateway.can_change_password);
    let can_logout = state
        .bootstrap
        .as_ref()
        .is_some_and(|b| b.gateway.hosted && b.gateway.can_logout);

    if can_change_pw || can_logout {
        let mut acct_row = row().w_full().min_w(0.0).flex_wrap().gap(8.0);
        if can_change_pw {
            acct_row = acct_row.child(
                TactileButton::new(
                    "settings-change-password-btn",
                    &tr_or(locale, "Change password", "修改密码"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Secondary)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| {
                    let _ = s.open_auth_route("/password");
                }),
            );
        }
        if can_logout {
            acct_row = acct_row.child(
                TactileButton::new(
                    "settings-sign-out-btn",
                    &tr_or(locale, "Sign out", "退出登录"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Secondary)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.sign_out()),
            );
        }
        content = content.child(acct_row);
    }

    content
}

#[allow(clippy::too_many_arguments)]
fn render_avatar_section(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    locale: Locale,
    ui_locale: UiLocale,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let active_id = if state.settings.avatar_id.trim().is_empty() {
        "f1"
    } else {
        state.settings.avatar_id.as_str()
    };
    let has_custom = state.settings.avatars.iter().any(|a| a.id == "custom")
        || active_id == "custom"
        || state.settings.custom_avatar_preview().is_some();

    let mut choices: Vec<(&'static str, Option<SecretaryAvatar>, String)> = vec![
        (
            "f1",
            Some(SecretaryAvatar::F1),
            tr_args(locale, "Avatar {number}", &[("number", "1")]),
        ),
        (
            "f2",
            Some(SecretaryAvatar::F2),
            tr_args(locale, "Avatar {number}", &[("number", "2")]),
        ),
        (
            "m1",
            Some(SecretaryAvatar::M1),
            tr_args(locale, "Avatar {number}", &[("number", "3")]),
        ),
        (
            "m2",
            Some(SecretaryAvatar::M2),
            tr_args(locale, "Avatar {number}", &[("number", "4")]),
        ),
    ];
    if has_custom {
        choices.push(("custom", None, tr_or(locale, "Your upload", "你上传的形象")));
    }

    // Phones share one row equally, with smaller portraits once an upload adds a fifth tile.
    let portrait_size = match (is_phone, choices.len()) {
        (true, 5..) => 36.0,
        (true, _) => 42.0,
        _ => 54.0,
    };
    let card_pad_x = if is_phone { 0.0 } else { 7.0 };
    let mut cards_row = row()
        .key("settings-avatar-choices")
        .w_full()
        .min_w(0.0)
        .gap(if is_phone { 6.0 } else { 8.0 });
    let busy = state.settings.avatar_uploading;

    for (id, builtin, a11y_lbl) in choices {
        let selected = active_id == id;
        let thumb = if let Some(av) = builtin {
            if let Some(reg) = assets {
                PortraitAvatar::new(reg, av, portrait_size, theme).build()
            } else {
                el().size(portrait_size, portrait_size)
                    .fill(theme.accent_wash)
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
            }
        } else if let Some(img) = state.settings.custom_avatar_preview() {
            let r = if theme.is_pixel() { 0.0 } else { 999.0 };
            el().a11y_hidden()
                .size(portrait_size, portrait_size)
                .radius(r)
                .clip_rounded(r)
                .border(1.5, theme.line)
                .child(
                    assets::smooth_image_el(img.pixels(), SurfaceFit::Fill)
                        .w_full()
                        .h_full(),
                )
        } else {
            el().a11y_hidden()
                .size(portrait_size, portrait_size)
                .center()
                .fill(theme.accent_wash)
                .border(1.5, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
                .child(
                    text(tr_or(locale, "Custom", "自定义"))
                        .font(theme.font_badge(ui_locale))
                        .color(theme.accent_badge_ink),
                )
        };

        let indicator = if selected {
            settings_check_icon(theme.accent, theme.is_pixel())
        } else {
            el().a11y_hidden().size(12.0, 12.0)
        };
        let card_inner = col().items_center().gap(4.0).child(thumb).child(indicator);

        let mut btn = el()
            .key(format!("settings-avatar-{id}"))
            .role("radio")
            .label(a11y_lbl)
            .checked(selected)
            .focusable(!busy)
            .min_h(portrait_size + 24.0)
            .px(card_pad_x)
            .py(6.0)
            .center()
            .hit()
            .cursor(if busy {
                Cursor::Default
            } else {
                Cursor::Pointer
            })
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 2.0, theme.focus_ring);
        btn = if is_phone {
            btn.w(0.0).grow(1.0).min_w(0.0)
        } else {
            btn.min_w(portrait_size + card_pad_x * 2.0)
        };
        if reduced_motion {
            btn = btn
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            btn = btn
                .animated_changes()
                .motion(motion::SWITCH)
                .hover_scale(1.015)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        let styled = match (theme.style, selected) {
            (UiStyleKind::Soft, true) => btn
                .fill(theme.accent_wash)
                .border(2.0, theme.accent)
                .radius(14.0),
            (UiStyleKind::Soft, false) => {
                btn.fill(theme.field).border(1.0, theme.line).radius(14.0)
            }
            (UiStyleKind::Pixel, true) => attach_notched_frame(
                btn,
                theme.accent_wash,
                theme.accent_high,
                theme.accent_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                false,
            ),
            (UiStyleKind::Pixel, false) => {
                attach_flat_notched_frame(btn, theme.field, theme.outline, theme.pixel_unit)
            }
        };

        cards_row = cards_row.child(
            styled
                .on_press(move |s: &mut GoodMorningAppState| s.select_avatar(id))
                .on_a11y_action(
                    move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                        if action == A11yAction::Click {
                            s.select_avatar(id);
                            true
                        } else {
                            false
                        }
                    },
                )
                .child(card_inner),
        );
    }

    // Phones pair the two scenes and give the profile picture its own full-width button.
    let upload_disabled = state.settings.avatar_pending || state.settings.avatar_uploading;
    let upload_specs: [(AvatarUploadVariant, &'static str, String); 3] = [
        (
            AvatarUploadVariant::Day,
            "settings-avatar-upload-day",
            tr_or(locale, "↑ Day scene", "↑ 白天场景"),
        ),
        (
            AvatarUploadVariant::Night,
            "settings-avatar-upload-night",
            tr_or(locale, "↑ Night scene", "↑ 夜晚场景"),
        ),
        (
            AvatarUploadVariant::Profile,
            "settings-avatar-upload-profile",
            tr_or(locale, "↑ Profile picture", "↑ 个人头像"),
        ),
    ];
    let mut upload_btns = Vec::with_capacity(3);
    for (variant, key, lbl) in upload_specs {
        let mut btn = el()
            .key(key)
            .role("button")
            .label(lbl.clone())
            .focusable(!upload_disabled)
            .w(0.0)
            .grow(1.0)
            .min_w(0.0)
            .min_h(if is_phone { 42.0 } else { 36.0 })
            .center()
            .hit()
            .cursor(if upload_disabled {
                Cursor::Default
            } else {
                Cursor::Pointer
            })
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 1.0, theme.focus_ring);
        if reduced_motion {
            btn = btn
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            btn = btn
                .animated_changes()
                .motion(motion::SWITCH)
                .hover_scale(1.015)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
        let styled = match theme.style {
            UiStyleKind::Soft => btn
                .px(if is_phone { 6.0 } else { 10.0 })
                .py(6.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(10.0),
            UiStyleKind::Pixel => attach_notched_frame(
                btn.px(if is_phone { 5.0 } else { 8.0 } + theme.pixel_unit)
                    .py(5.0 + theme.pixel_unit),
                theme.button_fill,
                theme.button_high,
                theme.button_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                false,
            ),
        };
        upload_btns.push(
            styled
                .on_press(move |s: &mut GoodMorningAppState| {
                    if !upload_disabled {
                        s.pick_avatar_upload(variant);
                    }
                })
                .on_a11y_action(
                    move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                        if !upload_disabled && action == A11yAction::Click {
                            s.pick_avatar_upload(variant);
                            true
                        } else {
                            false
                        }
                    },
                )
                .child(text(lbl).font(theme.font_button(ui_locale, true)).color(
                    if upload_disabled {
                        theme.muted
                    } else {
                        theme.ink
                    },
                )),
        );
    }

    let mut upload_btns = upload_btns.into_iter().peekable();
    let mut uploads = col()
        .key("settings-avatar-uploads")
        .w_full()
        .min_w(0.0)
        .gap(8.0);
    while upload_btns.peek().is_some() {
        uploads = uploads.child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .children(upload_btns.by_ref().take(if is_phone { 2 } else { 3 })),
        );
    }

    let mut sec = col()
        .key("settings-avatar-section")
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(section_heading(
            &tr_or(locale, "Secretary avatar", "秘书形象"),
            theme,
            ui_locale,
        ))
        .child(cards_row)
        .child(
            text(tr_or(locale, "Upload your own", "上传你自己的形象"))
                .font(theme.font_caption())
                .color(theme.muted),
        )
        .child(uploads);

    if let Some((msg, is_err)) = state.settings.avatar_feedback.as_ref() {
        sec = sec.child(feedback_text(
            "settings-avatar-feedback",
            msg,
            *is_err,
            theme,
        ));
    }

    sec
}

// ---------------------------------------------------------------------------
// Shared Primitives & Helpers
// ---------------------------------------------------------------------------

fn section_heading(title: &str, theme: &Theme, ui_locale: UiLocale) -> El {
    text(title)
        .font(theme.font_eyebrow(ui_locale))
        .color(theme.muted)
}

fn feedback_text(key: &str, msg: &str, is_err: bool, theme: &Theme) -> El {
    text(msg)
        .key(key)
        .w_full()
        .min_w(0.0)
        .font(theme.font_caption())
        .color(if is_err {
            theme.danger
        } else {
            theme.accent_badge_ink
        })
        .wrap()
}

fn settings_group_box(key: &str, theme: &Theme, content: El) -> El {
    let base = col().key(key).w_full().min_w(0.0);
    let container = match theme.style {
        UiStyleKind::Soft => base
            .px(14.0)
            .py(10.0)
            .fill(theme.field)
            .border(1.0, theme.line)
            .radius(12.0),
        UiStyleKind::Pixel => attach_flat_notched_frame(
            base.px(12.0 + theme.pixel_unit).py(10.0 + theme.pixel_unit),
            theme.field,
            theme.line,
            theme.pixel_unit,
        ),
    };
    container.child(content)
}

fn themed_input_frame(raw_input: El, theme: &Theme, fixed_w: f32) -> El {
    let inner = row()
        .key("input-content")
        .w_full()
        .items_center()
        .child(raw_input);
    match theme.style {
        UiStyleKind::Soft => {
            let mut r = row()
                .min_h(38.0)
                .items_center()
                .px(10.0)
                .py(7.0)
                .fill(theme.surface_elevated)
                .border(1.0, theme.line)
                .radius(theme.control_radius)
                .focus_within_ring(2.0, 1.0, theme.focus_ring)
                .child(inner);
            r = if fixed_w > 0.0 {
                r.w(fixed_w)
            } else {
                r.w_full()
            };
            r
        }
        UiStyleKind::Pixel => {
            let mut base = row()
                .min_h(38.0)
                .items_center()
                .px(10.0 + theme.pixel_unit)
                .py(6.0 + theme.pixel_unit);
            base = if fixed_w > 0.0 {
                base.w(fixed_w)
            } else {
                base.w_full()
            };
            attach_notched_frame(
                base,
                theme.surface_elevated,
                theme.bevel_low,
                theme.surface_elevated,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                false,
            )
            .focus_within_ring(2.0, 1.0, theme.focus_ring)
            .child(inner)
        }
    }
}

fn settings_check_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(6)
                .view_box(12.0, 12.0)
                .rect([1.0, 6.0, 2.0, 2.0], color)
                .rect([3.0, 8.0, 2.0, 2.0], color)
                .rect([5.0, 6.0, 2.0, 2.0], color)
                .rect([7.0, 4.0, 2.0, 2.0], color)
                .rect([9.0, 2.0, 2.0, 2.0], color)
        } else {
            Shape::with_capacity(2).view_box(12.0, 12.0).stroke_svg(
                "M2.0 6.5 L4.8 9.2 L10.0 3.0",
                1.8,
                LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(12.0, 12.0)
}

fn settings_chevron_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(5)
                .view_box(14.0, 14.0)
                .rect([4.0, 2.0, 2.0, 2.0], color)
                .rect([6.0, 4.0, 2.0, 2.0], color)
                .rect([8.0, 6.0, 2.0, 2.0], color)
                .rect([6.0, 8.0, 2.0, 2.0], color)
                .rect([4.0, 10.0, 2.0, 2.0], color)
        } else {
            Shape::with_capacity(2).view_box(14.0, 14.0).stroke_svg(
                "M5.0 3.0 L9.5 7.0 L5.0 11.0",
                1.7,
                LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(14.0, 14.0)
}

/// Formats a Unix timestamp (seconds since 1970-01-01 UTC) as `Oct 10, 2024` / `2024年10月10日`.
fn format_unix_date(ts: f64, locale: Locale) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if !ts.is_finite() || ts < 0.0 {
        return String::new();
    }
    let days = (ts / 86_400.0).floor() as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as usize;
    let year = if m <= 2 { y + 1 } else { y };
    match locale {
        Locale::En => format!("{} {d}, {year}", MONTHS[m - 1]),
        Locale::ZhCn => format!("{year}年{m}月{d}日"),
    }
}

/// Paints a complete miniature GoodMorning page preview matching `assets/web/color-schemes.css`:
/// authentic scheme scenery (clouds/sun, sunrise ridge, grass+dirt strata, picnic gingham,
/// starry cosmos + moon, city lights skyline, midnight violet dusk) layered beneath a miniature
/// header bar (wordmark + accent pill), 2 headline lines, subtitle bubble, and bottom section card
/// — adapting cleanly between Soft rounded geometry and Pixel sharp borders
/// with hard drop shadows.
fn mini_page_preview_canvas(swatch: &Theme, pixel_preview: bool) -> El {
    let scene = swatch.scene;
    let is_night = swatch.is_night;
    let sw_surface = swatch.surface;
    let sw_ink = swatch.ink;
    let sw_accent = swatch.accent;
    let sw_key = swatch.key;
    let sw_line = swatch.line;
    let sw_warm = swatch.warm;
    canvas_with(move |[w, h], _| {
        if w <= 2.0 || h <= 2.0 {
            return Shape::new();
        }
        let mut s = Shape::with_capacity(48);
        let dot = |sh: Shape, cx: f32, cy: f32, r: f32, col: Color| {
            sh.rounded_rect([cx - r, cy - r, r * 2.0, r * 2.0], r, col)
        };

        // 1. Scheme backdrop scenery
        match scene {
            SceneKind::ClassicDay | SceneKind::WarmDay => {
                s = s.rect([0.0, 0.0, w, h * 0.44], sw_warm.alpha(0.08));
            }
            SceneKind::ClassicNight => {
                s = s.rect([0.0, 0.0, w, h * 0.48], sw_accent.alpha(0.07));
            }
            SceneKind::MorningSky => {
                s = s
                    .rect(
                        [0.0, 0.0, w, h * 0.56],
                        Color::srgb_u8(0xC6, 0xE2, 0xF8).alpha(0.78),
                    )
                    .rect(
                        [0.0, 0.0, w, h * 0.30],
                        Color::srgb_u8(0xA6, 0xD2, 0xF5).alpha(0.50),
                    );
                // Soft fluffy clouds
                s = dot(s, w * 0.68, h * 0.44, h * 0.11, Color::WHITE.alpha(0.86));
                s = dot(s, w * 0.77, h * 0.42, h * 0.14, Color::WHITE.alpha(0.90));
                s = dot(s, w * 0.86, h * 0.46, h * 0.10, Color::WHITE.alpha(0.84));
                s = dot(s, w * 0.20, h * 0.52, h * 0.09, Color::WHITE.alpha(0.72));
                s = dot(s, w * 0.28, h * 0.50, h * 0.11, Color::WHITE.alpha(0.76));
            }
            SceneKind::FirstLight => {
                s = s
                    .rect(
                        [0.0, 0.0, w, h * 0.58],
                        Color::srgb_u8(0xFA, 0xD6, 0xBC).alpha(0.72),
                    )
                    .rect(
                        [0.0, 0.0, w, h * 0.30],
                        Color::srgb_u8(0xF6, 0xBA, 0x99).alpha(0.45),
                    );
                // Soft layered dawn hill silhouettes
                s = s.rounded_rect(
                    [w * 0.38, h * 0.52, w * 0.72, h * 0.36],
                    h * 0.18,
                    Color::srgb_u8(0xC9, 0x9E, 0x82).alpha(0.35),
                );
                s = s.rounded_rect(
                    [-w * 0.06, h * 0.56, w * 0.62, h * 0.34],
                    h * 0.16,
                    Color::srgb_u8(0xB4, 0x85, 0x6A).alpha(0.30),
                );
            }
            SceneKind::GrassBlockDay => {
                let sky_h = (h * 0.44).round();
                let grass_h = (h * 0.15).max(7.0).round();
                s = s
                    .rect([0.0, 0.0, w, sky_h], Color::srgb_u8(0x9C, 0xCB, 0xF3))
                    // Grass turf top + stepped turf overhangs
                    .rect([0.0, sky_h, w, grass_h], Color::srgb_u8(0x5E, 0xA8, 0x3A))
                    .rect(
                        [0.0, sky_h + grass_h, w, h - sky_h - grass_h],
                        Color::srgb_u8(0x8B, 0x5A, 0x2B),
                    );
                let mut gx = 0.0;
                while gx < w {
                    s = s.rect(
                        [gx, sky_h + grass_h, 6.0, 4.0],
                        Color::srgb_u8(0x4C, 0x8F, 0x2E),
                    );
                    gx += 14.0;
                }
            }
            SceneKind::GrassBlockNight => {
                let sky_h = (h * 0.46).round();
                let grass_h = (h * 0.14).max(6.0).round();
                s = s
                    .rect([0.0, 0.0, w, sky_h], Color::srgb_u8(0x14, 0x1A, 0x38))
                    // Stars
                    .rect([w * 0.56, 9.0, 2.0, 2.0], Color::WHITE.alpha(0.85))
                    .rect([w * 0.66, 15.0, 2.0, 2.0], sw_warm.alpha(0.85))
                    .rect([0.0, sky_h, w, grass_h], Color::srgb_u8(0x36, 0x62, 0x38))
                    .rect(
                        [0.0, sky_h + grass_h, w, h - sky_h - grass_h],
                        Color::srgb_u8(0x2D, 0x26, 0x3A),
                    );
            }
            SceneKind::PicnicDay | SceneKind::PicnicNight => {
                let cell = 10.0_f32;
                let stripe_a = sw_key.alpha(if is_night { 0.24 } else { 0.18 });
                let stripe_b = sw_warm.alpha(if is_night { 0.16 } else { 0.14 });
                let mut y = 0.0;
                let mut row_i = 0;
                while y < h {
                    if row_i % 2 == 0 {
                        s = s.rect([0.0, y, w, cell], stripe_a);
                    }
                    y += cell;
                    row_i += 1;
                }
                let mut x = 0.0;
                let mut col_i = 0;
                while x < w {
                    if col_i % 2 == 0 {
                        s = s.rect([x, 0.0, cell, h], stripe_b);
                    }
                    x += cell;
                    col_i += 1;
                }
                if is_night {
                    for (px, py) in [
                        (w * 0.72, h * 0.24),
                        (w * 0.85, h * 0.42),
                        (w * 0.60, h * 0.36),
                    ] {
                        s = s.rect([px, py, 2.0, 2.0], sw_warm.alpha(0.9));
                    }
                }
            }
            SceneKind::Starry => {
                // Soft nebula glow + crisp stars
                s = dot(
                    s,
                    w * 0.66,
                    h * 0.20,
                    h * 0.42,
                    Color::srgb_u8(0x24, 0x38, 0x5B).alpha(0.55),
                );
                for (fx, fy, r) in [
                    (0.18, 0.28, 1.3),
                    (0.46, 0.18, 1.1),
                    (0.62, 0.34, 1.4),
                    (0.74, 0.16, 1.5),
                    (0.88, 0.44, 1.2),
                    (0.32, 0.56, 1.0),
                ] {
                    s = dot(s, w * fx, h * fy, r, Color::WHITE.alpha(0.88));
                }
            }
            SceneKind::CityLights => {
                // Warm twilight horizon + dark skyline silhouette + lit golden windows
                s = s.rect([0.0, h * 0.56, w, h * 0.44], sw_warm.alpha(0.12));
                let towers: [(f32, f32, f32); 9] = [
                    (0.03, 0.10, 0.32),
                    (0.14, 0.09, 0.42),
                    (0.24, 0.11, 0.26),
                    (0.37, 0.09, 0.36),
                    (0.48, 0.10, 0.48),
                    (0.60, 0.09, 0.34),
                    (0.70, 0.11, 0.52),
                    (0.82, 0.08, 0.38),
                    (0.91, 0.07, 0.28),
                ];
                let tower_col = Color::srgb_u8(0x16, 0x1E, 0x34);
                for (tx, tw, th) in towers {
                    let bx = w * tx;
                    let bw = w * tw;
                    let bh = h * th;
                    let by = h - bh;
                    s = s.rect([bx, by, bw, bh], tower_col);
                    // Lit warm windows
                    s = s
                        .rect([bx + bw * 0.22, by + 4.0, 2.5, 2.5], sw_warm.alpha(0.92))
                        .rect([bx + bw * 0.58, by + 9.0, 2.5, 2.5], sw_accent.alpha(0.88))
                        .rect([bx + bw * 0.30, by + 15.0, 2.5, 2.5], sw_warm.alpha(0.75));
                }
            }
            SceneKind::MidnightViolet => {
                s = dot(s, w * 0.78, h * 0.24, h * 0.38, sw_accent.alpha(0.22));
            }
        }

        // 2. Miniature GoodMorning page UI (matching `color-schemes.css:256-297`)
        let r_sm = if pixel_preview { 0.0 } else { 2.0 };
        let r_card = if pixel_preview { 0.0 } else { 4.0 };
        let px_shadow = sw_ink.alpha(0.24);

        // Header bar: wordmark (left) + active pill (right)
        let hdr_y = h * 0.10;
        let hdr_h = (h * 0.07).max(3.5);
        s = s
            .rounded_rect(
                [w * 0.07, hdr_y, w * 0.26, hdr_h * 0.75],
                r_sm,
                sw_ink.alpha(0.82),
            )
            .rounded_rect(
                [w * 0.76, hdr_y - 0.5, w * 0.17, hdr_h],
                if pixel_preview { 0.0 } else { hdr_h * 0.5 },
                sw_key,
            );

        // 2 headline lines
        let h1_y = h * 0.26;
        let h1_h = (h * 0.07).max(3.5);
        if pixel_preview {
            s = s
                .rect([w * 0.08 + 1.5, h1_y + 1.5, w * 0.46, h1_h], px_shadow)
                .rect(
                    [w * 0.08 + 1.5, h1_y + h1_h + 4.5, w * 0.32, h1_h],
                    px_shadow,
                );
        }
        s = s
            .rounded_rect([w * 0.08, h1_y, w * 0.46, h1_h], r_sm, sw_ink.alpha(0.90))
            .rounded_rect(
                [w * 0.08, h1_y + h1_h + 3.0, w * 0.32, h1_h],
                r_sm,
                sw_ink.alpha(0.78),
            );

        // Subtitle speech bubble
        let bub_x = w * 0.08;
        let bub_y = h * 0.47;
        let bub_w = w * 0.44;
        let bub_h = (h * 0.13).max(7.0);
        if pixel_preview {
            s = s
                .rect([bub_x + 2.0, bub_y + 2.0, bub_w, bub_h], px_shadow)
                .rect([bub_x - 1.5, bub_y - 1.5, bub_w + 3.0, bub_h + 3.0], sw_ink)
                .rect([bub_x, bub_y, bub_w, bub_h], sw_surface);
        } else {
            s = s
                .rounded_rect(
                    [bub_x, bub_y + 1.0, bub_w, bub_h],
                    r_sm,
                    Color::BLACK.alpha(0.10),
                )
                .rounded_rect([bub_x, bub_y, bub_w, bub_h], r_sm, sw_surface.alpha(0.96));
        }

        // First section card at bottom (City Lights sits lower so the harbor skyline stays visible!)
        let card_x = w * 0.06;
        let card_w = w * 0.88;
        let card_y = if matches!(scene, SceneKind::CityLights) {
            h * 0.84
        } else {
            h * 0.69
        };
        let card_h = (h - card_y + 4.0).max(10.0);
        if pixel_preview {
            s = s
                .rect([card_x + 2.5, card_y + 2.5, card_w, card_h], px_shadow)
                .rect(
                    [card_x - 1.5, card_y - 1.5, card_w + 3.0, card_h + 3.0],
                    sw_ink,
                )
                .rect([card_x, card_y, card_w, card_h], sw_surface);
        } else {
            s = s
                .rounded_rect(
                    [card_x - 1.0, card_y - 1.0, card_w + 2.0, card_h + 2.0],
                    r_card + 0.5,
                    sw_line,
                )
                .rounded_rect(
                    [card_x, card_y, card_w, card_h],
                    r_card,
                    sw_surface.alpha(0.96),
                );
        }
        // Mini heading bar inside the bottom section card
        if card_y < h * 0.82 {
            s = s.rounded_rect(
                [card_x + 7.0, card_y + 5.0, card_w * 0.26, 3.0],
                r_sm,
                sw_ink.alpha(0.80),
            );
        }

        s
    })
    .a11y_hidden()
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}
