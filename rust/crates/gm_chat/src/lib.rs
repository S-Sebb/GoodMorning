//! GoodMorning Rune Secretary Chat & Floating Quick Chat (`gm_chat`, Issue #504 Phase 3C).
//!
//! Provides panic-free, tactile Soft & Pixel Rune views across Web (`wasm32-unknown-unknown`),
//! Android (`aarch64-linux-android`), and host headless environments:
//!
//! - [`state`]: [`ChatViewState`], [`ChatTurnStatus`], [`FormDraft`], [`PendingAttachment`],
//!   [`ActivityPill`], [`ConversationDraft`], and the typed [`ChatAction`] boundary.
//! - [`full_chat`]: Responsive full Secretary Chat (`/chat`) view with collapsible desktop
//!   sidebar (`>= 840pt`) and slide-over modal `DrawerSheet` sidebar on mobile (`< 840pt`).
//! - [`quick_chat`]: Floating Quick Chat launcher button and upward-popping modal drawer usable
//!   from Briefing, Schedule, Letters, and About Me screens.
//! - [`transcript`]: Markdown transcript renderer (`rune-kit::Markdown`) with safe URL policy,
//!   secretary avatars (`f1`/`f2`/`m1`/`m2`/custom), collapsible activity pills, attachment
//!   preview cards, HTTP 202 queued banner, working status, and empty-state starter `ActionChip`s.
//! - [`cards`]: Dynamic interactive [`gm_core::chat::QuestionForm`],
//!   [`gm_core::chat::PermissionRequest`], and Chat Setting Claim cards.
//! - [`composer`]: CJK-IME-ready `TextInputBox`, attachment picker trigger, removable pending
//!   attachment chips, and `Send` control.

pub mod cards;
pub mod composer;
pub mod full_chat;
pub mod quick_chat;
pub mod state;
pub mod transcript;

pub use full_chat::{DESKTOP_SIDEBAR_BREAKPOINT, FullChatView, full_chat_view};
pub use gm_core::chat::PermissionDecision;
pub use quick_chat::{QuickChatView, quick_chat_drawer, quick_chat_launcher, quick_chat_overlay};
pub use state::{
    ActivityKind, ActivityPill, AttachmentUploadState, ChatAction, ChatTurnStatus, ChatViewState,
    ConversationDraft, FormDraft, PendingAttachment, SettingClaimStatus, is_tap_only_setting,
};
pub use transcript::is_safe_external_url;

use gm_core::appearance::Locale as CoreLocale;
use gm_core::i18n::Translator;
use gm_ui::theme::{Locale, Theme, rgb_hex};
use rune::Color;

/// Converts `gm_ui::theme::Locale` to `gm_core::appearance::Locale` for `Translator` lookups.
#[inline]
pub const fn core_locale(locale: Locale) -> CoreLocale {
    match locale {
        Locale::En => CoreLocale::En,
        Locale::Zh => CoreLocale::ZhCn,
    }
}

/// Translates an English UI key via GoodMorning's bundled `translations.json`.
pub(crate) fn tr(locale: Locale, key: &str) -> String {
    Translator::embedded().t(core_locale(locale), key)
}

/// Translates an English UI template key with `{name}` interpolation arguments.
pub(crate) fn tr_args(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    Translator::embedded().t_args(core_locale(locale), key, args)
}

/// High-contrast WCAG AA (`>= 4.5:1`) success ink suitable for status labels (`"Ready"` / `"已就绪"`)
/// on both light Day washes (including warm Picnic cream) and dark Night surfaces.
pub(crate) fn success_text_color(theme: &Theme) -> Color {
    if theme.is_night {
        theme.success
    } else {
        // Deep forest emerald (`#1E5E35`) exceeds 6.5:1 against every Day surface & wash token.
        rgb_hex(0x1E5E35)
    }
}

/// Linearly blends `tint` onto `base` by `weight` (`0.0..=1.0`), producing an opaque color.
#[inline]
pub(crate) fn mix_color(base: Color, tint: Color, weight: f32) -> Color {
    let w = weight.clamp(0.0, 1.0);
    let inv = 1.0 - w;
    Color {
        r: (base.r * inv + tint.r * w).clamp(0.0, 1.0),
        g: (base.g * inv + tint.g * w).clamp(0.0, 1.0),
        b: (base.b * inv + tint.b * w).clamp(0.0, 1.0),
        a: 1.0,
    }
}

/// Softly tinted background fill for special interactive chat cards matching `assets/web/chat.css`
/// (`color-mix(in srgb, var(--special-color) 8%, var(--bubble))`), keeping WCAG AA contrast high.
#[inline]
pub(crate) fn special_card_bg(theme: &Theme, special: Color) -> Color {
    let weight = if theme.is_night { 0.11 } else { 0.075 };
    mix_color(theme.chat.bubble, special, weight)
}

/// Softly tinted border for special interactive chat cards (`35%` special over `bubble_line`).
#[inline]
pub(crate) fn special_card_border(theme: &Theme, special: Color) -> Color {
    mix_color(theme.chat.bubble_line, special, 0.36)
}

/// High-contrast special label ink (mixed gently toward `theme.ink`) so colored headings
/// and badges clear WCAG AA `>= 4.5:1` on tinted cards across all 12 Day & Night themes.
#[inline]
pub(crate) fn special_label_ink(theme: &Theme, special: Color) -> Color {
    mix_color(special, theme.ink, if theme.is_night { 0.28 } else { 0.32 })
}

/// Pastel icon-tile fill inside special interactive chat cards and action receipts.
#[inline]
pub(crate) fn special_icon_bg(theme: &Theme, special: Color) -> Color {
    let weight = if theme.is_night { 0.22 } else { 0.15 };
    mix_color(theme.chat.bubble, special, weight)
}

/// Formats an attachment byte size cleanly (`420 B`, `12 KB`, `2.4 MB`).
pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        let kb = bytes.div_ceil(1024);
        format!("{kb} KB")
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        format!("{mb:.1} MB")
    }
}

/// Resolves a fixed/standard UTC offset in seconds for common IANA timezone names or explicit
/// `UTC±HH:MM` / `Etc/GMT±N` offsets so sidebar timestamps respect `ChatListResponse.timezone`
/// cleanly without pulling external tzdb crates into `wasm32`.
pub(crate) fn timezone_offset_seconds(timezone: Option<&str>, epoch_secs: i64) -> i64 {
    let Some(tz) = timezone.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    if tz.eq_ignore_ascii_case("UTC") || tz.eq_ignore_ascii_case("GMT") {
        return 0;
    }
    if let Some(rest) = tz.strip_prefix("Etc/GMT") {
        if rest.is_empty() {
            return 0;
        }
        // POSIX Etc/GMT signs are inverted (`Etc/GMT-8` = UTC+8).
        if let Ok(hours) = rest.parse::<i64>() {
            return -hours * 3600;
        }
    }
    if let Some(rest) = tz.strip_prefix("UTC").or_else(|| tz.strip_prefix("GMT"))
        && let Some(sign) = rest.chars().next()
        && (sign == '+' || sign == '-')
    {
        let body = &rest[1..];
        let (h_str, m_str) = body.split_once(':').unwrap_or((body, "0"));
        if let (Ok(h), Ok(m)) = (h_str.parse::<i64>(), m_str.parse::<i64>()) {
            let mag = h * 3600 + m * 60;
            return if sign == '-' { -mag } else { mag };
        }
    }

    // Determine approximate northern-hemisphere month for DST-aware common zones.
    let (_, month, _) = civil_from_days(epoch_secs.div_euclid(86_400));
    let is_summer = (4..=10).contains(&month);

    match tz {
        "Asia/Shanghai" | "Asia/Chongqing" | "Asia/Hong_Kong" | "Asia/Taipei"
        | "Asia/Singapore" | "Australia/Perth" => 8 * 3600,
        "Asia/Tokyo" | "Asia/Seoul" => 9 * 3600,
        "Asia/Kolkata" | "Asia/Calcutta" => 5 * 3600 + 1800,
        "Asia/Bangkok" | "Asia/Ho_Chi_Minh" | "Asia/Jakarta" => 7 * 3600,
        "Asia/Dubai" => 4 * 3600,
        "Europe/London" | "Europe/Dublin" | "Europe/Lisbon" => {
            if is_summer {
                3600
            } else {
                0
            }
        }
        "Europe/Paris" | "Europe/Berlin" | "Europe/Madrid" | "Europe/Rome" | "Europe/Zurich"
        | "Europe/Amsterdam" | "Europe/Stockholm" | "Europe/Warsaw" => {
            if is_summer {
                2 * 3600
            } else {
                3600
            }
        }
        "America/New_York" | "America/Toronto" => {
            if is_summer {
                -4 * 3600
            } else {
                -5 * 3600
            }
        }
        "America/Chicago" => {
            if is_summer {
                -5 * 3600
            } else {
                -6 * 3600
            }
        }
        "America/Denver" => {
            if is_summer {
                -6 * 3600
            } else {
                -7 * 3600
            }
        }
        "America/Los_Angeles" | "America/Vancouver" => {
            if is_summer {
                -7 * 3600
            } else {
                -8 * 3600
            }
        }
        "Australia/Sydney" | "Australia/Melbourne" => {
            if is_summer {
                10 * 3600
            } else {
                11 * 3600
            }
        }
        "Pacific/Auckland" => {
            if is_summer {
                12 * 3600
            } else {
                13 * 3600
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant's `civil_from_days` algorithm (exact Gregorian proleptic calendar).
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = y + i64::from(month <= 2);
    (year, month, day)
}

/// Validates a `YYYY-MM-DD` date string including real Gregorian month/leap-year day bounds.
pub(crate) fn is_valid_calendar_date(date: &str) -> bool {
    if gm_core::format::validate_iso_date(date).is_err() {
        return false;
    }
    let Ok(year) = date[0..4].parse::<i32>() else {
        return false;
    };
    let Ok(month) = date[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = date[8..10].parse::<u32>() else {
        return false;
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

/// Formats a Unix epoch timestamp (seconds) in `timezone` into a compact tabular date-time label.
/// Never panics on non-finite or out-of-range inputs.
#[allow(dead_code)]
pub(crate) fn format_epoch_short(
    epoch_secs: f64,
    timezone: Option<&str>,
    locale: Locale,
) -> String {
    if !epoch_secs.is_finite() || epoch_secs <= 0.0 || epoch_secs > 253_402_300_799.0 {
        return String::new();
    }
    let utc_secs = epoch_secs.floor() as i64;
    let offset = timezone_offset_seconds(timezone, utc_secs);
    let local_secs = utc_secs.saturating_add(offset);
    let days = local_secs.div_euclid(86_400);
    let secs_of_day = local_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let (_, month, day) = civil_from_days(days);

    match locale {
        Locale::En => {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            let m = MONTHS
                .get((month as usize).saturating_sub(1))
                .copied()
                .unwrap_or("");
            format!("{m} {day}, {hour:02}:{minute:02}")
        }
        Locale::Zh => format!("{month}月{day}日 {hour:02}:{minute:02}"),
    }
}

/// Formats a sidebar conversation timestamp concisely: `HH:MM` when on the same local day as
/// `reference_epoch_secs`, or `Oct 9` / `10月9日` for earlier days.
pub(crate) fn format_epoch_sidebar(
    epoch_secs: f64,
    reference_epoch_secs: f64,
    timezone: Option<&str>,
    locale: Locale,
) -> String {
    if !epoch_secs.is_finite() || epoch_secs <= 0.0 || epoch_secs > 253_402_300_799.0 {
        return String::new();
    }
    let utc_secs = epoch_secs.floor() as i64;
    let offset = timezone_offset_seconds(timezone, utc_secs);
    let local_secs = utc_secs.saturating_add(offset);
    let days = local_secs.div_euclid(86_400);

    let same_day = if reference_epoch_secs.is_finite()
        && reference_epoch_secs > 0.0
        && reference_epoch_secs <= 253_402_300_799.0
    {
        let ref_utc = reference_epoch_secs.floor() as i64;
        let ref_off = timezone_offset_seconds(timezone, ref_utc);
        ref_utc.saturating_add(ref_off).div_euclid(86_400) == days
    } else {
        false
    };

    if same_day {
        let secs_of_day = local_secs.rem_euclid(86_400);
        let hour = secs_of_day / 3600;
        let minute = (secs_of_day % 3600) / 60;
        return format!("{hour:02}:{minute:02}");
    }

    let (_, month, day) = civil_from_days(days);
    match locale {
        Locale::En => {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            let m = MONTHS
                .get((month as usize).saturating_sub(1))
                .copied()
                .unwrap_or("");
            format!("{m} {day}")
        }
        Locale::Zh => format!("{month}月{day}日"),
    }
}

/// Formats an ISO `YYYY-MM-DD` date into a friendly short label (`Sat, Oct 10` / `10月10日 周六`).
pub(crate) fn format_iso_date_friendly(iso: &str, locale: Locale) -> Option<String> {
    if !is_valid_calendar_date(iso) {
        return None;
    }
    let year: i64 = iso[0..4].parse().ok()?;
    let month: i64 = iso[5..7].parse().ok()?;
    let day: i64 = iso[8..10].parse().ok()?;

    // Howard Hinnant's days_from_civil for exact weekday (1970-01-01 = Thursday = 4).
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = if month > 2 { month - 3 } else { month + 9 } as u64;
    let doy = (153 * m + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    let weekday = (days + 4).rem_euclid(7) as usize; // 0 = Sun .. 6 = Sat

    match locale {
        Locale::En => {
            const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            let wd = DAYS[weekday];
            let mo = MONTHS[(month as usize).saturating_sub(1)];
            Some(format!("{wd}, {mo} {day}"))
        }
        Locale::Zh => {
            const DAYS_ZH: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];
            Some(format!("{month}月{day}日 {}", DAYS_ZH[weekday]))
        }
    }
}

#[cfg(test)]
mod contrast_tests {
    use gm_ui::theme::{DayScheme, NightScheme, StyleKind, Theme, contrast_ratio};

    use super::{special_card_bg, special_label_ink};

    fn check_palette(label: &str, t: Theme) {
        let specials = [
            ("question", t.chat.special_question),
            ("answer", t.chat.special_answer),
            ("added", t.chat.special_added),
            ("updated", t.chat.special_updated),
            ("cancelled", t.chat.special_cancelled),
            ("outreach", t.chat.special_outreach),
        ];
        for (name, sp) in specials {
            let bg = special_card_bg(&t, sp);
            let body_cr = contrast_ratio(t.ink, bg);
            assert!(
                body_cr >= 4.5,
                "{label} ({name}): body ink on special_card_bg contrast {body_cr:.2} < 4.5"
            );
            let lbl_cr = contrast_ratio(special_label_ink(&t, sp), bg);
            assert!(
                lbl_cr >= 4.5,
                "{label} ({name}): special_label_ink on special_card_bg contrast {lbl_cr:.2} < 4.5"
            );
        }
    }

    #[test]
    fn special_cards_maintain_wcag_aa_contrast_across_all_12_themes() {
        for style in StyleKind::ALL {
            for day in DayScheme::ALL {
                let t = Theme::resolve(style, day, NightScheme::Starry, false);
                check_palette(&format!("day {day:?} ({style:?})"), t);
            }
            for night in NightScheme::ALL {
                let t = Theme::resolve(style, DayScheme::Warm, night, true);
                check_palette(&format!("night {night:?} ({style:?})"), t);
            }
        }
    }
}
