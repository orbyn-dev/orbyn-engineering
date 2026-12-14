//! Wire types for local artifact metadata inspection (`POST /api/tools/inspect-artifact`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
/// Request body for `POST /api/tools/inspect-artifact`: one local file path selected by the person.
#[serde(deny_unknown_fields)]
pub struct InspectArtifactRequest {
    pub path: String,
}
}

wire_enum! {
/// Whether embedded code-signing metadata was observed in the artifact header.
/// Presence never implies cryptographic verification or trust.
pub enum ArtifactSigningStatus {
    PresentUnverified,
    NotFound,
    Unknown,
}
}

wire! {
/// Signing metadata observed from bounded header inspection.
pub struct ArtifactSigningInfo {
    pub status: ArtifactSigningStatus,
    pub label: String,
    pub signer: Option<String>,
    pub source: String,
}
}

wire! {
/// Hard bounds enforced by the local metadata reader.
pub struct ArtifactInspectLimits {
    #[ts(type = "number")]
    pub max_bytes: u64,
    #[ts(type = "number")]
    pub read_cap_bytes: u64,
}
}

wire! {
/// Display-only metadata read from one local artifact. Never contains the full path or raw file bytes.
pub struct ArtifactInspection {
    pub basename: String,
    #[ts(type = "number")]
    pub size_bytes: u64,
    pub format: String,
    pub format_source: String,
    pub architectures: Vec<String>,
    pub signing: ArtifactSigningInfo,
    pub limits: ArtifactInspectLimits,
    pub warnings: Vec<String>,
}
}
