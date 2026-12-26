//! Serve an SSH origin from a test's bare repository without a network connection.
use super::run_git;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

/// Keep the fixture's SSH transport and origin local. Tests can still set their
/// own Git environment after these defaults, without changing the test runner.
pub(super) fn isolated_command(binary: impl AsRef<OsStr>, private_dir: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .env_remove("GIT_SSH_COMMAND")
        .env_remove("GIT_SSH")
        .env_remove("GIT_SSH_VARIANT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            private_dir.join("fixture-global.gitconfig"),
        );
    command
}

pub fn serve_origin(checkout: &Path, bare: &Path) {
    serve_ssh(checkout, bare);
    run_git(
        checkout,
        &["remote", "set-url", "origin", "git@github.com:o/r.git"],
    );
}

/// A push-only remote for the branch API tests, which do not install a forge CLI.
pub fn add_push_remote(checkout: &Path, bare: &Path) {
    serve_ssh(checkout, bare);
    run_git(
        checkout,
        &["remote", "add", "origin", "git@gitlab.invalid:o/r.git"],
    );
}

fn serve_ssh(checkout: &Path, bare: &Path) {
    // Git runs its SSH command from the checkout root. Never execute the remote's command.
    std::fs::write(
        checkout.join(".git/fixture-ssh"),
        r#"#!/bin/sh
set -eu
bare=$(git config --local fixture.bare)
for arg in "$@"; do last="$arg"; done
case "$last" in
  git-upload-pack*) exec git upload-pack "$bare" ;;
  git-receive-pack*) exec git receive-pack "$bare" ;;
  *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    run_git(
        checkout,
        &["config", "fixture.bare", bare.to_str().unwrap()],
    );
    run_git(
        checkout,
        &["config", "core.sshCommand", "sh .git/fixture-ssh"],
    );
}

pub fn remote_has(checkout: &Path, branch: &str) -> bool {
    isolated_command("git", &checkout.join(".git"))
        .args(["ls-remote", "--exit-code", "--heads", "origin", branch])
        .current_dir(checkout)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}
