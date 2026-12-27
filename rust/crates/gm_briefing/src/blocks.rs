//! Renderers for all 18 [`BriefingBlock`] variants + forward-compatible [`BriefingBlock::Unknown`].

use gm_core::appearance::{AppRoute, Locale};
use gm_core::briefing::{
    BriefingBlock, BriefingSection, CelebrationBlock, HoldingsBlock, LetterBlock, ListBlock,
    NewsBlock, ParagraphBlock, SourceLink, StockHolding, StockMarket, TableBlock,
};
use gm_ui::assets::AssetRegistry;
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme};
use gm_ui::widgets::{ActionChip, Badge, BadgeTone, SurfaceCard, attach_flat_notched_frame};
use rune::{Color, El, col, el, row, text};
use rune_kit::Markdown;

use crate::state::{
    BriefingAction, BriefingViewState, is_safe_external_url, section_scope_key, tr, tr_or,
};
use crate::weather_chart::{render_outlook_block, render_weather_block};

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
    paired: bool,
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
                    stack = stack.child(crate::news_cards::render_news_blocks(
                        &scope,
                        &news_blocks,
                        state,
                        theme,
                        is_desktop,
                        paired,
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
                    &block_key, holdings, theme, locale, ui_locale,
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
    use crate::task_cards::text_already_mentions_date;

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
