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
use gm_ui::assets::{self, AssetRegistry, DeskIcon, GenIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, SceneKind, StyleKind as UiStyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, DrawerSheet, SegmentOption, SegmentedControl, TactileButton,
    TactileSwitch, ThemedScrollPane, attach_flat_notched_frame, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, LineCap, Shape, canvas_with, col, el, row, text};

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
    let is_mobile_nav = viewport.0 < 760.0;
    let max_w = (viewport.0 - 24.0).clamp(280.0, 560.0);
    let body_max_h = (viewport.1 - 120.0).clamp(240.0, 720.0);

    let title = tr_or(locale, "Settings", "设置与外观");
    let app = state.appearance;

    let mut content = col()
        .key("settings-modal-body")
        .w_full()
        .min_w(0.0)
        .pr(22.0)
        .pb(12.0)
        .gap(14.0);

    // Build Workspace & Account section (placed at top on phone so mobile users never scroll
    // past 12 themes to reach Letters, About me, Activity, or Location!).
    let loc_summary = state.location.current_summary();
    let loc_sub = if loc_summary.is_empty() {
        tr_or(locale, "Set city & time zone", "设置城市与时区")
    } else {
        loc_summary
    };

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
    let mut temp_row = row()
        .key("settings-temp-unit-section")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(10.0)
        .px(12.0)
        .py(9.0)
        .fill(theme.field)
        .border(1.0, theme.line)
        .radius(if theme.is_pixel() { 0.0 } else { 12.0 });
    if let Some(reg) = assets {
        temp_row = temp_row.child(assets::desk_icon_el(reg, DeskIcon::Morning, 20.0));
    }
    temp_row = temp_row
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(tr_or(locale, "Temperature unit", "温度单位"))
                        .font(theme.font_body_strong())
                        .color(theme.ink),
                )
                .child(
                    text(tr_or(
                        locale,
                        "Used across morning & evening weather",
                        "用于早报与晚报的天气显示",
                    ))
                    .w_full()
                    .min_w(0.0)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
                ),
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

    let letters_row = quick_link_row(
        "settings-link-letters",
        &tr_or(locale, "Weekly letters", "每周来信"),
        &tr_or(locale, "Read Sunday recap letters", "阅读往期周记来信"),
        assets.map(|r| assets::desk_icon_el(r, DeskIcon::Letters, 20.0)),
        theme,
        reduced_motion,
        |s| s.navigate(AppRoute::Letters),
    );
    let about_row = quick_link_row(
        "settings-link-about-me",
        &tr_or(locale, "About me", "关于我"),
        &tr_or(
            locale,
            "Profile, memory, extras & holidays",
            "资料、记忆、拓展与节假日",
        ),
        assets.map(|r| assets::desk_icon_el(r, DeskIcon::Idea, 20.0)),
        theme,
        reduced_motion,
        |s| s.navigate(AppRoute::AboutMe),
    );
    let activity_row = quick_link_row(
        "settings-link-activity",
        &tr_or(locale, "Activity", "动态"),
        &tr_or(
            locale,
            "Active briefings, replies & queue",
            "查看进行中的简报与排队",
        ),
        assets.map(|r| {
            if theme.is_pixel() {
                assets::gen_icon_el(r, GenIcon::ActivityDesk, 20.0)
            } else {
                assets::desk_icon_el(r, DeskIcon::Secretary, 20.0)
            }
        }),
        theme,
        reduced_motion,
        |s| s.open_activity_from("top-settings-btn"),
    );
    let location_row = quick_link_row(
        "settings-link-location",
        &tr_or(locale, "Location", "位置与时区"),
        &loc_sub,
        assets.map(|r| assets::desk_icon_el(r, DeskIcon::Location, 20.0)),
        theme,
        reduced_motion,
        |s| s.open_location(),
    );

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
        ));
    if is_mobile_nav {
        links = links
            .child(letters_row)
            .child(about_row)
            .child(activity_row)
            .child(location_row)
            .child(temp_row);
    } else {
        links = links
            .child(temp_row)
            .child(location_row)
            .child(letters_row)
            .child(about_row)
            .child(activity_row);
    }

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

    // On mobile (`< 760pt`), place Workspace & Account at the top so Letters, About me, Activity
    // and Location are immediately reachable without scrolling past 12 themes.
    let mut links_slot = Some(links);
    if is_mobile_nav && let Some(links_el) = links_slot.take() {
        content = content.child(links_el);
    }

    // 1. Style (`Soft` / `Pixel`) + Language (`English` / `简体中文`) compact row
    let style_soft_lbl = tr_or(locale, "Soft", "柔和");
    let style_pixel_lbl = tr_or(locale, "Pixel", "像素");
    let style_seg_opts = [
        SegmentOption::new(&style_soft_lbl, StyleKind::Soft),
        SegmentOption::new(&style_pixel_lbl, StyleKind::Pixel),
    ];

    let style_section = col()
        .key("settings-style-section")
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
        );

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
        .min_w(0.0)
        .gap(8.0)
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

    if is_phone {
        content = content.child(style_section).child(lang_section);
    } else {
        content = content.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_start()
                .gap(20.0)
                .child(style_section)
                .child(lang_section),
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

    if let Some(links_el) = links_slot {
        content = content.child(links_el);
    }

    let scroll = ThemedScrollPane::new("settings-modal-scroll", theme)
        .max_h(body_max_h)
        .edge_fade(20.0)
        .build(content);

    DrawerSheet::new("settings-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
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
            let pixel_exclusive = matches!(scheme, DayScheme::GrassBlock | DayScheme::Picnic);
            let preview_style = if pixel_exclusive {
                StyleKind::Pixel
            } else {
                current.style
            };
            let preview_theme =
                resolve_theme(Appearance::new(preview_style, scheme, current.night), false);
            let label = to_ui_day_scheme(scheme).label(ui_locale);
            let active = current.day == scheme;
            r = r.child(render_scheme_swatch_card(
                &format!("swatch-day-{}", scheme.as_str()),
                label,
                pixel_exclusive,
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
            let pixel_exclusive = matches!(scheme, NightScheme::GrassBlock | NightScheme::Picnic);
            let preview_style = if pixel_exclusive {
                StyleKind::Pixel
            } else {
                current.style
            };
            let preview_theme =
                resolve_theme(Appearance::new(preview_style, current.day, scheme), true);
            let label = to_ui_night_scheme(scheme).label(ui_locale);
            let active = current.night == scheme;
            r = r.child(render_scheme_swatch_card(
                &format!("swatch-night-{}", scheme.as_str()),
                label,
                pixel_exclusive,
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

fn settings_arrow_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(6)
                .view_box(14.0, 14.0)
                .rect([2.0, 6.0, 8.0, 2.0], color)
                .rect([7.0, 3.0, 2.0, 2.0], color)
                .rect([9.0, 5.0, 2.0, 4.0], color)
                .rect([7.0, 9.0, 2.0, 2.0], color)
        } else {
            Shape::with_capacity(3).view_box(14.0, 14.0).stroke_svg(
                "M2.5 7.0 L11.0 7.0 M7.5 3.5 L11.2 7.0 L7.5 10.5",
                1.6,
                LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(14.0, 14.0)
}

/// Paints subtle miniature scenery cues behind a scheme swatch (clouds/sun, grass+dirt strata,
/// gingham picnic checks, starry twinkles, city lights, or midnight violet glow).
fn swatch_scenery_overlay(swatch: &Theme) -> El {
    let scene = swatch.scene;
    let accent = swatch.accent;
    let warm = swatch.warm;
    let key = swatch.key;
    canvas_with(move |[w, h], _| {
        let mut s = Shape::with_capacity(14);
        let dot = |sh: Shape, cx: f32, cy: f32, r: f32, col: Color| {
            sh.rounded_rect([cx - r, cy - r, r * 2.0, r * 2.0], r, col)
        };
        match scene {
            SceneKind::MorningSky => {
                s = s.rect(
                    [0.0, 0.0, w, h * 0.48],
                    Color::srgb_u8(0xCB, 0xE3, 0xFA).alpha(0.65),
                );
                s = dot(s, w - 14.0, 7.0, 4.0, warm.alpha(0.85));
                s = dot(s, 16.0, 10.0, 5.0, Color::WHITE.alpha(0.75));
                s = dot(s, 23.0, 9.0, 6.0, Color::WHITE.alpha(0.8));
            }
            SceneKind::FirstLight => {
                s = s.rect(
                    [0.0, 0.0, w, h * 0.45],
                    Color::srgb_u8(0xFA, 0xD9, 0xC2).alpha(0.55),
                );
                s = dot(s, w * 0.72, 9.0, 5.5, warm.alpha(0.75));
            }
            SceneKind::GrassBlockDay => {
                s = s
                    .rect([0.0, 0.0, w, 6.0], Color::srgb_u8(0x6F, 0xAF, 0x3A))
                    .rect(
                        [0.0, 6.0, w, h - 6.0],
                        Color::srgb_u8(0x8B, 0x5A, 0x2B).alpha(0.45),
                    );
            }
            SceneKind::GrassBlockNight => {
                s = s
                    .rect([0.0, 0.0, w, 6.0], Color::srgb_u8(0x3B, 0x66, 0x33))
                    .rect(
                        [0.0, 6.0, w, h - 6.0],
                        Color::srgb_u8(0x2B, 0x21, 0x18).alpha(0.55),
                    );
            }
            SceneKind::PicnicDay | SceneKind::PicnicNight => {
                let stripe = key.alpha(0.24);
                s = s
                    .rect([0.0, 0.0, w, 5.0], stripe)
                    .rect([0.0, 10.0, w, 5.0], stripe)
                    .rect([8.0, 0.0, 6.0, h], stripe)
                    .rect([24.0, 0.0, 6.0, h], stripe);
            }
            SceneKind::Starry => {
                for (px, py, r) in [
                    (10.0, 6.0, 1.4),
                    (w * 0.45, 5.0, 1.2),
                    (w - 12.0, 7.0, 1.8),
                    (w * 0.72, 14.0, 1.1),
                ] {
                    s = dot(s, px, py, r, warm.alpha(0.9));
                }
            }
            SceneKind::CityLights => {
                s = s
                    .rect(
                        [4.0, h - 10.0, 7.0, 10.0],
                        Color::srgb_u8(0x16, 0x1E, 0x2E).alpha(0.65),
                    )
                    .rect(
                        [13.0, h - 14.0, 8.0, 14.0],
                        Color::srgb_u8(0x1B, 0x25, 0x38).alpha(0.65),
                    )
                    .rect([6.0, h - 7.0, 2.0, 2.0], warm.alpha(0.9))
                    .rect([16.0, h - 11.0, 2.0, 2.0], accent.alpha(0.9));
            }
            SceneKind::MidnightViolet => {
                s = s.rect([0.0, 0.0, w, h * 0.5], accent.alpha(0.24));
                s = dot(s, w - 12.0, 7.0, 3.5, warm.alpha(0.75));
            }
            _ => {}
        }
        s
    })
    .a11y_hidden()
    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
}

#[allow(clippy::too_many_arguments)]
fn render_scheme_swatch_card(
    key: &str,
    label: &str,
    pixel_exclusive: bool,
    swatch_theme: &Theme,
    active: bool,
    host_theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_pick: impl Fn(&mut GoodMorningAppState) + Clone + 'static,
) -> El {
    // Rich miniature scene/card color swatch previewing scenery hints, surface, key/accent, and ink
    let mini_radius = if host_theme.is_pixel() { 0.0 } else { 8.0 };
    let mini_card = el()
        .a11y_hidden()
        .w_full()
        .h(30.0)
        .fill(swatch_theme.canvas)
        .border(1.0, swatch_theme.line)
        .radius(mini_radius)
        .clip_rounded(mini_radius)
        .child(swatch_scenery_overlay(swatch_theme))
        .child(
            row()
                .w_full()
                .h_full()
                .px(6.0)
                .py(5.0)
                .items_center()
                .gap(5.0)
                .child(
                    // Mini elevated paper card inside the scenic canvas
                    col()
                        .grow(1.0)
                        .h_full()
                        .px(4.0)
                        .py(3.0)
                        .gap(2.5)
                        .fill(swatch_theme.surface.alpha(0.94))
                        .border(1.0, swatch_theme.line)
                        .radius(if host_theme.is_pixel() { 0.0 } else { 4.0 })
                        .child(
                            el().w_frac(0.68)
                                .h(3.5)
                                .fill(swatch_theme.ink.alpha(0.78))
                                .radius(if host_theme.is_pixel() { 0.0 } else { 2.0 }),
                        )
                        .child(
                            el().w_frac(0.45)
                                .h(2.5)
                                .fill(swatch_theme.muted.alpha(0.65))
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
    if pixel_exclusive {
        lbl_row = lbl_row.child(
            Badge::new(ui_locale.pick("Pixel", "像素"), host_theme, ui_locale)
                .tone(BadgeTone::Neutral)
                .build(),
        );
    }
    if active {
        lbl_row = lbl_row.child(settings_check_icon(
            host_theme.accent,
            host_theme.is_pixel(),
        ));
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
                .child(
                    text(title)
                        .w_full()
                        .min_w(0.0)
                        .font(theme.font_body_strong())
                        .color(theme.ink)
                        .wrap(),
                )
                .child(
                    text(subtitle)
                        .w_full()
                        .min_w(0.0)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .wrap(),
                ),
        )
        .child(settings_arrow_icon(theme.muted, theme.is_pixel()));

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
