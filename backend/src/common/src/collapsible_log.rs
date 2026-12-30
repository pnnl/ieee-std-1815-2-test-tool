//! Shared structured metadata for collapsing per-point station logs in the run summary.

use serde::{Deserialize, Serialize};

/// Tracing field name for [`CollapsibleLog::key`].
pub const COLLAPSE_KEY_FIELD: &str = "collapse_key";
/// Tracing field name for [`CollapsibleLog::message`].
pub const COLLAPSE_MESSAGE_FIELD: &str = "collapse_message";
/// Tracing field name for [`CollapsibleLog::example`].
pub const COLLAPSE_EXAMPLE_FIELD: &str = "collapse_example";

/// Metadata attached to a station `tracing` event so repeated per-point warnings
/// or errors collapse into a single summary row with example point labels.
///
/// Emitted by station binaries via [`CollapsibleLog::warn`] / [`CollapsibleLog::error`]
/// and parsed back out of JSON tracing lines by `web_server::services::process_manager`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollapsibleLog {
    /// Stable grouping identifier within a scenario scope and log level.
    /// Events with the same `key` collapse into one summary row (e.g.
    /// `"ao_write_failed:OutOfRange"` or `"unknown_point:analog_input"`).
    pub key: String,
    /// Plural summary text that replaces the individual log message once two or
    /// more distinct [`Self::example`] values have been seen for [`Self::key`]
    /// (e.g. `"Control loop: AO writes failed: OutOfRange"`).
    pub message: String,
    /// Short label identifying this specific occurrence—typically a point index
    /// such as `"AO32"`, `"BO1"`, or `"122"`—shown in the summary's `Examples:`
    /// annotation (up to 3 samples, plus a count of remaining distinct values).
    pub example: String,
}

impl CollapsibleLog {
    /// Construct collapsible log metadata with all required fields.
    pub fn new(
        key: impl Into<String>,
        message: impl Into<String>,
        example: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            message: message.into(),
            example: example.into(),
        }
    }

    /// Emit a `WARN` tracing event with `detail` as the primary message (shown
    /// when only one occurrence or one distinct example is seen) plus this collapse metadata.
    pub fn warn(&self, detail: impl std::fmt::Display) {
        tracing::warn!(
            collapse_key = %self.key,
            collapse_message = %self.message,
            collapse_example = %self.example,
            "{detail}"
        );
    }

    /// Emit an `ERROR` tracing event with `detail` as the primary message (shown
    /// when only one occurrence or one distinct example is seen) plus this collapse metadata.
    pub fn error(&self, detail: impl std::fmt::Display) {
        tracing::error!(
            collapse_key = %self.key,
            collapse_message = %self.message,
            collapse_example = %self.example,
            "{detail}"
        );
    }

    /// Extract [`CollapsibleLog`] from a `tracing_subscriber` JSON `fields` map.
    /// Returns `Some` only when all three collapse metadata fields are present as strings.
    pub fn from_tracing_fields(
        fields: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<Self> {
        let key = fields.get(COLLAPSE_KEY_FIELD)?.as_str()?;
        let message = fields.get(COLLAPSE_MESSAGE_FIELD)?.as_str()?;
        let example = fields.get(COLLAPSE_EXAMPLE_FIELD)?.as_str()?;
        Some(Self::new(key, message, example))
    }

    /// Return true when a JSON `fields` key is an internal collapse metadata field.
    pub fn is_metadata_field(field_name: &str) -> bool {
        matches!(
            field_name,
            COLLAPSE_KEY_FIELD | COLLAPSE_MESSAGE_FIELD | COLLAPSE_EXAMPLE_FIELD
        )
    }
}
