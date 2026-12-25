use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::WorkspaceSetup;

use super::super::{STATE_KEY, Workspace, validate_library};
use super::UNBUNDLED;
#[cfg(windows)]
use super::archive::Staging;
use super::archive::{
    STAGING_CLEANUP_BUDGET, cleanup_staging, link_stays_inside, tar_for_tests,
    transient_staging_error, unpack,
};
use crate::error::CoreError;
use crate::store::Store;
use crate::testing::{TempDir, library, run_git};

fn workspace(dir: &TempDir, url: &str, bundle: Option<PathBuf>) -> Workspace {
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let store = Arc::new(Store::open(&data.join("db"), "e").unwrap());
    Workspace::new(store, data, url.to_owned(), bundle).unwrap()
}

/// A bundle with a skill, reached through a link as the real library does.
fn bundle(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("bundle");
    std::fs::create_dir_all(&path).unwrap();
    tar_for_tests(
        &path.join("library.tar"),
        &[
            ("AGENTS.md", None, "# Library\n"),
            ("LICENSE", None, "MIT\n"),
            (".gitignore", None, "/repo/\n"),
            (
                "skills/catalog.json",
                None,
                r#"{"skills":[{"name":"one","category":"Engineering practice"}]}"#,
            ),
            ("skills/one/SKILL.md", None, "---\nname: one\n---\n"),
            (".claude/skills/one", Some("../../skills/one"), ""),
        ],
    );
    std::fs::write(path.join("REVISION"), "abc123\n").unwrap();
    path
}

fn offline_url(dir: &TempDir) -> String {
    dir.path()
        .join("no-such-upstream")
        .to_string_lossy()
        .into_owned()
}

mod adopt_and_url;
mod legacy;
mod staging;
mod upgrade;
