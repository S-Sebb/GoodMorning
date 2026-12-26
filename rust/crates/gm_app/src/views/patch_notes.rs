//! Patch Notes / "What's new" release history modal (`gm_app::views::patch_notes`).
//!
//! Renders `PatchNotesDocument` (`assets/web/patch-notes.json`) inside a `DrawerSheet`
//! (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss) with version selector chips,
//! localized EN / `zh-CN` release titles and categorized bullets, and `MarkReleaseSeen`
//! emission on open.

use gm_core::appearance::Locale;
use gm_ui::assets::AssetRegistry;
use gm_ui::theme::Theme;
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, DrawerSheet, LoadingSkeleton, TactileButton, ThemedScrollPane,
};
use rune::{El, col, el, row, spacer, text};

use crate::state::GoodMorningAppState;
use crate::{tr, tr_or};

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
    let max_w = (viewport.0 - 24.0).clamp(280.0, 580.0);
    let body_max_h = (viewport.1 * 0.56).clamp(180.0, 440.0);

    let title = tr_or(locale, "What's new", "更新日志");
    let notes = &state.patch_notes.document.notes;
    let selected = state.patch_notes.selected_note();

    let mut content = col().w_full().min_w(0.0).gap(12.0);

    // Clean horizontally scrollable single-row version picker strip (no orphan wrapped button)
    if !notes.is_empty() {
        let mut versions_row = row()
            .key("patch-notes-versions")
            .items_center()
            .py(2.0)
            .gap(6.0);
        for note in notes.iter().take(8) {
            let active = selected.is_some_and(|sel| sel.version == note.version);
            let ver = note.version.clone();
            let lbl = format!("v{}", note.version);
            versions_row = versions_row.child(
                TactileButton::new(
                    &format!("patch-ver-{}", note.version),
                    &lbl,
                    theme,
                    ui_locale,
                )
                .kind(if active {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Compact
                })
                .active(active)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut GoodMorningAppState| {
                    s.patch_notes.selected_version = Some(ver.clone());
                }),
            );
        }
        let version_scroll = el()
            .key("patch-notes-versions-scroll")
            .w_full()
            .min_w(0.0)
            .scroll_x()
            .scroll_edge_fade(16.0)
            .child(versions_row.pr(if notes.len() > 4 { 26.0 } else { 0.0 }));

        if notes.len() > 4 {
            // Subtle right-edge gradient scrim + chevron cue so older versions remain clearly
            // discoverable on both GPU and CpuPainter renderers.
            let fade_hint = el()
                .key("patch-notes-versions-fade")
                .a11y_hidden()
                .pin(None, Some(0.0), Some(0.0), Some(0.0))
                .w(30.0)
                .linear_gradient(
                    std::f32::consts::FRAC_PI_2,
                    [(0.0, theme.surface.alpha(0.0)), (1.0, theme.surface)],
                )
                .child(
                    el().pin(None, Some(0.0), Some(3.0), Some(0.0))
                        .center()
                        .child(
                            text(if theme.is_pixel() { ">" } else { "›" })
                                .font(theme.font_caption())
                                .color(theme.muted),
                        ),
                );
            content = content.child(
                el().key("patch-notes-versions-wrap")
                    .w_full()
                    .min_w(0.0)
                    .child(version_scroll)
                    .child(fade_hint),
            );
        } else {
            content = content.child(version_scroll);
        }
    }

    // Selected version card
    let mut reader = col()
        .key("patch-notes-reader")
        .w_full()
        .min_w(0.0)
        .gap(12.0);
    if let Some(note) = selected {
        reader = reader
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(
                        text(&note.date)
                            .font(theme.font_caption())
                            .color(theme.muted),
                    )
                    .child(spacer())
                    .child(
                        Badge::new(&tr_or(locale, "Beta", "测试版"), theme, ui_locale)
                            .tone(BadgeTone::Neutral)
                            .build(),
                    ),
            )
            .child(
                text(note.title_for(locale))
                    .font(theme.font_display(ui_locale, 20.0))
                    .color(theme.ink)
                    .wrap(),
            );

        for group in &note.changes {
            let bullets = group.bullets_for(locale);
            if bullets.is_empty() {
                continue;
            }
            let tone = match group.category.as_str() {
                "Added" => BadgeTone::Success,
                "Fixed" => BadgeTone::Warning,
                _ => BadgeTone::Accent,
            };
            let mut g_card = col()
                .w_full()
                .min_w(0.0)
                .items_start()
                .padding(12.0)
                .gap(8.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
                .child(
                    Badge::new(&tr(locale, &group.category), theme, ui_locale)
                        .tone(tone)
                        .build(),
                );
            for bullet in bullets {
                g_card = g_card.child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .gap(8.0)
                        .child(text("•").font(theme.font_body_strong()).color(theme.accent))
                        .child(
                            text(bullet)
                                .font(theme.font_body())
                                .color(theme.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                );
            }
            reader = reader.child(g_card);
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

    content = content.child(
        ThemedScrollPane::new("patch-notes-scroll", theme)
            .max_h(body_max_h)
            .build(reader),
    );

    // Status footer
    let latest_ver = state.patch_notes.latest_version().unwrap_or("—");
    let status_text = match locale {
        Locale::En => format!("You're up to date · v{latest_ver}"),
        Locale::ZhCn => format!("已是最新版本 · v{latest_ver}"),
    };
    content = content
        .child(el().w_full().h(1.0).fill(theme.line).a11y_hidden())
        .child(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    text(status_text)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .grow(1.0)
                        .min_w(0.0),
                )
                .child(
                    TactileButton::new(
                        "patch-notes-dismiss",
                        &tr(locale, "Dismiss"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Primary)
                    .reduced_motion(reduced_motion)
                    .build(|s: &mut GoodMorningAppState| s.close_overlay()),
                ),
        );

    DrawerSheet::new("patch-notes-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
        .focus_return("top-whats-new-btn")
        .reduced_motion(reduced_motion)
        .build(|s: &mut GoodMorningAppState| s.close_overlay(), content)
}
