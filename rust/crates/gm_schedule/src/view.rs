//! GoodMorning Schedule Week & Day Rune view (`gm_schedule::view`).
//!
//! Renders GoodMorning's warm, cozy personal-secretary Schedule view (Week unified cream sheet on
//! desktop / responsive sheet on tablet & phone, plus editorial 2-panel Day view) over full-bleed
//! [`SceneBackdrop`] scenery, paired with kawaii `DeskIcon` / `GenIcon` / `TodoIcon` artwork,
//! editorial serif headings, circular `TaskCheckMarker` rings (`○` / `◐` / `✓`), floating portrait
//! [`QuickChatPill`], keyed spring row reordering (`motion::SETTLE`) that holds just-ticked rows
//! in place while Undo is active, non-fade upward scale-pop Undo [`ToastBanner`], and non-blocking
//! 409 conflict rollback banners.

use gm_core::appearance::{EditionKind, Locale as CoreLocale};
use gm_core::i18n::Translator;
use gm_core::schedule::{
    ScheduleDay, ScheduleEvent, ScheduleHoliday, ScheduleMode, SchedulePlanError, ScheduleResponse,
    ScheduleTask,
};
use gm_ui::assets::{
    AssetRegistry, DeskIcon, GenIcon, TodoIcon, desk_icon_el, gen_icon_el, todo_icon_el,
};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, EditorialSectionHeader, EmptyState, LoadingSkeleton, ProgressBar,
    QuickChatPill, SceneBackdrop, SectionHeaderIcon, SegmentOption, SegmentedControl, SurfaceCard,
    TactileButton, TaskCheckMarker, TaskMarkerStatus, ThemedScrollPane, ToastBanner,
    attach_flat_notched_frame, attach_notched_frame, scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, Cx, El, LineCap, LiveRegion, Shape, canvas_with, col, el, row, text};

use crate::state::{ScheduleViewState, canonical_task_id, is_weekend_iso, to_ui_locale};

const PHONE_BREAKPOINT: f32 = 720.0;
const DAY_SPLIT_BREAKPOINT: f32 = 860.0;
const WEEK_GRID_BREAKPOINT: f32 = 1020.0;
/// Viewport width below which the centered Undo toast lifts above the bottom-right Quick Chat pill
/// so the two floating chrome elements never collide.
const TOAST_CLEAR_PILL_BREAKPOINT: f32 = 980.0;
/// Right-side gutter reserved for `ThemedScrollPane`'s 10pt scrollbar + 4pt right inset so the
/// scrollbar never overlaps card borders or rounded corners on phone or desktop.
const SCROLLBAR_GUTTER: f32 = 16.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TaskProgress {
    required_done: usize,
    required_total: usize,
    optional_done: usize,
    optional_total: usize,
}

impl TaskProgress {
    fn from_days(days: &[ScheduleDay]) -> Self {
        let mut out = Self::default();
        for day in days {
            for task in &day.tasks {
                if task.marker.as_deref() == Some("due") || task.closed {
                    continue;
                }
                if task.optional {
                    out.optional_total += 1;
                    if task.done {
                        out.optional_done += 1;
                    }
                } else {
                    out.required_total += 1;
                    if task.done {
                        out.required_done += 1;
                    }
                }
            }
        }
        out
    }

    fn all_required_done(self) -> bool {
        self.required_total > 0 && self.required_done == self.required_total
    }
}

/// Standalone Rune view entrypoint when the app state is [`ScheduleViewState`] directly.
pub fn view(state: &ScheduleViewState, cx: &mut Cx<ScheduleViewState>) -> El {
    schedule_view(state, cx, None, |s| s)
}

/// Embeddable Schedule Week & Day Rune view accepting an optional shared [`AssetRegistry`] and a
/// mutable state lens so host shells can embed [`ScheduleViewState`] directly inside their root
/// application state.
pub fn schedule_view<S: 'static>(
    state: &ScheduleViewState,
    cx: &mut Cx<S>,
    assets: Option<&AssetRegistry>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    schedule_view_with_chrome(state, cx, assets, !state.hide_floating_controls, lens)
}

/// Like [`schedule_view`], but lets a host shell hide floating chrome (such as the bottom-right
/// Quick Chat launcher) whenever an overlay or Quick Chat drawer is open.
pub fn schedule_view_with_chrome<S: 'static>(
    state: &ScheduleViewState,
    cx: &mut Cx<S>,
    assets: Option<&AssetRegistry>,
    show_floating_controls: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let t = state.theme();
    let core_locale = state.locale;
    let ui_locale = to_ui_locale(core_locale);
    let tr = Translator::embedded();
    let reduced_motion = cx.is_reduced_motion();
    let viewport_w = cx.window_size().0;
    let is_phone = viewport_w < PHONE_BREAKPOINT;
    let show_quick_chat_pill = show_floating_controls && assets.is_some();

    let pad_left = if is_phone { 12.0 } else { 28.0 };
    let pad_right = pad_left + SCROLLBAR_GUTTER;
    let pad_top = if is_phone { 14.0 } else { 24.0 };
    let has_toast = state.undo_banner().is_some();
    let stack_toast_above_pill =
        has_toast && show_quick_chat_pill && viewport_w < TOAST_CLEAR_PILL_BREAKPOINT;
    let pad_bottom = if stack_toast_above_pill {
        172.0
    } else if has_toast {
        112.0
    } else if show_quick_chat_pill {
        108.0
    } else {
        48.0
    };
    let content_inner_w = (viewport_w.min(1180.0) - pad_left - pad_right).max(200.0);

    let mut page_col = col()
        .key("schedule-page-content")
        .w_full()
        .max_w(1180.0)
        .min_w(0.0)
        .pl(pad_left)
        .pr(pad_right)
        .pt(pad_top)
        .pb(pad_bottom)
        .gap(if is_phone { 14.0 } else { 20.0 });

    // 1. Open-air cozy editorial header, mode switcher, navigation & clock pill
    page_col = page_col.child(build_header(
        state,
        &t,
        core_locale,
        ui_locale,
        tr,
        assets,
        is_phone,
        reduced_motion,
        lens.clone(),
    ));

    // 2. Non-blocking 409 conflict banner
    if let Some(msg) = state.conflict_notice.as_deref() {
        page_col = page_col.child(build_conflict_banner(
            msg,
            &t,
            core_locale,
            ui_locale,
            tr,
            reduced_motion,
            lens.clone(),
        ));
    }

    // 3. Transient error banner
    if let Some(msg) = state.error.as_deref() {
        page_col = page_col.child(build_error_banner(
            msg,
            &t,
            ui_locale,
            reduced_motion,
            lens.clone(),
        ));
    }

    // 4. Server warnings & unlisted holidays (when not mid-mode-switch)
    if let Some(sched) = state.schedule.as_ref()
        && !state.is_mode_transitioning()
    {
        if !sched.warnings.is_empty() {
            page_col = page_col.child(build_warnings_banner(
                &sched.warnings,
                &t,
                core_locale,
                tr,
                reduced_motion,
            ));
        }
        if !sched.unlisted_holidays.is_empty() {
            page_col = page_col.child(build_unlisted_holidays_note(sched, &t, core_locale, tr));
        }
    }

    // 5. Main body (loading skeleton, mode transition skeleton, setup-required empty state, Week, or Day)
    let body = if state.is_mode_transitioning() {
        build_loading_state(&t, is_phone)
    } else {
        match state.schedule.as_ref() {
            None if state.loading => build_loading_state(&t, is_phone),
            None => EmptyState::new(
                "schedule-empty-unloaded",
                &tr.t(core_locale, "Schedule"),
                &tr.t(
                    core_locale,
                    "Saved plans could not be refreshed. Your last view is kept.",
                ),
                &t,
                ui_locale,
            )
            .build(
                assets.map(|reg| schedule_title_icon(reg, &t, 36.0)),
                Some({
                    let l = lens.clone();
                    TactileButton::new(
                        "schedule-empty-refresh",
                        &tr.t(core_locale, "Refresh saved plans"),
                        &t,
                        ui_locale,
                    )
                    .kind(ButtonKind::Primary)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| l(s).on_refresh_clicked())
                }),
            ),
            Some(sched) if !sched.ready => EmptyState::new(
                "schedule-not-ready",
                &tr.t(core_locale, "Schedule"),
                &tr.t(
                    core_locale,
                    "Finish setup to see your schedule. Your saved records stay unchanged.",
                ),
                &t,
                ui_locale,
            )
            .build(assets.map(|reg| schedule_title_icon(reg, &t, 36.0)), None),
            Some(sched) => match sched.mode {
                ScheduleMode::Week => build_week_view(
                    state,
                    sched,
                    &t,
                    core_locale,
                    ui_locale,
                    tr,
                    assets,
                    viewport_w,
                    content_inner_w,
                    reduced_motion,
                    lens.clone(),
                ),
                ScheduleMode::Day => build_day_view(
                    state,
                    sched,
                    &t,
                    core_locale,
                    ui_locale,
                    tr,
                    assets,
                    viewport_w,
                    content_inner_w,
                    reduced_motion,
                    lens.clone(),
                ),
            },
        }
    };

    page_col = page_col.child(body);

    let centered_page = col()
        .key("schedule-center")
        .w_full()
        .items_center()
        .child(page_col);

    let scroll = ThemedScrollPane::new("schedule-scroll", &t).build(centered_page);

    // Full-bleed scenic canvas behind the scroll pane (omitted when embedded inside `gm_app`'s
    // single continuous backdrop so there is zero horizontal seam under the nav header).
    let mut root = el().key("schedule-root").w_full().h_full();
    if state.render_backdrop {
        root = root
            .fill(t.canvas)
            .child(SceneBackdrop::new(&t, assets).briefing_sky(false).build());
    }
    root = root.child(scroll);

    // 6. Floating signature bottom-right portrait Quick Chat pill ("Ask Aria" / "问问小雅")
    if show_floating_controls && let Some(reg) = assets {
        let qc_label = match state.secretary_name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => match core_locale {
                CoreLocale::En => format!("Ask {name}"),
                CoreLocale::ZhCn => format!("问问{name}"),
            },
            _ => ui_locale.pick("Ask secretary", "问问秘书").to_string(),
        };
        let l_qc = lens.clone();
        let pill = QuickChatPill::new(
            "schedule-quick-chat-pill",
            reg,
            state.secretary_avatar,
            &qc_label,
            &t,
            ui_locale,
        )
        .compact_orb(viewport_w < 840.0)
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| l_qc(s).on_open_quick_chat(None));

        let pill_pin = el()
            .key("schedule-quick-chat-pin")
            .pin(None, None, Some(pad_right), Some(16.0))
            .transition(rune::Transition::none())
            .child(pill);
        root = root.child(pill_pin);
    }

    // 7. Floating non-fade upward scale-pop Undo ToastBanner (respecting scrollbar gutter and
    // lifting cleanly above the Quick Chat pill on narrow viewports so they never collide)
    if let Some(banner) = state.undo_banner() {
        let msg = if banner.done {
            tr.t_args(
                core_locale,
                "Marked “{task}” done.",
                &[("task", &banner.title)],
            )
        } else {
            tr.t_args(
                core_locale,
                "Marked “{task}” not done.",
                &[("task", &banner.title)],
            )
        };
        let undo_label = tr.t(core_locale, "Undo");
        let l_undo = lens.clone();
        let l_dismiss = lens;
        let toast = ToastBanner::new("schedule-undo-toast", &msg, &t, ui_locale)
            .tone(BadgeTone::Success)
            .action(&undo_label)
            .dismiss_label(ui_locale.pick("Dismiss", "关闭"))
            .reduced_motion(reduced_motion)
            .build(
                Some(move |s: &mut S| {
                    let _ = l_undo(s).on_undo_clicked();
                }),
                Some(move |s: &mut S| {
                    l_dismiss(s).on_dismiss_undo();
                }),
            );

        let toast_bottom = if stack_toast_above_pill { 82.0 } else { 16.0 };
        let toast_pin = el()
            .key("schedule-undo-toast-pin")
            .pin(Some(pad_left), None, Some(pad_right), Some(toast_bottom))
            .child(
                col()
                    .w_full()
                    .items_center()
                    .child(el().w_full().max_w(540.0).child(toast)),
            );
        root = root.child(toast_pin);
    }

    root
}

// ---------------------------------------------------------------------------
// Open-Air Cozy Editorial Header, Navigation & Clock Pill
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn build_header<S: 'static>(
    state: &ScheduleViewState,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    is_phone: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let sched = state.schedule.as_ref();
    let transitioning = state.is_mode_transitioning();
    let schedule_eyebrow = tr.t(core_locale, "Schedule");

    let heading_str = sched
        .filter(|_| !transitioning)
        .and_then(|s| s.heading.as_deref())
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| schedule_eyebrow.clone());

    let relative_str = sched
        .filter(|_| !transitioning)
        .and_then(|s| s.relative_label.as_deref())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    // Day view drops the redundant single-day `range_label` (e.g. "Oct 10–10") and shows only
    // "Checked at HH:MM"; Week view shows "{range_label} · Checked at HH:MM".
    let range_str = if state.mode == ScheduleMode::Week && !transitioning {
        sched
            .and_then(|s| s.range_label.as_deref())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    } else {
        None
    };

    let checked_str = sched
        .and_then(|s| s.checked.as_deref())
        .filter(|s| !s.is_empty())
        .map(|time| tr.t_args(core_locale, "Checked at {time}", &[("time", time)]));

    let subtitle_str = match (range_str.as_deref(), checked_str.as_deref()) {
        (Some(r), Some(c)) => Some(format!("{r} · {c}")),
        (Some(r), None) => Some(r.to_string()),
        (None, Some(c)) => Some(c.to_string()),
        (None, None) => None,
    };

    // Open-air editorial title stack: large warm serif month/date + soft subtitle
    let title_size = if is_phone {
        if t.is_pixel() { 22.0 } else { 26.0 }
    } else if t.is_pixel() {
        if ui_locale == UiLocale::Zh {
            24.0
        } else {
            32.0
        }
    } else {
        36.0
    };

    let mut title_stack = col().grow(1.0).min_w(0.0).gap(4.0).child(
        text(heading_str)
            .font(t.font_display(ui_locale, title_size))
            .color(t.ink)
            .wrap(),
    );

    if subtitle_str.is_some() || (state.mode == ScheduleMode::Day && relative_str.is_some()) {
        let mut sub_row = row().w_full().items_center().flex_wrap().gap(8.0);
        if state.mode == ScheduleMode::Day
            && let Some(rel) = relative_str.as_deref()
        {
            sub_row = sub_row.child(
                Badge::new(rel, t, ui_locale)
                    .tone(BadgeTone::Accent)
                    .build(),
            );
        }
        if let Some(sub) = subtitle_str {
            sub_row = sub_row.child(text(sub).font(t.font_caption()).color(t.muted).wrap());
        }
        title_stack = title_stack.child(sub_row);
    }

    let mut title_group = row()
        .key("schedule-title-group")
        .items_center()
        .gap(if is_phone { 10.0 } else { 14.0 })
        .grow(1.0)
        .min_w(0.0);
    if let Some(reg) = assets {
        let icon_sz = if is_phone { 32.0 } else { 42.0 };
        title_group = title_group.child(
            schedule_title_icon(reg, t, icon_sz)
                .key("schedule-title-icon")
                .a11y_hidden(),
        );
    }
    title_group = title_group.child(title_stack);
    let title_group = scenic_header_panel("schedule-header-backing", t, 10.0, title_group);

    // Mode SegmentedControl (Week | Day)
    let week_lbl = tr.t(core_locale, "Week");
    let day_lbl = tr.t(core_locale, "Day");
    let mode_a11y = tr.t(core_locale, "Schedule view");
    let mode_opts = [
        SegmentOption::new(week_lbl.as_str(), ScheduleMode::Week),
        SegmentOption::new(day_lbl.as_str(), ScheduleMode::Day),
    ];
    let l_mode = lens.clone();
    let mode_control = SegmentedControl::new(
        "schedule-mode",
        &mode_a11y,
        &mode_opts,
        state.mode,
        t,
        ui_locale,
    )
    .reduced_motion(reduced_motion)
    .build(move |s: &mut S, mode| l_mode(s).on_mode_selected(mode));

    // Navigation buttons (< This week >) + cute clock pill + subtle Refresh button
    // Disabled during Week <-> Day transition so week offsets are never emitted as day offsets.
    let nav = if transitioning {
        None
    } else {
        sched.and_then(|s| s.navigation)
    };
    let can_prev = nav.is_some_and(|n| n.prev_offset.is_some());
    let can_next = nav.is_some_and(|n| n.next_offset.is_some());
    let at_today = !transitioning && sched.is_some_and(|s| s.offset == 0);
    let prev_a11y = state.previous_nav_label();
    let today_lbl = state.today_nav_label();
    let next_a11y = state.next_nav_label();
    let refresh_a11y = tr.t(core_locale, "Refresh saved plans");
    let refresh_lbl = ui_locale.pick("Refresh", "刷新");
    let prev_glyph = if t.is_pixel() { "<" } else { "‹" };
    let next_glyph = if t.is_pixel() { ">" } else { "›" };

    // Desktop keeps calm compact arrows & soft bordered "This week" pill matching weekly-schedule.png;
    // phones keep generous 40pt touch height.
    let arrow_kind = if is_phone {
        ButtonKind::Secondary
    } else if t.is_pixel() {
        ButtonKind::Compact
    } else {
        ButtonKind::Ghost
    };
    let pill_kind = if is_phone {
        ButtonKind::Secondary
    } else {
        ButtonKind::Compact
    };

    let l_prev = lens.clone();
    let prev_btn = TactileButton::new("schedule-nav-prev", prev_glyph, t, ui_locale)
        .a11y_label(&prev_a11y)
        .kind(arrow_kind)
        .enabled(can_prev)
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| l_prev(s).on_navigate_previous());

    let l_today = lens.clone();
    let today_btn = TactileButton::new("schedule-nav-today", &today_lbl, t, ui_locale)
        .kind(pill_kind)
        .active(!at_today && t.is_pixel())
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| l_today(s).on_jump_today());

    let l_next = lens.clone();
    let next_btn = TactileButton::new("schedule-nav-next", next_glyph, t, ui_locale)
        .a11y_label(&next_a11y)
        .kind(arrow_kind)
        .enabled(can_next)
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| l_next(s).on_navigate_next());

    let clock_pill = build_clock_pill(state, t, core_locale, ui_locale, assets, is_phone);

    let l_refresh = lens;
    let refresh_btn = if is_phone {
        build_phone_refresh_icon_button(
            &refresh_a11y,
            !state.refreshing,
            t,
            reduced_motion,
            move |s: &mut S| {
                l_refresh(s).on_refresh_clicked();
            },
        )
    } else {
        TactileButton::new("schedule-refresh", refresh_lbl, t, ui_locale)
            .a11y_label(&refresh_a11y)
            .kind(ButtonKind::Compact)
            .enabled(!state.refreshing)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| l_refresh(s).on_refresh_clicked())
    };

    let nav_group = row()
        .key("schedule-nav-controls")
        .items_center()
        .flex_wrap()
        .gap(if is_phone { 6.0 } else { 4.0 })
        .child(prev_btn)
        .child(today_btn)
        .child(next_btn);

    let totals_strip = if transitioning {
        row().key("schedule-totals")
    } else {
        build_totals_strip(sched, t, core_locale, ui_locale, tr)
    };

    if is_phone {
        // Two tidy rows on phone:
        // Row 1: Title + subtitle on left, clock pill + compact icon-only Refresh on right.
        // Row 2: Week|Day segmented switch + < Today > date arrows.
        let phone_right_tools = row()
            .items_center()
            .gap(6.0)
            .child(clock_pill)
            .child(refresh_btn);
        col()
            .key("schedule-header")
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .gap(8.0)
                    .child(title_group)
                    .child(phone_right_tools),
            )
            .child(
                row()
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap(6.0)
                    .child(mode_control)
                    .child(nav_group),
            )
            .child(totals_strip)
    } else {
        // Open-air desktop toolbar matching `assets/readme/weekly-schedule.png`:
        // Left: cute calendar icon + large warm serif heading + soft subtitle
        // Right: Week|Day pill, < This week >, delicate vertical hairline, clock pill, Refresh
        let right_toolbar = row()
            .key("schedule-toolbar-right")
            .items_center()
            .flex_wrap()
            .gap(8.0)
            .child(mode_control)
            .child(nav_group)
            .child(
                el().key("schedule-tools-sep")
                    .a11y_hidden()
                    .w(1.0)
                    .h(22.0)
                    .fill(t.line),
            )
            .child(clock_pill)
            .child(refresh_btn);

        col()
            .key("schedule-header")
            .w_full()
            .min_w(0.0)
            .pt(4.0)
            .gap(10.0)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(16.0)
                    .child(title_group)
                    .child(right_toolbar),
            )
            .child(totals_strip)
    }
}

fn schedule_title_icon(reg: &AssetRegistry, t: &Theme, size: f32) -> El {
    if t.is_pixel() {
        gen_icon_el(reg, GenIcon::Schedule, size)
    } else {
        desk_icon_el(reg, DeskIcon::Schedule, size)
    }
}

/// Compact labelled icon-only Refresh button for phone Schedule viewports so the header stays
/// cleanly within two tidy rows without wrapping Refresh onto a third row.
fn build_phone_refresh_icon_button<S: 'static>(
    a11y_label: &str,
    enabled: bool,
    t: &Theme,
    reduced_motion: bool,
    on_click: impl Fn(&mut S) + 'static,
) -> El {
    let icon_col = if enabled { t.ink } else { t.muted.alpha(0.55) };
    let is_pixel = t.is_pixel();
    let icon = canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(10)
                .view_box(16.0, 16.0)
                .rect([5.0, 3.0, 6.0, 2.0], icon_col)
                .rect([11.0, 3.0, 2.0, 5.0], icon_col)
                .rect([9.0, 6.0, 4.0, 2.0], icon_col)
                .rect([3.0, 5.0, 2.0, 6.0], icon_col)
                .rect([5.0, 11.0, 6.0, 2.0], icon_col)
                .rect([11.0, 9.0, 2.0, 2.0], icon_col)
        } else {
            Shape::with_capacity(3)
                .view_box(16.0, 16.0)
                .stroke_svg(
                    "M13.2 8a5.2 5.2 0 1 1-1.35-3.5L13.5 6",
                    1.6,
                    LineCap::Round,
                    icon_col,
                )
                .stroke_svg("M13.5 2.8v3.3h-3.3", 1.6, LineCap::Round, icon_col)
        }
    })
    .a11y_hidden()
    .size(16.0, 16.0);

    let mut base = el()
        .key("schedule-refresh")
        .role("button")
        .label(a11y_label.to_string())
        .focusable(enabled)
        .size(36.0, 36.0)
        .center()
        .focus_ring(2.0, 2.0, t.focus_ring);
    if enabled {
        base = base
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.94);
        if reduced_motion {
            base = base.instant_changes();
        } else {
            base = base
                .press_offset(0.0, 1.0)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
    } else {
        base = base.opacity(0.6);
    }

    let styled = match t.style {
        StyleKind::Soft => base
            .fill(t.surface.alpha(0.88))
            .border(1.0, t.line)
            .radius(t.pill_radius)
            .box_shadow(t.button_shadow(false)),
        StyleKind::Pixel => attach_notched_frame(
            base,
            t.button_fill,
            t.button_high,
            t.button_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            true,
        ),
    };

    if enabled {
        styled.on_press(move |s: &mut S| on_click(s)).child(icon)
    } else {
        styled.child(icon)
    }
}

fn build_clock_pill(
    state: &ScheduleViewState,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_phone: bool,
) -> El {
    let tz = state
        .schedule
        .as_ref()
        .and_then(|s| s.timezone.as_deref())
        .filter(|z| !z.is_empty());
    let is_night = state.clock_theme == EditionKind::Gn;

    let icon_el = if let Some(reg) = assets {
        let ic = if t.is_pixel() {
            gen_icon_el(
                reg,
                if is_night {
                    GenIcon::DeskEvening
                } else {
                    GenIcon::DeskMorning
                },
                18.0,
            )
        } else {
            desk_icon_el(
                reg,
                if is_night {
                    DeskIcon::Evening
                } else {
                    DeskIcon::Morning
                },
                18.0,
            )
        };
        ic.key("clock-theme-icon").a11y_hidden()
    } else {
        el().key("clock-theme-pip")
            .a11y_hidden()
            .size(10.0, 10.0)
            .fill(if is_night { t.accent } else { t.warm })
            .radius(if t.is_pixel() { 0.0 } else { 999.0 })
    };

    let mode_lbl = match (is_night, core_locale) {
        (false, CoreLocale::En) => "Day",
        (false, CoreLocale::ZhCn) => "日间",
        (true, CoreLocale::En) => "Night",
        (true, CoreLocale::ZhCn) => "夜间",
    };

    let clock_text = if state.clock_display.is_empty() {
        mode_lbl.to_string()
    } else {
        state.clock_display.clone()
    };

    let mut inner = row()
        .key("clock-pill-inner")
        .items_center()
        .gap(6.0)
        .child(icon_el)
        .child(text(clock_text).font(t.font_badge(ui_locale)).color(t.ink));

    // Show concise timezone on desktop Soft when room allows; keep phone & Pixel compact.
    if !is_phone
        && !t.is_pixel()
        && let Some(zone) = tz
    {
        let short_zone = zone.rsplit('/').next().unwrap_or(zone).replace('_', " ");
        inner = inner.child(
            text(format!("· {short_zone}"))
                .font(t.font_caption())
                .color(t.muted),
        );
    }

    let a11y_label = match tz {
        Some(zone) => format!("{mode_lbl} · {} · {zone}", state.clock_display),
        None => format!("{mode_lbl} · {}", state.clock_display),
    };

    let base = el()
        .key("schedule-clock-pill")
        .label(a11y_label)
        .px(11.0)
        .py(5.0);

    match t.style {
        StyleKind::Soft => base
            .fill(t.surface.alpha(0.86))
            .border(1.0, t.line)
            .radius(t.pill_radius)
            .child(inner),
        StyleKind::Pixel => attach_flat_notched_frame(
            base.px(10.0 + t.pixel_unit).py(5.0 + t.pixel_unit),
            t.surface,
            t.outline,
            t.pixel_unit,
        )
        .child(inner),
    }
}

fn format_optional_chip_label(prog: TaskProgress, core_locale: CoreLocale) -> Option<String> {
    if prog.optional_total == 0 {
        return None;
    }
    Some(match core_locale {
        CoreLocale::En => {
            if prog.optional_done > 0 {
                format!("{}/{} optional", prog.optional_done, prog.optional_total)
            } else {
                format!("+{} optional", prog.optional_total)
            }
        }
        CoreLocale::ZhCn => {
            if prog.optional_done > 0 {
                format!("可选 {}/{}", prog.optional_done, prog.optional_total)
            } else {
                format!("+{} 可选", prog.optional_total)
            }
        }
    })
}

fn build_totals_strip(
    sched: Option<&ScheduleResponse>,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
) -> El {
    let Some(s) = sched else {
        return row().key("schedule-totals");
    };
    let ev_count = s.totals.events;
    let ev_str = if ev_count == 1 {
        tr.t(core_locale, "1 event")
    } else {
        let count_s = ev_count.to_string();
        tr.t_args(core_locale, "{count} events", &[("count", &count_s)])
    };

    let prog = TaskProgress::from_days(&s.days);
    let mut strip = row()
        .key("schedule-totals")
        .items_center()
        .flex_wrap()
        .gap(6.0)
        .child(
            Badge::new(&ev_str, t, ui_locale)
                .tone(BadgeTone::Neutral)
                .build(),
        );

    if prog.required_total > 0 {
        let done_s = prog.required_done.to_string();
        let total_s = prog.required_total.to_string();
        let tasks_str = tr.t_args(
            core_locale,
            "{done} of {total} done",
            &[("done", &done_s), ("total", &total_s)],
        );
        let task_tone = if prog.all_required_done() {
            BadgeTone::Success
        } else {
            BadgeTone::Accent
        };
        strip = strip.child(Badge::new(&tasks_str, t, ui_locale).tone(task_tone).build());
    } else if prog.optional_total == 0 {
        let zero = "0";
        let zero_str = tr.t_args(core_locale, "{count} to-dos", &[("count", zero)]);
        strip = strip.child(
            Badge::new(&zero_str, t, ui_locale)
                .tone(BadgeTone::Neutral)
                .build(),
        );
    }

    if let Some(opt_lbl) = format_optional_chip_label(prog, core_locale) {
        strip = strip.child(
            Badge::new(&opt_lbl, t, ui_locale)
                .tone(BadgeTone::Neutral)
                .build(),
        );
    }

    strip
}

// ---------------------------------------------------------------------------
// Banners (409 Conflict, Error, Warnings, Unlisted Holidays)
// ---------------------------------------------------------------------------

fn build_conflict_banner<S: 'static>(
    message: &str,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let refresh_lbl = ui_locale.pick("Refresh", "刷新");
    let refresh_a11y = tr.t(core_locale, "Refresh saved plans");
    let l_refresh = lens.clone();
    let l_dismiss = lens;

    let content = row()
        .w_full()
        .items_center()
        .flex_wrap()
        .gap(10.0)
        .child(
            text(message)
                .font(t.font_body_strong())
                .color(t.ink)
                .grow(1.0)
                .min_w(160.0)
                .wrap(),
        )
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(
                    TactileButton::new("schedule-conflict-refresh", refresh_lbl, t, ui_locale)
                        .a11y_label(&refresh_a11y)
                        .kind(ButtonKind::Primary)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| l_refresh(s).on_refresh_clicked()),
                )
                .child(
                    TactileButton::new("schedule-conflict-dismiss", "×", t, ui_locale)
                        .a11y_label(ui_locale.pick("Dismiss", "关闭"))
                        .kind(ButtonKind::Ghost)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| l_dismiss(s).dismiss_conflict()),
                ),
        );

    SurfaceCard::new(t)
        .key("schedule-conflict-banner")
        .padding(12.0)
        .gap(8.0)
        .elevated(true)
        .accent_bar(t.warning)
        .build_with(content)
        .w_full()
        .role("alert")
        .live_region(LiveRegion::Polite)
        .label(message.to_string())
        .transition(motion::inline_reveal(reduced_motion))
}

fn build_error_banner<S: 'static>(
    message: &str,
    t: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let content = row()
        .w_full()
        .items_center()
        .gap(10.0)
        .child(
            text(message)
                .font(t.font_body())
                .color(t.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            TactileButton::new("schedule-error-dismiss", "×", t, ui_locale)
                .a11y_label(ui_locale.pick("Dismiss", "关闭"))
                .kind(ButtonKind::Ghost)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| lens(s).dismiss_error()),
        );

    SurfaceCard::new(t)
        .key("schedule-error-banner")
        .padding(12.0)
        .gap(6.0)
        .accent_bar(t.danger)
        .build_with(content)
        .w_full()
        .role("status")
        .live_region(LiveRegion::Polite)
        .label(message.to_string())
        .transition(motion::inline_reveal(reduced_motion))
}

fn build_warnings_banner(
    warnings: &[String],
    t: &Theme,
    core_locale: CoreLocale,
    tr: &Translator,
    reduced_motion: bool,
) -> El {
    let mut lines = col().w_full().min_w(0.0).gap(4.0);
    for (idx, warning) in warnings.iter().enumerate() {
        lines = lines.child(
            text(tr.t(core_locale, warning))
                .key(format!("warn-{idx}"))
                .font(t.font_caption())
                .color(t.ink)
                .wrap(),
        );
    }

    SurfaceCard::new(t)
        .key("schedule-warnings-banner")
        .padding(12.0)
        .gap(4.0)
        .shadow(false)
        .accent_bar(t.warning)
        .build_with(lines)
        .w_full()
        .role("status")
        .live_region(LiveRegion::Polite)
        .transition(motion::inline_reveal(reduced_motion))
}

fn build_unlisted_holidays_note(
    sched: &ScheduleResponse,
    t: &Theme,
    core_locale: CoreLocale,
    tr: &Translator,
) -> El {
    let mut notes = col().key("schedule-unlisted-holidays").w_full().gap(4.0);
    for (idx, item) in sched.unlisted_holidays.iter().enumerate() {
        let year_s = item.year.to_string();
        let line = tr.t_args(
            core_locale,
            "Not listed yet for {year}: {regions}",
            &[("year", &year_s), ("regions", &item.regions)],
        );
        notes = notes.child(
            text(line)
                .key(format!("unlisted-holiday-{idx}"))
                .font(t.font_caption())
                .color(t.muted)
                .wrap(),
        );
    }
    SurfaceCard::new(t)
        .padding(10.0)
        .shadow(false)
        .build_with(notes)
        .w_full()
}

fn build_loading_state(t: &Theme, is_phone: bool) -> El {
    if is_phone {
        col()
            .key("schedule-loading")
            .w_full()
            .gap(12.0)
            .child(
                SurfaceCard::new(t)
                    .padding(14.0)
                    .build_with(LoadingSkeleton::new("skel-a", 4, t).build())
                    .w_full(),
            )
            .child(
                SurfaceCard::new(t)
                    .padding(14.0)
                    .build_with(LoadingSkeleton::new("skel-b", 3, t).build())
                    .w_full(),
            )
    } else {
        row()
            .key("schedule-loading")
            .w_full()
            .gap(14.0)
            .child(
                SurfaceCard::new(t)
                    .padding(16.0)
                    .build_with(LoadingSkeleton::new("skel-left", 5, t).build())
                    .w(0.0)
                    .grow(1.1)
                    .min_w(0.0),
            )
            .child(
                SurfaceCard::new(t)
                    .padding(16.0)
                    .build_with(LoadingSkeleton::new("skel-right", 5, t).build())
                    .w(0.0)
                    .grow(1.0)
                    .min_w(0.0),
            )
    }
}

// ---------------------------------------------------------------------------
// Week View — Unified Cozy Warm Cream Sheet (7-col desktop / 2-col tablet / 1-col phone)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn build_week_view<S: 'static>(
    state: &ScheduleViewState,
    sched: &ScheduleResponse,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    viewport_w: f32,
    content_inner_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let hairline = t.line.alpha(if t.is_pixel() { 0.9 } else { 0.65 });
    let hairline_w = if t.is_pixel() { t.pixel_unit } else { 1.0 };

    if viewport_w >= WEEK_GRID_BREAKPOINT {
        // Desktop (>= 1020pt): ONE unified rounded warm cream calendar sheet with delicate
        // vertical hairlines and a full-column warm wash on Today (matching `weekly-schedule.png`).
        let col_inner_w = (content_inner_w / 7.0 - 24.0).max(96.0);
        let day_count = sched.days.len();
        let mut sheet_row = row().key("week-sheet-cols").w_full().min_w(0.0);
        for (idx, day) in sched.days.iter().enumerate() {
            let is_last = idx + 1 == day_count;
            let day_col = build_unified_week_column(
                state,
                sched,
                day,
                t,
                core_locale,
                ui_locale,
                tr,
                assets,
                col_inner_w,
                !is_last,
                hairline,
                hairline_w,
                reduced_motion,
                lens.clone(),
            );
            sheet_row = sheet_row.child(day_col);
        }
        wrap_unified_week_sheet(sheet_row, t)
    } else if viewport_w >= PHONE_BREAKPOINT {
        // Tablet (720..1020pt): unified warm cream sheet split into 2-column rows
        let col_inner_w = (content_inner_w * 0.5 - 32.0).max(160.0);
        let chunks: Vec<&[ScheduleDay]> = sched.days.chunks(2).collect();
        let last_chunk_idx = chunks.len().saturating_sub(1);
        let mut grid_col = col().key("week-sheet-tablet").w_full().min_w(0.0);
        for (pair_idx, chunk) in chunks.into_iter().enumerate() {
            let mut pair_row = row()
                .key(format!("week-pair-{pair_idx}"))
                .w_full()
                .min_w(0.0);
            for (c_idx, day) in chunk.iter().enumerate() {
                let has_right_sep = c_idx + 1 < chunk.len();
                let mut cell = build_stacked_week_day_cell(
                    state,
                    sched,
                    day,
                    t,
                    core_locale,
                    ui_locale,
                    tr,
                    assets,
                    col_inner_w,
                    reduced_motion,
                    lens.clone(),
                )
                .w(0.0)
                .grow(1.0)
                .min_w(0.0);
                let bottom_w = if pair_idx < last_chunk_idx {
                    hairline_w
                } else {
                    0.0
                };
                let right_w = if has_right_sep { hairline_w } else { 0.0 };
                if bottom_w > 0.0 || right_w > 0.0 {
                    cell = cell.border_sides([0.0, right_w, bottom_w, 0.0], hairline);
                }
                pair_row = pair_row.child(cell);
            }
            grid_col = grid_col.child(pair_row);
        }
        wrap_unified_week_sheet(grid_col, t)
    } else {
        // Phone (< 720pt): unified cozy warm cream sheet stacked vertically with delicate hairlines
        let col_inner_w = (content_inner_w - 28.0).max(180.0);
        let last_idx = sched.days.len().saturating_sub(1);
        let mut stack = col().key("week-sheet-phone").w_full().min_w(0.0);
        for (idx, day) in sched.days.iter().enumerate() {
            let mut cell = build_stacked_week_day_cell(
                state,
                sched,
                day,
                t,
                core_locale,
                ui_locale,
                tr,
                assets,
                col_inner_w,
                reduced_motion,
                lens.clone(),
            )
            .w_full();
            if idx < last_idx {
                cell = cell.border_sides([0.0, 0.0, hairline_w, 0.0], hairline);
            }
            stack = stack.child(cell);
        }
        wrap_unified_week_sheet(stack, t)
    }
}

/// Wraps the week grid in ONE cohesive warm rounded cream sheet (Soft) or notched 3D pixel sheet
/// (Pixel), matching `assets/readme/weekly-schedule.png`.
fn wrap_unified_week_sheet(inner: El, t: &Theme) -> El {
    let sheet_radius = 22.0;
    match t.style {
        StyleKind::Soft => el()
            .key("schedule-week-grid")
            .w_full()
            .min_w(0.0)
            .fill(t.surface)
            .border(1.0, t.line)
            .radius(sheet_radius)
            .clip_rounded(sheet_radius)
            .box_shadow(t.card_shadow())
            .child(inner),
        StyleKind::Pixel => attach_notched_frame(
            el().key("schedule-week-grid")
                .w_full()
                .min_w(0.0)
                .padding(t.pixel_unit * 2.0),
            t.surface,
            t.bevel_high,
            t.bevel_low,
            t.outline,
            t.drop_shadow,
            t.pixel_unit,
            true,
        )
        .child(inner),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_unified_week_column<S: 'static>(
    state: &ScheduleViewState,
    sched: &ScheduleResponse,
    day: &ScheduleDay,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    col_inner_w: f32,
    has_right_border: bool,
    hairline: Color,
    hairline_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let card_key = format!("week-day-{}", day.date);
    let weekday_lbl = if day.labels.weekday.is_empty() {
        day.date.as_str()
    } else {
        day.labels.weekday.as_str()
    };
    let day_num_lbl = if day.labels.day.is_empty() {
        day.date.rsplit('-').next().unwrap_or(&day.date)
    } else {
        day.labels.day.as_str()
    };

    // Generous warm serif day numeral; Today gets circular filled accent pill + clean "Today" text
    let day_num_box = build_week_day_number(day_num_lbl, day.is_today, true, t, ui_locale);

    let mut day_header = col()
        .key("day-head")
        .w_full()
        .min_h(112.0)
        .items_center()
        .px(8.0)
        .pt(18.0)
        .pb(12.0)
        .gap(5.0)
        .child(
            text(weekday_lbl)
                .font(t.font_eyebrow(ui_locale))
                .color(if day.is_today { t.accent } else { t.muted }),
        )
        .child(day_num_box);

    if day.is_today {
        day_header = day_header.child(
            text(tr.t(core_locale, "Today"))
                .font(t.font_badge(ui_locale))
                .color(t.accent),
        );
    } else {
        // Reserve matching vertical space so weekday headers align cleanly across all 7 columns.
        day_header = day_header.child(el().a11y_hidden().h(15.0));
    }

    if !day.holidays.is_empty() {
        let mut hol_wrap = row()
            .key("day-holidays")
            .w_full()
            .justify_center()
            .flex_wrap()
            .gap(4.0);
        for (idx, hol) in day.holidays.iter().enumerate() {
            hol_wrap = hol_wrap.child(build_holiday_chip(hol, idx, col_inner_w, t, ui_locale));
        }
        day_header = day_header.child(hol_wrap);
    }

    // Events section with cute miniature DeskIcon::Schedule / GenIcon::Schedule + calm "—" empty state
    let events_section = build_week_events_section(
        state,
        sched,
        day,
        t,
        core_locale,
        ui_locale,
        tr,
        assets,
        true,
        reduced_motion,
        lens.clone(),
    );

    // To-dos section with cute miniature DeskIcon::Secretary / GenIcon::Tasks + TaskCheckMarker + TodoIcon
    let tasks_section = build_week_tasks_section(
        state,
        day,
        t,
        core_locale,
        ui_locale,
        tr,
        assets,
        true,
        reduced_motion,
        lens,
    );

    let today_wash = if t.is_night {
        t.wash.alpha(0.75)
    } else {
        t.wash
    };

    let mut column = col()
        .key(card_key)
        .w(0.0)
        .grow(1.0)
        .min_w(0.0)
        .label(if day.labels.full.is_empty() {
            day.date.clone()
        } else {
            day.labels.full.clone()
        })
        .fill(if day.is_today {
            today_wash
        } else {
            Color::TRANSPARENT
        })
        .child(day_header)
        .child(el().a11y_hidden().w_full().h(hairline_w).fill(hairline))
        .child(events_section)
        .child(tasks_section);

    if has_right_border {
        column = column.border_sides([0.0, hairline_w, 0.0, 0.0], hairline);
    }

    column
}

#[allow(clippy::too_many_arguments)]
fn build_stacked_week_day_cell<S: 'static>(
    state: &ScheduleViewState,
    sched: &ScheduleResponse,
    day: &ScheduleDay,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    col_inner_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let card_key = format!("week-day-{}", day.date);
    let is_weekend = is_weekend_iso(&day.date);
    let weekday_lbl = if day.labels.weekday.is_empty() {
        day.date.as_str()
    } else {
        day.labels.weekday.as_str()
    };
    let day_num_lbl = if day.labels.day.is_empty() {
        day.date.rsplit('-').next().unwrap_or(&day.date)
    } else {
        day.labels.day.as_str()
    };

    let day_num_box = build_week_day_number(day_num_lbl, day.is_today, false, t, ui_locale);

    let mut header_row = row()
        .key("day-head")
        .w_full()
        .items_center()
        .gap(10.0)
        .child(day_num_box)
        .child(
            col().grow(1.0).min_w(0.0).gap(2.0).child(
                // `day_num_box` already shows the date number, so display the weekday name here
                // without repeating `"Oct 12"` next to `"12"`.
                text(weekday_lbl)
                    .font(t.font_display(ui_locale, if t.is_pixel() { 16.0 } else { 19.0 }))
                    .color(t.ink)
                    .wrap(),
            ),
        );
    if day.is_today {
        header_row = header_row.child(
            Badge::new(&tr.t(core_locale, "Today"), t, ui_locale)
                .tone(BadgeTone::Accent)
                .build(),
        );
    }

    let mut head_col = col().w_full().min_w(0.0).gap(6.0).child(header_row);
    if !day.holidays.is_empty() {
        let mut hol_wrap = row().key("day-holidays").w_full().flex_wrap().gap(4.0);
        for (idx, hol) in day.holidays.iter().enumerate() {
            hol_wrap = hol_wrap.child(build_holiday_chip(hol, idx, col_inner_w, t, ui_locale));
        }
        head_col = head_col.child(hol_wrap);
    }

    let events_section = build_week_events_section(
        state,
        sched,
        day,
        t,
        core_locale,
        ui_locale,
        tr,
        assets,
        false,
        reduced_motion,
        lens.clone(),
    );
    let tasks_section = build_week_tasks_section(
        state,
        day,
        t,
        core_locale,
        ui_locale,
        tr,
        assets,
        false,
        reduced_motion,
        lens,
    );

    let cell_fill = if day.is_today {
        if t.is_night {
            t.wash.alpha(0.72)
        } else {
            t.wash
        }
    } else if is_weekend {
        t.field.alpha(0.45)
    } else {
        Color::TRANSPARENT
    };

    col()
        .key(card_key)
        .min_w(0.0)
        .px(14.0)
        .py(14.0)
        .gap(10.0)
        .fill(cell_fill)
        .label(if day.labels.full.is_empty() {
            day.date.clone()
        } else {
            day.labels.full.clone()
        })
        .child(head_col)
        .child(events_section)
        .child(tasks_section)
}

fn build_week_day_number(
    day_num_lbl: &str,
    is_today: bool,
    desktop_sheet: bool,
    t: &Theme,
    ui_locale: UiLocale,
) -> El {
    let font_sz = if desktop_sheet {
        if t.is_pixel() {
            if ui_locale == UiLocale::Zh {
                20.0
            } else {
                22.0
            }
        } else {
            28.0
        }
    } else if t.is_pixel() {
        16.0
    } else {
        22.0
    };
    let num_text = text(day_num_lbl)
        .font(t.font_display(ui_locale, font_sz))
        .color(if is_today { t.key_ink } else { t.ink });
    let sz = if desktop_sheet { 44.0 } else { 38.0 };
    let base = el().key("day-num").size(sz, sz).center();
    if is_today {
        match t.style {
            StyleKind::Soft => base.fill(t.key).radius(999.0).child(num_text),
            StyleKind::Pixel => attach_notched_frame(
                base,
                t.key,
                t.key_high,
                t.key_low,
                t.outline,
                t.drop_shadow,
                t.pixel_unit,
                false,
            )
            .child(num_text),
        }
    } else {
        base.child(num_text)
    }
}

fn build_week_mini_heading(
    label: &str,
    assets: Option<&AssetRegistry>,
    is_todos: bool,
    t: &Theme,
    ui_locale: UiLocale,
) -> El {
    let mut heading = row().items_center().gap(6.0);
    if let Some(reg) = assets {
        let icon_el = if t.is_pixel() {
            gen_icon_el(
                reg,
                if is_todos {
                    GenIcon::Tasks
                } else {
                    GenIcon::Schedule
                },
                16.0,
            )
        } else {
            desk_icon_el(
                reg,
                if is_todos {
                    DeskIcon::Secretary
                } else {
                    DeskIcon::Schedule
                },
                16.0,
            )
        };
        heading = heading.child(icon_el.a11y_hidden());
    }
    heading.child(text(label).font(t.font_eyebrow(ui_locale)).color(t.muted))
}

#[allow(clippy::too_many_arguments)]
fn build_week_events_section<S: 'static>(
    state: &ScheduleViewState,
    sched: &ScheduleResponse,
    day: &ScheduleDay,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    desktop_sheet: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let mut ev_col = col()
        .key(format!("week-events-{}", day.date))
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(build_week_mini_heading(
            &tr.t(core_locale, "Events"),
            assets,
            false,
            t,
            ui_locale,
        ));

    if desktop_sheet {
        ev_col = ev_col.px(12.0).pt(16.0).pb(12.0).min_h(136.0);
    }

    if day.events.is_empty() {
        if sched.calendar_error {
            ev_col = ev_col.child(
                text(tr.t(core_locale, "Calendar unavailable"))
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            );
        } else {
            // Calm em-dash matching `assets/readme/weekly-schedule.png` instead of noisy text.
            ev_col = ev_col.child(text("—").font(t.font_body()).color(t.muted.alpha(0.75)));
        }
    } else {
        for ev in &day.events {
            ev_col = ev_col.child(build_week_event_card(
                state,
                &day.date,
                day.is_today,
                ev,
                t,
                core_locale,
                ui_locale,
                tr,
                desktop_sheet,
                reduced_motion,
                lens.clone(),
            ));
        }
    }

    ev_col
}

#[allow(clippy::too_many_arguments)]
fn build_week_tasks_section<S: 'static>(
    state: &ScheduleViewState,
    day: &ScheduleDay,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    desktop_sheet: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let mut task_col = col()
        .key(format!("week-tasks-{}", day.date))
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(build_week_mini_heading(
            &tr.t(core_locale, "To-dos"),
            assets,
            true,
            t,
            ui_locale,
        ));

    if desktop_sheet {
        task_col = task_col.px(12.0).pt(8.0).pb(20.0).min_h(112.0);
    }

    if day.tasks.is_empty() && !day.plan_error.is_error() {
        task_col = task_col.child(text("—").font(t.font_body()).color(t.muted.alpha(0.75)));
    } else {
        let mut ordered_tasks: Vec<&ScheduleTask> = day.tasks.iter().collect();
        ordered_tasks.sort_by_key(|task| state.visual_done_group(&day.date, task));

        for task in ordered_tasks {
            task_col = task_col.child(build_week_task_row(
                state,
                &day.date,
                task,
                t,
                core_locale,
                ui_locale,
                tr,
                assets,
                desktop_sheet,
                reduced_motion,
                lens.clone(),
            ));
        }

        if day.plan_error.is_error() {
            let err_key = match day.plan_error {
                SchedulePlanError::Tasks => "Task records unavailable",
                _ => "Daily plan unavailable",
            };
            task_col = task_col.child(
                text(tr.t(core_locale, err_key))
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            );
        }
    }

    task_col
}

#[allow(clippy::too_many_arguments)]
fn build_week_event_card<S: 'static>(
    state: &ScheduleViewState,
    date: &str,
    on_today_col: bool,
    ev: &ScheduleEvent,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    compact: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let expanded = state.is_event_expanded(date, &ev.id);
    let time_str = format_event_time_compact(ev, core_locale, tr);
    let stripe_color = if !ev.overlaps.is_empty() {
        t.warning
    } else if ev.tbc {
        t.muted
    } else {
        t.accent
    };

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(3.0)
        .child(
            text(time_str)
                .font(t.font_badge(ui_locale))
                .color(if ev.tbc { t.muted } else { t.accent })
                .wrap(),
        )
        .child(
            text(&ev.title)
                .font(t.font_body_strong())
                .color(t.ink)
                .wrap(),
        );

    if !ev.place.is_empty() {
        content = content.child(text(&ev.place).font(t.font_caption()).color(t.muted).wrap());
    }

    if !ev.overlaps.is_empty() {
        let overlap_str = format_overlap_label(&ev.overlaps, core_locale, tr, compact);
        content = content.child(
            row().w_full().items_start().child(
                Badge::new(&overlap_str, t, ui_locale)
                    .tone(BadgeTone::Warning)
                    .build(),
            ),
        );
    }

    let has_details =
        !ev.notes.is_empty() || ev.tbc || (!ev.source.is_empty() && ev.source != "custom");

    if expanded && has_details {
        let mut details = col().key("ev-details").w_full().min_w(0.0).pt(4.0).gap(3.0);
        if ev.tbc {
            details = details.child(
                text(tr.t(core_locale, "Appointment time not yet confirmed"))
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            );
        }
        if !ev.notes.is_empty() {
            details = details.child(text(&ev.notes).font(t.font_caption()).color(t.ink).wrap());
        }
        if !ev.timezone.is_empty() && ev.tbc {
            let tz_lbl = format!("{} · {}", tr.t(core_locale, "Time zone"), ev.timezone);
            details = details.child(text(tz_lbl).font(t.font_caption()).color(t.muted).wrap());
        } else if !ev.source.is_empty() && ev.source != "custom" && ev.source != "draft" {
            let src_lbl = format!("{} · {}", tr.t(core_locale, "Calendar"), ev.source);
            details = details.child(text(src_lbl).font(t.font_caption()).color(t.muted).wrap());
        }
        content = content.child(details);
    }

    let card_key = format!("week-event-{date}-{}", ev.id);
    let date_owned = date.to_string();
    let id_owned = ev.id.clone();

    // Soft warm-tinted card with delicate left accent bar matching `weekly-schedule.png`
    let card_fill = if on_today_col {
        t.surface.alpha(if t.is_night { 0.45 } else { 0.58 })
    } else {
        t.wash.alpha(if t.is_night { 0.40 } else { 0.36 })
    };

    let stripe = if ev.tbc {
        // Dashed look for TBC events: stacked mini dashes in muted tone
        col()
            .a11y_hidden()
            .w(2.5)
            .gap(3.0)
            .py(1.0)
            .child(el().w(2.5).h(6.0).fill(stripe_color))
            .child(el().w(2.5).h(6.0).fill(stripe_color))
            .child(el().w(2.5).h(6.0).fill(stripe_color))
    } else {
        el().a11y_hidden()
            .w(2.5)
            .h_full()
            .min_h(22.0)
            .fill(stripe_color)
            .radius(if t.is_pixel() { 0.0 } else { 999.0 })
    };

    let mut card = row()
        .key(card_key)
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .px(7.0)
        .py(6.0)
        .fill(card_fill)
        .radius(if t.is_pixel() { 0.0 } else { 10.0 })
        .child(stripe)
        .child(content.grow(1.0));

    if has_details {
        let l_press = lens.clone();
        let d1 = date_owned.clone();
        let i1 = id_owned.clone();
        let l_a11y = lens;
        card = card
            .role("button")
            .label(ev.title.clone())
            .expanded(expanded)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .focus_ring(2.0, 1.0, t.focus_ring)
            .on_press(move |s: &mut S| l_press(s).toggle_event_expanded(&d1, &i1))
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    l_a11y(s).toggle_event_expanded(&date_owned, &id_owned);
                    true
                } else {
                    false
                }
            });
        if reduced_motion {
            card = card.instant_changes();
        }
    }

    card
}

#[allow(clippy::too_many_arguments)]
fn build_week_task_row<S: 'static>(
    state: &ScheduleViewState,
    date: &str,
    task: &ScheduleTask,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    compact: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let canonical = canonical_task_id(task);
    let row_key = format!("week-task-{date}-{canonical}");
    let is_pending = state.tick_controller.is_pending(date, canonical);

    let marker = build_task_marker(task, is_pending, 17.0, t);

    let title_font = if compact {
        t.font_caption()
    } else {
        t.font_body()
    };
    let title_el = if task.done {
        text(&task.title)
            .font(title_font)
            .color(t.muted)
            .strike(0, task.title.len(), Some(t.muted))
            .grow(1.0)
            .min_w(0.0)
            .wrap()
    } else {
        text(&task.title)
            .font(title_font)
            .color(t.ink)
            .grow(1.0)
            .min_w(0.0)
            .wrap()
    };

    let mut title_line = row().w_full().min_w(0.0).gap(5.0);
    if let Some(icon_el) = task_type_icon_el(assets, task, 15.0) {
        title_line = title_line.child(icon_el.pt(1.0));
    }
    title_line = title_line.child(title_el);

    let mut meta_col = col().grow(1.0).min_w(0.0).gap(3.0).child(title_line);

    if !task.done {
        let mut tags = row().w_full().flex_wrap().gap(4.0);
        let mut has_tags = false;

        if task.marker.as_deref() == Some("due") {
            tags = tags.child(
                Badge::new(&tr.t(core_locale, "Deadline"), t, ui_locale)
                    .tone(BadgeTone::Warning)
                    .build(),
            );
            has_tags = true;
        }
        if !task.project.is_empty() {
            tags = tags.child(build_user_label_chip(
                &task.project,
                BadgeTone::Neutral,
                t,
                ui_locale,
            ));
            has_tags = true;
        }
        if task.optional {
            tags = tags.child(
                Badge::new(&tr.t(core_locale, "Optional"), t, ui_locale)
                    .tone(BadgeTone::Neutral)
                    .build(),
            );
            has_tags = true;
        }
        if task.status == "partial" || task.status == "blocked" {
            let status_key = if task.status == "partial" {
                "Partial"
            } else {
                "Blocked"
            };
            tags = tags.child(
                Badge::new(&tr.t(core_locale, status_key), t, ui_locale)
                    .tone(if task.status == "blocked" {
                        BadgeTone::Danger
                    } else {
                        BadgeTone::Warning
                    })
                    .build(),
            );
            has_tags = true;
        }
        if has_tags {
            meta_col = meta_col.child(tags);
        }
        if !task.due_label.is_empty() {
            meta_col = meta_col.child(
                text(&task.due_label)
                    .font(t.font_caption())
                    .color(t.muted)
                    .wrap(),
            );
        }
        if let Some(trig) = format_morning_trigger(task, core_locale, tr, compact) {
            meta_col = meta_col.child(build_full_width_chip(
                &trig,
                BadgeTone::Accent,
                t,
                ui_locale,
            ));
        }
    }

    let mut row_el = row()
        .key(row_key)
        .w_full()
        .min_w(0.0)
        .min_h(if compact { 30.0 } else { 42.0 })
        .gap(7.0)
        .px(5.0)
        .py(4.0)
        .radius(if t.is_pixel() { 0.0 } else { 8.0 })
        .child(el().pt(1.0).child(marker))
        .child(meta_col);

    if reduced_motion {
        row_el = row_el.instant_changes();
    } else {
        row_el = row_el.animated_changes().reflow_motion(motion::SETTLE);
    }

    if task.tickable {
        let date_owned = date.to_string();
        let id_owned = canonical.to_string();
        let d1 = date_owned.clone();
        let i1 = id_owned.clone();
        let l_press = lens.clone();
        let l_a11y = lens;
        row_el = row_el
            .role("checkbox")
            .label(task.title.clone())
            .checked(task.done)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 1.0, t.focus_ring)
            .on_press(move |s: &mut S| {
                let _ = l_press(s).on_tick_clicked(&d1, &i1);
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    let _ = l_a11y(s).on_tick_clicked(&date_owned, &id_owned);
                    true
                } else {
                    false
                }
            });
        if !reduced_motion {
            row_el = row_el
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
    } else {
        let status_lbl = task_readonly_status_label(task, core_locale, tr);
        row_el = row_el
            .role("checkbox")
            .label(format!("{} — {status_lbl}", task.title))
            .checked(task.done)
            .disabled(true);
    }

    row_el
}

// ---------------------------------------------------------------------------
// Cozy Day View (Editorial 2-panel desktop / stacked phone)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn build_day_view<S: 'static>(
    state: &ScheduleViewState,
    sched: &ScheduleResponse,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    viewport_w: f32,
    content_inner_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let Some(day) = sched.days.first() else {
        return EmptyState::new(
            "day-empty",
            &tr.t(core_locale, "Schedule"),
            &tr.t(core_locale, "Nothing saved"),
            t,
            ui_locale,
        )
        .build(assets.map(|reg| schedule_title_icon(reg, t, 36.0)), None);
    };

    let is_narrow = viewport_w < DAY_SPLIT_BREAKPOINT;
    let events_panel_inner_w = if is_narrow {
        (content_inner_w - 36.0).max(180.0)
    } else {
        ((content_inner_w - 18.0) * (1.12 / 2.12) - 36.0).max(220.0)
    };

    let events_panel = build_day_events_panel(
        state,
        sched,
        day,
        t,
        core_locale,
        ui_locale,
        tr,
        assets,
        is_narrow,
        events_panel_inner_w,
        reduced_motion,
        lens.clone(),
    );

    let tasks_panel = build_day_tasks_panel(
        state,
        day,
        t,
        core_locale,
        ui_locale,
        tr,
        assets,
        is_narrow,
        reduced_motion,
        lens,
    );

    if is_narrow {
        col()
            .key("schedule-day-layout")
            .w_full()
            .min_w(0.0)
            .gap(16.0)
            .child(events_panel.w_full())
            .child(tasks_panel.w_full())
    } else {
        row()
            .key("schedule-day-layout")
            .w_full()
            .min_w(0.0)
            .gap(18.0)
            .child(events_panel.w(0.0).grow(1.12).min_w(0.0))
            .child(tasks_panel.w(0.0).grow(1.0).min_w(0.0))
    }
}

#[allow(clippy::too_many_arguments)]
fn build_day_events_panel<S: 'static>(
    state: &ScheduleViewState,
    sched: &ScheduleResponse,
    day: &ScheduleDay,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    is_narrow: bool,
    panel_inner_w: f32,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let ev_count = day.events.len();
    let count_str = if ev_count == 1 {
        tr.t(core_locale, "1 event")
    } else {
        let c = ev_count.to_string();
        tr.t_args(core_locale, "{count} events", &[("count", &c)])
    };

    let header_icon = assets.map(|reg| {
        if t.is_pixel() {
            SectionHeaderIcon::Gen(reg.gen_icon(GenIcon::Schedule))
        } else {
            SectionHeaderIcon::Desk(reg.desk_icon(DeskIcon::Schedule))
        }
    });

    let header = EditorialSectionHeader::new(
        "01",
        &tr.t(core_locale, "Schedule"),
        header_icon,
        t,
        ui_locale,
    )
    .subtitle(&count_str)
    .tint(t.section_tints.schedule)
    .build()
    .key("day-events-head");

    let mut content = col().w_full().min_w(0.0).gap(12.0).child(header);

    // 1. Top chips strip: holidays, all-day events, and deadline markers (all wrapping-safe!)
    let all_day_events: Vec<&ScheduleEvent> = day.events.iter().filter(|e| e.all_day).collect();
    let deadline_tasks: Vec<&ScheduleTask> = day
        .tasks
        .iter()
        .filter(|task| task.marker.as_deref() == Some("due"))
        .collect();

    if !day.holidays.is_empty() || !all_day_events.is_empty() || !deadline_tasks.is_empty() {
        let mut chips = row().key("day-top-chips").w_full().flex_wrap().gap(6.0);
        for (idx, hol) in day.holidays.iter().enumerate() {
            chips = chips.child(build_holiday_chip(hol, idx, panel_inner_w, t, ui_locale));
        }
        for ev in &all_day_events {
            let label = if ev.place.is_empty() {
                format!("{} · {}", tr.t(core_locale, "All day"), ev.title)
            } else {
                format!(
                    "{} · {} ({})",
                    tr.t(core_locale, "All day"),
                    ev.title,
                    ev.place
                )
            };
            chips = chips.child(build_wrapping_chip(
                format!("day-allday-{}", ev.id),
                &label,
                BadgeTone::Accent,
                panel_inner_w,
                t,
                ui_locale,
            ));
        }
        for task in &deadline_tasks {
            let label = format!("{} · {}", tr.t(core_locale, "Deadline"), task.title);
            chips = chips.child(build_wrapping_chip(
                format!("day-deadline-{}", canonical_task_id(task)),
                &label,
                BadgeTone::Warning,
                panel_inner_w,
                t,
                ui_locale,
            ));
        }
        content = content.child(chips);
    }

    // 2. Timed chronological timeline (preserving exact server UTC/DST-safe order; never re-sorted!)
    let timed_events: Vec<&ScheduleEvent> =
        day.events.iter().filter(|e| !e.all_day && !e.tbc).collect();
    // 3. Time-unconfirmed (TBC) events kept in their own clear group outside the timed timeline
    let tbc_events: Vec<&ScheduleEvent> =
        day.events.iter().filter(|e| !e.all_day && e.tbc).collect();

    let ended_count = timed_events.iter().filter(|e| e.state == "past").count();
    let has_non_past = timed_events.iter().any(|e| e.state != "past");
    let fold_past_on_phone = is_narrow && ended_count > 0 && has_non_past;
    let has_live = timed_events
        .iter()
        .any(|e| matches!(e.state.as_str(), "past" | "now" | "next"));
    let first_next_id = timed_events
        .iter()
        .find(|e| e.state == "next")
        .map(|e| e.id.as_str());

    if fold_past_on_phone {
        let c = ended_count.to_string();
        let earlier_lbl = tr.t_args(core_locale, "Earlier today · {count}", &[("count", &c)]);
        let l_earlier = lens;
        content = content.child(
            TactileButton::new("day-earlier-toggle", &earlier_lbl, t, ui_locale)
                .kind(ButtonKind::Compact)
                .active(state.earlier_events_open)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| l_earlier(s).toggle_earlier_events()),
        );
    }

    if timed_events.is_empty() && tbc_events.is_empty() && all_day_events.is_empty() {
        let msg = if sched.calendar_error {
            tr.t(core_locale, "Calendar unavailable")
        } else {
            tr.t(core_locale, "Nothing on the calendar.")
        };
        content = content.child(
            el().w_full()
                .px(14.0)
                .py(12.0)
                .fill(t.wash.alpha(0.6))
                .radius(if t.is_pixel() { 0.0 } else { 12.0 })
                .child(text(msg).font(t.font_body()).color(t.muted).wrap()),
        );
    }

    if !timed_events.is_empty() {
        let mut list = col().key("day-events-list").w_full().min_w(0.0).gap(9.0);
        // Place "Now · HH:MM" AFTER all events that have already started (`past` / `now`) and
        // BEFORE the first upcoming (`next`) event (or at the bottom when all events have started).
        let show_now_line = day.is_today && has_live;
        let mut now_placed = !show_now_line;

        for ev in &timed_events {
            if !now_placed && ev.state == "next" {
                list = list.child(build_now_divider(state, t, core_locale, ui_locale, tr));
                now_placed = true;
            }
            if fold_past_on_phone && ev.state == "past" && !state.earlier_events_open {
                continue;
            }
            let is_next_up = first_next_id == Some(ev.id.as_str());
            list = list.child(build_day_event_card(
                &day.date,
                ev,
                is_next_up,
                is_narrow,
                panel_inner_w,
                t,
                core_locale,
                ui_locale,
                tr,
            ));
        }

        if !now_placed {
            list = list.child(build_now_divider(state, t, core_locale, ui_locale, tr));
        }

        content = content.child(list);
    }

    if !tbc_events.is_empty() {
        let mut tbc_section = col()
            .key("day-tbc-events")
            .w_full()
            .min_w(0.0)
            .pt(if timed_events.is_empty() { 0.0 } else { 4.0 })
            .gap(8.0)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(
                        text(tr.t(core_locale, "To be scheduled"))
                            .font(t.font_eyebrow(ui_locale))
                            .color(t.muted),
                    )
                    .child(el().a11y_hidden().grow(1.0).h(1.0).fill(t.line)),
            );

        for ev in &tbc_events {
            tbc_section = tbc_section.child(build_day_event_card(
                &day.date,
                ev,
                false,
                is_narrow,
                panel_inner_w,
                t,
                core_locale,
                ui_locale,
                tr,
            ));
        }
        content = content.child(tbc_section);
    }

    SurfaceCard::new(t)
        .key("day-events-panel")
        .padding(if is_narrow { 14.0 } else { 18.0 })
        .gap(12.0)
        .build_with(content)
}

fn build_now_divider(
    state: &ScheduleViewState,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
) -> El {
    let label = if state.clock_display.is_empty() {
        tr.t(core_locale, "Now")
    } else {
        tr.t_args(
            core_locale,
            "Now · {time}",
            &[("time", &state.clock_display)],
        )
    };
    let dot = el()
        .a11y_hidden()
        .size(9.0, 9.0)
        .fill(t.accent)
        .radius(if t.is_pixel() { 0.0 } else { 999.0 });

    row()
        .key("day-now-line")
        .w_full()
        .items_center()
        .gap(8.0)
        .py(3.0)
        .child(dot)
        .child(text(label).font(t.font_badge(ui_locale)).color(t.accent))
        .child(
            el().a11y_hidden()
                .grow(1.0)
                .h(2.0)
                .fill(t.accent.alpha(0.65)),
        )
}

#[allow(clippy::too_many_arguments)]
fn build_day_event_card(
    date: &str,
    ev: &ScheduleEvent,
    is_next_up: bool,
    is_narrow: bool,
    panel_inner_w: f32,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
) -> El {
    let is_now = ev.state == "now";
    let is_past = ev.state == "past";

    let start_str = if !ev.start_label.is_empty() {
        tr.t(core_locale, &ev.start_label)
    } else if ev.tbc {
        tr.t(core_locale, "TBC")
    } else if ev.continues {
        tr.t(core_locale, "Continues")
    } else if ev.all_day {
        tr.t(core_locale, "All day")
    } else {
        ev.start.clone()
    };

    let end_str = if !ev.end_label.is_empty() {
        ev.end_label.clone()
    } else {
        ev.end.clone()
    };

    // Event title + short pastel status badges
    let mut title_row = row().w_full().items_center().flex_wrap().gap(6.0).child(
        text(&ev.title)
            .font(t.font_body_strong())
            .color(if is_past { t.muted } else { t.ink })
            .wrap(),
    );

    if is_now {
        title_row = title_row.child(
            Badge::new(&tr.t(core_locale, "Now"), t, ui_locale)
                .tone(BadgeTone::Accent)
                .build(),
        );
    }
    if is_next_up {
        title_row = title_row.child(
            Badge::new(&tr.t(core_locale, "Next up"), t, ui_locale)
                .tone(BadgeTone::Warning)
                .build(),
        );
    }
    if ev.tbc {
        title_row = title_row.child(
            Badge::new(&tr.t(core_locale, "TBC"), t, ui_locale)
                .tone(BadgeTone::Warning)
                .build(),
        );
    }
    if ev.continues {
        title_row = title_row.child(
            Badge::new(&tr.t(core_locale, "Continues"), t, ui_locale)
                .tone(BadgeTone::Neutral)
                .build(),
        );
    }
    if is_past {
        title_row = title_row.child(
            Badge::new(&tr.t(core_locale, "Ended"), t, ui_locale)
                .tone(BadgeTone::Neutral)
                .build(),
        );
    }

    let mut body_col = col().grow(1.0).min_w(0.0).gap(4.0).child(title_row);

    // Overlap warning rendered as a content-hugging wrapping chip inside a row so it hugs its
    // text cleanly on desktop AND wraps cleanly without overflowing on 390pt phones.
    if !ev.overlaps.is_empty() {
        let overlap_lbl = format_overlap_label(&ev.overlaps, core_locale, tr, false);
        let overlap_max_w = (panel_inner_w - if is_narrow { 96.0 } else { 116.0 }).max(120.0);
        body_col = body_col.child(row().w_full().min_w(0.0).child(build_wrapping_chip(
            format!("day-overlap-{}", ev.id),
            &overlap_lbl,
            BadgeTone::Warning,
            overlap_max_w,
            t,
            ui_locale,
        )));
    }

    if !ev.place.is_empty() {
        body_col = body_col.child(text(&ev.place).font(t.font_caption()).color(t.muted).wrap());
    }

    if !ev.notes.is_empty() {
        body_col = body_col.child(
            text(&ev.notes)
                .font(t.font_caption())
                .color(if is_past { t.muted } else { t.ink })
                .wrap(),
        );
    }

    if ev.tbc {
        let tbc_meta = if ev.timezone.is_empty() {
            tr.t(core_locale, "Appointment time not yet confirmed")
        } else {
            format!(
                "{} · {} · {}",
                tr.t(core_locale, "Appointment time not yet confirmed"),
                tr.t(core_locale, "Time zone"),
                ev.timezone
            )
        };
        body_col = body_col.child(text(tbc_meta).font(t.font_caption()).color(t.muted).wrap());
    } else if !ev.source.is_empty() && ev.source != "custom" {
        let src_meta = format!("{} · {}", tr.t(core_locale, "Calendar"), ev.source);
        body_col = body_col.child(text(src_meta).font(t.font_caption()).color(t.muted).wrap());
    }

    let stripe_color = if !ev.overlaps.is_empty() {
        t.warning
    } else if is_past {
        t.line
    } else if ev.tbc {
        t.muted
    } else {
        t.accent
    };

    // Warm tinted event cards matching `schedule.css` (brightest card when happening now)
    let bg = if is_now {
        t.surface_elevated
    } else if is_past {
        t.wash.alpha(0.36)
    } else {
        t.wash.alpha(if t.is_night { 0.56 } else { 0.62 })
    };

    let border_w = if is_now { 2.0 } else { 1.0 };
    let border_c = if is_now { t.accent } else { t.line.alpha(0.75) };

    let mut inner = row()
        .key("ev-inner")
        .w_full()
        .min_w(0.0)
        .gap(if is_narrow { 8.0 } else { 10.0 })
        .child(
            el().a11y_hidden()
                .w(if is_now { 5.0 } else { 4.0 })
                .h_full()
                .min_h(28.0)
                .fill(stripe_color)
                .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
        );

    // Timed events show a compact time column (~54pt on phone, ~64pt on desktop); TBC events
    // already live in their own section and display their TBC badge inline without wasting a column.
    if !ev.tbc {
        let is_long_start_label = ev.continues || start_str.chars().count() > 5;
        let start_font = if is_long_start_label {
            t.font_badge(ui_locale)
        } else {
            t.font_body_strong()
        };
        let time_w = if is_narrow { 54.0 } else { 64.0 };
        let mut time_col = col().w(time_w).min_w(52.0).gap(2.0).child(
            text(start_str)
                .font(start_font)
                .color(if is_past {
                    t.muted
                } else if is_now {
                    t.accent
                } else {
                    t.ink
                })
                .wrap(),
        );
        if !end_str.is_empty() {
            time_col = time_col.child(text(end_str).font(t.font_caption()).color(t.muted).wrap());
        }
        inner = inner.child(time_col);
    }

    inner = inner.child(body_col);

    let key = format!("day-event-{date}-{}", ev.id);
    match t.style {
        StyleKind::Soft => {
            let mut card = el()
                .key(key)
                .w_full()
                .min_w(0.0)
                .px(if is_narrow { 10.0 } else { 12.0 })
                .py(11.0)
                .fill(bg)
                .border(border_w, border_c)
                .radius(14.0)
                .child(inner);
            if is_now {
                card = card.box_shadow(t.button_shadow(false));
            }
            card
        }
        StyleKind::Pixel => attach_notched_frame(
            el().key(key)
                .w_full()
                .min_w(0.0)
                .px((if is_narrow { 10.0 } else { 12.0 }) + t.pixel_unit)
                .py(10.0 + t.pixel_unit),
            bg,
            if is_now { t.accent_high } else { t.bevel_high },
            t.bevel_low,
            if is_now { t.outline } else { t.line },
            t.drop_shadow,
            t.pixel_unit,
            is_now,
        )
        .child(inner),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_day_tasks_panel<S: 'static>(
    state: &ScheduleViewState,
    day: &ScheduleDay,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    is_narrow: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let checklist_tasks: Vec<&ScheduleTask> = day
        .tasks
        .iter()
        .filter(|task| task.marker.as_deref() != Some("due") && !task.closed)
        .collect();

    let prog = TaskProgress::from_days(std::slice::from_ref(day));
    let all_done = prog.all_required_done();

    // Partition by `visual_done_group` so a just-ticked row stays in place while its Undo toast
    // is active ("rows never move under the finger") and smoothly spring-settles once Undo ends.
    let open_tasks: Vec<&ScheduleTask> = checklist_tasks
        .iter()
        .copied()
        .filter(|task| !state.visual_done_group(&day.date, task))
        .collect();
    let done_tasks: Vec<&ScheduleTask> = checklist_tasks
        .iter()
        .copied()
        .filter(|task| state.visual_done_group(&day.date, task))
        .collect();

    let tasks_subtitle = {
        let mut parts = Vec::new();
        if prog.required_total > 0 {
            parts.push(format!("{}/{}", prog.required_done, prog.required_total));
        }
        if let Some(opt_lbl) = format_optional_chip_label(prog, core_locale) {
            parts.push(opt_lbl);
        }
        parts.join(" · ")
    };

    let header_icon = assets.map(|reg| {
        if t.is_pixel() {
            SectionHeaderIcon::Gen(reg.gen_icon(GenIcon::Tasks))
        } else {
            SectionHeaderIcon::Desk(reg.desk_icon(DeskIcon::Done))
        }
    });

    let todos_title = tr.t(core_locale, "To-dos");
    let mut header_builder =
        EditorialSectionHeader::new("02", &todos_title, header_icon, t, ui_locale)
            .tint(t.section_tints.tasks);
    if !tasks_subtitle.is_empty() {
        header_builder = header_builder.subtitle(&tasks_subtitle);
    }
    let header = header_builder.build().key("day-tasks-head");

    let mut content = col().w_full().min_w(0.0).gap(12.0).child(header);

    if day.plan_error.is_error() {
        let err_key = match day.plan_error {
            SchedulePlanError::Tasks => "Task records unavailable",
            _ => "Daily plan unavailable",
        };
        content = content.child(
            text(tr.t(core_locale, err_key))
                .font(t.font_body())
                .color(t.muted)
                .wrap(),
        );
    } else if checklist_tasks.is_empty() {
        let empty_msg = if day.is_today {
            tr.t(core_locale, "Nothing planned for today.")
        } else {
            tr.t(core_locale, "No to-dos saved")
        };
        let cta = if !day.is_future {
            let cta_lbl = tr.t(core_locale, "Add a routine with your secretary");
            let prefill = tr.t(core_locale, "Add a daily routine: ");
            let l_chat = lens;
            Some(
                TactileButton::new("day-add-routine", &cta_lbl, t, ui_locale)
                    .kind(ButtonKind::Secondary)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| {
                        l_chat(s).on_open_quick_chat(Some(prefill.clone()));
                    }),
            )
        } else {
            None
        };
        let empty_icon = assets.map(|reg| {
            if t.is_pixel() {
                gen_icon_el(reg, GenIcon::Tasks, 34.0)
            } else {
                desk_icon_el(reg, DeskIcon::Habit, 34.0)
            }
        });
        content = content.child(
            EmptyState::new(
                "day-tasks-empty",
                &tr.t(core_locale, "To-dos"),
                &empty_msg,
                t,
                ui_locale,
            )
            .build(empty_icon, cta),
        );
    } else {
        // Progress bar or future note (using exact same `prog.required_done / prog.required_total`)
        if day.is_future {
            content = content.child(
                text(tr.t(
                    core_locale,
                    "Planned for this day. You can tick these on the day.",
                ))
                .font(t.font_body())
                .color(t.muted)
                .wrap(),
            );
        } else if prog.required_total > 0 {
            let done_s = prog.required_done.to_string();
            let total_s = prog.required_total.to_string();
            let prog_label = if all_done {
                if day.is_today {
                    tr.t(core_locale, "All done for today")
                } else {
                    tr.t(core_locale, "All done")
                }
            } else {
                tr.t_args(
                    core_locale,
                    "{done} of {total} done",
                    &[("done", &done_s), ("total", &total_s)],
                )
            };
            let fraction = prog.required_done as f32 / prog.required_total as f32;
            content = content.child(
                col()
                    .key("day-progress")
                    .w_full()
                    .gap(7.0)
                    .child(
                        text(&prog_label)
                            .font(t.font_display(
                                ui_locale,
                                if t.is_pixel() {
                                    if ui_locale == UiLocale::Zh {
                                        12.0
                                    } else {
                                        14.0
                                    }
                                } else {
                                    19.0
                                },
                            ))
                            .color(if all_done { t.success } else { t.ink }),
                    )
                    .child(
                        ProgressBar::flex(fraction, t)
                            .key("day-progress-bar")
                            .label(&prog_label)
                            .fill_color(if all_done { t.success } else { t.key })
                            .build(),
                    ),
            );
            if all_done && day.is_today && checklist_tasks.iter().any(|task| task.kind == "routine")
            {
                content = content.child(
                    text(tr.t(core_locale, "Routines come back on their next day."))
                        .font(t.font_caption())
                        .color(t.muted)
                        .wrap(),
                );
            }
        }

        // Single keyed parent column so settling a ticked task spring-reorders it cleanly into Done
        let mut rows_col = col().key("day-checklist-rows").w_full().min_w(0.0).gap(9.0);

        for task in &open_tasks {
            rows_col = rows_col.child(build_day_task_row(
                state,
                &day.date,
                task,
                t,
                core_locale,
                ui_locale,
                tr,
                assets,
                is_narrow,
                reduced_motion,
                lens.clone(),
            ));
        }

        if !done_tasks.is_empty() {
            let fold_collapsed = open_tasks.is_empty() && !state.done_section_open;
            let done_c = done_tasks.len().to_string();
            let done_head_lbl = tr.t_args(core_locale, "Done · {count}", &[("count", &done_c)]);

            if open_tasks.is_empty() {
                let l_fold = lens.clone();
                rows_col = rows_col.child(
                    TactileButton::new("day-done-fold", &done_head_lbl, t, ui_locale)
                        .kind(ButtonKind::Compact)
                        .active(state.done_section_open)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| l_fold(s).toggle_done_section()),
                );
            } else {
                rows_col = rows_col.child(
                    row()
                        .key("day-done-divider")
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .pt(4.0)
                        .child(
                            text(done_head_lbl)
                                .font(t.font_eyebrow(ui_locale))
                                .color(t.muted),
                        )
                        .child(el().a11y_hidden().grow(1.0).h(1.0).fill(t.line)),
                );
            }

            if !fold_collapsed {
                for task in &done_tasks {
                    rows_col = rows_col.child(build_day_task_row(
                        state,
                        &day.date,
                        task,
                        t,
                        core_locale,
                        ui_locale,
                        tr,
                        assets,
                        is_narrow,
                        reduced_motion,
                        lens.clone(),
                    ));
                }
            }
        }

        content = content.child(rows_col);
    }

    SurfaceCard::new(t)
        .key("day-tasks-panel")
        .padding(if is_narrow { 14.0 } else { 18.0 })
        .gap(12.0)
        .build_with(content)
}

#[allow(clippy::too_many_arguments)]
fn build_day_task_row<S: 'static>(
    state: &ScheduleViewState,
    date: &str,
    task: &ScheduleTask,
    t: &Theme,
    core_locale: CoreLocale,
    ui_locale: UiLocale,
    tr: &Translator,
    assets: Option<&AssetRegistry>,
    is_narrow: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut ScheduleViewState + Clone + 'static,
) -> El {
    let canonical = canonical_task_id(task);
    let row_key = format!("day-task-{date}-{canonical}");
    let is_pending = state.tick_controller.is_pending(date, canonical);

    let marker = build_task_marker(task, is_pending, 22.0, t);

    let title_el = if task.done {
        text(&task.title)
            .font(t.font_body_strong())
            .color(t.muted)
            .strike(0, task.title.len(), Some(t.muted))
            .grow(1.0)
            .min_w(0.0)
            .wrap()
    } else {
        text(&task.title)
            .font(t.font_body_strong())
            .color(t.ink)
            .grow(1.0)
            .min_w(0.0)
            .wrap()
    };

    let mut title_line = row().w_full().min_w(0.0).items_center().gap(7.0);
    if let Some(icon_el) = task_type_icon_el(assets, task, 17.0) {
        title_line = title_line.child(icon_el);
    }
    title_line = title_line.child(title_el);

    let mut text_col = col().grow(1.0).min_w(0.0).gap(5.0).child(title_line);

    let mut meta_row = row().w_full().items_center().flex_wrap().gap(6.0);
    let mut has_meta = false;

    if !task.time_label.is_empty() {
        meta_row = meta_row.child(
            text(&task.time_label)
                .font(t.font_badge(ui_locale))
                .color(if task.done { t.muted } else { t.accent }),
        );
        has_meta = true;
    }
    if !task.project.is_empty() {
        meta_row = meta_row.child(build_user_label_chip(
            &task.project,
            BadgeTone::Neutral,
            t,
            ui_locale,
        ));
        has_meta = true;
    }
    if !task.cadence.is_empty() {
        meta_row = meta_row.child(
            Badge::new(&task.cadence, t, ui_locale)
                .tone(BadgeTone::Accent)
                .build(),
        );
        has_meta = true;
    }
    if !task.due_label.is_empty() {
        meta_row = meta_row.child(
            Badge::new(&task.due_label, t, ui_locale)
                .tone(if task.due_soft {
                    BadgeTone::Neutral
                } else {
                    BadgeTone::Warning
                })
                .build(),
        );
        has_meta = true;
    }
    if !task.done && (task.status == "partial" || task.status == "blocked") {
        let status_key = if task.status == "partial" {
            "Partial"
        } else {
            "Blocked"
        };
        meta_row = meta_row.child(
            Badge::new(&tr.t(core_locale, status_key), t, ui_locale)
                .tone(if task.status == "blocked" {
                    BadgeTone::Danger
                } else {
                    BadgeTone::Warning
                })
                .build(),
        );
        has_meta = true;
    }
    if task.optional {
        meta_row = meta_row.child(
            Badge::new(&tr.t(core_locale, "Optional"), t, ui_locale)
                .tone(BadgeTone::Neutral)
                .build(),
        );
        has_meta = true;
    }

    if has_meta {
        text_col = text_col.child(meta_row);
    }

    if let Some(trig) = format_morning_trigger(task, core_locale, tr, false) {
        text_col = text_col.child(
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .px(8.0)
                .py(4.0)
                .fill(t.accent_wash.alpha(if task.done { 0.35 } else { 0.72 }))
                .radius(if t.is_pixel() { 0.0 } else { 8.0 })
                .child(
                    el().a11y_hidden()
                        .size(6.0, 6.0)
                        .fill(if task.done { t.muted } else { t.accent })
                        .radius(if t.is_pixel() { 0.0 } else { 999.0 }),
                )
                .child(
                    text(trig)
                        .font(t.font_caption())
                        .color(if task.done {
                            t.muted
                        } else {
                            t.accent_badge_ink
                        })
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }

    if !task.done {
        let detail = match (task.detail.is_empty(), task.report_detail.is_empty()) {
            (false, false) => Some(format!("{} · {}", task.detail, task.report_detail)),
            (false, true) => Some(task.detail.clone()),
            (true, false) => Some(task.report_detail.clone()),
            (true, true) => None,
        };
        if let Some(d) = detail {
            text_col = text_col.child(text(d).font(t.font_caption()).color(t.muted).wrap());
        }
    }

    let inner = row()
        .key("task-row-inner")
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(12.0)
        .child(marker)
        .child(text_col);

    let bg = if task.done {
        t.wash.alpha(0.42)
    } else {
        t.field
    };
    let min_h = if is_narrow { 58.0 } else { 54.0 };

    let mut row_el = match t.style {
        StyleKind::Soft => el()
            .key(row_key)
            .w_full()
            .min_w(0.0)
            .min_h(min_h)
            .px(13.0)
            .py(11.0)
            .fill(bg)
            .border(
                1.0,
                if task.done {
                    t.line.alpha(0.65)
                } else {
                    t.line
                },
            )
            .radius(14.0)
            .child(inner),
        StyleKind::Pixel => attach_notched_frame(
            el().key(row_key)
                .w_full()
                .min_w(0.0)
                .min_h(min_h)
                .px(12.0 + t.pixel_unit)
                .py(10.0 + t.pixel_unit),
            bg,
            t.bevel_high,
            t.bevel_low,
            t.line,
            t.drop_shadow,
            t.pixel_unit,
            false,
        )
        .child(inner),
    };

    if reduced_motion {
        row_el = row_el.instant_changes();
    } else {
        row_el = row_el.animated_changes().reflow_motion(motion::SETTLE);
    }

    if task.tickable {
        let date_owned = date.to_string();
        let id_owned = canonical.to_string();
        let d1 = date_owned.clone();
        let i1 = id_owned.clone();
        let l_press = lens.clone();
        let l_a11y = lens;
        row_el = row_el
            .role("checkbox")
            .label(task.title.clone())
            .checked(task.done)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .press_brightness(0.95)
            .focus_ring(2.0, 2.0, t.focus_ring)
            .on_press(move |s: &mut S| {
                let _ = l_press(s).on_tick_clicked(&d1, &i1);
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    let _ = l_a11y(s).on_tick_clicked(&date_owned, &id_owned);
                    true
                } else {
                    false
                }
            });
        if !reduced_motion {
            row_el = row_el
                .press_offset(0.0, 1.5)
                .press_motion(motion::PRESS_DOWN, motion::SNAP);
        }
    } else {
        let status_lbl = task_readonly_status_label(task, core_locale, tr);
        row_el = row_el
            .role("checkbox")
            .label(format!("{} — {status_lbl}", task.title))
            .checked(task.done)
            .disabled(true);
    }

    row_el
}

// ---------------------------------------------------------------------------
// Shared Visual Primitives & Formatting Helpers
// ---------------------------------------------------------------------------

fn task_marker_status(task: &ScheduleTask) -> TaskMarkerStatus {
    if task.done || task.status == "done" {
        TaskMarkerStatus::Done
    } else if task.status == "partial" {
        TaskMarkerStatus::Partial
    } else if task.status == "blocked" {
        TaskMarkerStatus::Blocked
    } else {
        TaskMarkerStatus::Open
    }
}

/// Renders GoodMorning's cozy `TaskCheckMarker` (`○` / `◐` / `✓` / blocked in Soft, notched
/// square pixel box in Pixel), gently softened while in-flight or read-only.
fn build_task_marker(task: &ScheduleTask, pending: bool, size: f32, t: &Theme) -> El {
    let alpha = if pending {
        0.58
    } else if !task.tickable {
        0.65
    } else {
        1.0
    };
    el().key("task-checkbox-box")
        .a11y_hidden()
        .opacity(alpha)
        .child(
            TaskCheckMarker::new(task_marker_status(task), t)
                .size(size)
                .build(),
        )
}

/// Maps `ScheduleTask::icon` / `kind` / `marker` onto GoodMorning's cute `TodoIcon` (or
/// `DeskIcon::Habit` for habits) so tasks carry warm visual personality.
fn task_type_icon_el(assets: Option<&AssetRegistry>, task: &ScheduleTask, size: f32) -> Option<El> {
    let reg = assets?;
    let icon_el = match task.icon.as_str() {
        "deadline" => todo_icon_el(reg, TodoIcon::Deadline, size),
        "oneoff" | "one-off" => todo_icon_el(reg, TodoIcon::OneOff, size),
        "prep" => todo_icon_el(reg, TodoIcon::Prep, size),
        "project" => todo_icon_el(reg, TodoIcon::Project, size),
        "routine" => todo_icon_el(reg, TodoIcon::Routine, size),
        "habit" => desk_icon_el(reg, DeskIcon::Habit, size),
        _ if task.marker.as_deref() == Some("due") => todo_icon_el(reg, TodoIcon::Deadline, size),
        _ if task.kind == "routine" => todo_icon_el(reg, TodoIcon::Routine, size),
        _ if !task.project.is_empty() => todo_icon_el(reg, TodoIcon::Project, size),
        _ => todo_icon_el(reg, TodoIcon::OneOff, size),
    };
    Some(
        icon_el
            .a11y_hidden()
            .opacity(if task.done { 0.45 } else { 1.0 }),
    )
}

fn chip_colors(tone: BadgeTone, t: &Theme) -> (Color, Color, Color) {
    match tone {
        BadgeTone::Neutral => (t.wash, t.muted, t.line),
        BadgeTone::Accent => (t.accent_wash, t.accent_badge_ink, t.accent),
        BadgeTone::Success => (t.success.alpha(0.18), t.ink, t.success),
        BadgeTone::Warning => (t.warning.alpha(0.20), t.ink, t.warning),
        BadgeTone::Danger => (t.danger.alpha(0.20), t.ink, t.danger),
        BadgeTone::Rain => (t.rain.alpha(0.22), t.ink, t.rain),
    }
}

/// Compact badge for user-authored labels (such as project names) that preserves original mixed
/// case in Pixel mode instead of forcing Silkscreen ALL-CAPS.
fn build_user_label_chip(label: &str, tone: BadgeTone, t: &Theme, ui_locale: UiLocale) -> El {
    if !t.is_pixel() {
        return Badge::new(label, t, ui_locale).tone(tone).build();
    }
    let (bg, fg, _border_c) = chip_colors(tone, t);
    attach_flat_notched_frame(
        el().px(7.0 + t.pixel_unit).py(2.5 + t.pixel_unit),
        bg,
        t.line,
        t.pixel_unit,
    )
    .child(text(label).font(t.font_caption()).color(fg))
}

/// Full-width wrapping chip for narrow columns & event cards (zero horizontal overflow).
fn build_full_width_chip(label: &str, tone: BadgeTone, t: &Theme, ui_locale: UiLocale) -> El {
    let (bg, fg, border_c) = chip_colors(tone, t);
    let chip_font = if t.is_pixel() {
        t.font_caption()
    } else {
        t.font_badge(ui_locale)
    };
    let chip_text = text(label)
        .font(chip_font)
        .color(fg)
        .w_full()
        .min_w(0.0)
        .wrap();
    match t.style {
        StyleKind::Soft => col()
            .w_full()
            .min_w(0.0)
            .px(8.0)
            .py(3.0)
            .fill(bg)
            .border(1.0, border_c)
            .radius(8.0)
            .child(chip_text),
        StyleKind::Pixel => attach_flat_notched_frame(
            col()
                .w_full()
                .min_w(0.0)
                .px(8.0 + t.pixel_unit)
                .py(3.0 + t.pixel_unit),
            bg,
            t.line,
            t.pixel_unit,
        )
        .child(chip_text),
    }
}

/// Content-hugging wrapping chip bounded by `max_w` so long titles (such as 74-char all-day
/// events or long holidays on 390pt phones) wrap cleanly without ever overflowing horizontally.
fn build_wrapping_chip(
    key: String,
    label: &str,
    tone: BadgeTone,
    max_w: f32,
    t: &Theme,
    ui_locale: UiLocale,
) -> El {
    let (bg, fg, border_c) = chip_colors(tone, t);
    let inner_max = (max_w - 22.0).max(80.0);
    let chip_font = if t.is_pixel() {
        t.font_caption()
    } else {
        t.font_badge(ui_locale)
    };
    let chip_text = text(label)
        .font(chip_font)
        .color(fg)
        .max_w(inner_max)
        .min_w(0.0)
        .wrap();
    match t.style {
        StyleKind::Soft => col()
            .key(key)
            .max_w(max_w)
            .min_w(0.0)
            .px(9.0)
            .py(4.0)
            .fill(bg)
            .border(1.0, border_c)
            .radius(10.0)
            .child(chip_text),
        StyleKind::Pixel => attach_flat_notched_frame(
            col()
                .key(key)
                .max_w(max_w)
                .min_w(0.0)
                .px(9.0 + t.pixel_unit)
                .py(4.0 + t.pixel_unit),
            bg,
            t.line,
            t.pixel_unit,
        )
        .child(chip_text),
    }
}

fn build_holiday_chip(
    hol: &ScheduleHoliday,
    idx: usize,
    max_w: f32,
    t: &Theme,
    ui_locale: UiLocale,
) -> El {
    let is_workday = hol.kind == "workday";
    build_wrapping_chip(
        format!("hol-{idx}"),
        &hol.title,
        if is_workday {
            BadgeTone::Neutral
        } else {
            BadgeTone::Accent
        },
        max_w,
        t,
        ui_locale,
    )
}

/// Shared `when.morning_before` reminder formatter used across BOTH Week and Day views so missing
/// `trigger_label` falls back cleanly, while narrow 7-column Week cards use a concise chip.
fn format_morning_trigger(
    task: &ScheduleTask,
    core_locale: CoreLocale,
    tr: &Translator,
    compact: bool,
) -> Option<String> {
    let before = task.when.as_ref().and_then(|w| w.morning_before.as_deref());
    if compact {
        if let Some(time) = before {
            return Some(match core_locale {
                CoreLocale::En => format!("Before {time}"),
                CoreLocale::ZhCn => format!("{time} 前提醒"),
            });
        }
        if !task.trigger_label.is_empty() {
            return Some(task.trigger_label.clone());
        }
        return None;
    }
    if !task.trigger_label.is_empty() {
        return Some(task.trigger_label.clone());
    }
    before.map(|time| {
        let zone = task.timezone.as_deref().unwrap_or("");
        tr.t_args(
            core_locale,
            "Reminder trigger: you start the morning briefing before {time} ({zone})",
            &[("time", time), ("zone", zone)],
        )
    })
}

fn format_overlap_label(
    overlaps: &[String],
    core_locale: CoreLocale,
    tr: &Translator,
    compact: bool,
) -> String {
    if compact {
        return match core_locale {
            CoreLocale::En => "Overlaps".to_string(),
            CoreLocale::ZhCn => "时间冲突".to_string(),
        };
    }
    let sep = if core_locale == CoreLocale::ZhCn {
        "、"
    } else {
        ", "
    };
    let joined = overlaps.join(sep);
    tr.t_args(core_locale, "Overlaps {events}", &[("events", &joined)])
}

fn task_readonly_status_label(
    task: &ScheduleTask,
    core_locale: CoreLocale,
    tr: &Translator,
) -> String {
    let key = if task.done || task.status == "done" {
        "Done"
    } else if task.status == "partial" {
        "Partial"
    } else if task.status == "blocked" {
        "Blocked"
    } else {
        "Not completed"
    };
    tr.t(core_locale, key)
}

fn format_event_time_compact(
    ev: &ScheduleEvent,
    core_locale: CoreLocale,
    tr: &Translator,
) -> String {
    if ev.all_day {
        return tr.t(core_locale, "All day");
    }
    if ev.tbc {
        return tr.t(core_locale, "TBC");
    }
    let start = if !ev.start_label.is_empty() {
        tr.t(core_locale, &ev.start_label)
    } else if ev.continues {
        tr.t(core_locale, "Continues")
    } else {
        ev.start.clone()
    };
    let end = if !ev.end_label.is_empty() {
        ev.end_label.as_str()
    } else {
        ev.end.as_str()
    };
    if !end.is_empty() && !start.is_empty() {
        format!("{start}–{end}")
    } else {
        start
    }
}
