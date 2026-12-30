//! Three lush pastel GoodMorning weather cards — each with its own dedicated mini-chart
//! (`gm_briefing::weather_chart`), matching `assets/readme/weather.png`.
//!
//! Renders [`WeatherBlock`] and [`OutlookBlock`] as GoodMorning's signature 3-column pastel
//! card grid (Temperature sky-blue/apricot, Precipitation pastel-lavender, Air Quality pastel-mint)
//! stacking cleanly to 1 column on narrow phones (`< 760pt`), driven by the user's Account Settings
//! [`TemperatureUnit`] with exact x-scale alignment, dashed past hours, night shading,
//! sunrise/sunset markers, and 3-period daypart footers across both Soft and Pixel chrome styles.

use gm_core::appearance::Locale;
use gm_core::briefing::{OutlookBlock, WeatherBlock, WeatherCard, WeatherHourly, WeatherSource};
use gm_core::format::{
    TemperatureUnit, celsius_to_fahrenheit, compute_weather_y_scale, format_temperature,
    normalize_weather_y,
};
use gm_ui::motion;
use gm_ui::theme::{FAMILY_SANS, Locale as UiLocale, StyleKind, Theme, WeatherTileKind};
use gm_ui::widgets::{Badge, BadgeTone, attach_flat_notched_frame};
use rune::a11y::Action as A11yAction;
use rune::tok::TextStyle;
use rune::{Color, Cursor, El, LineCap, Shape, canvas_with, col, el, row, spacer, text};

use crate::state::{BriefingAction, is_safe_external_url, tr, tr_or};

/// Viewport breakpoint (logical points) where the 3 pastel weather cards stack to 1 column.
pub const WEATHER_GRID_BREAKPOINT: f32 = 920.0;

/// Converts Celsius to the active [`TemperatureUnit`].
pub fn temp_in_unit(temp_c: f64, unit: TemperatureUnit) -> f64 {
    match unit {
        TemperatureUnit::Celsius => temp_c,
        TemperatureUnit::Fahrenheit => celsius_to_fahrenheit(temp_c),
    }
}

/// Converts numeric Celsius degree tokens (e.g. `"20°"`, `"19°C"`, `"low 12°"`) into Fahrenheit
/// when `unit == TemperatureUnit::Fahrenheit`.
pub fn convert_degree_copy(input: &str, unit: TemperatureUnit) -> String {
    if unit == TemperatureUnit::Celsius || !input.contains('°') {
        return input.to_string();
    }
    use std::fmt::Write;
    let mut out = String::with_capacity(input.len() + 8);
    let mut iter = input.char_indices().peekable();
    while let Some((start, ch)) = iter.next() {
        let is_neg = (ch == '-' || ch == '\u{2212}')
            && iter.peek().is_some_and(|&(_, next)| next.is_ascii_digit());
        if is_neg || ch.is_ascii_digit() {
            let mut end = start + ch.len_utf8();
            while let Some(&(idx, next)) = iter.peek() {
                if next.is_ascii_digit() || next == '.' {
                    end = idx + next.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
            if let Some(&(_, '°')) = iter.peek() {
                let after_deg_byte = end + '°'.len_utf8();
                let already_f = input[after_deg_byte..].starts_with('F');
                if !already_f {
                    let raw_num = &input[start..end];
                    let parsed = if is_neg && ch == '\u{2212}' {
                        let abs_str = &raw_num['\u{2212}'.len_utf8()..];
                        abs_str.parse::<f64>().map(|v| -v)
                    } else {
                        raw_num.parse::<f64>()
                    };
                    if let Ok(c_val) = parsed
                        && c_val.is_finite()
                    {
                        let f_val = celsius_to_fahrenheit(c_val).round_ties_even() as i32;
                        let _ = write!(out, "{f_val}°");
                        iter.next(); // consume '°'
                        if let Some(&(_, 'C')) = iter.peek() {
                            out.push('F');
                            iter.next();
                        }
                        continue;
                    }
                }
            }
            out.push_str(&input[start..end]);
        } else {
            out.push(ch);
        }
    }
    out
}

/// Resolves the US AQI 6-band color index (`0..=5`) for `theme.weather_tiles.aqi_bands`.
fn aqi_band_index(aqi: f64) -> usize {
    if aqi <= 50.0 {
        0
    } else if aqi <= 100.0 {
        1
    } else if aqi <= 150.0 {
        2
    } else if aqi <= 200.0 {
        3
    } else if aqi <= 300.0 {
        4
    } else {
        5
    }
}

/// Formats an hour label like `"12:00"` -> `"12"`, preserving non-`:00` times.
fn compact_hour_label(time: &str) -> String {
    if let Some(hh) = time.strip_suffix(":00") {
        let trimmed = hh.trim_start_matches('0');
        if trimmed.is_empty() {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        time.to_string()
    }
}

/// Renders ONLY genuine stale/out-of-date warnings (never routine `Forecast 07:05 · AQI 07:00`).
fn render_weather_stale_warning(
    hourly: Option<&WeatherHourly>,
    theme: &Theme,
    locale: Locale,
) -> Option<El> {
    let h = hourly?;
    let mut warnings = Vec::new();
    if h.as_of.forecast.as_ref().is_some_and(|fc| fc.stale) {
        warnings.push(tr_or(
            locale,
            "Forecast may be out of date",
            "天气预报可能已过期",
        ));
    }
    if h.as_of.air.as_ref().is_some_and(|air| air.stale) {
        warnings.push(tr_or(
            locale,
            "Air quality may be out of date",
            "空气质量数据可能已过期",
        ));
    }
    if warnings.is_empty() {
        return None;
    }

    Some(
        text(warnings.join(" · "))
            .font(theme.font_caption())
            .color(theme.warning)
            .w_full()
            .min_w(0.0)
            .wrap(),
    )
}

/// Renders a nested weather warning/alert callout on `wash` (level 2c) with a 3.5pt warning bar
/// so it never repeats its parent `SurfaceCard`'s `surface` fill.
fn render_weather_alert_callout(
    badge_label: &str,
    message: &str,
    theme: &Theme,
    ui_locale: UiLocale,
) -> El {
    let body = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(8.0)
        .child(
            Badge::new(badge_label, theme, ui_locale)
                .tone(BadgeTone::Warning)
                .build(),
        )
        .child(
            text(message)
                .font(theme.font_body_strong())
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    match theme.style {
        StyleKind::Soft => col()
            .w_full()
            .min_w(0.0)
            .pl(15.0)
            .pr(12.0)
            .py(10.0)
            .fill(theme.wash)
            .border(1.0, theme.line)
            .radius(12.0)
            .clip_rounded(12.0)
            .child(
                el().a11y_hidden()
                    .pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(3.5)
                    .fill(theme.warning),
            )
            .child(body),
        StyleKind::Pixel => attach_flat_notched_frame(
            col()
                .w_full()
                .min_w(0.0)
                .pl(15.0 + theme.pixel_unit)
                .pr(12.0 + theme.pixel_unit)
                .py(10.0 + theme.pixel_unit),
            theme.wash,
            theme.line,
            theme.pixel_unit,
        )
        .child(
            el().a11y_hidden()
                .pin(
                    Some(theme.pixel_unit),
                    Some(theme.pixel_unit),
                    None,
                    Some(theme.pixel_unit),
                )
                .w(3.5)
                .fill(theme.warning),
        )
        .child(body),
    }
}

/// Renders a Morning [`WeatherBlock`] as GoodMorning's 3 lush pastel weather cards, each with its
/// own dedicated hourly mini-chart, plus deduplicated extreme warning banner.
#[allow(clippy::too_many_arguments)]
pub fn render_weather_block<S: 'static>(
    key_prefix: &str,
    block: &WeatherBlock,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    wide_grid: bool,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);

    let warning_banner_text = block
        .warning
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Extreme weather warning banner cleanly above the 3 pastel cards (deduplicated from card list)
    if let Some(warning) = warning_banner_text {
        stack = stack.child(render_weather_alert_callout(
            &tr_or(locale, "Warning", "预警"),
            warning,
            theme,
            ui_locale,
        ));
    }

    // Filter redundant warning card when already shown in the top alert banner
    let visible_cards: Vec<&WeatherCard> = block
        .cards
        .iter()
        .filter(|card| !(card.kind == "warning" && warning_banner_text.is_some()))
        .collect();

    // Only show top "Wear" advice when not already repeated inside a summary card's detail
    let wear_trimmed = block.wear.trim();
    let wear_duplicated = !wear_trimmed.is_empty()
        && visible_cards.iter().any(|c| {
            let det = c.detail.trim();
            if det.is_empty() {
                return false;
            }
            if det.contains(wear_trimmed) || wear_trimmed.contains(det) {
                return true;
            }
            let d_low = det.to_ascii_lowercase();
            let w_low = wear_trimmed.to_ascii_lowercase();
            ["layers", "jacket", "coat", "sweater", "umbrella", "外套", "夹克", "叠穿", "带伞", "雨伞"]
                .iter()
                .any(|kw| d_low.contains(kw) && w_low.contains(kw))
        });
    if !wear_trimmed.is_empty() && !wear_duplicated {
        let wear_row = row()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(8.0)
            .child(
                Badge::new(&tr_or(locale, "Wear", "穿衣"), theme, ui_locale)
                    .tone(BadgeTone::Accent)
                    .build(),
            )
            .child(
                text(wear_trimmed)
                    .font(theme.font_body())
                    .color(theme.ink)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
        let wear_box = match theme.style {
            StyleKind::Soft => el()
                .w_full()
                .min_w(0.0)
                .px(12.0)
                .py(9.0)
                .fill(theme.wash)
                .radius(10.0)
                .child(wear_row),
            StyleKind::Pixel => attach_flat_notched_frame(
                el().w_full()
                    .min_w(0.0)
                    .px(12.0 + theme.pixel_unit)
                    .py(9.0 + theme.pixel_unit),
                theme.wash,
                theme.line,
                theme.pixel_unit,
            )
            .child(wear_row),
        };
        stack = stack.child(wear_box);
    }

    // Optional genuine stale warning (only when forecast or air data is stale)
    if let Some(warn) = render_weather_stale_warning(block.hourly.as_ref(), theme, locale) {
        stack = stack.child(warn);
    }

    // 3-column pastel weather card grid (>= 920pt) or phone combined Temp+Precip chart + AQI (< 920pt)
    if !visible_cards.is_empty() {
        let has_hourly = block.hourly.as_ref().is_some_and(|h| !h.points.is_empty());
        let temp_card = visible_cards.iter().copied().find(|c| c.kind == "temperature");
        if !wide_grid && has_hourly && let (Some(h), Some(tc)) = (block.hourly.as_ref(), temp_card) {
            let precip_card = visible_cards
                .iter()
                .copied()
                .find(|c| c.kind == "precipitation");
            let tile_kind = resolve_card_tile_kind(tc, block.tone.as_deref());
            let mut list = col().w_full().min_w(0.0).gap(12.0);
            list = list.child(render_combined_temp_precip_card(
                &format!("{key_prefix}-combined"),
                tc,
                precip_card,
                tile_kind,
                h,
                false,
                unit,
                theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
            for (idx, card) in visible_cards.iter().enumerate() {
                if card.kind == "temperature" || card.kind == "precipitation" {
                    continue;
                }
                let card_tile = resolve_card_tile_kind(card, block.tone.as_deref());
                let chart_kind = (card.kind == "air").then_some(MiniChartKind::AirQuality);
                list = list.child(render_pastel_weather_card(
                    &format!("{key_prefix}-card-{idx}"),
                    card,
                    card_tile,
                    chart_kind,
                    block.hourly.as_ref(),
                    false,
                    unit,
                    theme,
                    locale,
                    ui_locale,
                    false,
                    reduced_motion,
                    on_action.clone(),
                ));
            }
            stack = stack.child(list);
        } else {
            let cols = visible_cards.len().clamp(1, 3);
            let mut grid = if wide_grid {
                el().w_full().min_w(0.0).equal_columns(cols).gap(16.0)
            } else {
                col().w_full().min_w(0.0).gap(12.0)
            };
            for (idx, card) in visible_cards.iter().enumerate() {
                let tile_kind = resolve_card_tile_kind(card, block.tone.as_deref());
                let chart_kind = match card.kind.as_str() {
                    "temperature" => Some(MiniChartKind::Temperature),
                    "precipitation" => Some(MiniChartKind::Precipitation),
                    "air" => Some(MiniChartKind::AirQuality),
                    _ => None,
                };
                grid = grid.child(render_pastel_weather_card(
                    &format!("{key_prefix}-card-{idx}"),
                    card,
                    tile_kind,
                    chart_kind,
                    block.hourly.as_ref(),
                    false,
                    unit,
                    theme,
                    locale,
                    ui_locale,
                    wide_grid,
                    reduced_motion,
                    on_action.clone(),
                ));
            }
            stack = stack.child(grid);
        }
    }

    stack
}

/// Renders an Evening [`OutlookBlock`] styled with the exact same 3 lush pastel weather mini-cards
/// (Temperature, Precipitation, Air Quality) and alert banner.
#[allow(clippy::too_many_arguments)]
pub fn render_outlook_block<S: 'static>(
    key_prefix: &str,
    block: &OutlookBlock,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    wide_grid: bool,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(10.0);

    // Optional extreme alert banner above the 3 pastel cards
    if !block.alert_text.trim().is_empty() {
        stack = stack.child(render_weather_alert_callout(
            &tr_or(locale, "Alert", "提醒"),
            &block.alert_text,
            theme,
            ui_locale,
        ));
    }

    // Optional genuine stale warning (only when forecast or air data is stale)
    if let Some(warn) = render_weather_stale_warning(block.hourly.as_ref(), theme, locale) {
        stack = stack.child(warn);
    }

    let forecast_src = block
        .hourly
        .as_ref()
        .and_then(|h| h.links.get("forecast"))
        .map(|url| WeatherSource {
            name: "Open-Meteo".to_string(),
            url: url.clone(),
            as_of: block
                .hourly
                .as_ref()
                .and_then(|h| h.as_of.forecast.as_ref())
                .map(|e| e.time.clone()),
            stale: block
                .hourly
                .as_ref()
                .and_then(|h| h.as_of.forecast.as_ref())
                .is_some_and(|e| e.stale),
        });
    let air_src = block
        .hourly
        .as_ref()
        .and_then(|h| h.links.get("air"))
        .map(|url| WeatherSource {
            name: "WAQI".to_string(),
            url: url.clone(),
            as_of: block
                .hourly
                .as_ref()
                .and_then(|h| h.as_of.air.as_ref())
                .map(|e| e.time.clone()),
            stale: block
                .hourly
                .as_ref()
                .and_then(|h| h.as_of.air.as_ref())
                .is_some_and(|e| e.stale),
        });

    let temp_card = build_outlook_temp_card(block, unit, locale, forecast_src.clone());

    let bring_detail: String = block
        .bring
        .iter()
        .map(|b| match &b.time {
            Some(t) if !t.is_empty() => format!("{} ({t})", b.text),
            _ => b.text.clone(),
        })
        .collect::<Vec<_>>()
        .join(" · ");

    let mut cards: Vec<(WeatherCard, WeatherTileKind, MiniChartKind)> = vec![(
        temp_card,
        if block.tone.eq_ignore_ascii_case("warm") {
            WeatherTileKind::Warm
        } else {
            WeatherTileKind::Cool
        },
        MiniChartKind::Temperature,
    )];

    if let Some(rain) = &block.rain_summary {
        cards.push((
            WeatherCard {
                kind: "precipitation".to_string(),
                label: tr_or(locale, "Precipitation", "降水"),
                icon: "rain".to_string(),
                style: "precipitation".to_string(),
                value: Some(rain.value.clone()),
                sub: (!rain.sub.trim().is_empty()).then(|| rain.sub.clone()),
                raw_value: None,
                detail: bring_detail.clone(),
                aqi_level: None,
                aqi_label: None,
                aqi_now: None,
                source: forecast_src,
            },
            WeatherTileKind::Precipitation,
            MiniChartKind::Precipitation,
        ));
    }

    if let Some(air) = &block.air_summary {
        let air_detail = if air.aqi_level == 0 {
            tr_or(
                locale,
                "A comfortable day for time outdoors.",
                "空气清新，适合户外活动。",
            )
        } else {
            tr_or(
                locale,
                "Check air quality before long outdoor exercise.",
                "长时间户外活动前请留意空气质量。",
            )
        };
        cards.push((
            WeatherCard {
                kind: "air".to_string(),
                label: "AQI".to_string(),
                icon: "leaf".to_string(),
                style: "air".to_string(),
                value: Some(air.value.clone()),
                sub: (!air.sub.trim().is_empty()).then(|| air.sub.clone()),
                raw_value: None,
                detail: air_detail,
                aqi_level: Some(air.aqi_level),
                aqi_label: Some(air.aqi_label.clone()),
                aqi_now: None,
                source: air_src,
            },
            WeatherTileKind::Air,
            MiniChartKind::AirQuality,
        ));
    }

    let has_hourly = block.hourly.as_ref().is_some_and(|h| !h.points.is_empty());
    if !wide_grid && has_hourly && let Some(h) = block.hourly.as_ref() {
        let (tc, tile_kind, _) = &cards[0];
        let precip_card = cards
            .iter()
            .find(|(c, _, _)| c.kind == "precipitation")
            .map(|(c, _, _)| c);
        let mut list = col().w_full().min_w(0.0).gap(12.0);
        list = list.child(render_combined_temp_precip_card(
            &format!("{key_prefix}-outlook-combined"),
            tc,
            precip_card,
            *tile_kind,
            h,
            true,
            unit,
            theme,
            locale,
            ui_locale,
            reduced_motion,
            on_action.clone(),
        ));
        for (idx, (card, card_tile, chart_kind)) in cards.iter().enumerate() {
            if card.kind == "temperature" || card.kind == "precipitation" {
                continue;
            }
            list = list.child(render_pastel_weather_card(
                &format!("{key_prefix}-outlook-card-{idx}"),
                card,
                *card_tile,
                Some(*chart_kind),
                block.hourly.as_ref(),
                true,
                unit,
                theme,
                locale,
                ui_locale,
                false,
                reduced_motion,
                on_action.clone(),
            ));
        }
        stack = stack.child(list);
    } else {
        let cols = cards.len().clamp(1, 3);
        let mut grid = if wide_grid {
            el().w_full().min_w(0.0).equal_columns(cols).gap(16.0)
        } else {
            col().w_full().min_w(0.0).gap(12.0)
        };
        for (idx, (card, tile_kind, chart_kind)) in cards.iter().enumerate() {
            grid = grid.child(render_pastel_weather_card(
                &format!("{key_prefix}-outlook-card-{idx}"),
                card,
                *tile_kind,
                Some(*chart_kind),
                block.hourly.as_ref(),
                true,
                unit,
                theme,
                locale,
                ui_locale,
                wide_grid,
                reduced_motion,
                on_action.clone(),
            ));
        }
        stack = stack.child(grid);
    }
    stack
}

// ---------------------------------------------------------------------------
// Individual Pastel Weather Card + Dedicated Mini-Chart
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MiniChartKind {
    Temperature,
    Precipitation,
    AirQuality,
}

fn resolve_card_tile_kind(card: &WeatherCard, block_tone: Option<&str>) -> WeatherTileKind {
    match card.kind.as_str() {
        "precipitation" => WeatherTileKind::Precipitation,
        "air" => WeatherTileKind::Air,
        "temperature" => {
            if card.style.contains("warm") {
                WeatherTileKind::Warm
            } else if card.style.contains("cool") {
                WeatherTileKind::Cool
            } else if block_tone.is_some_and(|t| t.eq_ignore_ascii_case("warm")) {
                WeatherTileKind::Warm
            } else {
                WeatherTileKind::Cool
            }
        }
        _ => WeatherTileKind::Warm,
    }
}

/// Drawn vector mini-icon matching `assets/readme/weather.png`:
/// thermometer (Temperature), cloud+raindrops (Precipitation), leaf (AQI).
fn weather_card_icon(kind: &str, color: Color) -> El {
    let kind_owned = kind.to_string();
    canvas_with(move |_, _| {
        let mut s = Shape::with_capacity(10).view_box(24.0, 24.0);
        match kind_owned.as_str() {
            "temperature" => {
                // Thermometer outline + warm mercury bulb
                s = s
                    .stroke_svg(
                        "M14 14.76V5a2 2 0 1 0-4 0v9.76a4 4 0 1 0 4 0Z",
                        1.8,
                        LineCap::Round,
                        color,
                    )
                    .rounded_rect([10.3, 15.8, 3.4, 3.4], 1.7, color)
                    .segment([12.0, 10.5], [12.0, 16.5], 1.6, LineCap::Round, color);
            }
            "precipitation" => {
                // Cloud + 3 gentle rain drops
                s = s
                    .stroke_svg(
                        "M7 15h10a4 4 0 0 0 .5-7.97A5.5 5.5 0 0 0 6.8 8.3 3.5 3.5 0 0 0 7 15Z",
                        1.8,
                        LineCap::Round,
                        color,
                    )
                    .segment([8.5, 18.0], [7.5, 20.5], 1.6, LineCap::Round, color)
                    .segment([12.0, 18.0], [11.0, 21.0], 1.6, LineCap::Round, color)
                    .segment([15.5, 18.0], [14.5, 20.5], 1.6, LineCap::Round, color);
            }
            "air" => {
                // Leaf with central vein
                s = s
                    .stroke_svg(
                        "M5 19C5 11 10 5 19 5c0 9-6 14-14 14Z",
                        1.8,
                        LineCap::Round,
                        color,
                    )
                    .stroke_svg("M5 19L14 10", 1.6, LineCap::Round, color);
            }
            _ => {
                s = s.rounded_rect([6.0, 6.0, 12.0, 12.0], 6.0, color);
            }
        }
        s
    })
    .a11y_hidden()
    .size(18.0, 18.0)
}

/// Formats weather sub-headlines naturally (`High · low 12°`, `Then rain likely · up to 70%`,
/// `AQI 22–35 through the day`) with temperature unit conversion and localization.
fn format_weather_sub(kind: &str, raw: &str, unit: TemperatureUnit, locale: Locale) -> String {
    let base = if kind == "temperature" {
        convert_degree_copy(raw, unit)
    } else if kind == "precipitation" {
        let localized = localize_weather_ui_token(raw, locale);
        localized
            .replace("Up to 0% chance of rain", "0% chance of rain")
            .replace("up to 0% chance of rain", "0% chance of rain")
            .replace("Up to 0% chance of snow", "0% chance of snow")
            .replace("up to 0% chance of snow", "0% chance of snow")
            .replace("最高降水概率 0%", "降水概率 0%")
    } else {
        localize_weather_ui_token(raw, locale)
    };
    base.trim().to_string()
}

fn format_outlook_celsius_token(temp_c: f64, unit: TemperatureUnit) -> String {
    if !temp_c.is_finite() {
        return format_temperature(temp_c, unit);
    }
    let clean = if temp_c == 0.0 { 0.0 } else { temp_c };
    match unit {
        TemperatureUnit::Celsius => format!("{}°", clean.round_ties_even() as i32),
        TemperatureUnit::Fahrenheit => format!("{clean}°"),
    }
}

fn build_outlook_temp_card(
    block: &OutlookBlock,
    unit: TemperatureUnit,
    locale: Locale,
    forecast_src: Option<WeatherSource>,
) -> WeatherCard {
    let high_token = format_outlook_celsius_token(block.high_c, unit);
    let low_token = format_outlook_celsius_token(block.low_c, unit);
    let temp_sub = format!(
        "{} · {} {low_token}",
        tr_or(locale, "High", "最高"),
        tr_or(locale, "low", "最低")
    );
    let mut temp_detail_parts = Vec::new();
    if !block.sky_text.trim().is_empty() {
        temp_detail_parts.push(block.sky_text.trim().to_string());
    }
    if !block.compare_text.trim().is_empty() {
        temp_detail_parts.push(block.compare_text.trim().to_string());
    }
    WeatherCard {
        kind: "temperature".to_string(),
        label: tr_or(locale, "Temperature", "气温"),
        icon: "thermometer".to_string(),
        style: if block.tone.eq_ignore_ascii_case("warm") {
            "temperature warm".to_string()
        } else {
            "temperature cool".to_string()
        },
        value: Some(high_token),
        sub: Some(temp_sub),
        raw_value: None,
        detail: temp_detail_parts.join(" · "),
        aqi_level: None,
        aqi_label: None,
        aqi_now: None,
        source: forecast_src,
    }
}

fn parse_single_celsius_temp(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.ends_with('F') {
        return None;
    }
    let without_c = trimmed.strip_suffix('C').unwrap_or(trimmed);
    let num = without_c.strip_suffix('°')?;
    let digits = num
        .strip_prefix('-')
        .or_else(|| num.strip_prefix('\u{2212}'))
        .unwrap_or(num);
    let mut seen_dot = false;
    let mut int_digits = 0usize;
    let mut frac_digits = 0usize;
    for ch in digits.chars() {
        if ch.is_ascii_digit() {
            if seen_dot {
                frac_digits += 1;
            } else {
                int_digits += 1;
            }
        } else if ch == '.' && !seen_dot {
            seen_dot = true;
        } else {
            return None;
        }
    }
    if int_digits == 0 || (seen_dot && frac_digits == 0) {
        return None;
    }
    Some(num)
}

/// Joins a high (`18°`) and the low named in a known high/low subtitle (`Today's high · low 11°`,
/// `High · low 11°`, `今日最高 · 最低 11°`, `最高 · 最低 11°`) into `18° / 11°`.
fn high_low_range(value: &str, sub: &str, unit: TemperatureUnit) -> Option<String> {
    let high_num = parse_single_celsius_temp(value)?;
    let trimmed_sub = sub.trim();
    let rest = ["今日最高 · 最低 ", "最高 · 最低 "]
        .into_iter()
        .find_map(|prefix| trimmed_sub.strip_prefix(prefix))
        .or_else(|| {
            ["today's high · low ", "high · low "]
                .into_iter()
                .find_map(|prefix| {
                    let (head, tail) = trimmed_sub.split_at_checked(prefix.len())?;
                    head.eq_ignore_ascii_case(prefix).then_some(tail)
                })
        })?;
    let low_num = parse_single_celsius_temp(rest)?;
    Some(convert_degree_copy(
        &format!("{high_num}° / {low_num}°"),
        unit,
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_pastel_weather_card<S: 'static>(
    key: &str,
    card: &WeatherCard,
    tile_kind: WeatherTileKind,
    chart_kind: Option<MiniChartKind>,
    hourly: Option<&WeatherHourly>,
    is_tomorrow: bool,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    wide_grid: bool,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let (tile_bg, accent) = theme.weather_tiles.pair(tile_kind);
    let is_temp = card.kind == "temperature";
    let safe_source = card
        .source
        .as_ref()
        .filter(|s| is_safe_external_url(&s.url));

    let mut body = col()
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .gap(if wide_grid { 10.0 } else { 8.0 });

    // 1. Quiet top row: drawn vector icon + localized label (+ subtle ↗ when card links to source)
    let canonical_label = match card.kind.as_str() {
        "temperature" => tr_or(locale, "Temperature", "气温"),
        "precipitation" => tr_or(locale, "Precipitation", "降水"),
        "air" => tr_or(locale, "Air quality", "空气质量"),
        _ => tr(locale, &card.label),
    };
    let mut top = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(weather_card_icon(&card.kind, accent))
        .child(
            text(&canonical_label)
                .font(theme.font_eyebrow(ui_locale))
                .color(accent)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    if safe_source.is_some() {
        top = top.child(
            text("↗")
                .key(format!("{key}-ext"))
                .font(theme.font_caption())
                .color(accent.alpha(0.75))
                .a11y_hidden(),
        );
    }
    body = body.child(top);

    // 2. Hero metric on its own prominent line (`18°`, `Dry until 15:00`, `Good`), with the
    //    subtitle stacked cleanly right underneath — matching `assets/readme/weather.png`.
    let temp_range = is_temp
        .then(|| high_low_range(card.value.as_deref()?, card.sub.as_deref()?, unit))
        .flatten();
    let mut headline_col = col()
        .w_full()
        .min_w(0.0)
        .gap(if wide_grid { 3.0 } else { 4.0 });
    let display_val = card.value.as_ref().map(|val| {
        if let Some(range) = &temp_range {
            range.clone()
        } else if is_temp {
            convert_degree_copy(val, unit)
        } else {
            localize_weather_ui_token(val, locale)
        }
    });
    if let Some(val_txt) = &display_val {
        // One size across all three cards keeps their headlines, copy and charts on shared lines.
        let display_sz = if wide_grid { 32.0 } else { 29.0 };
        headline_col = headline_col.child(
            text(val_txt)
                .key(format!("{key}-val"))
                .font(theme.font_display(ui_locale, display_sz))
                .color(theme.ink)
                .wrap(),
        );
    }
    let has_past_temps = hourly
        .is_some_and(|h| h.points.iter().any(|p| p.past));
    let display_sub = card
        .sub
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|sub| {
            if temp_range.is_some() {
                if has_past_temps {
                    tr_or(locale, "High / low ahead", "接下来最高 / 最低")
                } else {
                    tr_or(locale, "High / low", "最高 / 最低")
                }
            } else {
                format_weather_sub(&card.kind, sub, unit, locale)
            }
        });
    if let Some(sub_txt) = &display_sub {
        let sub_font =
            TextStyle::new(if wide_grid { 15.0 } else { 14.5 }, 500.0).family(FAMILY_SANS);
        headline_col = headline_col.child(text(sub_txt).font(sub_font).color(theme.muted).wrap());
    }
    body = body.child(headline_col);

    // 3. Readable advice copy (`15pt` on desktop, `14pt` on phone)
    if !card.detail.trim().is_empty() {
        let detail_font =
            TextStyle::new(if wide_grid { 15.0 } else { 14.0 }, 400.0).family(FAMILY_SANS);
        body = body.child(text(&card.detail).font(detail_font).color(theme.ink).wrap());
    }

    if wide_grid {
        body = body.child(spacer());
    }

    // 4. Crisp dedicated hourly mini-chart with clear hourly labels + daypart footers
    if let (Some(h), Some(ck)) = (hourly, chart_kind)
        && !h.points.is_empty()
    {
        let mini = match ck {
            MiniChartKind::Temperature => render_temp_mini_chart(
                &format!("{key}-chart"),
                h,
                is_tomorrow,
                unit,
                accent,
                theme,
                locale,
                wide_grid,
            ),
            MiniChartKind::Precipitation => render_precip_mini_chart(
                &format!("{key}-chart"),
                h,
                is_tomorrow,
                accent,
                theme,
                locale,
                wide_grid,
            ),
            MiniChartKind::AirQuality => render_aqi_mini_chart(
                &format!("{key}-chart"),
                card,
                h,
                is_tomorrow,
                accent,
                theme,
                locale,
                wide_grid,
            ),
        };
        let chart_bay = col().w_full().min_w(0.0).pt(6.0).child(mini);
        body = body.child(chart_bay);
    }

    let pad = if wide_grid { 22.0 } else { 16.0 };
    let mut tile = match theme.style {
        StyleKind::Soft => col()
            .key(key)
            .w_full()
            .min_w(0.0)
            .padding(pad)
            .fill(tile_bg)
            .border(1.0, theme.line.alpha(0.85))
            .radius(14.0)
            .child(body),
        StyleKind::Pixel => col()
            .key(key)
            .w_full()
            .min_w(0.0)
            .padding(pad)
            .fill(tile_bg)
            .border(theme.pixel_unit, theme.line)
            .child(
                col()
                    .key("card-body")
                    .w_full()
                    .min_w(0.0)
                    .grow(1.0)
                    .child(body),
            ),
    };
    if let Some(src) = safe_source {
        let src_name = src.name.trim();
        let mut a11y_parts: Vec<&str> = vec![canonical_label.as_str()];
        if let Some(v) = display_val.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            a11y_parts.push(v);
        }
        if let Some(s) = display_sub.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            a11y_parts.push(s);
        }
        let detail_trimmed = card.detail.trim();
        if !detail_trimmed.is_empty() {
            a11y_parts.push(detail_trimmed);
        }
        let summary = a11y_parts.join(", ");
        let a11y_label = if !src_name.is_empty() {
            format!("{summary} ({src_name})")
        } else {
            format!(
                "{summary} — {}",
                tr_or(locale, "Open source", "打开来源")
            )
        };
        let url_p = src.url.clone();
        let url_a = src.url.clone();
        let cb_p = on_action.clone();
        let cb_a = on_action;
        tile = tile
            .role("button")
            .label(a11y_label)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .focus_ring(2.0, 2.0, theme.focus_ring)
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
            });
        if !reduced_motion {
            tile = tile
                .hover_scale(1.012)
                .hover_brightness(1.015)
                .hover_border(accent.alpha(0.55))
                .hover_motion(motion::SNAP, motion::SNAP);
        } else {
            tile = tile
                .instant_changes()
                .hover_motion(motion::INSTANT_TWEEN, motion::INSTANT_TWEEN);
        }
    } else if reduced_motion {
        tile = tile.instant_changes();
    }
    tile
}

/// Picks non-overlapping evenly spaced hourly tick indices, prioritizing peak/low values.
/// Uses a wider fractional gap on 3-column desktop cards (`wide_grid`, ~220–240pt plot width)
/// so adjacent `44pt` tick labels never collide.
fn pick_hourly_label_indices(n: usize, priority: &[usize], wide_grid: bool) -> Vec<usize> {
    let mut chosen: Vec<usize> = Vec::new();
    let min_gap_frac = if wide_grid { 0.22_f32 } else { 0.18_f32 };
    for &idx in priority {
        if idx < n {
            let frac = (idx as f32 + 0.5) / n as f32;
            if chosen
                .iter()
                .all(|&c| ((c as f32 + 0.5) / n as f32 - frac).abs() >= min_gap_frac)
            {
                chosen.push(idx);
            }
        }
    }
    for idx in (0..n).step_by(3) {
        let frac = (idx as f32 + 0.5) / n as f32;
        if chosen
            .iter()
            .all(|&c| ((c as f32 + 0.5) / n as f32 - frac).abs() >= min_gap_frac)
        {
            chosen.push(idx);
        }
    }
    chosen.sort_unstable();
    chosen
}

/// Renders the `This morning · This afternoon · This evening` daypart footer row under each
/// weather chart (matching `assets/readme/weather.png`), or `Morning · Afternoon · Evening` under
/// tomorrow's outlook. Stacked cards use a slightly smaller size so all three fit at 360pt.
fn render_daypart_periods_row(
    key_prefix: &str,
    hourly: &WeatherHourly,
    is_tomorrow: bool,
    theme: &Theme,
    locale: Locale,
    wide_grid: bool,
) -> Option<El> {
    if hourly.periods.is_empty() {
        return None;
    }
    let mut label_font = theme.font_meta();
    if !wide_grid {
        label_font.size = 11.5;
    }
    let count = hourly.periods.len().min(3);
    let mut strip = el()
        .key(format!("{key_prefix}-periods"))
        .w_full()
        .min_w(0.0)
        .pt(4.0)
        .equal_columns(count);
    for (idx, raw) in hourly.periods.iter().take(count).enumerate() {
        let label = daypart_label(raw, is_tomorrow || !wide_grid, locale);
        let mut cell = el()
            .key(format!("{key_prefix}-per-{idx}"))
            .w_full()
            .min_w(0.0)
            .px(if wide_grid { 4.0 } else { 1.0 })
            .center();
        if idx > 0 {
            cell = cell.border_sides([0.0, 0.0, 0.0, 1.0], theme.line.alpha(0.8));
        }
        cell = cell.child(
            text(&label)
                .shrink()
                .min_w(0.0)
                .font(label_font)
                .color(theme.muted)
                .wrap(),
        );
        strip = strip.child(cell);
    }
    Some(strip)
}

/// Daypart label under a weather chart. Tomorrow's outlook never says "This morning".
fn daypart_label(raw: &str, is_tomorrow: bool, locale: Locale) -> String {
    if is_tomorrow {
        compact_daypart_token(raw, locale)
    } else {
        localize_weather_ui_token(raw, locale)
    }
}

fn compact_daypart_token(raw: &str, locale: Locale) -> String {
    let trimmed = raw.trim();
    match (trimmed, locale) {
        ("今天上午" | "This morning" | "明天上午" | "Tomorrow morning" | "Morning", Locale::En) => {
            "Morning".to_string()
        }
        (
            "今天上午" | "This morning" | "明天上午" | "Tomorrow morning" | "Morning" | "上午",
            Locale::ZhCn,
        ) => "上午".to_string(),
        (
            "今天下午" | "This afternoon" | "明天下午" | "Tomorrow afternoon" | "Afternoon",
            Locale::En,
        ) => "Afternoon".to_string(),
        (
            "今天下午" | "This afternoon" | "明天下午" | "Tomorrow afternoon" | "Afternoon"
            | "下午",
            Locale::ZhCn,
        ) => "下午".to_string(),
        ("今天傍晚" | "This evening" | "明天傍晚" | "Tomorrow evening" | "Evening", Locale::En) => {
            "Evening".to_string()
        }
        (
            "今天傍晚" | "This evening" | "明天傍晚" | "Tomorrow evening" | "Evening" | "晚上",
            Locale::ZhCn,
        ) => "晚上".to_string(),
        _ => localize_weather_ui_token(trimmed, locale),
    }
}

// ---------------------------------------------------------------------------
// Dedicated Mini-Chart 1: Hourly Temperature Curve
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_temp_mini_chart(
    key_prefix: &str,
    hourly: &WeatherHourly,
    is_tomorrow: bool,
    unit: TemperatureUnit,
    accent: Color,
    theme: &Theme,
    locale: Locale,
    wide_grid: bool,
) -> El {
    let n = hourly.points.len();
    let display_temps: Vec<Option<f64>> = hourly
        .points
        .iter()
        .map(|pt| {
            let t = temp_in_unit(pt.temperature_c, unit);
            t.is_finite().then_some(t)
        })
        .collect();
    let rounded_temps: Vec<Option<i32>> = display_temps
        .iter()
        .map(|t| t.map(|v| v.round_ties_even() as i32))
        .collect();
    let finite_rounded: Vec<i32> = rounded_temps.iter().flatten().copied().collect();
    let y_scale = compute_weather_y_scale(&finite_rounded).unwrap_or(hourly.y_scale);

    let max_idx = display_temps
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|t| (i, t)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let min_idx = display_temps
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|t| (i, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let mut prio = Vec::new();
    if let Some(hi) = max_idx {
        prio.push(hi);
    }
    if let Some(lo) = min_idx {
        prio.push(lo);
    }
    let label_indices: Vec<usize> = pick_hourly_label_indices(n, &prio, wide_grid)
        .into_iter()
        .filter(|&i| rounded_temps[i].is_some())
        .collect();

    let mut top_labels = el().w_full().h(18.0);
    for &i in &label_indices {
        if let Some(rounded) = rounded_temps[i] {
            let cx_frac = (i as f32 + 0.5) / n as f32;
            let is_past = hourly.points[i].past;
            let lbl = if Some(i) == max_idx {
                format!("{rounded}{}", unit.symbol())
            } else {
                format!("{rounded}°")
            };
            let col_fg = if is_past { theme.muted } else { accent };
            top_labels = top_labels.child(positioned_tick_label(
                &format!("{key_prefix}-t-{i}"),
                &lbl,
                cx_frac,
                theme.font_meta(),
                col_fg,
            ));
        }
    }

    let points_data: Vec<(Option<f64>, bool)> = display_temps
        .iter()
        .zip(hourly.points.iter())
        .map(|(&t, p)| (t, p.past))
        .collect();
    let dot_indices = label_indices.clone();
    let is_pixel = theme.is_pixel();
    let chart_h = if wide_grid { 84.0_f32 } else { 68.0_f32 };

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 4.0 || h <= 4.0 || points_data.is_empty() {
            return Shape::new();
        }
        let n_pts = points_data.len();
        let pad_l = 8.0_f32;
        let pad_r = 8.0_f32;
        let pad_t = 10.0_f32;
        let pad_b = 8.0_f32;
        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_h = (h - pad_t - pad_b).max(1.0);
        let plot_bottom = pad_t + plot_h;
        let step_x = plot_w / n_pts as f32;

        let mut shape = Shape::with_capacity(n_pts * 4 + 16);

        let pts: Vec<Option<[f32; 2]>> = points_data
            .iter()
            .enumerate()
            .map(|(i, &(opt_temp, _))| {
                opt_temp.map(|temp| {
                    let norm = normalize_weather_y(temp, y_scale) as f32;
                    let cx = pad_l + (i as f32 + 0.5) * step_x;
                    let cy = pad_t + (1.0 - norm) * plot_h;
                    [cx, cy]
                })
            })
            .collect();

        let cap = if is_pixel {
            LineCap::Square
        } else {
            LineCap::Round
        };
        for i in 0..pts.len().saturating_sub(1) {
            if let (Some(p0), Some(p1)) = (pts[i], pts[i + 1]) {
                let seg_past = points_data[i].1 && points_data[i + 1].1;
                if seg_past || points_data[i].1 {
                    shape =
                        draw_dashed_segment(shape, p0, p1, 2.2, cap, accent.alpha(0.48), 3.0, 3.5);
                } else {
                    shape = shape.segment(p0, p1, 2.5, cap, accent);
                }
            }
        }

        for &idx in &dot_indices {
            if let Some(p) = pts.get(idx).copied().flatten() {
                let sz = 6.5;
                let r = if is_pixel { 0.0 } else { sz * 0.5 };
                let dot_col = if points_data[idx].1 {
                    accent.alpha(0.48)
                } else {
                    accent
                };
                shape = shape.rounded_rect([p[0] - sz * 0.5, p[1] - sz * 0.5, sz, sz], r, dot_col);
            }
        }

        shape = shape.segment(
            [pad_l, plot_bottom + 3.0],
            [pad_l + plot_w, plot_bottom + 3.0],
            1.0,
            LineCap::Butt,
            accent.alpha(0.22),
        );

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    let mut chart_col = col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(top_labels)
        .child(canvas)
        .child(render_sun_hour_axis(
            key_prefix, hourly, accent, theme, wide_grid,
        ));
    if let Some(periods) =
        render_daypart_periods_row(key_prefix, hourly, is_tomorrow, theme, locale, wide_grid)
    {
        chart_col = chart_col.child(periods);
    }
    chart_col
}

// ---------------------------------------------------------------------------
// Dedicated Mini-Chart 2: Pastel Lavender Precipitation Bars
// ---------------------------------------------------------------------------

/// Continuous, strictly monotonic precipitation-bar opacity mapped solely from rain probability
/// (`0%..=100%`), shared across both desktop rain bars and the combined phone weather chart.
fn precip_bar_alpha(prob_pct: f64) -> f32 {
    let frac = (prob_pct / 100.0).clamp(0.0, 1.0) as f32;
    0.16 + 0.84 * frac.powf(0.85)
}

#[allow(clippy::too_many_arguments)]
fn render_precip_mini_chart(
    key_prefix: &str,
    hourly: &WeatherHourly,
    is_tomorrow: bool,
    accent: Color,
    theme: &Theme,
    locale: Locale,
    wide_grid: bool,
) -> El {
    let n = hourly.points.len();
    let peak_idx: Option<usize> = hourly
        .points
        .iter()
        .enumerate()
        .filter(|(_, p)| p.precip_prob_pct.is_finite())
        .max_by(|a, b| a.1.precip_prob_pct.total_cmp(&b.1.precip_prob_pct))
        .map(|(i, _)| i);

    let bars_data: Vec<f64> = hourly
        .points
        .iter()
        .map(|p| {
            if p.precip_prob_pct.is_finite() {
                p.precip_prob_pct
            } else {
                0.0
            }
        })
        .collect();
    let is_pixel = theme.is_pixel();
    let is_night = theme.is_night;
    let tile_bg = theme.weather_tiles.precip_bg;
    let chart_h = if wide_grid { 84.0_f32 } else { 68.0_f32 };

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 4.0 || h <= 4.0 || bars_data.is_empty() {
            return Shape::new();
        }
        let n_pts = bars_data.len();
        let pad_l = 8.0_f32;
        let pad_r = 8.0_f32;
        // Same plot band and axis line as the temperature and air quality charts beside it.
        let pad_t = 6.0_f32;
        let pad_b = 5.0_f32;
        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_h = (h - pad_t - pad_b).max(1.0);
        let plot_bottom = pad_t + plot_h;
        let step_x = plot_w / n_pts as f32;

        let mut shape = Shape::with_capacity(n_pts * 2 + 12);

        let bar_w = (step_x * 0.62).clamp(3.5, 14.0);
        let bar_r = if is_pixel { 0.0 } else { 2.5 };
        for (i, &precip) in bars_data.iter().enumerate() {
            let frac = (precip as f32 / 100.0).clamp(0.0, 1.0);
            let bh = (frac * plot_h * 0.92).max(2.5);
            let cx = pad_l + (i as f32 + 0.5) * step_x;
            let rect = [cx - bar_w * 0.5, plot_bottom - bh, bar_w, bh];
            let corners = [bar_r, bar_r, 0.0, 0.0];
            shape = shape.rounded_rect_corners(rect, corners, accent.alpha(precip_bar_alpha(precip)));
        }

        shape = shape.segment(
            [pad_l, plot_bottom],
            [pad_l + plot_w, plot_bottom],
            1.0,
            LineCap::Butt,
            accent.alpha(0.22),
        );

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    let is_all_dry = hourly
        .points
        .iter()
        .all(|p| !p.precip_prob_pct.is_finite() || p.precip_prob_pct < 5.0);
    if is_all_dry {
        let spans_overnight = !is_tomorrow
            && hourly.start.split('T').nth(1).and_then(|t| t.get(..2)).and_then(|h| h.parse::<u32>().ok()).is_some_and(|h| h >= 14);
        let dry_lbl = if spans_overnight {
            tr_or(locale, "No rain expected", "预计无雨")
        } else {
            tr_or(locale, "Dry all day", "全天无雨")
        };
        let dry_fill = if is_night {
            theme.wash
        } else {
            tile_bg.mix(accent, 0.06)
        };
        let dry_border = if is_night {
            theme.line
        } else {
            accent.alpha(0.22)
        };
        let dry_text_col = if is_night {
            theme.ink.alpha(0.92)
        } else {
            theme.muted
        };
        let mut dry_col = col()
            .key(key_prefix)
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(
                el().w_full()
                    .h(chart_h.min(44.0))
                    .fill(dry_fill)
                    .border(1.0, dry_border)
                    .radius(if is_pixel { 0.0 } else { 10.0 })
                    .center()
                    .child(
                        text(dry_lbl)
                            .font(theme.font_caption())
                            .color(dry_text_col),
                    ),
            )
            .child(render_sun_hour_axis(
                key_prefix, hourly, accent, theme, wide_grid,
            ));
        if let Some(periods) =
            render_daypart_periods_row(key_prefix, hourly, is_tomorrow, theme, locale, wide_grid)
        {
            dry_col = dry_col.child(periods);
        }
        return dry_col;
    }

    let mut pct_row = el().w_full().h(18.0);
    let label_indices = pick_hourly_label_indices(n, peak_idx.as_slice(), wide_grid);
    for &i in &label_indices {
        let raw_prob = hourly.points[i].precip_prob_pct;
        if !raw_prob.is_finite() {
            continue;
        }
        let pct = raw_prob.round() as i32;
        let is_peak = Some(i) == peak_idx;
        if pct < 5 && !is_peak {
            continue;
        }
        let cx_frac = (i as f32 + 0.5) / n as f32;
        let fg = if is_peak || hourly.points[i].wet {
            accent
        } else {
            theme.muted
        };
        pct_row = pct_row.child(positioned_tick_label(
            &format!("{key_prefix}-p-{i}"),
            &format!("{pct}%"),
            cx_frac,
            theme.font_meta(),
            fg,
        ));
    }

    let mut chart_col = col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(pct_row)
        .child(canvas)
        .child(render_sun_hour_axis(
            key_prefix, hourly, accent, theme, wide_grid,
        ));
    if let Some(periods) =
        render_daypart_periods_row(key_prefix, hourly, is_tomorrow, theme, locale, wide_grid)
    {
        chart_col = chart_col.child(periods);
    }
    chart_col
}

// ---------------------------------------------------------------------------
// Narrow Phone Combined Temperature + Precipitation Card & Chart
// ---------------------------------------------------------------------------

const COMBINED_RAIN_SHOWN_PCT: f64 = 10.0;

#[allow(clippy::too_many_arguments)]
fn render_combined_temp_precip_card<S: 'static>(
    key: &str,
    temp_card: &WeatherCard,
    precip_card: Option<&WeatherCard>,
    tile_kind: WeatherTileKind,
    hourly: &WeatherHourly,
    is_tomorrow: bool,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let (tile_bg, temp_accent) = theme.weather_tiles.pair(tile_kind);
    let (_, precip_accent) = theme.weather_tiles.pair(WeatherTileKind::Precipitation);
    let safe_source = temp_card
        .source
        .as_ref()
        .or_else(|| precip_card.and_then(|c| c.source.as_ref()))
        .filter(|s| is_safe_external_url(&s.url));

    let temp_label = tr_or(locale, "Temperature", "气温");
    let temp_range = temp_card
        .value
        .as_deref()
        .zip(temp_card.sub.as_deref())
        .and_then(|(v, s)| high_low_range(v, s, unit));
    let temp_val = temp_card.value.as_ref().map(|v| {
        if let Some(range) = &temp_range {
            range.clone()
        } else {
            convert_degree_copy(v, unit)
        }
    });
    let has_past_temps = hourly.points.iter().any(|p| p.past);
    let temp_sub = temp_card
        .sub
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            if temp_range.is_some() {
                if has_past_temps {
                    tr_or(locale, "High / low ahead", "接下来最高 / 最低")
                } else {
                    tr_or(locale, "High / low", "最高 / 最低")
                }
            } else {
                format_weather_sub("temperature", s, unit, locale)
            }
        });

    let precip_label = tr_or(locale, "Precipitation", "降水");
    let precip_val = precip_card
        .and_then(|c| c.value.as_ref())
        .map(|v| localize_weather_ui_token(v, locale));
    let precip_sub = precip_card
        .and_then(|c| c.sub.as_deref())
        .filter(|s| !s.trim().is_empty())
        .map(|s| format_weather_sub("precipitation", s, unit, locale));

    let mut top_row = row().w_full().min_w(0.0).gap(12.0).items_start();
    let mut temp_col = col().w(0.0).grow(1.0).min_w(0.0).gap(3.0).child(
        row()
            .min_h(18.0)
            .items_center()
            .gap(6.0)
            .child(weather_card_icon("temperature", temp_accent))
            .child(
                text(&temp_label)
                    .shrink()
                    .min_w(0.0)
                    .font(theme.font_eyebrow(ui_locale))
                    .color(temp_accent)
                    .wrap(),
            ),
    );
    if let Some(v) = &temp_val {
        temp_col = temp_col.child(
            text(v)
                .key(format!("{key}-temp-val"))
                .font(theme.font_display(ui_locale, 26.0))
                .color(theme.ink)
                .wrap(),
        );
    }
    if let Some(s) = &temp_sub {
        temp_col = temp_col.child(
            text(s)
                .font(TextStyle::new(13.0, 500.0).family(FAMILY_SANS))
                .color(theme.muted)
                .wrap(),
        );
    }
    top_row = top_row.child(temp_col);

    if precip_card.is_some() {
        let mut precip_col = col().w(0.0).grow(1.0).min_w(0.0).gap(3.0).child(
            row()
                .w_full()
                .min_h(18.0)
                .items_center()
                .gap(6.0)
                .child(weather_card_icon("precipitation", precip_accent))
                .child(
                    text(&precip_label)
                        .font(theme.font_eyebrow(ui_locale))
                        .color(precip_accent)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
        if let Some(v) = &precip_val {
            precip_col = precip_col.child(
                text(v)
                    .key(format!("{key}-precip-val"))
                    .font(theme.font_display(ui_locale, 26.0))
                    .color(theme.ink)
                    .wrap(),
            );
        }
        if let Some(s) = &precip_sub {
            precip_col = precip_col.child(
                text(s)
                    .font(TextStyle::new(13.0, 500.0).family(FAMILY_SANS))
                    .color(theme.muted)
                    .wrap(),
            );
        }
        top_row = top_row.child(precip_col);
        if safe_source.is_some() {
            top_row = top_row.child(
                text("↗")
                    .key(format!("{key}-ext"))
                    .pin(None, Some(0.0), Some(0.0), None)
                    .font(theme.font_caption())
                    .color(temp_accent.alpha(0.75))
                    .a11y_hidden(),
            );
        }
    } else if safe_source.is_some() {
        top_row = top_row.child(
            text("↗")
                .key(format!("{key}-ext"))
                .font(theme.font_caption())
                .color(temp_accent.alpha(0.75))
                .a11y_hidden(),
        );
    }

    let mut body = col().w_full().min_w(0.0).gap(10.0).child(top_row);

    // Deduplicated wear & precipitation advice underneath the compact summary row.
    let mut advice_parts: Vec<&str> = Vec::new();
    let t_det = temp_card.detail.trim();
    if !t_det.is_empty() {
        advice_parts.push(t_det);
    }
    if let Some(pc) = precip_card {
        let p_det = pc.detail.trim();
        if !p_det.is_empty() && !advice_parts.iter().any(|existing| existing.contains(p_det)) {
            advice_parts.push(p_det);
        }
    }
    if !advice_parts.is_empty() {
        let mut joined = String::new();
        for (idx, part) in advice_parts.iter().enumerate() {
            if idx > 0 {
                let prev_ends_cjk_punct = advice_parts[idx - 1].ends_with(['。', '！', '？', '；']);
                if locale != Locale::ZhCn && !prev_ends_cjk_punct {
                    joined.push(' ');
                }
            }
            joined.push_str(part);
        }
        body = body.child(
            text(joined)
                .font(TextStyle::new(13.5, 400.0).family(FAMILY_SANS))
                .color(theme.ink)
                .wrap(),
        );
    }

    body = body.child(render_combined_temp_precip_chart(
        &format!("{key}-chart"),
        hourly,
        is_tomorrow,
        unit,
        temp_accent,
        precip_accent,
        theme,
        locale,
    ));

    let mut tile = match theme.style {
        StyleKind::Soft => col()
            .key(key)
            .w_full()
            .min_w(0.0)
            .padding(16.0)
            .fill(tile_bg)
            .border(1.0, theme.line.alpha(0.85))
            .radius(14.0)
            .child(body),
        StyleKind::Pixel => col()
            .key(key)
            .w_full()
            .min_w(0.0)
            .padding(16.0)
            .fill(tile_bg)
            .border(theme.pixel_unit, theme.line)
            .child(col().key("card-body").w_full().min_w(0.0).child(body)),
    };

    if let Some(src) = safe_source {
        let mut a11y_parts: Vec<String> = vec![temp_label];
        if let Some(v) = &temp_val {
            a11y_parts.push(v.clone());
        }
        if let Some(s) = &temp_sub {
            a11y_parts.push(s.clone());
        }
        if precip_card.is_some() {
            a11y_parts.push(precip_label);
            if let Some(v) = &precip_val {
                a11y_parts.push(v.clone());
            }
            if let Some(s) = &precip_sub {
                a11y_parts.push(s.clone());
            }
        }
        for part in &advice_parts {
            a11y_parts.push((*part).to_string());
        }
        let summary = a11y_parts.join(", ");
        let src_name = src.name.trim();
        let a11y_label = if !src_name.is_empty() {
            format!("{summary} ({src_name})")
        } else {
            format!("{summary} — {}", tr_or(locale, "Open source", "打开来源"))
        };
        let url_p = src.url.clone();
        let url_a = src.url.clone();
        let cb_p = on_action.clone();
        let cb_a = on_action;
        tile = tile
            .role("button")
            .label(a11y_label)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .focus_ring(2.0, 2.0, theme.focus_ring)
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
            });
        if !reduced_motion {
            tile = tile
                .hover_brightness(1.02)
                .hover_border(temp_accent.alpha(0.55))
                .hover_motion(motion::SNAP, motion::SNAP);
        }
    }
    tile
}

#[allow(clippy::too_many_arguments)]
fn render_combined_temp_precip_chart(
    key_prefix: &str,
    hourly: &WeatherHourly,
    is_tomorrow: bool,
    unit: TemperatureUnit,
    temp_accent: Color,
    precip_accent: Color,
    theme: &Theme,
    locale: Locale,
) -> El {
    let n = hourly.points.len();
    let display_temps: Vec<Option<f64>> = hourly
        .points
        .iter()
        .map(|pt| {
            let t = temp_in_unit(pt.temperature_c, unit);
            t.is_finite().then_some(t)
        })
        .collect();
    let rounded_temps: Vec<Option<i32>> = display_temps
        .iter()
        .map(|t| t.map(|v| v.round_ties_even() as i32))
        .collect();
    let finite_rounded: Vec<i32> = rounded_temps.iter().flatten().copied().collect();
    let y_scale = compute_weather_y_scale(&finite_rounded).unwrap_or(hourly.y_scale);

    let showers = hourly
        .points
        .iter()
        .any(|p| p.precip_prob_pct.is_finite() && p.precip_prob_pct >= COMBINED_RAIN_SHOWN_PCT);

    let peak_rain_idx = hourly
        .points
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.past && p.precip_prob_pct.is_finite())
        .max_by(|a, b| a.1.precip_prob_pct.total_cmp(&b.1.precip_prob_pct))
        .filter(|(_, p)| p.precip_prob_pct >= COMBINED_RAIN_SHOWN_PCT)
        .map(|(i, _)| i);

    let hi_idx = display_temps
        .iter()
        .enumerate()
        .filter(|(i, _)| !hourly.points[*i].past)
        .filter_map(|(i, v)| v.map(|t| (i, t)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let lo_idx = display_temps
        .iter()
        .enumerate()
        .filter(|(i, _)| !hourly.points[*i].past)
        .filter_map(|(i, v)| v.map(|t| (i, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let now_idx = (hourly.past > 0 && hourly.past < n).then_some(hourly.past);

    let points_data: Vec<(Option<f64>, f64, bool, bool)> = display_temps
        .iter()
        .zip(hourly.points.iter())
        .map(|(&t, p)| {
            let prob = if p.precip_prob_pct.is_finite() {
                p.precip_prob_pct
            } else {
                0.0
            };
            (t, prob, p.wet, p.past)
        })
        .collect();
    let is_pixel = theme.is_pixel();
    let is_night = theme.is_night;
    let surface_ring = theme.surface_elevated;
    let axis_line = theme.line;
    let grid_line = theme.line.alpha(if is_night { 0.45 } else { 0.72 });
    let chart_h = if showers { 126.0_f32 } else { 104.0_f32 };
    let band_top = 8.0_f32;
    let band_bottom = if showers { chart_h * 0.62 } else { chart_h - 10.0 };
    let mid_y = (band_top + band_bottom) * 0.5;

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 4.0 || h <= 4.0 || points_data.is_empty() {
            return Shape::new();
        }
        let n_pts = points_data.len();
        let pad_l = 4.0_f32;
        let pad_r = 4.0_f32;
        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_bottom = h - 2.0;
        let step_x = plot_w / n_pts as f32;
        let b_top = band_top;
        let b_bot = band_bottom.min(h - 10.0);
        let b_h = (b_bot - b_top).max(1.0);
        let b_mid = (b_top + b_bot) * 0.5;

        let mut shape = Shape::with_capacity(n_pts * 5 + 24);

        // Subtle horizontal temperature gridlines (max / mid / min).
        for gy in [b_top, b_mid, b_bot] {
            shape = shape.segment([pad_l, gy], [pad_l + plot_w, gy], 1.0, LineCap::Butt, grid_line);
        }

        // Precipitation bars along the lower 30% band when any hour reaches >= 10%.
        if showers {
            let bar_band_h = (h * 0.30).max(16.0);
            let bar_w = (step_x * 0.58).clamp(3.0, 11.0);
            let bar_r = if is_pixel { 0.0 } else { 2.0 };
            for (i, &(_, prob, _wet, _past)) in points_data.iter().enumerate() {
                if prob < COMBINED_RAIN_SHOWN_PCT {
                    continue;
                }
                let bh = ((prob as f32 / 100.0).clamp(0.0, 1.0) * bar_band_h).max(3.0);
                let cx = pad_l + (i as f32 + 0.5) * step_x;
                let bar_col = precip_accent.alpha(precip_bar_alpha(prob));
                shape = shape.rounded_rect_corners(
                    [cx - bar_w * 0.5, plot_bottom - bh, bar_w, bh],
                    [bar_r, bar_r, 0.0, 0.0],
                    bar_col,
                );
            }
        }

        // Temperature curve points.
        let pts: Vec<Option<[f32; 2]>> = points_data
            .iter()
            .enumerate()
            .map(|(i, &(opt_temp, _, _, _))| {
                opt_temp.map(|temp| {
                    let norm = normalize_weather_y(temp, y_scale) as f32;
                    let cx = pad_l + (i as f32 + 0.5) * step_x;
                    let cy = b_top + (1.0 - norm) * b_h;
                    [cx, cy]
                })
            })
            .collect();

        let cap = if is_pixel {
            LineCap::Square
        } else {
            LineCap::Round
        };
        for i in 0..pts.len().saturating_sub(1) {
            if let (Some(p0), Some(p1)) = (pts[i], pts[i + 1]) {
                if points_data[i].3 {
                    shape = draw_dashed_segment(
                        shape,
                        p0,
                        p1,
                        2.2,
                        cap,
                        temp_accent.alpha(0.45),
                        3.0,
                        3.5,
                    );
                } else {
                    shape = shape.segment(p0, p1, 2.6, cap, temp_accent);
                }
            }
        }

        // High, low, and now markers.
        for marker in [hi_idx, lo_idx, now_idx].into_iter().flatten() {
            if let Some(p) = pts.get(marker).copied().flatten() {
                let outer = if Some(marker) == now_idx { 8.5 } else { 7.0 };
                let inner = outer - 2.5;
                let r_out = if is_pixel { 0.0 } else { outer * 0.5 };
                let r_in = if is_pixel { 0.0 } else { inner * 0.5 };
                shape = shape
                    .rounded_rect([p[0] - outer * 0.5, p[1] - outer * 0.5, outer, outer], r_out, surface_ring)
                    .rounded_rect([p[0] - inner * 0.5, p[1] - inner * 0.5, inner, inner], r_in, temp_accent);
            }
        }

        shape = shape.segment(
            [pad_l, plot_bottom],
            [pad_l + plot_w, plot_bottom],
            1.0,
            LineCap::Butt,
            axis_line,
        );

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    let deg_lbl = |v: i32| -> String { format!("{v}°").replace('-', "−") };
    let y_axis = el()
        .key(format!("{key_prefix}-yaxis"))
        .w(30.0)
        .h(chart_h)
        .shrink_by(0.0)
        .child(
            el().pin(Some(0.0), Some((band_top - 7.0).max(0.0)), Some(0.0), None)
                .child(text(deg_lbl(y_scale.max)).font(theme.font_meta()).color(theme.muted)),
        )
        .child(
            el().pin(Some(0.0), Some((mid_y - 7.0).max(0.0)), Some(0.0), None)
                .child(text(deg_lbl(y_scale.mid)).font(theme.font_meta()).color(theme.muted)),
        )
        .child(
            el().pin(Some(0.0), Some((band_bottom - 7.0).max(0.0)), Some(0.0), None)
                .child(text(deg_lbl(y_scale.min)).font(theme.font_meta()).color(theme.muted)),
        );

    let plot_row = row().w_full().min_w(0.0).gap(4.0).child(y_axis).child(
        el().w(0.0).grow(1.0).min_w(0.0).child(canvas),
    );

    let mut chart_col = col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(plot_row);

    if let Some(p_idx) = peak_rain_idx {
        let pct = hourly.points[p_idx].precip_prob_pct.round() as i32;
        let cx_frac = (p_idx as f32 + 0.5) / n as f32;
        chart_col = chart_col.child(
            el().w_full().pl(38.0).pr(4.0).child(
                el().w_full().h(16.0).child(positioned_tick_label(
                    &format!("{key_prefix}-rain-peak"),
                    &format!("{pct}%"),
                    cx_frac,
                    theme.font_meta(),
                    precip_accent,
                )),
            ),
        );
    }

    chart_col = chart_col.child(
        el().w_full().min_w(0.0).pl(34.0).child(render_sun_hour_axis(
            key_prefix,
            hourly,
            temp_accent,
            theme,
            false,
        )),
    );
    if let Some(periods) =
        render_daypart_periods_row(key_prefix, hourly, is_tomorrow, theme, locale, false)
    {
        chart_col = chart_col.child(el().w_full().min_w(0.0).pl(34.0).child(periods));
    }
    chart_col
}

// ---------------------------------------------------------------------------
// Dedicated Mini-Chart 3: Pastel Mint Hourly AQI Curve + Live Station Gauge
// ---------------------------------------------------------------------------

/// Extracts live current US AQI when hourly AQI points are absent (e.g., China WAQI / Good Air).
fn extract_live_us_aqi(card: &WeatherCard, hourly: &WeatherHourly) -> Option<f64> {
    for src in [card.aqi_now.as_ref(), hourly.air_now.as_ref()].into_iter().flatten() {
        if let Some(us) = src.get("us").and_then(serde_json::Value::as_f64)
            && us.is_finite()
            && us >= 0.0
        {
            return Some(us);
        }
    }
    for candidate in [card.sub.as_deref(), card.value.as_deref()].into_iter().flatten() {
        let lower = candidate.to_ascii_lowercase();
        if let Some(pos) = lower.find("us aqi") {
            let tail = &candidate[pos + "us aqi".len()..];
            let digits: String = tail
                .trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '·')
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(v) = digits.parse::<f64>()
                && v.is_finite()
                && v >= 0.0
            {
                return Some(v);
            }
        }
    }
    card.aqi_level.map(|lvl| match lvl {
        0 => 25.0,
        1 => 75.0,
        2 => 125.0,
        3 => 175.0,
        4 => 250.0,
        _ => 350.0,
    })
}

/// Maps US AQI value piecewise-linearly onto `0.0..=1.0` across 6 equal-width spectrum bands.
fn aqi_gauge_fraction(aqi: f64) -> f32 {
    let v = aqi.max(0.0);
    let band_pos = if v <= 50.0 {
        v / 50.0
    } else if v <= 100.0 {
        1.0 + (v - 50.0) / 50.0
    } else if v <= 150.0 {
        2.0 + (v - 100.0) / 50.0
    } else if v <= 200.0 {
        3.0 + (v - 150.0) / 50.0
    } else if v <= 300.0 {
        4.0 + (v - 200.0) / 100.0
    } else {
        5.0 + ((v - 300.0) / 200.0).min(1.0)
    };
    (band_pos / 6.0).clamp(0.02, 0.98) as f32
}

#[allow(clippy::too_many_arguments)]
fn render_aqi_live_gauge(
    key_prefix: &str,
    live_aqi: f64,
    hourly: &WeatherHourly,
    theme: &Theme,
    locale: Locale,
    wide_grid: bool,
) -> El {
    let frac = aqi_gauge_fraction(live_aqi);
    let band_idx = aqi_band_index(live_aqi);
    let bands = theme.weather_tiles.aqi_bands;
    let marker_col = bands[band_idx];
    let is_pixel = theme.is_pixel();
    let ring_col = theme.surface_elevated;
    let aqi_int = live_aqi.round() as i32;

    let marker_text_col = if theme.is_night {
        marker_col
    } else {
        marker_col.mix(theme.ink, 0.72)
    };

    let marker_label = positioned_tick_label(
        &format!("{key_prefix}-live-val"),
        &format!("{aqi_int}"),
        frac,
        theme.font_meta(),
        marker_text_col,
    );

    let bar_h = if wide_grid { 30.0_f32 } else { 28.0_f32 };
    let bar_canvas = canvas_with(move |[w, h], _| {
        if w <= 8.0 || h <= 4.0 {
            return Shape::new();
        }
        let gap = 2.0_f32;
        let seg_h = 10.0_f32;
        let bar_y = (h - seg_h) * 0.5 + 2.0;
        let seg_w = ((w - gap * 5.0) / 6.0).max(2.0);
        let outer_r = if is_pixel { 0.0 } else { seg_h * 0.5 };
        let mut shape = Shape::with_capacity(14);
        for (i, &col) in bands.iter().enumerate() {
            let x = i as f32 * (seg_w + gap);
            let corners = if i == 0 {
                [outer_r, 0.0, 0.0, outer_r]
            } else if i == 5 {
                [0.0, outer_r, outer_r, 0.0]
            } else {
                [0.0, 0.0, 0.0, 0.0]
            };
            let alpha = if i == band_idx { 0.96 } else { 0.42 };
            shape = shape.rounded_rect_corners([x, bar_y, seg_w, seg_h], corners, col.alpha(alpha));
        }

        let mx = (frac * w).clamp(7.0, (w - 7.0).max(7.0));
        let dot_cy = bar_y + seg_h * 0.5;
        let dot_r = if is_pixel { 0.0 } else { 7.0 };
        let inner_r = if is_pixel { 0.0 } else { 4.5 };
        shape = shape
            .segment([mx, 0.0], [mx, bar_y], 1.5, LineCap::Butt, marker_col)
            .rounded_rect([mx - 7.0, dot_cy - 7.0, 14.0, 14.0], dot_r, ring_col)
            .rounded_rect([mx - 4.5, dot_cy - 4.5, 9.0, 9.0], inner_r, marker_col);
        shape
    })
    .key(format!("{key_prefix}-gauge"))
    .w_full()
    .h(bar_h);

    let mut scale_row = el().w_full().h(16.0);
    for (idx, (pos, lbl)) in [
        (0.0_f32, "0"),
        (1.0 / 6.0, "50"),
        (2.0 / 6.0, "100"),
        (3.0 / 6.0, "150"),
        (4.0 / 6.0, "200"),
        (5.0 / 6.0, "300+"),
    ]
    .into_iter()
    .enumerate()
    {
        scale_row = scale_row.child(positioned_tick_label(
            &format!("{key_prefix}-scale-{idx}"),
            lbl,
            pos,
            theme.font_meta(),
            theme.muted,
        ));
    }

    let station_note = match hourly.as_of.air.as_ref().map(|a| a.time.trim()).filter(|t| !t.is_empty()) {
        Some(time) => match locale {
            Locale::En => format!("Live station reading · {time}"),
            Locale::ZhCn => format!("实时监测站读数 · {time}"),
        },
        None => tr_or(locale, "Live station reading", "实时监测站读数"),
    };

    col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(el().w_full().h(18.0).child(marker_label))
        .child(bar_canvas)
        .child(scale_row)
        .child(
            el().w_full().min_w(0.0).pt(4.0).child(
                text(station_note)
                    .w_full()
                    .min_w(0.0)
                    .font(theme.font_caption())
                    .color(theme.muted)
                    .wrap(),
            ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_aqi_mini_chart(
    key_prefix: &str,
    card: &WeatherCard,
    hourly: &WeatherHourly,
    is_tomorrow: bool,
    accent: Color,
    theme: &Theme,
    locale: Locale,
    wide_grid: bool,
) -> El {
    let n = hourly.points.len();
    let aqi_vals: Vec<Option<f64>> = hourly
        .points
        .iter()
        .map(|p| p.aqi.filter(|v| v.is_finite()))
        .collect();
    let has_aqi = aqi_vals.iter().any(Option::is_some);
    if !has_aqi {
        if let Some(live_aqi) = extract_live_us_aqi(card, hourly) {
            return render_aqi_live_gauge(key_prefix, live_aqi, hourly, theme, locale, wide_grid);
        }
        return col().key(key_prefix).w_full().gap(4.0).child(
            text(tr_or(
                locale,
                "Air quality reading unavailable",
                "暂无空气质量数据",
            ))
            .font(theme.font_caption())
            .color(theme.muted)
            .wrap(),
        );
    }

    let min_v = aqi_vals
        .iter()
        .flatten()
        .copied()
        .fold(f64::INFINITY, f64::min);
    let max_v = aqi_vals
        .iter()
        .flatten()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let y_min = (min_v - 8.0).max(0.0);
    let y_max = (max_v + 10.0).max(y_min + 20.0);

    let peak_idx = aqi_vals
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|val| (i, val)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let low_idx = aqi_vals
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|val| (i, val)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    let mut prio = Vec::new();
    if let Some(hi) = peak_idx {
        prio.push(hi);
    }
    if let Some(lo) = low_idx {
        prio.push(lo);
    }
    let label_indices: Vec<usize> = pick_hourly_label_indices(n, &prio, wide_grid)
        .into_iter()
        .filter(|&i| aqi_vals[i].is_some())
        .collect();

    let mut top_labels = el().w_full().h(18.0);
    for &i in &label_indices {
        if let Some(v) = aqi_vals[i] {
            let cx_frac = (i as f32 + 0.5) / n as f32;
            let is_past = hourly.points[i].past;
            let lbl = format!("{}", v.round() as i32);
            let fg = if is_past {
                theme.muted
            } else if theme.is_night {
                accent
            } else {
                accent.mix(theme.ink, 0.52)
            };
            top_labels = top_labels.child(positioned_tick_label(
                &format!("{key_prefix}-a-{i}"),
                &lbl,
                cx_frac,
                theme.font_meta(),
                fg,
            ));
        }
    }

    let points_data: Vec<(Option<f64>, bool)> = aqi_vals
        .iter()
        .zip(hourly.points.iter())
        .map(|(&v, p)| (v, p.past))
        .collect();
    let dot_indices = label_indices.clone();
    let aqi_bands = theme.weather_tiles.aqi_bands;
    let is_pixel = theme.is_pixel();
    let chart_h = if wide_grid { 84.0_f32 } else { 68.0_f32 };

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 4.0 || h <= 4.0 || points_data.is_empty() {
            return Shape::new();
        }
        let n_pts = points_data.len();
        let pad_l = 8.0_f32;
        let pad_r = 8.0_f32;
        let pad_t = 10.0_f32;
        let pad_b = 8.0_f32;
        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_h = (h - pad_t - pad_b).max(1.0);
        let plot_bottom = pad_t + plot_h;
        let step_x = plot_w / n_pts as f32;

        let mut shape = Shape::with_capacity(n_pts * 4 + 16);

        let coords: Vec<Option<[f32; 2]>> = points_data
            .iter()
            .enumerate()
            .map(|(i, &(opt_v, _))| {
                opt_v.map(|v| {
                    let norm = ((v - y_min) / (y_max - y_min)).clamp(0.0, 1.0) as f32;
                    let cx = pad_l + (i as f32 + 0.5) * step_x;
                    let cy = pad_t + (1.0 - norm) * plot_h;
                    [cx, cy]
                })
            })
            .collect();

        let cap = if is_pixel {
            LineCap::Square
        } else {
            LineCap::Round
        };
        for i in 0..coords.len().saturating_sub(1) {
            if let (Some(p0), Some(p1)) = (coords[i], coords[i + 1]) {
                if points_data[i].1 {
                    shape =
                        draw_dashed_segment(shape, p0, p1, 2.2, cap, accent.alpha(0.48), 3.0, 3.5);
                } else {
                    shape = shape.segment(p0, p1, 2.5, cap, accent);
                }
            }
        }

        for &idx in &dot_indices {
            if let (Some(p), Some(v)) = (coords.get(idx).copied().flatten(), points_data[idx].0) {
                let band_col = aqi_bands[aqi_band_index(v)];
                let sz = 6.5;
                let r = if is_pixel { 0.0 } else { sz * 0.5 };
                let dot_col = if points_data[idx].1 {
                    band_col.alpha(0.48)
                } else {
                    band_col
                };
                shape = shape.rounded_rect([p[0] - sz * 0.5, p[1] - sz * 0.5, sz, sz], r, dot_col);
            }
        }

        shape = shape.segment(
            [pad_l, plot_bottom + 3.0],
            [pad_l + plot_w, plot_bottom + 3.0],
            1.0,
            LineCap::Butt,
            accent.alpha(0.22),
        );

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    let mut chart_col = col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(top_labels)
        .child(canvas)
        .child(render_sun_hour_axis(
            key_prefix, hourly, accent, theme, wide_grid,
        ));
    if let Some(periods) =
        render_daypart_periods_row(key_prefix, hourly, is_tomorrow, theme, locale, wide_grid)
    {
        chart_col = chart_col.child(periods);
    }
    chart_col
}

// ---------------------------------------------------------------------------
// Shared Mini-Chart Helpers (Dashed Line, Sun/Hour Axis, 3-Period Footer)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_dashed_segment(
    mut shape: Shape,
    a: [f32; 2],
    b: [f32; 2],
    width: f32,
    cap: LineCap,
    color: Color,
    dash: f32,
    gap: f32,
) -> Shape {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 0.5 {
        return shape;
    }
    let ux = dx / len;
    let uy = dy / len;
    let mut d = 0.0_f32;
    while d < len {
        let d2 = (d + dash).min(len);
        shape = shape.segment(
            [a[0] + ux * d, a[1] + uy * d],
            [a[0] + ux * d2, a[1] + uy * d2],
            width,
            cap,
            color,
        );
        d += dash + gap;
    }
    shape
}

/// Positions a compact label along the normalized x-axis (`0.0..=1.0`) without clipping edges.
fn positioned_tick_label(
    key: &str,
    label: &str,
    cx_frac: f32,
    font: rune::tok::TextStyle,
    color: Color,
) -> El {
    let box_w = 44.0_f32;
    let half = box_w * 0.5;
    let mut lbl_el = el().key(key).w(box_w).pin(None, Some(0.0), None, None);
    let (left_frac, dx) = if cx_frac < 0.05 {
        lbl_el = lbl_el.items_start();
        (0.0, 0.0)
    } else if cx_frac > 0.95 {
        lbl_el = lbl_el.items_end();
        (1.0, -box_w)
    } else if cx_frac < 0.09 {
        lbl_el = lbl_el.center();
        (0.0, 0.0)
    } else if cx_frac > 0.91 {
        lbl_el = lbl_el.center();
        (1.0, -box_w)
    } else {
        lbl_el = lbl_el.center();
        (cx_frac, -half)
    };
    lbl_el
        .left_frac(left_frac)
        .offset(dx, 0.0)
        .child(text(label).font(font).color(color))
}

/// Localizes common server-side weather UI tokens (AQI category words & period labels) when the
/// user switches `Locale` live without refetching cached briefings.
fn localize_weather_ui_token(raw: &str, locale: Locale) -> String {
    let trimmed = raw.trim();
    match (trimmed, locale) {
        ("优", Locale::En) | ("Good", Locale::En) => "Good".to_string(),
        ("优", Locale::ZhCn) | ("Good", Locale::ZhCn) => "优".to_string(),
        ("良", Locale::En) | ("Moderate", Locale::En) => "Moderate".to_string(),
        ("良", Locale::ZhCn) | ("Moderate", Locale::ZhCn) => "良".to_string(),
        ("轻度污染", Locale::En) => "Sensitive".to_string(),
        ("Unhealthy for Sensitive Groups", Locale::ZhCn) => "轻度污染".to_string(),
        ("中度污染", Locale::En) => "Unhealthy".to_string(),
        ("Unhealthy", Locale::ZhCn) => "中度污染".to_string(),
        ("Dry all day", Locale::ZhCn) => "全天无雨".to_string(),
        ("全天无雨", Locale::En) => "Dry all day".to_string(),
        ("今天上午", Locale::En) | ("This morning", Locale::En) => "This morning".to_string(),
        ("今天上午", Locale::ZhCn) | ("This morning", Locale::ZhCn) => "今天上午".to_string(),
        ("今天下午", Locale::En) | ("This afternoon", Locale::En) => {
            "This afternoon".to_string()
        }
        ("今天下午", Locale::ZhCn) | ("This afternoon", Locale::ZhCn) => "今天下午".to_string(),
        ("今天傍晚", Locale::En) | ("This evening", Locale::En) => "This evening".to_string(),
        ("今天傍晚", Locale::ZhCn) | ("This evening", Locale::ZhCn) => "今天傍晚".to_string(),
        ("明天上午", Locale::En) | ("Tomorrow morning", Locale::En) => {
            "Tomorrow morning".to_string()
        }
        ("明天上午", Locale::ZhCn) | ("Tomorrow morning", Locale::ZhCn) => {
            "明天上午".to_string()
        }
        ("明天下午", Locale::En) | ("Tomorrow afternoon", Locale::En) => {
            "Tomorrow afternoon".to_string()
        }
        ("明天下午", Locale::ZhCn) | ("Tomorrow afternoon", Locale::ZhCn) => {
            "明天下午".to_string()
        }
        ("明天傍晚", Locale::En) | ("Tomorrow evening", Locale::En) => {
            "Tomorrow evening".to_string()
        }
        ("上午", Locale::En) | ("Morning", Locale::En) => "Morning".to_string(),
        ("上午", Locale::ZhCn) | ("Morning", Locale::ZhCn) => "上午".to_string(),
        ("下午", Locale::En) | ("Afternoon", Locale::En) => "Afternoon".to_string(),
        ("下午", Locale::ZhCn) | ("Afternoon", Locale::ZhCn) => "下午".to_string(),
        ("晚上", Locale::En) | ("Evening", Locale::En) => "Evening".to_string(),
        ("晚上", Locale::ZhCn) | ("Evening", Locale::ZhCn) => "晚上".to_string(),
        ("明天傍晚", Locale::ZhCn) | ("Tomorrow evening", Locale::ZhCn) => {
            "明天傍晚".to_string()
        }
        ("明天晚上", Locale::En) => "Tomorrow evening".to_string(),
        ("明天晚上", Locale::ZhCn) => "明天晚上".to_string(),
        _ => tr(locale, trimmed),
    }
}

/// Drawn tiny sun or crescent-moon icon for the weather X-axis (zero missing-glyph boxes in Pixel).
fn sun_marker_icon(is_sunrise: bool, color: Color) -> El {
    canvas_with(move |_, _| {
        let mut s = Shape::with_capacity(6).view_box(12.0, 12.0);
        if is_sunrise {
            s = s
                .rounded_rect([3.5, 3.5, 5.0, 5.0], 2.5, color)
                .segment([6.0, 0.8], [6.0, 2.3], 1.2, LineCap::Round, color)
                .segment([6.0, 9.7], [6.0, 11.2], 1.2, LineCap::Round, color)
                .segment([0.8, 6.0], [2.3, 6.0], 1.2, LineCap::Round, color)
                .segment([9.7, 6.0], [11.2, 6.0], 1.2, LineCap::Round, color);
        } else {
            s = s.fill_svg(
                "M7.4 1.6a4.4 4.4 0 1 0 3.4 7.1 3.7 3.7 0 0 1-3.4-7.1Z",
                color,
            );
        }
        s
    })
    .a11y_hidden()
    .size(10.0, 10.0)
}

/// Renders the shared sunrise / key-hour / sunset X-axis strip (`07:18 · 12 · 15 · 18:12 · 21`)
/// with non-overlapping placement along exact hourly x-fractions and >= 4.5:1 opaque labels.
fn render_sun_hour_axis(
    key_prefix: &str,
    hourly: &WeatherHourly,
    accent: Color,
    theme: &Theme,
    wide_grid: bool,
) -> El {
    let n = hourly.points.len().max(1);
    // Conservative plot width reference (~220pt on 3-col desktop cards, ~280pt on single-column)
    // so label boxes never collide even on narrow 3-column desktop cards.
    let ref_w = if wide_grid { 220.0_f32 } else { 280.0_f32 };
    let label_span = |frac: f32, box_w: f32| -> (f32, f32) {
        let half = box_w * 0.5;
        let x0 = if frac < 0.09 {
            0.0
        } else if frac > 0.91 {
            (ref_w - box_w).max(0.0)
        } else {
            frac * ref_w - half
        };
        (x0, x0 + box_w)
    };
    struct AxisLabel {
        frac: f32,
        x0: f32,
        x1: f32,
        sun_icon: Option<bool>,
        label: String,
        color: Color,
    }
    let mut placed: Vec<AxisLabel> = Vec::new();
    let overlaps = |placed: &[AxisLabel], frac: f32, box_w: f32| -> bool {
        let (a0, a1) = label_span(frac, box_w);
        placed.iter().any(|p| a0 < p.x1 + 2.0 && p.x0 < a1 + 2.0)
    };

    // 1. Priority markers: sunrise & sunset (drawn vector icon + time so Pixel never shows tofu)
    for sun in &hourly.sun {
        let frac = (sun.offset as f32 / n as f32).clamp(0.04, 0.96);
        let box_w = 54.0_f32;
        if overlaps(&placed, frac, box_w) {
            continue;
        }
        let is_sunrise = sun.kind == "sunrise";
        let col_c = if is_sunrise && (sun.offset as usize) < hourly.past {
            theme.muted
        } else {
            accent
        };
        let (x0, x1) = label_span(frac, box_w);
        placed.push(AxisLabel {
            frac,
            x0,
            x1,
            sun_icon: Some(is_sunrise),
            label: sun.time.clone(),
            color: col_c,
        });
    }

    // 2. Key evenly-spaced hour ticks that don't collide with sun markers or prior ticks
    for idx in [3usize, 6, 9, 12, 15] {
        if idx >= hourly.points.len() {
            continue;
        }
        let frac = (idx as f32 + 0.5) / n as f32;
        let box_w = 30.0_f32;
        if overlaps(&placed, frac, box_w) {
            continue;
        }
        let lbl = compact_hour_label(&hourly.points[idx].time);
        let (x0, x1) = label_span(frac, box_w);
        placed.push(AxisLabel {
            frac,
            x0,
            x1,
            sun_icon: None,
            label: lbl,
            color: theme.muted,
        });
    }

    let mut strip = el().w_full().h(18.0);
    for (idx, item) in placed.into_iter().enumerate() {
        let box_w = if item.sun_icon.is_some() {
            54.0_f32
        } else {
            30.0_f32
        };
        let half = box_w * 0.5;
        let (left_frac, dx) = if item.frac < 0.09 {
            (0.0, 0.0)
        } else if item.frac > 0.91 {
            (1.0, -box_w)
        } else {
            (item.frac, -half)
        };
        let mut inner = row().items_center().gap(3.0);
        if let Some(is_sunrise) = item.sun_icon {
            inner = inner.child(sun_marker_icon(is_sunrise, item.color));
        }
        inner = inner.child(text(&item.label).font(theme.font_meta()).color(item.color));
        strip = strip.child(
            el().key(format!("{key_prefix}-x-{idx}"))
                .w(box_w)
                .center()
                .pin(None, Some(0.0), None, None)
                .left_frac(left_frac)
                .offset(dx, 0.0)
                .child(inner),
        );
    }
    strip
}

#[cfg(test)]
mod tests {
    use super::{
        build_outlook_temp_card, convert_degree_copy, daypart_label, high_low_range,
        pick_hourly_label_indices,
    };
    use gm_core::appearance::Locale;
    use gm_core::briefing::OutlookBlock;
    use gm_core::format::TemperatureUnit;

    #[test]
    fn dayparts_say_this_morning_today_but_not_tomorrow() {
        let labels = |raw: [&str; 3], tomorrow: bool, locale: Locale| {
            raw.map(|r| daypart_label(r, tomorrow, locale))
        };
        let en = ["This morning", "This afternoon", "This evening"];
        let zh = ["今天上午", "今天下午", "今天傍晚"];
        for raw in [en, zh] {
            assert_eq!(
                labels(raw, true, Locale::En),
                ["Morning", "Afternoon", "Evening"]
            );
            assert_eq!(labels(raw, true, Locale::ZhCn), ["上午", "下午", "晚上"]);
            assert_eq!(labels(raw, false, Locale::En), en);
            assert_eq!(labels(raw, false, Locale::ZhCn), zh);
        }
    }

    #[test]
    fn convert_degree_copy_handles_unicode_minus_and_ascii_minus() {
        assert_eq!(
            convert_degree_copy("−5°C", TemperatureUnit::Fahrenheit),
            "23°F"
        );
        assert_eq!(
            convert_degree_copy("-5°C", TemperatureUnit::Fahrenheit),
            "23°F"
        );
        assert_eq!(
            convert_degree_copy("Low −5° / High 0°", TemperatureUnit::Fahrenheit),
            "Low 23° / High 32°"
        );
        assert_eq!(
            convert_degree_copy("−5°C", TemperatureUnit::Celsius),
            "−5°C"
        );
    }

    #[test]
    fn convert_degree_copy_preserves_already_fahrenheit_strings() {
        assert_eq!(
            convert_degree_copy("68°F", TemperatureUnit::Fahrenheit),
            "68°F"
        );
        assert_eq!(
            convert_degree_copy("High 68°F / Low 50°F", TemperatureUnit::Fahrenheit),
            "High 68°F / Low 50°F"
        );
    }

    #[test]
    fn high_low_range_combines_known_high_low_subtitles_only() {
        assert_eq!(
            high_low_range("18°", "Today's high · low 11°", TemperatureUnit::Celsius).as_deref(),
            Some("18° / 11°")
        );
        assert_eq!(
            high_low_range("18°", "Today's high · low 11°", TemperatureUnit::Fahrenheit).as_deref(),
            Some("64° / 52°")
        );
        assert_eq!(
            high_low_range("18°", "今日最高 · 最低 11°", TemperatureUnit::Celsius).as_deref(),
            Some("18° / 11°")
        );
        assert_eq!(
            high_low_range("18°", "High · low −5°", TemperatureUnit::Fahrenheit).as_deref(),
            Some("64° / 23°")
        );
        assert_eq!(
            high_low_range("16°C", "(14.5–20.4°C)", TemperatureUnit::Celsius),
            None
        );
        assert_eq!(
            high_low_range(
                "14°",
                "Today's high · low 10° · Mild.",
                TemperatureUnit::Celsius
            ),
            None
        );
        assert_eq!(
            high_low_range("18°", "Feels like 14°", TemperatureUnit::Celsius),
            None
        );
    }

    #[test]
    fn evening_weather_outlook_converts_fahrenheit_once() {
        let block = OutlookBlock {
            low_c: 10.3,
            high_c: 20.4,
            unit: "°C".to_string(),
            tone: "cool".to_string(),
            icon: "sun".to_string(),
            sky: Vec::new(),
            sky_text: "Clear".to_string(),
            compare: None,
            compare_text: String::new(),
            alert: None,
            alert_text: String::new(),
            bring: Vec::new(),
            hourly: None,
            rain_summary: None,
            air_summary: None,
        };
        let card_c = build_outlook_temp_card(&block, TemperatureUnit::Celsius, Locale::En, None);
        assert_eq!(
            high_low_range(
                card_c.value.as_deref().expect("outlook value"),
                card_c.sub.as_deref().expect("outlook sub"),
                TemperatureUnit::Celsius,
            )
            .as_deref(),
            Some("20° / 10°")
        );
        let card_f = build_outlook_temp_card(&block, TemperatureUnit::Fahrenheit, Locale::En, None);
        assert_eq!(
            high_low_range(
                card_f.value.as_deref().expect("outlook value"),
                card_f.sub.as_deref().expect("outlook sub"),
                TemperatureUnit::Fahrenheit,
            )
            .as_deref(),
            Some("69° / 51°")
        );
    }

    #[test]
    fn evening_weather_outlook_non_finite_matches_format_temperature() {
        for raw in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for unit in [TemperatureUnit::Celsius, TemperatureUnit::Fahrenheit] {
                let expected = super::format_temperature(raw, unit);
                let token = super::format_outlook_celsius_token(raw, unit);
                assert_eq!(token, expected);
                assert_eq!(convert_degree_copy(&token, unit), expected);
            }
        }
    }

    #[test]
    fn precip_mini_chart_handles_nan_without_panicking_or_fake_peak() {
        use gm_core::briefing::{WeatherAsOf, WeatherHourly, WeatherHourlyPoint, WeatherUnits};
        use gm_core::format::WeatherYScale;
        use std::collections::BTreeMap;

        let hourly = WeatherHourly {
            start: "08:00".into(),
            past: 0,
            snow: false,
            wet_threshold_pct: 40.0,
            units: WeatherUnits {
                temperature: "°C".into(),
                precipitation: "%".into(),
                aqi: "US".into(),
            },
            y_scale: WeatherYScale {
                max: 20,
                mid: 15,
                min: 10,
            },
            periods: vec![],
            sun: vec![],
            night: vec![],
            links: BTreeMap::new(),
            as_of: WeatherAsOf::default(),
            air_now: None,
            points: vec![
                WeatherHourlyPoint {
                    index: 0,
                    time: "08:00".into(),
                    past: false,
                    temperature_c: 15.0,
                    temperature_rounded: 15,
                    precip_prob_pct: f64::NAN,
                    wet: false,
                    aqi: None,
                },
                WeatherHourlyPoint {
                    index: 1,
                    time: "09:00".into(),
                    past: false,
                    temperature_c: 16.0,
                    temperature_rounded: 16,
                    precip_prob_pct: 65.0,
                    wet: true,
                    aqi: None,
                },
                WeatherHourlyPoint {
                    index: 2,
                    time: "10:00".into(),
                    past: false,
                    temperature_c: 17.0,
                    temperature_rounded: 17,
                    precip_prob_pct: f64::INFINITY,
                    wet: false,
                    aqi: None,
                },
            ],
        };
        let theme = gm_ui::theme::Appearance::default().resolve(false);
        let _el = super::render_precip_mini_chart(
            "test-precip",
            &hourly,
            false,
            theme.weather_tiles.precip_accent,
            &theme,
            Locale::En,
            true,
        );

        // Also verify all-NaN points renders cleanly with peak_idx == None.
        let mut all_nan = hourly;
        for p in &mut all_nan.points {
            p.precip_prob_pct = f64::NAN;
            p.wet = false;
        }
        let _el2 = super::render_precip_mini_chart(
            "test-precip-nan",
            &all_nan,
            false,
            theme.weather_tiles.precip_accent,
            &theme,
            Locale::En,
            true,
        );
    }

    #[test]
    fn hourly_label_indices_respect_wide_grid_minimum_spacing() {
        let wide = pick_hourly_label_indices(18, &[1, 2, 16], true);
        for pair in wide.windows(2) {
            let gap = ((pair[1] as f32 + 0.5) - (pair[0] as f32 + 0.5)) / 18.0;
            assert!(
                gap >= 0.22 - 1e-4,
                "wide_grid labels too close: indices {wide:?}, gap={gap}"
            );
        }
    }

    #[test]
    fn precip_bar_alpha_is_continuous_and_strictly_monotonic() {
        let a0 = super::precip_bar_alpha(0.0);
        let a100 = super::precip_bar_alpha(100.0);
        assert!((a0 - 0.16).abs() < 1e-6, "expected 0.16 at 0%, got {a0}");
        assert!((a100 - 1.0).abs() < 1e-6, "expected 1.0 at 100%, got {a100}");
        let mut prev = a0;
        for pct in 1..=100 {
            let cur = super::precip_bar_alpha(pct as f64);
            assert!(
                cur > prev,
                "alpha must strictly increase: pct={pct}, prev={prev}, cur={cur}"
            );
            assert!(
                cur - prev <= 0.025,
                "alpha jumped too far at pct={pct}: delta={}",
                cur - prev
            );
            prev = cur;
        }
    }
}
