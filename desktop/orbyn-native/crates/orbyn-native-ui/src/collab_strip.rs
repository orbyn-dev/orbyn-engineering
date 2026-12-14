//! Phase 1 stub: multi-bot collaboration presence strip.

use crate::bot_face::BotRole;

/// Placeholder entry for an active bot shown in the collaboration strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollabMember {
    pub id: String,
    pub label: String,
    pub role: BotRole,
}

/// Placeholder model for Phase 1 `CollabStrip`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CollabStripModel {
    pub members: Vec<CollabMember>,
}
