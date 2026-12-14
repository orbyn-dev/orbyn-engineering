use super::parse::{
    parse_certify_output, parse_diff_output, parse_find_output, parse_impact_output,
};
use super::*;
use crate::app::{Core, CoreConfig};
use crate::store::{NewProject, NewThread};
use crate::testing::TempDir;
use orbyn_contracts::{SemBinarySource, SemChangeKind};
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

#[test]
fn parses_diff_json_with_known_and_unknown_kinds() {
    let json = r#"{"summary":{"fileCount":2,"added":1,"modified":1,"total":2},"changes":[
        {"entityId":"fn:a","changeType":"modified","entityType":"function","entityName":"alpha","filePath":"src/a.rs","startLine":10,"endLine":22,"structuralChange":true},
        {"entityId":"fn:b","changeType":"custom_kind","entityType":"function","entityName":"beta","filePath":"src/b.rs"}
    ]}"#;
    let parsed = parse_diff_output(json, Some("HEAD~1..HEAD".into()), false).unwrap();
    assert!(parsed.available && parsed.local_only);
    assert_eq!((parsed.summary.file_count, parsed.summary.total), (2, 2));
    assert_eq!(parsed.changes[0].change_type, SemChangeKind::Modified);
    assert_eq!(parsed.changes[0].start_line, Some(10));
    assert_eq!(parsed.changes[1].change_type, SemChangeKind::Unknown);
}

#[test]
fn parses_impact_single_ndjson_and_empty() {
    let single = r#"{
        "entity":{"entityId":"e1","name":"target_fn","type":"function","file":"src/lib.rs","lines":[1,5]},
        "dependencies":[{"entityId":"dep","name":"helper","type":"function","file":"src/helper.rs","lines":[2,4]}],
        "dependents":[{"entityId":"d1","name":"caller","type":"function","file":"src/caller.rs","lines":[10,20]}],
        "impact":{"entities":[{"entityId":"d1","name":"caller","type":"function","file":"src/caller.rs","lines":[10,20]}]},
        "tests":[{"entityId":"t1","name":"test_caller","type":"function","file":"tests/caller_test.rs","lines":[1,9]}]
    }"#;
    let p = parse_impact_output(single, "target_fn".into(), false).unwrap();
    assert_eq!((p.affected_entities.len(), p.affected_tests.len()), (1, 1));
    assert_eq!(
        p.affected_files,
        vec!["src/caller.rs", "tests/caller_test.rs"]
    );

    let ndjson = concat!(
        r#"{"dependents":[{"entityId":"a","name":"fn_a","type":"function","file":"src/a.rs","lines":[1,2]}],"tests":[]}"#,
        "\n",
        r#"{"dependents":[{"entityId":"a","name":"fn_a","type":"function","file":"src/a.rs","lines":[1,2]}],"tests":["tests/a.test.ts"]}"#,
        "\n"
    );
    let n = parse_impact_output(ndjson, "HEAD".into(), false).unwrap();
    assert_eq!((n.affected_entities.len(), n.affected_tests.len()), (1, 1));
    assert_eq!(n.affected_files, vec!["src/a.rs", "tests/a.test.ts"]);

    let empty = parse_impact_output("  \n", "HEAD".into(), true).unwrap();
    assert!(empty.available && empty.affected_entities.is_empty());
}

#[test]
fn parses_certify_and_find_variants() {
    let cert = r#"{
        "summary":{"filesChanged":2,"added":1,"modified":1,"entitiesChanged":2},
        "entities":[{"entityId":"e1","change":"renamed","type":"function","name":"new_fn","oldName":"old_fn","file":"src/new.rs","oldFile":"src/old.rs","lines":[3,12]}],
        "untouchedCallers":[{"entity":"old_caller","type":"function","file":"src/old.rs","line":44}],
        "affectedTests":["tests/integration.rs"],"noTestReaches":false,"limits":"dynamic dispatch"
    }"#;
    let pc = parse_certify_output(cert, "HEAD~1..HEAD".into()).unwrap();
    assert_eq!((pc.summary.file_count, pc.summary.total), (2, 2));
    assert_eq!(pc.changed_entities[0].change_type, SemChangeKind::Renamed);
    assert_eq!(
        pc.changed_entities[0].old_file_path.as_deref(),
        Some("src/old.rs")
    );
    assert_eq!(
        pc.changed_entities[0].old_entity_name.as_deref(),
        Some("old_fn")
    );
    assert_eq!(pc.changed_entities[0].start_line, Some(3));
    assert_eq!(
        (
            pc.untouched_callers[0].name.as_str(),
            pc.untouched_callers[0].start_line
        ),
        ("old_caller", Some(44))
    );
    assert_eq!(pc.affected_tests, vec!["tests/integration.rs"]);

    let grouped_cert = r#"{
        "summary":{"filesChanged":1,"modified":1,"entitiesChanged":1},
        "entities":[{"entityId":"e2","change":"modified","type":"function","name":"target","file":"src/lib.rs","lines":[1,5]}],
        "untouchedCallers":[
            {"entity":"target","type":"function","file":"src/lib.rs","line":1,"change":"modified","callers":[
                {"entity":"caller_a","type":"function","file":"src/a.rs","line":10},
                {"entity":"caller_b","type":"function","file":"src/b.rs","line":20}
            ]},
            {"entity":"other","type":"function","file":"src/lib.rs","line":8,"change":"modified","callers":[
                {"entity":"caller_a","type":"function","file":"src/a.rs","line":10}
            ]}
        ]
    }"#;
    let pg = parse_certify_output(grouped_cert, "HEAD~1..HEAD".into()).unwrap();
    assert_eq!(pg.untouched_callers.len(), 2);
    assert_eq!(pg.untouched_callers[0].name, "caller_a");
    assert_eq!(pg.untouched_callers[1].name, "caller_b");

    let callers = r#"[{"entity":{"id":"id1","name":"foo","type":"function","file":"src/lib.rs","start_line":5,"end_line":15},"related":[{"id":"id2","name":"bar","type":"function","file":"src/bar.rs"}]}]"#;
    assert_eq!(
        parse_find_output(callers, "foo".into()).unwrap().matches[0].related[0].name,
        "bar"
    );
    let batch = r#"[{"query":"foo","matches":[{"id":"id1","name":"foo","type":"function","file":"src/lib.rs"}]}]"#;
    assert_eq!(
        parse_find_output(batch, "foo".into())
            .unwrap()
            .matches
            .len(),
        1
    );
    let ambig = r#"{"resolved":false,"candidates":[{"id":"c1","name":"dup","type":"function","file":"src/a.rs"}]}"#;
    assert_eq!(
        parse_find_output(ambig, "dup".into())
            .unwrap()
            .matches
            .len(),
        1
    );
    assert!(
        parse_find_output("[]", "miss".into())
            .unwrap()
            .matches
            .is_empty()
    );

    let context = r#"{
        "entity": "foo",
        "entityId": "src/lib.rs::function::foo",
        "entries": [
            {"entityId": "src/lib.rs::function::foo", "name": "foo", "type": "function", "file": "src/lib.rs", "startLine": 5, "endLine": 15, "role": "target"},
            {"entityId": "src/dep.rs::function::helper", "name": "helper", "type": "function", "file": "src/dep.rs", "startLine": 1, "endLine": 8, "role": "dependency"}
        ]
    }"#;
    let ctx = parse_find_output(context, "foo".into()).unwrap();
    assert_eq!(ctx.matches.len(), 1);
    assert_eq!(ctx.matches[0].entity_id, "src/lib.rs::function::foo");
    assert_eq!(ctx.matches[0].name, "foo");
    assert_eq!(ctx.matches[0].file_path, "src/lib.rs");
    assert_eq!(ctx.matches[0].related.len(), 1);
    assert_eq!(ctx.matches[0].related[0].name, "helper");

    let context_no_target = r#"{
        "entity": "foo",
        "entityId": "src/lib.rs::function::foo",
        "entries": [
            {"entityId": "src/dep.rs::function::helper", "name": "helper", "type": "function", "file": "src/dep.rs", "role": "dependent"}
        ]
    }"#;
    let ctx_syn = parse_find_output(context_no_target, "foo".into()).unwrap();
    assert_eq!(ctx_syn.matches[0].entity_id, "src/lib.rs::function::foo");
    assert_eq!(ctx_syn.matches[0].name, "foo");
    assert_eq!(ctx_syn.matches[0].related.len(), 1);
}

#[test]
fn validates_args_and_relative_paths() {
    let dir = TempDir::new();
    let cwd = crate::util::canonicalize(dir.path()).unwrap();
    assert!(validate_arg_value("range", "HEAD~1..HEAD").is_ok());
    for bad in ["-rf", "  --help", "   ", "a\0b", "a\nb"] {
        assert!(validate_arg_value("range", bad).is_err(), "{bad:?}");
    }
    std::fs::create_dir_all(cwd.join("src")).unwrap();
    std::fs::write(cwd.join("src/main.rs"), "fn main() {}\n").unwrap();
    assert_eq!(
        validate_relative_file(&cwd, "src/main.rs").unwrap(),
        "src/main.rs"
    );
    for bad in ["../escape.rs", "/etc/passwd", "-flag", "a\0b"] {
        assert!(validate_relative_file(&cwd, bad).is_err(), "{bad:?}");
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
