use std::path::PathBuf;
#[cfg(unix)]
use std::process::Command;

use super::super::*;

// ---- the person's login shell knows which install folder comes first ----

fn widened_entries(path: &[&str], login: &[&str], dirs: &[&str]) -> Vec<PathBuf> {
    let path = (!path.is_empty()).then(|| std::env::join_paths(path.iter().copied()).unwrap());
    let login: Vec<PathBuf> = login.iter().map(|entry| PathBuf::from(*entry)).collect();
    let dirs: Vec<PathBuf> = dirs.iter().map(|entry| PathBuf::from(*entry)).collect();
    std::env::split_paths(&widened_with(path.as_deref(), Some(&login), &dirs)).collect()
}

#[cfg(unix)]
#[test]
fn login_path_output_is_read_only_between_the_sentinels() {
    let output =
        "rc noise before\n__ORBYN_PATH__/n/bin:/usr/local/bin__ORBYN_PATH__\nrc noise after\n";
    assert_eq!(
        parse_login_path(output),
        Some(vec![
            PathBuf::from("/n/bin"),
            PathBuf::from("/usr/local/bin")
        ])
    );
}

#[cfg(unix)]
#[test]
fn login_path_output_without_a_sentinel_pair_is_refused() {
    assert_eq!(parse_login_path("/n/bin:/usr/local/bin\n"), None);
    assert_eq!(parse_login_path("__ORBYN_PATH__/n/bin\n"), None);
}

#[cfg(unix)]
#[test]
fn login_path_output_drops_relative_entries_and_keeps_the_absolute_ones() {
    let output = "__ORBYN_PATH__relative:/n/bin:.:/usr/bin__ORBYN_PATH__";
    assert_eq!(
        parse_login_path(output),
        Some(vec![PathBuf::from("/n/bin"), PathBuf::from("/usr/bin")])
    );
}

#[cfg(unix)]
#[test]
fn login_path_output_that_leaves_no_absolute_entry_is_refused() {
    assert_eq!(parse_login_path("__ORBYN_PATH____ORBYN_PATH__"), None);
    assert_eq!(parse_login_path("__ORBYN_PATH__:__ORBYN_PATH__"), None);
    assert_eq!(
        parse_login_path("__ORBYN_PATH__relative:.__ORBYN_PATH__"),
        None
    );
}

#[test]
fn login_entries_follow_the_existing_path_and_precede_tool_dirs() {
    let entries = widened_entries(
        &["/first"],
        &["/n/bin", "/usr/bin"],
        &["/opt/homebrew/bin", "/usr/local/bin"],
    );
    assert_eq!(
        entries,
        [
            PathBuf::from("/first"),
            PathBuf::from("/n/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]
    );
}

#[test]
fn a_login_entry_equal_to_a_tool_dir_appears_once_at_the_login_position() {
    let entries = widened_entries(
        &["/first", "/n/bin"],
        &["/n/bin", "/usr/bin"],
        &["/usr/bin", "/opt/homebrew/bin", "/opt/homebrew/bin"],
    );
    assert_eq!(
        entries,
        [
            PathBuf::from("/first"),
            PathBuf::from("/n/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/opt/homebrew/bin"),
        ]
    );
}

#[test]
fn the_n_node_folder_comes_before_homebrew() {
    let entries = widened_entries(
        &[],
        &["/usr/local/n/versions/node/22.16.0/bin"],
        &["/opt/homebrew/bin"],
    );
    assert_eq!(
        entries,
        [
            PathBuf::from("/usr/local/n/versions/node/22.16.0/bin"),
            PathBuf::from("/opt/homebrew/bin"),
        ]
    );
}

#[test]
fn homebrew_that_follows_n_in_the_login_shell_stays_after_n() {
    let entries = widened_entries(
        &[],
        &[
            "/usr/local/n/versions/node/22.16.0/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ],
        &["/opt/homebrew/bin", "/usr/local/bin"],
    );
    assert_eq!(
        entries,
        [
            PathBuf::from("/usr/local/n/versions/node/22.16.0/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]
    );
}

#[cfg(unix)]
fn executable_script(dir: &orbyn_util::testing::TempDir, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path().join(name);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn a_login_shell_that_does_not_finish_within_the_timeout_is_killed() {
    let dir = orbyn_util::testing::TempDir::new();
    let shell = executable_script(&dir, "slow-shell", "#!/bin/sh\nsleep 10\n");
    let started = std::time::Instant::now();
    assert_eq!(
        login_shell_path(&shell, std::time::Duration::from_millis(300)),
        None
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[test]
fn a_login_shell_path_is_read_from_between_the_sentinels() {
    let dir = orbyn_util::testing::TempDir::new();
    let shell = executable_script(
        &dir,
        "path-shell",
        "#!/bin/sh\nprintf 'noise before\\n'\nprintf '__ORBYN_PATH__%s__ORBYN_PATH__' '/n/bin:/usr/local/bin'\nprintf 'noise after\\n'\n",
    );
    assert_eq!(
        login_shell_path(&shell, std::time::Duration::from_secs(3)),
        Some(vec![
            PathBuf::from("/n/bin"),
            PathBuf::from("/usr/local/bin")
        ])
    );
}

#[cfg(unix)]
#[test]
fn the_login_shell_is_interactive_and_finds_the_n_node_folder() {
    let dir = orbyn_util::testing::TempDir::new();
    let shell = executable_script(
        &dir,
        "interactive-shell",
        "#!/bin/sh\ninteractive=0\nfor arg in \"$@\"; do\n  if [ \"$arg\" = \"-i\" ]; then\n    interactive=1\n  fi\ndone\nif [ \"$interactive\" = \"1\" ]; then\n  . \"$(dirname \"$0\")/rc\"\nfi\nprintf '__ORBYN_PATH__%s__ORBYN_PATH__' \"$PATH\"\n",
    );
    std::fs::write(
        dir.path().join("rc"),
        "PATH=/usr/local/n/versions/node/22.16.0/bin:/opt/homebrew/bin:/usr/local/bin\n",
    )
    .unwrap();
    assert_eq!(
        login_shell_path(&shell, std::time::Duration::from_secs(3)),
        Some(vec![
            PathBuf::from("/usr/local/n/versions/node/22.16.0/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ])
    );
    // Without -i the fixture is never read, so the n folder is absent: the
    // interactive flag is what finds it, not the script or the environment.
    let without_interactive = Command::new(&shell)
        .args([
            "-l",
            "-c",
            "printf '__ORBYN_PATH__%s__ORBYN_PATH__' \"$PATH\"",
        ])
        .env_clear()
        .env("PATH", LOGIN_SHELL_PATH)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&without_interactive.stdout);
    assert!(text.contains("__ORBYN_PATH__"), "{text}");
    assert!(
        !text.contains("/usr/local/n/versions/node/22.16.0/bin"),
        "{text}"
    );
}

#[cfg(unix)]
#[test]
fn the_login_shell_child_gets_a_cleared_environment() {
    let dir = orbyn_util::testing::TempDir::new();
    let secret = format!("/orbyn-login-shell-secret-{}", ulid::Ulid::generate());
    let shell = executable_script(
        &dir,
        "env-shell",
        "#!/bin/sh\nprintf '__ORBYN_PATH__%s__ORBYN_PATH__' \"${ORBYN_SECRET:-unset}:/usr/bin\"\n",
    );
    let previous = std::env::var_os("ORBYN_SECRET");
    // SAFETY: this is the only test that sets or reads ORBYN_SECRET.
    unsafe { std::env::set_var("ORBYN_SECRET", &secret) };
    let path = login_shell_path(&shell, std::time::Duration::from_secs(3));
    match previous {
        Some(value) => unsafe { std::env::set_var("ORBYN_SECRET", value) },
        None => unsafe { std::env::remove_var("ORBYN_SECRET") },
    }
    assert_eq!(path, Some(vec![PathBuf::from("/usr/bin")]), "{path:?}");
}

#[tokio::test]
async fn non_blocking_cache_signals_late_waiters_and_shell_warming() {
    let cache = std::sync::Arc::new(LoginPathCache::new());
    let mut ready = cache.subscribe();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let bg = std::sync::Arc::clone(&cache);
    let handle = std::thread::spawn(move || {
        let _ = rx.recv();
        bg.publish(Some(vec![PathBuf::from("/n/bin")]));
    });
    let t0 = std::time::Instant::now();
    assert_eq!(cache.get(), None);
    assert!(!*ready.borrow());
    assert!(t0.elapsed() < std::time::Duration::from_millis(50));

    tx.send(()).unwrap();
    ready.wait_for(|&d| d).await.unwrap();
    assert_eq!(cache.get(), Some(vec![PathBuf::from("/n/bin")]));
    handle.join().unwrap();

    // Late waiter after publish returns immediately with the published paths.
    let mut late = cache.subscribe();
    let t1 = std::time::Instant::now();
    late.wait_for(|&d| d).await.unwrap();
    assert!(t1.elapsed() < std::time::Duration::from_millis(50));
    assert_eq!(cache.get(), Some(vec![PathBuf::from("/n/bin")]));

    warm_login_path();
    wait_login_path_ready().await;
    assert!(!has_login_path());

    #[cfg(unix)]
    {
        let dir = orbyn_util::testing::TempDir::new();
        let gate = dir.path().join("go");
        let shell = executable_script(
            &dir,
            "gated",
            &format!(
                "#!/bin/sh\nwhile [ ! -f '{}' ]; do sleep 0.01; done\nprintf '__ORBYN_PATH__/custom/bin__ORBYN_PATH__'\n",
                gate.display()
            ),
        );
        let sh_cache = std::sync::Arc::new(LoginPathCache::new());
        let mut sh_ready = sh_cache.subscribe();
        let bg = std::sync::Arc::clone(&sh_cache);
        let h = std::thread::spawn(move || {
            bg.publish(login_shell_path(&shell, std::time::Duration::from_secs(5)));
        });
        assert_eq!(sh_cache.get(), None);
        std::fs::write(&gate, "1").unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), sh_ready.wait_for(|&d| d))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sh_cache.get(), Some(vec![PathBuf::from("/custom/bin")]));
        h.join().unwrap();
    }
}
