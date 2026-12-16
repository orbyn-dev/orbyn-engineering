use super::parse::{
    parse_certify_output, parse_diff_output, parse_find_output, parse_impact_output,
};
use super::*;
use orbyn_contracts::SemChangeKind;
use orbyn_util::testing::TempDir;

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
    let cwd = orbyn_util::util::canonicalize(dir.path()).unwrap();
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
