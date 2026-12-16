//! Provider executable location and the person's per-connection executable override.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::readiness::ReadinessRuntime;

wire_enum! {
/// Whether the executable chosen for a connection could be used.
pub enum ExecutableValidation {
    /// The file exists, can be launched, and the engine's runtime check passed.
    Ok,
    /// No file exists at the chosen or resolved path.
    Missing,
    /// The file exists but cannot be launched as a program.
    NotExecutable,
    /// The program ran but the engine's runtime check refused it.
    Incompatible,
}
}

wire! {
/// The executable resolved for a provider connection, with the validation the person needs.
pub struct ProviderExecutableView {
    /// The connection asked about: a base engine id or a named connection id.
    pub engine: String,
    /// The runtime source, resolved path and version the probe saw.
    pub runtime: ReadinessRuntime,
    /// Whether the executable can be used as it stands.
    pub validation: ExecutableValidation,
    /// Plain explanation of a problem, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub explanation: Option<String>,
    /// The saved override that applies to this connection (its own or its family's), when one
    /// is set; absent means Orbyn's default location is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub override_path: Option<String>,
}
}

wire! {
/// Sets a connection's executable to an absolute path. The path is validated before saving;
/// a missing or non-executable file is saved so readiness can explain it, and is reported in
/// the answer rather than silently ignored.
#[serde(deny_unknown_fields)]
pub struct ProviderExecutableRequest {
    pub path: String,
    /// The override path the caller last read; a changed one is `409 executable_conflict`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_current: Option<String>,
}
}
