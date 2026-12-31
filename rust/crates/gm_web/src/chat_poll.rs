//! Pure, host-testable chat queue polling and HTTP 404 recovery decisions shared by
//! `gm_web::host` (`wasm32`) and unit tests on the host target.

use gm_core::chat::ChatRunState;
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

/// Outcome of inspecting `GET /api/queue` after `GET /api/chats/<id>` succeeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailQueueOutcome {
    /// No queued turn or reply found.
    None,
    /// A queued form/permission reply (`work == "reply"`) is awaiting dispatch.
    QueuedReply { position: u32, depth: u32 },
    /// A queued chat follow-up (`work == "chat" | "reply"`) is awaiting dispatch on an `Idle` chat.
    QueuedChat { position: u32, depth: u32 },
    /// Queue was empty while `active == Some(true)` on an `Idle` reselection or `reservation_required == false`
    /// waiting turn: re-fetch chat detail once in case `GET /api/queue`'s `pump_queue()` just dispatched it.
    RecheckDetailForPumpRace,
    /// Transient `GET /api/queue` failure during reload/reselection queue recovery: preserve recovery
    /// intent and retry with bounded backoff.
    RetryQueueCheckLater,
    /// Auth or maintenance error returned by `GET /api/queue`; must stop polling and propagate.
    TerminalError,
}

/// Returns `true` when a successful `GET /api/chats/<id>` should be followed by `GET /api/queue`.
pub fn should_check_queue_after_detail(
    reservation_required: Option<bool>,
    state: &ChatRunState,
    check_queue_on_idle: bool,
) -> bool {
    reservation_required == Some(false) || (check_queue_on_idle && *state == ChatRunState::Idle)
}

/// Classifies a follow-up `GET /api/queue` response after a successful `GET /api/chats/<id>`.
pub fn classify_detail_queue_check(
    chat_id: &str,
    reservation_required: Option<bool>,
    state: &ChatRunState,
    check_queue_on_idle: bool,
    queue_res: &Result<QueueStatusResponse, ApiError>,
) -> DetailQueueOutcome {
    match queue_res {
        Ok(q) => {
            if let Some((position, depth)) =
                queued_reply_for_detail(reservation_required, chat_id, Some(q))
            {
                DetailQueueOutcome::QueuedReply { position, depth }
            } else if reservation_required == Some(false) && q.active == Some(true) {
                DetailQueueOutcome::RecheckDetailForPumpRace
            } else if check_queue_on_idle && *state == ChatRunState::Idle {
                if let Some(entry) = q.find_chat_entry(chat_id) {
                    DetailQueueOutcome::QueuedChat {
                        position: entry.position,
                        depth: q.normalized_depth(entry.position),
                    }
                } else if q.active == Some(true) {
                    DetailQueueOutcome::RecheckDetailForPumpRace
                } else {
                    DetailQueueOutcome::None
                }
            } else {
                DetailQueueOutcome::None
            }
        }
        Err(q_err) if is_auth_or_maintenance_error(q_err) => DetailQueueOutcome::TerminalError,
        Err(q_err) if q_err.is_not_found() => DetailQueueOutcome::None,
        Err(_) if check_queue_on_idle || reservation_required == Some(false) => {
            DetailQueueOutcome::RetryQueueCheckLater
        }
        Err(_) => DetailQueueOutcome::None,
    }
}

/// Action to take when `GET /api/queue` fails while polling a queued conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePollErrorOutcome {
    /// Auth or maintenance error: stop polling immediately.
    TerminalError,
    /// Queue endpoint returned HTTP 404: fall back to polling `GET /api/chats/<id>`.
    FallbackToDetail,
    /// Transient error: retry `GET /api/queue` with backoff.
    RetryBackoff,
}

/// Decides how to handle a `GET /api/queue` error during queued chat polling.
pub fn decide_queue_poll_error(err: &ApiError) -> QueuePollErrorOutcome {
    if is_auth_or_maintenance_error(err) {
        QueuePollErrorOutcome::TerminalError
    } else if err.is_not_found() {
        QueuePollErrorOutcome::FallbackToDetail
    } else {
        QueuePollErrorOutcome::RetryBackoff
    }
}

/// Action to take after `GET /api/chats/<id>` returns HTTP 404 and `/api/queue` is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatDetail404Outcome {
    RestoreQueued { position: u32, depth: u32 },
    RetryDispatchGrace,
    TerminalError,
    RetryQueueBackoff,
    RetryDetailBackoff,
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
        Err(q_err) if q_err.is_not_found() => ChatDetail404Outcome::Unavailable,
        Err(_) if is_queued => ChatDetail404Outcome::RetryQueueBackoff,
        Err(_) => ChatDetail404Outcome::RetryDetailBackoff,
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
            ChatDetail404Outcome::RetryDetailBackoff
        );

        let server_500 = Err(ApiError::HttpStatus {
            status: 500,
            message: "internal".into(),
        });
        assert_eq!(
            decide_chat_detail_404("c_new", &server_500, 0, false),
            ChatDetail404Outcome::RetryDetailBackoff
        );
        assert_eq!(
            decide_chat_detail_404("c_new", &server_500, 0, true),
            ChatDetail404Outcome::RetryQueueBackoff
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

    #[test]
    fn detail_queue_check_detects_queued_followup_pump_race_and_terminal_errors() {
        assert!(should_check_queue_after_detail(
            None,
            &ChatRunState::Idle,
            true
        ));
        assert!(!should_check_queue_after_detail(
            None,
            &ChatRunState::Idle,
            false
        ));
        assert!(should_check_queue_after_detail(
            Some(false),
            &ChatRunState::Waiting,
            false
        ));
        assert!(!should_check_queue_after_detail(
            None,
            &ChatRunState::Running,
            true
        ));

        let q_chat = queue_with(vec![item("chat", 2, Some("c1"))], 4, Some(true));
        assert_eq!(
            classify_detail_queue_check("c1", None, &ChatRunState::Idle, true, &Ok(q_chat.clone())),
            DetailQueueOutcome::QueuedChat {
                position: 2,
                depth: 4,
            }
        );
        assert_eq!(
            classify_detail_queue_check("c1", None, &ChatRunState::Idle, false, &Ok(q_chat)),
            DetailQueueOutcome::None
        );

        let q_reply = queue_with(vec![item("reply", 1, Some("c1"))], 2, Some(true));
        assert_eq!(
            classify_detail_queue_check(
                "c1",
                Some(false),
                &ChatRunState::Waiting,
                false,
                &Ok(q_reply)
            ),
            DetailQueueOutcome::QueuedReply {
                position: 1,
                depth: 2,
            }
        );

        let q_empty_active = queue_with(vec![], 0, Some(true));
        assert_eq!(
            classify_detail_queue_check("c1", None, &ChatRunState::Idle, true, &Ok(q_empty_active)),
            DetailQueueOutcome::RecheckDetailForPumpRace
        );

        let q_empty_idle = queue_with(vec![], 0, Some(false));
        assert_eq!(
            classify_detail_queue_check("c1", None, &ChatRunState::Idle, true, &Ok(q_empty_idle)),
            DetailQueueOutcome::None
        );

        assert_eq!(
            classify_detail_queue_check(
                "c1",
                None,
                &ChatRunState::Idle,
                true,
                &Err(ApiError::Unauthorized)
            ),
            DetailQueueOutcome::TerminalError
        );
        assert_eq!(
            classify_detail_queue_check(
                "c1",
                Some(false),
                &ChatRunState::Waiting,
                false,
                &Err(ApiError::Maintenance {
                    retry_after: Some(10),
                    message: Some("updating".into()),
                })
            ),
            DetailQueueOutcome::TerminalError
        );
        assert_eq!(
            classify_detail_queue_check(
                "c1",
                Some(false),
                &ChatRunState::Waiting,
                false,
                &Ok(queue_with(vec![], 0, Some(true)))
            ),
            DetailQueueOutcome::RecheckDetailForPumpRace
        );
        assert_eq!(
            classify_detail_queue_check(
                "c1",
                None,
                &ChatRunState::Idle,
                true,
                &Err(ApiError::Network("timeout".into()))
            ),
            DetailQueueOutcome::RetryQueueCheckLater
        );
        assert_eq!(
            classify_detail_queue_check(
                "c1",
                None,
                &ChatRunState::Idle,
                true,
                &Err(ApiError::HttpStatus {
                    status: 404,
                    message: "missing".into(),
                })
            ),
            DetailQueueOutcome::None
        );
    }

    #[test]
    fn queue_poll_error_falls_back_to_detail_on_404_and_stops_on_auth() {
        let queue_404 = ApiError::HttpStatus {
            status: 404,
            message: "not found".into(),
        };
        assert_eq!(
            decide_queue_poll_error(&queue_404),
            QueuePollErrorOutcome::FallbackToDetail
        );
        assert_eq!(
            decide_queue_poll_error(&ApiError::Unauthorized),
            QueuePollErrorOutcome::TerminalError
        );
        assert_eq!(
            decide_queue_poll_error(&ApiError::PasswordChangeRequired),
            QueuePollErrorOutcome::TerminalError
        );
        assert_eq!(
            decide_queue_poll_error(&ApiError::Maintenance {
                retry_after: Some(3),
                message: None,
            }),
            QueuePollErrorOutcome::TerminalError
        );
        assert_eq!(
            decide_queue_poll_error(&ApiError::Network("offline".into())),
            QueuePollErrorOutcome::RetryBackoff
        );
        assert_eq!(
            decide_queue_poll_error(&ApiError::HttpStatus {
                status: 500,
                message: "boom".into(),
            }),
            QueuePollErrorOutcome::RetryBackoff
        );
    }
}
