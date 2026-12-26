//! Top-level responsive Morning/Evening/Live/Offline Briefing view (`gm_briefing::view`).
//!
//! Includes:
//! - Atmospheric GoodMorning scene backdrops (`MorningSky` clouds, `Starry`, `GrassBlock`, `Picnic`, etc.),
//! - Sticky reading progress bar (`ProgressBar`),
//! - Desk scene 54-frame APNG hero + greeting/opening + 7-day `week_days` switcher + Generate/Regenerate/Recover controls,
//! - Read-only Offline snapshot banner (`saved_day_label` + `saved_time`, zero mutating controls),
//! - Waiting Room & Live Progressive Preview (queued position pill + `resolved`/`planned` progress + section plan chips + `inline_reveal`),
//! - Balanced Equal-Height Bento Grid (`>= 840pt` 2-column paired bands, `< 840pt` 1-column mobile),
//! - Floating/Header Mobile Section Picker (`DrawerSheet` with `modal(true, ...)` + `Escape` dismiss).

use gm_core::appearance::EditionKind;
use gm_core::briefing::{
    BriefingJob, BriefingSection, PreviewPlanItem, SectionLayoutHint, WeekDayChip,
};
use gm_ui::assets::{self, AssetRegistry};
use gm_ui::motion;
use gm_ui::theme::{SceneKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, BentoCard, ButtonKind, DrawerSheet, EmptyState, FilterPill,
    LoadingSkeleton, ProgressBar, SurfaceCard, TactileButton, TextInputBox, ThemedScrollPane,
    ToastBanner,
};
use rune::{Color, Cx, El, ImageFilter, SurfaceFit, col, el, row, spacer, text};

use crate::blocks::render_section_blocks;
use crate::checkin::render_checkin_card;
use crate::state::{BriefingAction, BriefingSource, BriefingViewState, tr, tr_args, tr_or};

/// Breakpoint (logical points) separating 2-column desktop bento bands from 1-column mobile layout.
pub const DESKTOP_BREAKPOINT: f32 = 840.0;

/// Renders the complete Morning, Evening, Live Preview, Waiting Room, or Offline Briefing view.
pub fn briefing_view<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    cx: &mut Cx<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let (vw, _vh) = cx.window_size();
    let is_desktop = vw >= DESKTOP_BREAKPOINT;
    let reduced_motion = state
        .reduced_motion_override
        .unwrap_or_else(|| cx.is_reduced_motion());
    let theme = state.resolved_theme();
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let sections = state.sections();

    cx.foreground(theme.ink);
    cx.focus_ring(2.0, 2.0, theme.focus_ring);
    cx.press_on_return();

    // Main vertical document content inside scroll pane
    let page_pad = if is_desktop { 22.0 } else { 12.0 };
    let mut doc = col()
        .key("briefing-doc")
        .w_full()
        .max_w(1180.0)
        .min_w(0.0)
        .pl(page_pad)
        .pr(if is_desktop { page_pad } else { 18.0 })
        .py(if is_desktop { 14.0 } else { 12.0 })
        .gap(if is_desktop { 14.0 } else { 12.0 });

    // 1. Offline Snapshot Read-Only Banner (zero mutating controls anywhere when offline!)
    if let BriefingSource::Offline(snap) = &state.source {
        doc = doc.child(render_offline_banner(snap, &theme, locale, ui_locale));
    }

    // 2. Pending action / toast feedback strip
    if let Some(pending) = &state.pending_action {
        doc = doc.child(
            ToastBanner::new("briefing-pending-toast", pending, &theme, ui_locale)
                .tone(BadgeTone::Accent)
                .reduced_motion(reduced_motion)
                .build(None::<fn(&mut S)>, None::<fn(&mut S)>),
        );
    } else if let Some((msg, tone)) = &state.toast {
        let l_dismiss = lens.clone();
        doc = doc.child(
            ToastBanner::new("briefing-feedback-toast", msg, &theme, ui_locale)
                .tone(*tone)
                .reduced_motion(reduced_motion)
                .build(
                    None::<fn(&mut S)>,
                    Some(move |s: &mut S| l_dismiss(s).toast = None),
                ),
        );
    }

    // 3. Header & Desk Scene Hero + Week-day Switcher + Action Bar
    doc = doc.child(render_hero_card(
        state,
        assets,
        &theme,
        is_desktop,
        reduced_motion,
        lens.clone(),
        on_action.clone(),
    ));

    // 4. Optional Regenerate-with-note inline panel (only when online & open)
    if state.regenerate_panel_open && !state.is_offline() {
        doc = doc.child(render_regenerate_panel(
            state,
            &theme,
            reduced_motion,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // 5. Waiting Room / Live Preview Status Strip / Error Banner
    match &state.source {
        BriefingSource::Error(err_msg) => {
            doc = doc.child(render_error_state(
                err_msg,
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                state.edition_kind(),
                on_action.clone(),
            ));
        }
        BriefingSource::WaitingRoom {
            kind,
            job,
            queued_position,
            queued_depth,
            can_generate,
            ..
        } => {
            doc = doc.child(render_waiting_room(
                *kind,
                job.as_deref(),
                *queued_position,
                *queued_depth,
                *can_generate,
                &[],
                0,
                0,
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        BriefingSource::LivePreview(prev) => {
            doc = doc.child(render_waiting_room(
                prev.kind,
                Some(&prev.job),
                None,
                None,
                false,
                &prev.plan,
                prev.resolved,
                prev.planned,
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        BriefingSource::Edition(ed) if ed.missing && sections.is_empty() => {
            doc = doc.child(render_waiting_room(
                ed.kind,
                ed.status.as_ref(),
                None,
                None,
                ed.can_generate,
                &[],
                0,
                0,
                &theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        _ => {}
    }

    // 6. Active Evening Check-in Form (when online & active)
    if let Some(checkin) = state.active_checkin() {
        doc = doc.child(render_checkin_card(
            checkin,
            state,
            &theme,
            reduced_motion,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // 7. Balanced Equal-Height Bento Sections Grid
    if !sections.is_empty() {
        let is_progressive = matches!(state.source, BriefingSource::LivePreview(_));
        doc = doc.child(render_bento_sections(
            sections,
            state,
            &theme,
            is_desktop,
            reduced_motion,
            is_progressive,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // 8. Closing Editorial Sign-off
    let closing = state.closing().trim();
    if !closing.is_empty() {
        doc = doc.child(
            el().key("briefing-closing")
                .w_full()
                .py(12.0)
                .center()
                .child(
                    text(closing)
                        .font(theme.font_subtitle(ui_locale))
                        .color(theme.muted)
                        .wrap(),
                ),
        );
    }

    // Add bottom padding on narrow viewports so floating jump button never obscures closing copy
    if !is_desktop && !sections.is_empty() {
        doc = doc.child(el().h(52.0).w_full().a11y_hidden());
    }

    // Wrap centered document inside ThemedScrollPane
    let centered_doc = col().w_full().min_w(0.0).items_center().child(doc);

    let scroll_pane = ThemedScrollPane::new("briefing-scroll", &theme).build(centered_doc);

    // Top sticky reading progress bar
    let progress_strip = el()
        .key("briefing-progress-strip")
        .w_full()
        .px(if is_desktop { 12.0 } else { 6.0 })
        .py(4.0)
        .fill(theme.surface.alpha(0.92))
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.line)
        .child(
            ProgressBar::flex(state.reading_progress, &theme)
                .key("briefing-reading-progress")
                .label(&tr(locale, "Reading progress"))
                .height(6.0)
                .build(),
        );

    let main_shell = col()
        .key("briefing-shell")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .child(progress_strip)
        .child(scroll_pane);

    let mut root = el()
        .key("briefing-root")
        .w_full()
        .h_full()
        .fill(theme.canvas);

    // Subtle atmospheric scene backdrop
    if let Some(reg) = assets {
        root = attach_scene_backdrop(root, &theme, reg);
    }

    root = root.child(main_shell);

    // Floating Mobile Section Picker trigger (when sections exist and drawer is closed)
    if !sections.is_empty() && !state.section_picker_open && !is_desktop {
        let l_open = lens.clone();
        let jump_lbl = format!("{} ({})", tr(locale, "Sections"), sections.len());
        root = root.child(
            el().key("briefing-mobile-jump-wrap")
                .pin(None, None, Some(14.0), Some(14.0))
                .child(
                    TactileButton::new(
                        "briefing-mobile-sections-fab",
                        &jump_lbl,
                        &theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Primary)
                    .a11y_label(&tr(locale, "Open section picker"))
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        l_open(s).section_picker_open = true;
                    }),
                ),
        );
    }

    // Section Picker DrawerSheet (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss!)
    if state.section_picker_open && !sections.is_empty() {
        root = root.child(render_section_picker_drawer(
            sections,
            state,
            &theme,
            reduced_motion,
            lens,
            on_action,
        ));
    }

    root
}

// ---------------------------------------------------------------------------
// Scene Backdrop
// ---------------------------------------------------------------------------

fn attach_scene_backdrop(mut root: El, t: &Theme, reg: &AssetRegistry) -> El {
    match t.scene {
        SceneKind::PicnicDay => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .pixels_tile(reg.scene_picnic_day.pixels(), [64.0, 64.0])
                    .image_filter(ImageFilter::Nearest),
            );
        }
        SceneKind::PicnicNight => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .pixels_tile(reg.scene_picnic_night.pixels(), [64.0, 64.0])
                    .image_filter(ImageFilter::Nearest),
            );
        }
        SceneKind::Starry => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .opacity(0.60)
                    .pixels_fit(reg.scene_starry.pixels(), SurfaceFit::Fill),
            );
        }
        SceneKind::CityLights => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .opacity(0.55)
                    .pixels_fit(reg.scene_city_lights.pixels(), SurfaceFit::Fill),
            );
        }
        SceneKind::MorningSky => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), None)
                    .w_full()
                    .h(320.0)
                    .opacity(0.45)
                    .mask_fade_y(0.0, 140.0)
                    .pixels_fit(reg.morning_clouds.pixels(), SurfaceFit::Fill)
                    .image_filter(ImageFilter::Linear),
            );
        }
        SceneKind::FirstLight => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), None)
                    .w_full()
                    .h(280.0)
                    .opacity(0.45)
                    .mask_fade_y(0.0, 120.0)
                    .pixels_fit(reg.scene_first_light.pixels(), SurfaceFit::Fill),
            );
        }
        SceneKind::GrassBlockDay => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), None)
                    .w_full()
                    .h(240.0)
                    .opacity(0.40)
                    .mask_fade_y(0.0, 120.0)
                    .pixels_fit(reg.scene_grass_block_day.pixels(), SurfaceFit::Fill)
                    .image_filter(ImageFilter::Nearest),
            );
        }
        SceneKind::GrassBlockNight => {
            root = root.child(
                el().key("bg-scene")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), Some(0.0), None)
                    .w_full()
                    .h(240.0)
                    .opacity(0.42)
                    .mask_fade_y(0.0, 120.0)
                    .pixels_fit(reg.scene_grass_block_night.pixels(), SurfaceFit::Fill)
                    .image_filter(ImageFilter::Nearest),
            );
        }
        _ => {}
    }
    root
}

// ---------------------------------------------------------------------------
// Offline Banner & Hero Card
// ---------------------------------------------------------------------------

fn render_offline_banner(
    snap: &gm_core::briefing::OfflineSnapshotResponse,
    theme: &Theme,
    locale: gm_core::appearance::Locale,
    ui_locale: gm_ui::theme::Locale,
) -> El {
    let saved_info = format!(
        "{} · {} {}",
        tr_or(locale, "Saved offline copy", "已保存的离线副本"),
        snap.saved_day_label,
        snap.saved_time
    );
    SurfaceCard::new(theme)
        .key("briefing-offline-banner")
        .padding(12.0)
        .shadow(false)
        .accent_bar(theme.warning)
        .build_with(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(8.0)
                .child(
                    Badge::new(&tr_or(locale, "Offline", "离线"), theme, ui_locale)
                        .tone(BadgeTone::Warning)
                        .build(),
                )
                .child(
                    text(&saved_info)
                        .font(theme.font_body_strong())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    Badge::new(&tr_or(locale, "Read-only", "只读"), theme, ui_locale)
                        .tone(BadgeTone::Neutral)
                        .build(),
                ),
        )
        .w_full()
}

#[allow(clippy::too_many_arguments)]
fn render_hero_card<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let kind = state.edition_kind();
    let is_night = kind.is_night();
    let is_offline = state.is_offline();

    // Desk scene APNG box
    let desk_sz = if is_desktop { 96.0 } else { 76.0 };
    let desk_box = {
        let frame = el()
            .key("briefing-desk-scene")
            .size(desk_sz, desk_sz)
            .fill(theme.wash)
            .border(
                if theme.is_pixel() {
                    theme.pixel_unit
                } else {
                    1.0
                },
                if theme.is_pixel() {
                    theme.outline
                } else {
                    theme.line
                },
            )
            .radius(if theme.is_pixel() { 0.0 } else { 14.0 })
            .clip_rounded(if theme.is_pixel() { 0.0 } else { 14.0 });
        if let Some(reg) = assets
            && let Some(apng) = reg.desk_apng(is_night)
        {
            frame.child(assets::animated_apng_el(
                apng,
                &reg.desk_anim,
                SurfaceFit::Fill,
            ))
        } else {
            frame.center().child(
                text(if is_night { "☾" } else { "☀" })
                    .font(theme.font_heading(ui_locale, 22.0))
                    .color(theme.accent),
            )
        }
    };

    // Metadata badges: Morning/Evening + Date + Prepared time
    let edition_title = match kind {
        EditionKind::Gm => tr(locale, "Morning briefing"),
        EditionKind::Gn => tr(locale, "Evening briefing"),
    };
    let mut meta_row = row().w_full().flex_wrap().items_center().gap(6.0).child(
        Badge::new(&edition_title, theme, ui_locale)
            .tone(BadgeTone::Accent)
            .build(),
    );
    if !state.date().is_empty() {
        meta_row = meta_row.child(Badge::new(state.date(), theme, ui_locale).build());
    }
    if let BriefingSource::Edition(ed) = &state.source
        && let Some(pt) = ed.prepared_time.as_deref().filter(|s| !s.is_empty())
    {
        let lbl = tr_args(locale, "Prepared at {time}", &[("time", pt)]);
        meta_row = meta_row.child(Badge::new(&lbl, theme, ui_locale).build());
    }

    let greeting_text = {
        let g = state.greeting().trim();
        if g.is_empty() {
            edition_title.clone()
        } else {
            g.to_string()
        }
    };

    let mut copy_col = col().grow(1.0).min_w(0.0).gap(6.0).child(meta_row).child(
        text(&greeting_text)
            .key("briefing-greeting")
            .font(theme.font_wordmark(ui_locale))
            .color(theme.ink)
            .wrap(),
    );

    let opening = state.opening().trim();
    if !opening.is_empty() {
        copy_col = copy_col.child(
            text(opening)
                .key("briefing-opening")
                .font(theme.font_subtitle(ui_locale))
                .color(theme.muted)
                .wrap(),
        );
    }

    // Action controls row (mutating controls strictly omitted when offline!)
    let mut actions_row = row().w_full().flex_wrap().items_center().gap(8.0);
    let show_header_sections_btn = is_desktop && !state.sections().is_empty();
    let has_actions = !is_offline || show_header_sections_btn;

    if !is_offline {
        if let BriefingSource::Edition(ed) = &state.source {
            if ed.missing && ed.can_generate {
                let cb = on_action.clone();
                actions_row = actions_row.child(
                    TactileButton::new(
                        "briefing-generate-btn",
                        &tr_or(locale, "Generate", "生成简报"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Primary)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| cb(s, BriefingAction::Generate { kind })),
                );
            }
            if ed.can_regenerate {
                let l_reg = lens.clone();
                actions_row = actions_row.child(
                    TactileButton::new(
                        "briefing-regenerate-btn",
                        &tr_or(locale, "Regenerate", "重新生成"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Secondary)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        let st = l_reg(s);
                        st.regenerate_panel_open = !st.regenerate_panel_open;
                    }),
                );
            }
            if let Some(job) = &ed.status
                && job.recovery.is_some()
                && let Some(job_id) = job.id.clone()
            {
                let cb = on_action.clone();
                actions_row = actions_row.child(
                    TactileButton::new(
                        "briefing-recover-btn",
                        &tr_or(locale, "Recover", "恢复"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Secondary)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        cb(
                            s,
                            BriefingAction::Recover {
                                job_id: job_id.clone(),
                            },
                        );
                    }),
                );
            }
        }

        // Quick chat shortcut chip
        let cb_chat = on_action.clone();
        actions_row = actions_row.child(
            ActionChip::new(
                "briefing-quick-chat-btn",
                &tr_or(locale, "Ask secretary", "问问秘书"),
                theme,
                ui_locale,
            )
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| cb_chat(s, BriefingAction::OpenQuickChat { prompt: None })),
        );
    }

    // Section picker button on desktop (mobile uses the floating FAB at bottom-right)
    if show_header_sections_btn {
        let l_pick = lens.clone();
        let sec_lbl = format!("{} ({})", tr(locale, "Sections"), state.sections().len());
        actions_row = actions_row.child(
            TactileButton::new("briefing-section-picker-btn", &sec_lbl, theme, ui_locale)
                .kind(ButtonKind::Compact)
                .a11y_label(&tr_or(locale, "Open section picker", "打开章节目录"))
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    l_pick(s).section_picker_open = true;
                }),
        );
    }

    if has_actions {
        copy_col = copy_col.child(actions_row);
    }

    let hero_top = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(if is_desktop { 16.0 } else { 10.0 })
        .child(desk_box)
        .child(copy_col);

    let mut hero_stack = col().w_full().min_w(0.0).gap(12.0).child(hero_top);

    // 7-day switcher chips (online editions only)
    let week_days = state.week_days();
    if !week_days.is_empty() && !is_offline {
        hero_stack = hero_stack.child(render_week_days_bar(
            week_days,
            kind,
            theme,
            ui_locale,
            reduced_motion,
            on_action,
        ));
    }

    SurfaceCard::new(theme)
        .key("briefing-hero-card")
        .padding(if is_desktop { 14.0 } else { 12.0 })
        .gap(10.0)
        .elevated(true)
        .build_with(hero_stack)
        .w_full()
}

fn render_week_days_bar<S: 'static>(
    days: &[WeekDayChip],
    kind: EditionKind,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut bar = row()
        .key("briefing-week-days")
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(6.0);
    for (idx, chip) in days.iter().enumerate() {
        let date = chip.date.clone();
        let cb = on_action.clone();
        let label = if chip.ready && !chip.selected {
            format!("{} •", chip.label)
        } else {
            chip.label.clone()
        };
        bar = bar.child(
            FilterPill::new(
                &format!("week-day-{idx}"),
                &label,
                chip.selected,
                theme,
                ui_locale,
            )
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                cb(
                    s,
                    BriefingAction::SelectWeekDay {
                        date: date.clone(),
                        kind,
                    },
                );
            }),
        );
    }
    bar
}

fn render_regenerate_panel<S: 'static>(
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let date = state.date().to_string();
    let kind = state.edition_kind();

    let l_input = lens.clone();
    let l_cancel = lens.clone();
    let l_submit = lens;
    let cb = on_action;

    SurfaceCard::new(theme)
        .key("briefing-regenerate-panel")
        .padding(14.0)
        .accent_bar(theme.accent)
        .build_with(
            col()
                .w_full()
                .gap(10.0)
                .child(
                    TextInputBox::new(
                        "briefing-regenerate-note",
                        &tr(locale, "Regeneration note"),
                        &tr(locale, "Optional note for your secretary..."),
                        &state.regenerate_note,
                        theme,
                    )
                    .field_label(&tr(locale, "Regenerate briefing"))
                    .build(move |s: &mut S| &mut l_input(s).regenerate_note),
                )
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(8.0)
                        .child(spacer())
                        .child(
                            TactileButton::new(
                                "briefing-regenerate-cancel",
                                &tr(locale, "Cancel"),
                                theme,
                                ui_locale,
                            )
                            .kind(ButtonKind::Secondary)
                            .reduced_motion(reduced_motion)
                            .build(move |s: &mut S| l_cancel(s).regenerate_panel_open = false),
                        )
                        .child(
                            TactileButton::new(
                                "briefing-regenerate-confirm",
                                &tr(locale, "Regenerate"),
                                theme,
                                ui_locale,
                            )
                            .kind(ButtonKind::Primary)
                            .reduced_motion(reduced_motion)
                            .build(move |s: &mut S| {
                                let st = l_submit(s);
                                let note = st.regenerate_note.text.trim().to_string();
                                st.regenerate_panel_open = false;
                                cb(
                                    s,
                                    BriefingAction::Regenerate {
                                        date: date.clone(),
                                        kind,
                                        note,
                                    },
                                );
                            }),
                        ),
                ),
        )
        .w_full()
}

// ---------------------------------------------------------------------------
// Waiting Room & Progressive Live Preview Banner
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_waiting_room<S: 'static>(
    kind: EditionKind,
    job: Option<&BriefingJob>,
    queued_position: Option<u32>,
    queued_depth: Option<u32>,
    can_generate: bool,
    plan: &[PreviewPlanItem],
    resolved: usize,
    planned: usize,
    theme: &Theme,
    locale: gm_core::appearance::Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut body = col().w_full().min_w(0.0).gap(10.0);

    // Status heading & queued pill
    let status_text = job
        .and_then(|j| j.step_label.as_deref().or(j.label.as_deref()))
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if queued_position.is_some() {
                tr(locale, "Waiting in queue...")
            } else if planned > 0 {
                tr(locale, "Writing your briefing...")
            } else if can_generate {
                tr(locale, "No briefing prepared for this day yet.")
            } else {
                tr(locale, "Preparing your briefing...")
            }
        });

    let mut head = row().w_full().flex_wrap().items_center().gap(8.0).child(
        text(&status_text)
            .font(theme.font_body_strong())
            .color(theme.ink)
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
    );

    if let Some(pos) = queued_position {
        let queue_lbl = match queued_depth {
            Some(depth) if depth > 1 => {
                let d_str = depth.to_string();
                format!(
                    "{} · #{pos} · {}",
                    tr(locale, "In queue"),
                    tr_args(locale, "{depth} waiting", &[("depth", &d_str)])
                )
            }
            _ => format!("{} · #{pos}", tr(locale, "In queue")),
        };
        head = head.child(
            Badge::new(&queue_lbl, theme, ui_locale)
                .tone(BadgeTone::Warning)
                .build(),
        );
    }

    if planned > 0 {
        head = head.child(
            Badge::new(&format!("{resolved}/{planned}"), theme, ui_locale)
                .tone(BadgeTone::Accent)
                .build(),
        );
    }
    body = body.child(head);

    // Live progress bar
    let frac = if planned > 0 {
        (resolved as f32 / planned as f32).clamp(0.05, 1.0)
    } else if let Some(p) = job.and_then(|j| j.progress) {
        (p as f32).clamp(0.0, 1.0)
    } else if queued_position.is_some() {
        0.12
    } else {
        0.0
    };
    if frac > 0.0 || planned > 0 || queued_position.is_some() {
        body = body.child(
            ProgressBar::flex(frac, theme)
                .key("briefing-gen-progress")
                .label(&tr(locale, "Briefing generation progress"))
                .height(10.0)
                .build(),
        );
    }

    // Planned section status chips (`ready` / `pending` / `failed` / `skipped`)
    if !plan.is_empty() {
        let mut plan_row = row().w_full().flex_wrap().items_center().gap(6.0);
        for item in plan {
            let (sym, tone) = match item.state.as_str() {
                "ready" => ("✓", BadgeTone::Success),
                "failed" | "error" => ("!", BadgeTone::Danger),
                "skipped" => ("–", BadgeTone::Neutral),
                _ => ("…", BadgeTone::Accent),
            };
            let lbl = format!("{sym} {}", item.title);
            plan_row = plan_row.child(Badge::new(&lbl, theme, ui_locale).tone(tone).build());
        }
        body = body.child(plan_row);
    }

    // Generate / Recover CTA or calm skeleton
    if let Some(j) = job
        && j.recovery.is_some()
        && let Some(job_id) = j.id.clone()
    {
        let cb = on_action;
        body = body.child(
            TactileButton::new(
                "waiting-recover-btn",
                &tr(locale, "Recover"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                cb(
                    s,
                    BriefingAction::Recover {
                        job_id: job_id.clone(),
                    },
                );
            }),
        );
    } else if can_generate && job.is_none() && queued_position.is_none() {
        let cb = on_action;
        body = body.child(
            TactileButton::new(
                "waiting-generate-btn",
                &tr(locale, "Generate briefing"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| cb(s, BriefingAction::Generate { kind })),
        );
    } else if resolved == 0 && planned > 0 {
        body = body.child(LoadingSkeleton::new("waiting-skeleton", 3, theme).build());
    }

    SurfaceCard::new(theme)
        .key("briefing-waiting-card")
        .padding(14.0)
        .gap(10.0)
        .accent_bar(theme.accent)
        .build_with(body)
        .w_full()
}

fn render_error_state<S: 'static>(
    message: &str,
    theme: &Theme,
    locale: gm_core::appearance::Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    kind: EditionKind,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let cb = on_action;
    EmptyState::new(
        "briefing-error-state",
        &tr(locale, "Could not load briefing"),
        message,
        theme,
        ui_locale,
    )
    .build(
        None,
        Some(
            TactileButton::new(
                "briefing-retry-btn",
                &tr(locale, "Try again"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| cb(s, BriefingAction::Generate { kind })),
        ),
    )
}

// ---------------------------------------------------------------------------
// Balanced Equal-Height Bento Grid
// ---------------------------------------------------------------------------

fn section_is_wide(section: &BriefingSection) -> bool {
    matches!(
        section.layout_hint,
        SectionLayoutHint::Band | SectionLayoutHint::Strip
    ) || section.section_type == "weather"
        || section.section_type == "celebration"
}

fn section_accent_color(section: &BriefingSection, theme: &Theme) -> Color {
    match section.section_type.as_str() {
        "weather" => theme.chart.temp_warm,
        "celebration" => theme.warm,
        "schedule" => theme.key,
        "tasks" | "nice-to-do" => theme.success,
        "attention" => theme.warning,
        "news" => theme.chart.rain_bar,
        "stocks" => theme.accent,
        _ => theme.accent,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_single_section_card<S: 'static>(
    section: &BriefingSection,
    state: &BriefingViewState,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    progressive: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let ui_locale = state.ui_locale();
    let sec_key = format!("briefing-section-{}", section.index);

    let eyebrow = match section.title_date_human.as_deref() {
        Some(d) if !d.trim().is_empty() => format!("{:02} · {d}", section.number),
        _ => format!("{:02}", section.number),
    };

    let body = render_section_blocks(
        section,
        state,
        theme,
        is_desktop,
        reduced_motion,
        lens,
        on_action,
    );

    let mut card_builder = BentoCard::new(&section.title, theme, ui_locale)
        .key(&sec_key)
        .eyebrow(&eyebrow)
        .accent_bar(section_accent_color(section, theme))
        .padding(if is_desktop { 16.0 } else { 12.0 });

    if !section.open_count_label.trim().is_empty() {
        card_builder = card_builder.badge(&section.open_count_label, BadgeTone::Accent);
    }

    let mut card = card_builder.build(body).w_full();
    if progressive {
        card = card.transition(motion::inline_reveal(reduced_motion));
        if !reduced_motion {
            card = card.animated_changes();
        }
    }
    card
}

#[allow(clippy::too_many_arguments)]
fn render_bento_sections<S: 'static>(
    sections: &[BriefingSection],
    state: &BriefingViewState,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    progressive: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let gap = if is_desktop { 16.0 } else { 12.0 };
    let mut grid = col()
        .key("briefing-bento-grid")
        .w_full()
        .min_w(0.0)
        .gap(gap);

    if !is_desktop {
        for section in sections {
            grid = grid.child(render_single_section_card(
                section,
                state,
                theme,
                false,
                reduced_motion,
                progressive,
                lens.clone(),
                on_action.clone(),
            ));
        }
        return grid;
    }

    // Desktop (>= 840pt): Full-width bands for wide sections; paired equal-height 2-col rows
    // for companion column sections using CSS Grid `equal_columns(2)`.
    let mut pending_col: Option<&BriefingSection> = None;
    let mut band_idx = 0usize;

    for section in sections {
        if section_is_wide(section) {
            if let Some(left) = pending_col.take() {
                grid = grid.child(render_single_section_card(
                    left,
                    state,
                    theme,
                    true,
                    reduced_motion,
                    progressive,
                    lens.clone(),
                    on_action.clone(),
                ));
            }
            grid = grid.child(render_single_section_card(
                section,
                state,
                theme,
                true,
                reduced_motion,
                progressive,
                lens.clone(),
                on_action.clone(),
            ));
        } else if let Some(left) = pending_col.take() {
            band_idx += 1;
            let paired_row = el()
                .key(format!("briefing-bento-pair-{band_idx}"))
                .w_full()
                .min_w(0.0)
                .equal_columns(2)
                .gap(gap)
                .child(render_single_section_card(
                    left,
                    state,
                    theme,
                    true,
                    reduced_motion,
                    progressive,
                    lens.clone(),
                    on_action.clone(),
                ))
                .child(render_single_section_card(
                    section,
                    state,
                    theme,
                    true,
                    reduced_motion,
                    progressive,
                    lens.clone(),
                    on_action.clone(),
                ));
            grid = grid.child(paired_row);
        } else {
            pending_col = Some(section);
        }
    }

    if let Some(trailing) = pending_col {
        grid = grid.child(render_single_section_card(
            trailing,
            state,
            theme,
            true,
            reduced_motion,
            progressive,
            lens,
            on_action,
        ));
    }

    grid
}

// ---------------------------------------------------------------------------
// Section Picker DrawerSheet
// ---------------------------------------------------------------------------

fn render_section_picker_drawer<S: 'static>(
    sections: &[BriefingSection],
    state: &BriefingViewState,
    theme: &Theme,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let total = sections.len().max(1);

    let mut list = col().w_full().min_w(0.0).gap(6.0);
    for (pos, sec) in sections.iter().enumerate() {
        let is_current = state.current_section == sec.index;
        let sec_idx = sec.index;
        let sec_key = format!("briefing-section-{sec_idx}");
        let label = format!("{:02} · {}", sec.number, sec.title);
        let l_jump = lens.clone();
        let cb_jump = on_action.clone();
        let frac = if total <= 1 {
            1.0
        } else {
            pos as f32 / (total - 1) as f32
        };

        let btn = TactileButton::new(
            &format!("section-picker-item-{sec_idx}"),
            &label,
            theme,
            ui_locale,
        )
        .kind(ButtonKind::Secondary)
        .active(is_current)
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| {
            let st = l_jump(s);
            st.current_section = sec_idx;
            st.section_picker_open = false;
            st.set_reading_progress(frac);
            cb_jump(s, BriefingAction::ScrollToSection(sec_idx));
        })
        .w_full()
        .chain_on_press(move |_s: &mut S, tx: &mut rune::Tx| {
            tx.scroll_into_view(sec_key.clone());
        });

        list = list.child(btn);
    }

    let scroll_list = ThemedScrollPane::new("section-picker-scroll", theme)
        .max_h(360.0)
        .build(list);

    let l_close = lens;
    DrawerSheet::new(
        "briefing-section-picker-drawer",
        &tr_or(locale, "Jump to section", "跳转到章节"),
        theme,
        ui_locale,
    )
    .focus_return("briefing-section-picker-btn")
    .max_w(440.0)
    .reduced_motion(reduced_motion)
    .build(
        move |s: &mut S| {
            l_close(s).section_picker_open = false;
        },
        scroll_list,
    )
}
