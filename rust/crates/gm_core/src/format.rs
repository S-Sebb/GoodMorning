//! Shared formatting, weather scaling, input validation, and URL encoding helpers.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Minimum vertical span in integer degrees for weather temperature charts
/// (matches `briefing_glance.py::MIN_SPAN`).
pub const WEATHER_MIN_SPAN: i32 = 4;

/// Allowed half-span step sizes for weather y-axis ticks (matches `briefing_glance.py::Y_STEPS`).
pub const WEATHER_Y_STEPS: [i32; 10] = [2, 3, 4, 5, 6, 8, 10, 12, 15, 20];

/// Maximum UTF-8 byte length of a chat attachment filename (`chat_uploads.py::upload_name`).
pub const MAX_UPLOAD_FILENAME_BYTES: usize = 240;

/// Validation error for IDs, filenames, dates, and same-origin URL paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError(pub String);

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ValidationError {}

/// Display unit for temperatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TemperatureUnit {
    #[default]
    Celsius,
    Fahrenheit,
}

impl TemperatureUnit {
    pub const fn symbol(self) -> &'static str {
        match self {
            TemperatureUnit::Celsius => "°C",
            TemperatureUnit::Fahrenheit => "°F",
        }
    }
}

/// Converts degrees Celsius to degrees Fahrenheit.
pub fn celsius_to_fahrenheit(c: f64) -> f64 {
    c * 9.0 / 5.0 + 32.0
}

/// Converts degrees Fahrenheit to degrees Celsius.
pub fn fahrenheit_to_celsius(f: f64) -> f64 {
    (f - 32.0) * 5.0 / 9.0
}

/// Formats a Celsius temperature into the chosen display unit rounded to the nearest integer.
/// Returns `"—"` for non-finite values (`NaN`, `±Inf`).
pub fn format_temperature(temp_c: f64, unit: TemperatureUnit) -> String {
    if !temp_c.is_finite() {
        return "—".to_string();
    }
    let val = match unit {
        TemperatureUnit::Celsius => temp_c,
        TemperatureUnit::Fahrenheit => celsius_to_fahrenheit(temp_c),
    };
    if !val.is_finite() {
        return "—".to_string();
    }
    let rounded = val.round_ties_even() as i32;
    format!("{rounded}{}", unit.symbol())
}

/// Three evenly spaced integer degree ticks (`max`, `mid`, `min`) for the 18-hour weather chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeatherYScale {
    pub max: i32,
    pub mid: i32,
    pub min: i32,
}

/// Computes `y_scale` identically to `src/goodmorning/briefings/briefing_glance.py::y_scale`,
/// using `i64` intermediates so extreme `i32` inputs never overflow.
pub fn compute_weather_y_scale(temps_rounded: &[i32]) -> Option<WeatherYScale> {
    let lo_t = i64::from(*temps_rounded.iter().min()?);
    let hi_t = i64::from(*temps_rounded.iter().max()?);
    let need = (hi_t - lo_t).max(i64::from(WEATHER_MIN_SPAN));
    let step = WEATHER_Y_STEPS
        .iter()
        .map(|&s| i64::from(s))
        .find(|&s| 2 * s >= need)
        .unwrap_or((need + 1).div_euclid(2));
    let span = 2 * step;
    // Python's `// 2` is floor division (Euclidean division for positive divisor 2).
    let mut y_min = (lo_t + hi_t - span).div_euclid(2);
    y_min = y_min.min(lo_t);
    if y_min + span < hi_t {
        y_min = hi_t - span;
    }
    let min_i64 = i64::from(i32::MIN);
    let max_i64 = i64::from(i32::MAX);
    Some(WeatherYScale {
        max: (y_min + span).clamp(min_i64, max_i64) as i32,
        mid: (y_min + step).clamp(min_i64, max_i64) as i32,
        min: y_min.clamp(min_i64, max_i64) as i32,
    })
}

/// Maps a temperature value to normalized `[0.0, 1.0]` chart height (`0.0` = `min`, `1.0` = `max`).
pub fn normalize_weather_y(value: f64, scale: WeatherYScale) -> f64 {
    let span = f64::from(scale.max) - f64::from(scale.min);
    if span <= 0.0 {
        return 0.5;
    }
    ((value - f64::from(scale.min)) / span).clamp(0.0, 1.0)
}

/// Returns `true` when `value` is exactly 32 lowercase ASCII hexadecimal characters.
pub fn is_hex32(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Validates GoodMorning's 32-lowercase-hex attachment upload identifier (`UPLOAD_ROUTE`).
pub fn validate_upload_id(upload_id: &str) -> Result<&str, ValidationError> {
    if !is_hex32(upload_id) {
        return Err(ValidationError(
            "upload_id must be 32 lowercase hex characters".to_string(),
        ));
    }
    Ok(upload_id)
}

/// Validates a 32-lowercase-hex resource ID (chats, jobs, request IDs).
pub fn validate_hex32_id<'a>(id: &'a str, label: &str) -> Result<&'a str, ValidationError> {
    if !is_hex32(id) {
        return Err(ValidationError(format!(
            "{label} must be 32 lowercase hex characters"
        )));
    }
    Ok(id)
}

/// Validates a chat attachment filename matching `src/goodmorning/web/chat_uploads.py::upload_name`.
pub fn validate_upload_filename(name: &str) -> Result<&str, ValidationError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > MAX_UPLOAD_FILENAME_BYTES
        || name
            .chars()
            .any(|ch| (ch as u32) < 32 || (ch as u32) == 127 || ch == '/' || ch == '\\')
    {
        return Err(ValidationError("Invalid upload filename".to_string()));
    }
    Ok(name)
}

/// Validates a `YYYY-MM-DD` ISO date string shape (4 digits, `-`, 2 digits, `-`, 2 digits).
pub fn validate_iso_date(date: &str) -> Result<&str, ValidationError> {
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[0..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return Err(ValidationError(format!("Invalid ISO date: {date}")));
    }
    let month: u32 = date[5..7].parse().unwrap_or(0);
    let day: u32 = date[8..10].parse().unwrap_or(0);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err(ValidationError(format!("Invalid ISO date: {date}")));
    }
    Ok(date)
}

fn has_ascii_control(s: &str) -> bool {
    s.bytes().any(|b| b <= 0x1f || b == 0x7f)
}

fn has_uri_scheme(s: &str) -> bool {
    if s.contains("://") {
        return true;
    }
    let first_segment = s.split(['/', '?', '#']).next().unwrap_or("");
    first_segment.contains(':')
}

/// Rejects cross-origin, protocol-relative, scheme-prefixed, backslash, leading/trailing
/// whitespace, or control-character API paths.
pub fn validate_same_origin_api_path(path: &str) -> Result<&str, ValidationError> {
    if path.is_empty()
        || path != path.trim()
        || !path.starts_with('/')
        || path.starts_with("//")
        || has_ascii_control(path)
        || has_uri_scheme(path)
        || path.contains('\\')
    {
        return Err(ValidationError(format!(
            "Refused non-same-origin API path: {path}"
        )));
    }
    Ok(path)
}

/// Validates a relative or root-relative same-origin static asset path, rejecting schemes
/// (e.g. `data:`, `javascript:`, `http:`), protocol-relative paths, `..`, backslashes,
/// leading/trailing whitespace, and ASCII control characters.
pub fn validate_same_origin_asset_path(path: &str) -> Result<&str, ValidationError> {
    if path.is_empty()
        || path != path.trim()
        || path.starts_with("//")
        || has_ascii_control(path)
        || has_uri_scheme(path)
        || path.contains("..")
        || path.contains('\\')
    {
        return Err(ValidationError(format!(
            "Refused invalid asset path: {path}"
        )));
    }
    Ok(path)
}

/// Percent-encodes a single URL query component per RFC 3986 unreserved characters
/// (`A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`).
pub fn percent_encode_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// Encodes `(key, value)` pairs into a `key=value&...` query string without a leading `?`.
pub fn encode_query_pairs(params: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (idx, (k, v)) in params.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        out.push_str(&percent_encode_component(k));
        out.push('=');
        out.push_str(&percent_encode_component(v));
    }
    out
}

/// Formats a valid `YYYY-MM-DD` date concisely (`"Dec 30"` / `"12月30日"`).
pub fn format_human_date(iso: &str, zh: bool) -> Option<String> {
    let trimmed = iso.trim();
    if validate_iso_date(trimmed).is_err() {
        return None;
    }
    let month: u32 = trimmed.get(5..7)?.parse().ok()?;
    let day: u32 = trimmed.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if zh {
        return Some(format!("{month}月{day}日"));
    }
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    Some(format!("{} {day}", MONTHS[(month - 1) as usize]))
}

/// Returns `true` when an event's cancellation/preparation note indicates a replacement invite,
/// new link, or unchanged meeting time (so UI never implies the meeting was simply dropped).
pub fn has_replacement_invite(note: &str) -> bool {
    let low = note.to_ascii_lowercase();
    low.contains("new invitation")
        || low.contains("replacement invite")
        || low.contains("replacement invitation")
        || low.contains("new link")
        || low.contains("only the link has changed")
        || low.contains("same time")
        || note.contains("新邀请")
        || note.contains("新链接")
        || note.contains("时间不变")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperature_conversions_and_formatting() {
        assert!((celsius_to_fahrenheit(0.0) - 32.0).abs() < 1e-9);
        assert!((celsius_to_fahrenheit(100.0) - 212.0).abs() < 1e-9);
        assert!((fahrenheit_to_celsius(68.0) - 20.0).abs() < 1e-9);
        assert_eq!(format_temperature(19.4, TemperatureUnit::Celsius), "19°C");
        assert_eq!(format_temperature(0.5, TemperatureUnit::Celsius), "0°C");
        assert_eq!(format_temperature(1.5, TemperatureUnit::Celsius), "2°C");
        assert_eq!(format_temperature(2.5, TemperatureUnit::Celsius), "2°C");
        assert_eq!(format_temperature(-0.5, TemperatureUnit::Celsius), "0°C");
        assert_eq!(format_temperature(-1.5, TemperatureUnit::Celsius), "-2°C");
        assert_eq!(
            format_temperature(20.0, TemperatureUnit::Fahrenheit),
            "68°F"
        );
        assert_eq!(format_temperature(f64::NAN, TemperatureUnit::Celsius), "—");
        assert_eq!(
            format_temperature(f64::INFINITY, TemperatureUnit::Celsius),
            "—"
        );
        assert_eq!(
            format_temperature(f64::NEG_INFINITY, TemperatureUnit::Fahrenheit),
            "—"
        );
    }

    #[test]
    fn weather_y_scale_matches_python_including_negative_temps() {
        // Positive normal range: 11..=20 -> need=9 -> step=5, span=10 -> (11+20-10)//2 = 10 -> (20, 15, 10)
        assert_eq!(
            compute_weather_y_scale(&[11, 15, 20]),
            Some(WeatherYScale {
                max: 20,
                mid: 15,
                min: 10,
            })
        );
        // Flat temperatures: [14, 14] -> need=4 -> step=2, span=4 -> (16, 14, 12)
        assert_eq!(
            compute_weather_y_scale(&[14, 14]),
            Some(WeatherYScale {
                max: 16,
                mid: 14,
                min: 12,
            })
        );
        // Negative temperatures: [-5, -2] -> need=4 -> step=2, span=4 -> (-5 + -2 - 4).div_euclid(2) = -6 -> (-2, -4, -6)
        assert_eq!(
            compute_weather_y_scale(&[-5, -2]),
            Some(WeatherYScale {
                max: -2,
                mid: -4,
                min: -6,
            })
        );
        assert_eq!(compute_weather_y_scale(&[]), None);

        let scale = WeatherYScale {
            max: 20,
            mid: 15,
            min: 10,
        };
        assert!((normalize_weather_y(15.0, scale) - 0.5).abs() < 1e-9);

        // Extreme i32 bounds must never panic or wrap.
        let extreme = compute_weather_y_scale(&[i32::MIN, i32::MAX]).unwrap();
        assert!(extreme.min <= extreme.mid && extreme.mid <= extreme.max);
        assert_eq!(extreme.min, i32::MIN);
        assert_eq!(extreme.max, i32::MAX);
        assert!((normalize_weather_y(0.0, extreme) - 0.5).abs() < 1e-6);

        let min_only = compute_weather_y_scale(&[i32::MIN]).unwrap();
        assert!(min_only.min <= min_only.mid && min_only.mid <= min_only.max);
        let max_only = compute_weather_y_scale(&[i32::MAX]).unwrap();
        assert!(max_only.min <= max_only.mid && max_only.mid <= max_only.max);
    }

    #[test]
    fn upload_id_and_path_validation() {
        assert!(validate_upload_id("0123456789abcdef0123456789abcdef").is_ok());
        assert!(validate_upload_id("0123456789ABCDEF0123456789abcdef").is_err());
        assert!(validate_upload_id("short").is_err());

        assert!(validate_upload_filename("photo 1.png").is_ok());
        assert!(validate_upload_filename("截图.png").is_ok());
        assert!(validate_upload_filename("..").is_err());
        assert!(validate_upload_filename("dir/file.png").is_err());
        assert!(validate_upload_filename("").is_err());

        assert!(validate_same_origin_api_path("/api/ui/bootstrap?page=gm").is_ok());
        assert!(validate_same_origin_api_path("//evil.test/api").is_err());
        assert!(validate_same_origin_api_path("https://evil.test/api").is_err());
        assert!(validate_same_origin_api_path("api/ui/bootstrap").is_err());
        assert!(validate_same_origin_api_path("/api/test\r\nX-Injected: 1").is_err());
        assert!(validate_same_origin_api_path("/\t/other.example/icon").is_err());
        assert!(validate_same_origin_api_path(" //other.example/icon").is_err());
        assert!(validate_same_origin_api_path(" /api/ui/bootstrap").is_err());
        assert!(validate_same_origin_api_path("/api/ui/bootstrap ").is_err());
        assert!(validate_same_origin_api_path("/api/foo\\bar").is_err());
        assert!(validate_same_origin_api_path("data:text/html,hi").is_err());

        assert!(validate_same_origin_asset_path("icons/gen-desk-morning.png").is_ok());
        assert!(validate_same_origin_asset_path("/media/abc.webp").is_ok());
        assert!(validate_same_origin_asset_path("/\t/other.example/icon").is_err());
        assert!(validate_same_origin_asset_path(" //other.example/icon").is_err());
        assert!(validate_same_origin_asset_path("data:image/png;base64,AAAA").is_err());
        assert!(validate_same_origin_asset_path("javascript:alert(1)").is_err());
        assert!(validate_same_origin_asset_path("http:other.example/icon").is_err());
        assert!(validate_same_origin_asset_path("../secret").is_err());
    }

    #[test]
    fn query_encoding_handles_utf8_and_reserved_chars() {
        assert_eq!(
            percent_encode_component("hello world.png"),
            "hello%20world.png"
        );
        assert_eq!(percent_encode_component("a+b&c=d"), "a%2Bb%26c%3Dd");
        assert_eq!(percent_encode_component("上海"), "%E4%B8%8A%E6%B5%B7");
        assert_eq!(
            encode_query_pairs(&[("format", "json"), ("q", "London, UK")]),
            "format=json&q=London%2C%20UK"
        );
    }
}
