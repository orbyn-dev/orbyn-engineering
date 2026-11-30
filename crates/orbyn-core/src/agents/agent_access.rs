//! The per-run token file an engine's shell reads to reach the agent-device shim
//! routes (docs/devices.md, H27).
//!
//! The raw token is never in argv or the environment: a run's folder holds a file
//! only its owner can read, and the engine gets that path. The folder is removed
//! when the run ends, so the token cannot outlive it.

use std::path::{Path, PathBuf};

use crate::agents::driver::RunSpec;
use crate::error::Result;
use crate::util::write_private;

/// The variable naming the file.
pub const TOKEN_FILE_ENV: &str = "ORBYN_AGENT_TOKEN_FILE";
/// The service origin the route lives on.
pub const SERVICE_URL_ENV: &str = "ORBYN_SERVICE_URL";
/// The thread the token answers for, so a shim never has to guess it.
pub const THREAD_ID_ENV: &str = "ORBYN_THREAD_ID";
/// The file's name inside a run's folder.
pub const TOKEN_FILE: &str = "agent-device-token";

/// Writes `token` in a folder only the current user may enter, and returns the
/// file. The run's cleanup removes it with the folder.
pub fn write_token(run_dir: &Path, token: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(run_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(run_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let file = run_dir.join(TOKEN_FILE);
    write_private(&file, token.as_bytes())?;
    Ok(file)
}

/// What a run adds to its engine's environment. Empty for a confined worker,
/// which H27 does not gate, or when no token file was written.
pub fn env(spec: &RunSpec) -> Vec<(String, String)> {
    if spec.confine.is_some() {
        return Vec::new();
    }
    let file = spec.run_dir.join(TOKEN_FILE);
    if !file.is_file() {
        return Vec::new();
    }
    let Some((service, _)) = spec
        .mcp_url
        .as_deref()
        .and_then(|url| url.rsplit_once("/mcp/"))
    else {
        return Vec::new();
    };
    vec![
        (
            TOKEN_FILE_ENV.to_owned(),
            file.to_string_lossy().into_owned(),
        ),
        (SERVICE_URL_ENV.to_owned(), service.to_owned()),
        (THREAD_ID_ENV.to_owned(), spec.thread_id.clone()),
    ]
}

