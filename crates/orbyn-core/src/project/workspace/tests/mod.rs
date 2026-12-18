use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbyn_contracts::WorkspaceSetup;

use super::{DEFAULT_LIBRARY_URL, Workspace};
use crate::store::Store;
use crate::testing::{TempDir, library, run_git};

async fn service(dir: &TempDir) -> Arc<Workspace> {
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let store = Arc::new(Store::open(&data.join("db"), "e").unwrap());
    Arc::new(Workspace::new(store, data, DEFAULT_LIBRARY_URL.into(), None).unwrap())
}

fn adopt(path: &Path) -> WorkspaceSetup {
    WorkspaceSetup {
        url: None,
        adopt_path: Some(path.to_string_lossy().into_owned()),
    }
}

/// An upstream library and a clone of it set up as the workspace.
async fn cloned(dir: &TempDir) -> (Arc<Workspace>, PathBuf) {
    let upstream = library(&dir.path().join("upstream"));
    let workspace = service(dir).await;
    workspace
        .setup(WorkspaceSetup {
            url: Some(upstream.to_string_lossy().into_owned()),
            adopt_path: None,
        })
        .await
        .unwrap();
    (workspace, upstream)
}

fn upstream_commit(upstream: &Path, name: &str) {
    std::fs::write(upstream.join(name), "new").unwrap();
    run_git(upstream, &["add", "."]);
    run_git(upstream, &["commit", "-q", "-m", name]);
}

mod boundary;
mod overlay;
mod skill_links;
mod updates;
