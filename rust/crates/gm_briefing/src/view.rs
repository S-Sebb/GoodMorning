//! Top-level responsive Morning/Evening/Live/Offline Briefing view (`gm_briefing::view`).
//!
//! Includes:
//! - Atmospheric GoodMorning scene backdrops (`MorningSky` clouds, `Starry`, `GrassBlock`, `Picnic`, etc.),
//! - Scroll-driven hairline reading progress bar (hidden when at top / non-scrollable),
//! - Desk scene 54-frame APNG hero (paused under `prefers_reduced_motion`), compact 1-row 7-col
//!   phone week strip, uniform header controls,
//! - Read-only Offline snapshot banner (`saved_day_label` + `saved_time`, zero mutating controls),
//! - Waiting Room & Live Progressive Preview (queued position pill, scaled `0..100` `job.progress`,
//!   section plan chips, `inline_reveal`, plus generation-time `job.forms` & `job.permissions`),
//! - Balanced Equal-Height Bento Grid (`>= 840pt` 2-column paired bands, `< 840pt` 1-column mobile),
//! - Floating/Header Section Picker (`DrawerSheet` with `modal(true, ...)` + `Escape` dismiss,
//!   hidden when `< 2` sections, with generous bottom clearance on phones).

use gm_core::appearance::{EditionKind, Locale};
use gm_core::briefing::{
    BriefingJob, BriefingSection, PreviewPlanItem, SectionLayoutHint, WeekDayChip,
};
use gm_ui::assets::{self, AssetRegistry};
use gm_ui::motion;
use gm_ui::theme::{SceneKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, BentoCard, ButtonKind, DrawerSheet, EmptyState, FilterPill, LoadingSkeleton,
    ProgressBar, SurfaceCard, TactileButton, ThemedScrollPane, ToastBanner,
};
use rune::{
    Color, Cursor, Cx, El, ImageFilter, ScrollPos, ScrollSpec, SurfaceFit, col, el, row, text,
};

use crate::blocks::render_section_blocks;
use crate::checkin::{render_checkin_card, render_job_form_card, render_permission_card};
use crate::state::{BriefingAction, BriefingSource, BriefingViewState, tr, tr_args, tr_or};

/// Breakpoint (logical points) separating 2-column desktop bento bands from 1-column mobile layout.
pub const DESKTOP_BREAKPOINT: f32 = 840.0;

/// Localizes section `open_count_label` (e.g. `"1 open"` -> `"1 项待办"` in `zh-CN`).
fn localize_open_count(locale: Locale, open_count: usize, raw_label: &str) -> String {
    if raw_label.trim().is_empty() {
        return String::new();
    }
    if locale == Locale::En {
        return raw_label.to_string();
    }
    if open_count > 0 {
        format!("{open_count} 项待办")
    } else {
        tr(locale, raw_label)
    }
}

/// Splits a week-day chip label like `"Sun, Oct 4"` or `"10月4日 周日"` into compact `(top, bottom)`
/// lines for the 1-row 7-column phone week strip.
fn compact_day_parts(chip: &WeekDayChip) -> (String, String) {
    let day_num = chip
        .date
        .rsplit('-')
        .next()
        .map(|d| d.trim_start_matches('0').to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| chip.label.clone());
    // English: "Sun, Oct 4" -> ("Sun", "4")
    if let Some((weekday, _)) = chip.label.split_once(',') {
        return (weekday.trim().to_string(), day_num);
    }
    // Chinese: "10月4日 周日" -> ("周日", "4")
    if let Some((_, weekday)) = chip.label.rsplit_once(' ') {
        return (weekday.trim().to_string(), day_num);
    }
    (chip.label.clone(), day_num)
}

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
    let show_section_picker = sections.len() >= 2;

    if reduced_motion && let Some(reg) = assets {
        reg.desk_anim.pause();
    }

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
    let waiting_room_shown = matches!(
        &state.source,
        BriefingSource::WaitingRoom { .. } | BriefingSource::LivePreview(_)
    ) || matches!(&state.source, BriefingSource::Edition(ed) if ed.missing && sections.is_empty());

    doc = doc.child(render_hero_card(
        state,
        assets,
        &theme,
        is_desktop,
        show_section_picker,
        waiting_room_shown,
        reduced_motion,
        lens.clone(),
        on_action.clone(),
    ));

    // 4. Waiting Room / Live Preview Status Strip / Error Banner
    match &state.source {
        BriefingSource::Error {
            kind,
            date,
            message,
        } => {
            doc = doc.child(render_error_state(
                message,
                *kind,
                date.clone(),
                &theme,
                locale,
                ui_locale,
                reduced_motion,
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

    // 5. Active Evening Check-in Form (when online & active)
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

    // 6. Generation-time `job.forms` and `job.permissions` (when online)
    if let Some(job) = state.active_job() {
        let job_id = job.id.as_deref().unwrap_or("");
        for perm in &job.permissions {
            doc = doc.child(render_permission_card(
                job_id,
                perm,
                state,
                &theme,
                reduced_motion,
                lens.clone(),
                on_action.clone(),
            ));
        }
        for form in state.pending_job_forms() {
            doc = doc.child(render_job_form_card(
                job_id,
                form,
                state,
                &theme,
                reduced_motion,
                lens.clone(),
                on_action.clone(),
            ));
        }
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

    // Generous bottom clearance on mobile when the floating section FAB is shown so it never
    // obscures the last card, weather legend, or AQI pill.
    if !is_desktop && show_section_picker {
        doc = doc.child(el().h(72.0).w_full().a11y_hidden());
    }

    // Scrollable viewport bound directly to `state.reading_progress` via `on_scroll_offset_state`
    let l_scroll = lens.clone();
    let centered_doc = col().w_full().min_w(0.0).items_center().child(doc);

    let scroll_pane = col()
        .key("briefing-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset_state(move |s: &mut S, pos: ScrollPos, _tx: &mut rune::Tx| {
            let max_y = pos.max[1];
            let frac = if max_y > 1.0 {
                (pos.offset[1] / max_y).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let st = l_scroll(s);
            if (st.reading_progress - frac).abs() > 0.005 {
                st.set_reading_progress(frac);
            }
        })
        .child(centered_doc);

    // Sleek borderless hairline reading progress bar — hidden when at top (0.0) / non-scrollable
    let mut main_shell = col()
        .key("briefing-shell")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0);

    if state.reading_progress > 0.005 {
        let pct = f64::from((state.reading_progress * 100.0).round());
        main_shell = main_shell.child(
            el().key("briefing-reading-progress")
                .role("progressbar")
                .label(tr_or(locale, "Reading progress", "阅读进度"))
                .range_value(pct, 0.0, 100.0)
                .w_full()
                .h(3.0)
                .fill(theme.line.alpha(0.35))
                .child(
                    el().w_frac(state.reading_progress.clamp(0.0, 1.0))
                        .h_full()
                        .fill(theme.accent),
                ),
        );
    }

    main_shell = main_shell.child(scroll_pane);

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

    // Floating Mobile Section Picker trigger (only when >= 2 sections and drawer is closed)
    if show_section_picker && !state.section_picker_open && !is_desktop {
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
                    .a11y_label(&tr_or(locale, "Open section picker", "打开章节目录"))
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        l_open(s).section_picker_open = true;
                    }),
                ),
        );
    }

    // Section Picker DrawerSheet (`modal(true, ...)` + `drawer_rise` + `Escape` dismiss!)
    if state.section_picker_open && show_section_picker {
        root = root.child(render_section_picker_drawer(
            sections,
            state,
            &theme,
            is_desktop,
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
    locale: Locale,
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
    show_section_picker: bool,
    waiting_room_shown: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let kind = state.edition_kind();
    let is_night = kind.is_night();
    let is_offline = state.is_offline();

    // Desk scene APNG box — generously framed on desktop and phone
    let desk_sz = if is_desktop { 104.0 } else { 84.0 };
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

    // Uniform-height compact action controls row (mutating controls strictly omitted offline,
    // and Generate/Recover avoided here when already rendered in the Waiting Room card!)
    let mut actions_row = row().w_full().flex_wrap().items_center().gap(8.0);
    let show_header_sections_btn = is_desktop && show_section_picker;
    let has_actions = !is_offline || show_header_sections_btn;

    if !is_offline {
        if let BriefingSource::Edition(ed) = &state.source {
            if !waiting_room_shown && ed.missing && ed.can_generate {
                let cb = on_action.clone();
                actions_row = actions_row.child(
                    TactileButton::new(
                        "briefing-generate-btn",
                        &tr_or(locale, "Generate", "生成简报"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Compact)
                    .active(true)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| cb(s, BriefingAction::Generate { kind })),
                );
            }
            if ed.can_regenerate {
                let date_owned = ed.date.clone();
                let cb = on_action.clone();
                actions_row = actions_row.child(
                    TactileButton::new(
                        "briefing-regenerate-btn",
                        &tr_or(locale, "Regenerate", "重新生成"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Compact)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        cb(
                            s,
                            BriefingAction::Regenerate {
                                date: date_owned.clone(),
                                kind,
                            },
                        );
                    }),
                );
            }
            if !waiting_room_shown
                && let Some(job) = &ed.status
                && let Some(rec) = job.recovery.as_deref().filter(|s| !s.trim().is_empty())
                && let Some(job_id) = job.id.clone()
            {
                let cb = on_action.clone();
                actions_row = actions_row.child(
                    TactileButton::new("briefing-recover-btn", &tr(locale, rec), theme, ui_locale)
                        .kind(ButtonKind::Compact)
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

        let cb_chat = on_action.clone();
        actions_row = actions_row.child(
            TactileButton::new(
                "briefing-quick-chat-btn",
                &tr_or(locale, "Ask secretary", "问问秘书"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Compact)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| cb_chat(s, BriefingAction::OpenQuickChat { prompt: None })),
        );
    }

    if show_header_sections_btn {
        let l_pick = lens;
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

    // 7-day switcher strip (online editions only; compact 1-row 7-col strip on phones!)
    let week_days = state.week_days();
    if !week_days.is_empty() && !is_offline {
        hero_stack = hero_stack.child(render_week_days_bar(
            week_days,
            kind,
            is_desktop,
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
    is_desktop: bool,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    if is_desktop {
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
        return bar;
    }

    // Compact 1-row N-column phone week strip (weekday stacked over day number)
    let cols = days.len().clamp(1, 7);
    let mut strip = el()
        .key("briefing-week-days")
        .w_full()
        .equal_columns(cols)
        .gap(4.0);
    for (idx, chip) in days.iter().enumerate() {
        let (weekday, day_num) = compact_day_parts(chip);
        let date = chip.date.clone();
        let cb = on_action.clone();
        let fg = if chip.selected {
            theme.key_ink
        } else {
            theme.ink
        };
        let sub_fg = if chip.selected {
            theme.key_ink.alpha(0.85)
        } else {
            theme.muted
        };
        let bg = if chip.selected {
            theme.key
        } else {
            theme.field
        };
        let border_c = if chip.selected {
            theme.key
        } else if theme.is_pixel() {
            theme.outline
        } else {
            theme.line
        };
        let r = if theme.is_pixel() { 0.0 } else { 10.0 };

        let mut cell = col()
            .key(format!("week-day-{idx}"))
            .role("button")
            .label(chip.label.clone())
            .checked(chip.selected)
            .focusable(true)
            .w_full()
            .min_w(0.0)
            .py(6.0)
            .px(2.0)
            .gap(1.0)
            .items_center()
            .fill(bg)
            .border(
                if theme.is_pixel() {
                    theme.pixel_unit
                } else {
                    1.0
                },
                border_c,
            )
            .radius(r)
            .hit()
            .cursor(Cursor::Pointer)
            .focus_ring(2.0, 1.0, theme.focus_ring)
            .on_press(move |s: &mut S| {
                cb(
                    s,
                    BriefingAction::SelectWeekDay {
                        date: date.clone(),
                        kind,
                    },
                );
            })
            .child(
                text(&weekday)
                    .font(theme.font_badge(ui_locale))
                    .color(sub_fg),
            )
            .child(text(&day_num).font(theme.font_body_strong()).color(fg));

        if chip.ready && !chip.selected {
            cell = cell.child(
                el().a11y_hidden()
                    .size(4.0, 4.0)
                    .fill(theme.accent)
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 }),
            );
        }
        strip = strip.child(cell);
    }
    strip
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
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut body = col().w_full().min_w(0.0).gap(10.0);

    let status_text = job
        .and_then(|j| j.step_label.as_deref().or(j.label.as_deref()))
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if queued_position.is_some() {
                tr_or(locale, "Waiting in queue...", "正在排队等待生成...")
            } else if planned > 0 {
                tr_or(locale, "Writing your briefing...", "正在撰写你的简报...")
            } else if can_generate {
                tr_or(
                    locale,
                    "No briefing prepared for this day yet.",
                    "这一天还没有生成简报。",
                )
            } else {
                tr_or(locale, "Preparing your briefing...", "正在准备你的简报...")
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

    // Live progress bar: `job.progress` arrives as a 0..100 percentage from the server!
    let frac = if planned > 0 {
        (resolved as f32 / planned as f32).clamp(0.05, 1.0)
    } else if let Some(p) = job.and_then(|j| j.progress) {
        ((p as f32) / 100.0).clamp(0.0, 1.0)
    } else if queued_position.is_some() {
        0.12
    } else {
        0.0
    };
    if frac > 0.0 || planned > 0 || queued_position.is_some() {
        body = body.child(
            ProgressBar::flex(frac, theme)
                .key("briefing-gen-progress")
                .label(&tr_or(
                    locale,
                    "Briefing generation progress",
                    "简报生成进度",
                ))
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

    // Single Generate / Recover CTA or calm skeleton
    if let Some(j) = job
        && let Some(rec) = j.recovery.as_deref().filter(|s| !s.trim().is_empty())
        && let Some(job_id) = j.id.clone()
    {
        let cb = on_action;
        body = body.child(
            row().w_full().child(
                TactileButton::new("waiting-recover-btn", &tr(locale, rec), theme, ui_locale)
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
            ),
        );
    } else if can_generate && job.is_none() && queued_position.is_none() {
        let cb = on_action;
        body = body.child(
            row().w_full().child(
                TactileButton::new(
                    "waiting-generate-btn",
                    &tr_or(locale, "Generate briefing", "生成简报"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Primary)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| cb(s, BriefingAction::Generate { kind })),
            ),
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

#[allow(clippy::too_many_arguments)]
fn render_error_state<S: 'static>(
    message: &str,
    kind: EditionKind,
    date: Option<String>,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let cb = on_action;
    EmptyState::new(
        "briefing-error-state",
        &tr_or(locale, "Could not load briefing", "无法加载简报"),
        message,
        theme,
        ui_locale,
    )
    .build(
        None,
        Some(
            TactileButton::new(
                "briefing-retry-btn",
                &tr_or(locale, "Try again", "重试"),
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Primary)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| {
                cb(
                    s,
                    BriefingAction::Reload {
                        kind,
                        date: date.clone(),
                    },
                );
            }),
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
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let sec_key = format!("briefing-section-{}", section.index);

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
        .accent_bar(section_accent_color(section, theme))
        .padding(if is_desktop { 16.0 } else { 12.0 });

    if let Some(date_human) = section
        .title_date_human
        .as_deref()
        .filter(|d| !d.trim().is_empty())
    {
        card_builder = card_builder.eyebrow(date_human);
    }

    let badge_lbl = localize_open_count(locale, section.open_count, &section.open_count_label);
    if !badge_lbl.is_empty() {
        card_builder = card_builder.badge(&badge_lbl, BadgeTone::Accent);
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

#[allow(clippy::too_many_arguments)]
fn render_section_picker_drawer<S: 'static>(
    sections: &[BriefingSection],
    state: &BriefingViewState,
    theme: &Theme,
    is_desktop: bool,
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
        let l_jump = lens.clone();
        let cb_jump = on_action.clone();
        let frac = if total <= 1 {
            1.0
        } else {
            pos as f32 / (total - 1) as f32
        };

        let btn = TactileButton::new(
            &format!("section-picker-item-{sec_idx}"),
            &sec.title,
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

    let return_key = if is_desktop {
        "briefing-section-picker-btn"
    } else {
        "briefing-mobile-sections-fab"
    };

    let l_close = lens;
    DrawerSheet::new(
        "briefing-section-picker-drawer",
        &tr_or(locale, "Jump to section", "跳转到章节"),
        theme,
        ui_locale,
    )
    .focus_return(return_key)
    .max_w(440.0)
    .reduced_motion(reduced_motion)
    .build(
        move |s: &mut S| {
            l_close(s).section_picker_open = false;
        },
        scroll_list,
    )
}
