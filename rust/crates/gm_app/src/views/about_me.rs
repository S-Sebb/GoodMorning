//! Cozy About Me profile, memory, news countries, extras, and holiday settings view
//! (`gm_app::views::about_me`).
//!
//! Full parity with `assets/web/about-me.js`:
//! - Welcoming secretary greeting header (`PortraitAvatar` + warm serif heading + italic greeting),
//! - `01 Profile`: in-place field editor emitting `AppCommand::SaveAboutMe`, showing pending/saved/
//!   error status and preserving unsaved edits when a save fails,
//! - `02 Memory`: editable prose `parts` carrying `memory.revision` + `projects` with open-todo counts,
//! - `03 News & Extras`: news countries chips + 4 `TactileSwitch` toggles (`anime_updates`,
//!   `game_sales`, `stock_report` with holdings preview, `weekly_letter`),
//! - `04 Calendar & Holidays`: calendar link badge + holiday countries chips & inline region picker.

use gm_core::appearance::Locale;
use gm_core::secondary::{AboutMeResponse, HolidayRegionChoice};
use gm_ui::assets::{self, AssetRegistry, DeskIcon};
use gm_ui::motion;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, EditorialSectionHeader, EmptyState, LoadingSkeleton,
    PortraitAvatar, QUICK_CHAT_FLOAT_MIN_W, SectionHeaderIcon, SpeechBubbleCard, SpeechTailSide,
    SurfaceCard, TactileButton, TactileSwitch, ThemedScrollPane, attach_notched_frame,
    scenic_header_panel,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, LineCap, Shape, canvas_with, col, el, row, text, text_input};

use crate::shell::DESKTOP_NAV_BREAKPOINT;
use crate::state::{AboutMeFieldStatus, AppCommand, GoodMorningAppState};
use crate::{tr, tr_or};

/// Renders the About Me route inside the unified GoodMorning shell.
pub fn about_me_view(
    state: &GoodMorningAppState,
    theme: &Theme,
    assets: Option<&AssetRegistry>,
    viewport: (f32, f32),
    reduced_motion: bool,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_desktop = viewport.0 >= DESKTOP_NAV_BREAKPOINT;
    let is_wide = viewport.0 >= 840.0;
    let two_col = viewport.0 >= 920.0;
    let pad_x = if viewport.0 >= 1200.0 {
        48.0
    } else if is_desktop {
        32.0
    } else {
        16.0
    };
    let show_qc_pill = !state.is_offline_route() && viewport.0 >= QUICK_CHAT_FLOAT_MIN_W;
    let pad_bottom = state.about_me_bottom_pad();

    let mut page = col()
        .key("about-me-page")
        .w_full()
        .max_w(1360.0)
        .min_w(0.0)
        .px(pad_x)
        .pt(if is_desktop { 16.0 } else { 10.0 })
        .gap(if is_desktop { 20.0 } else { 14.0 })
        .on_layout_tx(move |s: &mut GoodMorningAppState, rect, tx| {
            if !s.record_about_me_layout(None, Some(rect[3]), show_qc_pill) {
                tx.live_only();
            }
        });

    if state.about_me.loading && state.about_me.data.is_none() {
        page = page.child(
            SurfaceCard::new(theme)
                .key("about-me-loading")
                .padding(if is_desktop { 28.0 } else { 20.0 })
                .build_with(LoadingSkeleton::new("about-me-skel", 6, theme).build()),
        );
    } else if let Some(data) = state.about_me.data.as_ref() {
        // 0. Open-air secretary greeting banner
        page = page.child(render_greeting_hero(
            data, state, theme, locale, ui_locale, assets, is_wide,
        ));

        if data.readonly {
            page = page.child(
                SurfaceCard::new(theme)
                    .key("about-me-readonly-note")
                    .padding(if is_desktop { 18.0 } else { 14.0 })
                    .accent_bar(theme.warning)
                    .build_with(
                        text(tr_or(
                            locale,
                            "Setup is not finished yet, so this page is currently read-only.",
                            "初始化尚未完成，当前页面为只读预览状态。",
                        ))
                        .font(theme.font_body())
                        .color(theme.muted)
                        .wrap(),
                    ),
            );
        }

        let profile_card = render_profile_card(
            data,
            state,
            theme,
            locale,
            ui_locale,
            assets,
            is_desktop,
            false,
            reduced_motion,
        );
        let memory_card = render_memory_card(
            data,
            state,
            theme,
            locale,
            ui_locale,
            assets,
            is_desktop,
            false,
            reduced_motion,
        );
        let extras_card = render_news_and_extras_card(
            data,
            state,
            theme,
            locale,
            ui_locale,
            assets,
            is_desktop,
            false,
            reduced_motion,
        );
        let calendar_card = render_calendar_card(
            data,
            state,
            theme,
            locale,
            ui_locale,
            assets,
            is_desktop,
            false,
            reduced_motion,
        );

        if two_col {
            // Two independent stacked columns prevent a tall Memory card from leaving a gap below Profile.
            page = page.child(
                row()
                    .key("about-me-desktop-cols")
                    .w_full()
                    .min_w(0.0)
                    .items_start()
                    .gap(20.0)
                    .child(
                        col()
                            .key("about-me-left-col")
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(20.0)
                            .child(profile_card)
                            .child(extras_card),
                    )
                    .child(
                        col()
                            .key("about-me-right-col")
                            .w(0.0)
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(20.0)
                            .child(memory_card)
                            .child(calendar_card),
                    ),
            );
        } else {
            page = page
                .child(profile_card)
                .child(memory_card)
                .child(extras_card)
                .child(calendar_card);
        }
    } else {
        page = page.child(
            EmptyState::new(
                "about-me-empty",
                &tr_or(locale, "About me", "关于我"),
                &tr_or(
                    locale,
                    "Load your profile, secretary memory, news countries, and briefing extras.",
                    "加载你的个人资料、秘书记忆、新闻国家和简报拓展设置。",
                ),
                theme,
                ui_locale,
            )
            .build(
                assets.map(|r| assets::desk_icon_el(r, DeskIcon::Secretary, 36.0)),
                Some(
                    TactileButton::new(
                        "about-me-load-btn",
                        &tr_or(locale, "Load profile", "加载资料"),
                        theme,
                        ui_locale,
                    )
                    .kind(ButtonKind::Primary)
                    .reduced_motion(reduced_motion)
                    .build(|s: &mut GoodMorningAppState| {
                        s.about_me.loading = true;
                        s.push_command(AppCommand::FetchAboutMe);
                    }),
                ),
            ),
        );
    }

    let centered = col()
        .key("about-me-center")
        .w_full()
        .min_w(0.0)
        .items_center()
        .pb(pad_bottom)
        .child(page);

    col()
        .key("about-me-scroll-host")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .on_layout_tx(move |s: &mut GoodMorningAppState, rect, tx| {
            if !s.record_about_me_layout(Some(rect[3]), None, show_qc_pill) {
                tx.live_only();
            }
        })
        .child(
            ThemedScrollPane::new("about-me-scroll", theme)
                .show_scrollbar(is_desktop)
                .reduced_motion(reduced_motion)
                .build(centered),
        )
}

fn render_greeting_hero(
    data: &AboutMeResponse,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_wide: bool,
) -> El {
    let heading = if !data.secretary.heading.trim().is_empty() {
        tr(locale, &data.secretary.heading)
    } else {
        tr_or(
            locale,
            "What your secretary remembers about you",
            "秘书为你记住的关于你",
        )
    };
    let greeting = if !data.secretary.greeting.trim().is_empty() {
        let normalized = data
            .secretary
            .greeting
            .replace(
                "Change anything here, or just tell me.",
                "You can edit these details here, or just tell me what’s changed.",
            )
            .replace("what's changed", "what’s changed");
        tr(locale, &normalized)
    } else {
        tr_or(
            locale,
            "Edit any line in place — every change saves right away without losing your notes.",
            "每一项都可以直接就地编辑，修改会即时保存，安心顺手。",
        )
    };

    let heading_el = scenic_header_panel(
        "about-me-heading-backing",
        theme,
        10.0,
        text(heading)
            .font(theme.font_display(ui_locale, if is_wide { 26.0 } else { 20.0 }))
            .color(theme.ink)
            .wrap(),
    );

    if is_wide {
        // Desktop (`>= 840pt`): avatar sits to the LEFT of the greeting bubble with a left-pointing
        // speech-bubble tail directed cleanly toward the secretary.
        let mut speech_row = row().w_full().min_w(0.0).items_start().gap(12.0);
        if let Some(reg) = assets {
            speech_row = speech_row.child(
                PortraitAvatar::new(reg, state.secretary_avatar(), 60.0, theme)
                    .custom_image(state.active_custom_avatar_profile())
                    .ring(theme.line)
                    .build(),
            );
        }
        speech_row = speech_row.child(
            SpeechBubbleCard::new(theme)
                .key("about-me-greeting-bubble")
                .tail_side(SpeechTailSide::Left)
                .pointer_y(16.0)
                .padding(14.0)
                .build(
                    text(greeting)
                        .font(theme.font_commentary(ui_locale))
                        .color(theme.ink)
                        .w_full()
                        .min_w(0.0)
                        .wrap(),
                )
                .grow(1.0)
                .min_w(0.0),
        );
        col()
            .key("about-me-hero")
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .child(heading_el)
            .child(speech_row)
    } else {
        // Phone (`< 840pt`): compact page heading above the portrait and tailed speech bubble.
        let mut speech_row = row().w_full().min_w(0.0).items_start().gap(10.0);
        if let Some(reg) = assets {
            speech_row = speech_row.child(
                PortraitAvatar::new(reg, state.secretary_avatar(), 44.0, theme)
                    .custom_image(state.active_custom_avatar_profile())
                    .ring(theme.line)
                    .build(),
            );
        }
        speech_row = speech_row.child(
            SpeechBubbleCard::new(theme)
                .key("about-me-greeting-bubble")
                .tail_side(SpeechTailSide::Left)
                .pointer_y(14.0)
                .padding(12.0)
                .build(
                    text(greeting)
                        .font(theme.font_commentary(ui_locale))
                        .color(theme.ink)
                        .w_full()
                        .min_w(0.0)
                        .wrap(),
                )
                .grow(1.0)
                .min_w(0.0),
        );
        col()
            .key("about-me-hero")
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(heading_el)
            .child(speech_row)
    }
}

fn format_friendly_birthday(raw: &str, label: &str, locale: Locale) -> String {
    const MONTHS_EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let max_day_for_month = |year: Option<u32>, month: u32| -> u32 {
        match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => match year {
                Some(y)
                    if (y.is_multiple_of(4) && !y.is_multiple_of(100)) || y.is_multiple_of(400) =>
                {
                    29
                }
                Some(_) => 28,
                None => 29,
            },
            _ => 0,
        }
    };
    let try_parse_iso = |s: &str| -> Option<String> {
        let parts: Vec<&str> = s.split('-').collect();
        if parts.len() == 3
            && parts[0].len() == 4
            && let (Ok(year), Ok(month), Ok(day)) = (
                parts[0].parse::<u32>(),
                parts[1].parse::<u32>(),
                parts[2].parse::<u32>(),
            )
            && (1..=12).contains(&month)
            && day >= 1
            && day <= max_day_for_month(Some(year), month)
        {
            return Some(match locale {
                Locale::En => format!("{} {day}, {year}", MONTHS_EN[(month - 1) as usize]),
                Locale::ZhCn => format!("{year}年{month}月{day}日"),
            });
        }
        if parts.len() == 2
            && let (Ok(month), Ok(day)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>())
            && (1..=12).contains(&month)
            && day >= 1
            && day <= max_day_for_month(None, month)
        {
            return Some(match locale {
                Locale::En => format!("{} {day}", MONTHS_EN[(month - 1) as usize]),
                Locale::ZhCn => format!("{month}月{day}日"),
            });
        }
        None
    };

    let trimmed_raw = raw.trim();
    let trimmed_lbl = label.trim();
    if let Some(formatted) = try_parse_iso(trimmed_raw) {
        return formatted;
    }
    if let Some(formatted) = try_parse_iso(trimmed_lbl) {
        return formatted;
    }
    if !trimmed_lbl.is_empty() {
        trimmed_lbl.to_string()
    } else {
        trimmed_raw.to_string()
    }
}

fn format_friendly_gender(raw: &str, label: &str, locale: Locale) -> String {
    let raw_lc = raw.trim().to_ascii_lowercase();
    let lbl_lc = label.trim().to_ascii_lowercase();
    let key = if !raw_lc.is_empty() {
        raw_lc.as_str()
    } else {
        lbl_lc.as_str()
    };
    match key {
        "unspecified" | "neutral" | "prefer not to say" => tr_or(locale, "Neutral", "暂不填写"),
        "woman" | "female" => tr_or(locale, "Woman", "女性"),
        "man" | "male" => tr_or(locale, "Man", "男性"),
        "" => String::new(),
        _ if !label.trim().is_empty() => tr(locale, label),
        _ => raw.trim().to_string(),
    }
}

fn edit_pencil_icon(color: Color, is_pixel: bool) -> El {
    canvas_with(move |_, _| {
        if is_pixel {
            Shape::with_capacity(8)
                .view_box(16.0, 16.0)
                .rect([10.0, 2.0, 3.0, 3.0], color)
                .rect([8.0, 4.0, 3.0, 3.0], color)
                .rect([6.0, 6.0, 3.0, 3.0], color)
                .rect([4.0, 8.0, 3.0, 3.0], color)
                .rect([3.0, 11.0, 2.0, 2.0], color)
        } else {
            Shape::with_capacity(3).view_box(16.0, 16.0).stroke_svg(
                "M11.4 2.6 L13.4 4.6 L5.2 12.8 L2.6 13.4 L3.2 10.8 Z",
                1.45,
                LineCap::Round,
                color,
            )
        }
    })
    .a11y_hidden()
    .size(13.0, 13.0)
}

#[allow(clippy::too_many_arguments)]
fn render_profile_card(
    data: &AboutMeResponse,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_desktop: bool,
    stretch: bool,
    reduced_motion: bool,
) -> El {
    let icon = assets.map(|r| SectionHeaderIcon::Desk(r.desk_icon(DeskIcon::Secretary)));

    let p = &data.profile;
    // City and offset; the full time zone name lives in the Location Picker.
    let saved_place = state.location.current_summary();
    let location_combined = if !saved_place.is_empty() {
        saved_place
    } else if !p.city.trim().is_empty() {
        p.city.trim().to_string()
    } else {
        p.timezone.trim().to_string()
    };
    let aria_group_label = if !p.secretary_name.trim().is_empty() {
        p.secretary_name.trim().to_string()
    } else {
        tr_or(locale, "Secretary", "私人秘书")
    };
    type ProfileGroup<'a> = (String, Vec<(&'a str, String, String, bool)>);
    let groups: Vec<ProfileGroup<'_>> = vec![
        (
            tr_or(locale, "About you", "关于你"),
            vec![
                (
                    "user_name",
                    tr_or(locale, "Your name", "你的称呼"),
                    p.user_name.clone(),
                    false,
                ),
                (
                    "birthday",
                    tr_or(locale, "Birthday", "生日"),
                    format_friendly_birthday(&p.birthday.value, &p.birthday.label, locale),
                    false,
                ),
                (
                    "gender",
                    tr_or(locale, "Gender", "性别"),
                    format_friendly_gender(&p.gender.value, &p.gender.label, locale),
                    false,
                ),
                (
                    "location",
                    tr_or(locale, "Location", "位置"),
                    location_combined,
                    false,
                ),
            ],
        ),
        (
            tr_or(locale, "Your days", "日常作息"),
            vec![
                (
                    "work_days",
                    tr_or(locale, "Work days", "工作日"),
                    p.work_days.clone(),
                    false,
                ),
                (
                    "work_hours",
                    tr_or(locale, "Work hours", "工作时间"),
                    p.work_hours.clone(),
                    false,
                ),
                (
                    "sleep_time",
                    tr_or(locale, "Sleep time", "就寝时间"),
                    p.sleep_time.clone(),
                    false,
                ),
            ],
        ),
        (
            tr_or(locale, "Work", "工作"),
            vec![
                (
                    "occupations",
                    tr_or(locale, "Occupations", "职业"),
                    p.occupations.clone(),
                    false,
                ),
                (
                    "industry",
                    tr_or(locale, "Industry", "行业"),
                    p.industry.clone(),
                    false,
                ),
            ],
        ),
        (
            aria_group_label,
            vec![
                (
                    "secretary_name",
                    tr_or(locale, "Secretary name", "秘书名字"),
                    if p.secretary_name.trim().is_empty() {
                        let active = state
                            .secretary_name()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or("Mina");
                        match locale {
                            Locale::En => format!("{active} · default"),
                            Locale::ZhCn => format!("{active} · 默认"),
                        }
                    } else {
                        p.secretary_name.clone()
                    },
                    false,
                ),
                (
                    "secretary_tone",
                    tr_or(locale, "Secretary tone", "秘书语气"),
                    p.secretary_tone.clone(),
                    false,
                ),
                (
                    "special_needs",
                    tr_or(locale, "Special notes", "特别偏好"),
                    p.special_needs.clone(),
                    true,
                ),
            ],
        ),
    ];

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 20.0 } else { 14.0 })
        .child(
            EditorialSectionHeader::new(
                "",
                &tr_or(locale, "Profile", "个人资料"),
                icon,
                theme,
                ui_locale,
            )
            .compact(!is_desktop)
            .tint(theme.section_tints.weather)
            .build(),
        );
    if stretch {
        content = content.grow(1.0);
    }

    for (group_title, rows) in groups {
        let mut group_col = col().w_full().min_w(0.0).gap(10.0).child(
            el().pt(4.0).pb(2.0).child(
                text(group_title)
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted),
            ),
        );
        for (field_id, label, value, multiline) in rows {
            let is_location = field_id == "location";
            let field_def = data.fields.iter().find(|f| f.field == field_id);
            let editable = !is_location && !data.readonly && field_def.is_none_or(|f| f.editable);
            let max_len = field_def.and_then(|f| f.max_length);
            let raw_val = match field_id {
                "birthday" => p.birthday.value.clone(),
                "gender" => p.gender.value.clone(),
                "secretary_name" => p.secretary_name.clone(),
                _ => value.clone(),
            };
            group_col = group_col.child(render_editable_field_row(
                field_id,
                &label,
                &value,
                &raw_val,
                editable,
                multiline,
                max_len,
                false,
                data,
                state,
                theme,
                locale,
                ui_locale,
                is_desktop,
                reduced_motion,
            ));
        }
        content = content.child(group_col);
    }

    SurfaceCard::new(theme)
        .key("about-profile-card")
        .padding(if is_desktop { 24.0 } else { 16.0 })
        .stretch(stretch)
        .build_with(content)
        .w_full()
}

fn render_bulleted_or_plain_text(
    raw: &str,
    font: rune::tok::TextStyle,
    text_color: Color,
    bullet_color: Color,
) -> El {
    let has_bullets = raw
        .lines()
        .any(|l| l.trim_start().starts_with("- ") || l.trim_start().starts_with("• "));
    if !has_bullets {
        return text(raw).w_full().min_w(0.0).font(font).color(text_color).wrap();
    }
    let mut lines_col = col().w_full().min_w(0.0).gap(4.0);
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let bullet_rest = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("• "));
        if let Some(rest) = bullet_rest {
            lines_col = lines_col.child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_start()
                    .gap(7.0)
                    .child(
                        text("•")
                            .font(font)
                            .color(bullet_color)
                            .shrink_by(0.0),
                    )
                    .child(
                        text(rest)
                            .grow(1.0)
                            .min_w(0.0)
                            .font(font)
                            .color(text_color)
                            .wrap(),
                    ),
            );
        } else {
            lines_col = lines_col.child(
                text(trimmed)
                    .w_full()
                    .min_w(0.0)
                    .font(font)
                    .color(text_color)
                    .wrap(),
            );
        }
    }
    lines_col
}

#[allow(clippy::too_many_arguments)]
fn render_editable_field_row(
    field_id: &str,
    label: &str,
    display_value: &str,
    raw_value: &str,
    editable: bool,
    multiline: bool,
    max_length: Option<usize>,
    requires_revision: bool,
    data: &AboutMeResponse,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let is_editing = state
        .about_me
        .active_edit
        .as_ref()
        .is_some_and(|e| e.field == field_id);
    let feedback = state.about_me.field_feedback.get(field_id);

    let mut container = col()
        .key(format!("about-row-{field_id}"))
        .w_full()
        .min_w(0.0)
        .px(16.0)
        .py(match (is_editing || multiline, is_desktop) {
            (true, _) => 14.0,
            (false, true) => 7.0,
            (false, false) => 6.0,
        })
        .gap(8.0)
        .fill(if is_editing { theme.wash } else { theme.field })
        .border(
            if theme.is_pixel() {
                theme.pixel_unit
            } else {
                1.0
            },
            theme.line,
        )
        .radius(if theme.is_pixel() { 0.0 } else { 12.0 });

    if is_editing && let Some(edit) = state.about_me.active_edit.as_ref() {
        let pending = matches!(edit.status, AboutMeFieldStatus::Pending);
        let editor = if field_id == "gender" {
            render_gender_editor(
                data,
                &edit.selected_choice,
                !pending,
                theme,
                locale,
                ui_locale,
                reduced_motion,
            )
        } else {
            let input_key = format!("about-input-{field_id}");
            let placeholder = if field_id == "birthday" {
                tr_or(
                    locale,
                    "MM-DD (leave blank to clear)",
                    "MM-DD（留空则清除）",
                )
            } else {
                tr_or(locale, "Type a new value…", "输入新内容…")
            };
            let mut input = text_input(&edit.text, theme.font_body())
                .key(input_key)
                .label(label.to_string())
                .placeholder(placeholder, theme.placeholder)
                .color(if pending { theme.muted } else { theme.ink })
                .no_focus_ring()
                .w_full()
                .min_h(if multiline { 64.0 } else { 20.0 })
                .on_edit_opt(|s: &mut GoodMorningAppState| {
                    let active = s.about_me.active_edit.as_mut()?;
                    if matches!(active.status, AboutMeFieldStatus::Pending) {
                        None
                    } else {
                        Some(&mut active.text)
                    }
                });
            if !multiline {
                input = input.single_line();
            }
            let min_h = if multiline { 84.0 } else { 40.0 };
            let inner = row()
                .key("input-content")
                .w_full()
                .items_center()
                .child(input);
            match theme.style {
                StyleKind::Soft => row()
                    .w_full()
                    .min_h(min_h)
                    .items_center()
                    .px(12.0)
                    .py(8.0)
                    .fill(theme.surface_elevated)
                    .border(1.0, theme.line)
                    .radius(theme.control_radius)
                    .focus_within_ring(2.0, 1.0, theme.focus_ring)
                    .child(inner),
                StyleKind::Pixel => attach_notched_frame(
                    row()
                        .w_full()
                        .min_h(min_h)
                        .items_center()
                        .px(12.0 + theme.pixel_unit)
                        .py(7.0 + theme.pixel_unit),
                    theme.surface_elevated,
                    theme.bevel_low,
                    theme.surface_elevated,
                    theme.outline,
                    theme.drop_shadow,
                    theme.pixel_unit,
                    false,
                )
                .focus_within_ring(2.0, 1.0, theme.focus_ring)
                .child(inner),
            }
        };

        let save_lbl = if pending {
            tr_or(locale, "Saving…", "正在保存…")
        } else {
            tr(locale, "Save")
        };

        let actions = row()
            .w_full()
            .items_center()
            .gap(8.0)
            .child(
                TactileButton::new(
                    &format!("about-save-{field_id}"),
                    &save_lbl,
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Primary)
                .enabled(!pending)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.submit_about_me_edit()),
            )
            .child(
                TactileButton::new(
                    &format!("about-cancel-{field_id}"),
                    &tr(locale, "Cancel"),
                    theme,
                    ui_locale,
                )
                .kind(ButtonKind::Secondary)
                .enabled(!pending)
                .reduced_motion(reduced_motion)
                .build(|s: &mut GoodMorningAppState| s.about_me.cancel_edit()),
            );

        container = container.child(
            col()
                .key(format!("about-row-edit-{field_id}"))
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(
                    text(label)
                        .font(theme.font_eyebrow(ui_locale))
                        .color(theme.accent_badge_ink),
                )
                .child(editor)
                .child(actions),
        );
    } else {
        let is_location = field_id == "location" || field_id == "city" || field_id == "timezone";
        let interactive = editable || is_location;
        let is_empty = display_value.trim().is_empty();
        let secretary = data.profile.secretary_name.trim();
        let display_str = if !is_empty {
            display_value.to_string()
        } else if !interactive {
            tr_or(locale, "Not set", "未设置")
        } else if is_location || secretary.is_empty() {
            if is_desktop {
                tr_or(locale, "Add", "添加")
            } else {
                tr_or(locale, "Tap to add", "点这里添加")
            }
        } else {
            match locale {
                Locale::En => format!("Tell {secretary}…"),
                Locale::ZhCn => format!("告诉{secretary}…"),
            }
        };
        let val_color = match (is_empty, interactive) {
            (false, _) => theme.ink,
            (true, true) => theme.placeholder,
            (true, false) => theme.muted,
        };
        // Phones put the time zone under the city so a long one stays readable.
        let (display_str, sub_line) = match display_str.split_once(" · ") {
            Some((city, zone)) if is_location && !is_desktop => {
                (city.to_string(), Some(zone.to_string()))
            }
            _ => (display_str, None),
        };

        let trailing_cue = if interactive {
            if is_desktop {
                Some(edit_pencil_icon(theme.muted, theme.is_pixel()))
            } else {
                Some(
                    text(if theme.is_pixel() { ">" } else { "›" })
                        .font(theme.font_body())
                        .color(theme.muted),
                )
            }
        } else {
            None
        };

        let inner_content = if multiline {
            let mut top = row().w_full().min_w(0.0).items_center().gap(8.0).child(
                text(label)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .grow(1.0)
                    .min_w(0.0),
            );
            if let Some(cue) = trailing_cue {
                top = top.child(cue);
            }
            let body_el = render_bulleted_or_plain_text(
                &display_str,
                theme.font_body(),
                val_color,
                theme.accent,
            );
            col().w_full().min_w(0.0).gap(4.0).child(top).child(body_el)
        } else {
            // Compact label-left / value-right row (`Location   London, GB ›`)
            let mut value_col = col().grow(1.0).min_w(0.0).gap(1.0).child(
                text(display_str)
                    .font(theme.font_body())
                    .color(val_color)
                    .wrap(),
            );
            if let Some(zone) = sub_line {
                value_col = value_col.child(
                    text(super::wrappable_zone(&zone))
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .wrap(),
                );
            }
            let mut r = row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .child(
                    text(label)
                        .font(theme.font_body())
                        .color(theme.muted)
                        .min_w(if is_desktop { 140.0 } else { 96.0 })
                        .shrink_by(0.0),
                )
                .child(value_col);
            if let Some(cue) = trailing_cue {
                r = r.child(cue.shrink_by(0.0));
            }
            r
        };

        if editable {
            let f_id = field_id.to_string();
            let raw = raw_value.to_string();
            let f_id_a = f_id.clone();
            let raw_a = raw.clone();
            container = apply_hover_lift(container, reduced_motion);
            let row_btn = el()
                .key(format!("about-edit-{field_id}"))
                .role("button")
                .label(format!("{label}: {display_value}"))
                .focusable(true)
                .w_full()
                .min_w(0.0)
                .min_h(if is_desktop { 36.0 } else { 44.0 })
                .hit()
                .cursor(Cursor::Pointer)
                .hover_brightness(1.03)
                .press_brightness(0.96)
                .focus_ring(2.0, 1.0, theme.focus_ring)
                .on_press(move |s: &mut GoodMorningAppState| {
                    s.about_me
                        .begin_edit(&f_id, &raw, multiline, max_length, requires_revision);
                })
                .on_a11y_action(
                    move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                        if action == A11yAction::Click {
                            s.about_me.begin_edit(
                                &f_id_a,
                                &raw_a,
                                multiline,
                                max_length,
                                requires_revision,
                            );
                            true
                        } else {
                            false
                        }
                    },
                )
                .child(inner_content);
            container = container.child(row_btn);
        } else if is_location {
            container = apply_hover_lift(container, reduced_motion);
            let loc_btn_key = format!("about-loc-{field_id}");
            let loc_btn_key_press = loc_btn_key.clone();
            let loc_btn_key_a11y = loc_btn_key.clone();
            let row_btn = el()
                .key(loc_btn_key)
                .role("button")
                .label(format!("{label}: {display_value}"))
                .focusable(true)
                .w_full()
                .min_w(0.0)
                .min_h(if is_desktop { 36.0 } else { 44.0 })
                .hit()
                .cursor(Cursor::Pointer)
                .hover_brightness(1.03)
                .press_brightness(0.96)
                .focus_ring(2.0, 1.0, theme.focus_ring)
                .on_press(move |s: &mut GoodMorningAppState| {
                    s.open_location_from(loc_btn_key_press.clone())
                })
                .on_a11y_action(move |s: &mut GoodMorningAppState, _, action: A11yAction, _| {
                    if action == A11yAction::Click {
                        s.open_location_from(loc_btn_key_a11y.clone());
                        true
                    } else {
                        false
                    }
                })
                .child(inner_content);
            container = container.child(row_btn);
        } else {
            container = container.child(
                el().key(format!("about-row-view-{field_id}"))
                    .w_full()
                    .min_w(0.0)
                    .child(inner_content),
            );
        }
    }

    if let Some(status) = feedback {
        let (msg, color) = match status {
            AboutMeFieldStatus::Idle => (String::new(), theme.muted),
            AboutMeFieldStatus::Pending => (tr_or(locale, "Saving…", "正在保存…"), theme.muted),
            AboutMeFieldStatus::Saved(m) => (m.clone(), theme.accent_badge_ink),
            AboutMeFieldStatus::Failed(m) => (m.clone(), theme.danger),
        };
        if !msg.is_empty() {
            container = container.child(
                text(msg)
                    .key(format!("about-feedback-{field_id}"))
                    .font(theme.font_caption())
                    .color(color)
                    .wrap(),
            );
        }
    }

    container
}

fn render_gender_editor(
    data: &AboutMeResponse,
    selected: &str,
    enabled: bool,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
) -> El {
    let options: Vec<(String, String)> = if !data.profile.gender.options.is_empty() {
        data.profile
            .gender
            .options
            .iter()
            .map(|o| (o.value.clone(), tr(locale, &o.label)))
            .collect()
    } else {
        vec![
            ("woman".to_string(), tr_or(locale, "Woman", "女性")),
            ("man".to_string(), tr_or(locale, "Man", "男性")),
            (
                "unspecified".to_string(),
                tr_or(locale, "Prefer not to say", "暂不填写"),
            ),
        ]
    };

    let mut r = row().w_full().flex_wrap().gap(8.0);
    for (val, lbl) in options {
        let active = selected == val;
        let v = val.clone();
        r = r.child(
            TactileButton::new(&format!("about-gender-{val}"), &lbl, theme, ui_locale)
                .kind(if active {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                })
                .active(active)
                .enabled(enabled)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut GoodMorningAppState| {
                    if let Some(edit) = s.about_me.active_edit.as_mut()
                        && !matches!(edit.status, AboutMeFieldStatus::Pending)
                    {
                        edit.selected_choice = v.clone();
                    }
                }),
        );
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn render_memory_card(
    data: &AboutMeResponse,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_desktop: bool,
    stretch: bool,
    reduced_motion: bool,
) -> El {
    let icon = assets.map(|r| SectionHeaderIcon::Desk(r.desk_icon(DeskIcon::Idea)));

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 20.0 } else { 14.0 })
        .child(
            EditorialSectionHeader::new(
                "",
                &tr_or(locale, "Memory & projects", "秘书记忆与项目"),
                icon,
                theme,
                ui_locale,
            )
            .compact(!is_desktop)
            .tint(theme.section_tints.attention)
            .build(),
        );
    if stretch {
        content = content.grow(1.0);
    }

    if !data.memory.parts.is_empty() {
        let mut parts_col = col().w_full().min_w(0.0).gap(10.0);
        for part in &data.memory.parts {
            parts_col = parts_col.child(render_editable_field_row(
                &part.field,
                &tr(locale, &part.label),
                &part.value,
                &part.value,
                !data.readonly,
                true,
                Some(data.memory.max_note_length),
                true,
                data,
                state,
                theme,
                locale,
                ui_locale,
                is_desktop,
                reduced_motion,
            ));
        }
        content = content.child(parts_col);
    }

    if !data.memory.projects.is_empty() {
        let mut proj_col = col().w_full().min_w(0.0).gap(10.0).child(
            el().pt(4.0).pb(2.0).child(
                text(tr_or(locale, "Active projects", "进行中的项目"))
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted),
            ),
        );
        for proj in &data.memory.projects {
            let todo_lbl = match locale {
                Locale::En => format!("{} open", proj.open_todos),
                Locale::ZhCn => format!("{} 项待办", proj.open_todos),
            };
            let meta = if !proj.updated_label.is_empty() {
                format!("{todo_lbl} · {}", proj.updated_label)
            } else {
                todo_lbl
            };
            // Always stack metadata cleanly under long titles on narrow phones so they never collide.
            let p_head = if is_desktop {
                row()
                    .w_full()
                    .min_w(0.0)
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(
                        text(&proj.name)
                            .shrink()
                            .min_w(0.0)
                            .max_w_full()
                            .font(theme.font_body_strong())
                            .color(theme.ink)
                            .wrap(),
                    )
                    .child(
                        text(meta)
                            .shrink()
                            .min_w(0.0)
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .wrap(),
                    )
            } else {
                col()
                    .w_full()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(&proj.name)
                            .w_full()
                            .min_w(0.0)
                            .font(theme.font_body_strong())
                            .color(theme.ink)
                            .wrap(),
                    )
                    .child(
                        text(meta)
                            .w_full()
                            .min_w(0.0)
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .wrap(),
                    )
            };
            let mut p_row = apply_hover_lift(
                col()
                    .w_full()
                    .min_w(0.0)
                    .padding(14.0)
                    .gap(6.0)
                    .fill(theme.field)
                    .border(
                        if theme.is_pixel() {
                            theme.pixel_unit
                        } else {
                            1.0
                        },
                        theme.line,
                    )
                    .radius(if theme.is_pixel() { 0.0 } else { 12.0 }),
                reduced_motion,
            )
            .child(p_head);
            if !proj.note.trim().is_empty() {
                p_row = p_row.child(render_bulleted_or_plain_text(
                    proj.note.trim(),
                    theme.font_caption(),
                    theme.muted,
                    theme.accent,
                ));
            }
            proj_col = proj_col.child(p_row);
        }
        content = content.child(proj_col);
    }

    SurfaceCard::new(theme)
        .key("about-memory-card")
        .padding(if is_desktop { 24.0 } else { 16.0 })
        .stretch(false)
        .build_with(content)
        .w_full()
}

#[allow(clippy::too_many_arguments)]
fn render_news_and_extras_card(
    data: &AboutMeResponse,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_desktop: bool,
    stretch: bool,
    reduced_motion: bool,
) -> El {
    let icon = {
        let ink = theme.tint_ink(theme.section_tints.news);
        let is_pixel = theme.is_pixel();
        let art = canvas_with(move |_, _| {
            let rect_path = if is_pixel {
                "M3 4 H18 V20 H3 Z"
            } else {
                "M5.5 4 H15.5 A2.5 2.5 0 0 1 18 6.5 V17.5 A2.5 2.5 0 0 1 15.5 20 H5.5 A2.5 2.5 0 0 1 3 17.5 V6.5 A2.5 2.5 0 0 1 5.5 4 Z"
            };
            Shape::with_capacity(8)
                .view_box(24.0, 24.0)
                .stroke_svg(rect_path, 1.8, rune::LineCap::Round, ink)
                .stroke_svg(
                    "M18 8 H20.5 V18 A2 2 0 0 1 18.5 20 H16",
                    1.8,
                    rune::LineCap::Round,
                    ink,
                )
                .rect([6.5, 7.5, 8.0, 3.0], ink)
                .segment([6.5, 13.5], [14.5, 13.5], 1.6, rune::LineCap::Round, ink)
                .segment([6.5, 16.5], [12.0, 16.5], 1.6, rune::LineCap::Round, ink)
        })
        .a11y_hidden()
        .size(22.0, 22.0);
        Some(SectionHeaderIcon::Custom(art))
    };

    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 20.0 } else { 14.0 })
        .child(
            EditorialSectionHeader::new(
                "",
                &tr_or(locale, "News & briefing extras", "新闻与简报拓展"),
                icon,
                theme,
                ui_locale,
            )
            .compact(!is_desktop)
            .tint(theme.section_tints.news)
            .build(),
        );
    if stretch {
        content = content.grow(1.0);
    }

    // News countries as clean bordered card with friendly full country names.
    let news_summary = if data.news.countries.is_empty() {
        tr_or(locale, "None selected", "未选择")
    } else {
        data.news
            .countries
            .iter()
            .map(|c| {
                let up = c.trim().to_ascii_uppercase();
                match (up.as_str(), locale) {
                    ("CN", Locale::En) => "China".to_string(),
                    ("CN", Locale::ZhCn) => "中国".to_string(),
                    ("GB" | "UK", Locale::En) => "UK".to_string(),
                    ("GB" | "UK", Locale::ZhCn) => "英国".to_string(),
                    ("US", Locale::En) => "US".to_string(),
                    ("US", Locale::ZhCn) => "美国".to_string(),
                    ("JP", Locale::En) => "Japan".to_string(),
                    ("JP", Locale::ZhCn) => "日本".to_string(),
                    ("DE", Locale::En) => "Germany".to_string(),
                    ("DE", Locale::ZhCn) => "德国".to_string(),
                    ("FR", Locale::En) => "France".to_string(),
                    ("FR", Locale::ZhCn) => "法国".to_string(),
                    ("CA", Locale::En) => "Canada".to_string(),
                    ("CA", Locale::ZhCn) => "加拿大".to_string(),
                    ("AU", Locale::En) => "Australia".to_string(),
                    ("AU", Locale::ZhCn) => "澳大利亚".to_string(),
                    ("KR", Locale::En) => "South Korea".to_string(),
                    ("KR", Locale::ZhCn) => "韩国".to_string(),
                    _ => c.trim().to_string(),
                }
            })
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let news_hint = {
        let profile_sec = data.profile.secretary_name.trim();
        let secretary = if !profile_sec.is_empty() {
            profile_sec
        } else {
            state.secretary_name().unwrap_or("")
        };
        if secretary.is_empty() {
            tr_or(
                locale,
                "Ask your secretary to change",
                "可在对话中让秘书调整",
            )
        } else {
            match locale {
                Locale::En => format!("Ask {secretary} to change"),
                Locale::ZhCn => format!("让{secretary}帮你调整"),
            }
        }
    };
    let news_regions_row = if is_desktop {
        row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(10.0)
            .padding(16.0)
            .fill(theme.field)
            .border(
                if theme.is_pixel() {
                    theme.pixel_unit
                } else {
                    1.0
                },
                theme.line,
            )
            .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
            .child(
                text(tr_or(locale, "News regions", "新闻国家/地区"))
                    .font(theme.font_body())
                    .color(theme.muted)
                    .w(140.0)
                    .shrink_by(0.0)
                    .wrap(),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(news_summary)
                            .font(theme.font_body())
                            .color(if data.news.countries.is_empty() {
                                theme.muted
                            } else {
                                theme.ink
                            })
                            .wrap(),
                    )
                    .child(
                        text(news_hint)
                            .font(theme.font_caption())
                            .color(theme.muted)
                            .wrap(),
                    ),
            )
    } else {
        col()
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .padding(14.0)
            .fill(theme.field)
            .border(
                if theme.is_pixel() {
                    theme.pixel_unit
                } else {
                    1.0
                },
                theme.line,
            )
            .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(10.0)
                    .child(
                        text(tr_or(locale, "News regions", "新闻国家/地区"))
                            .font(theme.font_body())
                            .color(theme.muted)
                            .shrink_by(0.0),
                    )
                    .child(
                        text(news_summary)
                            .font(theme.font_body())
                            .color(if data.news.countries.is_empty() {
                                theme.muted
                            } else {
                                theme.ink
                            })
                            .shrink()
                            .min_w(0.0)
                            .wrap(),
                    ),
            )
            .child(
                text(news_hint)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .w_full()
                    .min_w(0.0)
                    .wrap(),
            )
    };
    content = content.child(news_regions_row);

    // 4 Extras toggles (`anime_updates`, `game_sales`, `stock_report`, `weekly_letter`)
    let extras = &data.extras;
    let extra_rows: [(&str, String, String, bool, Option<El>); 4] = [
        (
            "anime_updates",
            tr_or(locale, "Anime updates", "追番更新"),
            if extras.anime_updates.titles_count > 0 {
                match locale {
                    Locale::En => format!("{} titles tracked", extras.anime_updates.titles_count),
                    Locale::ZhCn => format!("已关注 {} 部作品", extras.anime_updates.titles_count),
                }
            } else {
                tr_or(
                    locale,
                    "New episodes in your briefings",
                    "在简报中提醒新番更新",
                )
            },
            extras.anime_updates.enabled,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Tv, 20.0)),
        ),
        (
            "game_sales",
            tr_or(locale, "Game sales", "游戏折扣"),
            if extras.game_sales.titles_count > 0 {
                match locale {
                    Locale::En => format!("{} wishlist games", extras.game_sales.titles_count),
                    Locale::ZhCn => format!("关注 {} 款愿望单游戏", extras.game_sales.titles_count),
                }
            } else {
                tr_or(
                    locale,
                    "Steam & store discount alerts",
                    "愿望单折扣与史低提醒",
                )
            },
            extras.game_sales.enabled,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Tag, 20.0)),
        ),
        (
            "stock_report",
            tr_or(locale, "Stock report", "自选行情"),
            if !extras.stock_report.holdings.is_empty() {
                let names: Vec<&str> = extras
                    .stock_report
                    .holdings
                    .iter()
                    .map(|h| h.name.trim())
                    .filter(|n| !n.is_empty())
                    .take(4)
                    .collect();
                if !names.is_empty() {
                    names.join(" · ")
                } else {
                    let count = extras.stock_report.holdings.len();
                    match locale {
                        Locale::En if count == 1 => "1 stock followed".to_string(),
                        Locale::En => format!("{count} stocks followed"),
                        Locale::ZhCn => format!("已关注 {count} 只股票"),
                    }
                }
            } else {
                tr_or(
                    locale,
                    "Daily portfolio & market moves",
                    "每日持仓与市场行情速览",
                )
            },
            extras.stock_report.enabled,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Stocks, 20.0)),
        ),
        (
            "weekly_letter",
            tr_or(locale, "Weekly letter", "每周来信"),
            tr_or(
                locale,
                "Warm Sunday recap letter from your secretary",
                "每周日由秘书写下的温暖周记回顾",
            ),
            extras.weekly_letter.enabled,
            assets.map(|r| assets::desk_icon_el(r, DeskIcon::Letters, 20.0)),
        ),
    ];

    let mut toggles_col = col().w_full().min_w(0.0).gap(10.0);
    for (field, title, sub, enabled, ic) in extra_rows {
        let mut r = apply_hover_lift(
            row()
                .key(format!("about-extra-{field}"))
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(12.0)
                .padding(16.0)
                .fill(theme.field)
                .border(
                    if theme.is_pixel() {
                        theme.pixel_unit
                    } else {
                        1.0
                    },
                    theme.line,
                )
                .radius(if theme.is_pixel() { 0.0 } else { 12.0 }),
            reduced_motion,
        );
        if let Some(icon_el) = ic {
            r = r.child(icon_el);
        }
        r = r.child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(title.clone())
                        .font(theme.font_body_strong())
                        .color(theme.ink),
                )
                .child(
                    text(sub)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .wrap(),
                ),
        );
        if !data.readonly {
            let f_owned = field.to_string();
            let next_val = !enabled;
            r = r.child(
                TactileSwitch::new(&format!("about-switch-{field}"), &title, enabled, theme)
                    .mobile_touch(!is_desktop)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut GoodMorningAppState| {
                        s.toggle_about_me_extra(&f_owned, next_val);
                    }),
            );
        } else {
            let status_lbl = if enabled {
                tr_or(locale, "On", "开启")
            } else {
                tr_or(locale, "Off", "关闭")
            };
            r = r.child(
                Badge::new(&status_lbl, theme, ui_locale)
                    .tone(if enabled {
                        BadgeTone::Success
                    } else {
                        BadgeTone::Neutral
                    })
                    .build(),
            );
        }
        toggles_col = toggles_col.child(r);
    }

    content = content.child(toggles_col);

    // Preserve any pending extra feedback
    for (field, status) in &state.about_me.field_feedback {
        if matches!(
            field.as_str(),
            "anime_updates" | "game_sales" | "stock_report" | "weekly_letter"
        ) {
            let (msg, color) = match status {
                AboutMeFieldStatus::Saved(m) => (m.as_str(), theme.accent_badge_ink),
                AboutMeFieldStatus::Failed(m) => (m.as_str(), theme.danger),
                _ => ("", theme.muted),
            };
            if !msg.is_empty() {
                content = content.child(text(msg).font(theme.font_caption()).color(color).wrap());
            }
        }
    }

    SurfaceCard::new(theme)
        .key("about-extras-card")
        .padding(if is_desktop { 24.0 } else { 16.0 })
        .stretch(stretch)
        .build_with(content)
        .w_full()
}

#[allow(clippy::too_many_arguments)]
fn render_calendar_card(
    data: &AboutMeResponse,
    state: &GoodMorningAppState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    assets: Option<&AssetRegistry>,
    is_desktop: bool,
    stretch: bool,
    reduced_motion: bool,
) -> El {
    let icon = assets.map(|r| SectionHeaderIcon::Desk(r.desk_icon(DeskIcon::Schedule)));

    let cal = &data.calendar;
    let mut content = col()
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 20.0 } else { 14.0 })
        .child(
            EditorialSectionHeader::new(
                "",
                &tr_or(locale, "Calendar & holidays", "日历与节假日"),
                icon,
                theme,
                ui_locale,
            )
            .compact(!is_desktop)
            .tint(theme.section_tints.schedule)
            .build(),
        );
    if stretch {
        content = content.grow(1.0);
    }

    // Calendar linked status card
    let linked_lbl = if cal.linked {
        tr_or(locale, "Linked", "已连接")
    } else {
        tr_or(locale, "Not linked", "未连接")
    };
    content = content.child(
        row()
            .w_full()
            .items_center()
            .gap(12.0)
            .padding(16.0)
            .fill(theme.field)
            .border(
                if theme.is_pixel() {
                    theme.pixel_unit
                } else {
                    1.0
                },
                theme.line,
            )
            .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
            .child(
                text(tr_or(locale, "External calendar", "外部日历同步"))
                    .font(theme.font_body())
                    .color(theme.muted)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                text(linked_lbl)
                    .font(theme.font_body_strong())
                    .color(if cal.linked {
                        theme.success
                    } else {
                        theme.muted
                    }),
            ),
    );

    // Holiday countries / regions display or inline editor card
    let editing_holidays = state
        .about_me
        .active_edit
        .as_ref()
        .is_some_and(|e| e.field == "holiday_countries");

    let mut hol_box = col()
        .w_full()
        .min_w(0.0)
        .padding(16.0)
        .gap(10.0)
        .fill(theme.field)
        .border(
            if theme.is_pixel() {
                theme.pixel_unit
            } else {
                1.0
            },
            theme.line,
        )
        .radius(if theme.is_pixel() { 0.0 } else { 12.0 });

    let mut hol_head = row().w_full().items_center().gap(8.0).child(
        text(tr_or(locale, "Public holidays", "法定节假日地区"))
            .font(theme.font_body())
            .color(theme.muted)
            .grow(1.0)
            .min_w(0.0),
    );

    if !data.readonly && !editing_holidays && !cal.holiday_regions.is_empty() {
        let current_csv = cal.holiday_countries.codes.join(", ");
        hol_head = hol_head.child(
            TactileButton::new("about-edit-holidays", &tr(locale, "Edit"), theme, ui_locale)
                .kind(ButtonKind::Compact)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut GoodMorningAppState| {
                    s.about_me
                        .begin_edit("holiday_countries", &current_csv, false, None, false);
                }),
        );
    }
    hol_box = hol_box.child(hol_head);

    if editing_holidays && let Some(edit) = state.about_me.active_edit.as_ref() {
        let pending = matches!(edit.status, AboutMeFieldStatus::Pending);
        let mut grid = row().w_full().min_w(0.0).pr(14.0).flex_wrap().gap(6.0);
        for region in &cal.holiday_regions {
            let active = edit.selected_codes.contains(&region.code);
            let lbl = format_holiday_region(region, locale);
            let code_owned = region.code.clone();
            grid = grid.child(
                TactileButton::new(
                    &format!("about-hol-{}", region.code),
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
                .enabled(!pending)
                .reduced_motion(reduced_motion)
                .build(move |s: &mut GoodMorningAppState| {
                    if let Some(ed) = s.about_me.active_edit.as_mut()
                        && !matches!(ed.status, AboutMeFieldStatus::Pending)
                        && !ed.selected_codes.remove(&code_owned)
                    {
                        ed.selected_codes.insert(code_owned.clone());
                    }
                }),
            );
        }
        hol_box = hol_box
            .child(
                ThemedScrollPane::new("about-holidays-scroll", theme)
                    .max_h(220.0)
                    .reduced_motion(reduced_motion)
                    .build(grid),
            )
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.0)
                    .child(
                        TactileButton::new(
                            "about-save-holidays",
                            &tr(locale, "Save"),
                            theme,
                            ui_locale,
                        )
                        .kind(ButtonKind::Primary)
                        .enabled(!pending)
                        .reduced_motion(reduced_motion)
                        .build(|s: &mut GoodMorningAppState| s.submit_about_me_edit()),
                    )
                    .child(
                        TactileButton::new(
                            "about-cancel-holidays",
                            &tr(locale, "Cancel"),
                            theme,
                            ui_locale,
                        )
                        .kind(ButtonKind::Secondary)
                        .enabled(!pending)
                        .reduced_motion(reduced_motion)
                        .build(|s: &mut GoodMorningAppState| s.about_me.cancel_edit()),
                    ),
            );
    } else if cal.holiday_countries.codes.is_empty() {
        let empty_msg = if cal.holiday_countries.declined {
            tr_or(locale, "No public holidays", "不显示法定节假日")
        } else {
            tr_or(
                locale,
                "No holiday regions chosen yet.",
                "尚未选择节假日地区。",
            )
        };
        hol_box = hol_box.child(text(empty_msg).font(theme.font_body()).color(theme.muted));
    } else {
        let mut chips = row().w_full().flex_wrap().gap(6.0);
        for code in &cal.holiday_countries.codes {
            let label = cal
                .holiday_regions
                .iter()
                .find(|r| r.code == *code)
                .map(|r| format_holiday_region(r, locale))
                .unwrap_or_else(|| code.clone());
            chips = chips.child(
                Badge::new(&label, theme, ui_locale)
                    .tone(BadgeTone::Accent)
                    .build(),
            );
        }
        hol_box = hol_box.child(chips);
    }

    content = content.child(hol_box);

    SurfaceCard::new(theme)
        .key("about-calendar-card")
        .padding(if is_desktop { 24.0 } else { 16.0 })
        .stretch(stretch)
        .build_with(content)
        .w_full()
}

fn apply_hover_lift(el: El, reduced_motion: bool) -> El {
    if reduced_motion {
        el.instant_changes()
            .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN)
    } else {
        el.hover_brightness(1.02)
            .hover_scale(1.008)
            .hover_motion(motion::HOVER_SPRING, motion::HOVER_SPRING)
    }
}

fn format_holiday_region(region: &HolidayRegionChoice, locale: Locale) -> String {
    let idx = if locale == Locale::ZhCn { 1 } else { 0 };
    match &region.region {
        Some(sub) => format!("{} — {}", region.country[idx], sub[idx]),
        None => region.country[idx].clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::format_friendly_birthday;
    use gm_core::appearance::Locale;

    #[test]
    fn birthday_formats_both_full_iso_and_month_day() {
        assert_eq!(
            format_friendly_birthday("1996-05-14", "", Locale::En),
            "May 14, 1996"
        );
        // Switching to zh-CN re-formats ISO raw instead of keeping stale English label
        assert_eq!(
            format_friendly_birthday("1996-05-14", "May 14, 1996", Locale::ZhCn),
            "1996年5月14日"
        );
        // Rejects invalid calendar days (Feb 31, Apr 31, non-leap Feb 29), accepts leap Feb 29
        assert_eq!(
            format_friendly_birthday("2024-02-29", "", Locale::En),
            "February 29, 2024"
        );
        assert_eq!(
            format_friendly_birthday("2025-02-29", "", Locale::En),
            "2025-02-29"
        );
        assert_eq!(
            format_friendly_birthday("2026-04-31", "", Locale::En),
            "2026-04-31"
        );
        assert_eq!(
            format_friendly_birthday("1996-05-14", "1996-05-14", Locale::ZhCn),
            "1996年5月14日"
        );
        assert_eq!(format_friendly_birthday("05-14", "", Locale::En), "May 14");
        assert_eq!(
            format_friendly_birthday("05-14", "05-14", Locale::ZhCn),
            "5月14日"
        );
    }
}
