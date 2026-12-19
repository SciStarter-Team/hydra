//! What's said to a language model and what it answers, one message at a
//! time, as a conversation keeps it. Modelled apart from the AWS SDK's
//! types, so that conversations kept between visits don't depend on the
//! SDK ([`crate::concierge::convo`]).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptRole {
    User,
    Assistant,
}

/// One content block within a transcript message. Modeled independently of
/// the AWS SDK types so persisted conversations don't depend on SDK details.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptContent {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
    },
    ToolResult {
        id: String,
        json: serde_json::Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptMsg {
    pub role: TranscriptRole,
    pub content: Vec<TranscriptContent>,
}
