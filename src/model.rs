use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn same_project(recorded: &str, project: &Path) -> bool {
    let path = Path::new(recorded);
    path.is_absolute()
        && path
            .canonicalize()
            .is_ok_and(|resolved| resolved == project)
}

pub const SESSION_NOT_FOUND: &str = "Session not found for the configured project. Verify that its recorded directory still exists and resolves to this checkout.";

pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub title: String,
    pub updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub message_ref: String,
    pub truncated: bool,
    pub next_offset: Option<usize>,
    pub role: &'static str,
    pub text: String,
}

impl Message {
    pub fn chunk(
        role: &'static str,
        id: &str,
        text: &str,
        selection: Option<(&str, usize)>,
    ) -> Self {
        let message_ref = if id.is_empty() {
            digest(text.as_bytes())
        } else if id.len() > 256 {
            digest(id.as_bytes())
        } else {
            id.to_owned()
        };
        let offset = selection
            .filter(|(wanted, _)| *wanted == message_ref)
            .map_or(0, |(_, offset)| offset);
        let mut chars = text.chars().skip(offset);
        let text: String = chars.by_ref().take(3000).collect();
        let truncated = chars.next().is_some();
        Self {
            role,
            text,
            message_ref,
            truncated,
            next_offset: truncated.then(|| offset + 3000),
        }
    }
}

pub struct Page {
    pub messages: Vec<Message>,
    pub next_cursor: Option<String>,
    pub order: &'static str,
}

pub struct Delegation {
    pub session_id: String,
    pub text: String,
}

pub fn excerpt(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((index, _)) => format!("{}\n[…truncated]", &text[..index]),
        None => text.to_owned(),
    }
}

pub fn message_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
