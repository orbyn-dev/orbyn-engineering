//! Starting an ACP agent process, unconfined or under the run's confinement, with
//! the one Antigravity path that carries its browser sign-in release.

use std::ffi::OsString;

use super::antigravity;
use crate::agents::driver::pipes::{EngineProcess, spawn_engine_confined, spawn_engine_with};
use crate::error::Result;

/// Spawns the engine process for one run or session operation.
pub(super) fn spawn_confined_for(
    family: &str,
    command: &crate::host::process::ResolvedCommand,
    args: &[OsString],
    cwd: &std::path::Path,
    env: &[(&str, &str)],
    confine: Option<&crate::host::confine::Confinement>,
    secret_source: Option<&crate::agents::driver::host::SecretSource>,
) -> Result<EngineProcess> {
    if antigravity::is_antigravity(family) {
        antigravity::spawn_confined_with_secret(command, args, cwd, env, confine, secret_source)
    } else if confine.is_some() {
        spawn_engine_confined(command, args, cwd, env, confine)
    } else {
        spawn_engine_with(command, args, cwd, env)
    }
}
