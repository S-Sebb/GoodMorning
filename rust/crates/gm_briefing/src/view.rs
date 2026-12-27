//! Top-level responsive Morning/Evening/Live/Offline Briefing view (`gm_briefing::view`).
//!
//! Authentic GoodMorning personal-secretary layout matching `assets/readme/morning-mobile.png`,
//! `assets/readme/evening.png`, `assets/readme/weather.png`, `assets/readme/tasks.png`,
//! `assets/readme/news.png`, and `assets/readme/stocks.png`:
//! - Full-bleed atmospheric `scene_backdrop` across all 12 Day & Night color schemes,
//! - Floating row of cozy `Saved` day tiles above the hero with perched `Today` pill (compact
//!   1-row 7-col strip on phones),
//! - Open-air scenic Hero directly on the sky/night backdrop: frameless 54-frame desk secretary
//!   APNG with soft lamp/sky vignette, editorial serif greeting, `SpeechBubbleCard` with upward
//!   pointer holding the `Lora` italic opening line, and `HeroSkyEmblem` (sun-behind-cloud /
//!   crescent moon + twinkling stars),
//! - Cute icon section anchor pills (`DeskIcon` in both Soft and Pixel) + subtle secondary
//!   `Regenerate` / `Sections` controls,
//! - Editorial section cards using `EditorialSectionHeader` (`(01)` circular badge + warm serif
//!   title + pastel-tinted right icon tile),
//! - Floating bottom-right `QuickChatPill` with smiling cropped `SecretaryAvatar` portrait (hidden
//!   when Offline; circular portrait on phones paired with bottom-left `Sections` FAB).

use gm_core::appearance::{EditionKind, Locale};
use gm_core::briefing::{
    BriefingJob, BriefingSection, PreviewPlanItem, SectionLayoutHint, WeekDayChip,
};
use gm_ui::assets::{self, AssetRegistry, DeskIcon, GenIcon};
use gm_ui::motion;
use gm_ui::theme::{StyleKind, Theme, rgb_hex};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, DrawerSheet, EditorialSectionHeader, EmptyState, HeroSkyEmblem,
    LoadingSkeleton, ProgressBar, QuickChatPill, SectionHeaderIcon, SpeechBubbleCard,
    SpeechTailSide, SurfaceCard, TactileButton, ThemedScrollPane, ToastBanner,
    attach_flat_notched_frame, attach_notched_frame, scene_backdrop, scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{
    Color, Cursor, Cx, El, IntersectionEntry, IntersectionSpec, ScrollPos, ScrollSpec, Shape,
    SurfaceFit, canvas_with, col, el, row, spacer, text,
};

use crate::blocks::{render_commentary_note, render_section_blocks};
use crate::checkin::{render_checkin_card, render_job_form_card, render_permission_card};
use crate::state::{BriefingAction, BriefingSource, BriefingViewState, tr, tr_args, tr_or};
use crate::weather_chart::WEATHER_GRID_BREAKPOINT;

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

/// Maps a briefing section to its GoodMorning `(DeskIcon, tint)` tuple — identical in Soft and
/// Pixel modes (matching `assets/web/briefing.css` + `assets/web/pixel.css`).
fn section_icon_spec(section: &BriefingSection, theme: &Theme) -> (DeskIcon, Color) {
    let tints = theme.section_tints;
    match section.section_type.as_str() {
        "weather" => (DeskIcon::Morning, tints.weather),
        "news" => (DeskIcon::Letters, tints.news),
        "schedule" => (DeskIcon::Schedule, tints.schedule),
        "tasks" | "nice-to-do" => (DeskIcon::Done, tints.tasks),
        "stocks" => (DeskIcon::Stocks, tints.other),
        "celebration" => (DeskIcon::Gift, tints.weather),
        "letter" | "letters" => (DeskIcon::Letters, tints.other),
        "episodes" | "anime" => (DeskIcon::Tv, tints.other),
        "deals" | "games" => (DeskIcon::Tag, tints.coral),
        "attention" | "decisions" | "reminders" => (DeskIcon::Idea, tints.attention),
        "today" => (
            if theme.is_night {
                DeskIcon::Evening
            } else {
                DeskIcon::Morning
            },
            tints.weather,
        ),
        _ => match section.icon.as_str() {
            "gift" => (DeskIcon::Gift, tints.weather),
            "morning" => (DeskIcon::Morning, tints.weather),
            "evening" => (DeskIcon::Evening, tints.other),
            "schedule" => (DeskIcon::Schedule, tints.schedule),
            "habit" | "done" => (DeskIcon::Done, tints.tasks),
            "notifications" | "idea" => (DeskIcon::Idea, tints.attention),
            "letters" => (DeskIcon::Letters, tints.other),
            "stocks" => (DeskIcon::Stocks, tints.other),
            "tv" => (DeskIcon::Tv, tints.other),
            "tag" => (DeskIcon::Tag, tints.coral),
            _ => (DeskIcon::Secretary, tints.other),
        },
    }
}

/// Maps a briefing generation stage (`job.scene`, `job.section`, or first pending plan item) to
/// its `gen-*.png` progress illustration (`GenIcon`), matching `assets/web/browser.js`'s
/// `GEN_SCENES`. Used strictly inside the Waiting Room / generation progress card.
fn waiting_room_gen_icon(
    kind: EditionKind,
    job: Option<&BriefingJob>,
    plan: &[PreviewPlanItem],
) -> GenIcon {
    let map_scene = |raw: &str| -> Option<GenIcon> {
        match raw {
            "weather" => Some(GenIcon::Weather),
            "schedule" | "tomorrow" => Some(GenIcon::Schedule),
            "tasks" | "must-do" | "nice-to-do" | "still-open" => Some(GenIcon::Tasks),
            "news" => Some(GenIcon::News),
            "attention" | "reminders" | "notes" | "decisions" => Some(GenIcon::Attention),
            "today" | "celebration" => Some(GenIcon::Today),
            "anime" | "episodes" => Some(GenIcon::Anime),
            "games" | "deals" => Some(GenIcon::Games),
            "stocks" => Some(GenIcon::Stocks),
            "letter" | "letters" => Some(GenIcon::Letter),
            _ => None,
        }
    };

    if let Some(scene) = job.and_then(|j| j.scene.as_deref())
        && let Some(icon) = map_scene(scene)
    {
        return icon;
    }
    if let Some(sec) = job.and_then(|j| j.section.as_deref())
        && let Some(icon) = map_scene(sec)
    {
        return icon;
    }
    if let Some(pending) = plan
        .iter()
        .find(|item| !matches!(item.state.as_str(), "ready" | "skipped"))
        && let Some(icon) = map_scene(&pending.scene).or_else(|| map_scene(&pending.tag))
    {
        return icon;
    }

    if kind.is_night() {
        GenIcon::DeskEvening
    } else {
        GenIcon::DeskMorning
    }
}

/// Resolves the right-hand [`SectionHeaderIcon`] for a section identically in Soft and Pixel modes.
fn resolve_section_header_icon<'a>(
    section: &BriefingSection,
    assets: Option<&'a AssetRegistry>,
    theme: &Theme,
) -> (Option<SectionHeaderIcon<'a>>, Color) {
    let (desk, tint) = section_icon_spec(section, theme);
    let icon = assets.map(|reg| SectionHeaderIcon::Desk(reg.desk_icon(desk)));
    (icon, tint)
}

/// Renders a tiny cute section icon (`16×16pt`) for hero section anchor pills — identical in Soft
/// and Pixel modes.
fn render_anchor_pill_icon(
    section: &BriefingSection,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
) -> Option<El> {
    let reg = assets?;
    let (desk, _) = section_icon_spec(section, theme);
    Some(assets::desk_icon_el(reg, desk, 16.0))
}

/// Localizes standard briefing section headings and anchor chip labels to the active `Locale`
/// (`en` vs `zh-CN`), keeping short chips (`"Weather"` / `"天气"`, `"News"` / `"新闻"`) while
/// preserving `"Tomorrow's weather"` / `"明日天气"` on evening forecast card headings and
/// `"Reminders"` / `"提醒"` for reminder sections.
fn localize_section_title(
    section: &BriefingSection,
    edition_kind: EditionKind,
    locale: Locale,
    for_chip: bool,
) -> String {
    let raw_full = section.title.trim();
    let raw_base = if !section.title_base.trim().is_empty() {
        section.title_base.trim()
    } else {
        raw_full
            .split_once(" — ")
            .or_else(|| raw_full.split_once("—"))
            .map_or(raw_full, |(head, _)| head.trim())
    };
    let raw_base_lc = raw_base.to_ascii_lowercase();

    let standard_base: Option<&str> = match section.section_type.as_str() {
        "weather" => Some(if !for_chip && edition_kind.is_night() {
            match locale {
                Locale::En => "Tomorrow's weather",
                Locale::ZhCn => "明日天气",
            }
        } else {
            match locale {
                Locale::En => "Weather",
                Locale::ZhCn => "天气",
            }
        }),
        "news" => Some(match locale {
            Locale::En => "News",
            Locale::ZhCn => "新闻",
        }),
        "schedule" => Some(match locale {
            Locale::En => "Schedule",
            Locale::ZhCn => "日程",
        }),
        "tasks" => Some(match locale {
            Locale::En => "Tasks",
            Locale::ZhCn => "任务",
        }),
        "nice-to-do" => Some(match locale {
            Locale::En => "Nice to do",
            Locale::ZhCn => "有空再做",
        }),
        "stocks" => Some(match locale {
            Locale::En => "Stocks",
            Locale::ZhCn => "行情",
        }),
        "celebration" => Some(match locale {
            Locale::En => "Celebrations",
            Locale::ZhCn => "纪念日",
        }),
        "letter" | "letters" => Some(match locale {
            Locale::En => "Weekly letter",
            Locale::ZhCn => "每周来信",
        }),
        "episodes" | "anime" => Some(match locale {
            Locale::En => "Anime",
            Locale::ZhCn => "追番",
        }),
        "deals" | "games" => Some(match locale {
            Locale::En => "Game deals",
            Locale::ZhCn => "游戏折扣",
        }),
        "attention" => {
            if raw_base_lc == "reminders" || raw_base == "提醒" {
                Some(match locale {
                    Locale::En => "Reminders",
                    Locale::ZhCn => "提醒",
                })
            } else {
                Some(match locale {
                    Locale::En => "Attention",
                    Locale::ZhCn => "留意",
                })
            }
        }
        "decisions" => Some(match locale {
            Locale::En => "Decisions",
            Locale::ZhCn => "待定事项",
        }),
        "reminders" => Some(match locale {
            Locale::En => "Reminders",
            Locale::ZhCn => "提醒",
        }),
        "today" => Some(match locale {
            Locale::En => "Today",
            Locale::ZhCn => "今日",
        }),
        _ => None,
    };

    let base_localized = standard_base
        .map(str::to_string)
        .unwrap_or_else(|| tr(locale, raw_base));

    let _ = for_chip;
    base_localized
}

/// Renders the complete Morning, Evening, Live Preview, Waiting Room, or Offline Briefing view.
pub fn briefing_view<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    cx: &mut Cx<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    briefing_view_with_chrome(
        state,
        assets,
        !state.hide_floating_controls,
        cx,
        lens,
        on_action,
    )
}

/// Renders the complete Briefing view with explicit control over whether floating bottom controls
/// (`Sections` / `Ask {name}`) are visible (hidden automatically while overlays or Quick Chat open).
pub fn briefing_view_with_chrome<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    show_floating_controls: bool,
    cx: &mut Cx<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let (vw, _vh) = cx.window_size();
    let is_desktop = vw >= DESKTOP_BREAKPOINT;
    let wide_weather = vw >= WEATHER_GRID_BREAKPOINT;
    let reduced_motion = state
        .reduced_motion_override
        .unwrap_or_else(|| cx.is_reduced_motion());
    let theme = state
        .resolved_theme()
        .with_cpu_painter(gm_ui::theme::is_wasm_cpu_painter(cx));
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let sections = state.sections();
    let show_section_picker = sections.len() >= 2;
    let is_offline = state.is_offline();

    // When embedded inside `gm_app` (`render_backdrop == false`), `GoodMorningAppState::sync_desk_animation`
    // is the single source of truth so opening Quick Chat over a scrolled-off briefing cannot desync playback.
    if state.render_backdrop
        && (reduced_motion || !state.is_desk_hero_visible())
        && let Some(reg) = assets
    {
        reg.desk_anim.pause();
    }

    cx.foreground(theme.ink);
    cx.focus_ring(2.0, 2.0, theme.focus_ring);
    cx.press_on_return();

    // Main vertical document content inside scroll pane (v0.22 spacious editorial proportions!)
    let page_pad = if vw >= 1200.0 {
        48.0
    } else if is_desktop {
        32.0
    } else {
        16.0
    };
    let mut doc = col()
        .key("briefing-doc")
        .w_full()
        .max_w(1360.0)
        .min_w(0.0)
        .px(page_pad)
        .pt(if is_desktop { 18.0 } else { 6.0 })
        .pb(if is_desktop { 24.0 } else { 14.0 })
        .gap(if is_desktop { 22.0 } else { 12.0 });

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

    // 3. Floating `Saved` Day Tiles Strip ABOVE the Hero (online only; perched `Today` pill!)
    let week_days = state.week_days();
    if !week_days.is_empty() && !is_offline {
        doc = doc.child(render_floating_day_tiles(
            week_days,
            state.edition_kind(),
            is_desktop,
            &theme,
            locale,
            ui_locale,
            reduced_motion,
            on_action.clone(),
        ));
    }

    // 4. Open-Air Scenic Hero + Cute Icon Section Anchor Pills (NO white box trapping the hero!)
    let waiting_room_shown = matches!(
        &state.source,
        BriefingSource::WaitingRoom { .. } | BriefingSource::LivePreview(_)
    ) || matches!(&state.source, BriefingSource::Edition(ed) if ed.missing && sections.is_empty());

    // On wasm32, only render the browser-native `<img>` APNG layer when NO overlay/drawer/modal
    // is covering the canvas and reduced-motion is off (since DOM `<img>` sits above `<canvas>`).
    let allow_web_apng =
        show_floating_controls && !state.section_picker_open && !reduced_motion && !is_offline;

    doc = doc.child(render_open_air_hero(
        state,
        assets,
        &theme,
        is_desktop,
        show_section_picker,
        waiting_room_shown,
        reduced_motion,
        allow_web_apng,
        lens.clone(),
        on_action.clone(),
    ));

    // 5. Waiting Room / Live Preview Status Strip / Error Banner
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
                assets,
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
                assets,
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
                assets,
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
            assets,
            &theme,
            is_desktop,
            reduced_motion,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // 7. Generation-time `job.forms` and `job.permissions` (when online)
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

    // 8. Editorial Briefing Sections Grid
    if !sections.is_empty() {
        let is_progressive = matches!(state.source, BriefingSource::LivePreview(_));
        let two_col = is_desktop && vw >= 1000.0;
        doc = doc.child(render_bento_sections(
            sections,
            state,
            assets,
            &theme,
            is_desktop,
            two_col,
            wide_weather,
            reduced_motion,
            is_progressive,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // 9. Warm Editorial Closing Sign-off (`CommentaryNote`)
    let closing = state.closing().trim();
    if !closing.is_empty() {
        doc = doc.child(
            col()
                .key("briefing-closing")
                .w_full()
                .min_w(0.0)
                .pt(4.0)
                .child(render_commentary_note(
                    None,
                    closing,
                    Some(theme.warm),
                    &theme,
                    ui_locale,
                )),
        );
    }

    // Quiet phone footer Regenerate button (keeps the opening phone viewport free of a standalone
    // 44pt button row above Weather while keeping Regenerate one easy tap away!).
    if !is_desktop
        && !is_offline
        && !sections.is_empty()
        && let BriefingSource::Edition(ed) = &state.source
        && ed.can_regenerate
    {
        let date_owned = ed.date.clone();
        let kind = ed.kind;
        let cb = on_action.clone();
        doc = doc.child(
            row()
                .key("briefing-phone-footer-actions")
                .w_full()
                .items_center()
                .pt(2.0)
                .child(
                    TactileButton::new(
                        "briefing-regenerate-btn",
                        &tr_or(locale, "Regenerate", "重新生成"),
                        &theme,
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
                    })
                    .min_h(44.0),
                ),
        );
    }

    // Generous bottom clearance so floating bottom-right QuickChatPill and bottom-left mobile
    // Sections FAB never cover chart labels, Evening Check-in CTA, or the last card row.
    if !is_offline || (!is_desktop && show_section_picker) {
        doc = doc.child(
            el().h(if is_desktop { 124.0 } else { 140.0 })
                .w_full()
                .a11y_hidden(),
        );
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
        .scroll_margin(16.0)
        .on_scroll_offset_state(move |s: &mut S, pos: ScrollPos, tx: &mut rune::Tx| {
            let offset_y = pos.offset[1].max(0.0);
            let max_y = pos.max[1];
            let frac = if max_y > 1.0 {
                (offset_y / max_y).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let viewport_w = pos.viewport[0].max(0.0);
            let st = l_scroll(s);
            let bar_was_shown = st.reading_progress > 0.005;
            let bar_now_shown = frac > 0.005;
            let fab_was_shown = st.reading_progress > 0.08;
            let fab_now_shown = frac > 0.08;
            let top_was_shown = st.reading_progress > 0.15;
            let top_now_shown = frac > 0.15;
            if bar_was_shown != bar_now_shown
                || fab_was_shown != fab_now_shown
                || top_was_shown != top_now_shown
            {
                st.set_scroll_progress(frac, viewport_w);
            } else {
                let fill_w = (viewport_w * frac).clamp(0.0, viewport_w);
                st.reading_progress_rect_live.set([0.0, 0.0, fill_w, 3.0]);
                st.reading_progress_pct_live.set((frac * 100.0).round());
                tx.live_only();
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
        if state.reading_progress_rect_live.get()[2] <= 0.0 {
            state.reading_progress_rect_live.set([
                0.0,
                0.0,
                (vw * state.reading_progress).clamp(0.0, vw),
                3.0,
            ]);
        }
        main_shell = main_shell.child(
            el().key("briefing-reading-progress")
                .role("progressbar")
                .label(tr_or(locale, "Reading progress", "阅读进度"))
                .range_value(pct, 0.0, 100.0)
                .live_range_value(&state.reading_progress_pct_live)
                .w_full()
                .h(3.0)
                .fill(theme.line.alpha(0.35))
                .child(
                    el().absolute(0.0, 0.0)
                        .live_rect(&state.reading_progress_rect_live)
                        .fill(theme.accent),
                ),
        );
    }

    main_shell = main_shell.child(scroll_pane);

    // Full-bleed atmospheric `scene_backdrop` behind the entire briefing (omitted when embedded
    // inside `gm_app`'s single continuous backdrop to eliminate any horizontal seam).
    let mut root = el().key("briefing-root").w_full().h_full();
    if state.render_backdrop {
        root = root
            .fill(theme.canvas)
            .child(scene_backdrop(&theme, assets));
    }
    root = root.child(main_shell);

    // Floating Mobile Section Picker trigger — hidden while the top chip strip is in view
    // (`reading_progress <= 0.08`) or when Quick Chat / any overlay is open. Compact 44pt
    // circular icon button (no `(5)` count pill covering chart labels!).
    if show_floating_controls
        && show_section_picker
        && !state.section_picker_open
        && !is_desktop
        && state.reading_progress > 0.08
    {
        let l_open = lens.clone();
        let icon_color = theme.ink;
        let is_pixel = theme.is_pixel();
        let list_icon = canvas_with(move |_, _| {
            if is_pixel {
                Shape::with_capacity(6)
                    .view_box(16.0, 16.0)
                    .rect([2.0, 3.0, 2.0, 2.0], icon_color)
                    .rect([6.0, 3.0, 8.0, 2.0], icon_color)
                    .rect([2.0, 7.0, 2.0, 2.0], icon_color)
                    .rect([6.0, 7.0, 8.0, 2.0], icon_color)
                    .rect([2.0, 11.0, 2.0, 2.0], icon_color)
                    .rect([6.0, 11.0, 8.0, 2.0], icon_color)
            } else {
                Shape::with_capacity(6).view_box(18.0, 18.0).stroke_svg(
                    "M3 4.5 H15 M3 9 H15 M3 13.5 H11",
                    1.8,
                    rune::LineCap::Round,
                    icon_color,
                )
            }
        })
        .a11y_hidden()
        .size(18.0, 18.0);

        let a11y_lbl = tr_or(locale, "Open section picker", "打开章节目录");
        let mut fab_base = el()
            .key("briefing-mobile-sections-fab")
            .role("button")
            .label(a11y_lbl)
            .focusable(true)
            .size(44.0, 44.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.05)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, theme.focus_ring);
        if reduced_motion {
            fab_base = fab_base.instant_changes();
        } else {
            fab_base = fab_base
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
        let fab = match theme.style {
            StyleKind::Soft => fab_base
                .fill(theme.surface_elevated)
                .border(1.25, theme.line)
                .radius(999.0)
                .box_shadow(theme.card_shadow()),
            StyleKind::Pixel => attach_notched_frame(
                fab_base,
                theme.button_fill,
                theme.button_high,
                theme.button_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                true,
            ),
        }
        .on_press(move |s: &mut S| {
            l_open(s).section_picker_open = true;
        })
        .child(list_icon);

        root = root.child(
            el().key("briefing-mobile-jump-wrap")
                .pin(Some(14.0), None, None, Some(14.0))
                .transition(rune::Transition::none())
                .child(fab),
        );
    }

    // Subtle floating desktop Back-to-top circular button when scrolled past hero (`> 0.15`),
    // positioned cleanly above Quick Chat so they never overlap.
    if show_floating_controls
        && is_desktop
        && !state.section_picker_open
        && state.reading_progress > 0.15
    {
        let arrow_col = theme.ink;
        let is_pixel = theme.is_pixel();
        let up_icon = canvas_with(move |_, _| {
            if is_pixel {
                Shape::with_capacity(8)
                    .view_box(16.0, 16.0)
                    .rect([7.0, 3.0, 2.0, 10.0], arrow_col)
                    .rect([5.0, 5.0, 2.0, 2.0], arrow_col)
                    .rect([9.0, 5.0, 2.0, 2.0], arrow_col)
                    .rect([3.0, 7.0, 2.0, 2.0], arrow_col)
                    .rect([11.0, 7.0, 2.0, 2.0], arrow_col)
            } else {
                Shape::with_capacity(4)
                    .view_box(18.0, 18.0)
                    .stroke_svg("M9 14 V4", 1.8, rune::LineCap::Round, arrow_col)
                    .stroke_svg(
                        "M4.5 8.5 L9 4 L13.5 8.5",
                        1.8,
                        rune::LineCap::Round,
                        arrow_col,
                    )
            }
        })
        .a11y_hidden()
        .size(18.0, 18.0);

        let top_lbl = tr_or(locale, "Back to top", "回到顶部");
        let mut top_btn_base = el()
            .key("briefing-back-to-top-btn")
            .role("button")
            .label(top_lbl)
            .focusable(true)
            .size(44.0, 44.0)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.06)
            .press_brightness(0.94)
            .focus_ring(2.0, 2.0, theme.focus_ring);
        if reduced_motion {
            top_btn_base = top_btn_base
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            top_btn_base = top_btn_base
                .hover_scale(1.06)
                .hover_border(theme.accent)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
        let top_btn = match theme.style {
            StyleKind::Soft => top_btn_base
                .fill(theme.surface_elevated)
                .border(1.25, theme.line)
                .radius(999.0)
                .box_shadow(theme.card_shadow()),
            StyleKind::Pixel => attach_notched_frame(
                top_btn_base,
                theme.button_fill,
                theme.button_high,
                theme.button_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                true,
            ),
        }
        .on_press(move |_s: &mut S, tx: &mut rune::Tx| {
            if reduced_motion {
                tx.scroll_to_y("briefing-scroll", 0.0);
            } else {
                tx.scroll_to("briefing-scroll", 0.0, 0.0);
            }
        })
        .child(up_icon);

        let bottom_offset = if is_offline { 20.0 } else { 84.0 };
        let mut top_wrap = el()
            .key("briefing-back-to-top-wrap")
            .pin(None, None, Some(18.0), Some(bottom_offset))
            .transition(motion::drawer_rise(reduced_motion));
        if reduced_motion {
            top_wrap = top_wrap.instant_changes();
        } else {
            top_wrap = top_wrap
                .animated_changes()
                .transition_motion(motion::POP, rune::Anim::from(motion::EXIT_TWEEN));
        }
        root = root.child(top_wrap.child(top_btn));
    }

    // Floating Cute Quick Chat control (`Ask {secretary_name}` / compact circular portrait orb on
    // phone `< 840pt` and narrow desktop `< 960pt`) pinned bottom-right — STRICTLY HIDDEN when
    // Offline, when Section Picker is open, or when Quick Chat / another modal is open!
    if show_floating_controls && !is_offline && !state.section_picker_open {
        let chat_label = match state.secretary_name.as_deref() {
            Some(name) => tr_args(locale, "Ask {name}", &[("name", name)]),
            None => tr_or(locale, "Ask secretary", "问问秘书"),
        };
        let use_orb = !is_desktop || vw < 960.0;
        let cb_chat = on_action.clone();
        let qc_widget = if let Some(reg) = assets {
            QuickChatPill::new(
                "briefing-quick-chat-btn",
                reg,
                state.secretary_avatar,
                &chat_label,
                &theme,
                ui_locale,
            )
            .custom_image(state.custom_avatar_profile.as_ref())
            .compact_orb(use_orb)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| cb_chat(s, BriefingAction::OpenQuickChat { prompt: None }))
        } else {
            TactileButton::new("briefing-quick-chat-btn", &chat_label, &theme, ui_locale)
                .kind(ButtonKind::Secondary)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| cb_chat(s, BriefingAction::OpenQuickChat { prompt: None }))
        };

        let inset = if is_desktop { 18.0 } else { 14.0 };
        root = root.child(
            el().key("briefing-quick-chat-wrap")
                .pin(None, None, Some(inset), Some(inset))
                .transition(rune::Transition::none())
                .child(qc_widget),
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
// Offline Banner & Floating Cozy `Saved` Day Tiles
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

/// Borderless 7-day strip above the hero: only the selected day is filled, `"Today"` replaces the
/// weekday on today's tile (no perched floating tab, no `"Saved"` repetition or dots), and days
/// without a briefing are subtly dimmed.
#[allow(clippy::too_many_arguments)]
fn render_floating_day_tiles<S: 'static>(
    days: &[WeekDayChip],
    kind: EditionKind,
    is_desktop: bool,
    theme: &Theme,
    locale: Locale,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let cols = days.len().clamp(1, 7);
    let today_lbl = tr_or(locale, "Today", "今天");

    let mut strip = el()
        .key("briefing-week-days")
        .w_full()
        .min_w(0.0)
        .equal_columns(cols)
        .gap(if is_desktop { 10.0 } else { 3.0 });

    for (idx, chip) in days.iter().enumerate() {
        let date_press = chip.date.clone();
        let date_a11y = chip.date.clone();
        let cb_press = on_action.clone();
        let cb_a11y = on_action.clone();

        let (weekday_short, day_num) = compact_day_parts(chip);
        let top_txt = if chip.is_today {
            today_lbl.clone()
        } else {
            weekday_short
        };
        let bottom_txt = if is_desktop {
            // Desktop: show concise "Oct 13" (strip weekday prefix when already on top line)
            chip.label
                .split_once(',')
                .map(|(_, rest)| rest.trim().to_string())
                .or_else(|| {
                    chip.label
                        .rsplit_once(' ')
                        .map(|(head, _)| head.trim().to_string())
                })
                .unwrap_or(day_num)
        } else {
            day_num
        };

        let dim_opacity = if !chip.ready && !chip.selected {
            0.46
        } else {
            1.0
        };
        let top_color = if chip.selected {
            theme.key_ink.alpha(0.88)
        } else if chip.is_today {
            theme.accent
        } else {
            theme.muted
        };
        let num_color = if chip.selected {
            theme.key_ink
        } else {
            theme.ink
        };

        let tile_inner = col()
            .key("day-tile-body")
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(1.0)
            .child(
                text(&top_txt)
                    .font(theme.font_badge(ui_locale))
                    .color(top_color),
            )
            .child(
                text(&bottom_txt)
                    .font(theme.font_body_strong())
                    .color(num_color),
            );

        let py = if is_desktop { 10.0 } else { 6.0 };
        let px = if is_desktop { 10.0 } else { 3.0 };
        let tile_base = el()
            .key(format!("week-day-{idx}"))
            .role("button")
            .label(chip.label.clone())
            .checked(chip.selected)
            .focusable(true)
            .w_full()
            .min_w(0.0)
            .px(px)
            .py(py)
            .opacity(dim_opacity)
            .center()
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.05)
            .press_brightness(0.95)
            .focus_ring(2.0, 1.0, theme.focus_ring);

        let mut tile = match (theme.style, chip.selected) {
            (StyleKind::Soft, true) => tile_base
                .fill(theme.key)
                .border(1.0, theme.key)
                .radius(if is_desktop { 14.0 } else { 10.0 })
                .box_shadow(theme.button_shadow(false)),
            (StyleKind::Soft, false) => {
                let mut t = tile_base
                    .fill(if is_desktop {
                        theme.surface.alpha(0.78)
                    } else if theme.needs_scenic_text_backing() {
                        theme.surface.alpha(0.76)
                    } else {
                        Color::TRANSPARENT
                    })
                    .radius(if is_desktop { 14.0 } else { 10.0 });
                if is_desktop {
                    t = t.border(1.0, theme.line);
                }
                t
            }
            (StyleKind::Pixel, true) => attach_notched_frame(
                tile_base,
                theme.key,
                theme.key_high,
                theme.key_low,
                theme.outline,
                theme.drop_shadow,
                theme.pixel_unit,
                false,
            ),
            (StyleKind::Pixel, false) if is_desktop || theme.needs_scenic_text_backing() => {
                attach_flat_notched_frame(
                    tile_base,
                    theme.surface.alpha(0.84),
                    theme.line,
                    theme.pixel_unit,
                )
            }
            (StyleKind::Pixel, false) => tile_base.fill(Color::TRANSPARENT),
        };

        if reduced_motion {
            tile = tile
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
                .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        } else {
            tile = tile
                .hover_scale(1.02)
                .hover_border(theme.accent)
                .hover_motion(motion::SNAP, motion::SNAP)
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }

        tile = tile
            .on_press(move |s: &mut S| {
                cb_press(
                    s,
                    BriefingAction::SelectWeekDay {
                        date: date_press.clone(),
                        kind,
                    },
                );
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    cb_a11y(
                        s,
                        BriefingAction::SelectWeekDay {
                            date: date_a11y.clone(),
                            kind,
                        },
                    );
                    true
                } else {
                    false
                }
            })
            .child(tile_inner);

        strip = strip.child(tile);
    }

    strip
}

// ---------------------------------------------------------------------------
// Open-Air Scenic Hero (NO white card box trapping the secretary!)
// ---------------------------------------------------------------------------

/// Renders the frameless 54-frame desk secretary APNG with a soft diffused lamp/sky glow vignette
/// directly on the open-air scene backdrop (matching `morning-mobile.png` and `evening.png`),
/// observing real viewport intersection via Rune's `on_intersection` so playback pauses as soon
/// as the hero scrolls completely out of view.
#[allow(clippy::too_many_arguments)]
fn render_open_air_desk_secretary<S: 'static>(
    assets: Option<&AssetRegistry>,
    custom_desk: Option<&rune::Image>,
    secretary_avatar: gm_ui::assets::SecretaryAvatar,
    avatar_ready: bool,
    is_night: bool,
    size: f32,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
    allow_web_apng: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let glow_canvas = canvas_with(move |[w, h], _| {
        if w <= 0.0 || h <= 0.0 {
            return Shape::new();
        }
        let mut s = Shape::with_capacity(4);
        let cx = w * 0.5;
        let cy = h * 0.52;
        let max_r = w.min(h) * 0.54;
        let glow_col = if is_night {
            rgb_hex(0xF6D99B)
        } else {
            Color::WHITE
        };
        // 3 concentric soft glow rings match the diffused lamp/sky halo with 4x less overdraw.
        let rings: [(f32, f32); 3] = if is_night {
            [(1.0, 0.036), (0.68, 0.044), (0.38, 0.048)]
        } else {
            [(1.0, 0.06), (0.68, 0.072), (0.38, 0.08)]
        };
        for (scale, alpha) in rings {
            let r = max_r * scale;
            s = s.rounded_rect([cx - r, cy - r, r * 2.0, r * 2.0], r, glow_col.alpha(alpha));
        }
        s
    })
    .key("desk-glow-vignette")
    .a11y_hidden()
    .pin(Some(-12.0), Some(-12.0), Some(-12.0), Some(-12.0));

    let inner = if let Some(custom_scene) = custom_desk {
        let r = if theme.is_pixel() { 0.0 } else { 16.0 };
        el().key("desk-custom-scene")
            .w_full()
            .h_full()
            .radius(r)
            .clip_rounded(r)
            .child(assets::smooth_image_el(
                custom_scene.pixels(),
                SurfaceFit::Fit,
            ))
    } else if !avatar_ready {
        // Hold the exact same box behind `glow_canvas` until bootstrap/custom avatar resolves
        // (zero layout shift and zero transient F1 flash or fetch).
        el().key("desk-avatar-placeholder").w_full().h_full()
    } else if let Some(reg) = assets
        && let Some(desk_el) = reg.desk_scene_el(
            gm_ui::assets::DeskVariant::from_avatar(secretary_avatar),
            is_night,
            SurfaceFit::Fit,
            allow_web_apng,
        )
    {
        desk_el
    } else {
        el().w_full().h_full().center().child(
            text(if is_night { "☾" } else { "☀" })
                .font(theme.font_display(ui_locale, 36.0))
                .color(theme.accent),
        )
    };

    el().key("briefing-desk-scene")
        .size(size, size)
        .on_intersection(
            IntersectionSpec::new(),
            move |s: &mut S, entry: IntersectionEntry, _tx: &mut rune::Tx| {
                lens(s).set_desk_hero_visible(entry.is_intersecting);
            },
        )
        .child(glow_canvas)
        .child(inner)
}

#[allow(clippy::too_many_arguments)]
fn render_open_air_hero<S: 'static>(
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    show_section_picker: bool,
    waiting_room_shown: bool,
    reduced_motion: bool,
    allow_web_apng: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let kind = state.edition_kind();
    let is_night = kind.is_night();
    let is_offline = state.is_offline();

    let greeting_text = {
        let g = state.greeting().trim();
        if g.is_empty() {
            match kind {
                EditionKind::Gm => tr(locale, "Morning briefing"),
                EditionKind::Gn => tr(locale, "Evening briefing"),
            }
        } else {
            g.to_string()
        }
    };

    let greeting_el = text(&greeting_text)
        .key("briefing-greeting")
        .w_full()
        .min_w(0.0)
        .font(theme.font_display(ui_locale, if is_desktop { 56.0 } else { 28.0 }))
        .color(theme.ink)
        .wrap();

    let opening = state.opening().trim();
    // Hide the hero speech bubble when Waiting Room renders its own single status speech bubble
    // so progress text never repeats.
    let speech_bubble_opt = (!opening.is_empty() && !waiting_room_shown).then(|| {
        let mut builder = SpeechBubbleCard::new(theme)
            .key("briefing-opening-bubble")
            .padding(if is_desktop { 16.0 } else { 11.0 });
        if is_desktop {
            builder = builder.tail_side(SpeechTailSide::Left).pointer_y(18.0);
        } else {
            builder = builder.tail_side(SpeechTailSide::Top).pointer_x(42.0);
        }
        builder.build(
            col().w_full().min_w(0.0).child(
                text(opening)
                    .key("briefing-opening")
                    .w_full()
                    .font(theme.font_commentary(ui_locale))
                    .color(theme.ink)
                    .wrap(),
            ),
        )
    });

    // Open-air scenic hero arrangement (with warm cream backing panel on Grass Block Day so text
    // never sits directly on dark brown dirt!)
    let mut hero_stack = col()
        .key("briefing-hero-card")
        .w_full()
        .min_w(0.0)
        .py(if is_desktop { 20.0 } else { 6.0 })
        .gap(if is_desktop { 18.0 } else { 10.0 });

    if is_desktop {
        let desk_el = render_open_air_desk_secretary(
            assets,
            state.custom_desk_image.as_ref(),
            state.secretary_avatar,
            state.avatar_ready,
            is_night,
            236.0,
            theme,
            ui_locale,
            allow_web_apng,
            lens.clone(),
        );
        let title_block = scenic_header_panel(
            "briefing-hero-backing",
            theme,
            14.0,
            col().w_full().min_w(0.0).child(greeting_el),
        );
        let mut center_col = col().grow(1.0).min_w(0.0).gap(16.0).child(title_block);
        if let Some(bubble) = speech_bubble_opt {
            center_col = center_col.child(el().w_full().max_w(680.0).child(bubble));
        }
        let emblem = HeroSkyEmblem::new(theme, is_night)
            .size(180.0, 128.0)
            .build();

        hero_stack = hero_stack.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(28.0)
                .child(desk_el)
                .child(center_col)
                .child(emblem),
        );
    } else {
        // Phone hero: generous desk illustration (`120×120pt`) beside crisp `26pt` greeting + sky
        // emblem, with Lora opening bubble cleanly below.
        let desk_el = render_open_air_desk_secretary(
            assets,
            state.custom_desk_image.as_ref(),
            state.secretary_avatar,
            state.avatar_ready,
            is_night,
            120.0,
            theme,
            ui_locale,
            allow_web_apng,
            lens.clone(),
        );
        let emblem = HeroSkyEmblem::new(theme, is_night)
            .size(64.0, 46.0)
            .build()
            .pin(None, Some(-6.0), Some(-2.0), None);
        let top_right = col()
            .grow(1.0)
            .min_w(0.0)
            .child(emblem)
            .child(scenic_header_panel(
                "briefing-hero-backing",
                theme,
                8.0,
                col().w_full().min_w(0.0).pr(56.0).child(greeting_el),
            ));

        hero_stack = hero_stack.child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(12.0)
                .child(desk_el)
                .child(top_right),
        );
        if let Some(bubble) = speech_bubble_opt {
            hero_stack = hero_stack.child(bubble);
        }
    }

    // Below hero: cute icon section anchor pills (`DeskIcon` + concise localized title)
    // Hide single-item section chip until `>= 2` sections exist!
    let sections = state.sections();
    let mut section_pills: Vec<El> = Vec::new();
    if sections.len() >= 2 {
        for (pos, sec) in sections.iter().enumerate() {
            let is_active = state.current_section == sec.index;
            let pill_lbl = localize_section_title(sec, kind, locale, true);
            let sec_idx = sec.index;
            let sec_key = format!("briefing-section-{sec_idx}");
            let total = sections.len().max(1);
            let frac = if total <= 1 {
                0.0
            } else {
                pos as f32 / (total - 1) as f32
            };
            let l_jump = lens.clone();
            let cb_jump = on_action.clone();
            let icon_opt = render_anchor_pill_icon(sec, assets, theme);

            section_pills.push(render_section_anchor_pill(
                &format!("briefing-anchor-{sec_idx}"),
                &pill_lbl,
                icon_opt,
                is_active,
                theme,
                ui_locale,
                reduced_motion,
                move |s: &mut S| {
                    let st = l_jump(s);
                    st.current_section = sec_idx;
                    st.set_reading_progress(frac);
                    cb_jump(s, BriefingAction::ScrollToSection(sec_idx));
                },
                sec_key,
            ));
        }
    }

    // Subtle secondary controls (right-pushed on desktop, compact row on phone)
    let show_header_sections_btn = is_desktop && show_section_picker;
    let mut secondary_controls: Vec<El> = Vec::new();

    if !is_offline && let BriefingSource::Edition(ed) = &state.source {
        if !waiting_room_shown && ed.missing && ed.can_generate {
            let cb = on_action.clone();
            secondary_controls.push(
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
        if ed.can_regenerate && (is_desktop || sections.is_empty()) {
            let date_owned = ed.date.clone();
            let cb = on_action.clone();
            secondary_controls.push(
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
            secondary_controls.push(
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

    if show_header_sections_btn {
        let l_pick = lens;
        let sec_lbl = format!("{} ({})", tr(locale, "Sections"), sections.len());
        secondary_controls.push(
            TactileButton::new("briefing-section-picker-btn", &sec_lbl, theme, ui_locale)
                .kind(ButtonKind::Compact)
                .a11y_label(&tr_or(locale, "Open section picker", "打开章节目录"))
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    l_pick(s).section_picker_open = true;
                }),
        );
    }

    if is_desktop {
        if !section_pills.is_empty() || !secondary_controls.is_empty() {
            let mut nav_bar = row()
                .key("briefing-anchor-bar")
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .items_center()
                .gap(8.0);
            for pill in section_pills {
                nav_bar = nav_bar.child(pill);
            }
            if !secondary_controls.is_empty() {
                nav_bar = nav_bar.child(spacer());
                for ctrl in secondary_controls {
                    nav_bar = nav_bar.child(ctrl);
                }
            }
            hero_stack = hero_stack.child(nav_bar);
        }
    } else {
        if !section_pills.is_empty() {
            let mut strip_row = row().key("briefing-anchor-bar").items_center().gap(6.0);
            for pill in section_pills {
                strip_row = strip_row.child(pill);
            }
            let scroll_strip = el()
                .key("briefing-anchor-scroll")
                .w_full()
                .min_w(0.0)
                .scroll_x()
                .scroll_edge_fade(16.0)
                .child(strip_row);
            hero_stack = hero_stack.child(scroll_strip);
        }
        if !secondary_controls.is_empty() {
            let mut sec_row = row()
                .key("briefing-secondary-controls")
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .items_center()
                .gap(6.0);
            for ctrl in secondary_controls {
                sec_row = sec_row.child(ctrl);
            }
            hero_stack = hero_stack.child(sec_row);
        }
    }

    hero_stack
}

/// Cute icon section anchor pill matching `morning-mobile.png` and `evening.png`.
#[allow(clippy::too_many_arguments)]
fn render_section_anchor_pill<S: 'static>(
    key: &str,
    label: &str,
    icon: Option<El>,
    active: bool,
    theme: &Theme,
    ui_locale: gm_ui::theme::Locale,
    reduced_motion: bool,
    on_click: impl Fn(&mut S) + Clone + 'static,
    scroll_target_key: String,
) -> El {
    let fg = if active { theme.key_ink } else { theme.ink };
    let mut inner = row()
        .key("anchor-inner")
        .items_center()
        .gap(6.0)
        .px(13.0)
        .py(7.0);
    if let Some(ic) = icon {
        inner = inner.child(ic);
    }
    inner = inner.child(text(label).font(theme.font_label(ui_locale)).color(fg));

    let press_cb = on_click.clone();
    let a11y_cb = on_click;
    let base = el()
        .key(key)
        .role("button")
        .label(label.to_string())
        .checked(active)
        .focusable(true)
        .min_h(36.0)
        .center()
        .hit()
        .cursor(Cursor::Pointer)
        .hover_brightness(1.05)
        .press_brightness(0.95)
        .focus_ring(2.0, 2.0, theme.focus_ring);

    let mut pill = match theme.style {
        StyleKind::Soft => {
            let fill = if active {
                theme.key
            } else if theme.is_night {
                theme.surface.alpha(0.72)
            } else {
                theme.surface.alpha(0.84)
            };
            let border_c = if active {
                theme.key
            } else {
                theme.line.alpha(0.85)
            };
            let mut p = base.fill(fill).border(1.0, border_c).radius(999.0);
            if active {
                p = p.box_shadow(theme.button_shadow(false));
            }
            p
        }
        StyleKind::Pixel => attach_notched_frame(
            base,
            if active { theme.key } else { theme.button_fill },
            if active {
                theme.key_high
            } else {
                theme.button_high
            },
            if active {
                theme.key_low
            } else {
                theme.button_low
            },
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            active,
        ),
    };

    if reduced_motion {
        pill = pill
            .instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
            .press_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
    } else {
        pill = pill
            .hover_scale(1.02)
            .hover_border(theme.accent)
            .hover_motion(motion::SNAP, motion::SNAP)
            .press_offset(0.0, 1.5)
            .press_motion(motion::PRESS_DOWN, motion::SNAP);
    }

    pill.on_press(move |s: &mut S| press_cb(s))
        .chain_on_press(move |_s: &mut S, tx: &mut rune::Tx| {
            if reduced_motion {
                tx.scroll_into_view(scroll_target_key.clone());
            } else {
                tx.scroll_center(scroll_target_key.clone());
            }
        })
        .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
            if action == A11yAction::Click {
                a11y_cb(s);
                true
            } else {
                false
            }
        })
        .child(inner)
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
    assets: Option<&AssetRegistry>,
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

    // Single quiet speech bubble with slim progress bar (cuts 4x repeated progress copy!)
    let mut head = row().w_full().flex_wrap().items_center().gap(10.0);
    if let Some(reg) = assets
        && (job.is_some() || queued_position.is_some() || planned > 0)
    {
        let gen_ic = waiting_room_gen_icon(kind, job, plan);
        head = head.child(assets::gen_icon_el(reg, gen_ic, 34.0).a11y_hidden());
    }
    head = head.child(
        text(&status_text)
            .font(theme.font_commentary(ui_locale))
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
            text(queue_lbl)
                .font(theme.font_caption())
                .color(theme.muted),
        );
    }

    if planned > 0 {
        head = head.child(
            text(format!("{resolved}/{planned}"))
                .font(theme.font_caption())
                .color(theme.muted),
        );
    }
    body = body.child(head);

    // Live slim progress bar: `job.progress` arrives as a 0..100 percentage from the server!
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
                .height(6.0)
                .build(),
        );
    }

    // Planned section status chips — hide single-item chip until `>= 2` sections exist!
    if plan.len() >= 2 {
        let mut plan_row = row().w_full().flex_wrap().items_center().gap(8.0);
        for item in plan {
            let sym = match item.state.as_str() {
                "ready" => {
                    if theme.is_pixel() {
                        "OK"
                    } else {
                        "✓"
                    }
                }
                "failed" | "error" => "!",
                "skipped" => "–",
                _ => "·",
            };
            let color = match item.state.as_str() {
                "ready" => theme.success,
                "failed" | "error" => theme.danger,
                _ => theme.muted,
            };
            let lbl = format!("{sym} {}", item.title);
            plan_row = plan_row.child(text(lbl).font(theme.font_caption()).color(color));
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
        .padding(16.0)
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
// Editorial Section Cards & 2-Column Wide-Screen Bento Grid
// ---------------------------------------------------------------------------

fn bento_top_order(section: &BriefingSection) -> Option<usize> {
    match section.section_type.as_str() {
        "celebration" => Some(0),
        "weather" => Some(1),
        _ if section.layout_hint == SectionLayoutHint::Band => Some(2),
        _ => None,
    }
}

fn bento_morning_rank(section_type: &str) -> usize {
    match section_type {
        "schedule" | "tomorrow" => 2,
        "attention" | "reminders" | "notes" | "decisions" => 3,
        "today" | "tasks" | "must-do" | "nice-to-do" | "still-open" => 4,
        _ => 6,
    }
}

fn bento_night_left_rank(section_type: &str) -> Option<usize> {
    match section_type {
        "today" => Some(0),
        "schedule" => Some(1),
        "tomorrow" => Some(2),
        _ => None,
    }
}

fn bento_night_right_rank(section_type: &str) -> Option<usize> {
    match section_type {
        "tasks" => Some(0),
        "must-do" => Some(1),
        "nice-to-do" => Some(2),
        "still-open" => Some(3),
        "attention" => Some(4),
        "reminders" => Some(5),
        "notes" => Some(6),
        "decisions" => Some(7),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_single_section_card<S: 'static>(
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    paired: bool,
    wide_weather: bool,
    reduced_motion: bool,
    progressive: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let sec_key = format!("briefing-section-{}", section.index);

    let num_str = format!("{:02}", section.number.max(1));
    let (header_icon, tint) = resolve_section_header_icon(section, assets, theme);

    let mut sub_parts: Vec<String> = Vec::new();
    if let Some(date_human) = section
        .title_date_human
        .as_deref()
        .filter(|d| !d.trim().is_empty())
    {
        sub_parts.push(date_human.to_string());
    }
    let badge_lbl = localize_open_count(locale, section.open_count, &section.open_count_label);
    if !badge_lbl.is_empty() {
        sub_parts.push(badge_lbl);
    }
    let sub_joined = sub_parts.join(" · ");

    let display_title = localize_section_title(section, state.edition_kind(), locale, false);
    let mut header_builder =
        EditorialSectionHeader::new(&num_str, &display_title, header_icon, theme, ui_locale)
            .tint(tint)
            .compact(!is_desktop)
            .show_rule(true);
    if !sub_joined.is_empty() {
        header_builder = header_builder.subtitle(&sub_joined);
    }

    let body = render_section_blocks(
        section,
        state,
        assets,
        theme,
        is_desktop,
        paired,
        wide_weather,
        reduced_motion,
        lens,
        on_action,
    );

    let content = col()
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 20.0 } else { 12.0 })
        .child(header_builder.build())
        .child(col().key("bento-body").w_full().min_w(0.0).child(body));

    let card_pad = if !is_desktop {
        16.0
    } else if paired {
        24.0
    } else {
        28.0
    };
    let mut card = SurfaceCard::new(theme)
        .key(&sec_key)
        .padding(card_pad)
        .gap(12.0)
        .build_with(content)
        .w_full();

    if progressive && !theme.cpu_painter {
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
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    two_col: bool,
    wide_weather: bool,
    reduced_motion: bool,
    progressive: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let gap = if two_col {
        20.0
    } else if is_desktop {
        24.0
    } else {
        16.0
    };
    let mut grid = col()
        .key("briefing-bento-grid")
        .w_full()
        .min_w(0.0)
        .gap(gap);

    if !two_col {
        for section in sections {
            grid = grid.child(render_single_section_card(
                section,
                state,
                assets,
                theme,
                is_desktop,
                false,
                wide_weather,
                reduced_motion,
                progressive,
                lens.clone(),
                on_action.clone(),
            ));
        }
        return grid;
    }

    let is_night = state.edition_kind().is_night();
    let mut top_bands: Vec<(usize, usize, &BriefingSection)> = Vec::new();
    let mut day_left: Vec<(usize, usize, &BriefingSection)> = Vec::new();
    let mut day_right: Vec<(usize, usize, &BriefingSection)> = Vec::new();
    let mut stocks_bands: Vec<&BriefingSection> = Vec::new();
    let mut news_bands: Vec<&BriefingSection> = Vec::new();
    let mut extras: Vec<&BriefingSection> = Vec::new();

    for (index, section) in sections.iter().enumerate() {
        let st = section.section_type.as_str();
        if let Some(order) = bento_top_order(section) {
            top_bands.push((order, index, section));
        } else if st == "stocks" {
            stocks_bands.push(section);
        } else if st == "news" {
            news_bands.push(section);
        } else if is_night {
            if let Some(rank) = bento_night_left_rank(st) {
                day_left.push((rank, index, section));
            } else if let Some(rank) = bento_night_right_rank(st) {
                day_right.push((rank, index, section));
            } else {
                extras.push(section);
            }
        } else {
            match st {
                "tasks" | "must-do" | "nice-to-do" | "still-open" | "today" => {
                    day_left.push((bento_morning_rank(st), index, section));
                }
                "schedule" | "tomorrow" | "attention" | "reminders" | "notes" | "decisions" => {
                    day_right.push((bento_morning_rank(st), index, section));
                }
                _ => extras.push(section),
            }
        }
    }

    // Band 1: Full-width weather, celebrations, and explicit Band sections.
    top_bands.sort_by_key(|(order, index, _)| (*order, *index));
    for (_, _, section) in top_bands {
        grid = grid.child(render_single_section_card(
            section,
            state,
            assets,
            theme,
            true,
            false,
            wide_weather,
            reduced_motion,
            progressive,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // Band 2: Paired 2-column Day Row (stacks within each column; full-width if only one side exists).
    day_left.sort_by_key(|(rank, index, _)| (*rank, *index));
    day_right.sort_by_key(|(rank, index, _)| (*rank, *index));
    match (day_left.is_empty(), day_right.is_empty()) {
        (false, false) => {
            let mut left_col = col().w(0.0).grow(1.0).min_w(0.0).gap(gap);
            for (_, _, section) in day_left {
                left_col = left_col.child(render_single_section_card(
                    section,
                    state,
                    assets,
                    theme,
                    true,
                    true,
                    wide_weather,
                    reduced_motion,
                    progressive,
                    lens.clone(),
                    on_action.clone(),
                ));
            }
            let mut right_col = col().w(0.0).grow(1.0).min_w(0.0).gap(gap);
            for (_, _, section) in day_right {
                right_col = right_col.child(render_single_section_card(
                    section,
                    state,
                    assets,
                    theme,
                    true,
                    true,
                    wide_weather,
                    reduced_motion,
                    progressive,
                    lens.clone(),
                    on_action.clone(),
                ));
            }
            grid = grid.child(
                row()
                    .key("briefing-bento-day-row")
                    .w_full()
                    .min_w(0.0)
                    .items_start()
                    .gap(gap)
                    .child(left_col)
                    .child(right_col),
            );
        }
        (false, true) => {
            for (_, _, section) in day_left {
                grid = grid.child(render_single_section_card(
                    section,
                    state,
                    assets,
                    theme,
                    true,
                    false,
                    wide_weather,
                    reduced_motion,
                    progressive,
                    lens.clone(),
                    on_action.clone(),
                ));
            }
        }
        (true, false) => {
            for (_, _, section) in day_right {
                grid = grid.child(render_single_section_card(
                    section,
                    state,
                    assets,
                    theme,
                    true,
                    false,
                    wide_weather,
                    reduced_motion,
                    progressive,
                    lens.clone(),
                    on_action.clone(),
                ));
            }
        }
        (true, true) => {}
    }

    // Band 3 & 4: Stocks and News each get their own full-width band.
    for section in stocks_bands.into_iter().chain(news_bands) {
        grid = grid.child(render_single_section_card(
            section,
            state,
            assets,
            theme,
            true,
            false,
            wide_weather,
            reduced_motion,
            progressive,
            lens.clone(),
            on_action.clone(),
        ));
    }

    // Band 5: Extras (episodes/anime, deals/games, letter/letters, custom) full-width.
    for section in extras {
        grid = grid.child(render_single_section_card(
            section,
            state,
            assets,
            theme,
            true,
            false,
            wide_weather,
            reduced_motion,
            progressive,
            lens.clone(),
            on_action.clone(),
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

        let sec_title = localize_section_title(sec, state.edition_kind(), locale, true);
        let btn = TactileButton::new(
            &format!("section-picker-item-{sec_idx}"),
            &sec_title,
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
            cb_jump(s, BriefingAction::CloseSectionPicker);
            cb_jump(s, BriefingAction::ScrollToSection(sec_idx));
        })
        .w_full()
        .chain_on_press(move |_s: &mut S, tx: &mut rune::Tx| {
            if reduced_motion {
                tx.scroll_into_view(sec_key.clone());
            } else {
                tx.scroll_center(sec_key.clone());
            }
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
    let cb_close = on_action;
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
            cb_close(s, BriefingAction::CloseSectionPicker);
        },
        scroll_list,
    )
}
