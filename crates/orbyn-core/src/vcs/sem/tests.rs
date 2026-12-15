use super::*;
use crate::app::{Core, CoreConfig};
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;
use orbyn_contracts::SemBinarySource;
use std::ffi::OsString;

pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct EnvVarGuard {
    key: &'static str,
    prev: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
        let prev = std::env::var_os(key);
        // SAFETY: callers hold `ENV_LOCK` for the duration of the guard.
        unsafe { std::env::set_var(key, value) };
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        // SAFETY: callers hold `ENV_LOCK` for the duration of the guard.
        unsafe {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

#[tokio::test]
async fn missing_env_override_reports_unavailable_without_fallback() {
    let _lock = ENV_LOCK.lock().await;
    let dir = TempDir::new();
    let missing = dir.path().join("missing-sem");
    let _guard = EnvVarGuard::set("ORBYN_SEM_BIN", missing.as_os_str());
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();

    let status = core.sem_status().await;
    assert!(!status.available && status.local_only);
    assert_eq!(status.source, SemBinarySource::Unavailable);
    assert!(
        status
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("ORBYN_SEM_BIN"))
    );

    let diff = core.sem_diff_in(dir.path(), None, false).await.unwrap();
    assert!(!diff.available && diff.local_only && diff.fallback_reason.is_some());
}

#[tokio::test]
async fn resolve_sem_checkout_enforces_project_thread_ownership() {
    let dir = TempDir::new();
    let (p1, p2, wt) = (
        dir.path().join("p1"),
        dir.path().join("p2"),
        dir.path().join("wt"),
    );
    for d in [&p1, &p2, &wt] {
        std::fs::create_dir_all(d).unwrap();
    }
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let proj1 = core
        .store
        .add_project(NewProject {
            path: &p1.to_string_lossy(),
            name: "p1",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let proj2 = core
        .store
        .add_project(NewProject {
            path: &p2.to_string_lossy(),
            name: "p2",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let t2 = core
        .store
        .create_thread(NewThread {
            project_id: proj2.id.clone(),
            title: "t2".into(),
            engine: "claude".into(),
            model: None,
            cwd: wt.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();

    assert_eq!(
        core.resolve_sem_checkout(&proj1.id, None).unwrap(),
        crate::util::canonicalize(&p1).unwrap()
    );
    assert!(matches!(
        core.resolve_sem_checkout(&proj1.id, Some(&t2.id)),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(
        core.resolve_sem_checkout(&proj2.id, Some(&t2.id)).unwrap(),
        crate::util::canonicalize(&wt).unwrap()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn executes_fake_sem_binary_with_local_only_env() {
    use std::os::unix::fs::PermissionsExt;

    let _lock = ENV_LOCK.lock().await;
    let dir = TempDir::new();
    let script = dir.path().join("fake-sem");
    let work = dir.path().join("repo");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(
        &script,
        concat!(
            "#!/bin/sh\n",
            "if [ \"$SEM_NO_NETWORK\" != \"1\" ] || [ \"$SEM_CLOUD\" != \"0\" ] || [ -n \"$SEM_CLOUD_TOKEN\" ]; then exit 2; fi\n",
            "case \"$1\" in\n",
            "  --version) echo 'sem 0.30.1' ;;\n",
            "  diff) echo '{\"summary\":{\"fileCount\":1,\"added\":1,\"total\":1},\"changes\":[{\"entityId\":\"e1\",\"changeType\":\"added\",\"entityType\":\"function\",\"entityName\":\"hello\",\"filePath\":\"src/lib.rs\",\"startLine\":1,\"endLine\":3}]}' ;;\n",
            "  find) echo '[]'; exit 1 ;;\n",
            "  *) exit 1 ;;\n",
            "esac\n"
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let _bin = EnvVarGuard::set("ORBYN_SEM_BIN", script.as_os_str());
    let _tok = EnvVarGuard::set("SEM_CLOUD_TOKEN", std::ffi::OsStr::new("secret"));
    let _cloud = EnvVarGuard::set("SEM_CLOUD", std::ffi::OsStr::new("1"));
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();

    let status = core.sem_status().await;
    assert!(status.available && status.version.as_deref() == Some("0.30.1"));
    let diff = core.sem_diff_in(&work, None, false).await.unwrap();
    assert!(diff.available && diff.changes.len() == 1);
    let miss = core
        .sem_find_in(&work, "nope", SemFindMode::Exact, None)
        .await
        .unwrap();
    assert!(miss.available && miss.matches.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn sem_find_in_falls_back_on_nonzero_exit_with_empty_stdout() {
    use std::os::unix::fs::PermissionsExt;

    let _lock = ENV_LOCK.lock().await;
    let dir = TempDir::new();
    let script = dir.path().join("fake-sem-err");
    let work = dir.path().join("repo");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'fatal: index failed' >&2\nexit 2\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let _bin = EnvVarGuard::set("ORBYN_SEM_BIN", script.as_os_str());
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();

    let res = core
        .sem_find_in(&work, "foo", SemFindMode::Exact, None)
        .await
        .unwrap();
    assert!(!res.available);
    assert!(res.local_only);
    assert!(res.matches.is_empty());
    assert!(
        res.fallback_reason
            .as_deref()
            .is_some_and(|r| r.contains("fatal: index failed"))
    );
}
