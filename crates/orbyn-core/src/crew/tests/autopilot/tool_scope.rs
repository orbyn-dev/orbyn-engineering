//! Autopilot read-only tool scope, symlink traversal, N2 secret checks, and N4 denial formatting.

use orbyn_contracts::ActionKind;

use super::support::{Scripted, approvers, ask, events, request, running, scope, words};
use crate::crew::tests::support::harness::World;
use crate::governance::approvals::{Review, Verdict};

#[tokio::test]
async fn acp_and_native_read_only_tools_inside_worktree_need_no_approver() {
    let (w, id) = running().await;
    let worktree = std::path::PathBuf::from(
        w.core
            .store
            .crew_run(&id)
            .unwrap()
            .unwrap()
            .worktree
            .unwrap(),
    );
    std::fs::create_dir_all(worktree.join("web/src")).unwrap();
    std::fs::write(worktree.join("web/src/README.md"), "# web\n").unwrap();
    let readme = worktree
        .join("web/src/README.md")
        .to_string_lossy()
        .into_owned();

    // Live OpenCode ACP reproduction: ActionKind::Tool with toolCall.kind == "read",
    // target == file path, empty ask.paths, and no approver in Full mode.
    let acp_read = crate::governance::approvals::ActionAsk {
        kind: ActionKind::Tool,
        target: readme.clone(),
        summary: readme.clone(),
        detail: serde_json::json!({
            "toolCall": {
                "kind": "read",
                "title": &readme,
                "locations": [{ "path": &readme }],
            }
        }),
        paths: vec![],
    };
    let s = scope(&w, &id);
    assert_eq!(
        w.core.crew_review_action(&s, &acp_read).await,
        Review::Approved
    );
    assert_eq!(w.core.gate.request(&s, acp_read).await, Verdict::Allow);

    // Native Read, Glob, Grep, and LS inside the worktree all pass without an approver.
    for (tool, target, input) in [
        (
            "Read",
            "Read",
            serde_json::json!({ "file_path": "src/lib.txt" }),
        ),
        ("Glob", "Glob", serde_json::json!({ "pattern": "**/*.rs" })),
        (
            "Grep",
            "Grep",
            serde_json::json!({ "pattern": "parse", "path": "src" }),
        ),
        ("LS", "LS", serde_json::json!({ "directory": "." })),
    ] {
        let ask = crate::governance::approvals::ActionAsk {
            kind: ActionKind::Tool,
            target: target.to_owned(),
            summary: format!("{tool} inside worktree"),
            detail: serde_json::json!({ "tool": tool, "input": input }),
            paths: vec![],
        };
        assert_eq!(w.core.gate.request(&s, ask).await, Verdict::Allow, "{tool}");
    }

    let allowed = events(&w, &id, "allowed");
    assert!(
        allowed
            .iter()
            .all(|e| e.body["decided_by"] == "always_allowed" && e.body["tier"] == "always_allowed"),
        "{allowed:?}"
    );
}

async fn assert_tool_needs_lead(
    w: &World,
    case: &str,
    ask: crate::governance::approvals::ActionAsk,
) {
    let tid = crate::crew::tests::autopilot::support::second_task(
        w,
        case,
        &format!("src/lead-{case}.rs"),
    )
    .await;
    let s = scope(w, &tid);
    let verdict = w.core.gate.request(&s, ask).await;
    assert!(
        matches!(verdict, Verdict::Deny(_)),
        "expected Lead denial without approver for {case}: {verdict:?}"
    );
    let denied = events(w, &tid, "denied");
    assert_eq!(denied.len(), 1, "{case}: {denied:?}");
    assert_eq!(denied[0].body["decided_by"], "no_approver", "{case}");
    assert_eq!(denied[0].body["tier"], "low", "{case}");
}

async fn assert_tool_n2<F>(w: &World, case: &str, build: F)
where
    F: FnOnce(
        &std::path::Path,
        &std::path::Path,
    ) -> (
        crate::governance::approvals::ActionAsk,
        Option<std::path::PathBuf>,
    ),
{
    let tid =
        crate::crew::tests::autopilot::support::second_task(w, case, &format!("src/n2-{case}.rs"))
            .await;
    let wt = std::path::PathBuf::from(
        w.core
            .store
            .crew_run(&tid)
            .unwrap()
            .unwrap()
            .worktree
            .unwrap(),
    );
    let (ask, custom_cwd) = build(&wt, &w.core.config.data_dir);
    let mut s = scope(w, &tid);
    if let Some(cwd) = custom_cwd {
        s.write_scope = Some(crate::governance::approvals::WriteScope {
            checkout: wt,
            engine_cwd: cwd,
            excluded: vec![],
            data_dir: Some(w.core.config.data_dir.clone()),
        });
    }
    let verdict = w.core.gate.request(&s, ask).await;
    assert!(
        words(&verdict).contains("N2"),
        "expected N2 refusal for {case}: {}",
        words(&verdict)
    );
}

#[tokio::test]
async fn read_only_tools_outside_worktree_or_via_symlink_require_lead_and_secrets_hit_n2() {
    let w = crate::crew::tests::support::harness::world(
        true,
        std::sync::Arc::new(|_, _| crate::crew::tests::support::harness::Turn::Hang),
    )
    .await;
    let outside_dir = crate::testing::TempDir::new();
    let outside_sub = outside_dir.path().join("sub");
    std::fs::create_dir_all(&outside_sub).unwrap();
    let outside_file = outside_dir.path().join("outside.txt");
    std::fs::write(&outside_file, "secret\n").unwrap();

    for (case, ask) in [
        (
            "abs-outside",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "/etc/hosts".into(),
                summary: "/etc/hosts".into(),
                detail: serde_json::json!({
                    "toolCall": { "kind": "read", "locations": [{ "path": "/etc/hosts" }] }
                }),
                paths: vec![],
            },
        ),
        (
            "rel-parent-outside",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "../other/file.rs".into(),
                summary: "../other/file.rs".into(),
                detail: serde_json::json!({
                    "toolCall": { "kind": "read", "rawInput": { "filePath": "../other/file.rs" } }
                }),
                paths: vec![],
            },
        ),
        (
            "read-missing-path",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Read".into(),
                summary: "Read missing path".into(),
                detail: serde_json::json!({ "tool": "Read", "input": {} }),
                paths: vec![],
            },
        ),
        (
            "unknown-custom-tool",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "custom_mcp_tool".into(),
                summary: "custom tool".into(),
                detail: serde_json::json!({ "tool": "custom_mcp_tool", "input": { "path": "src/lib.txt" } }),
                paths: vec![],
            },
        ),
        (
            "glob-abs-pattern",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Glob".into(),
                summary: "glob outside".into(),
                detail: serde_json::json!({ "tool": "Glob", "input": { "pattern": "/etc/*" } }),
                paths: vec![],
            },
        ),
        (
            "glob-non-string-path",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Glob".into(),
                summary: "glob non-string".into(),
                detail: serde_json::json!({ "tool": "Glob", "input": { "pattern": "*.rs", "path": 123 } }),
                paths: vec![],
            },
        ),
        (
            "glob-array-outside-path",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Glob".into(),
                summary: "glob array outside".into(),
                detail: serde_json::json!({ "tool": "Glob", "input": { "pattern": "*.rs", "paths": ["/etc/hosts"] } }),
                paths: vec![],
            },
        ),
        (
            "ls-cwd-outside",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "LS".into(),
                summary: "ls cwd outside".into(),
                detail: serde_json::json!({ "tool": "LS", "input": { "cwd": "/etc" } }),
                paths: vec![],
            },
        ),
        (
            "spoofed-orbyn-preview",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "orbyn_preview_open".into(),
                summary: "spoofed mcp".into(),
                detail: serde_json::json!({ "tool": "Glob", "input": { "pattern": "*.rs" } }),
                paths: vec![],
            },
        ),
        (
            "spoofed-acp-other",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Glob".into(),
                summary: "spoofed acp".into(),
                detail: serde_json::json!({
                    "toolCall": { "kind": "other" },
                    "tool": "Glob",
                    "input": { "pattern": "*.rs" }
                }),
                paths: vec![],
            },
        ),
        (
            "mixed-inside-outside-paths",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Read".into(),
                summary: "mixed paths".into(),
                detail: serde_json::json!({
                    "toolCall": { "kind": "read", "locations": [{ "path": "/etc/hosts" }] }
                }),
                paths: vec!["src/lib.txt".into()],
            },
        ),
        (
            "dev-null",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Read".into(),
                summary: "dev null".into(),
                detail: serde_json::json!({ "tool": "Read", "input": { "file_path": "/dev/null" } }),
                paths: vec![],
            },
        ),
        (
            "nul-device",
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Read".into(),
                summary: "nul".into(),
                detail: serde_json::json!({ "tool": "Read", "input": { "file_path": "NUL" } }),
                paths: vec![],
            },
        ),
    ] {
        assert_tool_needs_lead(&w, case, ask).await;
    }

    #[cfg(unix)]
    {
        let tid =
            crate::crew::tests::autopilot::support::second_task(&w, "symlinks-lead", "src/sym.rs")
                .await;
        let worktree = std::path::PathBuf::from(
            w.core
                .store
                .crew_run(&tid)
                .unwrap()
                .unwrap()
                .worktree
                .unwrap(),
        );
        let escape_link = worktree.join("escape_link");
        std::os::unix::fs::symlink(&outside_file, &escape_link).unwrap();
        let escape_str = escape_link.to_string_lossy().into_owned();

        let sub_link = worktree.join("sub_link");
        std::os::unix::fs::symlink(&outside_sub, &sub_link).unwrap();

        let dangling_link = worktree.join("dangling_link");
        std::os::unix::fs::symlink(outside_dir.path().join("missing.txt"), &dangling_link).unwrap();

        let s = scope(&w, &tid);
        for (label, ask) in [
            (
                "direct-symlink",
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: escape_str.clone(),
                    summary: escape_str.clone(),
                    detail: serde_json::json!({
                        "toolCall": { "kind": "read", "locations": [{ "path": escape_str }] }
                    }),
                    paths: vec![],
                },
            ),
            (
                "symlink-dotdot-traversal",
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: "Read".into(),
                    summary: "sub_link/../outside.txt".into(),
                    detail: serde_json::json!({
                        "tool": "Read",
                        "input": { "file_path": "sub_link/../outside.txt" }
                    }),
                    paths: vec![],
                },
            ),
        ] {
            let verdict = w.core.gate.request(&s, ask).await;
            assert!(
                matches!(verdict, Verdict::Deny(_)),
                "expected Lead denial for {label}: {verdict:?}"
            );
        }

        let tid2 = crate::crew::tests::autopilot::support::second_task(
            &w,
            "symlinks-lead-2",
            "src/sym2.rs",
        )
        .await;
        let wt2 = std::path::PathBuf::from(
            w.core
                .store
                .crew_run(&tid2)
                .unwrap()
                .unwrap()
                .worktree
                .unwrap(),
        );
        let outside_rel = wt2.join("outside_rel_link");
        std::os::unix::fs::symlink(&outside_file, &outside_rel).unwrap();
        let d2 = wt2.join("dangling_link_2");
        std::os::unix::fs::symlink(outside_dir.path().join("missing.txt"), &d2).unwrap();
        std::os::unix::fs::symlink(&outside_sub, wt2.join("sub_link_2")).unwrap();
        let s2 = scope(&w, &tid2);

        for (label, ask) in [
            (
                "dangling-symlink",
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: d2.to_string_lossy().into_owned(),
                    summary: d2.to_string_lossy().into_owned(),
                    detail: serde_json::json!({
                        "toolCall": { "kind": "read", "locations": [{ "path": d2.to_string_lossy() }] }
                    }),
                    paths: vec![],
                },
            ),
            (
                "bare-relative-acp-title-symlink",
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: "outside_rel_link".into(),
                    summary: "outside_rel_link".into(),
                    detail: serde_json::json!({ "toolCall": { "kind": "read" } }),
                    paths: vec![],
                },
            ),
        ] {
            let verdict = w.core.gate.request(&s2, ask).await;
            assert!(
                matches!(verdict, Verdict::Deny(_)),
                "expected Lead denial for {label}: {verdict:?}"
            );
        }

        // Glob prefix into symlinked dir outside worktree must require Lead.
        let tid3 = crate::crew::tests::autopilot::support::second_task(
            &w,
            "glob-symlink-dir",
            "src/glob-sym.rs",
        )
        .await;
        let wt3 = std::path::PathBuf::from(
            w.core
                .store
                .crew_run(&tid3)
                .unwrap()
                .unwrap()
                .worktree
                .unwrap(),
        );
        std::os::unix::fs::symlink(&outside_sub, wt3.join("glob_sub_link")).unwrap();
        let verdict = w
            .core
            .gate
            .request(
                &scope(&w, &tid3),
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: "Glob".into(),
                    summary: "glob symlink dir".into(),
                    detail: serde_json::json!({
                        "tool": "Glob",
                        "input": { "pattern": "glob_sub_link/*.txt" }
                    }),
                    paths: vec![],
                },
            )
            .await;
        assert!(
            matches!(verdict, Verdict::Deny(_)),
            "expected Lead denial without approver for glob-symlink-dir: {verdict:?}"
        );
        let denied = events(&w, &tid3, "denied");
        assert_eq!(denied.len(), 1, "glob-symlink-dir: {denied:?}");
        assert_eq!(
            denied[0].body["decided_by"], "no_approver",
            "glob-symlink-dir"
        );
        assert_eq!(denied[0].body["tier"], "low", "glob-symlink-dir");
    }

    // Even with a Lead that approves everything, N2 hard-refuses secret files, patterns, and data_dir.
    let w = crate::crew::tests::support::harness::world(
        true,
        std::sync::Arc::new(|_, _| crate::crew::tests::support::harness::Turn::Hang),
    )
    .await;
    let lead = Scripted::yes("alpha", "alpha");
    w.core.set_crew_approvers(approvers(&lead, &[]));

    assert_tool_n2(&w, "dotenv", |wt, _| {
        std::fs::write(wt.join(".env"), "API_KEY=secret\n").unwrap();
        let p = wt.join(".env").to_string_lossy().into_owned();
        (
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: p.clone(),
                summary: p.clone(),
                detail: serde_json::json!({
                    "toolCall": { "kind": "read", "locations": [{ "path": p }] }
                }),
                paths: vec![],
            },
            None,
        )
    })
    .await;

    assert_tool_n2(&w, "secrets-yml", |wt, _| {
        let p = wt.join("secrets.yml").to_string_lossy().into_owned();
        (
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: p.clone(),
                summary: p.clone(),
                detail: serde_json::json!({
                    "toolCall": { "kind": "read", "locations": [{ "path": p }] }
                }),
                paths: vec![],
            },
            None,
        )
    })
    .await;

    assert_tool_n2(&w, "data-dir-db", |_, data| {
        let p = data.join("orbyn.sqlite3").to_string_lossy().into_owned();
        (
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: p.clone(),
                summary: p.clone(),
                detail: serde_json::json!({
                    "toolCall": { "kind": "read", "locations": [{ "path": p }] }
                }),
                paths: vec![],
            },
            None,
        )
    })
    .await;

    assert_tool_n2(&w, "glob-dotenv-traversal", |_, _| {
        (
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Glob".into(),
                summary: "glob .env".into(),
                detail: serde_json::json!({
                    "tool": "Glob",
                    "input": { "pattern": "../../.env" }
                }),
                paths: vec![],
            },
            None,
        )
    })
    .await;

    assert_tool_n2(&w, "grep-glob-dotenv-star", |_, _| {
        (
            crate::governance::approvals::ActionAsk {
                kind: ActionKind::Tool,
                target: "Grep".into(),
                summary: "grep .env*".into(),
                detail: serde_json::json!({
                    "tool": "Grep",
                    "input": { "pattern": "API_KEY", "glob": ".env*" }
                }),
                paths: vec![],
            },
            None,
        )
    })
    .await;

    #[cfg(unix)]
    {
        assert_tool_n2(&w, "symlink-dotenv", |wt, _| {
            std::fs::write(wt.join(".env"), "API_KEY=secret\n").unwrap();
            let env_link = wt.join("env_link");
            std::os::unix::fs::symlink(wt.join(".env"), &env_link).unwrap();
            let p = env_link.to_string_lossy().into_owned();
            (
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: p.clone(),
                    summary: p.clone(),
                    detail: serde_json::json!({
                        "toolCall": { "kind": "read", "locations": [{ "path": p }] }
                    }),
                    paths: vec![],
                },
                None,
            )
        })
        .await;

        assert_tool_n2(&w, "symlink-dotdot-data-dir", |wt, data| {
            let data_sub = data.join("sub");
            std::fs::create_dir_all(&data_sub).unwrap();
            let link = wt.join("data_link");
            std::os::unix::fs::symlink(&data_sub, &link).unwrap();
            (
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: "Read".into(),
                    summary: "read data_dir via link/..".into(),
                    detail: serde_json::json!({
                        "tool": "Read",
                        "input": { "file_path": "data_link/../orbyn.sqlite3" }
                    }),
                    paths: vec![],
                },
                None,
            )
        })
        .await;

        assert_tool_n2(&w, "symlink-inside-engine-cwd", |wt, _| {
            std::fs::write(wt.join(".env"), "API_KEY=secret\n").unwrap();
            let sub_cwd = wt.join("sub_cwd");
            std::fs::create_dir_all(&sub_cwd).unwrap();
            let env_link = sub_cwd.join("env_link");
            std::os::unix::fs::symlink("../.env", &env_link).unwrap();
            (
                crate::governance::approvals::ActionAsk {
                    kind: ActionKind::Tool,
                    target: "Read".into(),
                    summary: "read env_link from sub_cwd".into(),
                    detail: serde_json::json!({
                        "tool": "Read",
                        "input": { "file_path": "env_link" }
                    }),
                    paths: vec![],
                },
                Some(sub_cwd),
            )
        })
        .await;
    }

    assert_eq!(lead.calls(), 0, "N2 must refuse before asking Lead");
}

#[tokio::test]
async fn n4_denial_names_command_or_path_resolved_cwd_and_worktree_without_leaking_secrets() {
    let (w, id) = running().await;
    let lead = Scripted::yes("alpha", "alpha");
    w.core.set_crew_approvers(approvers(&lead, &[]));
    let wt = w
        .core
        .store
        .crew_run(&id)
        .unwrap()
        .unwrap()
        .worktree
        .expect("running worker has a worktree");
    let wt_path = std::path::PathBuf::from(&wt);
    std::fs::create_dir_all(wt_path.join("subdir")).unwrap();

    // 1. Shell redirect outside worktree.
    let redirect_verdict = request(&w, &id, ActionKind::Command, "echo hi > /tmp/out.log").await;
    let redirect_msg = words(&redirect_verdict);
    assert!(
        redirect_msg
            .starts_with("Denied by Autopilot (N4): writing or deleting outside the worktree: "),
        "unexpected prefix: {redirect_msg}"
    );
    assert!(
        redirect_msg.ends_with(". No approval can change this."),
        "unexpected suffix: {redirect_msg}"
    );
    assert!(redirect_msg.contains("`> /tmp/out.log`"), "{redirect_msg}");
    assert!(redirect_msg.contains("resolved to "), "{redirect_msg}");
    assert!(redirect_msg.contains("/out.log"), "{redirect_msg}");
    assert!(
        redirect_msg.contains(&format!("cwd {wt}")),
        "{redirect_msg}"
    );
    assert!(
        redirect_msg.contains(&format!("worktree {wt}")),
        "{redirect_msg}"
    );

    // 2. Shell command with cd + rm outside worktree.
    let cd_rm_verdict = request(
        &w,
        &id,
        ActionKind::Command,
        "cd subdir && rm ../../outside.txt",
    )
    .await;
    let cd_rm_msg = words(&cd_rm_verdict);
    assert!(
        cd_rm_msg
            .starts_with("Denied by Autopilot (N4): writing or deleting outside the worktree: "),
        "unexpected prefix: {cd_rm_msg}"
    );
    assert!(cd_rm_msg.contains("`rm ../../outside.txt`"), "{cd_rm_msg}");
    assert!(cd_rm_msg.contains("outside.txt"), "{cd_rm_msg}");
    assert!(
        cd_rm_msg.contains(&format!("cwd {}", wt_path.join("subdir").display())),
        "{cd_rm_msg}"
    );
    assert!(cd_rm_msg.contains(&format!("worktree {wt}")), "{cd_rm_msg}");

    // Fresh task so the 3-in-a-row denial tripwire doesn't stop the run.
    let (w2, id2) = running().await;
    w2.core.set_crew_approvers(approvers(&lead, &[]));
    let wt2 = w2
        .core
        .store
        .crew_run(&id2)
        .unwrap()
        .unwrap()
        .worktree
        .expect("running worker has a worktree");

    // 3. ActionKind::FileChange outside worktree.
    let fc_verdict = w2
        .core
        .gate
        .request(
            &scope(&w2, &id2),
            ask(
                ActionKind::FileChange,
                "../outside.txt",
                &["../outside.txt"],
            ),
        )
        .await;
    let fc_msg = words(&fc_verdict);
    assert!(
        fc_msg.starts_with("Denied by Autopilot (N4): writing or deleting outside the worktree: "),
        "unexpected prefix: {fc_msg}"
    );
    assert!(fc_msg.contains("file change `../outside.txt`"), "{fc_msg}");
    assert!(fc_msg.contains("outside.txt"), "{fc_msg}");
    assert!(fc_msg.contains(&format!("worktree {wt2}")), "{fc_msg}");

    // 4. Secret-safety: inline env var assignment must never leak into N4 refusal.
    let secret_val = "opaque-session-secret-1234567890";
    let env_cmd = format!("SESSION_COOKIE={secret_val} tee /tmp/out.log");
    let env_verdict = request(&w2, &id2, ActionKind::Command, &env_cmd).await;
    let env_msg = words(&env_verdict);
    assert!(
        env_msg.starts_with("Denied by Autopilot (N4): writing or deleting outside the worktree: "),
        "unexpected prefix: {env_msg}"
    );
    assert!(env_msg.contains("`tee /tmp/out.log`"), "{env_msg}");
    assert!(!env_msg.contains(secret_val), "secret leaked: {env_msg}");
    assert!(
        !env_msg.contains("SESSION_COOKIE"),
        "env var leaked: {env_msg}"
    );

    assert_eq!(lead.calls(), 0, "N4 must refuse before asking Lead");
}
