//! Android widget sync & chat-departure bridge (`gm_android::widgets`).
//!
//! Triggers GoodMorning's existing Java `Sync.inBackground` and `Sync.departed` over JNI so
//! all 13 home-screen widgets (`Widgets$*`), reminders, and away timers stay in sync without
//! writing duplicate snapshot files or waking Rust on widget broadcasts.

use crate::jni_bridge;

/// Requests a background Java `Sync` refresh after state-changing mutations (schedule ticks,
/// appearance/language/location saves, finished briefings, or chat sends).
pub fn refresh_widgets_via_sync() {
    jni_bridge::trigger_sync();
}

/// Reports leaving or switching away from `chat_id` so Java `Sync.departed` starts the chat
/// widget's away timer accurately.
pub fn notify_chat_departed(chat_id: &str) {
    if chat_id.len() == 32 && chat_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        jni_bridge::notify_chat_departed(chat_id);
    }
}
