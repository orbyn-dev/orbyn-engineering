use super::*;
use crate::testing::{TempDir, run_git};
use std::fs;

struct Fixture {
    _dir: TempDir,
    lead: String,
    worker: String,
    base: String,
    owned: Vec<String>,
    checks: Vec<String>,
}

impl Fixture {
    async fn new() -> Self {
        let dir = TempDir::new();
        let root = dir.path().join("lead");
        fs::create_dir(&root).unwrap();
        run_git(&root, &["init", "-q"]);
        run_git(&root, &["config", "user.name", "Test"]);
        run_git(&root, &["config", "user.email", "test@example.com"]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/a.py"), "old").unwrap();
        run_git(&root, &["add", "src/a.py"]);
        run_git(&root, &["commit", "-qm", "base"]);
        let worker = dir.path().join("worker").to_str().unwrap().to_owned();
        run_git(
            &root,
            &["worktree", "add", "-b", "crew-builder", &worker, "HEAD"],
        );
        let base = super::super::clean_head(&worker).await.unwrap();
        Self {
            _dir: dir,
            lead: root.to_str().unwrap().to_owned(),
            worker,
            base,
            owned: vec!["src/**".into()],
            checks: vec!["python3 -B src/check.py".into()],
        }
    }

    fn checkout(&self) -> Checkout<'_> {
        Checkout {
            lead: &self.lead,
            worker: &self.worker,
            branch: "crew-builder",
            base: &self.base,
            data: Path::new(&self.lead),
            checks: &self.checks,
            owned: &self.owned,
        }
    }

    fn root(&self) -> &Path {
        Path::new(&self.worker)
    }

    async fn unchanged(&self) {
        assert_eq!(
            text(
                &git_hardened(self.root(), &["rev-parse", "HEAD"])
                    .await
                    .unwrap()
            ),
            self.base
        );
    }
}

#[tokio::test]
async fn scoped_edits_get_a_clean_local_receipt_without_running_hooks_or_filters() {
    let f = Fixture::new().await;
    let root = f.root();
    run_git(root, &["config", "filter.worker.clean", "touch filter-ran"]);
    let attributes = Path::new(&f.lead).join(".git/info/attributes");
    fs::write(attributes, "*.py filter=worker\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = Path::new(&f.lead).join(".git/hooks/reference-transaction");
        fs::write(&hook, "#!/bin/sh\ntouch hook-ran\n").unwrap();
        fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(root.join("src/a.py"), "updated").unwrap();
    fs::write(root.join("src/b.py"), "new").unwrap();
    f.checkout()
        .commit(pending(root).await.unwrap(), || Ok(()))
        .await
        .unwrap();
    let receipt = super::super::writer_evidence(&f.worker, &f.base, &f.owned, "RESULT: DONE")
        .await
        .unwrap();
    assert!(receipt.tip.is_some());
    assert_eq!(super::super::clean_head(&f.lead).await.unwrap(), f.base);
    assert!(!root.join("hook-ran").exists());
    assert!(!root.join("filter-ran").exists());
}

#[tokio::test]
async fn unrelated_protected_staged_or_deleted_edits_never_move_the_branch() {
    let f = Fixture::new().await;
    let root = f.root();
    require_clean_start(root).await.unwrap();
    for file in ["outside.py", "src/check.py", "src/.env", "src/.gitignore"] {
        fs::write(root.join(file), "new").unwrap();
        assert!(require_clean_start(root).await.is_err());
        if let Ok(paths) = pending(root).await {
            assert!(f.checkout().commit(paths, || Ok(())).await.is_err());
        }
        fs::remove_file(root.join(file)).unwrap();
    }
    fs::remove_file(root.join("src/a.py")).unwrap();
    assert!(pending(root).await.is_err());
    fs::write(root.join("src/a.py"), "edited").unwrap();
    run_git(root, &["add", "src/a.py"]);
    assert!(pending(root).await.is_err());
    f.unchanged().await;
}

#[tokio::test]
async fn stale_claim_wrong_branch_and_global_lease_cannot_advance() {
    let f = Fixture::new().await;
    fs::write(f.root().join("src/b.py"), "new").unwrap();
    let paths = pending(f.root()).await.unwrap();
    let mut checkout = f.checkout();
    checkout.branch = "crew-other";
    assert!(checkout.validate(&paths).await.is_err());
    let global = ["./**".into()];
    let mut checkout = f.checkout();
    checkout.owned = &global;
    assert!(checkout.validate(&paths).await.is_err());
    let count = std::cell::Cell::new(0);
    let result = f
        .checkout()
        .commit(paths, || {
            count.set(count.get() + 1);
            if count.get() == 1 {
                Ok(())
            } else {
                Err(refused())
            }
        })
        .await;
    assert!(result.is_err());
    assert_eq!(count.get(), 2);
    f.unchanged().await;
}

#[cfg(unix)]
#[tokio::test]
async fn symlinks_and_hidden_index_flags_are_refused() {
    let f = Fixture::new().await;
    std::os::unix::fs::symlink("a.py", f.root().join("src/b.py")).unwrap();
    assert!(
        f.checkout()
            .validate(&pending(f.root()).await.unwrap())
            .await
            .is_err()
    );
    run_git(
        f.root(),
        &["update-index", "--assume-unchanged", "src/a.py"],
    );
    assert!(require_visible_index(f.root()).await.is_err());
    f.unchanged().await;
}
