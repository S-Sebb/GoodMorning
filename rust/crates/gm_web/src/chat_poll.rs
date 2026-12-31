//! Pure, host-testable chat queue polling and HTTP 404 recovery decisions shared by
//! `gm_web::host` (`wasm32`) and unit tests on the host target.

use gm_core::client::ApiError;
use gm_core::secondary::QueueStatusResponse;

/// Active polling strategy for the currently viewed conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChatPollMode {
    /// Poll `GET /api/chats/<id>` until the active turn finishes or pauses.
    #[default]
    Detail,
    /// Poll `GET /api/queue` while the conversation or reply awaits gateway dispatch.
    Queued,
}

/// Number of `GET /api/chats/<id>` 404 retries allowed immediately after a queued chat leaves
/// `/api/queue` while the gateway is still active (`queue.active == Some(true)`).
pub const DISPATCH_404_GRACE_POLLS: u8 = 2;

/// Returns `true` for auth or maintenance errors that must stop polling immediately.
pub fn is_auth_or_maintenance_error(err: &ApiError) -> bool {
    matches!(
        err,
        ApiError::Unauthorized | ApiError::PasswordChangeRequired | ApiError::Maintenance { .. }
    )
}

/// Returns `true` for poll errors that should stop automatic retry loops immediately.
pub fn is_terminal_poll_error(err: &ApiError) -> bool {
    is_auth_or_maintenance_error(err) || err.is_not_found()
}

/// Selects the initial chat polling mode from a send/reply receipt's `queued` flag.
pub fn poll_mode_for_receipt(queued: bool) -> ChatPollMode {
    if queued {
        ChatPollMode::Queued
    } else {
        ChatPollMode::Detail
    }
}

/// Checks `/api/queue` for a queued form/permission reply when `GET /api/chats/<id>` reports
/// `reservation_required == Some(false)`.
pub fn queued_reply_for_detail(
    reservation_required: Option<bool>,
    chat_id: &str,
    queue: Option<&QueueStatusResponse>,
) -> Option<(u32, u32)> {
    if reservation_required != Some(false) {
        return None;
    }
    let q = queue?;
    let entry = q.find_chat_reply_entry(chat_id)?;
    Some((entry.position, q.normalized_depth(entry.position)))
}

/// Outcome of polling `GET /api/queue` for a queued conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePollOutcome {
    StillQueued { position: u32, depth: u32 },
    LeftQueue { dispatch_404_grace: u8 },
}

/// Classifies a `GET /api/queue` response for `chat_id`.
pub fn classify_queue_poll(chat_id: &str, queue_resp: &QueueStatusResponse) -> QueuePollOutcome {
    if let Some(entry) = queue_resp.find_chat_entry(chat_id) {
        QueuePollOutcome::StillQueued {
            position: entry.position,
            depth: queue_resp.normalized_depth(entry.position),
        }
    } else {
        QueuePollOutcome::LeftQueue {
            dispatch_404_grace: if queue_resp.active == Some(true) {
                DISPATCH_404_GRACE_POLLS
            } else {
                0
            },
        }
    }
}

/// Action to take after `GET /api/chats/<id>` returns HTTP 404 and `/api/queue` is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatDetail404Outcome {
    RestoreQueued { position: u32, depth: u32 },
    RetryDispatchGrace,
    TerminalError,
    RetryQueueBackoff,
    Unavailable,
}

/// Decides how to handle a `GET /api/chats/<id>` HTTP 404 response given the follow-up
/// `GET /api/queue` result, remaining dispatch grace retries, and current queued state.
pub fn decide_chat_detail_404(
    chat_id: &str,
    queue_res: &Result<QueueStatusResponse, ApiError>,
    dispatch_404_grace: u8,
    is_queued: bool,
) -> ChatDetail404Outcome {
    match queue_res {
        Ok(q) => {
            if let Some(entry) = q.find_chat_entry(chat_id) {
                ChatDetail404Outcome::RestoreQueued {
                    position: entry.position,
                    depth: q.normalized_depth(entry.position),
                }
            } else if q.active == Some(true) && dispatch_404_grace > 0 {
                ChatDetail404Outcome::RetryDispatchGrace
            } else {
                ChatDetail404Outcome::Unavailable
            }
        }
        Err(q_err) if is_auth_or_maintenance_error(q_err) => ChatDetail404Outcome::TerminalError,
        Err(q_err) if !is_terminal_poll_error(q_err) && is_queued => {
            ChatDetail404Outcome::RetryQueueBackoff
        }
        Err(_) => ChatDetail404Outcome::Unavailable,
    }
}

/// Determines the next polling mode after `GET /api/chats/<id>` succeeds, or `None` to stop.
pub fn next_chat_poll_after_detail(
    detected_queued_reply: Option<(u32, u32)>,
    is_queued: bool,
    is_busy_or_waiting: bool,
) -> Option<ChatPollMode> {
    if detected_queued_reply.is_some() || is_queued {
        Some(ChatPollMode::Queued)
    } else if is_busy_or_waiting {
        Some(ChatPollMode::Detail)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::appearance::EditionKind;
    use gm_core::secondary::QueueItem;

    fn queue_with(items: Vec<QueueItem>, depth: u32, active: Option<bool>) -> QueueStatusResponse {
        QueueStatusResponse {
            queue: items,
            depth,
            active,
        }
    }

    fn item(work: &str, position: u32, chat: Option<&str>) -> QueueItem {
        QueueItem {
            work: work.into(),
            position,
            chat: chat.map(Into::into),
            job: None,
            date: None,
            edition: (work == "generate").then_some(EditionKind::Gm),
            previous: None,
        }
    }

    #[test]
    fn queued_new_chat_updates_position_leaves_queue_and_uses_404_grace_when_active() {
        // Starts queued at position 2 of 3.
        let q1 = queue_with(
            vec![item("generate", 1, None), item("chat", 2, Some("c1"))],
            3,
            Some(true),
        );
        assert_eq!(
            classify_queue_poll("c1", &q1),
            QueuePollOutcome::StillQueued {
                position: 2,
                depth: 3,
            }
        );

        // Advances to position 1 of 1.
        let q2 = queue_with(vec![item("chat", 1, Some("c1"))], 0, Some(true));
        assert_eq!(
            classify_queue_poll("c1", &q2),
            QueuePollOutcome::StillQueued {
                position: 1,
                depth: 1,
            }
        );

        // Leaves queue while gateway is active -> grants 2 grace 404 polls.
        let q_active = queue_with(vec![], 0, Some(true));
        assert_eq!(
            classify_queue_poll("c1", &q_active),
            QueuePollOutcome::LeftQueue {
                dispatch_404_grace: DISPATCH_404_GRACE_POLLS,
            }
        );
        assert_eq!(
            decide_chat_detail_404("c1", &Ok(q_active.clone()), 2, false),
            ChatDetail404Outcome::RetryDispatchGrace
        );
        assert_eq!(
            decide_chat_detail_404("c1", &Ok(q_active.clone()), 1, false),
            ChatDetail404Outcome::RetryDispatchGrace
        );
        assert_eq!(
            decide_chat_detail_404("c1", &Ok(q_active), 0, false),
            ChatDetail404Outcome::Unavailable
        );

        // Leaves queue while gateway is idle -> no grace window.
        let q_idle = queue_with(vec![], 0, Some(false));
        assert_eq!(
            classify_queue_poll("c1", &q_idle),
            QueuePollOutcome::LeftQueue {
                dispatch_404_grace: 0,
            }
        );
        assert_eq!(
            decide_chat_detail_404("c1", &Ok(q_idle), 2, false),
            ChatDetail404Outcome::Unavailable
        );
    }

    #[test]
    fn detail_404_while_queued_restores_queued_state_or_backs_off_on_transient_queue_error() {
        let q = queue_with(vec![item("chat", 2, Some("c_new"))], 4, Some(true));
        assert_eq!(
            decide_chat_detail_404("c_new", &Ok(q), 0, false),
            ChatDetail404Outcome::RestoreQueued {
                position: 2,
                depth: 4,
            }
        );

        let transient = Err(ApiError::Network("offline".into()));
        assert_eq!(
            decide_chat_detail_404("c_new", &transient, 0, true),
            ChatDetail404Outcome::RetryQueueBackoff
        );
        assert_eq!(
            decide_chat_detail_404("c_new", &transient, 0, false),
            ChatDetail404Outcome::Unavailable
        );

        let unauth = Err(ApiError::Unauthorized);
        assert_eq!(
            decide_chat_detail_404("c_new", &unauth, 2, true),
            ChatDetail404Outcome::TerminalError
        );
        let maint = Err(ApiError::Maintenance {
            retry_after: Some(5),
            message: Some("updating".into()),
        });
        assert_eq!(
            decide_chat_detail_404("c_new", &maint, 2, true),
            ChatDetail404Outcome::TerminalError
        );
    }

    #[test]
    fn detail_404_when_absent_from_queue_reports_unavailable() {
        let q = queue_with(vec![item("chat", 1, Some("other"))], 1, Some(true));
        assert_eq!(
            decide_chat_detail_404("missing", &Ok(q), 0, true),
            ChatDetail404Outcome::Unavailable
        );

        let queue_404 = Err(ApiError::HttpStatus {
            status: 404,
            message: "not found".into(),
        });
        assert_eq!(
            decide_chat_detail_404("missing", &queue_404, 2, true),
            ChatDetail404Outcome::Unavailable
        );
    }

    #[test]
    fn reservation_required_false_detects_only_queued_reply_entries() {
        let q_reply = queue_with(vec![item("reply", 2, Some("c1"))], 3, Some(true));
        let q_chat = queue_with(vec![item("chat", 2, Some("c1"))], 3, Some(true));

        assert_eq!(
            queued_reply_for_detail(Some(false), "c1", Some(&q_reply)),
            Some((2, 3))
        );
        assert_eq!(
            next_chat_poll_after_detail(Some((2, 3)), false, false),
            Some(ChatPollMode::Queued)
        );
        assert_eq!(
            queued_reply_for_detail(Some(true), "c1", Some(&q_reply)),
            None
        );
        assert_eq!(queued_reply_for_detail(None, "c1", Some(&q_reply)), None);
        assert_eq!(
            queued_reply_for_detail(Some(false), "c1", Some(&q_chat)),
            None
        );
        assert_eq!(queued_reply_for_detail(Some(false), "c1", None), None);
    }

    #[test]
    fn receipt_and_post_detail_select_queued_vs_detail_poll_mode() {
        assert_eq!(poll_mode_for_receipt(true), ChatPollMode::Queued);
        assert_eq!(poll_mode_for_receipt(false), ChatPollMode::Detail);

        assert_eq!(
            next_chat_poll_after_detail(None, true, false),
            Some(ChatPollMode::Queued)
        );
        assert_eq!(
            next_chat_poll_after_detail(None, false, true),
            Some(ChatPollMode::Detail)
        );
        assert_eq!(next_chat_poll_after_detail(None, false, false), None);
    }
}
