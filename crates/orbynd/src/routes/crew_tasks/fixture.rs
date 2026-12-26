//! Shared HTTP and checkout fixture for the prove-head and rerun-checks routes.

use std::ops::Deref;
use std::path::PathBuf;

use orbyn_core::CoreConfig;
use orbyn_core::crew::fixtures::git;

use super::fixture;

pub(super) struct Served {
    inner: fixture::Served,
}

impl Deref for Served {
    type Target = fixture::Served;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

pub(super) async fn serve(name: &str, preview: bool, remote: bool) -> Served {
    let inner = fixture::serve_configured(
        &format!("orbynd-rerun-{name}"),
        remote,
        fixture::default_access(),
        "token",
        |dir, config| {
            *config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
            config.crew_preview = preview;
            config.crew_confine_workers = false;
        },
    );
    Served { inner }
}

impl Served {
    /// A repository with one commit, as a checkout.
    pub(super) fn checkout(&self, name: &str) -> PathBuf {
        let repo = self.dir.join(name);
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "base"]);
        repo
    }

    pub(super) fn audit(&self, prefix: &str) -> Vec<String> {
        let mut rows = self.core.store.list_audit(None, 200).unwrap();
        rows.reverse();
        rows.into_iter()
            .map(|row| row.action)
            .filter(|action| action.starts_with(prefix))
            .collect()
    }
}
