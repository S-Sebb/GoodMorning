//! Patch Notes / "What's new" release history modal (`gm_app::views::patch_notes`).
//!
//! Renders `PatchNotesDocument` (`assets/web/patch-notes.json`) inside a `DrawerSheet`
//! (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss) with a compact version picker menu,
//! date beside version, plain `Changed` / `Fixed` / `Added` headings, and `MarkReleaseSeen`
//! emission on open.

use gm_ui::assets::AssetRegistry;
use gm_ui::theme::Theme;
use gm_ui::widgets::{ButtonKind, DrawerSheet, LoadingSkeleton, TactileButton, ThemedScrollPane};
use rune::a11y::Action as A11yAction;
use rune::{Cursor, El, col, el, row, text};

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
    let max_w = (viewport.0 - 24.0).clamp(280.0, 560.0);
    let body_max_h = (viewport.1 - 205.0).clamp(180.0, 560.0);

    let title = tr_or(locale, "What's new", "更新日志");
    let notes = &state.patch_notes.document.notes;
    let selected = state.patch_notes.selected_note();
    let menu_open = state.patch_notes.version_menu_open;

    let mut content = col().w_full().min_w(0.0).gap(10.0);

    // Compact version picker + date beside version (no wall of version pills)
    if let Some(note) = selected {
        let mut ver_bar = row()
            .key("patch-notes-versions")
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(10.0);
        if notes.len() > 1 {
            let caret = if menu_open { "▴" } else { "▾" };
            let btn_lbl = format!("v{} {caret}", note.version);
            ver_bar = ver_bar.child(
                TactileButton::new("patch-notes-version-toggle", &btn_lbl, theme, ui_locale)
                    .kind(ButtonKind::Compact)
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
        ver_bar = ver_bar.child(
            text(&note.date)
                .font(theme.font_caption())
                .color(theme.muted),
        );
        content = content.child(ver_bar);

        if menu_open && notes.len() > 1 {
            let mut menu_list = col()
                .key("patch-notes-version-menu")
                .w_full()
                .min_w(0.0)
                .px(6.0)
                .py(4.0)
                .gap(2.0);
            for item in notes.iter() {
                let active = item.version == note.version;
                let ver = item.version.clone();
                let ver_a = ver.clone();
                let opt = el()
                    .key(format!("patch-ver-{}", item.version))
                    .role("button")
                    .label(format!("v{} · {}", item.version, item.date))
                    .checked(active)
                    .focusable(true)
                    .w_full()
                    .min_h(36.0)
                    .px(8.0)
                    .py(6.0)
                    .hit()
                    .cursor(Cursor::Pointer)
                    .hover_brightness(1.04)
                    .focus_ring(2.0, 1.0, theme.focus_ring)
                    .on_press(move |s: &mut GoodMorningAppState| {
                        s.patch_notes.selected_version = Some(ver.clone());
                        s.patch_notes.version_menu_open = false;
                    })
                    .on_a11y_action(
                        move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                            if action == A11yAction::Click {
                                s.patch_notes.selected_version = Some(ver_a.clone());
                                s.patch_notes.version_menu_open = false;
                                true
                            } else {
                                false
                            }
                        },
                    )
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .gap(8.0)
                            .child(
                                text(format!("v{}", item.version))
                                    .font(if active {
                                        theme.font_body_strong()
                                    } else {
                                        theme.font_body()
                                    })
                                    .color(if active { theme.accent } else { theme.ink }),
                            )
                            .child(
                                text(&item.date)
                                    .font(theme.font_caption())
                                    .color(theme.muted),
                            ),
                    );
                menu_list = menu_list.child(opt);
            }
            let menu_max_h = (viewport.1 * 0.36).clamp(140.0, 260.0);
            let menu_shell = el()
                .w_full()
                .min_w(0.0)
                .fill(theme.wash)
                .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
                .child(
                    ThemedScrollPane::new("patch-notes-version-scroll", theme)
                        .max_h(menu_max_h)
                        .reduced_motion(reduced_motion)
                        .build(menu_list),
                );
            content = content.child(menu_shell);
        }
    }

    // Selected version notes — plain category headings (`Changed`, `Fixed`, `Added`), no nested boxes
    let mut reader = col()
        .key("patch-notes-reader")
        .w_full()
        .min_w(0.0)
        .gap(12.0);
    if let Some(note) = selected {
        reader = reader.child(
            text(note.title_for(locale))
                .font(theme.font_display(ui_locale, 19.5))
                .color(theme.ink)
                .wrap(),
        );

        for group in &note.changes {
            let bullets = group.bullets_for(locale);
            if bullets.is_empty() {
                continue;
            }
            let mut g_col = col().w_full().min_w(0.0).gap(6.0).child(
                text(tr(locale, &group.category))
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted),
            );
            for bullet in bullets {
                g_col = g_col.child(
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
            reader = reader.child(g_col);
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
            .reduced_motion(reduced_motion)
            .build(reader),
    );

    DrawerSheet::new("patch-notes-modal", &title, theme, ui_locale)
        .max_w(max_w)
        .centered(viewport.0 >= 840.0)
        .focus_return("top-whats-new-btn")
        .reduced_motion(reduced_motion)
        .build(
            |s: &mut GoodMorningAppState| {
                s.patch_notes.version_menu_open = false;
                s.close_overlay();
            },
            content,
        )
}
