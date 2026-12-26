//! Shared pure-Rust client core for GoodMorning (host Linux, `wasm32-unknown-unknown`, and
//! `aarch64-linux-android`).
//!
//! Zero Rune UI dependency: owns domain/navigation types, typed JSON API models matching
//! `src/goodmorning/web/ui_json.py`, live EN/`zh-CN` i18n, formatting/validation helpers,
//! transport-agnostic HTTP client, and a JSPI-free `wasm32` browser transport.

pub mod appearance;
pub mod bootstrap;
pub mod briefing;
pub mod chat;
pub mod client;
pub mod format;
pub mod i18n;
pub mod schedule;
pub mod secondary;

#[cfg(target_arch = "wasm32")]
pub mod wasm_transport;

pub use appearance::{
    AppRoute, Appearance, AppearanceError, DayScheme, EditionKind, Locale, NightScheme, StyleKind,
};
pub use client::{
    ApiError, GoodMorningClient, HttpBody, HttpMethod, HttpRequest, HttpResponse, HttpTransport,
};
pub use i18n::Translator;
