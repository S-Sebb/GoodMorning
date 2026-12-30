//! Patch Notes / "What's new" release history modal (`gm_app::views::patch_notes`).
//!
//! Renders `PatchNotesDocument` (`assets/web/patch-notes.json`) inside a `DrawerSheet`
//! (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss): a tinted release banner with the
//! version picker, one card per change category, and an Older / Newer footer.

use gm_core::appearance::Locale;
use gm_core::format::validate_iso_date;
use gm_ui::assets::AssetRegistry;
use gm_ui::theme::Theme;
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, DrawerSheet, LoadingSkeleton, TactileButton, ThemedScrollPane,
    attach_flat_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, Shape, TextStyle, canvas_with, col, el, row, spacer, text};

use crate::state::GoodMorningAppState;
use crate::{tr, tr_or};

/// Below this viewport width the picker puts each release title under its version.
const NARROW_W: f32 = 560.0;
/// Below this viewport height (e.g. a phone in landscape) the whole sheet scrolls, because the
/// fixed banner and footer would leave no room for the notes.
const SHORT_H: f32 = 600.0;

/// `2026-12-21` as `Dec 21, 2026` / `2026年12月21日`. Anything else comes back unchanged.
fn format_release_date(iso: &str, locale: Locale) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parse = || {
        let date = validate_iso_date(iso).ok()?;
        let year: u32 = date[..4].parse().ok()?;
        let month: usize = date[5..7].parse().ok()?;
        let day: u32 = date[8..].parse().ok()?;
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let last_day = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if day > last_day {
            return None;
        }
        Some(match locale {
            Locale::En => format!("{} {day}, {year}", MONTHS[month - 1]),
            Locale::ZhCn => format!("{year}年{month}月{day}日"),
        })
    };
    parse().unwrap_or_else(|| iso.to_string())
}

/// Drops the emoji that ends many release titles. Pixel fonts have no glyphs for them.
fn strip_trailing_emoji(title: &str) -> &str {
    let stripped = title.trim_end_matches(|c: char| {
        c.is_whitespace()
            || matches!(c, '\u{200D}' | '\u{20E3}' | '\u{FE0E}' | '\u{FE0F}')
            || matches!(u32::from(c), 0x2300..=0x23FF | 0x2600..=0x27BF | 0x2B00..=0x2BFF)
            || matches!(u32::from(c), 0x1F000..=0x1FAFF)
    });
    if stripped.is_empty() { title } else { stripped }
}

fn category_tone(category: &str) -> BadgeTone {
    match category {
        "Added" | "New" => BadgeTone::Success,
        "Changed" | "Improved" => BadgeTone::Accent,
        "Fixed" | "Security" => BadgeTone::Warning,
        _ => BadgeTone::Neutral,
    }
}

fn select_version(s: &mut GoodMorningAppState, version: &str) {
    s.patch_notes.selected_version = Some(version.to_string());
    s.patch_notes.version_menu_open = false;
}

/// Big and small four-point star, the grown-up sibling of the header's "What's new" sparkle.
fn sparkle_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(5)
                .view_box(20.0, 20.0)
                .rect([6.0, 4.0, 2.0, 14.0], color)
                .rect([0.0, 10.0, 14.0, 2.0], color)
                .rect([4.0, 8.0, 6.0, 6.0], color)
                .rect([16.0, 0.0, 2.0, 6.0], color)
                .rect([14.0, 2.0, 6.0, 2.0], color)
        } else {
            Shape::with_capacity(2)
                .view_box(20.0, 20.0)
                .fill_svg(
                    "M8 4 Q8.9 10.1 15 11 Q8.9 11.9 8 18 Q7.1 11.9 1 11 Q7.1 10.1 8 4 Z",
                    color,
                )
                .fill_svg(
                    "M16 1 Q16.4 3.6 19 4 Q16.4 4.4 16 7 Q15.6 4.4 13 4 Q15.6 3.6 16 1 Z",
                    color,
                )
        }
    })
    .a11y_hidden()
    .size(20.0, 20.0)
}

/// Flat framed panel: a rounded hairline card in Soft, a notched frame in Pixel.
fn framed(panel: El, theme: &Theme, fill: Color, line: Color, radius: f32) -> El {
    if theme.is_pixel() {
        attach_flat_notched_frame(panel, fill, theme.outline, theme.pixel_unit)
    } else {
        panel.fill(fill).border(1.0, line).radius(radius)
    }
}

/// Renders the Patch Notes ("What's new") modal drawer (`DrawerSheet`).
pub fn patch_notes_modal(
    state: &GoodMorningAppState,
    theme: &Theme,
    _assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_pixel = theme.is_pixel();
    let narrow = viewport.0 < NARROW_W;
    let short = viewport.1 < SHORT_H;
    let max_w = (viewport.0 - 24.0).clamp(280.0, 560.0);
    let body_max_h = (viewport.1 - 205.0).clamp(180.0, 560.0);

    let title = tr_or(locale, "What's new", "更新日志");
    let notes = &state.patch_notes.document.notes;
    let selected = state.patch_notes.selected_note();
    let selected_idx = selected
        .and_then(|note| notes.iter().position(|n| n.version == note.version))
        .unwrap_or(0);
    let menu_open = state.patch_notes.version_menu_open && notes.len() > 1;

    let ver_font = TextStyle {
        size: 14.5,
        ..theme.font_body_strong()
    };
    let bullet_font = TextStyle {
        size: 14.5,
        line_height: if short { 20.5 } else { 23.0 },
        ..theme.font_body()
    };

    let mut content = col().w_full().min_w(0.0).gap(if short { 8.0 } else { 12.0 });
    if !short {
        content = content.shrink().min_h(0.0);
    }

    // Release banner: version picker, date and headline
    if let Some(note) = selected {
        let mut ver_bar = row()
            .key("patch-notes-versions")
            .w_full()
            .min_w(0.0)
            .items_center()
            .flex_wrap()
            .gap(8.0)
            .child(sparkle_icon(theme.accent, is_pixel));
        if notes.len() > 1 {
            let caret = if menu_open { "▴" } else { "▾" };
            let btn_lbl = format!("v{} {caret}", note.version);
            let a11y_lbl = format!(
                "{} · v{}",
                tr_or(locale, "Choose version", "选择版本"),
                note.version
            );
            ver_bar = ver_bar.child(
                TactileButton::new("patch-notes-version-toggle", &btn_lbl, theme, ui_locale)
                    .kind(ButtonKind::Compact)
                    .a11y_label(&a11y_lbl)
                    .active(menu_open)
                    .reduced_motion(reduced_motion)
                    .build(|s: &mut GoodMorningAppState| {
                        s.patch_notes.version_menu_open = !s.patch_notes.version_menu_open;
                    }),
            );
        } else {
            ver_bar = ver_bar.child(
                text(format!("v{}", note.version))
                    .font(theme.font_body_strong())
                    .color(theme.ink),
            );
        }
        if selected_idx == 0 {
            ver_bar = ver_bar.child(
                Badge::new(&tr_or(locale, "Latest", "最新"), theme, ui_locale)
                    .tone(BadgeTone::Accent)
                    .build(),
            );
        }
        ver_bar = ver_bar.child(spacer()).child(
            text(format_release_date(&note.date, locale))
                .font(theme.font_caption())
                .color(theme.muted),
        );

        let headline = note.title_for(locale);
        let hero = framed(
            col()
                .key("patch-notes-hero")
                .w_full()
                .min_w(0.0)
                .py(if short { 8.0 } else { 14.0 })
                .pl(if short { 16.0 } else { 20.0 })
                .pr(if short { 12.0 } else { 14.0 })
                .gap(if short { 4.0 } else { 10.0 }),
            theme,
            theme.accent_wash,
            theme.accent.alpha(0.35),
            14.0,
        );
        let (bar_x, bar_y, bar_r) = if is_pixel {
            (theme.pixel_unit * 2.0, theme.pixel_unit * 2.0, 0.0)
        } else {
            (6.0, if short { 8.0 } else { 14.0 }, 999.0)
        };
        content = content.child(
            hero.child(
                el().key("patch-notes-hero-bar")
                    .a11y_hidden()
                    .pin(Some(bar_x), Some(bar_y), None, Some(bar_y))
                    .w(4.0)
                    .radius(bar_r)
                    .fill(theme.accent),
            )
            .child(ver_bar)
            .child(
                text(if is_pixel {
                    strip_trailing_emoji(headline)
                } else {
                    headline
                })
                .font(theme.font_display(
                    ui_locale,
                    if short {
                        17.0
                    } else if narrow {
                        19.0
                    } else {
                        22.0
                    },
                ))
                .color(theme.ink)
                .wrap(),
            ),
        );
    }

    if menu_open {
        let mut menu_list = col()
            .key("patch-notes-version-menu")
            .w_full()
            .min_w(0.0)
            .padding(6.0)
            .gap(2.0);
        for (idx, item) in notes.iter().enumerate() {
            let active = idx == selected_idx;
            let date = format_release_date(&item.date, locale);
            let item_title = strip_trailing_emoji(item.title_for(locale));
            let ver = item.version.clone();
            let ver_a = ver.clone();
            let ver_text = text(format!("v{}", item.version))
                .font(ver_font)
                .color(if active {
                    theme.accent_badge_ink
                } else {
                    theme.ink
                });
            let date_text = text(date.clone()).font(theme.font_meta()).color(if active {
                theme.ink
            } else {
                theme.muted
            });
            let title_text = text(item_title)
                .font(theme.font_caption())
                .color(if active { theme.ink } else { theme.muted })
                .min_w(0.0)
                .truncate();
            let line = if narrow {
                col()
                    .w_full()
                    .min_w(0.0)
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(8.0)
                            .child(ver_text)
                            .child(spacer())
                            .child(date_text),
                    )
                    .child(title_text.w_full())
            } else {
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(10.0)
                    .child(ver_text.w(66.0))
                    .child(title_text.grow(1.0))
                    .child(date_text)
            };
            let opt = el()
                .key(format!("patch-ver-{}", item.version))
                .role("button")
                .label(format!("v{} · {item_title} · {date}", item.version))
                .checked(active)
                .focusable(true)
                .w_full()
                .min_h(if narrow { 44.0 } else { 36.0 })
                .pl(10.0)
                .pr(16.0)
                .py(6.0)
                .items_center()
                .fill(if active {
                    theme.accent_wash
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(if active {
                    theme.accent_wash
                } else {
                    theme.wash
                })
                .radius(if is_pixel { 0.0 } else { 8.0 })
                .hit()
                .cursor(Cursor::Pointer)
                .focus_ring(2.0, -2.0, theme.focus_ring)
                .on_press(move |s: &mut GoodMorningAppState| select_version(s, &ver))
                .on_a11y_action(
                    move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                        let click = action == A11yAction::Click;
                        if click {
                            select_version(s, &ver_a);
                        }
                        click
                    },
                )
                .child(line);
            menu_list = menu_list.child(opt);
        }
        let menu_max_h = (viewport.1 * 0.36).clamp(140.0, 300.0);
        let frame_pad = if is_pixel { theme.pixel_unit } else { 1.0 };
        content = content.child(
            framed(
                col().w_full().min_w(0.0).padding(frame_pad),
                theme,
                theme.field,
                theme.line,
                12.0,
            )
            .child(
                ThemedScrollPane::new("patch-notes-version-scroll", theme)
                    .max_h(menu_max_h)
                    .reduced_motion(reduced_motion)
                    .build(menu_list),
            ),
        );
    }

    // One card per change category
    let mut reader = col()
        .key("patch-notes-reader")
        .w_full()
        .min_w(0.0)
        .gap(if short { 8.0 } else { 10.0 });
    if let Some(note) = selected {
        for (idx, group) in note.changes.iter().enumerate() {
            let bullets = group.bullets_for(locale);
            if bullets.is_empty() {
                continue;
            }
            let tone = category_tone(&group.category);
            let dot = match tone {
                BadgeTone::Success => theme.success,
                BadgeTone::Accent => theme.accent,
                BadgeTone::Warning => theme.warning,
                _ => theme.muted,
            };
            let mut list = col().w_full().min_w(0.0).gap(if short { 6.0 } else { 10.0 });
            for bullet in bullets {
                list = list.child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .items_start()
                        .gap(10.0)
                        .child(
                            el().a11y_hidden()
                                .size(6.0, 6.0)
                                .mt(if short { 7.5 } else { 8.5 })
                                .radius(if is_pixel { 0.0 } else { 3.0 })
                                .fill(dot),
                        )
                        .child(
                            text(bullet)
                                .font(bullet_font)
                                .color(theme.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                );
            }
            reader = reader.child(
                framed(
                    col()
                        .key(format!("patch-notes-group-{idx}"))
                        .w_full()
                        .min_w(0.0)
                        .padding(if short { 10.0 } else { 14.0 })
                        .gap(if short { 6.0 } else { 10.0 }),
                    theme,
                    theme.field,
                    theme.line,
                    12.0,
                )
                .child(
                    row().w_full().child(
                        Badge::new(&tr(locale, &group.category), theme, ui_locale)
                            .tone(tone)
                            .build(),
                    ),
                )
                .child(list),
            );
        }
    } else if state.patch_notes.loading {
        reader = reader.child(LoadingSkeleton::new("patch-notes-skeleton", 3, theme).build());
    } else if let Some(err) = state.patch_notes.error.as_deref() {
        reader = reader
            .child(text(err).font(theme.font_body()).color(theme.danger).wrap())
            .child(
                row().w_full().child(
                    TactileButton::new(
                        "patch-notes-retry",
                        &tr_or(locale, "Try again", "重试"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Secondary)
                    .reduced_motion(reduced_motion)
                    .build(|s: &mut GoodMorningAppState| s.reload_patch_notes()),
                ),
            );
    } else {
        reader = reader.child(
            text(tr_or(
                locale,
                "No release notes available yet.",
                "暂无更新日志。",
            ))
            .font(theme.font_body())
            .color(theme.muted),
        );
    }

    // Keyed per release, so stepping to another one starts at its top. A short window scrolls the
    // whole sheet instead of nesting a second scroll area inside it.
    let version = selected.map_or("none", |n| n.version.as_str());
    let body_key = format!("patch-notes-modal-body-{version}");
    if short {
        content = content.child(reader);
    } else {
        content = content.child(
            el().key(format!("patch-notes-page-{version}"))
                .w_full()
                .min_w(0.0)
                .shrink()
                .min_h(0.0)
                .child(
                    ThemedScrollPane::new("patch-notes-scroll", theme)
                        .max_h(body_max_h)
                        .reduced_motion(reduced_motion)
                        .build(reader.pr(14.0)),
                )
                .child(
                    canvas_with({
                        let bg = theme.surface_elevated;
                        move |[w, h], _| {
                            if w <= 0.0 || h <= 0.0 {
                                return Shape::new();
                            }
                            let steps = 6;
                            let sh = h / steps as f32;
                            let mut s = Shape::with_capacity(steps);
                            for i in 0..steps {
                                let t = (i + 1) as f32 / steps as f32;
                                s = s.rect([0.0, i as f32 * sh, w, sh + 0.5], bg.alpha(t * 0.92));
                            }
                            s
                        }
                    })
                    .a11y_hidden()
                    .pin(Some(0.0), None, Some(12.0), Some(0.0))
                    .h(18.0),
                ),
        );
    }

    let mut sheet = DrawerSheet::new("patch-notes-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
        .body_scrolls(short)
        .focus_return("top-whats-new-btn")
        .reduced_motion(reduced_motion);

    if short {
        sheet = sheet.body_key(&body_key).edge_fade(16.0);
    }

    // `notes` is newest first: older is the next index, newer the previous one.
    if selected.is_some() && notes.len() > 1 {
        let step = |key: &str, label: String, a11y: String, target: Option<usize>| {
            let version = target.and_then(|i| notes.get(i)).map(|n| n.version.clone());
            TactileButton::new(key, &label, theme, ui_locale)
                .kind(ButtonKind::Compact)
                .a11y_label(&a11y)
                .enabled(version.is_some())
                .reduced_motion(reduced_motion)
                .build(move |s: &mut GoodMorningAppState| {
                    if let Some(version) = &version {
                        select_version(s, version);
                    }
                })
        };
        sheet = sheet.footer(
            row()
                .key("patch-notes-footer")
                .w_full()
                .items_center()
                .gap(8.0)
                .child(step(
                    "patch-notes-older",
                    tr_or(locale, "← Older", "← 更早版本"),
                    tr_or(locale, "Older version", "更早版本"),
                    Some(selected_idx + 1),
                ))
                .child(spacer())
                .child(
                    text(format!("{} / {}", selected_idx + 1, notes.len()))
                        .key("patch-notes-position")
                        .font(theme.font_meta())
                        .color(theme.muted),
                )
                .child(spacer())
                .child(step(
                    "patch-notes-newer",
                    tr_or(locale, "Newer →", "较新版本 →"),
                    tr_or(locale, "Newer version", "较新版本"),
                    selected_idx.checked_sub(1),
                )),
        );
    }

    sheet.build(
        |s: &mut GoodMorningAppState| {
            s.patch_notes.version_menu_open = false;
            s.close_overlay();
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_dates_read_naturally_and_fall_back_to_the_raw_string() {
        assert_eq!(
            format_release_date("2026-12-21", Locale::En),
            "Dec 21, 2026"
        );
        assert_eq!(
            format_release_date("2026-02-05", Locale::ZhCn),
            "2026年2月5日"
        );
        assert_eq!(
            format_release_date("2028-02-29", Locale::En),
            "Feb 29, 2028"
        );
        for raw in [
            "",
            "soon",
            "2026-13-01",
            "2026-00-10",
            "2026-12",
            "2026-12-21-1",
            "2026-2-5",
            "2026-02-31",
            "2026-02-29",
            "2100-02-29",
            "2026-04-31",
            "2026-12-00",
            " 2026-12-21",
        ] {
            assert_eq!(format_release_date(raw, Locale::En), raw);
        }
    }

    #[test]
    fn no_bundled_release_title_keeps_an_emoji_after_stripping() {
        assert_eq!(strip_trailing_emoji("Photo fix 🖼️"), "Photo fix");
        assert_eq!(strip_trailing_emoji("修复上传 🌤️"), "修复上传");
        assert_eq!(strip_trailing_emoji("✨"), "✨");
        for note in &crate::state::bundled_patch_notes().notes {
            for title in [&note.title_en, &note.title_zh] {
                let clean = strip_trailing_emoji(title);
                assert!(
                    !clean
                        .chars()
                        .any(|c| c == '\u{FE0F}' || u32::from(c) >= 0x1F000),
                    "{title}"
                );
            }
        }
    }
}
