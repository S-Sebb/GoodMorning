//! Cozy restyled GoodMorning secondary views and modal sheets (`gm_app::views`).

pub mod about_me;
pub mod activity;
pub mod letters;
pub mod location;
pub mod patch_notes;
pub mod settings;

pub use about_me::about_me_view;
pub use activity::floating_activity_window;
pub use letters::letters_view;
pub use location::location_modal;
pub use patch_notes::patch_notes_modal;
pub use settings::settings_modal;

/// Lets a time zone such as `America/Argentina/Comodoro_Rivadavia` wrap at its separators on
/// narrow cards, and keeps `UTC-03:00` in one piece.
pub(crate) fn wrappable_zone(zone: &str) -> String {
    zone.replace('/', "/\u{200b}")
        .replace('_', "_\u{200b}")
        .replace("UTC-", "UTC\u{2212}")
}
