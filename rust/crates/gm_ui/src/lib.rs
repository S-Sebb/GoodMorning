//! GoodMorning Rune UI foundation (`gm_ui`, Issue #504 Phase 2B).
//!
//! Provides the shared visual design system across Web (`wasm32-unknown-unknown`),
//! Android (`aarch64-linux-android`), and host headless test/preview environments:
//!
//! - [`theme`]: All 12 GoodMorning Day & Night color schemes matching `color_schemes.py` &
//!   `color-schemes.css` verbatim, Soft & Pixel chrome styles, chart & typography tokens, and
//!   `rune_kit::MarkdownStyle` integration.
//! - [`motion`]: SebChat-aligned zero-ghosting solid-opacity spring motion tokens and transitions
//!   that respect `prefers_reduced_motion`.
//! - [`widgets`]: Tactile Soft & Pixel widget library with AccessKit roles, keyboard interaction,
//!   and spring physics.
//! - [`assets`]: Unified WOFF2 font, 54-frame APNG desk scene, WebP cloud backdrop, SVG, and pixel
//!   art asset registry.
//! - [`testing`]: Reusable headless visual & AccessKit test harness (non-wasm32/non-android host).

pub mod assets;
pub mod motion;
pub mod theme;
pub mod widgets;

#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    any(feature = "headless", feature = "tooling", test)
))]
pub mod testing;

pub use assets::{AssetRegistry, DeskVariant, PixelIcon, SceneArt, SvgIcon};
pub use theme::{
    Appearance, ChartTokens, DayScheme, Locale, NightScheme, SceneKind, StyleKind, Theme,
};
