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
use gm_ui::theme::{Locale as UiLocale, StyleKind, Theme, WeatherTileKind};
use gm_ui::widgets::{
    Badge, BadgeTone, SurfaceCard, attach_flat_notched_frame, attach_notched_frame,
};
use rune::a11y::Action as A11yAction;
use rune::{Color, Cursor, El, LineCap, Shape, canvas_with, col, el, row, spacer, text};

use crate::state::{BriefingAction, is_safe_external_url, tr, tr_or};

/// Viewport breakpoint (logical points) where the 3 pastel weather cards stack to 1 column.
pub const WEATHER_GRID_BREAKPOINT: f32 = 760.0;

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
    if unit == TemperatureUnit::Celsius {
        return input.to_string();
    }
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        let is_neg = chars[i] == '-' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
        if is_neg || chars[i].is_ascii_digit() {
            if is_neg {
                i += 1;
            }
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len() && chars[i] == '°' {
                let num_str: String = chars[start..i].iter().collect();
                if let Ok(c_val) = num_str.parse::<f64>() {
                    let f_val = celsius_to_fahrenheit(c_val).round() as i32;
                    out.push_str(&format!("{f_val}°"));
                    i += 1;
                    if i < chars.len() && chars[i] == 'C' {
                        out.push('F');
                        i += 1;
                    }
                    continue;
                }
            }
            for &ch in &chars[start..i] {
                out.push(ch);
            }
        } else {
            out.push(chars[i]);
            i += 1;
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

/// Selects `count` evenly spaced point indices in `0..n`, optionally forcing `must_include`
/// (e.g. peak temperature or peak rain hour) into its nearest slot so labels never overlap.
fn sample_indices(n: usize, count: usize, must_include: Option<usize>) -> Vec<usize> {
    if n == 0 || count == 0 {
        return Vec::new();
    }
    if n <= count {
        return (0..n).collect();
    }
    let mut picks: Vec<usize> = (0..count)
        .map(|slot| {
            if count == 1 {
                0
            } else {
                ((slot * (n - 1)) + (count - 1) / 2) / (count - 1)
            }
        })
        .collect();
    picks.sort_unstable();
    picks.dedup();
    if let Some(target) = must_include
        && target < n
        && !picks.contains(&target)
        && let Some((nearest_slot, _)) = picks
            .iter()
            .enumerate()
            .min_by_key(|(_, idx)| idx.abs_diff(target))
    {
        picks[nearest_slot] = target;
        // Maintain comfortable spacing from immediate neighbors when series is long enough
        let min_gap = if n >= 15 { 3 } else { 2 };
        if nearest_slot + 1 < picks.len()
            && picks[nearest_slot + 1] < target + min_gap
            && target + min_gap < n
        {
            let upper_bound = if nearest_slot + 2 < picks.len() {
                picks[nearest_slot + 2].saturating_sub(2)
            } else {
                n - 1
            };
            if target + min_gap <= upper_bound {
                picks[nearest_slot + 1] = target + min_gap;
            }
        }
        if nearest_slot > 0 && picks[nearest_slot - 1] + min_gap > target && target >= min_gap {
            let lower_bound = if nearest_slot >= 2 {
                picks[nearest_slot - 2] + 2
            } else {
                0
            };
            if target - min_gap >= lower_bound {
                picks[nearest_slot - 1] = target - min_gap;
            }
        }
        picks.sort_unstable();
        picks.dedup();
    }
    picks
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

/// Renders the quiet forecast / AQI freshness caption when timestamps are present.
fn render_weather_as_of(
    hourly: Option<&WeatherHourly>,
    theme: &Theme,
    locale: Locale,
) -> Option<El> {
    let mut meta_parts = Vec::new();
    if let Some(h) = hourly {
        if let Some(fc) = &h.as_of.forecast {
            let s = if fc.stale {
                format!(
                    "{} {} ({})",
                    tr_or(locale, "Forecast", "预报"),
                    fc.time,
                    tr_or(locale, "stale", "较旧")
                )
            } else {
                format!("{} {}", tr_or(locale, "Forecast", "预报"), fc.time)
            };
            meta_parts.push(s);
        }
        if let Some(air) = &h.as_of.air {
            let s = if air.stale {
                format!("AQI {} ({})", air.time, tr_or(locale, "stale", "较旧"))
            } else {
                format!("AQI {}", air.time)
            };
            meta_parts.push(s);
        }
    }

    if meta_parts.is_empty() {
        return None;
    }

    Some(
        text(meta_parts.join(" · "))
            .font(theme.font_caption())
            .color(theme.muted)
            .w_full()
            .min_w(0.0)
            .wrap(),
    )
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
        stack = stack.child(
            SurfaceCard::new(theme)
                .padding(10.0)
                .gap(4.0)
                .shadow(false)
                .accent_bar(theme.warning)
                .build_with(
                    row()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(8.0)
                        .child(
                            Badge::new(&tr_or(locale, "Warning", "预警"), theme, ui_locale)
                                .tone(BadgeTone::Warning)
                                .build(),
                        )
                        .child(
                            text(warning)
                                .font(theme.font_body_strong())
                                .color(theme.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                )
                .w_full(),
        );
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
            !det.is_empty() && (det.contains(wear_trimmed) || wear_trimmed.contains(det))
        });
    if !wear_trimmed.is_empty() && !wear_duplicated {
        stack = stack.child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(8.0)
                .px(2.0)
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
                ),
        );
    }

    // Optional quiet forecast / AQI freshness caption
    if let Some(meta) = render_weather_as_of(block.hourly.as_ref(), theme, locale) {
        stack = stack.child(meta);
    }

    // 3-column pastel weather card grid (>= 760pt) or 1-column stack (< 760pt)
    if !visible_cards.is_empty() {
        let cols = visible_cards.len().clamp(1, 3);
        let mut grid = if wide_grid {
            el().w_full().min_w(0.0).equal_columns(cols).gap(14.0)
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
                unit,
                theme,
                locale,
                ui_locale,
                reduced_motion,
                on_action.clone(),
            ));
        }
        stack = stack.child(grid);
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
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);

    // Optional extreme alert banner above the 3 pastel cards
    if !block.alert_text.trim().is_empty() {
        stack = stack.child(
            SurfaceCard::new(theme)
                .padding(10.0)
                .gap(4.0)
                .shadow(false)
                .accent_bar(theme.warning)
                .build_with(
                    row()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(8.0)
                        .child(
                            Badge::new(&tr_or(locale, "Alert", "提醒"), theme, ui_locale)
                                .tone(BadgeTone::Warning)
                                .build(),
                        )
                        .child(
                            text(&block.alert_text)
                                .font(theme.font_body_strong())
                                .color(theme.ink)
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        ),
                )
                .w_full(),
        );
    }

    // Optional quiet forecast / AQI freshness caption
    if let Some(meta) = render_weather_as_of(block.hourly.as_ref(), theme, locale) {
        stack = stack.child(meta);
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

    let high_str = format_temperature(block.high_c, unit);
    let low_str = format_temperature(block.low_c, unit);
    let temp_sub = format!(
        "{} · {} {low_str}",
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
    let temp_card = WeatherCard {
        kind: "temperature".to_string(),
        label: tr_or(locale, "Temperature", "气温"),
        icon: "thermometer".to_string(),
        style: if block.tone.eq_ignore_ascii_case("warm") {
            "temperature warm".to_string()
        } else {
            "temperature cool".to_string()
        },
        value: Some(high_str),
        sub: Some(temp_sub),
        raw_value: None,
        detail: temp_detail_parts.join(" · "),
        aqi_level: None,
        aqi_label: None,
        aqi_now: None,
        source: forecast_src.clone(),
    };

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

    let cols = cards.len().clamp(1, 3);
    let mut grid = if wide_grid {
        el().w_full().min_w(0.0).equal_columns(cols).gap(14.0)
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
            unit,
            theme,
            locale,
            ui_locale,
            reduced_motion,
            on_action.clone(),
        ));
    }

    stack.child(grid)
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

/// Renders the rounded pastel source pill (`Open-Meteo ↗` / `WAQI ↗`) in the top-right corner of
/// each pastel weather card.
#[allow(clippy::too_many_arguments)]
fn render_source_pill<S: 'static>(
    key: &str,
    src: &WeatherSource,
    tile_bg: Color,
    accent: Color,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let label_txt = if src.stale {
        format!("{} ({}) ↗", src.name, tr_or(locale, "stale", "较旧"))
    } else {
        format!("{} ↗", src.name)
    };
    let pill_txt = text(&label_txt)
        .font(theme.font_badge(ui_locale))
        .color(accent);

    let frame = match theme.style {
        StyleKind::Soft => el()
            .px(10.0)
            .py(4.0)
            .fill(tile_bg)
            .border(1.0, accent.alpha(0.36))
            .radius(999.0)
            .child(pill_txt),
        StyleKind::Pixel => attach_flat_notched_frame(
            el().px(9.0 + theme.pixel_unit).py(3.5 + theme.pixel_unit),
            tile_bg,
            accent.alpha(0.68),
            theme.pixel_unit,
        )
        .child(pill_txt),
    };

    if is_safe_external_url(&src.url) {
        let url_press = src.url.clone();
        let url_a11y = src.url.clone();
        let cb_press = on_action.clone();
        let cb_a11y = on_action;
        frame
            .key(key)
            .role("button")
            .label(label_txt)
            .focusable(true)
            .hit()
            .cursor(Cursor::Pointer)
            .hover_brightness(1.05)
            .focus_ring(2.0, 1.0, theme.focus_ring)
            .on_press(move |s: &mut S| {
                cb_press(s, BriefingAction::OpenExternalUrl(url_press.clone()));
            })
            .on_a11y_action(move |s: &mut S, _k: &str, action: A11yAction, _| {
                if action == A11yAction::Click {
                    cb_a11y(s, BriefingAction::OpenExternalUrl(url_a11y.clone()));
                    true
                } else {
                    false
                }
            })
    } else {
        frame.key(key)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_pastel_weather_card<S: 'static>(
    key: &str,
    card: &WeatherCard,
    tile_kind: WeatherTileKind,
    chart_kind: Option<MiniChartKind>,
    hourly: Option<&WeatherHourly>,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    _reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let (tile_bg, accent) = theme.weather_tiles.pair(tile_kind);
    let is_temp = card.kind == "temperature";

    let mut body = col().w_full().min_w(0.0).grow(1.0).gap(10.0);

    // 1. Top row: drawn vector icon + localized UPPERCASE label + Open-Meteo ↗ / WAQI ↗ pill
    let canonical_label = match card.kind.as_str() {
        "temperature" => tr_or(locale, "Temperature", "气温"),
        "precipitation" => tr_or(locale, "Precipitation", "降水"),
        "air" => tr_or(locale, "Air quality", "空气质量"),
        _ => tr(locale, &card.label),
    };
    let label_upper = if locale == Locale::En {
        canonical_label.to_uppercase()
    } else {
        canonical_label
    };
    let mut top = row()
        .w_full()
        .items_center()
        .gap(7.0)
        .child(weather_card_icon(&card.kind, accent))
        .child(
            text(&label_upper)
                .font(theme.font_eyebrow(ui_locale))
                .color(accent)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    if let Some(src) = &card.source
        && !src.name.trim().is_empty()
    {
        top = top.child(render_source_pill(
            &format!("{key}-src"),
            src,
            tile_bg,
            accent,
            theme,
            locale,
            ui_locale,
            on_action,
        ));
    }
    body = body.child(top);

    // 2. Hero serif headline (`18°`, `Dry until 15:00`, `Good`) + sub-headline
    let mut headline_group = col().w_full().min_w(0.0).gap(4.0);
    if let Some(val) = &card.value {
        let display_val = if is_temp {
            convert_degree_copy(val, unit)
        } else {
            localize_weather_ui_token(val, locale)
        };
        let char_len = display_val.chars().count();
        let display_sz = if char_len <= 5 {
            42.0
        } else if char_len <= 11 {
            34.0
        } else {
            28.0
        };
        headline_group = headline_group.child(
            text(&display_val)
                .key(format!("{key}-val"))
                .font(theme.font_display(ui_locale, display_sz))
                .color(accent)
                .wrap(),
        );
    }
    if let Some(sub) = &card.sub
        && !sub.trim().is_empty()
    {
        let display_sub = if is_temp {
            convert_degree_copy(sub, unit)
        } else {
            localize_weather_ui_token(sub, locale)
        };
        headline_group = headline_group.child(
            text(&display_sub)
                .font(theme.font_body_strong())
                .color(accent)
                .wrap(),
        );
    }
    body = body.child(headline_group);

    // 3. Friendly prose detail
    if !card.detail.trim().is_empty() {
        body = body.child(
            text(&card.detail)
                .font(theme.font_body())
                .color(theme.ink)
                .wrap(),
        );
    }

    // Push mini-charts to align cleanly across the bottom of the 3 equal-height cards!
    body = body.child(spacer());

    // 4. Dedicated hourly mini-chart matching `assets/readme/weather.png`
    if let (Some(h), Some(ck)) = (hourly, chart_kind)
        && !h.points.is_empty()
    {
        let mini = match ck {
            MiniChartKind::Temperature => render_temp_mini_chart(
                &format!("{key}-chart"),
                h,
                unit,
                accent,
                theme,
                locale,
                ui_locale,
            ),
            MiniChartKind::Precipitation => render_precip_mini_chart(
                &format!("{key}-chart"),
                h,
                accent,
                theme,
                locale,
                ui_locale,
            ),
            MiniChartKind::AirQuality => {
                render_aqi_mini_chart(&format!("{key}-chart"), h, accent, theme, locale, ui_locale)
            }
        };
        body = body.child(mini);
    }

    // Wrap in lush pastel container (Soft rounded tinted card or Pixel notched 3D bevel keeping pastel wash!)
    let pad = 16.0;
    match theme.style {
        StyleKind::Soft => col()
            .key(key)
            .w_full()
            .min_w(0.0)
            .padding(pad)
            .fill(tile_bg)
            .border(1.0, accent.alpha(if theme.is_night { 0.30 } else { 0.22 }))
            .radius(16.0)
            .child(body),
        StyleKind::Pixel => attach_notched_frame(
            col()
                .key(key)
                .w_full()
                .min_w(0.0)
                .padding(pad + theme.pixel_unit),
            tile_bg,
            if theme.is_night {
                accent.alpha(0.32)
            } else {
                Color::WHITE.alpha(0.85)
            },
            accent.alpha(0.24),
            theme.outline,
            theme.drop_shadow,
            theme.pixel_unit,
            true,
        )
        .child(
            col()
                .key("card-body")
                .w_full()
                .min_w(0.0)
                .grow(1.0)
                .child(body),
        ),
    }
}

// ---------------------------------------------------------------------------
// Dedicated Mini-Chart 1: Hourly Temperature Curve
// ---------------------------------------------------------------------------

fn render_temp_mini_chart(
    key_prefix: &str,
    hourly: &WeatherHourly,
    unit: TemperatureUnit,
    accent: Color,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
) -> El {
    let n = hourly.points.len();
    let display_temps: Vec<f64> = hourly
        .points
        .iter()
        .map(|pt| temp_in_unit(pt.temperature_c, unit))
        .collect();
    let rounded_temps: Vec<i32> = display_temps.iter().map(|t| t.round() as i32).collect();
    let y_scale = compute_weather_y_scale(&rounded_temps).unwrap_or(hourly.y_scale);

    let max_idx = display_temps
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let label_indices = sample_indices(n, 6, Some(max_idx));

    // Top row of degree labels (`11°  13°  16°  20°C  15°  13°`) aligned directly above sampled points
    let mut top_labels = el().w_full().h(18.0);
    for &i in &label_indices {
        let cx_frac = (i as f32 + 0.5) / n as f32;
        let is_past = hourly.points[i].past;
        let is_peak = i == max_idx;
        let lbl = if is_peak {
            format!("{}{}", rounded_temps[i], unit.symbol())
        } else {
            format!("{}°", rounded_temps[i])
        };
        // Keep >= 4.5:1 opaque ink on all historical & future temp labels (dashed curve signals past).
        let col_fg = if is_past { theme.muted } else { accent };
        top_labels = top_labels.child(positioned_tick_label(
            &format!("{key_prefix}-t-{i}"),
            &lbl,
            cx_frac,
            theme.font_badge(ui_locale),
            col_fg,
        ));
    }

    // Paint data for canvas
    let points_data: Vec<(f64, bool)> = display_temps
        .iter()
        .zip(hourly.points.iter())
        .map(|(&t, p)| (t, p.past))
        .collect();
    let night_spans: Vec<(f32, f32)> = hourly
        .night
        .iter()
        .map(|ns| (ns.start as f32, ns.end as f32))
        .collect();
    let dot_indices = label_indices.clone();
    let is_pixel = theme.is_pixel();
    let is_night = theme.is_night;
    let chart_h = 84.0_f32;

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 4.0 || h <= 4.0 || points_data.is_empty() {
            return Shape::new();
        }
        let n_pts = points_data.len();
        let pad_l = 8.0_f32;
        let pad_r = 8.0_f32;
        let pad_t = 12.0_f32;
        let pad_b = 10.0_f32;
        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_h = (h - pad_t - pad_b).max(1.0);
        let plot_bottom = pad_t + plot_h;
        let step_x = plot_w / n_pts as f32;

        let mut shape = Shape::with_capacity(n_pts * 4 + 24);

        // 1. Night shading bands
        let night_fill = accent.alpha(if is_night { 0.22 } else { 0.11 });
        for &(start, end) in &night_spans {
            let x0 = pad_l + (start / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            let x1 = pad_l + (end / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            if x1 > x0 + 0.5 {
                shape = shape.rect([x0, pad_t - 4.0, x1 - x0, plot_h + 6.0], night_fill);
            }
        }

        // 2. Compute polyline coordinates
        let pts: Vec<[f32; 2]> = points_data
            .iter()
            .enumerate()
            .map(|(i, &(temp, _))| {
                let norm = normalize_weather_y(temp, y_scale) as f32;
                let cx = pad_l + (i as f32 + 0.5) * step_x;
                let cy = pad_t + (1.0 - norm) * plot_h;
                [cx, cy]
            })
            .collect();

        // 3. Subtle translucent area wash under future curve
        let first_future = points_data.iter().position(|p| !p.1).unwrap_or(0);
        if pts.len().saturating_sub(first_future) >= 2 {
            let slice = &pts[first_future..];
            let mut poly = Vec::with_capacity(slice.len() + 2);
            poly.push([slice[0][0], plot_bottom]);
            poly.extend_from_slice(slice);
            poly.push([slice[slice.len() - 1][0], plot_bottom]);
            shape = shape.fill(poly, accent.alpha(0.07));
        }

        // 4. Curve segments: dashed for past hours, solid for current/future hours
        let cap = if is_pixel {
            LineCap::Square
        } else {
            LineCap::Round
        };
        for i in 0..pts.len().saturating_sub(1) {
            let seg_past = points_data[i].1 && points_data[i + 1].1;
            if seg_past || points_data[i].1 {
                shape = draw_dashed_segment(
                    shape,
                    pts[i],
                    pts[i + 1],
                    2.0,
                    cap,
                    accent.alpha(0.48),
                    3.0,
                    3.5,
                );
            } else {
                shape = shape.segment(pts[i], pts[i + 1], 2.25, cap, accent);
            }
        }

        // 5. Crisp dots at sampled label indices
        for &idx in &dot_indices {
            if let Some(&p) = pts.get(idx) {
                let is_past = points_data[idx].1;
                let sz = if is_past { 5.5 } else { 6.5 };
                let r = if is_pixel { 0.0 } else { sz * 0.5 };
                let c = if is_past { accent.alpha(0.50) } else { accent };
                shape = shape.rounded_rect([p[0] - sz * 0.5, p[1] - sz * 0.5, sz, sz], r, c);
            }
        }

        // 6. Clean horizontal baseline rule
        shape = shape.segment(
            [pad_l, plot_bottom + 4.0],
            [pad_l + plot_w, plot_bottom + 4.0],
            1.0,
            LineCap::Butt,
            accent.alpha(0.24),
        );

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(top_labels)
        .child(canvas)
        .child(render_sun_hour_axis(
            key_prefix, hourly, accent, theme, ui_locale,
        ))
        .child(render_period_footer(hourly, accent, theme, locale))
}

// ---------------------------------------------------------------------------
// Dedicated Mini-Chart 2: Pastel Lavender Precipitation Bars
// ---------------------------------------------------------------------------

fn render_precip_mini_chart(
    key_prefix: &str,
    hourly: &WeatherHourly,
    accent: Color,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
) -> El {
    let n = hourly.points.len();
    let peak_idx = hourly
        .points
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.precip_prob_pct.total_cmp(&b.1.precip_prob_pct))
        .map(|(i, _)| i)
        .unwrap_or(0);

    let bars_data: Vec<(f64, bool, bool)> = hourly
        .points
        .iter()
        .map(|p| (p.precip_prob_pct, p.wet, p.past))
        .collect();
    let night_spans: Vec<(f32, f32)> = hourly
        .night
        .iter()
        .map(|ns| (ns.start as f32, ns.end as f32))
        .collect();
    let wet_thresh = hourly.wet_threshold_pct;
    let warm_guide = theme.warm.alpha(0.45);
    let is_pixel = theme.is_pixel();
    let is_night = theme.is_night;
    let chart_h = 84.0_f32;

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 4.0 || h <= 4.0 || bars_data.is_empty() {
            return Shape::new();
        }
        let n_pts = bars_data.len();
        let pad_l = 8.0_f32;
        let pad_r = 8.0_f32;
        let pad_t = 8.0_f32;
        let pad_b = 6.0_f32;
        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_h = (h - pad_t - pad_b).max(1.0);
        let plot_bottom = pad_t + plot_h;
        let step_x = plot_w / n_pts as f32;

        let mut shape = Shape::with_capacity(n_pts * 2 + 24);

        // 1. Night shading bands
        let night_fill = accent.alpha(if is_night { 0.22 } else { 0.10 });
        for &(start, end) in &night_spans {
            let x0 = pad_l + (start / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            let x1 = pad_l + (end / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            if x1 > x0 + 0.5 {
                shape = shape.rect([x0, pad_t, x1 - x0, plot_h], night_fill);
            }
        }

        // 2. Dashed wet-threshold horizontal guide line matching `assets/readme/weather.png`
        let thresh_y = plot_bottom - ((wet_thresh as f32 / 100.0).clamp(0.15, 0.85)) * plot_h;
        shape = draw_dashed_segment(
            shape,
            [pad_l, thresh_y],
            [pad_l + plot_w, thresh_y],
            1.0,
            LineCap::Butt,
            warm_guide,
            3.0,
            4.0,
        );

        // 3. Pastel lavender hourly bars
        let bar_w = (step_x * 0.62).clamp(3.5, 14.0);
        let bar_r = if is_pixel { 0.0 } else { 2.5 };
        for (i, &(precip, wet, past)) in bars_data.iter().enumerate() {
            let frac = (precip as f32 / 100.0).clamp(0.0, 1.0);
            let bh = (frac * plot_h * 0.92).max(2.5);
            let cx = pad_l + (i as f32 + 0.5) * step_x;
            let col_bar = if past {
                accent.alpha(0.22)
            } else if wet || precip >= wet_thresh {
                accent
            } else if precip >= 15.0 {
                accent.alpha(0.45)
            } else {
                accent.alpha(0.22)
            };
            shape = shape.rounded_rect_corners(
                [cx - bar_w * 0.5, plot_bottom - bh, bar_w, bh],
                [bar_r, bar_r, 0.0, 0.0],
                col_bar,
            );
        }

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    // Percentage labels directly below the bars (`10%  30%  65%  25%`), always including peak!
    let pct_indices = sample_indices(n, 4, Some(peak_idx));
    let mut pct_row = el().w_full().h(18.0);
    for &i in &pct_indices {
        let pct = hourly.points[i].precip_prob_pct.round() as i32;
        let is_peak = i == peak_idx;
        let is_wet = hourly.points[i].wet || hourly.points[i].precip_prob_pct >= wet_thresh;
        if pct == 0 && !is_peak {
            continue;
        }
        let cx_frac = (i as f32 + 0.5) / n as f32;
        let lbl = format!("{pct}%");
        // Keep >= 4.5:1 opaque ink on all precipitation % labels (lighter bars signal non-peak/past).
        let fg = if is_peak || is_wet {
            accent
        } else {
            theme.muted
        };
        pct_row = pct_row.child(positioned_tick_label(
            &format!("{key_prefix}-p-{i}"),
            &lbl,
            cx_frac,
            theme.font_badge(ui_locale),
            fg,
        ));
    }

    let baseline = el().a11y_hidden().w_full().h(1.0).fill(accent.alpha(0.24));

    col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(canvas)
        .child(pct_row)
        .child(baseline)
        .child(render_sun_hour_axis(
            key_prefix, hourly, accent, theme, ui_locale,
        ))
        .child(render_period_footer(hourly, accent, theme, locale))
}

// ---------------------------------------------------------------------------
// Dedicated Mini-Chart 3: Pastel Mint Hourly AQI Curve
// ---------------------------------------------------------------------------

fn render_aqi_mini_chart(
    key_prefix: &str,
    hourly: &WeatherHourly,
    accent: Color,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
) -> El {
    let n = hourly.points.len();
    let has_aqi = hourly.points.iter().any(|p| p.aqi.is_some());
    if !has_aqi {
        return col()
            .key(key_prefix)
            .w_full()
            .gap(6.0)
            .child(
                text(tr_or(
                    locale,
                    "Hourly AQI trend unavailable",
                    "暂无逐小时空气质量曲线",
                ))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
            )
            .child(render_period_footer(hourly, accent, theme, locale));
    }

    let aqi_vals: Vec<Option<f64>> = hourly.points.iter().map(|p| p.aqi).collect();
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
    let label_indices = sample_indices(n, 6, peak_idx);

    // Top row of numeric AQI labels (`24  30  35  29  25  23`)
    let mut top_labels = el().w_full().h(18.0);
    for &i in &label_indices {
        if let Some(v) = aqi_vals[i] {
            let cx_frac = (i as f32 + 0.5) / n as f32;
            let is_past = hourly.points[i].past;
            let lbl = format!("{}", v.round() as i32);
            // Keep >= 4.5:1 opaque ink on past & future AQI labels (dashed line signals past).
            let fg = if is_past { theme.muted } else { accent };
            top_labels = top_labels.child(positioned_tick_label(
                &format!("{key_prefix}-a-{i}"),
                &lbl,
                cx_frac,
                theme.font_badge(ui_locale),
                fg,
            ));
        }
    }

    let points_data: Vec<(Option<f64>, bool)> =
        hourly.points.iter().map(|p| (p.aqi, p.past)).collect();
    let night_spans: Vec<(f32, f32)> = hourly
        .night
        .iter()
        .map(|ns| (ns.start as f32, ns.end as f32))
        .collect();
    let dot_indices = label_indices.clone();
    let aqi_bands = theme.weather_tiles.aqi_bands;
    let is_pixel = theme.is_pixel();
    let is_night = theme.is_night;
    let chart_h = 84.0_f32;

    let canvas = canvas_with(move |[w, h], _| {
        if w <= 4.0 || h <= 4.0 || points_data.is_empty() {
            return Shape::new();
        }
        let n_pts = points_data.len();
        let pad_l = 8.0_f32;
        let pad_r = 8.0_f32;
        let pad_t = 12.0_f32;
        let pad_b = 10.0_f32;
        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_h = (h - pad_t - pad_b).max(1.0);
        let plot_bottom = pad_t + plot_h;
        let step_x = plot_w / n_pts as f32;

        let mut shape = Shape::with_capacity(n_pts * 4 + 24);

        // 1. Night shading bands
        let night_fill = accent.alpha(if is_night { 0.22 } else { 0.10 });
        for &(start, end) in &night_spans {
            let x0 = pad_l + (start / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            let x1 = pad_l + (end / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            if x1 > x0 + 0.5 {
                shape = shape.rect([x0, pad_t - 4.0, x1 - x0, plot_h + 6.0], night_fill);
            }
        }

        // 2. Compute valid AQI coordinates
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

        // 3. Curve segments (dashed past, solid mint future)
        let cap = if is_pixel {
            LineCap::Square
        } else {
            LineCap::Round
        };
        for i in 0..coords.len().saturating_sub(1) {
            if let (Some(p0), Some(p1)) = (coords[i], coords[i + 1]) {
                if points_data[i].1 {
                    shape =
                        draw_dashed_segment(shape, p0, p1, 2.0, cap, accent.alpha(0.48), 3.0, 3.5);
                } else {
                    shape = shape.segment(p0, p1, 2.25, cap, accent);
                }
            }
        }

        // 4. Color-coded `aqi_bands` dots at sampled indices
        for &idx in &dot_indices {
            if let (Some(p), Some(v)) = (coords.get(idx).copied().flatten(), points_data[idx].0) {
                let is_past = points_data[idx].1;
                let band_col = aqi_bands[aqi_band_index(v)];
                let c = if is_past {
                    band_col.alpha(0.55)
                } else {
                    band_col
                };
                let sz = if is_past { 5.5 } else { 6.5 };
                let r = if is_pixel { 0.0 } else { sz * 0.5 };
                shape = shape.rounded_rect([p[0] - sz * 0.5, p[1] - sz * 0.5, sz, sz], r, c);
            }
        }

        // 5. Baseline hairline
        shape = shape.segment(
            [pad_l, plot_bottom + 4.0],
            [pad_l + plot_w, plot_bottom + 4.0],
            1.0,
            LineCap::Butt,
            accent.alpha(0.24),
        );

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(4.0)
        .child(top_labels)
        .child(canvas)
        .child(render_sun_hour_axis(
            key_prefix, hourly, accent, theme, ui_locale,
        ))
        .child(render_period_footer(hourly, accent, theme, locale))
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
    let box_w = 56.0_f32;
    let half = box_w * 0.5;
    let (left_frac, dx) = if cx_frac < 0.09 {
        (0.0, 0.0)
    } else if cx_frac > 0.91 {
        (1.0, -box_w)
    } else {
        (cx_frac, -half)
    };
    el().key(key)
        .w(box_w)
        .center()
        .pin(None, Some(0.0), None, None)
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
        ("明天傍晚", Locale::ZhCn) | ("Tomorrow evening", Locale::ZhCn) => {
            "明天傍晚".to_string()
        }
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
    ui_locale: UiLocale,
) -> El {
    let n = hourly.points.len().max(1);
    let mut placed: Vec<(f32, Option<bool>, String, Color)> = Vec::new();

    // 1. Priority markers: sunrise & sunset (drawn vector icon + time so Pixel never shows tofu)
    for sun in &hourly.sun {
        let frac = (sun.offset as f32 / n as f32).clamp(0.04, 0.96);
        let is_sunrise = sun.kind == "sunrise";
        let col_c = if is_sunrise && (sun.offset as usize) < hourly.past {
            theme.muted
        } else {
            accent
        };
        placed.push((frac, Some(is_sunrise), sun.time.clone(), col_c));
    }

    // 2. Key evenly-spaced hour ticks that don't collide with sun markers
    for idx in [3usize, 6, 9, 12, 15] {
        if idx >= hourly.points.len() {
            continue;
        }
        let frac = (idx as f32 + 0.5) / n as f32;
        if placed.iter().any(|(pf, _, _, _)| (pf - frac).abs() < 0.14) {
            continue;
        }
        let lbl = compact_hour_label(&hourly.points[idx].time);
        placed.push((frac, None, lbl, theme.muted));
    }

    let mut strip = el().w_full().h(18.0);
    for (idx, (frac, sun_icon, lbl, col_c)) in placed.into_iter().enumerate() {
        let box_w = 56.0_f32;
        let half = box_w * 0.5;
        let (left_frac, dx) = if frac < 0.09 {
            (0.0, 0.0)
        } else if frac > 0.91 {
            (1.0, -box_w)
        } else {
            (frac, -half)
        };
        let mut inner = row().items_center().gap(3.0);
        if let Some(is_sunrise) = sun_icon {
            inner = inner.child(sun_marker_icon(is_sunrise, col_c));
        }
        inner = inner.child(text(&lbl).font(theme.font_badge(ui_locale)).color(col_c));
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

/// Renders the 3-column period footer (`This morning | This afternoon | This evening`) with
/// delicate hairline dividers matching `assets/readme/weather.png`.
fn render_period_footer(
    hourly: &WeatherHourly,
    accent: Color,
    theme: &Theme,
    locale: Locale,
) -> El {
    let defaults = [
        tr_or(locale, "This morning", "今天上午"),
        tr_or(locale, "This afternoon", "今天下午"),
        tr_or(locale, "This evening", "今天傍晚"),
    ];
    let p0 = hourly
        .periods
        .first()
        .filter(|s| !s.trim().is_empty())
        .map(|s| localize_weather_ui_token(s, locale))
        .unwrap_or_else(|| defaults[0].clone());
    let p1 = hourly
        .periods
        .get(1)
        .filter(|s| !s.trim().is_empty())
        .map(|s| localize_weather_ui_token(s, locale))
        .unwrap_or_else(|| defaults[1].clone());
    let p2 = hourly
        .periods
        .get(2)
        .filter(|s| !s.trim().is_empty())
        .map(|s| localize_weather_ui_token(s, locale))
        .unwrap_or_else(|| defaults[2].clone());

    let divider = || el().a11y_hidden().w(1.0).h(12.0).fill(accent.alpha(0.24));

    let cell = |label: String| {
        el().grow(1.0)
            .min_w(0.0)
            .center()
            .child(text(label).font(theme.font_caption()).color(theme.ink))
    };

    row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .pt(2.0)
        .gap(4.0)
        .child(cell(p0))
        .child(divider())
        .child(cell(p1))
        .child(divider())
        .child(cell(p2))
}
