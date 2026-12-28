//! Typed models for Secretary Chat, Quick Chat, interactive question forms, permissions,
//! action receipts, and binary chat attachments (`src/goodmorning/web/briefing_chat.py`,
//! `chat_actions.py`, `chat_uploads.py`, `quick_chat.py`).

use crate::appearance::EditionKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default message history page size for `GET /api/chats/<id>`.
pub const DEFAULT_CHAT_LIMIT: u32 = 100;

/// Maximum allowed message history page size (`briefing_chat.py::Chats::status`).
pub const MAX_CHAT_LIMIT: u32 = 1000;

/// Maximum chat message length in characters (`briefing_chat.py::MESSAGE_CHARS`).
pub const MAX_CHAT_MESSAGE_CHARS: usize = 8000;

/// Inactivity window (seconds) after which Quick Chat / Secretary starts a fresh conversation.
pub const RESUME_INACTIVITY_SECONDS: u64 = 15 * 60;

/// Built-in or custom secretary avatar image URLs (`AVATAR_FILES` / `avatar_settings`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AvatarOption {
    pub id: String,
    #[serde(default)]
    pub night: Option<String>,
    #[serde(default)]
    pub day: Option<String>,
    #[serde(default, rename = "nightAnimated")]
    pub night_animated: Option<String>,
    #[serde(default, rename = "dayAnimated")]
    pub day_animated: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
}

/// Conversation mode (`"secretary"`, `"initialize"`, legacy `"todo"` / `"eureka"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatMode {
    #[default]
    Secretary,
    Initialize,
    Todo,
    Eureka,
    #[serde(other)]
    Unknown,
}

impl ChatMode {
    pub const fn as_str(&self) -> &'static str {
        match self {
            ChatMode::Secretary => "secretary",
            ChatMode::Initialize => "initialize",
            ChatMode::Todo => "todo",
            ChatMode::Eureka => "eureka",
            ChatMode::Unknown => "secretary",
        }
    }
}

/// Live run state of a chat conversation (`briefing_chat.py::Chats::status`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRunState {
    #[default]
    Idle,
    Starting,
    Running,
    Waiting,
    Uncertain,
    Unavailable,
    #[serde(other)]
    Unknown,
}

/// Summary row returned inside `GET /api/chats` and `GET /api/app-chat`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatSummary {
    pub id: String,
    pub mode: ChatMode,
    pub title: String,
    #[serde(default)]
    pub title_pending: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub created: Option<f64>,
    #[serde(default)]
    pub active: f64,
}

/// Response for `GET /api/chats`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatListResponse {
    #[serde(rename = "defaultMode", default)]
    pub default_mode: String,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub theme: EditionKind,
    #[serde(default)]
    pub secretary_name: Option<String>,
    #[serde(default)]
    pub avatar: String,
    #[serde(default)]
    pub avatars: Vec<AvatarOption>,
    #[serde(default)]
    pub chats: Vec<ChatSummary>,
}

/// Response for `GET /api/app-chat`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppChatResponse {
    #[serde(default)]
    pub chat: Option<ChatSummary>,
}

/// Message sender role.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    User,
    #[default]
    Assistant,
    #[serde(other)]
    Unknown,
}

/// Special message kind emitted by `briefing_chat.py` and `chat_actions.py`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatMessageKind {
    Outreach,
    Question,
    Answer,
    Skipped,
    Expired,
    Note,
    Undelivered,
    Action,
    #[serde(other)]
    Unknown,
}

/// Attachment metadata on a chat turn or returned by `POST /api/chat-uploads/<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatAttachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub removed: bool,
}

impl ChatAttachment {
    /// Returns true if this attachment is a supported previewable image that has not expired.
    pub fn is_image(&self) -> bool {
        !self.removed
            && self
                .mime
                .as_deref()
                .is_some_and(|m| m.starts_with("image/"))
    }

    /// Root-relative image preview URL (`/api/chat-uploads/<id>/image`).
    pub fn image_url(&self) -> String {
        format!("/api/chat-uploads/{}/image", self.id)
    }
}

/// Action chip receipt committed by the secretary (`src/goodmorning/web/chat_actions.py`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatActionReceipt {
    pub operation: String,
    pub target: String,
    #[serde(default)]
    pub setting: Option<String>,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
    #[serde(default)]
    pub seq: Option<u64>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default, rename = "ref")]
    pub target_ref: Option<String>,
}

/// One message or action receipt entry in a chat transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub role: ChatRole,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub kind: Option<ChatMessageKind>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub attachments: Vec<ChatAttachment>,
    #[serde(default)]
    pub turn: Option<String>,
    #[serde(default)]
    pub from_turn: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub action: Option<ChatActionReceipt>,
    #[serde(default)]
    pub at: Option<String>,
}

/// Structured view of renderable parts inside a [`ChatMessage`] for UI layers.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatMessagePart<'a> {
    MarkdownText(&'a str),
    ActionChip {
        receipt: &'a ChatActionReceipt,
        title: &'a str,
    },
    Attachment(&'a ChatAttachment),
    Notice {
        kind: &'a ChatMessageKind,
        text: &'a str,
        reason: Option<&'a str>,
    },
}

impl ChatMessage {
    /// Decomposes this chat message into ordered UI rendering parts (markdown, action chip,
    /// attachments, or status/question/undelivered notices).
    pub fn parts(&self) -> Vec<ChatMessagePart<'_>> {
        let mut out = Vec::new();
        if let Some(action) = self.action.as_ref() {
            out.push(ChatMessagePart::ActionChip {
                receipt: action,
                title: &self.text,
            });
            return out;
        }
        if let Some(kind) = self.kind.as_ref() {
            match kind {
                ChatMessageKind::Expired
                | ChatMessageKind::Skipped
                | ChatMessageKind::Undelivered
                | ChatMessageKind::Note => {
                    out.push(ChatMessagePart::Notice {
                        kind,
                        text: &self.text,
                        reason: self.reason.as_deref(),
                    });
                }
                _ => {
                    if !self.text.is_empty() {
                        out.push(ChatMessagePart::MarkdownText(&self.text));
                    }
                }
            }
        } else if !self.text.is_empty() {
            out.push(ChatMessagePart::MarkdownText(&self.text));
        }
        for att in &self.attachments {
            out.push(ChatMessagePart::Attachment(att));
        }
        out
    }
}

/// Conditional visibility rule for a [`QuestionField`] (`assets/web/questions.js`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionCondition {
    pub key: String,
    pub op: String,
    pub value: serde_json::Value,
}

/// Selectable choice inside a [`QuestionField`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    /// True for custom-schedule rest-day tasks in evening check-ins (`assets/web/browser.js`).
    #[serde(default)]
    pub rest: bool,
}

/// Field schema inside a [`QuestionForm`] (`assets/web/questions.js` & setup/checkin forms).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionField {
    pub key: String,
    #[serde(default, rename = "type")]
    pub field_type: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub custom: bool,
    #[serde(default, rename = "customFirst")]
    pub custom_first: bool,
    /// True for stale-task tidy-up fields in evening check-ins (`briefing_preflight.py`).
    #[serde(default)]
    pub tidy: bool,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default, rename = "minItems")]
    pub min_items: Option<usize>,
    #[serde(default, rename = "maxItems")]
    pub max_items: Option<usize>,
    #[serde(default, rename = "minLength")]
    pub min_length: Option<usize>,
    #[serde(default, rename = "maxLength")]
    pub max_length: Option<usize>,
    #[serde(default)]
    pub minimum: Option<f64>,
    #[serde(default)]
    pub maximum: Option<f64>,
    #[serde(default)]
    pub options: Option<Vec<QuestionOption>>,
    #[serde(default)]
    pub when: Vec<QuestionCondition>,
}

/// Interactive question form posed by the secretary or briefing preflight/check-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestionForm {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub fields: Vec<QuestionField>,
    #[serde(default)]
    pub setup: Option<String>,
    #[serde(default)]
    pub checkin: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub already_done: Vec<String>,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
}

/// Pending tool permission request (`assets/web/questions.js::secretaryPermission`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub id: String,
    pub action: String,
    #[serde(default)]
    pub resources: Vec<String>,
}

/// Full chat conversation response (`GET /api/chats/<id>?limit=...`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatDetailResponse {
    pub chat: String,
    pub mode: ChatMode,
    pub state: ChatRunState,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub forms: Vec<QuestionForm>,
    #[serde(default)]
    pub permissions: Vec<PermissionRequest>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub secretary_name: Option<String>,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub reservation_required: Option<bool>,
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub action_history_unavailable: bool,
    #[serde(default)]
    pub history_limited: bool,
}

/// Lightweight chat status response (`GET /api/chats/<id>/status`, without messages).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatStatusResponse {
    pub chat: String,
    pub mode: ChatMode,
    pub state: ChatRunState,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub forms: Vec<QuestionForm>,
    #[serde(default)]
    pub permissions: Vec<PermissionRequest>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub secretary_name: Option<String>,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub reservation_required: Option<bool>,
}

/// Request body for `POST /api/chats` (start a new conversation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatStartRequest {
    pub id: String,
    pub mode: ChatMode,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

/// Request body for `POST /api/chats/<id>/messages` (append a message to an existing conversation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSendRequest {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

/// Response for `POST /api/chats` and `POST /api/chats/<id>/messages`.
///
/// Supports both direct dispatch (`{"chat": "..."}`) and hosted gateway HTTP 202 queued receipts
/// (`{"queued": true, "position": 1, "depth": 2, "chat": "..."}`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChatRefResponse {
    #[serde(default)]
    pub chat: String,
    #[serde(default)]
    pub queued: bool,
    #[serde(default)]
    pub position: Option<u32>,
    #[serde(default)]
    pub depth: Option<u32>,
}

/// Alias for chat start / send responses.
pub type ChatSendResponse = ChatRefResponse;

/// Response for `POST /api/chats/<id>/seen`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSeenResponse {
    pub seen: bool,
}

/// Request body for `POST /api/chats/<id>/settings/<seq>/claim` (`website_settings.py::claim`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSettingClaimRequest {
    pub setting: String,
    pub page: String,
    pub tap: bool,
}

/// Response body for `POST /api/chats/<id>/settings/<seq>/claim`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatSettingClaimResponse {
    pub claimed: bool,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub seq: Option<u64>,
    #[serde(default)]
    pub setting: Option<String>,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
    #[serde(default)]
    pub operation: Option<String>,
    #[serde(default)]
    pub deadline: Option<f64>,
    #[serde(default)]
    pub target: Option<String>,
}

/// Request body for `POST /api/(chats|jobs)/<id>/form/<req_id>/reply`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormReplyRequest {
    pub answer: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

/// Allowed permission decision values (`briefing_chat.py` & `briefing_server.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionDecision {
    Once,
    Reject,
}

/// Request body for `POST /api/(chats|jobs)/<id>/permission/<req_id>/reply`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionReplyRequest {
    pub decision: PermissionDecision,
}

/// Response for form and permission replies on chats and briefing jobs.
///
/// Direct replies return `answered: Some(true)` (with optional `turn`/`owner`), while hosted
/// gateway HTTP 202 queued receipts omit `answered` and populate `queued`, `position`, `depth`,
/// and `chat` or `job`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReplyResponse {
    #[serde(default)]
    pub answered: Option<bool>,
    #[serde(default)]
    pub turn: Option<String>,
    #[serde(default)]
    pub owner: Option<bool>,
    #[serde(default)]
    pub queued: bool,
    #[serde(default)]
    pub position: Option<u32>,
    #[serde(default)]
    pub depth: Option<u32>,
    #[serde(default)]
    pub chat: Option<String>,
    #[serde(default)]
    pub job: Option<String>,
}

/// Response for `POST /api/chat-uploads/<32-hex>?name=...`.
pub type ChatUploadResponse = ChatAttachment;

/// Response for `GET /api/chat-uploads-check?ids=...`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatUploadsCheckResponse {
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub files: Vec<ChatAttachment>,
}

/// Floating Quick Chat widget configuration (`src/goodmorning/web/quick_chat.py`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickChatConfig {
    #[serde(rename = "workspaceScope")]
    pub workspace_scope: String,
    #[serde(rename = "maxUploadBytes")]
    pub max_upload_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_form_preserves_already_done_round_trip() {
        let json = r#"{
            "id": "frm_1",
            "title": "Evening check-in",
            "checkin": true,
            "already_done": ["Take vitamins", "Walk dog"],
            "fields": []
        }"#;
        let parsed: QuestionForm = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.already_done, vec!["Take vitamins", "Walk dog"]);

        let serialized = serde_json::to_string(&parsed).unwrap();
        let reparsed: QuestionForm = serde_json::from_str(&serialized).unwrap();
        assert_eq!(reparsed, parsed);

        let empty_json = r#"{"id": "frm_2"}"#;
        let empty_parsed: QuestionForm = serde_json::from_str(empty_json).unwrap();
        assert!(empty_parsed.already_done.is_empty());
        assert!(
            !serde_json::to_string(&empty_parsed)
                .unwrap()
                .contains("already_done")
        );
    }
}
