//! Post-run link suggestions: unlinked PR or issue URLs observed during a thread's turn.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
pub enum LinkSuggestionKind {
    Pull,
    Issue,
}
}

wire! {
/// An unlinked PR or issue URL observed during a thread's run.
pub struct ThreadLinkSuggestion {
    pub kind: LinkSuggestionKind,
    pub target_key: String,
    pub url: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub title: Option<String>,
    pub created_at: String,
}
}

wire! {
/// Request body to dismiss one suggested link on a thread.
pub struct DismissLinkSuggestion {
    pub kind: LinkSuggestionKind,
    pub target_key: String,
}
}
