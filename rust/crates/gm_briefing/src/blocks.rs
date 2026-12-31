//! Renderers for all 18 [`BriefingBlock`] variants + forward-compatible [`BriefingBlock::Unknown`].

use gm_core::appearance::{AppRoute, Locale};
use gm_core::briefing::{
    BriefingBlock, BriefingSection, CelebrationBlock, HoldingsBlock, LetterBlock, ListBlock,
    NewsBlock, ParagraphBlock, SourceLink, StockHolding, StockMarket, TableBlock,
};
use gm_ui::assets::AssetRegistry;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{ActionChip, Badge, BadgeTone, CommentaryNote, attach_flat_notched_frame};
use rune::tok::TextStyle;
use rune::{Color, El, col, el, row, text};
use rune_kit::Markdown;

use crate::state::{
    BriefingAction, BriefingViewState, is_safe_external_url, section_scope_key, tr_or,
};
use crate::weather_chart::{render_outlook_block, render_weather_block};

/// Extracts the non-boilerplate closing commentary note of a section, if any.
pub(crate) fn section_commentary_note(section: &BriefingSection) -> Option<&str> {
    let trimmed = section.note.trim();
    if trimmed.is_empty()
        || trimmed
            .to_ascii_lowercase()
            .contains("from your saved appointments")
    {
        None
    } else {
        Some(trimmed)
    }
}

/// Renders a warm `--wash` tinted editorial commentary note with a left vertical accent bar,
/// optional `24pt` secretary avatar, and cozy serif/sans text.
pub(crate) fn render_commentary_note_with_avatar(
    key: Option<&str>,
    note: &str,
    accent: Option<Color>,
    avatar: Option<El>,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let mut builder = CommentaryNote::new(note, theme, ui_locale);
    if let Some(k) = key {
        builder = builder.key(k);
    }
    if let Some(c) = accent {
        builder = builder.accent(c);
    }
    if let Some(av) = avatar {
        builder = builder.avatar(av);
    }
    builder.build()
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
    paired: bool,
    wide_weather: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let fallback_w = if is_desktop && !paired { 960.0 } else { 400.0 };
    render_section_blocks_inner(
        section,
        state,
        assets,
        theme,
        is_desktop,
        paired,
        wide_weather,
        fallback_w,
        true,
        reduced_motion,
        lens,
        on_action,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_section_blocks_inner<S: 'static>(
    section: &BriefingSection,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    is_desktop: bool,
    paired: bool,
    wide_weather: bool,
    available_w: f32,
    include_note: bool,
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
                    stack = stack.child(crate::news_cards::render_news_blocks(
                        &scope,
                        &news_blocks,
                        state,
                        theme,
                        is_desktop,
                        paired,
                        available_w,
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
                stack = stack.child(crate::task_cards::render_actions_block(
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
                stack = stack.child(crate::task_cards::render_tasks_block(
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
                stack = stack.child(crate::task_cards::render_flexible_block(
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
                stack = stack.child(crate::event_cards::render_events_block(
                    &block_key,
                    events,
                    section,
                    state.date(),
                    state.edition_kind(),
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                    reduced_motion,
                ));
            }
            BriefingBlock::Agenda(agenda) => {
                stack = stack.child(crate::event_cards::render_agenda_block(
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
                stack = stack.child(crate::event_cards::render_decisions_block(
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
                stack = stack.child(crate::event_cards::render_errands_block(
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
                    &block_key,
                    holdings,
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                    paired,
                    available_w,
                ));
            }
            BriefingBlock::Episodes(eps) => {
                stack = stack.child(crate::event_cards::render_episodes_block(
                    &block_key, eps, state, theme, locale, ui_locale, is_desktop, paired,
                ));
            }
            BriefingBlock::Deals(deals) => {
                stack = stack.child(crate::event_cards::render_deals_block(
                    &block_key, deals, state, theme, locale, ui_locale, is_desktop, paired,
                ));
            }
            BriefingBlock::Celebration(cel) => {
                stack = stack.child(render_celebration_block(
                    &block_key, cel, state, assets, theme, ui_locale,
                ));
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

    // Editorial closing commentary note at the bottom of the section when rendered inline
    // (`view.rs` mounts it separately at the bottom of stretched cards so it pins cleanly).
    if include_note && let Some(trimmed_note) = section_commentary_note(section) {
        let note_key = format!("sec-{scope}-note");
        let av = assets.map(|reg| {
            gm_ui::widgets::PortraitAvatar::new(reg, state.secretary_avatar, 24.0, theme)
                .custom_image(state.custom_avatar_profile.as_ref())
                .ring(theme.line)
                .build()
                .a11y_hidden()
        });
        stack = stack.child(render_commentary_note_with_avatar(
            Some(&note_key),
            trimmed_note,
            None,
            av,
            theme,
            ui_locale,
        ));
    }

    stack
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
// Holdings (markets, indices, closed info with Optional next_trading_day)
// ---------------------------------------------------------------------------

const MIN_MARKET_COL_WIDTH: f32 = 420.0;
const TRUE_MINUS: char = '\u{2212}';

/// Locale-aware gain/loss color: English gains are green, `zh-CN` gains are red, zero uses `ink`.
pub(crate) fn signed_gain_color(val: f64, theme: &Theme, ui_locale: UiLocale) -> Color {
    if val > 0.0001 {
        theme.gain_loss(true, ui_locale)
    } else if val < -0.0001 {
        theme.gain_loss(false, ui_locale)
    } else {
        theme.ink
    }
}

/// Formats a non-negative number with ASCII comma thousands separators and `decimals` fractional digits.
pub(crate) fn format_thousands(abs_val: f64, decimals: usize) -> String {
    let safe = if abs_val.is_finite() {
        abs_val.abs()
    } else {
        0.0
    };
    let raw = format!("{safe:.decimals$}");
    let (int_part, frac_part) = match raw.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (raw.as_str(), None),
    };
    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (idx, ch) in int_part.chars().enumerate() {
        let rem = int_part.len() - idx;
        if idx > 0 && rem.is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    if let Some(frac) = frac_part {
        grouped.push('.');
        grouped.push_str(frac);
    }
    grouped
}

/// Formats a signed currency amount with thousands separators and Unicode true minus (`−`).
pub(crate) fn format_signed_money(val: f64, prefix: &str, decimals: usize) -> String {
    if val > 0.0001 {
        format!("+{prefix}{}", format_thousands(val, decimals))
    } else if val < -0.0001 {
        format!(
            "{TRUE_MINUS}{prefix}{}",
            format_thousands(val.abs(), decimals)
        )
    } else {
        format!("{prefix}{}", format_thousands(0.0, decimals))
    }
}

/// Formats the hero market day-change figure with a direction arrow (`▲`/`▼`) so meaning never
/// depends on color alone; zero omits the arrow.
pub(crate) fn format_day_change_hero(val: f64, prefix: &str) -> String {
    if val > 0.0001 {
        format!("▲ +{prefix}{}", format_thousands(val, 2))
    } else if val < -0.0001 {
        format!("▼ {TRUE_MINUS}{prefix}{}", format_thousands(val.abs(), 2))
    } else {
        format!("{prefix}0.00")
    }
}

/// Formats a signed percentage using true minus (`−`) for losses.
pub(crate) fn format_pct(pct: f64) -> String {
    if pct > 0.0001 {
        format!("+{pct:.2}%")
    } else if pct < -0.0001 {
        format!("{TRUE_MINUS}{:.2}%", pct.abs())
    } else {
        "0.00%".to_string()
    }
}

fn format_shares(shares: f64) -> String {
    if (shares - shares.round()).abs() < 1e-6 {
        format_thousands(shares.round(), 0)
    } else {
        format_thousands(shares, 2)
    }
}

/// Formats an ISO `YYYY-MM-DD` session date into a concise human kicker date (`Fri, Dec 26` /
/// `12月26日`), falling back to the raw string if not ISO-formatted.
fn format_session_date(raw: &str, locale: Locale) -> String {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 3 {
        return trimmed.to_string();
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        parts[0].parse::<i32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return trimmed.to_string();
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return trimmed.to_string();
    }
    if locale == Locale::ZhCn {
        return format!("{m}月{d}日");
    }
    // Sakamoto's algorithm for weekday (0 = Sun .. 6 = Sat).
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y_adj = if m < 3 { y - 1 } else { y };
    let dow = ((y_adj + y_adj / 4 - y_adj / 100 + y_adj / 400 + T[(m - 1) as usize] + d as i32)
        .rem_euclid(7)) as usize;
    let wd = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][dow];
    let mon = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(m - 1) as usize];
    format!("{wd}, {mon} {d}")
}

/// The app's own market and benchmark names in Chinese; anything else is shown as received.
fn localize_market_name(raw: &str, locale: Locale) -> &str {
    let name = raw.trim();
    if locale != Locale::ZhCn {
        return name;
    }
    match name.to_ascii_lowercase().as_str() {
        "a-shares" => "A股",
        "us stocks" => "美股",
        "sse composite" => "上证指数",
        _ => name,
    }
}

fn format_market_kicker(market: &StockMarket, locale: Locale) -> String {
    let label = localize_market_name(&market.label, locale);
    let date = format_session_date(&market.session_date, locale);
    let combined = match (label.is_empty(), date.is_empty()) {
        (false, false) => format!("{label} · {date}"),
        (false, true) => label.to_string(),
        (true, false) => date,
        (true, true) => String::new(),
    };
    if locale == Locale::En {
        combined.to_uppercase()
    } else {
        combined
    }
}

#[allow(clippy::too_many_arguments)]
fn render_holdings_block(
    key_prefix: &str,
    block: &HoldingsBlock,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    paired: bool,
    available_w: f32,
) -> El {
    let market_count = block.markets.len();
    if market_count == 0 {
        return col().key(key_prefix).w_full().min_w(0.0).child(
            text(tr_or(
                locale,
                "No market holdings available.",
                "暂无持仓行情数据。",
            ))
            .font(theme.font_caption())
            .color(theme.muted)
            .wrap(),
        );
    }
    let can_pair_two =
        !paired && market_count >= 2 && available_w >= MIN_MARKET_COL_WIDTH * 2.0 + 20.0;
    let can_triple =
        !paired && market_count >= 3 && available_w >= MIN_MARKET_COL_WIDTH * 3.0 + 40.0;

    if can_triple && market_count == 3 {
        return render_stock_market_band(
            key_prefix,
            0,
            &block.markets,
            theme,
            locale,
            ui_locale,
            is_desktop,
        )
        .key(key_prefix);
    }

    if can_pair_two {
        let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(20.0);
        let mut idx = 0;
        while idx < market_count {
            if idx + 1 < market_count {
                stack = stack.child(render_stock_market_band(
                    key_prefix,
                    idx,
                    &block.markets[idx..idx + 2],
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                ));
                idx += 2;
            } else {
                stack = stack.child(render_stock_market(
                    &format!("{key_prefix}-mkt-{idx}"),
                    &block.markets[idx],
                    theme,
                    locale,
                    ui_locale,
                    is_desktop,
                    false,
                ));
                idx += 1;
            }
        }
        return stack;
    }

    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(16.0);
    for (m_idx, market) in block.markets.iter().enumerate() {
        stack = stack.child(render_stock_market(
            &format!("{key_prefix}-mkt-{m_idx}"),
            market,
            theme,
            locale,
            ui_locale,
            is_desktop,
            false,
        ));
    }
    stack
}

/// Renders 2 or 3 side-by-side markets in two aligned rows (equal-height summaries on top,
/// equal-height holdings containers underneath) so holdings cards always start level even when
/// only one market has an index strip or closed-market notice.
#[allow(clippy::too_many_arguments)]
fn render_stock_market_band(
    key_prefix: &str,
    start_idx: usize,
    markets: &[StockMarket],
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
) -> El {
    let mut summary_row = row()
        .key(format!("{key_prefix}-row-{start_idx}-summaries"))
        .w_full()
        .min_w(0.0)
        .gap(20.0);
    for (offset, market) in markets.iter().enumerate() {
        let m_key = format!("{key_prefix}-mkt-{}", start_idx + offset);
        summary_row = summary_row.child(col().w(0.0).grow(1.0).min_w(0.0).child(
            render_stock_market_summary(&m_key, market, theme, locale, ui_locale, true),
        ));
    }

    let mut band = col()
        .key(format!("{key_prefix}-row-{start_idx}"))
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .child(summary_row);

    if markets.iter().any(|m| !m.holdings.is_empty()) {
        let mut holdings_row = row()
            .key(format!("{key_prefix}-row-{start_idx}-holdings"))
            .w_full()
            .min_w(0.0)
            .gap(20.0);
        for (offset, market) in markets.iter().enumerate() {
            let m_key = format!("{key_prefix}-mkt-{}", start_idx + offset);
            let mut slot = col().w(0.0).grow(1.0).min_w(0.0);
            if let Some(box_el) = render_stock_market_holdings(
                &m_key, market, theme, locale, ui_locale, is_desktop, true,
            ) {
                slot = slot.child(box_el);
            }
            holdings_row = holdings_row.child(slot);
        }
        band = band.child(holdings_row);
    }

    band
}

#[allow(clippy::too_many_arguments)]
fn render_stock_market(
    key: &str,
    market: &StockMarket,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    stretch: bool,
) -> El {
    let mut market_col = col().key(key).w_full().min_w(0.0).gap(12.0);
    if stretch {
        market_col = market_col.grow(1.0);
    }
    market_col = market_col.child(render_stock_market_summary(
        key, market, theme, locale, ui_locale, false,
    ));
    if let Some(holdings_box) =
        render_stock_market_holdings(key, market, theme, locale, ui_locale, is_desktop, stretch)
    {
        market_col = market_col.child(holdings_box);
    }
    market_col
}

#[allow(clippy::too_many_arguments)]
fn render_stock_market_summary(
    key: &str,
    market: &StockMarket,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    stretch: bool,
) -> El {
    // 1. Summary panel (`wash`, radius 14, padding 14 × 18, gap 4)
    let kicker = format_market_kicker(market, locale);
    let change_col = signed_gain_color(market.day_change, theme, ui_locale);
    let hero_val = format_day_change_hero(market.day_change, &market.currency_symbol);
    let hero_pct = format_pct(market.day_change_pct);

    let hero_amount_style = TextStyle {
        size: 24.0,
        line_height: 30.0,
        ..theme.font_body_strong()
    };
    let hero_pct_style = TextStyle {
        size: 16.0,
        weight: 600.0,
        line_height: 22.0,
        ..theme.font_body_strong()
    };

    let day_change_row = row()
        .w_full()
        .flex_wrap()
        .items_end()
        .gap(10.0)
        .child(
            text(&hero_val)
                .key(format!("{key}-day-change"))
                .font(hero_amount_style)
                .color(change_col),
        )
        .child(
            el().pb(2.0).child(
                text(&hero_pct)
                    .key(format!("{key}-day-pct"))
                    .font(hero_pct_style)
                    .color(change_col),
            ),
        );

    let value_str = format!(
        "{} {}{}",
        tr_or(locale, "Value", "市值"),
        market.currency_symbol,
        format_thousands(market.market_value, 0)
    );
    let mut value_line = row().w_full().flex_wrap().items_center().gap(6.0).child(
        text(value_str)
            .font(theme.font_caption())
            .color(theme.muted),
    );
    if let Some(tg) = market.total_gain {
        value_line = value_line
            .child(text("·").font(theme.font_caption()).color(theme.muted))
            .child(
                text(tr_or(locale, "Total", "累计"))
                    .font(theme.font_caption())
                    .color(theme.muted),
            )
            .child(
                text(format_signed_money(tg, &market.currency_symbol, 0))
                    .font(theme.font_caption())
                    .color(signed_gain_color(tg, theme, ui_locale)),
            );
    }

    let mut summary_base = col()
        .key(format!("{key}-summary"))
        .w_full()
        .min_w(0.0)
        .gap(4.0);
    if stretch {
        summary_base = summary_base.grow(1.0);
    }
    let mut summary = match theme.style {
        StyleKind::Soft => summary_base
            .px(18.0)
            .py(14.0)
            .fill(theme.wash)
            .border(1.0, theme.line)
            .radius(14.0),
        StyleKind::Pixel => attach_flat_notched_frame(
            summary_base
                .px(18.0 + theme.pixel_unit)
                .py(14.0 + theme.pixel_unit),
            theme.wash,
            theme.line,
            theme.pixel_unit,
        ),
    };
    if !kicker.is_empty() {
        summary = summary.child(
            text(&kicker)
                .key(format!("{key}-kicker"))
                .font(theme.font_eyebrow(ui_locale))
                .color(theme.muted)
                .wrap(),
        );
    }
    summary = summary.child(day_change_row).child(value_line);

    if let Some(closed) = &market.closed {
        let closed_lbl = if closed.closed_today {
            tr_or(locale, "Closed today", "今日休市")
        } else {
            format!(
                "{} {}",
                tr_or(locale, "Closed", "休市"),
                gm_core::format::format_human_date(&closed.closed_date, locale == Locale::ZhCn)
                    .unwrap_or_else(|| closed.closed_date.clone())
            )
        };
        let mut parts = vec![closed_lbl];
        if let Some(next) = closed.next_trading_day.as_deref().filter(|s| !s.is_empty()) {
            let pretty = gm_core::format::format_human_date(next, locale == Locale::ZhCn)
                .unwrap_or_else(|| next.to_string());
            parts.push(match locale {
                Locale::En => format!("Reopens {pretty}"),
                Locale::ZhCn => format!("{pretty} 恢复交易"),
            });
        }
        summary = summary.child(
            text(parts.join(" · "))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    // Index strip: wrapping row set apart by whitespace, gap 4 × 20
    if !market.indices.is_empty() {
        let mut idx_row = row().w_full().flex_wrap().items_center().gap(4.0);
        for index in &market.indices {
            let pct_str = format_pct(index.change_pct);
            idx_row = idx_row.child(
                row()
                    .items_center()
                    .gap(5.0)
                    .pr(16.0)
                    .child(
                        text(localize_market_name(&index.name, locale))
                            .font(theme.font_caption())
                            .color(theme.muted),
                    )
                    .child(
                        text(pct_str)
                            .font(theme.font_caption())
                            .color(signed_gain_color(index.change, theme, ui_locale)),
                    ),
            );
        }
        summary = summary.child(col().w_full().min_w(0.0).pt(8.0).child(idx_row));
    }

    summary
}

#[allow(clippy::too_many_arguments)]
fn render_stock_market_holdings(
    key: &str,
    market: &StockMarket,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    stretch: bool,
) -> Option<El> {
    if market.holdings.is_empty() {
        return None;
    }
    let mut holdings_col = col()
        .key(format!("{key}-holdings"))
        .w_full()
        .min_w(0.0)
        .gap(8.0);
    if stretch {
        holdings_col = holdings_col.grow(1.0);
    }
    for (h_idx, holding) in market.holdings.iter().enumerate() {
        holdings_col = holdings_col.child(render_stock_holding(
            &format!("{key}-h-{h_idx}"),
            holding,
            theme,
            locale,
            ui_locale,
            is_desktop,
        ));
    }
    Some(holdings_col)
}

fn render_stock_holding(
    key: &str,
    h: &StockHolding,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
) -> El {
    let day_col = signed_gain_color(h.day_change, theme, ui_locale);
    let display_name = if !h.name.trim().is_empty() {
        h.name.trim()
    } else {
        h.code.trim()
    };

    let mut primary_parts: Vec<String> = Vec::new();
    if !h.code.trim().is_empty() && h.code.trim() != display_name {
        primary_parts.push(h.code.trim().to_string());
    }
    let shares_unit = tr_or(locale, "shares", "股");
    primary_parts.push(format!("{} {shares_unit}", format_shares(h.shares)));
    primary_parts.push(format!(
        "{}{}",
        h.currency_symbol,
        format_thousands(h.close, 2)
    ));
    let mut secondary_parts: Vec<String> = Vec::new();
    if let Some(gain_pct) = h.total_gain_pct {
        secondary_parts.push(format!(
            "{} {}",
            tr_or(locale, "Total", "累计"),
            format_pct(gain_pct)
        ));
    }
    if h.no_trading {
        secondary_parts.push(tr_or(locale, "No trading", "停牌"));
    }
    if h.dividend_today > 0.0 {
        secondary_parts.push(format!(
            "{} {}{}",
            tr_or(locale, "Div", "派息"),
            h.currency_symbol,
            format_thousands(h.dividend_today, 2)
        ));
    }
    if h.shares_may_have_changed {
        secondary_parts.push(tr_or(locale, "Check shares", "请核对持股"));
    }

    let mut left_col = col().grow(1.0).min_w(0.0).gap(2.0).child(
        text(display_name)
            .font(theme.font_body_strong())
            .color(theme.ink)
            .wrap(),
    );
    if is_desktop || secondary_parts.is_empty() {
        primary_parts.extend(secondary_parts);
        left_col = left_col.child(
            text(primary_parts.join(" · "))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    } else {
        left_col = left_col
            .child(
                text(primary_parts.join(" · "))
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            )
            .child(
                text(secondary_parts.join(" · "))
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            );
    }

    // Right-aligned column never shrinks; left name truncates/wraps first.
    let right_col = col()
        .items_end()
        .gap(2.0)
        .child(
            text(format_signed_money(h.day_change, &h.currency_symbol, 2))
                .key(format!("{key}-amt"))
                .font(theme.font_body_strong())
                .color(day_col),
        )
        .child(
            text(format_pct(h.day_change_pct))
                .key(format!("{key}-pct"))
                .font(theme.font_caption())
                .color(day_col),
        );

    crate::event_cards::bordered_item_row(key, is_desktop, theme)
        .gap(12.0)
        .child(left_col)
        .child(right_col)
}

// ---------------------------------------------------------------------------
// Episodes, Deals, Celebration, Letter
// ---------------------------------------------------------------------------

fn render_celebration_block(
    key_prefix: &str,
    block: &CelebrationBlock,
    state: &BriefingViewState,
    assets: Option<&AssetRegistry>,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(10.0);
    for (idx, item) in block.items.iter().enumerate() {
        let milestone_num = item
            .headline
            .split_whitespace()
            .find(|w| w.chars().all(|c| c.is_ascii_digit()) && w.len() >= 2);
        let mut text_col = col().w(0.0).grow(1.0).min_w(0.0).gap(3.0).child(
            text(&item.headline)
                .font(theme.font_heading(ui_locale, 17.5))
                .color(theme.ink)
                .wrap(),
        );
        if !item.line.trim().is_empty() {
            text_col = text_col.child(
                text(&item.line)
                    .font(theme.font_body())
                    .color(theme.muted)
                    .wrap(),
            );
        }
        let mut entry = row()
            .key(format!("{key_prefix}-{idx}"))
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(14.0)
            .px(14.0)
            .py(12.0)
            .fill(theme.tint_wash(theme.surface_elevated, theme.warm))
            .border(1.0, theme.warm.alpha(0.35))
            .radius(if theme.is_pixel() { 0.0 } else { 14.0 });
        if let Some(num) = milestone_num {
            entry = entry.child(
                el().shrink_by(0.0)
                    .px(12.0)
                    .py(6.0)
                    .fill(theme.warm.alpha(0.18))
                    .border(1.0, theme.warm.alpha(0.5))
                    .radius(if theme.is_pixel() { 0.0 } else { 12.0 })
                    .center()
                    .child(
                        text(num)
                            .font(theme.font_display(ui_locale, 28.0))
                            .color(theme.tint_ink(theme.warm)),
                    ),
            );
        }
        entry = entry.child(text_col);
        stack = stack.child(entry);
    }

    if !block.wish.trim().is_empty() {
        let wish_line = if !block.signer.trim().is_empty() {
            format!("{} — {}", block.wish, block.signer)
        } else {
            block.wish.clone()
        };
        let av = assets.map(|reg| {
            gm_ui::widgets::PortraitAvatar::new(reg, state.secretary_avatar, 24.0, theme)
                .custom_image(state.custom_avatar_profile.as_ref())
                .ring(theme.line)
                .build()
                .a11y_hidden()
        });
        stack = stack.child(render_commentary_note_with_avatar(
            None,
            &wish_line,
            Some(theme.warm),
            av,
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
    let week_lbl = gm_core::format::format_human_date(&block.week, locale == Locale::ZhCn)
        .unwrap_or_else(|| block.week.clone());
    let heading = match (block.is_previous_week, locale) {
        (true, Locale::En) => format!("Last week's letter · Week of {week_lbl}"),
        (false, Locale::En) => format!("Weekly letter · Week of {week_lbl}"),
        (true, Locale::ZhCn) => format!("上周来信 · {week_lbl}当周"),
        (false, Locale::ZhCn) => format!("每周来信 · {week_lbl}当周"),
    };
    let mut left = col().w(0.0).grow(1.0).min_w(0.0).gap(8.0).child(
        text(&heading)
            .font(theme.font_body_strong())
            .color(theme.ink)
            .wrap(),
    );

    if let Some(counts) = &block.counts {
        let mut pills: Vec<(String, BadgeTone)> = Vec::new();
        if counts.finished > 0 {
            pills.push((
                format!(
                    "{} {}",
                    counts.finished,
                    tr_or(locale, "finished", "项完成")
                ),
                BadgeTone::Success,
            ));
        }
        if counts.habits > 0 {
            let h_lbl = match locale {
                Locale::En => format!(
                    "{} {}",
                    counts.habits,
                    if counts.habits == 1 {
                        "habit"
                    } else {
                        "habits"
                    }
                ),
                Locale::ZhCn => format!("{} 个习惯", counts.habits),
            };
            pills.push((h_lbl, BadgeTone::Accent));
        }
        if counts.ideas > 0 {
            let i_lbl = match locale {
                Locale::En => format!(
                    "{} {}",
                    counts.ideas,
                    if counts.ideas == 1 { "idea" } else { "ideas" }
                ),
                Locale::ZhCn => format!("{} 条想法", counts.ideas),
            };
            pills.push((i_lbl, BadgeTone::Neutral));
        }
        if pills.len() > 1 {
            let mut counts_row = row().w_full().flex_wrap().items_center().gap(6.0);
            for (lbl, tone) in pills {
                counts_row =
                    counts_row.child(Badge::new(&lbl, theme, ui_locale).tone(tone).build());
            }
            left = left.child(counts_row);
        } else if pills.len() == 1 {
            left = left.child(
                text(tr_or(
                    locale,
                    "A warm note on your week from your secretary.",
                    "秘书写给你的一封本周小信。",
                ))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
            );
        }
    }

    let action_el = if block.available {
        let cb = on_action;
        ActionChip::new(
            &format!("{key_prefix}-open"),
            &tr_or(locale, "Read letter", "阅读周报"),
            theme,
            ui_locale,
        )
        .reduced_motion(reduced_motion)
        .build(move |s: &mut S| cb(s, BriefingAction::Navigate(AppRoute::Letters)))
    } else {
        Badge::new(
            &tr_or(locale, "Not ready yet", "尚未生成"),
            theme,
            ui_locale,
        )
        .build()
    };

    row()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(12.0)
        .child(left)
        .child(action_el.shrink_by(0.0))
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
    let trimmed = block.text.trim();
    let display_text = if trimmed == "Tomorrow's weather could not be obtained." {
        "I couldn't fetch tomorrow's weather this time.".to_string()
    } else if let Some(rest) = trimmed.strip_prefix("No saved appointments for ") {
        let clean = match rest.rfind(" (") {
            Some(idx) if rest.ends_with(").") => format!("{}.", &rest[..idx]),
            _ => rest.to_string(),
        };
        format!("Nothing on the calendar for {clean}")
    } else {
        block.text.clone()
    };
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(6.0).child(
        Markdown::new(&display_text)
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
    let inner = row()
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
        );
    match theme.style {
        StyleKind::Soft => col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .padding(10.0)
            .fill(theme.field)
            .border(1.0, theme.line)
            .radius(12.0)
            .child(inner),
        StyleKind::Pixel => attach_flat_notched_frame(
            col()
                .key(key_prefix)
                .w_full()
                .min_w(0.0)
                .padding(10.0 + theme.pixel_unit),
            theme.field,
            theme.line,
            theme.pixel_unit,
        )
        .child(inner),
    }
}

#[cfg(test)]
mod tests {
    use gm_ui::theme::{DayScheme, Locale as UiLocale, NightScheme, StyleKind, Theme};

    use super::{
        format_day_change_hero, format_pct, format_signed_money, format_thousands,
        signed_gain_color,
    };
    use crate::task_cards::text_already_mentions_date;

    #[test]
    fn stocks_formatting_uses_thousands_separators_arrows_and_true_minus() {
        assert_eq!(format_thousands(0.0, 2), "0.00");
        assert_eq!(format_thousands(999.5, 2), "999.50");
        assert_eq!(format_thousands(1284.2, 2), "1,284.20");
        assert_eq!(format_thousands(104860.0, 0), "104,860");
        assert_eq!(format_thousands(1234567.89, 2), "1,234,567.89");

        assert_eq!(format_signed_money(9310.0, "$", 0), "+$9,310");
        assert_eq!(format_signed_money(-118.5, "$", 2), "−$118.50");
        assert_eq!(format_signed_money(0.0, "¥", 2), "¥0.00");

        assert_eq!(format_day_change_hero(1284.2, "$"), "▲ +$1,284.20");
        assert_eq!(format_day_change_hero(-33.6, "$"), "▼ −$33.60");
        assert_eq!(format_day_change_hero(0.0, "£"), "£0.00");

        assert_eq!(format_pct(1.24), "+1.24%");
        assert_eq!(format_pct(-0.51), "−0.51%");
        assert_eq!(format_pct(0.0), "0.00%");
    }

    #[test]
    fn stocks_gain_loss_colors_flip_for_zh_cn_and_use_ink_for_zero() {
        for is_night in [false, true] {
            let t = Theme::resolve(
                StyleKind::Soft,
                DayScheme::MorningSky,
                NightScheme::Starry,
                is_night,
            );
            let en_gain = signed_gain_color(10.0, &t, UiLocale::En);
            let en_loss = signed_gain_color(-10.0, &t, UiLocale::En);
            let zh_gain = signed_gain_color(10.0, &t, UiLocale::Zh);
            let zh_loss = signed_gain_color(-10.0, &t, UiLocale::Zh);
            let zero = signed_gain_color(0.0, &t, UiLocale::En);

            assert_eq!(en_gain, t.gain_loss(true, UiLocale::En));
            assert_eq!(en_loss, t.gain_loss(false, UiLocale::En));
            // zh-CN gains are red (same hue as EN losses) and losses are green (same hue as EN gains)
            assert_eq!(zh_gain, en_loss);
            assert_eq!(zh_loss, en_gain);
            assert!(zh_gain.r > zh_gain.g, "zh-CN gain must be red");
            assert!(en_gain.g > en_gain.r, "English gain must be green");
            assert_eq!(zero, t.ink, "zero change must use theme.ink");
        }
    }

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
