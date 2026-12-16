//! Orbyn's own Pi extension: a small file, written into the run's private folder, that registers only the
//! run's MCP tools (`pi_extension.mjs`). The engine host loads exactly this file and checks its hash before
//! every launch (docs/engine-host-protocol.md, Pi family).
//!
//! The extension file never carries the run's token. The endpoint, token included, sits in an owner-only file
//! beside it, and Pi's environment names only that file's path, so the token is in no argument, no
//! environment and no frame (the same rule as the ACP bridge).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::agents::acp_mcp_bridge::write_endpoint;
use crate::error::{CoreError, Result};
use crate::util::{sha256_hex, write_private};

/// The extension, built into the program so a build cannot lose it.
const SOURCE: &str = include_str!("extension.mjs");
/// The file's name inside a run's folder.
const FILE: &str = "orbyn-mcp.mjs";
/// The variable Pi's environment gets: the path of the file that holds the endpoint. The host accepts this name only.
const ENDPOINT_FILE_ENV: &str = "ORBYN_PI_MCP_ENDPOINT_FILE";

/// What a Pi `open` carries for the extension.
pub struct PiExtension {
    pub path: PathBuf,
    pub sha256: String,
    endpoint_file: Option<PathBuf>,
}

impl PiExtension {
    /// Writes the extension into `run_dir` owner-only, and writes the MCP endpoint file only when
    /// `endpoint` is present.
    pub fn install(run_dir: &Path, endpoint: Option<&str>) -> Result<Self> {
        let path = run_dir.join(FILE);
        write_private(&path, SOURCE.as_bytes()).map_err(unavailable)?;
        let endpoint_file = match endpoint {
            Some(url) => Some(write_endpoint(run_dir, url).map_err(unavailable)?),
            None => None,
        };
        Ok(Self {
            path,
            sha256: sha256_hex(SOURCE.as_bytes()),
            endpoint_file,
        })
    }

    /// The `open` option fields: the file, the hash the host checks, and (when an MCP endpoint
    /// was provided) the one variable the extension reads.
    pub fn fields(&self) -> Value {
        let mut fields = serde_json::Map::new();
        fields.insert("extensionPath".into(), json!(self.path));
        fields.insert("extensionSha256".into(), json!(self.sha256));
        if let Some(endpoint_file) = &self.endpoint_file {
            fields.insert(
                "extensionEnv".into(),
                json!({ (ENDPOINT_FILE_ENV): endpoint_file }),
            );
        }
        Value::Object(fields)
    }
}

fn unavailable(error: CoreError) -> CoreError {
    CoreError::EngineUnavailable(format!(
        "Orbyn could not prepare its tools for Pi: {error} Try again."
    ))
}

#[cfg(test)]
#[path = "extension_tests.rs"]
mod tests;
