//! Serve a GitHub-shaped origin from a test's bare repository without a network connection.
use super::run_git;
use std::path::Path;

pub fn serve_origin(checkout: &Path, bare: &Path) {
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
    run_git(
        checkout,
        &["remote", "set-url", "origin", "git@github.com:o/r.git"],
    );
}

pub fn remote_has(checkout: &Path, branch: &str) -> bool {
    std::process::Command::new("git")
        .args(["ls-remote", "--exit-code", "--heads", "origin", branch])
        .current_dir(checkout)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}
