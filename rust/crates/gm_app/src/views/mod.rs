//! Cozy restyled GoodMorning secondary views and modal sheets (`gm_app::views`).

pub mod about_me;
pub mod activity;
pub mod letters;
pub mod location;
pub mod patch_notes;
pub mod settings;

pub use about_me::about_me_view;
pub use activity::activity_drawer;
pub use letters::letters_view;
pub use location::location_modal;
pub use patch_notes::patch_notes_modal;
pub use settings::settings_modal;
