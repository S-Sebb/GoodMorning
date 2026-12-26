//! Settings, 12-Theme Visual Appearance Swatch Picker, Language, Temperature Unit, & Account
//! Links Modal (`gm_app::views::settings`).
//!
//! Renders inside a `DrawerSheet` (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss):
//! - Live Style `SegmentedControl` (`Soft` / `Pixel`),
//! - Visual **6 Day scheme cards + 6 Night scheme cards** with rich miniature color swatches
//!   switching live immediately and emitting `AppCommand::SaveAppearance`,
//! - Live Language `SegmentedControl` (`English` / `简体中文`) emitting `AppCommand::SaveLanguage`,
//! - Live **Temperature unit (`°C` / `°F`)** `SegmentedControl` emitting
//!   `AppCommand::SaveTemperatureUnit` and syncing across Morning / Evening / Offline briefings,
//! - Quick navigation links to `Letters`, `About Me`, and `Location`,
//! - Push Notifications `TactileSwitch`, plus hosted `Change Password` and `Sign Out` controls.

use gm_core::appearance::{AppRoute, Appearance, DayScheme, Locale, NightScheme, StyleKind};
use gm_core::format::TemperatureUnit;
use gm_ui::assets::{self, AssetRegistry, DeskIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, StyleKind as UiStyleKind, Theme};
use gm_ui::widgets::{
    ButtonKind, DrawerSheet, SegmentOption, SegmentedControl, TactileButton, TactileSwitch,
    ThemedScrollPane, attach_flat_notched_frame, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, col, el, row, spacer, text};

use crate::state::GoodMorningAppState;
use crate::{resolve_theme, to_ui_day_scheme, to_ui_night_scheme, tr_or};

/// Renders the Settings & 12-Theme Appearance modal (`DrawerSheet`).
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
    let max_w = (viewport.0 - 24.0).clamp(280.0, 560.0);
    let body_max_h = (viewport.1 - 120.0).clamp(240.0, 720.0);

    let title = tr_or(locale, "Settings", "设置与外观");
    let app = state.appearance;

    let mut content = col()
        .key("settings-modal-body")
        .w_full()
        .min_w(0.0)
        .pr(18.0)
        .gap(12.0);

    // 1. Style (`Soft` / `Pixel`)
    let style_soft_lbl = tr_or(locale, "Soft", "柔和");
    let style_pixel_lbl = tr_or(locale, "Pixel", "像素");
    let style_seg_opts = [
        SegmentOption::new(&style_soft_lbl, StyleKind::Soft),
        SegmentOption::new(&style_pixel_lbl, StyleKind::Pixel),
    ];

    content = content.child(
        col()
            .key("settings-style-section")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(section_label(
                &tr_or(locale, "STYLE", "界面风格"),
                assets.map(|r| assets::desk_icon_el(r, DeskIcon::Appearance, 16.0)),
                theme,
                ui_locale,
            ))
            .child(
                SegmentedControl::new(
                    "settings-style-control",
                    &tr_or(locale, "Style", "界面风格"),
                    &style_seg_opts,
                    app.style,
                    theme,
                    ui_locale,
                )
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState, chosen: StyleKind| {
                    let mut next = s.appearance;
                    next.style = chosen;
                    s.set_appearance(next, true);
                }),
            ),
    );

    // 2. 6 Day Scheme visual swatch cards
    content = content.child(
        col()
            .key("settings-day-schemes")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(section_label(
                &tr_or(locale, "DAY COLOR SCHEME", "日间配色主题"),
                assets.map(|r| assets::desk_icon_el(r, DeskIcon::Morning, 16.0)),
                theme,
                ui_locale,
            ))
            .child(render_day_scheme_grid(
                app,
                theme,
                ui_locale,
                is_phone,
                reduced_motion,
            )),
    );

    // 3. 6 Night Scheme visual swatch cards
    content = content.child(
        col()
            .key("settings-night-schemes")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(section_label(
                &tr_or(locale, "NIGHT COLOR SCHEME", "夜间配色主题"),
                assets.map(|r| assets::desk_icon_el(r, DeskIcon::Evening, 16.0)),
                theme,
                ui_locale,
            ))
            .child(render_night_scheme_grid(
                app,
                theme,
                ui_locale,
                is_phone,
                reduced_motion,
            )),
    );

    if let Some((msg, is_err)) = state.settings.appearance_feedback.as_ref() {
        content = content.child(
            text(msg)
                .key("settings-appearance-feedback")
                .font(theme.font_caption())
                .color(if *is_err {
                    theme.danger
                } else {
                    theme.accent_badge_ink
                }),
        );
    }

    // 4 & 5. Language (`English` / `简体中文`) + Temperature unit (`°C` / `°F`)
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
    let lang_section = col()
        .key("settings-language-section")
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(section_label(
            &tr_or(locale, "LANGUAGE", "界面语言"),
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Language, 15.0)),
            theme,
            ui_locale,
        ))
        .child(
            SegmentedControl::new(
                "settings-lang-control",
                &tr_or(locale, "Language", "界面语言"),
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
    let temp_section = col()
        .key("settings-temp-unit-section")
        .min_w(0.0)
        .gap(6.0)
        .child(section_label(
            &tr_or(locale, "TEMPERATURE UNIT", "温度单位"),
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Morning, 15.0)),
            theme,
            ui_locale,
        ))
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

    if is_phone {
        content = content.child(lang_section).child(temp_section);
    } else {
        content = content.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(12.0)
                .child(lang_section)
                .child(temp_section),
        );
    }

    if let Some((msg, is_err)) = state.settings.language_feedback.as_ref() {
        content = content.child(
            text(msg)
                .key("settings-language-feedback")
                .font(theme.font_caption())
                .color(if *is_err {
                    theme.danger
                } else {
                    theme.accent_badge_ink
                }),
        );
    }

    // 6. Quick Links (Letters, About Me, Location) + Push Notifications + Account actions
    let loc_summary = state.location.current_summary();
    let loc_sub = if loc_summary.is_empty() {
        tr_or(locale, "Set city & time zone", "设置城市与时区")
    } else {
        loc_summary
    };

    let mut links = col()
        .key("settings-quick-links")
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(section_label(
            &tr_or(locale, "WORKSPACE & ACCOUNT", "工作区与账号"),
            None,
            theme,
            ui_locale,
        ))
        .child(quick_link_row(
            "settings-link-letters",
            &tr_or(locale, "Weekly letters", "每周来信"),
            &tr_or(locale, "Read Sunday recap letters", "阅读往期周记来信"),
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Letters, 20.0)),
            theme,
            ui_locale,
            reduced_motion,
            |s| s.navigate(AppRoute::Letters),
        ))
        .child(quick_link_row(
            "settings-link-about-me",
            &tr_or(locale, "About me", "关于我"),
            &tr_or(
                locale,
                "Profile, memory, extras & holidays",
                "资料、记忆、拓展与节假日",
            ),
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Idea, 20.0)),
            theme,
            ui_locale,
            reduced_motion,
            |s| s.navigate(AppRoute::AboutMe),
        ))
        .child(quick_link_row(
            "settings-link-location",
            &tr_or(locale, "Location", "位置与时区"),
            &loc_sub,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Location, 20.0)),
            theme,
            ui_locale,
            reduced_motion,
            |s| s.open_location(),
        ));

    // Push notifications toggle row
    let mut push_row = row()
        .key("settings-push-row")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .px(12.0)
        .py(10.0)
        .fill(theme.field)
        .border(1.0, theme.line)
        .radius(if theme.is_pixel() { 0.0 } else { 12.0 });
    if let Some(reg) = assets {
        push_row = push_row.child(assets::desk_icon_el(reg, DeskIcon::Notifications, 20.0));
    }
    push_row = push_row
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(tr_or(locale, "Push notifications", "推送提醒"))
                        .font(theme.font_body_strong())
                        .color(theme.ink),
                )
                .child(
                    text(tr_or(
                        locale,
                        "Notify when briefings or replies finish",
                        "简报生成完成或秘书回复时提醒",
                    ))
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
                ),
        )
        .child(
            TactileSwitch::new(
                "settings-push-switch",
                &tr_or(locale, "Push notifications", "推送提醒"),
                state.settings.push_enabled,
                theme,
            )
            .mobile_touch(is_phone)
            .reduced_motion(reduced_motion)
            .build(|s: &mut GoodMorningAppState| s.toggle_push_notifications()),
        );
    links = links.child(push_row);

    if let Some((msg, is_err)) = state.settings.push_feedback.as_ref() {
        links = links.child(
            text(msg)
                .key("settings-push-feedback")
                .font(theme.font_caption())
                .color(if *is_err {
                    theme.danger
                } else {
                    theme.accent_badge_ink
                }),
        );
    }

    // Hosted account actions (`Change Password`, `Sign Out`) — strictly hidden in local standalone mode
    let can_change_pw = state
        .bootstrap
        .as_ref()
        .is_some_and(|b| b.gateway.hosted && b.gateway.can_change_password);
    let can_logout = state
        .bootstrap
        .as_ref()
        .is_some_and(|b| b.gateway.hosted && b.gateway.can_logout);

    if can_change_pw || can_logout {
        let mut acct_row = row().w_full().flex_wrap().gap(8.0).pt(4.0);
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
                    let _ = s.open_auth_route("/change-password");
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
                .kind(ButtonKind::Danger)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.sign_out()),
            );
        }
        links = links.child(acct_row);
    }

    content = content.child(links);

    let scroll = ThemedScrollPane::new("settings-modal-scroll", theme)
        .max_h(body_max_h)
        .build(content);

    DrawerSheet::new("settings-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .focus_return("top-settings-btn")
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.close_overlay(), scroll)
}

fn section_label(title: &str, icon: Option<El>, theme: &Theme, ui_locale: UiLocale) -> El {
    let mut r = row().w_full().items_center().gap(6.0);
    if let Some(ic) = icon {
        r = r.child(ic);
    }
    r.child(
        text(title)
            .font(theme.font_eyebrow(ui_locale))
            .color(theme.muted),
    )
}

fn render_day_scheme_grid(
    current: Appearance,
    theme: &Theme,
    ui_locale: UiLocale,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let cols = if is_phone { 2 } else { 3 };
    let mut grid = col().w_full().min_w(0.0).gap(8.0);
    for chunk in DayScheme::ALL.chunks(cols) {
        let mut r = row().w_full().min_w(0.0).gap(8.0);
        for &scheme in chunk {
            let preview_theme =
                resolve_theme(Appearance::new(current.style, scheme, current.night), false);
            let label = to_ui_day_scheme(scheme).label(ui_locale);
            let active = current.day == scheme;
            r = r.child(render_scheme_swatch_card(
                &format!("swatch-day-{}", scheme.as_str()),
                label,
                &preview_theme,
                active,
                theme,
                ui_locale,
                reduced_motion,
                move |s: &mut GoodMorningAppState| {
                    let mut next = s.appearance;
                    next.day = scheme;
                    s.set_appearance(next, true);
                },
            ));
        }
        grid = grid.child(r);
    }
    grid
}

fn render_night_scheme_grid(
    current: Appearance,
    theme: &Theme,
    ui_locale: UiLocale,
    is_phone: bool,
    reduced_motion: bool,
) -> El {
    let cols = if is_phone { 2 } else { 3 };
    let mut grid = col().w_full().min_w(0.0).gap(8.0);
    for chunk in NightScheme::ALL.chunks(cols) {
        let mut r = row().w_full().min_w(0.0).gap(8.0);
        for &scheme in chunk {
            let preview_theme =
                resolve_theme(Appearance::new(current.style, current.day, scheme), true);
            let label = to_ui_night_scheme(scheme).label(ui_locale);
            let active = current.night == scheme;
            r = r.child(render_scheme_swatch_card(
                &format!("swatch-night-{}", scheme.as_str()),
                label,
                &preview_theme,
                active,
                theme,
                ui_locale,
                reduced_motion,
                move |s: &mut GoodMorningAppState| {
                    let mut next = s.appearance;
                    next.night = scheme;
                    s.set_appearance(next, true);
                },
            ));
        }
        grid = grid.child(r);
    }
    grid
}

#[allow(clippy::too_many_arguments)]
fn render_scheme_swatch_card(
    key: &str,
    label: &str,
    swatch_theme: &Theme,
    active: bool,
    host_theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_pick: impl Fn(&mut GoodMorningAppState) + Clone + 'static,
) -> El {
    // Rich miniature scene/card color swatch previewing canvas, surface, key/accent, and warm ink
    let mini_radius = if host_theme.is_pixel() { 0.0 } else { 8.0 };
    let mini_card = row()
        .a11y_hidden()
        .w_full()
        .h(26.0)
        .px(6.0)
        .py(4.0)
        .items_center()
        .gap(5.0)
        .fill(swatch_theme.canvas)
        .border(1.0, swatch_theme.line)
        .radius(mini_radius)
        .child(
            // Mini elevated paper card inside the canvas
            col()
                .grow(1.0)
                .h_full()
                .px(4.0)
                .py(3.0)
                .gap(2.5)
                .fill(swatch_theme.surface)
                .border(1.0, swatch_theme.line)
                .radius(if host_theme.is_pixel() { 0.0 } else { 4.0 })
                .child(
                    el().w_frac(0.68)
                        .h(3.5)
                        .fill(swatch_theme.ink.alpha(0.75))
                        .radius(if host_theme.is_pixel() { 0.0 } else { 2.0 }),
                )
                .child(
                    el().w_frac(0.45)
                        .h(2.5)
                        .fill(swatch_theme.muted.alpha(0.6))
                        .radius(if host_theme.is_pixel() { 0.0 } else { 2.0 }),
                ),
        )
        .child(
            // Miniature accent + warm dots
            col()
                .items_center()
                .gap(3.0)
                .child(
                    el().size(8.0, 8.0)
                        .fill(swatch_theme.key)
                        .radius(if host_theme.is_pixel() { 0.0 } else { 999.0 }),
                )
                .child(
                    el().size(6.5, 6.5)
                        .fill(swatch_theme.warm)
                        .radius(if host_theme.is_pixel() { 0.0 } else { 999.0 }),
                ),
        );

    let mut lbl_row = row().w_full().min_w(0.0).items_center().gap(4.0).child(
        text(label)
            .font(host_theme.font_badge(ui_locale))
            .color(if active {
                host_theme.accent_badge_ink
            } else {
                host_theme.ink
            })
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
    );
    if active {
        lbl_row = lbl_row.child(
            text("✓")
                .font(host_theme.font_badge(ui_locale))
                .color(host_theme.accent),
        );
    }

    let inner = col()
        .w_full()
        .min_w(0.0)
        .gap(5.0)
        .child(mini_card)
        .child(lbl_row);

    let mut base = el()
        .key(key)
        .role("radio")
        .label(label.to_string())
        .checked(active)
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .min_h(52.0)
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, host_theme.focus_ring);

    if reduced_motion {
        base = base.instant_changes();
    } else {
        base = base
            .press_offset(0.0, 1.0)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let framed = match (host_theme.style, active) {
        (UiStyleKind::Soft, true) => base
            .padding(8.0)
            .fill(host_theme.accent_wash)
            .border(2.0, host_theme.accent)
            .radius(12.0),
        (UiStyleKind::Soft, false) => base
            .padding(8.0)
            .fill(host_theme.field)
            .border(1.0, host_theme.line)
            .radius(12.0),
        (UiStyleKind::Pixel, true) => attach_notched_frame(
            base.padding(8.0 + host_theme.pixel_unit),
            host_theme.accent_wash,
            host_theme.accent_high,
            host_theme.accent_low,
            host_theme.outline,
            host_theme.drop_shadow,
            host_theme.pixel_unit,
            true,
        ),
        (UiStyleKind::Pixel, false) => attach_flat_notched_frame(
            base.padding(8.0 + host_theme.pixel_unit),
            host_theme.field,
            host_theme.outline,
            host_theme.pixel_unit,
        ),
    };

    let cb_press = on_pick.clone();
    framed
        .on_press(move |s: &mut GoodMorningAppState| cb_press(s))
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

#[allow(clippy::too_many_arguments)]
fn quick_link_row(
    key: &str,
    title: &str,
    subtitle: &str,
    icon: Option<El>,
    theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_click: impl Fn(&mut GoodMorningAppState) + Clone + 'static,
) -> El {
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
                .child(text(title).font(theme.font_body_strong()).color(theme.ink))
                .child(
                    text(subtitle)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .wrap(),
                ),
        )
        .child(spacer())
        .child(
            text("→")
                .font(theme.font_button(ui_locale, true))
                .color(theme.muted),
        );

    let mut base = el()
        .key(key)
        .role("button")
        .label(title.to_string())
        .focusable(true)
        .w_full()
        .min_h(48.0)
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.04)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, theme.focus_ring);
    if reduced_motion {
        base = base.instant_changes();
    } else {
        base = base
            .press_offset(0.0, 1.0)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    let styled = match theme.style {
        UiStyleKind::Soft => base
            .px(12.0)
            .py(10.0)
            .fill(theme.field)
            .border(1.0, theme.line)
            .radius(12.0),
        UiStyleKind::Pixel => attach_flat_notched_frame(
            base.px(12.0 + theme.pixel_unit).py(9.0 + theme.pixel_unit),
            theme.field,
            theme.outline,
            theme.pixel_unit,
        ),
    };

    let cb_press = on_click.clone();
    styled
        .on_press(move |s: &mut GoodMorningAppState| cb_press(s))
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
}
