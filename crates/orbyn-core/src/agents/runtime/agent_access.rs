//! The per-run shim and token file an engine's shell reads to reach the
//! agent-device routes (docs/devices.md, H27).
//!
//! The raw token is never in argv or the environment: a run's folder holds a file
//! only its owner can read, and the engine gets that path. The shim beside it is
//! owner-only and goes first on the engine's search path. The folder is removed
//! when the run ends, so neither can outlive it.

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
/// The folder the engine puts first on its search path.
pub const SHIM_DIR_ENV: &str = "ORBYN_AGENT_SHIM_DIR";
/// The file's name inside a run's folder.
pub const TOKEN_FILE: &str = "agent-device-token";
/// The folder and program the engine finds before the real CLI.
pub const SHIM_DIR: &str = "bin";
pub const SHIM_FILE: &str = "agent-device";
/// The gate itself. It is a POSIX shell script included so a build cannot lose it.
const SHIM: &str = include_str!("agent_device_shim.sh");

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

/// Writes the `agent-device` shim in the run's bin folder, executable only by
/// its owner. The run's cleanup removes it with the folder.
pub fn write_shim(run_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(run_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(run_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let bin = run_dir.join(SHIM_DIR);
    std::fs::create_dir_all(&bin)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700))?;
    }
    let file = bin.join(SHIM_FILE);
    write_private(&file, SHIM.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(file)
}

/// What a run adds to its engine's environment. Empty for a confined worker,
/// which H27 does not gate, or until both the token file and the shim exist.
pub fn env(spec: &RunSpec) -> Vec<(String, String)> {
    if spec.confine.is_some() {
        return Vec::new();
    }
    let file = spec.run_dir.join(TOKEN_FILE);
    let shim = spec.run_dir.join(SHIM_DIR).join(SHIM_FILE);
    if !file.is_file() || !shim.is_file() {
        return Vec::new();
    }
    let Some((service, _)) = spec
        .mcp_url
        .as_deref()
        .and_then(|url| url.rsplit_once("/mcp/"))
    else {
        return Vec::new();
    };
    let shim_dir = spec.run_dir.join(SHIM_DIR);
    let path = path_with_shim(&shim_dir);
    vec![
        (
            SHIM_DIR_ENV.to_owned(),
            shim_dir.to_string_lossy().into_owned(),
        ),
        ("PATH".to_owned(), path),
        (
            TOKEN_FILE_ENV.to_owned(),
            file.to_string_lossy().into_owned(),
        ),
        (SERVICE_URL_ENV.to_owned(), service.to_owned()),
        (THREAD_ID_ENV.to_owned(), spec.thread_id.clone()),
    ]
}

/// Adds `add` to `base`. A name already in `base` is replaced, except `PATH`: the shim
/// folder goes first and the entries `base` already has follow it, so an engine's own
/// configured search path is kept.
pub fn merge_env(base: &mut Vec<(String, String)>, add: Vec<(String, String)>) {
    for (name, value) in add {
        if name == "PATH"
            && let Some(slot) = base.iter_mut().find(|(have, _)| have == "PATH")
        {
            slot.1 = shim_first(&value, &slot.1);
            continue;
        }
        base.retain(|(have, _)| *have != name);
        base.push((name, value));
    }
}

/// `shim_path` starts with the shim folder; its remaining entries are dropped in favour
/// of `existing`, which keeps its own order.
fn shim_first(shim_path: &str, existing: &str) -> String {
    let Some(shim_dir) = std::env::split_paths(shim_path).next() else {
        return existing.to_owned();
    };
    let mut entries = vec![shim_dir.clone()];
    entries.extend(std::env::split_paths(existing).filter(|entry| *entry != shim_dir));
    std::env::join_paths(entries)
        .unwrap_or_else(|_| shim_dir.into_os_string())
        .to_string_lossy()
        .into_owned()
}

/// The engine's search path with the shim's folder first and every inherited
/// entry kept. A path that cannot be joined leaves only the shim, so the real CLI
/// is never found by accident.
fn path_with_shim(shim_dir: &Path) -> String {
    let inherited = std::env::var_os("PATH");
    let widened = crate::host::child_env::widened(inherited.as_deref());
    let mut entries = vec![shim_dir.to_path_buf()];
    entries.extend(std::env::split_paths(&widened).filter(|entry| entry.as_path() != shim_dir));
    std::env::join_paths(entries)
        .unwrap_or_else(|_| shim_dir.as_os_str().to_owned())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::driver::RunKind;
    use crate::testing::TempDir;

    fn spec(run_dir: PathBuf) -> RunSpec {
        RunSpec {
            run_id: "run-1".into(),
            thread_id: "thread-1".into(),
            cwd: run_dir.clone(),
            checkout: run_dir.clone(),
            library: run_dir.clone(),
            local_skills: None,
            prompt: String::new(),
            user_prompt: String::new(),
            context: String::new(),
            kind: RunKind::Turn,
            mode: orbyn_contracts::PermissionMode::Supervised,
            model: None,
            effort: None,
            options: Default::default(),
            resume: None,
            mcp_url: Some("http://127.0.0.1:9/mcp/token".into()),
            server_url: None,
            run_dir,
            confine: None,
            crew_task: None,
            result_schema: None,
            attachments: Vec::new(),
            forge_identity: None,
        }
    }

    /// A search-path list built the way each platform writes one (a colon list on
    /// Unix, a semicolon list on Windows), so the entries stay the same on both.
    fn path_list(entries: &[&str]) -> String {
        std::env::join_paths(entries)
            .expect("a path list this platform can join")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn a_configured_path_keeps_its_entries_after_the_shim_folder() {
        let mut base = vec![
            ("PATH".to_owned(), path_list(&["/opt/tools", "/usr/bin"])),
            ("KEEP".to_owned(), "1".to_owned()),
        ];
        merge_env(
            &mut base,
            vec![
                (
                    "PATH".to_owned(),
                    path_list(&["/run/bin", "/usr/local/bin"]),
                ),
                ("KEEP".to_owned(), "2".to_owned()),
            ],
        );
        let path = &base.iter().find(|(name, _)| name == "PATH").unwrap().1;
        assert_eq!(path, &path_list(&["/run/bin", "/opt/tools", "/usr/bin"]));
        assert_eq!(base.iter().filter(|(name, _)| name == "KEEP").count(), 1);
        assert!(base.contains(&("KEEP".to_owned(), "2".to_owned())));
        // No configured PATH: the shim value stands.
        let mut bare = Vec::new();
        merge_env(
            &mut bare,
            vec![("PATH".to_owned(), path_list(&["/run/bin", "/usr/bin"]))],
        );
        assert_eq!(
            bare,
            vec![("PATH".to_owned(), path_list(&["/run/bin", "/usr/bin"]))]
        );
    }

    #[test]
    fn write_shim_creates_an_owner_only_program() {
        let dir = TempDir::new();
        let run_dir = dir.path().join("run");
        let file = write_shim(&run_dir).unwrap();
        assert_eq!(file, run_dir.join(SHIM_DIR).join(SHIM_FILE));
        assert!(file.is_file());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("#!/bin/sh\n"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(file.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
    }

    #[test]
    fn env_names_the_shim_and_puts_it_first_on_the_search_path() {
        let dir = TempDir::new();
        let run_dir = dir.path().join("run");
        std::fs::create_dir_all(&run_dir).unwrap();
        write_token(&run_dir, "secret-token").unwrap();
        write_shim(&run_dir).unwrap();
        let spec = spec(run_dir.clone());
        let env = env(&spec);
        let value = |name: &str| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let shim_dir = run_dir.join(SHIM_DIR);
        let shim_dir_text = shim_dir.to_string_lossy().into_owned();
        assert_eq!(value(SHIM_DIR_ENV), Some(shim_dir_text.as_str()));
        let token_text = run_dir.join(TOKEN_FILE).to_string_lossy().into_owned();
        assert_eq!(value(TOKEN_FILE_ENV), Some(token_text.as_str()));
        assert_eq!(value(SERVICE_URL_ENV), Some("http://127.0.0.1:9"));
        assert_eq!(value(THREAD_ID_ENV), Some("thread-1"));
        let path = value("PATH").expect("a search path");
        let entries: Vec<std::path::PathBuf> =
            std::env::split_paths(std::ffi::OsStr::new(path)).collect();
        assert_eq!(entries.first(), Some(&shim_dir));
        assert!(
            !env.iter().any(|(_, value)| value.contains("secret-token")),
            "the raw token reached the environment"
        );
    }
}
