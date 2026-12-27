//! Unified GoodMorning Rune application shell & secondary views (`gm_app`, Issue #504 Phase 3D).
//!
//! Composes [`gm_briefing`], [`gm_schedule`], and [`gm_chat`] alongside cozy restyled secondary
//! views (Letters, About Me, Activity, Location, Patch Notes, and Settings / 12-theme Appearance
//! picker) behind a single pure-Rust [`GoodMorningAppState`] and typed [`AppCommand`] boundary
//! ready for Web WASM, Android `RuneActivity`, and Desktop native hosts.

pub mod shell;
pub mod state;
pub mod views;

use gm_core::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use gm_core::i18n::Translator;
use gm_ui::assets::{self, AssetRegistry};
use gm_ui::theme::{
    Appearance as UiAppearance, DayScheme as UiDayScheme, Locale as UiLocale,
    NightScheme as UiNightScheme, StyleKind as UiStyleKind, Theme,
};
use rune::{AppSpec, Cx, El};

pub use shell::{DESKTOP_NAV_BREAKPOINT, app_view};
pub use state::{
    AboutMeEditSession, AboutMeFieldStatus, AboutMeViewState, ActiveOverlay, ActivityDrawerState,
    AppCommand, AuthPromptKind, GoodMorningAppState, InAppActivityTarget, LettersViewState,
    LocationModalState, MaintenanceOverlay, PatchNotesModalState, SettingsModalState, SettingsTab,
    is_safe_auth_route, is_safe_external_url,
};

/// Embedded `assets/web/patch-notes.json` used as the default release history on native/Android
/// and in offline/preview environments. On `wasm32`, patch notes are lazy-fetched via
/// `GET /api/release` when opening "What's new" so the WASM binary omits 163 KB of static JSON.
#[cfg(not(target_arch = "wasm32"))]
pub const EMBEDDED_PATCH_NOTES_JSON: &str = include_str!("../../../../assets/web/patch-notes.json");

#[cfg(target_arch = "wasm32")]
pub const EMBEDDED_PATCH_NOTES_JSON: &str = r#"{"notes":[]}"#;

/// Converts a `gm_core` [`Locale`] into [`gm_ui::theme::Locale`].
#[inline]
pub const fn to_ui_locale(locale: Locale) -> UiLocale {
    match locale {
        Locale::En => UiLocale::En,
        Locale::ZhCn => UiLocale::Zh,
    }
}

/// Converts a [`gm_ui::theme::Locale`] into `gm_core` [`Locale`].
#[inline]
pub const fn from_ui_locale(locale: UiLocale) -> Locale {
    match locale {
        UiLocale::En => Locale::En,
        UiLocale::Zh => Locale::ZhCn,
    }
}

/// Converts a `gm_core` [`StyleKind`] into [`gm_ui::theme::StyleKind`].
#[inline]
pub const fn to_ui_style(style: StyleKind) -> UiStyleKind {
    match style {
        StyleKind::Soft => UiStyleKind::Soft,
        StyleKind::Pixel => UiStyleKind::Pixel,
    }
}

/// Converts a `gm_core` [`DayScheme`] into [`gm_ui::theme::DayScheme`].
#[inline]
pub const fn to_ui_day_scheme(day: DayScheme) -> UiDayScheme {
    match day {
        DayScheme::Classic => UiDayScheme::Classic,
        DayScheme::Warm => UiDayScheme::Warm,
        DayScheme::MorningSky => UiDayScheme::MorningSky,
        DayScheme::FirstLight => UiDayScheme::FirstLight,
        DayScheme::GrassBlock => UiDayScheme::GrassBlock,
        DayScheme::Picnic => UiDayScheme::Picnic,
    }
}

/// Converts a `gm_core` [`NightScheme`] into [`gm_ui::theme::NightScheme`].
#[inline]
pub const fn to_ui_night_scheme(night: NightScheme) -> UiNightScheme {
    match night {
        NightScheme::Classic => UiNightScheme::Classic,
        NightScheme::Starry => UiNightScheme::Starry,
        NightScheme::CityLights => UiNightScheme::CityLights,
        NightScheme::MidnightViolet => UiNightScheme::MidnightViolet,
        NightScheme::GrassBlock => UiNightScheme::GrassBlock,
        NightScheme::Picnic => UiNightScheme::Picnic,
    }
}

/// Converts a `gm_core` [`Appearance`] into [`gm_ui::theme::Appearance`].
#[inline]
pub const fn to_ui_appearance(appearance: Appearance) -> UiAppearance {
    UiAppearance {
        style: to_ui_style(appearance.style),
        day: to_ui_day_scheme(appearance.day),
        night: to_ui_night_scheme(appearance.night),
    }
}

/// Resolves the active [`Theme`] from `appearance` and night state.
#[inline]
pub const fn resolve_theme(appearance: Appearance, is_night: bool) -> Theme {
    to_ui_appearance(appearance).resolve(is_night)
}

/// Translates an English UI key via GoodMorning's bundled `translations.json`.
pub fn tr(locale: Locale, key: &str) -> String {
    Translator::embedded().t(locale, key)
}

/// Translates an English UI key via GoodMorning's catalog when present, falling back to
/// `zh_fallback` for Simplified Chinese when a key is specific to the Rust app shell.
pub fn tr_or(locale: Locale, key: &str, zh_fallback: &str) -> String {
    if locale == Locale::En {
        return key.to_string();
    }
    let catalog = Translator::embedded();
    if catalog.contains_key(key) {
        catalog.t(locale, key)
    } else {
        zh_fallback.to_string()
    }
}

/// Translates an English UI template key with `{name}` placeholder interpolation.
pub fn tr_args(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    Translator::embedded().t_args(locale, key, args)
}

/// Builds a ready-to-run Rune [`AppSpec`] for GoodMorning with bundled fonts and asset registry
/// setup wired automatically.
pub fn build_app_spec(
    title: &'static str,
    size: (f32, f32),
    init: fn() -> GoodMorningAppState,
) -> AppSpec<GoodMorningAppState> {
    let mut spec = AppSpec::new(title, size, init, app_view);
    assets::apply_spec_fonts(&mut spec);
    spec.setup = Some(|s: &mut GoodMorningAppState, waker| {
        s.assets = Some(AssetRegistry::load(waker, ""));
    });
    spec
}

/// Standalone view helper matching `AppSpec` signature.
pub fn view(state: &GoodMorningAppState, cx: &mut Cx<GoodMorningAppState>) -> El {
    app_view(state, cx)
}

/// Returns the default edition kind (`Gm` or `Gn`) for a given night flag.
#[inline]
pub const fn edition_for_night(is_night: bool) -> EditionKind {
    if is_night {
        EditionKind::Gn
    } else {
        EditionKind::Gm
    }
}
