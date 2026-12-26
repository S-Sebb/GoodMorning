//! Native Rune hourly weather, precipitation, and AQI chart (`gm_briefing::weather_chart`).
//!
//! Renders [`WeatherBlock`] and [`OutlookBlock`] using Rune vector primitives (`canvas_with` +
//! `Shape`), driven by `gm_ui::Theme::chart` tokens and `gm_core::format::compute_weather_y_scale`.

use gm_core::appearance::Locale;
use gm_core::briefing::{OutlookBlock, WeatherBlock, WeatherCard, WeatherHourly};
use gm_core::format::{
    TemperatureUnit, celsius_to_fahrenheit, compute_weather_y_scale, format_temperature,
    normalize_weather_y,
};
use gm_ui::theme::{Locale as UiLocale, Theme};
use gm_ui::widgets::{
    Badge, BadgeTone, ButtonKind, SegmentOption, SegmentedControl, SurfaceCard, TactileButton,
};
use rune::{Color, El, LineCap, Shape, canvas_with, col, el, row, spacer, text};

use crate::state::{BriefingAction, BriefingViewState, is_safe_external_url, tr, tr_or};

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

/// Linearly blends two colors by `t` in `0.0..=1.0`.
fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

fn aqi_badge_tone(level: u8) -> BadgeTone {
    match level {
        0 => BadgeTone::Success,
        1 => BadgeTone::Warning,
        _ => BadgeTone::Danger,
    }
}

/// Renders a Morning [`WeatherBlock`] (deduplicated warning/wear banners, balanced summary tiles,
/// and native 18-hour vector chart with °C | °F segmented toggle).
#[allow(clippy::too_many_arguments)]
pub fn render_weather_block<S: 'static>(
    key_prefix: &str,
    block: &WeatherBlock,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);

    let warning_banner_text = block
        .warning
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // Optional extreme weather warning strip (single source of truth; redundant "warning" card filtered below)
    if let Some(warning) = warning_banner_text {
        stack = stack.child(
            SurfaceCard::new(theme)
                .padding(10.0)
                .gap(4.0)
                .shadow(false)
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

    // Deduplicate "warning" card when the same warning is already displayed in the top banner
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

    // Balanced weather summary cards grid (typically 3 cards: Temperature, Precipitation, AQI)
    if !visible_cards.is_empty() {
        let mut grid = if is_desktop {
            el().w_full().auto_fit_columns(220.0).gap(10.0)
        } else {
            col().w_full().gap(10.0)
        };
        for (idx, card) in visible_cards.iter().enumerate() {
            grid = grid.child(render_weather_card(
                &format!("{key_prefix}-card-{idx}"),
                card,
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

    // Native 18-hour weather/rain/AQI chart
    if let Some(hourly) = &block.hourly {
        stack = stack.child(render_hourly_chart(
            &format!("{key_prefix}-hourly"),
            hourly,
            unit,
            theme,
            locale,
            ui_locale,
            is_desktop,
            reduced_motion,
            lens,
            on_action,
        ));
    }

    stack
}

#[allow(clippy::too_many_arguments)]
fn render_weather_card<S: 'static>(
    key: &str,
    card: &WeatherCard,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    reduced_motion: bool,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let is_temp = card.kind == "temperature";
    let accent = match card.kind.as_str() {
        "temperature" => theme.chart.temp_warm,
        "precipitation" => theme.chart.rain_bar,
        "air" => match card.aqi_level.unwrap_or(0) {
            0 => theme.chart.aqi_good,
            1 => theme.chart.aqi_moderate,
            _ => theme.chart.aqi_poor,
        },
        "warning" => theme.warning,
        _ => theme.accent,
    };

    let mut body = col().w_full().min_w(0.0).gap(5.0);

    // Top row: label + clearly labeled Now/AQI/metric badge
    let mut top = row().w_full().items_center().gap(6.0).child(
        text(tr(locale, &card.label))
            .font(theme.font_eyebrow(ui_locale))
            .color(theme.muted)
            .grow(1.0)
            .min_w(0.0)
            .wrap(),
    );
    if let Some(level) = card.aqi_level {
        let lbl = card.aqi_label.as_deref().unwrap_or("AQI");
        top = top.child(
            Badge::new(lbl, theme, ui_locale)
                .tone(aqi_badge_tone(level))
                .build(),
        );
    } else if let Some(raw) = &card.raw_value {
        let badge_txt = if is_temp {
            format!(
                "{} {}",
                tr_or(locale, "Now", "当前"),
                convert_degree_copy(raw, unit)
            )
        } else {
            raw.clone()
        };
        top = top.child(Badge::new(&badge_txt, theme, ui_locale).build());
    }
    body = body.child(top);

    // Headline value
    if let Some(val) = &card.value {
        let display_val = if is_temp {
            convert_degree_copy(val, unit)
        } else {
            val.clone()
        };
        body = body.child(
            text(&display_val)
                .key(format!("{key}-val"))
                .font(theme.font_heading(ui_locale, 20.0))
                .color(theme.ink)
                .wrap(),
        );
    }

    // Sub headline
    if let Some(sub) = &card.sub
        && !sub.trim().is_empty()
    {
        let display_sub = if is_temp {
            convert_degree_copy(sub, unit)
        } else {
            sub.clone()
        };
        body = body.child(
            text(&display_sub)
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    // Detail prose
    if !card.detail.trim().is_empty() {
        body = body.child(
            text(&card.detail)
                .font(theme.font_body())
                .color(theme.ink)
                .wrap(),
        );
    }

    // Quiet source attribution footer (validated external URL)
    if let Some(src) = &card.source {
        let mut meta = row().w_full().flex_wrap().items_center().gap(6.0);
        if let Some(as_of) = &src.as_of {
            let as_of_txt = if src.stale {
                format!("{as_of} ({})", tr_or(locale, "stale", "较旧"))
            } else {
                as_of.clone()
            };
            meta = meta.child(
                text(&as_of_txt)
                    .font(theme.font_caption())
                    .color(if src.stale {
                        theme.warning
                    } else {
                        theme.muted
                    }),
            );
        }
        if !src.name.trim().is_empty() {
            if is_safe_external_url(&src.url) {
                let url = src.url.clone();
                let cb = on_action;
                meta = meta.child(
                    TactileButton::new(&format!("{key}-src"), &src.name, theme, ui_locale)
                        .kind(ButtonKind::Ghost)
                        .reduced_motion(reduced_motion)
                        .build(move |s: &mut S| {
                            cb(s, BriefingAction::OpenExternalUrl(url.clone()));
                        }),
                );
            } else {
                meta = meta.child(
                    text(&src.name)
                        .font(theme.font_caption())
                        .color(theme.muted),
                );
            }
        }
        body = body.child(meta);
    }

    SurfaceCard::new(theme)
        .key(key)
        .padding(12.0)
        .gap(6.0)
        .shadow(false)
        .accent_bar(accent)
        .build_with(body)
        .w_full()
}

/// Renders an Evening [`OutlookBlock`] (tomorrow temperature range, sky/compare summary,
/// "what to bring" chips, rain/air summary pills, and native 18-hour vector chart).
#[allow(clippy::too_many_arguments)]
pub fn render_outlook_block<S: 'static>(
    key_prefix: &str,
    block: &OutlookBlock,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let mut stack = col().key(key_prefix).w_full().min_w(0.0).gap(12.0);

    let low_str = format_temperature(block.low_c, unit);
    let high_str = format_temperature(block.high_c, unit);
    let range_headline = format!("{low_str} – {high_str}");

    let mut summary_col = col().grow(1.0).min_w(0.0).gap(4.0).child(
        text(&range_headline)
            .key(format!("{key_prefix}-range"))
            .font(theme.font_heading(ui_locale, 21.0))
            .color(theme.ink)
            .wrap(),
    );

    let mut sub_parts = Vec::new();
    if !block.sky_text.trim().is_empty() {
        sub_parts.push(block.sky_text.trim().to_string());
    }
    if !block.compare_text.trim().is_empty() {
        sub_parts.push(block.compare_text.trim().to_string());
    }
    if !sub_parts.is_empty() {
        summary_col = summary_col.child(
            text(sub_parts.join(" · "))
                .font(theme.font_body())
                .color(theme.muted)
                .wrap(),
        );
    }

    let mut pills_row = row().w_full().flex_wrap().items_center().gap(8.0);
    if let Some(rain) = &block.rain_summary {
        let lbl = if rain.sub.is_empty() {
            rain.value.clone()
        } else {
            format!("{} · {}", rain.value, rain.sub)
        };
        pills_row = pills_row.child(
            Badge::new(&lbl, theme, ui_locale)
                .tone(BadgeTone::Rain)
                .build(),
        );
    }
    if let Some(air) = &block.air_summary {
        let lbl = if air.sub.is_empty() {
            format!("AQI {}", air.value)
        } else {
            format!("{} · {}", air.value, air.sub)
        };
        pills_row = pills_row.child(
            Badge::new(&lbl, theme, ui_locale)
                .tone(aqi_badge_tone(air.aqi_level))
                .build(),
        );
    }
    for item in &block.bring {
        let lbl = match &item.time {
            Some(t) if !t.is_empty() => format!("{} ({t})", item.text),
            _ => item.text.clone(),
        };
        pills_row = pills_row.child(
            Badge::new(&lbl, theme, ui_locale)
                .tone(BadgeTone::Accent)
                .build(),
        );
    }

    let mut hero_content = col()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(summary_col)
        .child(pills_row);

    if !block.alert_text.trim().is_empty() {
        hero_content = hero_content.child(
            row().w_full().child(
                Badge::new(&block.alert_text, theme, ui_locale)
                    .tone(BadgeTone::Warning)
                    .build(),
            ),
        );
    }

    // No redundant inner accent_bar (outer BentoCard already carries the warm weather bar)
    stack = stack.child(
        SurfaceCard::new(theme)
            .padding(12.0)
            .gap(8.0)
            .shadow(false)
            .build_with(hero_content)
            .w_full(),
    );

    if let Some(hourly) = &block.hourly {
        stack = stack.child(render_hourly_chart(
            &format!("{key_prefix}-hourly"),
            hourly,
            unit,
            theme,
            locale,
            ui_locale,
            is_desktop,
            reduced_motion,
            lens,
            on_action,
        ));
    }

    stack
}

/// Renders the native 18-hour vector chart (temperature curve + area fill, precipitation bars with
/// peak % callout, night shading bands, sunrise/sunset markers, AQI color ribbon, exact x-aligned
/// hour ticks, `°C | °F` segmented toggle, and quiet metadata footer).
#[allow(clippy::too_many_arguments)]
pub fn render_hourly_chart<S: 'static>(
    key_prefix: &str,
    hourly: &WeatherHourly,
    unit: TemperatureUnit,
    theme: &Theme,
    locale: Locale,
    ui_locale: UiLocale,
    is_desktop: bool,
    reduced_motion: bool,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut BriefingViewState + Clone + 'static,
    on_action: impl Fn(&mut S, BriefingAction) + Clone + 'static,
) -> El {
    let display_temps: Vec<f64> = hourly
        .points
        .iter()
        .map(|pt| temp_in_unit(pt.temperature_c, unit))
        .collect();
    let rounded_temps: Vec<i32> = display_temps.iter().map(|t| t.round() as i32).collect();
    let y_scale = compute_weather_y_scale(&rounded_temps).unwrap_or(hourly.y_scale);

    // Header row: concise title + `°C | °F` SegmentedControl
    let unit_opts = [
        SegmentOption::new("°C", TemperatureUnit::Celsius),
        SegmentOption::new("°F", TemperatureUnit::Fahrenheit),
    ];
    let toggle_lens = lens;
    let unit_toggle = SegmentedControl::new(
        "weather-unit",
        &tr_or(locale, "Temperature unit", "温度单位"),
        &unit_opts,
        unit,
        theme,
        ui_locale,
    )
    .reduced_motion(reduced_motion)
    .build(move |s: &mut S, selected_unit| {
        toggle_lens(s).set_temperature_unit(selected_unit);
    });

    let header = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(8.0)
        .child(
            text(tr_or(locale, "Hourly forecast", "逐小时预报"))
                .font(theme.font_caption())
                .color(theme.muted)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(unit_toggle);

    let n = hourly.points.len();
    let stride = if is_desktop { 3 } else { 4 };

    // Peak precipitation hour for direct "%" scale callout above the tallest rain bar
    let peak_rain = hourly
        .points
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.precip_prob_pct.total_cmp(&b.1.precip_prob_pct))
        .filter(|(_, pt)| pt.precip_prob_pct >= 10.0)
        .map(|(i, pt)| (i, pt.precip_prob_pct.round() as i32));

    // Clone chart data for the paint closure
    let points_data: Vec<(f64, f64, bool, bool, Option<f64>)> = hourly
        .points
        .iter()
        .zip(display_temps.iter())
        .map(|(p, &t)| (t, p.precip_prob_pct, p.wet, p.past, p.aqi))
        .collect();
    let night_spans: Vec<(f32, f32)> = hourly
        .night
        .iter()
        .map(|n_span| (n_span.start as f32, n_span.end as f32))
        .collect();
    let sun_offsets: Vec<(String, f32)> = hourly
        .sun
        .iter()
        .map(|s| (s.kind.clone(), s.offset as f32))
        .collect();
    let past_count = hourly.past;
    let wet_thresh = hourly.wet_threshold_pct;
    let chart_tokens = theme.chart;
    let is_pixel = theme.is_pixel();
    let is_night = theme.is_night;
    let warm_accent = theme.warm;
    let muted_color = theme.muted;

    let chart_h = if is_desktop { 148.0 } else { 134.0 };

    let plot_canvas = canvas_with(move |[w, h], _scale| {
        if w <= 4.0 || h <= 4.0 || points_data.is_empty() {
            return Shape::new();
        }
        let n_pts = points_data.len();
        let pad_l = 4.0_f32;
        let pad_r = 4.0_f32;
        let pad_t = 12.0_f32;
        let has_aqi = points_data.iter().any(|p| p.4.is_some());
        let aqi_band_h = if has_aqi { 6.0 } else { 0.0 };
        let pad_b = if has_aqi { 15.0 } else { 10.0 };

        let plot_w = (w - pad_l - pad_r).max(1.0);
        let plot_h = (h - pad_t - pad_b).max(1.0);
        let plot_bottom = pad_t + plot_h;
        let step_x = plot_w / (n_pts as f32);

        let mut shape = Shape::with_capacity(n_pts * 4 + 32);

        // 1. Night shading bands
        let night_fill = if is_night {
            Color {
                r: 0.02,
                g: 0.04,
                b: 0.12,
                a: 0.36,
            }
        } else {
            Color {
                r: 0.10,
                g: 0.16,
                b: 0.30,
                a: 0.09,
            }
        };
        for &(start, end) in &night_spans {
            let x0 = pad_l + (start / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            let x1 = pad_l + (end / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            if x1 > x0 + 0.5 {
                shape = shape.rect([x0, pad_t, x1 - x0, plot_h], night_fill);
            }
        }

        // 2. Horizontal gridlines (max, mid, min)
        for frac in [0.0_f32, 0.5, 1.0] {
            let y = pad_t + frac * plot_h;
            shape = shape.segment(
                [pad_l, y],
                [pad_l + plot_w, y],
                1.0,
                LineCap::Butt,
                chart_tokens.gridline.alpha(0.75),
            );
        }

        // 3. Subtle x-axis hour tick marks at exact labeled hour centers
        for i in (0..n_pts).step_by(stride) {
            let cx = pad_l + (i as f32 + 0.5) * step_x;
            shape = shape.segment(
                [cx, plot_bottom],
                [cx, plot_bottom + 3.5],
                1.0,
                LineCap::Butt,
                muted_color.alpha(0.5),
            );
        }

        // 4. Past / Now vertical marker
        if past_count > 0 && past_count < n_pts {
            let nx = pad_l + (past_count as f32 / n_pts as f32) * plot_w;
            shape = shape.segment(
                [nx, pad_t],
                [nx, plot_bottom],
                1.25,
                LineCap::Butt,
                muted_color.alpha(0.45),
            );
        }

        // 5. Sunrise / Sunset vertical indicator lines + top marker
        for (kind, offset) in &sun_offsets {
            let sx = pad_l + (*offset / n_pts as f32).clamp(0.0, 1.0) * plot_w;
            let marker_col = if kind == "sunrise" {
                warm_accent
            } else {
                chart_tokens.temp_cool
            };
            let dash = 4.0_f32;
            let gap = 4.0_f32;
            let mut y = pad_t + 6.0;
            while y < plot_bottom - 2.0 {
                let y2 = (y + dash).min(plot_bottom);
                shape = shape.segment(
                    [sx, y],
                    [sx, y2],
                    1.25,
                    LineCap::Butt,
                    marker_col.alpha(0.55),
                );
                y += dash + gap;
            }
            let r = if is_pixel { 0.0 } else { 3.5 };
            shape = shape.rounded_rect([sx - 3.5, pad_t - 3.5, 7.0, 7.0], r, marker_col);
        }

        // 6. Precipitation probability bars (bottom 55% of plot)
        let bar_w = (step_x * 0.56).clamp(3.0, 18.0);
        let bar_r = if is_pixel { 0.0 } else { 2.5 };
        for (i, &(_, precip, wet, past, _)) in points_data.iter().enumerate() {
            if precip <= 0.5 {
                continue;
            }
            let frac = ((precip / 100.0) as f32).clamp(0.0, 1.0);
            let bh = (frac * plot_h * 0.55).max(2.0);
            let cx = pad_l + (i as f32 + 0.5) * step_x;
            let base_col = if wet || precip >= wet_thresh {
                chart_tokens.rain_wet
            } else {
                chart_tokens.rain_bar.alpha(0.58)
            };
            let fill_col = if past { base_col.alpha(0.35) } else { base_col };
            shape = shape.rounded_rect_corners(
                [cx - bar_w * 0.5, plot_bottom - bh, bar_w, bh],
                [bar_r, bar_r, 0.0, 0.0],
                fill_col,
            );
        }

        // 7. Compute temperature polyline points
        let mut pts: Vec<[f32; 2]> = Vec::with_capacity(n_pts);
        let mut norms: Vec<f32> = Vec::with_capacity(n_pts);
        for (i, &(temp, _, _, _, _)) in points_data.iter().enumerate() {
            let norm = normalize_weather_y(temp, y_scale) as f32;
            let cx = pad_l + (i as f32 + 0.5) * step_x;
            let cy = pad_t + (1.0 - norm) * plot_h;
            pts.push([cx, cy]);
            norms.push(norm);
        }

        // 8. Translucent area fill under temperature curve
        if pts.len() >= 2 {
            let mut poly = Vec::with_capacity(pts.len() + 2);
            poly.push([pts[0][0], plot_bottom]);
            poly.extend_from_slice(&pts);
            poly.push([pts[pts.len() - 1][0], plot_bottom]);
            shape = shape.fill(poly, chart_tokens.temp_fill);
        }

        // 9. Temperature curve segments (smooth warm/cool gradient along value)
        let stroke_w = if is_pixel { 2.5 } else { 2.75 };
        let cap = if is_pixel {
            LineCap::Square
        } else {
            LineCap::Round
        };
        for i in 0..pts.len().saturating_sub(1) {
            let avg_norm = (norms[i] + norms[i + 1]) * 0.5;
            let mut seg_col = lerp_color(chart_tokens.temp_cool, chart_tokens.temp_warm, avg_norm);
            if points_data[i].3 && points_data[i + 1].3 {
                seg_col = seg_col.alpha(0.52);
            }
            shape = shape.segment(pts[i], pts[i + 1], stroke_w, cap, seg_col);
        }

        // 10. Point dots at extrema + every 3rd hour
        let min_idx = points_data
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.0.total_cmp(&b.1.0))
            .map(|(i, _)| i)
            .unwrap_or(0);
        let max_idx = points_data
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.0.total_cmp(&b.1.0))
            .map(|(i, _)| i)
            .unwrap_or(0);
        for (i, &p) in pts.iter().enumerate() {
            if i == min_idx || i == max_idx || i % 3 == 0 {
                let is_extrema = i == min_idx || i == max_idx;
                let sz = if is_extrema { 7.0 } else { 5.0 };
                let r = if is_pixel { 0.0 } else { sz * 0.5 };
                let mut dot_col =
                    lerp_color(chart_tokens.temp_cool, chart_tokens.temp_warm, norms[i]);
                if points_data[i].3 {
                    dot_col = dot_col.alpha(0.6);
                }
                shape = shape.rounded_rect([p[0] - sz * 0.5, p[1] - sz * 0.5, sz, sz], r, dot_col);
            }
        }

        // 11. Bottom AQI color strip
        if has_aqi {
            let strip_y = plot_bottom + 5.0;
            let seg_r = if is_pixel { 0.0 } else { 2.0 };
            for (i, &(_, _, _, past, aqi_opt)) in points_data.iter().enumerate() {
                if let Some(aqi_val) = aqi_opt {
                    let x0 = pad_l + i as f32 * step_x + 0.5;
                    let w_seg = (step_x - 1.0).max(2.0);
                    let mut c = if aqi_val <= 50.0 {
                        chart_tokens.aqi_good
                    } else if aqi_val <= 100.0 {
                        chart_tokens.aqi_moderate
                    } else {
                        chart_tokens.aqi_poor
                    };
                    if past {
                        c = c.alpha(0.45);
                    }
                    shape = shape.rounded_rect([x0, strip_y, w_seg, aqi_band_h], seg_r, c);
                }
            }
        }

        shape
    })
    .key(format!("{key_prefix}-canvas"))
    .w_full()
    .h(chart_h);

    // Plot box with optional peak precipitation % annotation positioned on exact x-scale
    let mut plot_box = el()
        .w_full()
        .h(chart_h)
        .fill(theme.field)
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
        .radius(if theme.is_pixel() { 0.0 } else { 10.0 })
        .child(plot_canvas);

    if let Some((peak_i, peak_pct)) = peak_rain
        && n > 0
    {
        let frac = ((peak_i as f32 + 0.5) / n as f32).clamp(0.08, 0.92);
        let top_y = (chart_h - 15.0 - (peak_pct as f32 / 100.0) * (chart_h - 27.0) * 0.55 - 16.0)
            .clamp(6.0, chart_h - 32.0);
        let rain_txt = format!("{peak_pct}%");
        plot_box = plot_box.child(
            el().key(format!("{key_prefix}-peak-rain"))
                .a11y_hidden()
                .w(40.0)
                .center()
                .pin(None, Some(top_y), None, None)
                .left_frac(frac)
                .offset(-20.0, 0.0)
                .child(
                    text(&rain_txt)
                        .font(theme.font_badge(ui_locale))
                        .color(theme.chart.rain_wet),
                ),
        );
    }

    // Exact x-scale hour labels positioned directly underneath `plot_box` (identical width!)
    let mut x_axis_strip = el().w_full().h(18.0);
    if n > 0 {
        for (i, pt) in hourly.points.iter().enumerate() {
            if i % stride != 0 {
                continue;
            }
            let cx_frac = (i as f32 + 0.5) / (n as f32);
            // Keep edge labels inside the chart box while centering interior labels on their hour
            let (left_frac, dx) = if cx_frac < 0.08 {
                (0.0, 0.0)
            } else if cx_frac > 0.92 {
                (1.0, -40.0)
            } else {
                (cx_frac, -20.0)
            };
            x_axis_strip = x_axis_strip.child(
                el().key(format!("{key_prefix}-x-{i}"))
                    .w(40.0)
                    .center()
                    .pin(None, Some(1.0), None, None)
                    .left_frac(left_frac)
                    .offset(dx, 0.0)
                    .child(
                        text(&pt.time)
                            .font(theme.font_caption())
                            .color(theme.chart.axis_label),
                    ),
            );
        }
    }

    // Left Y-axis ticks column aligned with top/mid/bottom of plot
    let y_max_lbl = format!("{}{}", y_scale.max, unit.symbol());
    let y_mid_lbl = format!("{}{}", y_scale.mid, unit.symbol());
    let y_min_lbl = format!("{}{}", y_scale.min, unit.symbol());
    let y_axis = col()
        .w(42.0)
        .h(chart_h)
        .py(4.0)
        .child(
            text(&y_max_lbl)
                .key(format!("{key_prefix}-y-max"))
                .label(y_max_lbl.clone())
                .font(theme.font_badge(ui_locale))
                .color(theme.chart.axis_label),
        )
        .child(spacer())
        .child(
            text(&y_mid_lbl)
                .key(format!("{key_prefix}-y-mid"))
                .label(y_mid_lbl.clone())
                .font(theme.font_badge(ui_locale))
                .color(theme.chart.axis_label),
        )
        .child(spacer())
        .child(
            text(&y_min_lbl)
                .key(format!("{key_prefix}-y-min"))
                .label(y_min_lbl.clone())
                .font(theme.font_badge(ui_locale))
                .color(theme.chart.axis_label),
        );

    let plot_and_xaxis = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(plot_box)
        .child(x_axis_strip);

    let chart_body = row()
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(y_axis)
        .child(plot_and_xaxis);

    // Legend row + quiet single-line metadata & source footer
    let swatch = |c: Color, label: String| {
        row()
            .items_center()
            .gap(4.0)
            .child(
                el().a11y_hidden()
                    .size(8.0, 8.0)
                    .fill(c)
                    .radius(if theme.is_pixel() { 0.0 } else { 999.0 }),
            )
            .child(text(label).font(theme.font_caption()).color(theme.muted))
    };

    let mut legend_row = row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(10.0)
        .child(swatch(
            theme.chart.temp_warm,
            format!("{} ({})", tr(locale, "Temperature"), unit.symbol()),
        ))
        .child(swatch(
            theme.chart.rain_wet,
            if hourly.snow {
                tr_or(locale, "Chance of snow", "降雪概率")
            } else {
                tr_or(locale, "Chance of rain", "降雨概率")
            },
        ));

    // AQI legend swatch accurately reflects every AQI band present across the 18-hour series
    let has_good = hourly
        .points
        .iter()
        .any(|p| p.aqi.is_some_and(|v| v <= 50.0));
    let has_mod = hourly
        .points
        .iter()
        .any(|p| p.aqi.is_some_and(|v| v > 50.0 && v <= 100.0));
    let has_poor = hourly
        .points
        .iter()
        .any(|p| p.aqi.is_some_and(|v| v > 100.0));
    if has_good || has_mod || has_poor {
        let mut aqi_dots = row().items_center().gap(3.0);
        let dot = |c: Color| {
            el().a11y_hidden()
                .size(8.0, 8.0)
                .fill(c)
                .radius(if theme.is_pixel() { 0.0 } else { 999.0 })
        };
        if has_good {
            aqi_dots = aqi_dots.child(dot(theme.chart.aqi_good));
        }
        if has_mod {
            aqi_dots = aqi_dots.child(dot(theme.chart.aqi_moderate));
        }
        if has_poor {
            aqi_dots = aqi_dots.child(dot(theme.chart.aqi_poor));
        }
        legend_row = legend_row.child(
            row().items_center().gap(4.0).child(aqi_dots).child(
                text(&hourly.units.aqi)
                    .font(theme.font_caption())
                    .color(theme.muted),
            ),
        );
    }

    // Quiet metadata line: sunrise/sunset + forecast/AQI freshness + subtle source links
    let mut meta_parts: Vec<String> = Vec::new();
    for sun in &hourly.sun {
        if sun.kind == "sunrise" {
            meta_parts.push(format!("↑ {}", sun.time));
        } else {
            meta_parts.push(format!("↓ {}", sun.time));
        }
    }
    if let Some(fc) = &hourly.as_of.forecast {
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
    if let Some(air) = &hourly.as_of.air {
        let s = if air.stale {
            format!("AQI {} ({})", air.time, tr_or(locale, "stale", "较旧"))
        } else {
            format!("AQI {}", air.time)
        };
        meta_parts.push(s);
    }

    let mut meta_row = row().w_full().flex_wrap().items_center().gap(8.0);
    if !meta_parts.is_empty() {
        meta_row = meta_row.child(
            text(meta_parts.join(" · "))
                .font(theme.font_caption())
                .color(theme.muted)
                .wrap(),
        );
    }

    for (kind, url) in &hourly.links {
        if !is_safe_external_url(url) {
            continue;
        }
        let label = match kind.as_str() {
            "forecast" => tr_or(locale, "Forecast source", "天气来源"),
            "air" => tr_or(locale, "Air quality source", "空气质量来源"),
            other => other.to_string(),
        };
        let u = url.clone();
        let cb = on_action.clone();
        meta_row = meta_row.child(
            TactileButton::new(
                &format!("{key_prefix}-link-{kind}"),
                &label,
                theme,
                ui_locale,
            )
            .kind(ButtonKind::Ghost)
            .reduced_motion(reduced_motion)
            .build(move |s: &mut S| cb(s, BriefingAction::OpenExternalUrl(u.clone()))),
        );
    }

    col()
        .key(key_prefix)
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(header)
        .child(chart_body)
        .child(legend_row)
        .child(meta_row)
}
