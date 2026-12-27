//! Renderers for all 18 [`BriefingBlock`] variants + forward-compatible [`BriefingBlock::Unknown`].

use std::collections::BTreeSet;

use gm_core::appearance::{AppRoute, Locale};
use gm_core::briefing::{
    ActionDayGroup, ActionItem, ActionProjectGroup, ActionsBlock, AgendaBlock, BriefingBlock,
    BriefingSection, CachedImage, CelebrationBlock, DealsBlock, DecisionsBlock, EpisodesBlock,
    ErrandsBlock, EventsBlock, FlexibleBlock, HoldingsBlock, LetterBlock, ListBlock, NewsBlock,
    NewsStory, ParagraphBlock, SourceLink, StockHolding, StockMarket, TableBlock, TaskBlockItem,
    TasksBlock,
};
use gm_ui::assets::{self, AssetRegistry};
use gm_ui::motion;
use gm_ui::theme::{FAMILY_SANS, Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{
    ActionChip, Badge, BadgeTone, ButtonKind, FilterPill, SurfaceCard, TactileButton,
    TaskMarkerStatus, attach_flat_notched_frame, disclosure_chevron, task_check_marker,
};
use rune::a11y::Action as A11yAction;
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, SurfaceFit, col, el, row, text};
use rune_kit::Markdown;

use crate::state::{
    BriefingAction, BriefingViewState, is_safe_external_url, section_scope_key, tr, tr_args, tr_or,
};
use crate::weather_chart::{render_outlook_block, render_weather_block};

/// Localizes common server-emitted day headers (`"Today"`, `"Tomorrow"`, `"To be scheduled"`).
fn localize_day_label(locale: Locale, raw: &str) -> String {
    match raw.trim() {
        "Today" => tr_or(locale, "Today", "今天"),
        "Tomorrow" => tr_or(locale, "Tomorrow", "明天"),
        "To be scheduled" => tr_or(locale, "To be scheduled", "待安排"),
        "Upcoming" => tr_or(locale, "Upcoming", "即将到来"),
        other => tr(locale, other),
    }
}

/// Localizes group `shared_due` labels like `"Due: Mon, Oct 12"` in `zh-CN`.
fn localize_due_label(locale: Locale, raw: &str) -> String {
    if locale == Locale::En {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("Due: ") {
        tr_args(locale, "Due: {date}", &[("date", rest)])
    } else if let Some(rest) = raw.strip_prefix("Soft target: ") {
        tr_args(locale, "Soft target: {date}", &[("date", rest)])
    } else {
        tr(locale, raw)
    }
}

/// Returns true if `haystack` (e.g. `shared_due` or `item.detail`) already displays `due_date`
/// (`"2026-10-12"` in ISO, `"Oct 12"`, or `"10月12日"` form).
fn text_already_mentions_date(haystack: &str, due_date: &str) -> bool {
    let text = haystack.trim();
    let due = due_date.trim();
    if text.is_empty() || due.is_empty() {
        return false;
    }
    if contains_bounded_token(text, due) {
        return true;
    }
    // Compare complete bounded month+day tokens when ISO date is YYYY-MM-DD so unrelated numbers
    // (like "Meeting Oct 12" for due date "2026-10-01") never suppress the deadline badge.
    let parts: Vec<&str> = due.split('-').collect();
    if parts.len() == 3 {
        let month_padded = parts[1];
        let day_padded = parts[2];
        let month_num = month_padded.trim_start_matches('0');
        let day_num = day_padded.trim_start_matches('0');
        let (month_abbr, month_full) = match month_padded {
            "01" => ("Jan", "January"),
            "02" => ("Feb", "February"),
            "03" => ("Mar", "March"),
            "04" => ("Apr", "April"),
            "05" => ("May", "May"),
            "06" => ("Jun", "June"),
            "07" => ("Jul", "July"),
            "08" => ("Aug", "August"),
            "09" => ("Sep", "September"),
            "10" => ("Oct", "October"),
            "11" => ("Nov", "November"),
            "12" => ("Dec", "December"),
            _ => ("", ""),
        };
        if !month_abbr.is_empty() && !day_num.is_empty() {
            let candidates = [
                format!("{month_abbr} {day_num}"),
                format!("{month_abbr} {day_padded}"),
                format!("{month_abbr}. {day_num}"),
                format!("{month_abbr}. {day_padded}"),
                format!("{month_full} {day_num}"),
                format!("{month_full} {day_padded}"),
                format!("{day_num} {month_abbr}"),
                format!("{day_padded} {month_abbr}"),
                format!("{day_num} {month_full}"),
                format!("{day_padded} {month_full}"),
                format!("{month_num}/{day_num}"),
                format!("{month_padded}/{day_padded}"),
            ];
            if candidates
                .iter()
                .any(|tok| contains_bounded_token(text, tok))
            {
                return true;
            }
        }
        if !month_num.is_empty() && !day_num.is_empty() {
            let zh_tokens = [
                format!("{month_num}月{day_num}日"),
                format!("{month_padded}月{day_padded}日"),
                format!("{month_num}月{day_num}号"),
                format!("{month_padded}月{day_padded}号"),
            ];
            if zh_tokens.iter().any(|tok| text.contains(tok)) {
                return true;
            }
        }
    }
    false
}

/// Case-insensitive whole-token substring search ensuring neither boundary joins another ASCII
/// alphanumeric character (so `"Oct 1"` does NOT match `"Oct 12"`).
fn contains_bounded_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let hay_lc = haystack.to_ascii_lowercase();
    let ndl_lc = needle.to_ascii_lowercase();
    let mut start = 0;
    while let Some(rel) = hay_lc[start..].find(&ndl_lc) {
        let idx = start + rel;
        let end = idx + ndl_lc.len();
        let before_ok = hay_lc[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let after_ok = hay_lc[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// Returns true when an internal day banner (e.g. `"Today"` / `"今天"`) duplicates the enclosing
/// section heading (e.g. section `"Today"` / `"今日"`).
fn day_banner_duplicates_section(day_label: &str, section: &BriefingSection) -> bool {
    let day_norm = day_label.trim();
    if day_norm.is_empty() {
        return false;
    }
    let is_today_day =
        day_norm.eq_ignore_ascii_case("today") || day_norm == "今天" || day_norm == "今日";
    let is_today_sec = section.section_type == "today"
        || section.title_base.trim().eq_ignore_ascii_case("today")
        || section.title.trim().eq_ignore_ascii_case("today")
        || section.title_base.trim() == "今天"
        || section.title_base.trim() == "今日";
    if is_today_day && is_today_sec {
        return true;
    }
    day_norm.eq_ignore_ascii_case(section.title_base.trim())
        || day_norm.eq_ignore_ascii_case(section.title.trim())
}

/// Renders a warm `--wash` tinted editorial commentary note with a left vertical accent bar and
/// italic `Lora` commentary text that wraps cleanly at all viewport widths (including 390pt).
pub(crate) fn render_commentary_note(
    key: Option<&str>,
    note: &str,
    accent: Option<Color>,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let bar_color = accent.unwrap_or(theme.accent);
    let txt_col = col().w_full().min_w(0.0).child(
        text(note)
            .w_full()
            .font(theme.font_commentary(ui_locale))
            .color(theme.ink)
            .wrap(),
    );

    let mut card = match theme.style {
        StyleKind::Soft => col()
            .w_full()
            .min_w(0.0)
            .pl(18.0)
            .pr(16.0)
            .py(13.0)
            .fill(theme.wash)
            .border(1.0, theme.line)
            .radius(12.0)
            .child(
                el().key("note-bar")
                    .a11y_hidden()
                    .pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(3.5)
                    .fill(bar_color),
            )
            .clip_rounded(12.0)
            .child(txt_col),
        StyleKind::Pixel => attach_flat_notched_frame(
            col()
                .w_full()
                .min_w(0.0)
                .pl(18.0 + theme.pixel_unit)
                .pr(14.0 + theme.pixel_unit)
                .py(12.0 + theme.pixel_unit),
            theme.wash,
            theme.outline,
            theme.pixel_unit,
        )
        .child(
            el().key("note-bar")
                .a11y_hidden()
                .pin(
                    Some(theme.pixel_unit),
                    Some(theme.pixel_unit),
                    None,
                    Some(theme.pixel_unit),
                )
                .w(4.0)
                .fill(bar_color),
        )
        .child(txt_col),
    };
    if let Some(k) = key {
        card = card.key(k);
    }
    card
}

/// Renders all blocks of a [`BriefingSection`], grouping consecutive [`BriefingBlock::News`]
/// blocks together so section-scoped category filter pills operate across every news topic.
#[allow(clippy::too_many_arguments)]
pub fn render_section_blocks<S: 'static>(
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    wide_weather: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let is_offline = state.is_offline();
    let scope = section_scope_key(section);

    let mut stack = col()
        .key(format!("sec-{scope}-blocks"))
        .w_full()
        .min_w(0.0)
        .gap(if is_desktop { 16.0 } else { 12.0 });

    // Collect news blocks together if this section contains any NewsBlock variants
    let news_blocks: Vec<&NewsBlock> = section
        .blocks
        .iter()
        .filter_map(|b| match b {
            BriefingBlock::News(nb) => Some(nb),
            _ => None,
        })
        .collect();
    let mut rendered_news = false;

    for (b_idx, block) in section.blocks.iter().enumerate() {
        let block_key = format!("sec-{scope}-blk-{b_idx}");
        match block {
            BriefingBlock::News(_) => {
                if !rendered_news {
                    rendered_news = true;
                    stack = stack.child(render_news_blocks(
                        &scope,
                        &news_blocks,
                        state,
                        theme,
                        is_desktop,
                        reduced_motion,
                        lens.clone(),
                        on_action.clone(),
                    ));
                }
            }
            BriefingBlock::Weather(wx) => {
                stack = stack.child(render_weather_block(
                    &block_key,
                    wx,
                    state.temperature_unit,
                    theme,
                    locale,
                    ui_locale,
                    wide_weather,
                    reduced_motion,
                    on_action.clone(),
                ));
            }
            BriefingBlock::Outlook(out) => {
                stack = stack.child(render_outlook_block(
                    &block_key,
                    out,
                    state.temperature_unit,
                    theme,
                    locale,
                    ui_locale,
                    wide_weather,
                    reduced_motion,
                    on_action.clone(),
                ));
            }
            BriefingBlock::Actions(act) => {
                stack = stack.child(render_actions_block(
                    &block_key,
                    act,
                    section,
                    state,
                    assets,
                    theme,
                    is_desktop,
                    reduced_motion,
                    lens.clone(),
                ));
            }
            BriefingBlock::Tasks(tasks) => {
                stack = stack.child(render_tasks_block(
                    &block_key,
                    tasks,
                    assets,
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                    reduced_motion,
                ));
            }
            BriefingBlock::Flexible(flex) => {
                stack = stack.child(render_flexible_block(
                    &block_key,
                    flex,
                    section,
                    assets,
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                    reduced_motion,
                ));
            }
            BriefingBlock::Events(events) => {
                stack = stack.child(render_events_block(
                    &block_key,
                    events,
                    section,
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                    reduced_motion,
                ));
            }
            BriefingBlock::Agenda(agenda) => {
                stack = stack.child(render_agenda_block(
                    &block_key,
                    agenda,
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                    reduced_motion,
                ));
            }
            BriefingBlock::Decisions(dec) => {
                stack = stack.child(render_decisions_block(
                    &block_key,
                    dec,
                    state,
                    theme,
                    is_offline,
                    reduced_motion,
                    lens.clone(),
                    on_action.clone(),
                ));
            }
            BriefingBlock::Errands(err) => {
                stack = stack.child(render_errands_block(
                    &block_key,
                    err,
                    theme,
                    ui_locale,
                    reduced_motion,
                    on_action.clone(),
                ));
            }
            BriefingBlock::Holdings(holdings) => {
                stack = stack.child(render_holdings_block(
                    &block_key, holdings, theme, locale, ui_locale,
                ));
            }
            BriefingBlock::Episodes(eps) => {
                stack = stack.child(render_episodes_block(
                    &block_key, eps, state, theme, locale, ui_locale,
                ));
            }
            BriefingBlock::Deals(deals) => {
                stack = stack.child(render_deals_block(
                    &block_key, deals, theme, locale, ui_locale,
                ));
            }
            BriefingBlock::Celebration(cel) => {
                stack = stack.child(render_celebration_block(&block_key, cel, theme, ui_locale));
            }
            BriefingBlock::Letter(letter) => {
                stack = stack.child(render_letter_block(
                    &block_key,
                    letter,
                    theme,
                    locale,
                    ui_locale,
                    reduced_motion,
                    on_action.clone(),
                ));
            }
            BriefingBlock::Paragraph(p) => {
                stack = stack.child(render_paragraph_block(
                    &block_key,
                    p,
                    theme,
                    ui_locale,
                    reduced_motion,
                    on_action.clone(),
                ));
            }
            BriefingBlock::List(list) => {
                stack = stack.child(render_list_block(&block_key, list, theme));
            }
            BriefingBlock::Table(table) => {
                stack = stack.child(render_table_block(&block_key, table, theme, ui_locale));
            }
            BriefingBlock::Unknown { block_type, raw } => {
                stack = stack.child(render_unknown_block(
                    &block_key, block_type, raw, theme, locale, ui_locale,
                ));
            }
        }
    }

    // Editorial closing commentary note at the bottom of the section (suppress boilerplate
    // "Today and the next two days, from your saved appointments." filler).
    let trimmed_note = section.note.trim();
    let is_boilerplate_sched = trimmed_note
        .to_ascii_lowercase()
        .contains("from your saved appointments");
    if !trimmed_note.is_empty() && !is_boilerplate_sched {
        let note_key = format!("sec-{scope}-note");
        stack = stack.child(render_commentary_note(
            Some(&note_key),
            trimmed_note,
            None,
            theme,
            ui_locale,
        ));
    }

    stack
}

// ---------------------------------------------------------------------------
// News (section-scoped category filter pills + collapsible story cards + images)
// ---------------------------------------------------------------------------

fn country_flag(code: &str) -> String {
    let upper = code.trim().to_ascii_uppercase();
    if upper.len() != 2 || !upper.bytes().all(|b| b.is_ascii_uppercase()) {
        return upper;
    }
    let b = upper.as_bytes();
    let c1 = char::from_u32(0x1F1E6 + u32::from(b[0] - b'A')).unwrap_or(' ');
    let c2 = char::from_u32(0x1F1E6 + u32::from(b[1] - b'A')).unwrap_or(' ');
    format!("{c1}{c2}")
}

#[allow(clippy::too_many_arguments)]
fn render_news_blocks<S: 'static>(
    section_scope: &str,
    news_blocks: &[&NewsBlock],
    state: &BriefingViewState,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let total_stories: usize = news_blocks.iter().map(|b| b.stories.len()).sum();

    // Hide category filter chips when < 6 stories AND ignore any stale category filter so
    // refreshing below 6 stories can never leave the list stuck filtered.
    let show_filter_chips = news_blocks.len() > 1 && total_stories >= 6;
    let active_cat: Option<&str> = if show_filter_chips {
        state
            .active_news_category(section_scope)
            .filter(|cat| news_blocks.iter().any(|b| b.category == *cat))
    } else {
        None
    };

    let mut stack = col()
        .key(format!("news-{section_scope}"))
        .w_full()
        .min_w(0.0)
        .gap(8.0);

    if show_filter_chips {
        let mut pills = row().w_full().flex_wrap().items_center().gap(6.0);
        let all_selected = active_cat.is_none();
        let l_all = lens.clone();
        let scope_all = section_scope.to_string();
        pills = pills.child(
            FilterPill::new(
                &format!("news-filter-{section_scope}-all"),
                &tr_or(locale, "All", "全部"),
                all_selected,
                theme,
                ui_locale,
            )
            .count(total_stories)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| l_all(s).set_news_category(scope_all.clone(), None)),
        );

        for (c_idx, block) in news_blocks.iter().enumerate() {
            let cat = block.category.clone();
            let is_sel = active_cat == Some(cat.as_str());
            let pill_label = match &block.country_code {
                Some(code) if !code.is_empty() => {
                    format!("{} {}", country_flag(code), block.category)
                }
                _ => block.category.clone(),
            };
            let l_cat = lens.clone();
            let cat_clone = cat.clone();
            let scope_cat = section_scope.to_string();
            pills = pills.child(
                FilterPill::new(
                    &format!("news-filter-{section_scope}-{c_idx}"),
                    &pill_label,
                    is_sel,
                    theme,
                    ui_locale,
                )
                .count(block.stories.len())
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| {
                    let st = l_cat(s);
                    if st.active_news_category(&scope_cat) == Some(cat_clone.as_str()) {
                        st.set_news_category(scope_cat.clone(), None);
                    } else {
                        st.set_news_category(scope_cat.clone(), Some(cat_clone.clone()));
                    }
                }),
            );
        }
        stack = stack.child(pills);
    }

    // Collect visible stories so we render clean hairline dividers strictly between rows.
    let mut visible: Vec<(usize, usize, String, &NewsStory)> = Vec::new();
    for (c_idx, block) in news_blocks.iter().enumerate() {
        if let Some(active) = active_cat
            && active != block.category
        {
            continue;
        }
        let cat_label = match &block.country_code {
            Some(code) if !code.is_empty() => format!("{} {}", country_flag(code), block.category),
            _ => block.category.clone(),
        };
        for (s_idx, story) in block.stories.iter().enumerate() {
            visible.push((c_idx, s_idx, cat_label.clone(), story));
        }
    }

    let mut stories_col = col().w_full().min_w(0.0);
    let visible_total = visible.len();
    for (v_idx, (c_idx, s_idx, cat_label, story)) in visible.into_iter().enumerate() {
        let story_key = format!("news-story-{section_scope}-{c_idx}-{s_idx}");
        let default_open = v_idx < 3;
        let open = state.is_news_story_expanded(&story_key, default_open);
        stories_col = stories_col.child(render_news_story(
            &story_key,
            story,
            &cat_label,
            open,
            default_open,
            v_idx + 1 < visible_total,
            is_desktop,
            reduced_motion,
            state,
            theme,
            ui_locale,
            lens.clone(),
            on_action.clone(),
        ));
    }

    if visible_total == 0 {
        stories_col = stories_col.child(
            text(tr_or(
                locale,
                "No stories match this filter.",
                "暂无符合筛选的新闻。",
            ))
            .font(theme.font_caption())
            .color(theme.muted)
            .wrap(),
        );
    }

    stack.child(stories_col)
}

#[allow(clippy::too_many_arguments)]
fn render_news_story<S: 'static>(
    story_key: &str,
    story: &NewsStory,
    cat_label: &str,
    open: bool,
    default_open: bool,
    show_divider: bool,
    is_desktop: bool,
    reduced_motion: bool,
    state: &BriefingViewState,
    theme: &Theme,
    ui_locale: UiLocale,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let key_owned = story_key.to_string();
    let toggle_key = format!("{story_key}-toggle");
    let l_press = lens.clone();
    let l_a11y = lens;
    let key_a11y = key_owned.clone();

    let loaded_img = story.image.as_ref().and_then(|img| {
        img.small_src
            .as_deref()
            .and_then(|s| state.loaded_media.get(s))
            .or_else(|| state.loaded_media.get(&img.src))
    });

    let detail_font = TextStyle::new(14.5, 400.0).family(FAMILY_SANS);

    let mut copy_col = if is_desktop && story.image.is_some() && loaded_img.is_some() {
        col().w(0.0).grow(1.0).min_w(0.0).gap(6.0)
    } else {
        col()
            .w_full()
            .min_w(0.0)
            .gap(if is_desktop { 6.0 } else { 5.0 })
    };

    let has_summary = !story.summary.trim().is_empty();
    let headline_el = if has_summary {
        el().key(toggle_key)
            .role("button")
            .label(story.headline.clone())
            .expanded(open)
            .focusable(true)
            .w_full()
            .min_w(0.0)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .focus_ring(2.0, 1.0, theme.focus_ring)
            .on_press(move |s: &mut S| {
                l_press(s).toggle_news_story(key_owned.clone(), default_open)
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    l_a11y(s).toggle_news_story(key_a11y.clone(), default_open);
                    true
                } else {
                    false
                }
            })
            .child(
                text(&story.headline)
                    .w_full()
                    .min_w(0.0)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .wrap(),
            )
    } else {
        el().key(format!("{story_key}-headline"))
            .w_full()
            .min_w(0.0)
            .child(
                text(&story.headline)
                    .w_full()
                    .min_w(0.0)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .wrap(),
            )
    };
    copy_col = copy_col.child(headline_el);

    if open && has_summary {
        let mut story_body = col()
            .key(format!("{story_key}-body"))
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .transition(motion::inline_reveal(reduced_motion));
        if reduced_motion {
            story_body = story_body.mount_whole().instant_changes();
        }
        story_body = story_body.child(
            text(story.summary.trim())
                .font(detail_font)
                .color(theme.muted)
                .wrap(),
        );
        copy_col = copy_col.child(story_body);
    }

    // Quiet muted metadata line: `Category · Source ↗` (no loud bordered pills!)
    let mut meta_row = row().w_full().flex_wrap().items_center().gap(6.0);
    let mut has_meta = false;
    if !cat_label.trim().is_empty() {
        has_meta = true;
        meta_row = meta_row.child(
            text(cat_label)
                .font(theme.font_caption())
                .color(theme.muted),
        );
    }
    for (idx, src) in story.sources.iter().enumerate() {
        if src.label.trim().is_empty() {
            continue;
        }
        if has_meta {
            meta_row = meta_row.child(text("·").font(theme.font_caption()).color(theme.muted));
        }
        has_meta = true;
        if is_safe_external_url(&src.url) {
            let url_p = src.url.clone();
            let url_a = src.url.clone();
            let cb_p = on_action.clone();
            let cb_a = on_action.clone();
            let lbl = format!("{} ↗", src.label);
            meta_row = meta_row.child(
                el().key(format!("{story_key}-src-{idx}"))
                    .role("button")
                    .label(lbl.clone())
                    .focusable(true)
                    .hit()
                    .cursor(Cursor::Pointer)
                    .hover_brightness(1.08)
                    .focus_ring(1.5, 1.0, theme.focus_ring)
                    .on_press(move |s: &mut S| {
                        cb_p(s, BriefingAction::OpenExternalUrl(url_p.clone()));
                    })
                    .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                        if action == A11yAction::Click {
                            cb_a(s, BriefingAction::OpenExternalUrl(url_a.clone()));
                            true
                        } else {
                            false
                        }
                    })
                    .child(text(lbl).font(theme.font_caption()).color(theme.accent)),
            );
        } else {
            meta_row = meta_row.child(
                text(&src.label)
                    .font(theme.font_caption())
                    .color(theme.muted),
            );
        }
    }
    let _ = ui_locale;
    if has_meta {
        copy_col = copy_col.child(meta_row);
    }

    // News thumbnail ALWAYS visible directly on the story row when loaded (never hidden behind
    // the accordion toggle!): 108×76pt left card on desktop, full-width 120pt banner on phone.
    let thumb_opt = story
        .image
        .as_ref()
        .zip(loaded_img)
        .map(|(img, handle)| render_news_thumbnail(img, handle, is_desktop, theme));

    let v_pad = if is_desktop { 12.0 } else { 9.0 };
    let mut story_el = if let Some(thumb) = thumb_opt {
        if is_desktop {
            row()
                .key(story_key)
                .w_full()
                .min_w(0.0)
                .items_start()
                .gap(16.0)
                .py(v_pad)
                .child(thumb)
                .child(copy_col)
        } else {
            col()
                .key(story_key)
                .w_full()
                .min_w(0.0)
                .gap(10.0)
                .py(v_pad)
                .child(thumb)
                .child(copy_col)
        }
    } else {
        col()
            .key(story_key)
            .w_full()
            .min_w(0.0)
            .py(v_pad)
            .child(copy_col)
    };

    if show_divider {
        story_el = story_el.border_sides([0.0, 0.0, 1.0, 0.0], theme.line.alpha(0.65));
    }
    if !reduced_motion {
        story_el = story_el
            .hover_fill(theme.wash.alpha(0.32))
            .hover_motion(motion::SNAP, motion::SNAP);
    }
    story_el
}

/// Renders a crisp visible news story thumbnail (`108×76pt` rounded card on desktop, full-width
/// `120pt` banner on phone) directly on the news card row.
fn render_news_thumbnail(
    img: &CachedImage,
    handle: &rune::Image,
    is_desktop: bool,
    theme: &Theme,
) -> El {
    let r = if theme.is_pixel() { 0.0 } else { 10.0 };
    let border_w = if theme.is_pixel() {
        theme.pixel_unit
    } else {
        1.0
    };
    let border_c = if theme.is_pixel() {
        theme.outline
    } else {
        theme.line
    };
    let mut frame = el()
        .fill(theme.wash)
        .border(border_w, border_c)
        .radius(r)
        .clip_rounded(r);
    if is_desktop {
        frame = frame.size(108.0, 76.0);
    } else {
        frame = frame.w_full().h(120.0);
    }
    if let Some(alt) = img.alt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        frame = frame.role("img").label(alt.to_string());
    } else {
        frame = frame.a11y_hidden();
    }
    frame.child(assets::smooth_image_el(handle.pixels(), SurfaceFit::Fill))
}

fn render_source_links<S: 'static>(
    key_prefix: &str,
    sources: &[SourceLink],
    theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut wrap = row().w_full().flex_wrap().items_center().gap(6.0);
    for (idx, src) in sources.iter().enumerate() {
        if is_safe_external_url(&src.url) {
            let url = src.url.clone();
            let cb = on_action.clone();
            let label = format!("{} ↗", src.label);
            wrap = wrap.child(
                ActionChip::new(&format!("{key_prefix}-{idx}"), &label, theme, ui_locale)
                    .reduced_motion(reduced_motion)
                    .build(move |s: &mut S| cb(s, BriefingAction::OpenExternalUrl(url.clone()))),
            );
        } else if !src.label.trim().is_empty() {
            wrap = wrap.child(Badge::new(&src.label, theme, ui_locale).build());
        }
    }
    wrap
}

// ---------------------------------------------------------------------------
// Actions, Tasks, Flexible (collapsible project & day groups + TaskCheckMarker + TodoIcon)
// ---------------------------------------------------------------------------

fn task_marker_status(status: &str, done: bool) -> (TaskMarkerStatus, bool) {
    if done || status == "done" {
        (TaskMarkerStatus::Done, true)
    } else if status == "partial" {
        (TaskMarkerStatus::Partial, false)
    } else if status == "blocked" {
        (TaskMarkerStatus::Blocked, false)
    } else {
        (TaskMarkerStatus::Open, false)
    }
}

/// Renders a clean borderless day subheading (`Today — Tuesday, October 13`).
fn render_day_banner(label: &str, theme: &Theme, ui_locale: UiLocale) -> El {
    el().w_full().pt(4.0).pb(2.0).child(
        text(label)
            .font(theme.font_eyebrow(ui_locale))
            .color(theme.muted)
            .wrap(),
    )
}

#[allow(clippy::too_many_arguments)]
fn render_actions_block<S: 'static>(
    key_prefix: &str,
    block: &ActionsBlock,
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);
    for (d_idx, day) in block.days.iter().enumerate() {
        stack = stack.child(render_action_day(
            &format!("{key_prefix}-day-{d_idx}"),
            day,
            section,
            state,
            assets,
            theme,
            is_desktop,
            reduced_motion,
            lens.clone(),
        ));
    }
    stack
}

#[allow(clippy::too_many_arguments)]
fn render_action_day<S: 'static>(
    key_prefix: &str,
    day: &ActionDayGroup,
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let day_title = localize_day_label(locale, &day.label);

    let build_projects_col = || {
        let mut projects_col = col().w_full().min_w(0.0).gap(10.0);
        for (p_idx, proj) in day.projects.iter().enumerate() {
            projects_col = projects_col.child(render_action_project(
                &format!("{key_prefix}-proj-{p_idx}"),
                proj,
                state,
                assets,
                theme,
                is_desktop,
                reduced_motion,
                lens.clone(),
            ));
        }
        projects_col
    };

    if day.collapsible {
        let day_key = format!("{key_prefix}-collapsible");
        let open = state.is_day_open(&day_key, false);
        let item_count = day.projects.iter().map(|p| p.items.len()).sum::<usize>();
        let heading = format!("{day_title} · {item_count}");
        let key_p = day_key.clone();
        let key_a = day_key.clone();
        let l_p = lens.clone();
        let l_a = lens.clone();
        let toggle = row()
            .key(format!("{day_key}-toggle"))
            .role("button")
            .label(day_title)
            .expanded(open)
            .focusable(true)
            .w_full()
            .min_h(32.0)
            .items_center()
            .gap(6.0)
            .fill(Color::TRANSPARENT)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.04)
            .focus_ring(2.0, 1.0, theme.focus_ring)
            .on_press(move |s: &mut S| l_p(s).toggle_day(key_p.clone(), false))
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    l_a(s).toggle_day(key_a.clone(), false);
                    true
                } else {
                    false
                }
            })
            .child(disclosure_chevron(open, theme))
            .child(
                text(heading)
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted)
                    .grow(1.0)
                    .min_w(0.0),
            );
        let mut out = col()
            .key(day_key)
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .child(toggle);
        if open {
            out = out.child(build_projects_col());
        }
        out
    } else if day_banner_duplicates_section(&day.label, section) {
        col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(build_projects_col())
    } else {
        col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .child(render_day_banner(&day_title, theme, ui_locale))
            .child(build_projects_col())
    }
}

#[allow(clippy::too_many_arguments)]
fn render_action_project<S: 'static>(
    proj_key: &str,
    proj: &ActionProjectGroup,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let default_open = proj.default_open;
    let open = state.is_project_open(proj_key, default_open);
    let heading = if proj.label.trim().is_empty() {
        tr_or(locale, "General", "通用")
    } else {
        proj.label.clone()
    };

    let shared_due_loc = localize_due_label(locale, &proj.shared_due);
    let subhead_txt = if !shared_due_loc.trim().is_empty() {
        format!("{heading} · {} · {shared_due_loc}", proj.items.len())
    } else {
        format!("{heading} · {}", proj.items.len())
    };

    let key_p = proj_key.to_string();
    let key_a = proj_key.to_string();
    let l_p = lens.clone();
    let l_a = lens;
    let mut toggle = row()
        .key(format!("{proj_key}-toggle"))
        .role("button")
        .label(heading)
        .expanded(open)
        .controls(format!("{proj_key}-body"))
        .focusable(true)
        .w_full()
        .min_h(34.0)
        .items_center()
        .gap(6.0)
        .px(2.0)
        .py(3.0)
        .radius(if theme.is_pixel() { 0.0 } else { 8.0 })
        .hover_brightness(1.04)
        .focus_ring(2.0, 1.0, theme.focus_ring)
        .hit()
        .cursor(Cursor::Pointer);
    if reduced_motion {
        toggle = toggle
            .instant_changes()
            .hover_motion(gm_ui::motion::INSTANT_TWEEN, gm_ui::motion::INSTANT_TWEEN)
            .press_motion(gm_ui::motion::INSTANT_TWEEN, gm_ui::motion::INSTANT_TWEEN);
    }
    let toggle = toggle
        .on_press(move |s: &mut S| l_p(s).toggle_project(key_p.clone(), default_open))
        .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
            if action == A11yAction::Click {
                l_a(s).toggle_project(key_a.clone(), default_open);
                true
            } else {
                false
            }
        })
        .child(disclosure_chevron(open, theme))
        .child(
            col().grow(1.0).min_w(0.0).child(
                text(subhead_txt)
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted)
                    .wrap(),
            ),
        );

    let mut group_col = col()
        .key(proj_key)
        .w_full()
        .min_w(0.0)
        .gap(2.0)
        .child(toggle);
    if open {
        let total = proj.items.len();
        let mut list = col()
            .key(format!("{proj_key}-body"))
            .w_full()
            .min_w(0.0)
            .transition(gm_ui::motion::inline_reveal(reduced_motion));
        if reduced_motion {
            list = list.mount_whole().instant_changes();
        }
        for (idx, item) in proj.items.iter().enumerate() {
            list = list.child(render_action_item_row(
                &format!("{proj_key}-item-{idx}"),
                item,
                &proj.shared_due,
                idx + 1 < total,
                assets,
                theme,
                locale,
                ui_locale,
                is_desktop,
                reduced_motion,
            ));
        }
        group_col = group_col.child(list);
    }

    group_col
}

#[allow(clippy::too_many_arguments)]
fn render_action_item_row(
    key: &str,
    item: &ActionItem,
    group_shared_due: &str,
    show_divider: bool,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let show_due = item.due_date.as_deref().filter(|d| {
        !text_already_mentions_date(group_shared_due, d)
            && !text_already_mentions_date(&item.detail, d)
    });
    render_task_like_row(
        key,
        &item.status,
        item.done,
        &item.title,
        &item.detail,
        show_due,
        item.due_soft,
        item.optional,
        item.flexible,
        item.heads_up,
        None,
        show_divider,
        assets,
        theme,
        locale,
        ui_locale,
        is_desktop,
        reduced_motion,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_task_like_row(
    key: &str,
    status: &str,
    done: bool,
    title: &str,
    detail: &str,
    due_date: Option<&str>,
    due_soft: bool,
    optional: bool,
    flexible: bool,
    heads_up: bool,
    project: Option<&str>,
    show_divider: bool,
    _assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    _ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let (marker_status, is_done) = task_marker_status(status, done);
    let detail_font = TextStyle::new(14.5, 400.0).family(FAMILY_SANS);

    let mut text_col = col().grow(1.0).min_w(0.0).gap(4.0).child(
        text(title)
            .font(theme.font_body_strong())
            .color(if is_done { theme.muted } else { theme.ink })
            .wrap(),
    );

    // ONE muted metadata line (`Project · Fri, Oct 16 · Optional`) — no bordered pills or `Partial`
    // pill (the half-filled `TaskCheckMarker` already indicates partial!).
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(proj) = project.filter(|p| !p.trim().is_empty()) {
        meta_parts.push(proj.trim().to_string());
    }
    if let Some(due) =
        due_date.filter(|d| !d.trim().is_empty() && !text_already_mentions_date(detail, d))
    {
        if due_soft {
            meta_parts.push(tr_args(locale, "Soft target: {date}", &[("date", due)]));
        } else {
            meta_parts.push(due.trim().to_string());
        }
    }
    if optional {
        meta_parts.push(tr_or(locale, "Optional", "可选"));
    }
    if flexible {
        meta_parts.push(tr_or(locale, "Flexible", "灵活"));
    }
    if heads_up {
        meta_parts.push(tr_or(locale, "Heads-up", "提前提醒"));
    }
    if !meta_parts.is_empty() {
        text_col = text_col.child(
            text(meta_parts.join(" · "))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    if !detail.trim().is_empty() {
        text_col = text_col.child(
            text(tr(locale, detail))
                .font(detail_font)
                .color(theme.muted)
                .wrap(),
        );
    }

    let marker_wrap = match marker_status {
        TaskMarkerStatus::Partial => el()
            .pt(3.0)
            .role("img")
            .label(tr_or(locale, "In progress", "部分完成"))
            .child(task_check_marker(marker_status, theme)),
        TaskMarkerStatus::Blocked => el()
            .pt(3.0)
            .role("img")
            .label(tr_or(locale, "Blocked", "已阻塞"))
            .child(task_check_marker(marker_status, theme)),
        _ => el().pt(3.0).child(task_check_marker(marker_status, theme)),
    };

    let mut row_el = row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .items_start()
        .gap(12.0)
        .py(if is_desktop { 12.0 } else { 9.0 })
        .child(marker_wrap)
        .child(text_col);
    if show_divider {
        row_el = row_el.border_sides([0.0, 0.0, 1.0, 0.0], theme.line.alpha(0.65));
    }
    if !reduced_motion {
        row_el = row_el
            .hover_fill(theme.wash.alpha(0.32))
            .hover_motion(motion::SNAP, motion::SNAP);
    }

    row_el
}

#[allow(clippy::too_many_arguments)]
fn render_tasks_block(
    key_prefix: &str,
    block: &TasksBlock,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0);
    let total = block.items.len();
    for (idx, item) in block.items.iter().enumerate() {
        let TaskBlockItem {
            status,
            done,
            title,
            detail,
            project,
            due_date,
            due_soft,
            optional,
            flexible,
            heads_up,
        } = item;
        stack = stack.child(render_task_like_row(
            &format!("{key_prefix}-{idx}"),
            status,
            *done,
            title,
            detail,
            due_date.as_deref(),
            *due_soft,
            *optional,
            *flexible,
            *heads_up,
            Some(project.as_str()),
            idx + 1 < total,
            assets,
            theme,
            locale,
            ui_locale,
            is_desktop,
            reduced_motion,
        ));
    }
    stack
}

#[allow(clippy::too_many_arguments)]
fn render_flexible_block(
    key_prefix: &str,
    block: &FlexibleBlock,
    section: &BriefingSection,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(10.0);
    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0);
        if !day.label.trim().is_empty() && !day_banner_duplicates_section(&day.label, section) {
            day_col = day_col.child(render_day_banner(
                &localize_day_label(locale, &day.label),
                theme,
                ui_locale,
            ));
        }
        let total = day.items.len();
        for (i_idx, item) in day.items.iter().enumerate() {
            day_col = day_col.child(render_task_like_row(
                &format!("{key_prefix}-d{d_idx}-i{i_idx}"),
                &item.status,
                item.done,
                &item.title,
                &item.detail,
                item.due_date.as_deref(),
                item.due_soft,
                item.optional,
                item.flexible,
                item.heads_up,
                Some(item.project.as_str()),
                i_idx + 1 < total,
                assets,
                theme,
                locale,
                ui_locale,
                is_desktop,
                reduced_motion,
            ));
        }
        stack = stack.child(day_col);
    }
    stack
}

// ---------------------------------------------------------------------------
// Events & Agenda (hairline-divided timeline + rain cue + single-pair overlap note)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_events_block(
    key_prefix: &str,
    block: &EventsBlock,
    section: &BriefingSection,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(10.0);
    let detail_font = TextStyle::new(14.5, 400.0).family(FAMILY_SANS);

    if let Some(rain) = &block.rain_marker {
        let lbl = format!(
            "{} · {}",
            tr_or(locale, "Rain expected", "预计降雨"),
            rain.time
        );
        stack = stack.child(text(lbl).font(theme.font_caption()).color(theme.rain));
    }

    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0);
        if !day.label.trim().is_empty() && !day_banner_duplicates_section(&day.label, section) {
            day_col = day_col.child(render_day_banner(
                &localize_day_label(locale, &day.label),
                theme,
                ui_locale,
            ));
        }
        // Show overlap warning once per conflicting pair instead of repeating on both events!
        let mut shown_pairs: BTreeSet<(String, String)> = BTreeSet::new();
        let total = day.events.len();
        for (e_idx, ev) in day.events.iter().enumerate() {
            let time_label = if ev.all_day {
                tr(locale, "All day")
            } else if ev.unknown_time {
                tr(locale, "TBC")
            } else {
                ev.time.clone()
            };

            let mut head_line = row().w_full().flex_wrap().items_center().gap(8.0);
            if !time_label.is_empty() {
                head_line = head_line.child(text(&time_label).font(theme.font_caption()).color(
                    if ev.unknown_time {
                        theme.warning
                    } else {
                        theme.accent
                    },
                ));
            }
            head_line = head_line.child(
                text(&ev.title)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );

            let mut detail_col = col().grow(1.0).min_w(0.0).gap(2.0).child(head_line);

            let mut meta_parts = Vec::new();
            if !ev.place.trim().is_empty() {
                meta_parts.push(ev.place.trim().to_string());
            }
            if !ev.preparation.trim().is_empty() {
                meta_parts.push(ev.preparation.trim().to_string());
            }
            if !meta_parts.is_empty() {
                detail_col = detail_col.child(
                    text(meta_parts.join(" · "))
                        .font(detail_font)
                        .color(theme.muted)
                        .wrap(),
                );
            }

            let fresh_overlaps: Vec<&str> = ev
                .overlaps
                .iter()
                .filter_map(|other| {
                    let a = ev.title.trim().to_ascii_lowercase();
                    let b = other.trim().to_ascii_lowercase();
                    let pair = if a <= b { (a, b) } else { (b, a) };
                    if shown_pairs.insert(pair) {
                        Some(other.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            if !fresh_overlaps.is_empty() {
                let prefix = if theme.is_pixel() { "! " } else { "⚠ " };
                let overlap_lbl = format!(
                    "{prefix}{} {}",
                    tr_or(locale, "Overlaps", "时间冲突"),
                    fresh_overlaps.join(", ")
                );
                detail_col = detail_col.child(
                    text(overlap_lbl)
                        .font(theme.font_caption())
                        .color(theme.warning)
                        .wrap(),
                );
            }

            let rail_color = if !ev.overlaps.is_empty() {
                theme.warning
            } else if ev.all_day {
                theme.accent
            } else {
                theme.key
            };

            let mut ev_row = row()
                .key(format!("{key_prefix}-d{d_idx}-e{e_idx}"))
                .w_full()
                .min_w(0.0)
                .gap(12.0)
                .py(if is_desktop { 12.0 } else { 9.0 })
                .child(
                    el().a11y_hidden()
                        .w(3.0)
                        .min_h(22.0)
                        .fill(rail_color)
                        .radius(if theme.is_pixel() { 0.0 } else { 999.0 }),
                )
                .child(detail_col);
            if e_idx + 1 < total {
                ev_row = ev_row.border_sides([0.0, 0.0, 1.0, 0.0], theme.line.alpha(0.65));
            }
            if !reduced_motion {
                ev_row = ev_row
                    .hover_fill(theme.wash.alpha(0.32))
                    .hover_motion(motion::SNAP, motion::SNAP);
            }
            day_col = day_col.child(ev_row);
        }
        stack = stack.child(day_col);
    }

    stack
}

fn render_agenda_block(
    key_prefix: &str,
    block: &AgendaBlock,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(10.0);
    let detail_font = TextStyle::new(14.5, 400.0).family(FAMILY_SANS);
    for (d_idx, day) in block.days.iter().enumerate() {
        let mut day_col = col().w_full().min_w(0.0);
        if !day.label.trim().is_empty() {
            day_col = day_col.child(render_day_banner(
                &localize_day_label(locale, &day.label),
                theme,
                ui_locale,
            ));
        }
        let total = day.items.len();
        for (i_idx, item) in day.items.iter().enumerate() {
            let mut head = row().w_full().flex_wrap().items_center().gap(8.0);
            if !item.time.trim().is_empty() {
                head = head.child(
                    text(&item.time)
                        .font(theme.font_caption())
                        .color(theme.accent),
                );
            }
            head = head.child(
                text(&item.event)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
            let mut body = col().grow(1.0).min_w(0.0).gap(4.0).child(head);
            let mut sub = Vec::new();
            if !item.place.trim().is_empty() {
                sub.push(item.place.trim());
            }
            if !item.preparation.trim().is_empty() {
                sub.push(item.preparation.trim());
            }
            if !sub.is_empty() {
                body = body.child(
                    text(sub.join(" · "))
                        .font(detail_font)
                        .color(theme.muted)
                        .wrap(),
                );
            }
            let mut row_el = row()
                .key(format!("{key_prefix}-d{d_idx}-i{i_idx}"))
                .w_full()
                .min_w(0.0)
                .py(if is_desktop { 12.0 } else { 9.0 })
                .child(body);
            if i_idx + 1 < total {
                row_el = row_el.border_sides([0.0, 0.0, 1.0, 0.0], theme.line.alpha(0.65));
            }
            if !reduced_motion {
                row_el = row_el
                    .hover_fill(theme.wash.alpha(0.32))
                    .hover_motion(motion::SNAP, motion::SNAP);
            }
            day_col = day_col.child(row_el);
        }
        stack = stack.child(day_col);
    }
    stack
}

// ---------------------------------------------------------------------------
// Decisions & Errands (with pending/succeeded/failed CloseIdea lifecycle)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_decisions_block<S: 'static>(
    key_prefix: &str,
    block: &DecisionsBlock,
    state: &BriefingViewState,
    theme: &Theme,
    is_offline: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let locale = state.locale;
    let ui_locale = state.ui_locale();
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);

    for (idx, item) in block.items.iter().enumerate() {
        let mut inner = col().w_full().min_w(0.0).gap(5.0);

        let mut head = row().w_full().flex_wrap().items_center().gap(6.0);
        head = head.child(
            text(&item.title)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
        for tag in &item.meta {
            if !tag.trim().is_empty() {
                head = head.child(
                    Badge::new(&tr(locale, tag), theme, ui_locale)
                        .tone(BadgeTone::Accent)
                        .build(),
                );
            }
        }
        inner = inner.child(head);

        if !item.notes.is_empty() {
            for note in &item.notes {
                inner = inner.child(text(note).font(theme.font_body()).color(theme.muted).wrap());
            }
        } else if !item.detail.trim().is_empty() {
            inner = inner.child(
                text(&item.detail)
                    .font(theme.font_body())
                    .color(theme.muted)
                    .wrap(),
            );
        }

        if let Some(entry_id) = &item.idea_entry_id {
            if state.closed_ideas.contains(entry_id) {
                inner = inner.child(
                    row().w_full().child(
                        Badge::new(&tr_or(locale, "Closed", "已处理"), theme, ui_locale)
                            .tone(BadgeTone::Success)
                            .build(),
                    ),
                );
            } else if !is_offline {
                let is_pending = state.pending_ideas.contains(entry_id);
                let eid = entry_id.clone();
                let rev = item.revision;
                let l = lens.clone();
                let cb = on_action.clone();
                let btn_label = if is_pending {
                    tr_or(locale, "Saving...", "保存中...")
                } else {
                    tr_or(locale, "Mark resolved", "标记已处理")
                };
                inner = inner.child(
                    row().w_full().flex_wrap().items_center().gap(6.0).child(
                        TactileButton::new(
                            &format!("{key_prefix}-close-{idx}"),
                            &btn_label,
                            theme,
                            ui_locale,
                        )
                        .kind(ButtonKind::Compact)
                        .enabled(!is_pending)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| {
                            let st = l(s);
                            st.failed_ideas.remove(&eid);
                            st.pending_ideas.insert(eid.clone());
                            cb(
                                s,
                                BriefingAction::CloseIdea {
                                    entry_id: eid.clone(),
                                    revision: rev,
                                },
                            );
                        }),
                    ),
                );
                if let Some(err) = state.failed_ideas.get(entry_id) {
                    inner = inner.child(
                        row().w_full().child(
                            Badge::new(err, theme, ui_locale)
                                .tone(BadgeTone::Danger)
                                .build(),
                        ),
                    );
                }
            }
        }

        stack = stack.child(
            SurfaceCard::new(theme)
                .key(&format!("{key_prefix}-{idx}"))
                .padding(11.0)
                .gap(5.0)
                .shadow(false)
                .build_with(inner)
                .w_full(),
        );
    }

    stack
}

fn render_errands_block<S: 'static>(
    key_prefix: &str,
    block: &ErrandsBlock,
    theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);
    for (idx, item) in block.items.iter().enumerate() {
        let mut inner = col()
            .w_full()
            .min_w(0.0)
            .gap(5.0)
            .child(
                text(&item.title)
                    .font(theme.font_body_strong())
                    .color(theme.ink)
                    .wrap(),
            )
            .child(
                text(&item.finding)
                    .font(theme.font_body())
                    .color(theme.muted)
                    .wrap(),
            );
        if !item.sources.is_empty() {
            inner = inner.child(render_source_links(
                &format!("{key_prefix}-{idx}-src"),
                &item.sources,
                theme,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        stack = stack.child(
            SurfaceCard::new(theme)
                .key(&format!("{key_prefix}-{idx}"))
                .padding(11.0)
                .gap(5.0)
                .shadow(false)
                .build_with(inner)
                .w_full(),
        );
    }
    stack
}

// ---------------------------------------------------------------------------
// Holdings (markets, indices, closed info with Optional next_trading_day)
// ---------------------------------------------------------------------------

fn signed_color(val: f64, theme: &Theme) -> Color {
    if val > 0.0001 {
        theme.success
    } else if val < -0.0001 {
        theme.danger
    } else {
        theme.muted
    }
}

fn format_signed(val: f64, prefix: &str) -> String {
    if val > 0.0 {
        format!("+{prefix}{val:.2}")
    } else if val < 0.0 {
        format!("-{prefix}{:.2}", val.abs())
    } else {
        format!("{prefix}0.00")
    }
}

fn format_pct(pct: f64) -> String {
    if pct > 0.0 {
        format!("+{pct:.2}%")
    } else {
        format!("{pct:.2}%")
    }
}

fn render_holdings_block(
    key_prefix: &str,
    block: &HoldingsBlock,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(10.0);
    for (m_idx, market) in block.markets.iter().enumerate() {
        stack = stack.child(render_stock_market(
            &format!("{key_prefix}-mkt-{m_idx}"),
            market,
            theme,
            locale,
            ui_locale,
        ));
    }
    stack
}

fn render_stock_market(
    key: &str,
    market: &StockMarket,
    theme: &Theme,
    locale: Locale,
    _ui_locale: UiLocale,
) -> El {
    let mut inner = col().key(key).w_full().min_w(0.0).gap(6.0);

    let signed_val = format_signed(market.day_change, &market.currency_symbol);
    let signed_pct = format_pct(market.day_change_pct);
    let change_col = signed_color(market.day_change, theme);

    // One concise market summary line (`US  +$41.40 (+0.31%)` / `Value $13,550 · Total +$1,572`)
    let summary_top = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(8.0)
        .child(
            text(&market.label)
                .font(theme.font_body_strong())
                .color(theme.ink),
        )
        .child(
            text(format!("{signed_val} ({signed_pct})"))
                .font(theme.font_body_strong())
                .color(change_col),
        );

    let mut value_line = row().w_full().flex_wrap().items_center().gap(6.0).child(
        text(format!(
            "{} {}{:.0}",
            tr_or(locale, "Value", "市值"),
            market.currency_symbol,
            market.market_value
        ))
        .font(theme.font_caption())
        .color(theme.muted),
    );
    if let Some(tg) = market.total_gain {
        value_line = value_line
            .child(text("·").font(theme.font_caption()).color(theme.muted))
            .child(
                text(format!(
                    "{} {}",
                    tr_or(locale, "Total", "累计"),
                    format_signed(tg, &market.currency_symbol)
                ))
                .font(theme.font_caption())
                .color(signed_color(tg, theme)),
            );
    }
    inner = inner.child(summary_top).child(value_line);

    if let Some(closed) = &market.closed {
        let mut parts = vec![format!(
            "{} ({})",
            tr_or(locale, "Market closed", "休市"),
            closed.closed_date
        )];
        if let Some(next) = closed.next_trading_day.as_deref().filter(|s| !s.is_empty()) {
            parts.push(format!("{}: {next}", tr(locale, "Next trading day")));
        }
        inner = inner.child(
            text(parts.join(" · "))
                .font(theme.font_caption())
                .color(theme.warning)
                .wrap(),
        );
    }

    // One wrapping index line coloring ONLY the percentage (no bordered pills!)
    if !market.indices.is_empty() {
        let mut idx_row = row().w_full().flex_wrap().items_center().gap(10.0);
        for index in &market.indices {
            let pct_str = format_pct(index.change_pct);
            idx_row = idx_row.child(
                row()
                    .items_center()
                    .gap(4.0)
                    .child(
                        text(&index.name)
                            .font(theme.font_caption())
                            .color(theme.muted),
                    )
                    .child(
                        text(pct_str)
                            .font(theme.font_caption())
                            .color(signed_color(index.change, theme)),
                    ),
            );
        }
        inner = inner.child(idx_row);
    }

    let total_holdings = market.holdings.len();
    let mut holdings_col = col().w_full().min_w(0.0);
    for (h_idx, holding) in market.holdings.iter().enumerate() {
        holdings_col = holdings_col.child(render_stock_holding(
            &format!("{key}-h-{h_idx}"),
            holding,
            h_idx + 1 < total_holdings,
            theme,
            locale,
        ));
    }
    inner.child(holdings_col)
}

fn render_stock_holding(
    key: &str,
    h: &StockHolding,
    show_divider: bool,
    theme: &Theme,
    locale: Locale,
) -> El {
    let pct_str = format_pct(h.day_change_pct);
    let display_title = if !h.code.is_empty() && h.code != h.name {
        format!("{} · {}", h.code, h.name)
    } else {
        h.name.clone()
    };

    let top_row = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            text(display_title)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(
            text(pct_str)
                .font(theme.font_body_strong())
                .color(signed_color(h.day_change, theme)),
        );

    let mut sub_parts = vec![format!(
        "{:.0} × {}{:.2}",
        h.shares, h.currency_symbol, h.close
    )];
    if let Some(gain_pct) = h.total_gain_pct {
        sub_parts.push(format!(
            "{} {}",
            tr_or(locale, "Total", "累计"),
            format_pct(gain_pct)
        ));
    }
    if h.no_trading {
        sub_parts.push(tr_or(locale, "No trading", "停牌"));
    }
    if h.dividend_today > 0.0 {
        sub_parts.push(format!("Div {}{:.2}", h.currency_symbol, h.dividend_today));
    }
    if h.shares_may_have_changed {
        sub_parts.push(tr_or(locale, "Check shares", "请核对持股"));
    }

    let mut row_el = col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .py(7.0)
        .gap(2.0)
        .child(top_row)
        .child(
            text(sub_parts.join(" · "))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    if show_divider {
        row_el = row_el.border_sides([0.0, 0.0, 1.0, 0.0], theme.line.alpha(0.6));
    }
    row_el
}

// ---------------------------------------------------------------------------
// Episodes, Deals, Celebration, Letter
// ---------------------------------------------------------------------------

fn render_episodes_block(
    key_prefix: &str,
    block: &EpisodesBlock,
    state: &BriefingViewState,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);
    for (idx, ep) in block.items.iter().enumerate() {
        let title_line = if !ep.local_title.is_empty() && ep.local_title != ep.title {
            format!("{} · {}", ep.title, ep.local_title)
        } else {
            ep.title.clone()
        };
        let ep_badge = format!("{} {}", tr_or(locale, "Ep", "第"), ep.episode);
        let aired = if !ep.aired_label.is_empty() {
            ep.aired_label.as_str()
        } else {
            ep.aired.as_str()
        };

        let mut info = col().grow(1.0).min_w(0.0).gap(4.0).child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(6.0)
                .child(
                    Badge::new(&ep_badge, theme, ui_locale)
                        .tone(BadgeTone::Accent)
                        .build(),
                )
                .child(
                    text(&title_line)
                        .font(theme.font_body_strong())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
        if !ep.episode_title.is_empty() || !ep.episode_local_title.is_empty() {
            let sub = if !ep.episode_local_title.is_empty() && !ep.episode_title.is_empty() {
                format!("{} · {}", ep.episode_title, ep.episode_local_title)
            } else if !ep.episode_title.is_empty() {
                ep.episode_title.clone()
            } else {
                ep.episode_local_title.clone()
            };
            info = info.child(text(sub).font(theme.font_body()).color(theme.muted).wrap());
        }
        if !aired.is_empty() {
            info = info.child(text(aired).font(theme.font_caption()).color(theme.muted));
        }

        let loaded_cover = ep.image.as_ref().and_then(|img| {
            img.small_src
                .as_deref()
                .and_then(|s| state.loaded_media.get(s))
                .or_else(|| state.loaded_media.get(&img.src))
        });
        let r = if theme.is_pixel() { 0.0 } else { 6.0 };
        let cover = if let Some(handle) = loaded_cover {
            el().size(44.0, 56.0)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(r)
                .clip_rounded(r)
                .child(assets::smooth_image_el(handle.pixels(), SurfaceFit::Fill))
        } else {
            el().size(44.0, 56.0)
                .fill(theme.wash)
                .border(1.0, theme.line)
                .radius(r)
                .center()
                .child(
                    text(ep.title.chars().next().unwrap_or('★').to_string())
                        .font(theme.font_heading(ui_locale, 16.0))
                        .color(theme.accent),
                )
        };

        stack = stack.child(
            row()
                .key(format!("{key_prefix}-{idx}"))
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(10.0)
                .px(10.0)
                .py(8.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
                .child(cover)
                .child(info),
        );
    }
    stack
}

fn render_deals_block(
    key_prefix: &str,
    block: &DealsBlock,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);
    for (idx, deal) in block.items.iter().enumerate() {
        let disc = format!("-{}%", deal.discount_percent);
        let ends = if !deal.sale_ends_label.is_empty() {
            deal.sale_ends_label.as_str()
        } else {
            deal.sale_ends.as_str()
        };

        let mut price_row = row().flex_wrap().items_center().gap(6.0).child(
            text(&deal.price)
                .font(theme.font_body_strong())
                .color(theme.success),
        );
        if !deal.original_price.is_empty() {
            price_row = price_row.child(
                text(format!(
                    "({} {})",
                    tr_or(locale, "was", "原价"),
                    deal.original_price
                ))
                .font(theme.font_caption())
                .color(theme.muted),
            );
        }

        let mut col_el = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(6.0)
                    .child(
                        Badge::new(&disc, theme, ui_locale)
                            .tone(BadgeTone::Success)
                            .build(),
                    )
                    .child(
                        text(&deal.name)
                            .font(theme.font_body_strong())
                            .color(theme.ink)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            )
            .child(price_row);
        if !ends.is_empty() {
            col_el = col_el.child(
                text(format!("{}: {ends}", tr_or(locale, "Ends", "截止")))
                    .font(theme.font_caption())
                    .color(theme.muted),
            );
        }

        stack = stack.child(
            row()
                .key(format!("{key_prefix}-{idx}"))
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(8.0)
                .fill(theme.field)
                .border(1.0, theme.line)
                .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
                .child(col_el),
        );
    }
    stack
}

fn render_celebration_block(
    key_prefix: &str,
    block: &CelebrationBlock,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);
    for (idx, item) in block.items.iter().enumerate() {
        let mut entry = col()
            .key(format!("{key_prefix}-{idx}"))
            .w_full()
            .gap(3.0)
            .child(
                text(&item.headline)
                    .font(theme.font_heading(ui_locale, 16.0))
                    .color(theme.ink)
                    .wrap(),
            );
        if !item.line.trim().is_empty() {
            entry = entry.child(
                text(&item.line)
                    .font(theme.font_body())
                    .color(theme.muted)
                    .wrap(),
            );
        }
        stack = stack.child(entry);
    }

    if !block.wish.trim().is_empty() {
        let wish_line = if !block.signer.trim().is_empty() {
            format!("{} — {}", block.wish, block.signer)
        } else {
            block.wish.clone()
        };
        stack = stack.child(render_commentary_note(
            None,
            &wish_line,
            Some(theme.warm),
            theme,
            ui_locale,
        ));
    }
    stack
}

fn render_letter_block<S: 'static>(
    key_prefix: &str,
    block: &LetterBlock,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut inner = col().key(key_prefix).w_full().min_w(0.0).gap(8.0);
    let heading = if block.is_previous_week {
        format!(
            "{} · {}",
            tr_or(locale, "Last week's letter", "上周来信"),
            block.week
        )
    } else {
        format!(
            "{} · {}",
            tr_or(locale, "Weekly letter", "每周来信"),
            block.week
        )
    };
    inner = inner.child(
        text(&heading)
            .font(theme.font_body_strong())
            .color(theme.ink)
            .wrap(),
    );

    if let Some(counts) = &block.counts {
        let mut counts_row = row().w_full().flex_wrap().items_center().gap(6.0);
        counts_row = counts_row
            .child(
                Badge::new(
                    &format!(
                        "{} {}",
                        counts.finished,
                        tr_or(locale, "finished", "项完成")
                    ),
                    theme,
                    ui_locale,
                )
                .tone(BadgeTone::Success)
                .build(),
            )
            .child(
                Badge::new(
                    &format!("{} {}", counts.habits, tr_or(locale, "habits", "个习惯")),
                    theme,
                    ui_locale,
                )
                .tone(BadgeTone::Accent)
                .build(),
            )
            .child(
                Badge::new(
                    &format!("{} {}", counts.ideas, tr_or(locale, "ideas", "条想法")),
                    theme,
                    ui_locale,
                )
                .tone(BadgeTone::Neutral)
                .build(),
            );
        inner = inner.child(counts_row);
    }

    if block.available {
        let cb = on_action;
        inner = inner.child(
            row().w_full().child(
                ActionChip::new(
                    &format!("{key_prefix}-open"),
                    &tr_or(locale, "Read letter", "阅读周报"),
                    theme,
                    ui_locale,
                )
                .reduced_motion(reduced_motion)
                .build(move |s: &mut S| cb(s, BriefingAction::Navigate(AppRoute::Letters))),
            ),
        );
    } else {
        inner = inner.child(
            row().w_full().child(
                Badge::new(
                    &tr_or(locale, "Not ready yet", "尚未生成"),
                    theme,
                    ui_locale,
                )
                .build(),
            ),
        );
    }

    inner
}

// ---------------------------------------------------------------------------
// Paragraph, List, Table, Unknown
// ---------------------------------------------------------------------------

fn render_paragraph_block<S: 'static>(
    key_prefix: &str,
    block: &ParagraphBlock,
    theme: &Theme,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    // Suppress boilerplate schedule explainer sentence.
    if block
        .text
        .to_ascii_lowercase()
        .contains("from your saved appointments")
    {
        return el().key(key_prefix);
    }
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(6.0).child(
        Markdown::new(&block.text)
            .key(format!("{key_prefix}-md"))
            .render(&theme.markdown_style()),
    );
    if !block.sources.is_empty() {
        stack = stack.child(render_source_links(
            &format!("{key_prefix}-src"),
            &block.sources,
            theme,
            ui_locale,
            reduced_motion,
            on_action,
        ));
    }
    stack
}

fn render_list_block(key_prefix: &str, block: &ListBlock, theme: &Theme) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(5.0);
    for (idx, item) in block.items.iter().enumerate() {
        stack = stack.child(
            row()
                .key(format!("{key_prefix}-{idx}"))
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(
                    el().a11y_hidden()
                        .size(6.0, 6.0)
                        .mt(7.0)
                        .fill(theme.accent)
                        .radius(if theme.is_pixel() { 0.0 } else { 999.0 }),
                )
                .child(
                    text(item)
                        .font(theme.font_body())
                        .color(theme.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    stack
}

fn render_table_block(
    key_prefix: &str,
    block: &TableBlock,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let mut table = col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .border(1.0, theme.line)
        .radius(if theme.is_pixel() { 0.0 } else { 8.0 });

    if !block.columns.is_empty() {
        let mut head_row = row()
            .w_full()
            .min_w(0.0)
            .px(10.0)
            .py(7.0)
            .gap(8.0)
            .fill(theme.wash);
        for col_title in &block.columns {
            head_row = head_row.child(
                text(col_title)
                    .font(theme.font_eyebrow(ui_locale))
                    .color(theme.muted)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
        }
        table = table.child(head_row);
    }

    for (r_idx, data_row) in block.rows.iter().enumerate() {
        let bg = if r_idx % 2 == 0 {
            theme.surface
        } else {
            theme.field
        };
        let mut row_el = row()
            .key(format!("{key_prefix}-r{r_idx}"))
            .w_full()
            .min_w(0.0)
            .px(10.0)
            .py(7.0)
            .gap(8.0)
            .fill(bg);
        for cell in data_row {
            row_el = row_el.child(
                text(cell)
                    .font(theme.font_body())
                    .color(theme.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
        }
        table = table.child(row_el);
    }

    table
}

fn render_unknown_block(
    key_prefix: &str,
    block_type: &str,
    _raw: &serde_json::Value,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
) -> El {
    let msg = format!(
        "{} ({})",
        tr_or(locale, "Unsupported briefing block", "暂不支持的简报模块"),
        if block_type.is_empty() {
            "unknown"
        } else {
            block_type
        }
    );
    SurfaceCard::new(theme)
        .key(key_prefix)
        .padding(10.0)
        .shadow(false)
        .build_with(
            row()
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    Badge::new("NEW", theme, ui_locale)
                        .tone(BadgeTone::Neutral)
                        .build(),
                )
                .child(
                    text(&msg)
                        .font(theme.font_caption())
                        .color(theme.muted)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        )
        .w_full()
}

#[cfg(test)]
mod tests {
    use super::text_already_mentions_date;

    #[test]
    fn date_mention_uses_complete_date_tokens_not_substring_fragments() {
        // Task due Oct 1 whose detail mentions "Meeting Oct 12" must NOT lose its Oct 1 badge!
        assert!(!text_already_mentions_date("Meeting Oct 12", "2026-10-01"));
        assert!(!text_already_mentions_date(
            "Prepare slides for Oct 14",
            "2026-10-01"
        ));
        assert!(!text_already_mentions_date(
            "Oct review — 1 item left",
            "2026-10-01"
        ));

        // Exact English, ISO, numeric, and Chinese date mentions SHOULD match.
        assert!(text_already_mentions_date("Due: Thu, Oct 1", "2026-10-01"));
        assert!(text_already_mentions_date(
            "Submit on Oct 01 before noon",
            "2026-10-01"
        ));
        assert!(text_already_mentions_date(
            "October 1 deadline",
            "2026-10-01"
        ));
        assert!(text_already_mentions_date("1 Oct target", "2026-10-01"));
        assert!(text_already_mentions_date("2026-10-01", "2026-10-01"));
        assert!(text_already_mentions_date("10月1日截止", "2026-10-01"));
        assert!(!text_already_mentions_date("10月12日开会", "2026-10-01"));
    }
}
