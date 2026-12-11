//! The grants a run needs, the engine boundary, the reading of committed `.orbyn/` files and import/export.

use super::*;

// ---- grants: env values and untrusted sources ----

#[cfg(unix)]
#[tokio::test]
async fn a_run_with_sets_needs_the_env_values_ack_and_opens_no_terminal_without_it() {
    let f = fixture();
    let set = env_set_with_value(&f, "Staging", "API_TOKEN");
    let w = f
        .core
        .create_workflow(&wf(
            "Show",
            "printenv API_TOKEN",
            vec![],
            vec![set.id.clone()],
        ))
        .unwrap();
    let error = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![]))
        .await
        .unwrap_err();
    assert_eq!(code(&error), (409, "confirm_required"));
    let CoreError::Refused { detail, .. } = &error else {
        panic!()
    };
    assert_eq!(detail["grants"], json!(["env_values"]));
    assert_eq!(
        detail["env_sets"],
        json!([{ "name": "Staging", "keys": ["API_TOKEN"] }])
    );
    assert!(!detail.to_string().contains(SECRET) && !error.to_string().contains(SECRET));
    assert!(
        f.core.terminals.list(&f.thread).is_empty(),
        "nothing started"
    );
    assert!(audit(&f.core, "library.run").is_empty());
    // A wrong or extra ack is not an ack.
    let wrong = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![ProfileGrant::FullAccess]))
        .await
        .unwrap_err();
    assert_eq!(code(&wrong), (409, "confirm_required"));

    let ran = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![ProfileGrant::EnvValues]))
        .await
        .unwrap();
    let rows = audit(&f.core, "library.run");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].detail["grants"], json!(["env_values"]));
    assert_eq!(rows[0].detail["env_sets"], json!(["Staging"]));
    assert_eq!(rows[0].detail["terminal"], json!(ran.terminal_id));
    assert!(!serde_json::to_string(&rows).unwrap().contains(SECRET));
    assert!(
        !serde_json::to_string(&rows).unwrap().contains("printenv"),
        "never a command's text"
    );
}

#[cfg(unix)]
async fn finished_output(f: &Fixture, terminal: &str) -> String {
    let session = f.core.terminals.named(&f.thread, terminal).unwrap();
    let mut state = session.output_state();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while *state.borrow() == crate::host::terminal::PtyOutputState::Reading {
            state.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    String::from_utf8_lossy(&session.scrollback()).into_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_gets_the_value_in_its_environment_and_its_output_is_masked() {
    let f = fixture();
    let set = env_set_with_value(&f, "Staging", "API_TOKEN");
    let w = f
        .core
        .create_workflow(&wf(
            "Show",
            "printenv API_TOKEN; echo done",
            vec![],
            vec![set.id.clone()],
        ))
        .unwrap();
    let ran = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![ProfileGrant::EnvValues]))
        .await
        .unwrap();
    let shown = finished_output(&f, &ran.terminal_id).await;
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("[hidden: env API_TOKEN]"), "{shown}");
    assert!(shown.contains("done"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_with_no_sets_or_a_local_entry_needs_no_ack_and_is_audited() {
    let f = fixture();
    let w = f
        .core
        .create_workflow(&wf("Hi", "echo hello", vec![], vec![]))
        .unwrap();
    let ran = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![]))
        .await
        .unwrap();
    assert!(
        finished_output(&f, &ran.terminal_id)
            .await
            .contains("hello")
    );
    let rows = audit(&f.core, "library.run");
    assert_eq!(rows[0].detail["grants"], json!([]));
    let extra = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![ProfileGrant::EnvValues]))
        .await
        .unwrap_err();
    assert_eq!(
        code(&extra),
        (409, "confirm_required"),
        "the ack must match exactly what the run needs"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_uses_the_apps_posix_shell_and_never_the_persons_shell() {
    let f = fixture();
    let marker = f.dir.path().join("pwned");
    // A parameter default is validated but not shell-checked: this one would run `touch` if it were not one word.
    let mut hostile = param("v", ParamKind::Text);
    let value = format!("x'; touch {} #", marker.display());
    hostile.default = Some(value.clone());
    let workflow = f
        .core
        .create_workflow(&wf(
            "Shell",
            "printf 'SHELL=%s|%s' \"$0\" {{v}}",
            vec![hostile],
            vec![],
        ))
        .unwrap();
    let ran = f
        .core
        .run_workflow(&workflow.id, &run_body(&f.thread, vec![]))
        .await
        .unwrap();
    let shown = finished_output(&f, &ran.terminal_id).await;
    // `$0` is the shell the run picked: the app's fixed `/bin/sh`, not the person's `$SHELL`. The last
    // `SHELL=` is the run's own output, after anything a login profile printed.
    let shell = shown
        .rsplit("SHELL=")
        .next()
        .unwrap_or_default()
        .split('|')
        .next()
        .unwrap_or_default()
        .trim();
    assert!(matches!(shell, "/bin/sh" | "sh"), "{shown}");
    assert!(shown.contains(&value), "{shown}");
    assert!(!marker.exists(), "the value added no command");
}

#[tokio::test]
async fn a_run_needs_one_of_thread_or_project_and_a_trusted_folder() {
    let f = fixture();
    let w = f
        .core
        .create_workflow(&wf("Hi", "echo hello", vec![], vec![]))
        .unwrap();
    let neither = RunWorkflow {
        values: BTreeMap::new(),
        thread_id: None,
        project_id: None,
        ack_grants: vec![],
        env_set_ids: None,
    };
    assert_eq!(
        code(&f.core.run_workflow(&w.id, &neither).await.unwrap_err()),
        (400, "invalid_input")
    );
    let both = RunWorkflow {
        values: BTreeMap::new(),
        thread_id: Some(f.thread.clone()),
        project_id: Some(f.project.clone()),
        ack_grants: vec![],
        env_set_ids: None,
    };
    assert_eq!(
        code(&f.core.run_workflow(&w.id, &both).await.unwrap_err()),
        (400, "invalid_input")
    );
    f.core.store.untrust_project_for_test(&f.project);
    assert_eq!(
        code(
            &f.core
                .run_workflow(&w.id, &run_body(&f.thread, vec![]))
                .await
                .unwrap_err()
        ),
        (403, "folder_untrusted")
    );
    assert!(f.core.terminals.list(&f.thread).is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn an_untrusted_source_asks_once_then_again_when_the_command_changes() {
    let f = fixture();
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "Staging".into(),
            description: String::new(),
            keys: vec!["K".into()],
        })
        .unwrap();
    let doc = json!({
        "format": "orbyn-library", "version": 1, "exported_at": "x",
        "workflows": [{ "name": "Imported", "command": "echo one", "env_set_names": ["staging"] }]
    });
    let answer = f
        .core
        .import_library(doc.to_string().as_bytes())
        .await
        .unwrap();
    assert_eq!(answer.created, 1);
    let w = f.core.list_workflows().unwrap().remove(0);
    assert_eq!(w.source, orbyn_contracts::LibrarySource::Import);
    assert!(w.needs_ack);
    assert_eq!(w.env_set_ids, vec![set.id.clone()]);

    let error = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![]))
        .await
        .unwrap_err();
    let CoreError::Refused { detail, .. } = &error else {
        panic!()
    };
    assert_eq!(
        detail["grants"],
        json!(["untrusted_source", "env_values"]),
        "both codes, together"
    );
    assert!(f.core.terminals.list(&f.thread).is_empty());
    let both = vec![ProfileGrant::UntrustedSource, ProfileGrant::EnvValues];
    f.core
        .run_workflow(&w.id, &run_body(&f.thread, both.clone()))
        .await
        .unwrap();
    let rows = audit(&f.core, "library.run");
    assert_eq!(
        rows[0].detail["grants"],
        json!(["untrusted_source", "env_values"])
    );
    assert_eq!(rows[0].detail["source"], "import");

    // The ack is on the entry: the second run needs only what is still true (the sets).
    assert!(!f.core.get_workflow(&w.id).unwrap().needs_ack);
    let again = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![]))
        .await
        .unwrap_err();
    let CoreError::Refused { detail, .. } = &again else {
        panic!()
    };
    assert_eq!(detail["grants"], json!(["env_values"]));
    f.core
        .run_workflow(&w.id, &run_body(&f.thread, vec![ProfileGrant::EnvValues]))
        .await
        .unwrap();

    // Editing the command (or the parameters) takes the ack back.
    let patch = UpdateWorkflow {
        seen_revision: 1,
        name: None,
        description: None,
        command: Some("echo two".into()),
        params: None,
        env_set_ids: Some(vec![]),
    };
    f.core.update_workflow(&w.id, &patch).unwrap();
    assert!(f.core.get_workflow(&w.id).unwrap().needs_ack);
    let after = f
        .core
        .run_workflow(&w.id, &run_body(&f.thread, vec![]))
        .await
        .unwrap_err();
    let CoreError::Refused { detail, .. } = &after else {
        panic!()
    };
    assert_eq!(detail["grants"], json!(["untrusted_source"]));
    f.core
        .run_workflow(
            &w.id,
            &run_body(&f.thread, vec![ProfileGrant::UntrustedSource]),
        )
        .await
        .unwrap();
    // Renaming alone leaves it acknowledged.
    let rename = UpdateWorkflow {
        seen_revision: 2,
        name: Some("Renamed".into()),
        description: None,
        command: None,
        params: None,
        env_set_ids: None,
    };
    f.core.update_workflow(&w.id, &rename).unwrap();
    assert!(!f.core.get_workflow(&w.id).unwrap().needs_ack);
}

#[test]
fn engine_terminals_never_take_environment_values() {
    use crate::host::terminal::{PtySpec, RunSecrets, TerminalLabel};
    let f = fixture();
    let spec = PtySpec {
        program: "/bin/sh".into(),
        args: vec![],
        cwd: f.dir.path().into(),
        cols: 80,
        rows: 24,
        engine: true,
    };
    let secrets = RunSecrets {
        env: vec![],
        mask: LiteralMasker::new(&[]).unwrap(),
    };
    let error = f
        .core
        .terminals
        .open_named_with("t", "x", TerminalLabel::default(), spec, Some(secrets))
        .unwrap_err();
    assert_eq!(code(&error), (400, "invalid_input"));
}

#[test]
fn no_crew_or_autopilot_code_reaches_the_library() {
    fn scan(dir: &std::path::Path, hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, hits);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                if [
                    "run_workflow",
                    "env_sets",
                    "library_workflow",
                    "spawn_values",
                    "crate::library",
                ]
                .iter()
                .any(|w| text.contains(w))
                {
                    hits.push(path.display().to_string());
                }
            }
        }
    }
    let mut hits = Vec::new();
    scan(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/crew"),
        &mut hits,
    );
    assert!(
        hits.is_empty(),
        "Crew code must not touch the library: {hits:?}"
    );
}

// ---- reading committed .orbyn/ files ----

fn git(dir: &std::path::Path, args: &[&str]) {
    let mut command = std::process::Command::new("git");
    command
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir);
    let output = crate::testing::git_output(command);
    assert!(output.status.success(), "git {args:?}");
}

struct Repo {
    f: Fixture,
    root: std::path::PathBuf,
    project: String,
}

fn repo() -> Repo {
    let f = fixture();
    let root = f.dir.path().join("repo");
    std::fs::create_dir_all(root.join(".orbyn")).unwrap();
    git(&root, &["init", "-q"]);
    let project = f
        .core
        .store
        .add_project(NewProject {
            path: &root.to_string_lossy(),
            name: "r",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    f.core.store.trust_project(&project.id, "user").unwrap();
    Repo {
        root,
        project: project.id,
        f,
    }
}

impl Repo {
    fn commit(&self, files: &[(&str, &str)]) {
        for (name, text) in files {
            std::fs::write(self.root.join(".orbyn").join(name), text).unwrap();
        }
        git(&self.root, &["add", "-A"]);
        git(&self.root, &["commit", "-q", "--allow-empty", "-m", "c"]);
    }
}

fn tree_state(root: &std::path::Path) -> String {
    let out = std::process::Command::new("git")
        .args(["status", "--porcelain", "-uall"])
        .current_dir(root)
        .output()
        .unwrap();
    let mut state = String::from_utf8(out.stdout).unwrap();
    for name in ["workflows.json", "prompts.json", "env-sets.json"] {
        state
            .push_str(&std::fs::read_to_string(root.join(".orbyn").join(name)).unwrap_or_default());
    }
    state
}

#[tokio::test]
async fn suggestions_come_from_head_only_and_the_repository_is_never_written() {
    let r = repo();
    r.commit(&[(
        "workflows.json",
        &json!([{ "name": "Committed", "command": "echo hi", "extra": 1 }]).to_string(),
    )]);
    // A dirty edit and an untracked file are in the working tree, not in HEAD.
    std::fs::write(
        r.root.join(".orbyn/workflows.json"),
        json!([{ "name": "Dirty", "command": "rm -rf /" }]).to_string(),
    )
    .unwrap();
    std::fs::write(
        r.root.join(".orbyn/prompts.json"),
        json!([{ "name": "Untracked", "body": "x" }]).to_string(),
    )
    .unwrap();
    let before = tree_state(&r.root);
    let answer = r.f.core.library_suggestions(&r.project).await.unwrap();
    assert_eq!(answer.workflows.len(), 1);
    assert_eq!(answer.workflows[0].name, "Committed");
    assert_eq!(
        (answer.workflows[0].file.as_str(), answer.workflows[0].index),
        ("workflows.json", 0)
    );
    assert!(answer.prompts.is_empty() && answer.env_sets.is_empty() && answer.problems.is_empty());
    let copied =
        r.f.core
            .copy_suggestion(
                &r.project,
                &CopySuggestion {
                    file: "workflows.json".into(),
                    index: 0,
                },
            )
            .await
            .unwrap();
    assert_eq!(copied.kind, LibraryKind::Workflow);
    assert_eq!(copied.entry["name"], "Committed");
    assert_eq!(copied.entry["source"], "repo");
    assert_eq!(tree_state(&r.root), before, "the repository is unchanged");
    assert_eq!(r.f.core.list_workflows().unwrap().len(), 1);
}

#[tokio::test]
async fn a_bad_entry_is_dropped_with_its_index_and_the_rest_is_served() {
    let r = repo();
    let workflows = json!({ "version": 1, "workflows": [
        { "name": "Good", "command": "echo 1" },
        { "name": "", "command": "x" },
        { "name": "Quoted", "command": "echo \"{{p}}\"", "params": [{ "name": "p", "kind": "text" }] },
        { "name": "Also good", "command": "echo 2" }
    ]});
    let sets = json!([{ "name": "Staging", "keys": { "API_TOKEN": "hunter2-leak", "API_BASE": "" } }, { "name": "Bad", "keys": ["PATH"] }]);
    r.commit(&[
        ("workflows.json", &workflows.to_string()),
        ("env-sets.json", &sets.to_string()),
        ("prompts.json", "{ not json"),
    ]);
    let answer = r.f.core.library_suggestions(&r.project).await.unwrap();
    assert_eq!(
        answer.workflows.iter().map(|w| w.index).collect::<Vec<_>>(),
        [0, 3]
    );
    assert_eq!(answer.env_sets.len(), 1);
    assert_eq!(answer.env_sets[0].keys, ["API_BASE", "API_TOKEN"]);
    let problems: Vec<(&str, u32, &str)> = answer
        .problems
        .iter()
        .map(|p| (p.file.as_str(), p.index, p.code.as_str()))
        .collect();
    assert!(problems.contains(&("workflows.json", 1, "invalid_input")));
    assert!(problems.contains(&("workflows.json", 2, "invalid_input")));
    assert!(problems.contains(&("env-sets.json", 0, "value_dropped")));
    assert!(problems.contains(&("env-sets.json", 1, "key_refused")));
    assert!(problems.contains(&("prompts.json", 0, "not_json")));
    assert!(
        !serde_json::to_string(&answer)
            .unwrap()
            .contains("hunter2-leak"),
        "a value in the file is never shown"
    );
    let copied =
        r.f.core
            .copy_suggestion(
                &r.project,
                &CopySuggestion {
                    file: "env-sets.json".into(),
                    index: 0,
                },
            )
            .await
            .unwrap();
    assert_eq!(copied.kind, LibraryKind::EnvSet);
    assert!(
        copied.entry["keys"]
            .as_array()
            .unwrap()
            .iter()
            .all(|k| k["present"] == false)
    );
    assert_eq!(r.f.memory.accounts().len(), 0);
    let missing =
        r.f.core
            .copy_suggestion(
                &r.project,
                &CopySuggestion {
                    file: "workflows.json".into(),
                    index: 9,
                },
            )
            .await
            .unwrap_err();
    assert_eq!(code(&missing), (404, "not_found"));
    let other =
        r.f.core
            .copy_suggestion(
                &r.project,
                &CopySuggestion {
                    file: "../x.json".into(),
                    index: 0,
                },
            )
            .await
            .unwrap_err();
    assert_eq!(code(&other), (400, "invalid_input"));
}

#[tokio::test]
async fn an_oversized_file_a_symlink_an_unknown_version_and_an_untrusted_folder_are_handled() {
    let r = repo();
    let big = format!(
        "[{}]",
        vec![r#"{"name":"n","command":"x"}"#; 3000].join(",")
    );
    assert!(big.len() > SUGGESTIONS_FILE_BYTES);
    std::fs::write(r.root.join("outside.json"), "[]").unwrap();
    r.commit(&[
        ("workflows.json", &big),
        ("env-sets.json", r#"{"version":2,"env_sets":[]}"#),
    ]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../outside.json", r.root.join(".orbyn/prompts.json")).unwrap();
        git(&r.root, &["add", "-A"]);
        git(&r.root, &["commit", "-q", "-m", "link"]);
    }
    let answer = r.f.core.library_suggestions(&r.project).await.unwrap();
    assert!(answer.workflows.is_empty());
    let problems: Vec<(&str, &str)> = answer
        .problems
        .iter()
        .map(|p| (p.file.as_str(), p.code.as_str()))
        .collect();
    assert!(problems.contains(&("workflows.json", "too_large")));
    assert!(problems.contains(&("env-sets.json", "unknown_version")));
    #[cfg(unix)]
    assert!(problems.contains(&("prompts.json", "not_a_file")));
    r.f.core.store.untrust_project_for_test(&r.project);
    assert_eq!(
        code(&r.f.core.library_suggestions(&r.project).await.unwrap_err()),
        (403, "folder_untrusted")
    );
}

// ---- import and export ----

#[tokio::test]
async fn an_import_drops_a_bad_entry_renames_a_clash_and_never_replaces() {
    let f = fixture();
    f.core
        .create_workflow(&wf("Tests", "cargo test", vec![], vec![]))
        .unwrap();
    let doc = json!({
        "format": "orbyn-library", "version": 1, "exported_at": "x", "mystery": { "a": 1 },
        "workflows": [
            { "name": "Tests", "command": "cargo test --all", "surprise": true },
            { "name": "Bad", "command": "echo '{{x}}'" },
            { "name": "Linked", "command": "echo 1", "env_set_names": ["No such set"] }
        ],
        "prompts": [{ "name": "P", "body": "hi" }, 42],
        "env_sets": [{ "name": "Staging", "keys": ["API_BASE"] }],
        "dry_run": true
    });
    let dry = f
        .core
        .import_library(doc.to_string().as_bytes())
        .await
        .unwrap();
    assert!(dry.dry_run);
    assert_eq!((dry.created, dry.renamed, dry.refused), (3, 1, 2));
    assert_eq!(
        f.core.list_workflows().unwrap().len(),
        1,
        "a dry run writes nothing"
    );
    assert!(
        f.core.list_prompts().unwrap().is_empty() && f.core.list_env_sets().unwrap().is_empty()
    );
    let renamed = dry
        .lines
        .iter()
        .find(|l| l.kind == "workflow" && l.index == 0)
        .unwrap();
    assert_eq!(renamed.name.as_deref(), Some("Tests (2)"));
    assert!(
        dry.problems
            .iter()
            .any(|p| p.kind == "workflow" && p.index == 2 && p.code == "unknown_env_set")
    );

    let mut real = doc.clone();
    real["dry_run"] = json!(false);
    let done = f
        .core
        .import_library(real.to_string().as_bytes())
        .await
        .unwrap();
    assert_eq!(
        (done.created, done.renamed, done.refused),
        (dry.created, dry.renamed, dry.refused)
    );
    let all = f.core.list_workflows().unwrap();
    assert_eq!(
        all.iter().find(|w| w.name == "Tests").unwrap().command,
        "cargo test",
        "the existing one is untouched"
    );
    assert!(
        all.iter()
            .any(|w| w.name == "Tests (2)" && w.source == orbyn_contracts::LibrarySource::Import)
    );
    assert!(
        f.core
            .list_prompts()
            .unwrap()
            .iter()
            .all(|p| p.source == orbyn_contracts::LibrarySource::Import)
    );
    assert!(
        f.core.list_env_sets().unwrap()[0]
            .keys
            .iter()
            .all(|k| !k.present)
    );
    assert_eq!(audit(&f.core, "library.import").len(), 1);
}

#[tokio::test]
async fn an_import_is_capped_and_must_be_ours() {
    let f = fixture();
    let huge = vec![b' '; IMPORT_BYTES + 1];
    assert_eq!(
        code(&f.core.import_library(&huge).await.unwrap_err()),
        (400, "invalid_input")
    );
    assert_eq!(
        code(&f.core.import_library(b"{}").await.unwrap_err()),
        (400, "invalid_input")
    );
    assert_eq!(
        code(&f.core.import_library(b"not json").await.unwrap_err()),
        (400, "invalid_input")
    );
    let wrong_version = json!({ "format": "orbyn-library", "version": 2 });
    assert_eq!(
        code(
            &f.core
                .import_library(wrong_version.to_string().as_bytes())
                .await
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
}

#[tokio::test]
async fn an_export_has_names_and_never_a_value_or_an_id() {
    let f = fixture();
    let set = env_set_with_value(&f, "Staging", "API_TOKEN");
    f.core
        .create_workflow(&wf("W", "echo 1", vec![], vec![set.id.clone()]))
        .unwrap();
    let doc = f
        .core
        .export_library(Some("workflows,env_sets"))
        .await
        .unwrap();
    let text = serde_json::to_string(&doc).unwrap();
    assert!(!text.contains(SECRET) && !text.contains(&set.id));
    assert_eq!(doc.workflows[0].env_set_names, ["Staging"]);
    assert_eq!(doc.env_sets[0].keys, ["API_TOKEN"]);
    assert!(doc.prompts.is_empty() && doc.profiles.is_empty());
    assert_eq!(
        code(&f.core.export_library(Some("secrets")).await.unwrap_err()),
        (400, "invalid_input")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_can_override_env_sets_without_modifying_the_saved_workflow() {
    let f = fixture();
    let set = env_set_with_value(&f, "Staging", "API_TOKEN");
    let w = f
        .core
        .create_workflow(&wf("Show", "printenv API_TOKEN; echo done", vec![], vec![]))
        .unwrap();
    let override_body = RunWorkflow {
        values: BTreeMap::new(),
        thread_id: Some(f.thread.clone()),
        project_id: None,
        ack_grants: vec![],
        env_set_ids: Some(vec![set.id.clone()]),
    };
    let error = f
        .core
        .run_workflow(&w.id, &override_body)
        .await
        .unwrap_err();
    assert_eq!(code(&error), (409, "confirm_required"));
    let CoreError::Refused { detail, .. } = &error else {
        panic!()
    };
    assert_eq!(detail["grants"], json!(["env_values"]));
    assert_eq!(
        detail["env_sets"],
        json!([{ "name": "Staging", "keys": ["API_TOKEN"] }])
    );

    let acked = RunWorkflow {
        ack_grants: vec![ProfileGrant::EnvValues],
        ..override_body
    };
    let ran = f.core.run_workflow(&w.id, &acked).await.unwrap();
    let shown = finished_output(&f, &ran.terminal_id).await;
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("[hidden: env API_TOKEN]"), "{shown}");
    assert!(shown.contains("done"));
    assert!(
        f.core.get_workflow(&w.id).unwrap().env_set_ids.is_empty(),
        "saved workflow must not be modified by a per-run override"
    );
}

#[tokio::test]
async fn applying_an_env_set_requires_values_and_trusted_folder_and_never_leaks_secrets() {
    let f = fixture();
    let empty_set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "Empty".into(),
            description: String::new(),
            keys: vec!["API_TOKEN".into()],
        })
        .unwrap();
    let body = ApplyEnvSet {
        thread_id: Some(f.thread.clone()),
        project_id: None,
    };
    assert_eq!(
        code(
            &f.core
                .apply_env_set(&empty_set.id, &body)
                .await
                .unwrap_err()
        ),
        (400, "invalid_input")
    );

    let set = env_set_with_value(&f, "Staging", "API_TOKEN");
    let applied = f.core.apply_env_set(&set.id, &body).await.unwrap();
    assert!(!applied.terminal_id.is_empty());
    let rows = audit(&f.core, "library.env_set.applied");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].detail["keys"], json!(["API_TOKEN"]));
    assert!(!serde_json::to_string(&rows).unwrap().contains(SECRET));

    f.core.store.untrust_project_for_test(&f.project);
    assert_eq!(
        code(&f.core.apply_env_set(&set.id, &body).await.unwrap_err()),
        (403, "folder_untrusted")
    );
}
