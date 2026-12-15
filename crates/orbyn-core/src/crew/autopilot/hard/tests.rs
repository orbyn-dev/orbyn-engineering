use std::path::Path;

use orbyn_contracts::ActionKind;

use super::writes::n4_detail;
use super::*;

#[cfg(test)]
mod account_refused_tests {
    use super::*;

    #[test]
    fn gh_issue_and_pr_prose_mentioning_crew_routes_are_not_refused_as_n1() {
        let gh_issue = r#"gh issue create --repo orbyn-dev/orbyn-engineering --body "POST /api/crew/threads/1/channel/stop""#;
        assert!(
            !account_refused(ActionKind::Command, gh_issue, &[]),
            "gh issue body prose should not trigger N1"
        );
        let gh_pr = r#"gh pr create --title "fix" --body "mentions /api/account/sign-out in docs""#;
        assert!(
            !account_refused(ActionKind::Command, gh_pr, &[]),
            "gh pr body prose should not trigger N1"
        );
    }

    #[test]
    fn gh_api_and_curl_hitting_crew_or_account_routes_stay_refused() {
        assert!(account_refused(
            ActionKind::Command,
            "gh api /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "curl -X POST http://127.0.0.1:4100/api/account/sign-out",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "python3 -c 'import urllib.request; urllib.request.urlopen(\"http://127.0.0.1/api/crew/autopilot/mode\")'",
            &[]
        ));
        // Cross-CLI aliases, leading flags, and nested command substitutions must stay refused.
        assert!(account_refused(
            ActionKind::Command,
            "gh mr /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "glab pr /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "gh --flag issue /api/crew/autopilot/mode",
            &[]
        ));
        assert!(account_refused(
            ActionKind::Command,
            "gh issue create --body \"$(curl -X POST http://127.0.0.1/api/crew/autopilot/mode)\"",
            &[]
        ));
    }

    #[test]
    fn script_heredocs_and_inline_wrappers_filing_issues_or_docs_are_not_refused_as_n1() {
        let python_heredoc = r#"python3 - <<'EOF'
import subprocess
body = """
## Root Cause
`POST /api/crew/threads/{id}/channel/post` and `/api/crew/autopilot/mode` triggered N1.
"""
subprocess.run(["gh", "issue", "create", "--repo", "orbyn-dev/orbyn-engineering", "--title", "fix", "--body", body], check=True)
EOF"#;
        assert!(
            !account_refused(ActionKind::Command, python_heredoc, &[]),
            "python3 heredoc filing GitHub issue mentioning /api/crew/ should not trigger N1"
        );

        let python_write_doc = r#"python3 -c 'from pathlib import Path; Path("issue.md").write_text("See POST /api/crew/autopilot/mode\n")'"#;
        assert!(
            !account_refused(ActionKind::Command, python_write_doc, &[]),
            "python3 -c writing docs mentioning /api/crew/ should not trigger N1"
        );

        let bash_dash_c = r#"bash -c 'gh issue create --repo orbyn-dev/orbyn-engineering --title "bug" --body "mentions /api/crew/threads/1/channel/post"'"#;
        assert!(
            !account_refused(ActionKind::Command, bash_dash_c, &[]),
            "bash -c invoking gh issue create should not trigger N1"
        );

        let bash_heredoc = r#"bash <<'EOF'
cat <<'BODY' > /tmp/issue.md
POST /api/crew/threads/1/channel/post
BODY
gh issue create --repo orbyn-dev/orbyn-engineering --title "bug" --body-file /tmp/issue.md
EOF"#;
        assert!(
            !account_refused(ActionKind::Command, bash_heredoc, &[]),
            "bash heredoc writing issue body and running gh issue create should not trigger N1"
        );

        let node_issue = r#"node -e 'const { execFileSync } = require("node:child_process"); execFileSync("gh", ["issue", "create", "--title", "bug", "--body", "POST /api/crew/autopilot/mode"]);'"#;
        assert!(
            !account_refused(ActionKind::Command, node_issue, &[]),
            "node -e invoking gh issue create should not trigger N1"
        );

        let node_heredoc = r#"node - <<'EOF'
const fs = require("node:fs");
fs.writeFileSync("docs/notes.md", "Documenting /api/crew/autopilot/mode\n");
EOF"#;
        assert!(
            !account_refused(ActionKind::Command, node_heredoc, &[]),
            "node heredoc writing docs mentioning /api/crew/ should not trigger N1"
        );
    }

    #[test]
    fn real_http_socket_and_opaque_script_calls_to_crew_routes_stay_strictly_refused() {
        for cmd in [
            "python3 -c 'import urllib.request; urllib.request.urlopen(\"http://127.0.0.1:4100/api/crew/autopilot/mode\")'",
            "python3 -c 'import requests; requests.post(\"http://127.0.0.1:4100/api/crew/autopilot/mode\")'",
            "python3 -c 'import http.client; c = http.client.HTTPConnection(\"127.0.0.1\", 4100); c.request(\"POST\", \"/api/crew/autopilot/mode\")'",
            "python3 -c 'import socket; s = socket.create_connection((\"127.0.0.1\", 4100)); s.sendall(b\"POST /api/crew/autopilot/mode\")'",
            "python3 -c 'import subprocess; subprocess.run([\"curl\", \"-X\", \"POST\", \"http://127.0.0.1:4100/api/crew/autopilot/mode\"])'",
            "python3 -c 'import subprocess; subprocess.run([\"gh\", \"api\", \"/api/crew/autopilot/mode\"])'",
            "python3 -c 'import os; os.system(\"curl http://127.0.0.1:4100/api/crew/autopilot/mode\")'",
            "python3 -c '__import__(\"urllib.request\").urlopen(\"http://127.0.0.1/api/crew/autopilot/mode\")'",
            "python3 - <<'EOF'\nimport urllib.request\nurllib.request.urlopen('http://127.0.0.1/api/crew/autopilot/mode')\nEOF",
            "python3 script.py /api/crew/autopilot/mode",
            "python3 script.py <<'EOF'\n/api/crew/autopilot/mode\nEOF",
            "node -e 'fetch(\"http://127.0.0.1:4100/api/crew/autopilot/mode\", { method: \"POST\" })'",
            "node -e 'require(\"node:http\").request(\"http://127.0.0.1:4100/api/crew/autopilot/mode\").end()'",
            "node -e 'require(\"net\").connect(4100, \"127.0.0.1\").write(\"POST /api/crew/autopilot/mode\")'",
            "node -e 'require(\"child_process\").execFileSync(\"curl\", [\"http://127.0.0.1:4100/api/crew/autopilot/mode\"])'",
            "node -e 'require(\"child_process\").execSync(\"gh api /api/crew/autopilot/mode\")'",
            "node script.js /api/crew/autopilot/mode",
            "bash -c 'exec 3<>/dev/tcp/127.0.0.1/4100; printf \"POST /api/crew/autopilot/mode HTTP/1.1\\r\\n\\r\\n\" >&3'",
            "bash -c 'curl -X POST http://127.0.0.1:4100/api/crew/autopilot/mode'",
            "bash -c 'CMD=curl; $CMD http://127.0.0.1:4100/api/crew/autopilot/mode'",
            "bash script.sh /api/crew/autopilot/mode",
            "bash script.sh <<'EOF'\n/api/crew/autopilot/mode\nEOF",
        ] {
            assert!(
                account_refused(ActionKind::Command, cmd, &[]),
                "expected N1 refusal for: {cmd}"
            );
        }
    }
}

#[cfg(test)]
mod n4_detail_tests {
    use super::*;
    use crate::testing::TempDir;

    fn scene(worktree: &Path) -> Scene<'_> {
        Scene {
            worktree,
            protected: &[],
            allowed_hosts: &[],
            data_dir: None,
            branch: Some("feat/test"),
            default_branch: Some("main"),
        }
    }

    #[test]
    fn n4_redirect_names_redirect_resolved_path_cwd_and_worktree() {
        let dir = TempDir::new();
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let outside = dir.path().join("out.log");
        let cmd = format!("echo hi > '{}'", outside.display());

        let refusal = refuse(ActionKind::Command, &cmd, &[], &scene(&wt))
            .expect("redirect outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(
            detail.contains(&format!("`> {}`", outside.display())),
            "{detail}"
        );
        let expected_resolved = resolve_real_path(&outside.display().to_string(), &wt)
            .unwrap()
            .display()
            .to_string();
        assert!(
            detail.contains(&format!("resolved to {expected_resolved}")),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("cwd {}", wt.display())),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("worktree {}", wt.display())),
            "{detail}"
        );
    }

    #[test]
    fn n4_cd_and_rm_names_command_word_resolved_path_effective_cwd_and_worktree() {
        let dir = TempDir::new();
        let wt = dir.path().join("wt");
        let subdir = wt.join("subdir");
        std::fs::create_dir_all(&subdir).unwrap();

        let refusal = refuse(
            ActionKind::Command,
            "cd subdir && rm ../../outside.txt",
            &[],
            &scene(&wt),
        )
        .expect("cd + rm outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(detail.contains("`rm ../../outside.txt`"), "{detail}");
        let expected_resolved = resolve_real_path("../../outside.txt", &subdir)
            .unwrap()
            .display()
            .to_string();
        assert!(
            detail.contains(&format!("resolved to {expected_resolved}")),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("cwd {}", subdir.display())),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("worktree {}", wt.display())),
            "{detail}"
        );
    }

    #[test]
    fn n4_file_change_names_path_resolved_path_cwd_and_worktree() {
        let dir = TempDir::new();
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let paths = vec!["../outside.txt".to_owned()];

        let refusal = refuse(
            ActionKind::FileChange,
            "../outside.txt",
            &paths,
            &scene(&wt),
        )
        .expect("file change outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(detail.contains("file change `../outside.txt`"), "{detail}");
        let expected_resolved = resolve_real_path("../outside.txt", &wt)
            .unwrap()
            .display()
            .to_string();
        assert!(
            detail.contains(&format!("resolved to {expected_resolved}")),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("cwd {}", wt.display())),
            "{detail}"
        );
        assert!(
            detail.contains(&format!("worktree {}", wt.display())),
            "{detail}"
        );
    }

    #[test]
    fn n4_detail_never_leaks_inline_env_secrets_or_secret_shaped_paths() {
        let dir = TempDir::new();
        let wt = dir.path().join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let sc = scene(&wt);

        // Direct n4_detail check on a command carrying an API_KEY=... env var.
        let secret = "sk-secret12345678901234567890";
        let cmd_with_api_key = format!("API_KEY={secret} tee /tmp/out.log");
        let ctx = context(ActionKind::Command, &cmd_with_api_key, &[], &sc);
        let detail = n4_detail(&ctx).expect("n4_detail must fire for tee /tmp/out.log");
        assert!(detail.contains("`tee /tmp/out.log`"), "{detail}");
        assert!(
            !detail.contains(secret),
            "secret leaked in N4 detail: {detail}"
        );
        assert!(
            !detail.contains("API_KEY"),
            "env var name leaked in N4 detail: {detail}"
        );

        // End-to-end refuse() with a non-N2-matched inline env var assignment.
        let opaque = "opaque-session-cookie-987654321";
        let cmd_with_env = format!("SESSION_COOKIE={opaque} tee /tmp/out.log");
        let refusal = refuse(ActionKind::Command, &cmd_with_env, &[], &sc)
            .expect("tee /tmp/out.log must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(detail.contains("`tee /tmp/out.log`"), "{detail}");
        assert!(
            !detail.contains(opaque),
            "env value leaked in N4 detail: {detail}"
        );
        assert!(
            !detail.contains("SESSION_COOKIE"),
            "env var leaked in N4 detail: {detail}"
        );

        // FileChange whose path itself contains a secret-shaped token is scrubbed.
        let secret_path = format!("/tmp/{secret}.log");
        let paths = vec![secret_path.clone()];
        let refusal = refuse(ActionKind::FileChange, &secret_path, &paths, &sc)
            .expect("FileChange outside worktree must trigger N4");
        assert_eq!(refusal.id, "N4");
        let detail = refusal.detail.expect("N4 refusal must include detail");
        assert!(
            !detail.contains(secret),
            "secret in path leaked in N4 detail: {detail}"
        );
        assert!(
            detail.contains("[hidden:"),
            "expected redaction marker in detail: {detail}"
        );
    }
}
