//! GoodMorning Rune Secretary Chat & Floating Quick Chat (`gm_chat`, Issue #504 Phase 3C).
//!
//! Provides panic-free, tactile Soft & Pixel Rune views across Web (`wasm32-unknown-unknown`),
//! Android (`aarch64-linux-android`), and host headless environments:
//!
//! - [`state`]: [`ChatViewState`], [`ChatTurnStatus`], [`FormDraft`], [`PendingAttachment`],
//!   [`ActivityPill`], and the typed [`ChatAction`] boundary.
//! - [`full_chat`]: Responsive full Secretary Chat (`/chat`) view with collapsible desktop
//!   sidebar (`>= 840pt`) and slide-over modal `DrawerSheet` sidebar on mobile (`< 840pt`).
//! - [`quick_chat`]: Floating Quick Chat launcher button and upward-popping `DrawerSheet` usable
//!   from Briefing, Schedule, Letters, and About Me screens.
//! - [`transcript`]: Markdown transcript renderer (`rune-kit::Markdown`), secretary avatars,
//!   collapsible activity pills, attachment preview cards, HTTP 202 queued banner, streaming
//!   status + abort control, and empty-state greeting with starter `ActionChip`s.
//! - [`cards`]: Dynamic interactive [`gm_core::chat::QuestionForm`],
//!   [`gm_core::chat::PermissionRequest`], and Chat Setting Claim cards.
//! - [`composer`]: CJK-IME-ready `TextInputBox`, attachment picker trigger, removable pending
//!   attachment chips, and `Send` / `Stop` controls.

pub mod cards;
pub mod composer;
pub mod full_chat;
pub mod quick_chat;
pub mod state;
pub mod transcript;

pub use full_chat::{DESKTOP_SIDEBAR_BREAKPOINT, FullChatView, full_chat_view};
pub use quick_chat::{QuickChatView, quick_chat_drawer, quick_chat_launcher, quick_chat_overlay};
pub use state::{
    ActivityKind, ActivityPill, AttachmentUploadState, ChatAction, ChatTurnStatus, ChatViewState,
    FormDraft, PendingAttachment, PermissionReplyDecision, SettingClaimStatus,
};

use gm_core::appearance::Locale as CoreLocale;
use gm_core::i18n::Translator;
use gm_ui::theme::Locale;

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

/// Formats a Unix epoch timestamp (seconds, UTC) into a compact tabular date-time label
/// without pulling in external date crates. Never panics on non-finite or out-of-range inputs.
pub(crate) fn format_epoch_short(epoch_secs: f64, locale: Locale) -> String {
    if !epoch_secs.is_finite() || epoch_secs <= 0.0 || epoch_secs > 253_402_300_799.0 {
        return String::new();
    }
    let total_secs = epoch_secs.floor() as i64;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;

    // Howard Hinnant's civil_from_days algorithm (exact Gregorian proleptic calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as usize;

    match locale {
        Locale::En => {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            let m = MONTHS.get(month.saturating_sub(1)).copied().unwrap_or("");
            format!("{m} {day}, {hour:02}:{minute:02}")
        }
        Locale::Zh => format!("{month}月{day}日 {hour:02}:{minute:02}"),
    }
}
