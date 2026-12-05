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
const SOURCE: &str = include_str!("pi_extension.mjs");
/// The file's name inside a run's folder.
const FILE: &str = "orbyn-mcp.mjs";
/// The variable Pi's environment gets: the path of the file that holds the endpoint. The host accepts this name only.
const ENDPOINT_FILE_ENV: &str = "ORBYN_PI_MCP_ENDPOINT_FILE";

/// What a Pi `open` carries for the extension.
pub struct PiExtension {
    pub path: PathBuf,
    pub sha256: String,
    endpoint_file: PathBuf,
}

impl PiExtension {
    /// Writes the extension and the endpoint file into `run_dir`, owner-only.
    pub fn install(run_dir: &Path, endpoint: &str) -> Result<Self> {
        let path = run_dir.join(FILE);
        write_private(&path, SOURCE.as_bytes()).map_err(unavailable)?;
        let endpoint_file = write_endpoint(run_dir, endpoint).map_err(unavailable)?;
        Ok(Self {
            path,
            sha256: sha256_hex(SOURCE.as_bytes()),
            endpoint_file,
        })
    }

    /// The `open` option fields: the file, the hash the host checks, and the one variable the extension reads.
    pub fn fields(&self) -> Value {
        json!({
            "extensionPath": self.path,
            "extensionSha256": self.sha256,
            "extensionEnv": { (ENDPOINT_FILE_ENV): self.endpoint_file },
        })
    }
}

fn unavailable(error: CoreError) -> CoreError {
    CoreError::EngineUnavailable(format!(
        "Orbyn could not prepare its tools for Pi: {error} Try again."
    ))
}

#[cfg(test)]
#[path = "pi_extension_tests.rs"]
mod tests;
