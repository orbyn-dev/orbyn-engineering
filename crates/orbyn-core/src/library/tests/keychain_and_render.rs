//! The mask on run output, the keychain boundary, parameters and rendering, and the limits on a save.

use super::*;

// ---- the mask ----

fn mask_all(values: &[(&str, &str)], chunks: &[&[u8]]) -> Vec<u8> {
    let mut masker = LiteralMasker::new(values).unwrap();
    let mut out = Vec::new();
    for chunk in chunks {
        out.extend(masker.push(chunk));
    }
    out.extend(masker.finish());
    out
}

#[test]
fn a_value_split_at_every_point_never_shows_and_is_hidden_by_key() {
    let text = format!("before {SECRET} after\n");
    let bytes = text.as_bytes();
    for at in 0..=bytes.len() {
        let out = mask_all(&[("API_TOKEN", SECRET)], &[&bytes[..at], &bytes[at..]]);
        let shown = String::from_utf8(out).unwrap();
        assert!(!shown.contains(SECRET), "split at {at}: {shown}");
        assert_eq!(
            shown, "before [hidden: env API_TOKEN] after\n",
            "split at {at}"
        );
    }
}

#[test]
fn a_value_split_across_three_chunks_and_byte_by_byte_is_masked() {
    let text = format!("x{SECRET}y");
    let one_by_one: Vec<&[u8]> = text.as_bytes().chunks(1).collect();
    let shown = String::from_utf8(mask_all(&[("K", SECRET)], &one_by_one)).unwrap();
    assert_eq!(shown, "x[hidden: env K]y");
    let third = text.len() / 3;
    let b = text.as_bytes();
    let shown = String::from_utf8(mask_all(
        &[("K", SECRET)],
        &[&b[..third], &b[third..2 * third], &b[2 * third..]],
    ))
    .unwrap();
    assert_eq!(shown, "x[hidden: env K]y");
}

#[test]
fn the_mask_holds_back_only_what_could_still_become_a_value() {
    let mut masker = LiteralMasker::new(&[("K", "hunter2")]).unwrap();
    assert_eq!(masker.push(b"plain output\n"), b"plain output\n");
    assert_eq!(masker.push(b"say hun"), b"say ");
    assert_eq!(masker.push(b"ter2 now"), b"[hidden: env K] now");
    assert_eq!(masker.push(b"hun"), b"");
    assert_eq!(masker.finish(), b"hun");
}

#[test]
fn two_values_overlapping_and_a_multibyte_split_are_masked() {
    let shown = String::from_utf8(mask_all(
        &[("A", "abc"), ("B", "abcdef")],
        &[b"x abcd", b"ef y abc"],
    ))
    .unwrap();
    assert_eq!(shown, "x [hidden: env B] y [hidden: env A]");
    let value = "pässwörd-é";
    let bytes = format!("<{value}>").into_bytes();
    for at in 0..=bytes.len() {
        let shown =
            String::from_utf8(mask_all(&[("K", value)], &[&bytes[..at], &bytes[at..]])).unwrap();
        assert_eq!(shown, "<[hidden: env K]>", "split at {at}");
    }
}

#[test]
fn a_multi_line_value_is_masked_as_a_terminal_writes_it() {
    let shown =
        String::from_utf8(mask_all(&[("K", "line1\nline2")], &[b"a line1\r\nline2 b"])).unwrap();
    assert_eq!(shown, "a [hidden: env K] b");
}

// ---- the keychain boundary ----

#[test]
fn a_value_goes_to_the_keychain_and_nowhere_else() {
    let f = fixture();
    let set = env_set_with_value(&f, "Staging", "API_TOKEN");
    // The keychain holds it, in the env-sets namespace, under `<set id>/<KEY>`.
    assert_eq!(
        f.memory
            .bytes(ENV_DEV_SERVICE, &format!("{}/API_TOKEN", set.id))
            .as_deref(),
        Some(SECRET.as_bytes())
    );
    assert!(
        f.memory
            .accounts()
            .iter()
            .all(|(service, _)| service == ENV_DEV_SERVICE)
    );
    // No answer, audit row or error holds it.
    let everything = json!({
        "summary": f.core.library_summary().unwrap(),
        "list": f.core.list_env_sets().unwrap(),
        "one": f.core.get_env_set(&set.id).unwrap(),
        "audit": f.core.store.list_audit(None, 500).unwrap(),
        "export": f.core.export_library_sync_for_test(),
    })
    .to_string();
    assert!(!everything.contains(SECRET));
    let set = f.core.get_env_set(&set.id).unwrap();
    assert!(set.keys[0].present);
    // Nothing in the data folder (SQLite, its journal, any file) holds the bytes. The database is
    // closed first: SQLite keeps byte-range locks on its `-wal` and `-shm` files while a connection
    // is open, and Windows refuses to read a locked range where a Unix lock is only advisory.
    // Closing checkpoints the WAL into the database file and removes both sidecars.
    drop(f.core);
    let mut files = vec![f.dir.path().join("data")];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                !bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()),
                "the value is in {}",
                path.display()
            );
        }
    }
}

impl Core {
    fn export_library_sync_for_test(&self) -> Value {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        serde_json::to_value(runtime.block_on(self.export_library(None)).unwrap()).unwrap()
    }
}

#[test]
fn the_schema_has_no_column_that_could_hold_a_value() {
    let f = fixture();
    let reader = f.core.store.reader_for_test();
    for table in [
        "library_workflows",
        "library_prompts",
        "library_env_sets",
        "library_env_keys",
    ] {
        let mut statement = reader
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap();
        let columns: Vec<String> = statement
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        for column in &columns {
            assert!(
                ![
                    "value", "secret", "token", "data", "bytes", "blob", "password"
                ]
                .iter()
                .any(|bad| column.contains(bad)),
                "{table}.{column} could hold a value"
            );
        }
    }
    let mut statement = reader
        .prepare("SELECT name FROM pragma_table_info('library_env_keys')")
        .unwrap();
    let columns: Vec<String> = statement
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        columns,
        ["set_id", "key", "created_at", "updated_at", "is_set"]
    );
    let mut statement = reader
        .prepare("SELECT name FROM pragma_table_info('library_env_sets')")
        .unwrap();
    let columns: Vec<String> = statement
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        columns,
        [
            "id",
            "name",
            "name_key",
            "description",
            "revision",
            "created_at",
            "updated_at"
        ]
    );
}

#[test]
fn a_secret_prints_nothing_in_debug() {
    let f = fixture();
    let set = env_set_with_value(&f, "S", "K");
    let got = f
        .core
        .env_sets
        .spawn_values(&set.id, &["K".to_owned()])
        .unwrap();
    assert!(!format!("{got:?}").contains(SECRET));
    let run = crate::host::terminal::RunSecrets {
        mask: LiteralMasker::new(&[("K", SECRET)]).unwrap(),
        env: got,
    };
    assert!(!format!("{run:?}").contains(SECRET));
    assert!(
        !format!(
            "{:?}",
            orbyn_contracts::SetEnvValue {
                value: SECRET.into()
            }
        )
        .contains(SECRET)
    );
}

#[test]
fn key_names_follow_the_rules() {
    let f = fixture();
    let make = |keys: Vec<&str>| {
        f.core.create_env_set(&EnvSetDraft {
            name: format!("set {}", keys.len()),
            description: String::new(),
            keys: keys.into_iter().map(String::from).collect(),
        })
    };
    for bad in [
        "PATH",
        "HOME",
        "LD_PRELOAD",
        "DYLD_X",
        "NODE_OPTIONS",
        "ORBYN_TOKEN",
        "CLAUDE_CODE_X",
        "CODEXHOME",
        "CURSOR_API_KEY",
        "BASH_ENV",
    ] {
        assert_eq!(
            code(&make(vec![bad]).unwrap_err()),
            (409, "key_refused"),
            "{bad}"
        );
    }
    assert_eq!(
        code(&make(vec!["lower"]).unwrap_err()),
        (400, "invalid_input")
    );
    assert_eq!(
        code(&make(vec!["A", "A"]).unwrap_err()),
        (409, "key_refused")
    );
    let many: Vec<String> = (0..65).map(|n| format!("K{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(code(&make(many).unwrap_err()), (409, "library_limit"));
    assert!(make(vec!["API_BASE", "_X1"]).is_ok());
}

#[test]
fn no_keychain_means_planned_and_503_and_a_blocked_one_is_retryable() {
    let f = fixture();
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "S".into(),
            description: String::new(),
            keys: vec!["K".into()],
        })
        .unwrap();
    assert_eq!(
        (set.keychain, set.status),
        (EnvKeychain::Ok, EnvSetStatus::Stored)
    );
    f.memory.fail_with(Some(Failure::Unusable));
    let read = f.core.get_env_set(&set.id).unwrap();
    assert_eq!(
        (read.keychain, read.status, read.keys[0].present),
        (EnvKeychain::Unavailable, EnvSetStatus::Planned, false)
    );
    assert_eq!(
        f.core.library_summary().unwrap().keychain,
        EnvKeychain::Unavailable
    );
    let error = f.core.set_env_key(&set.id, "K", SECRET).unwrap_err();
    assert_eq!(code(&error), (503, "keychain_unavailable"));
    assert!(!error.to_string().contains(SECRET));
    f.memory.fail_with(Some(Failure::Blocked));
    assert_eq!(
        code(&f.core.set_env_key(&set.id, "K", SECRET).unwrap_err()),
        (503, "keychain_blocked")
    );
    assert_eq!(
        f.core.get_env_set(&set.id).unwrap().keychain,
        EnvKeychain::Blocked
    );
    f.memory.fail_with(Some(Failure::Other));
    assert_eq!(
        code(&f.core.set_env_key(&set.id, "K", SECRET).unwrap_err()),
        (502, "keychain_failed")
    );
    f.memory.fail_with(None);
    assert!(f.core.set_env_key(&set.id, "K", SECRET).is_ok());
}

#[test]
fn a_value_of_the_wrong_size_or_for_an_unknown_key_is_refused_without_echo() {
    let f = fixture();
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "S".into(),
            description: String::new(),
            keys: vec!["K".into()],
        })
        .unwrap();
    assert_eq!(
        code(&f.core.set_env_key(&set.id, "K", "").unwrap_err()),
        (400, "invalid_input")
    );
    let long = "x".repeat(8193);
    let error = f.core.set_env_key(&set.id, "K", &long).unwrap_err();
    assert_eq!(code(&error), (400, "invalid_input"));
    assert!(!error.to_string().contains(&long));
    assert!(f.core.set_env_key(&set.id, "K", &"x".repeat(8192)).is_ok());
    assert_eq!(
        code(&f.core.set_env_key(&set.id, "K", "a\0b").unwrap_err()),
        (400, "invalid_input")
    );
    assert_eq!(
        code(&f.core.set_env_key(&set.id, "OTHER", SECRET).unwrap_err()),
        (404, "not_found")
    );
    assert_eq!(
        f.core.remove_env_key(&set.id, "K").unwrap(),
        EnvKey {
            name: "K".into(),
            present: false
        }
    );
    assert!(!f.core.get_env_set(&set.id).unwrap().keys[0].present);
}

#[test]
fn deleting_and_removing_names_removes_items_first_and_a_failure_leaves_the_set() {
    let f = fixture();
    let set = env_set_with_value(&f, "S", "K");
    f.memory.fail_with(Some(Failure::Other));
    assert_eq!(
        code(&f.core.delete_env_set(&set.id).unwrap_err()),
        (502, "keychain_failed")
    );
    f.memory.fail_with(None);
    assert_eq!(f.core.get_env_set(&set.id).unwrap().keys.len(), 1);
    assert_eq!(f.memory.accounts().len(), 1);
    let renamed = f
        .core
        .update_env_set(
            &set.id,
            &UpdateEnvSet {
                seen_revision: 1,
                name: None,
                description: None,
                keys: Some(vec!["B".into()]),
            },
        )
        .unwrap();
    assert_eq!(
        renamed
            .keys
            .iter()
            .map(|k| k.name.as_str())
            .collect::<Vec<_>>(),
        ["B"]
    );
    assert!(
        f.memory.accounts().is_empty(),
        "a removed name loses its keychain item"
    );
    let set = env_set_with_value(&f, "T", "K");
    f.core.delete_env_set(&set.id).unwrap();
    assert!(f.memory.accounts().is_empty());
    assert_eq!(
        code(&f.core.get_env_set(&set.id).unwrap_err()),
        (404, "not_found")
    );
}

#[test]
fn listing_three_stored_keys_reads_no_key_from_the_keychain() {
    let f = fixture();
    let names = ["API_BASE", "API_TOKEN", "STAGING_URL"];
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "Staging".into(),
            description: String::new(),
            keys: names.iter().map(|name| (*name).to_owned()).collect(),
        })
        .unwrap();
    for name in &names {
        f.core.set_env_key(&set.id, name, SECRET).unwrap();
    }
    let reads = f.memory.get_calls();
    let listed = f.core.list_env_sets().unwrap();
    // The one `get` is the keychain state every read asks for; no key was read.
    assert_eq!(
        f.memory.get_calls() - reads,
        1,
        "the keychain state only, zero key reads"
    );
    assert_eq!(
        listed[0].keys,
        names
            .iter()
            .map(|name| EnvKey {
                name: (*name).into(),
                present: true,
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(
        stored_flags(&f, &set.id),
        [Some(true), Some(true), Some(true)]
    );
}

#[test]
fn a_removed_key_reads_false_from_the_record_without_a_keychain_read() {
    let f = fixture();
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "Staging".into(),
            description: String::new(),
            keys: vec!["A".into(), "B".into()],
        })
        .unwrap();
    f.core.set_env_key(&set.id, "A", SECRET).unwrap();
    f.core.set_env_key(&set.id, "B", SECRET).unwrap();
    f.core.remove_env_key(&set.id, "A").unwrap();
    let reads = f.memory.get_calls();
    let listed = f.core.list_env_sets().unwrap();
    // The one `get` is the keychain state every read asks for; no key was read.
    assert_eq!(
        f.memory.get_calls() - reads,
        1,
        "the keychain state only, zero key reads"
    );
    assert_eq!(
        listed[0].keys,
        [
            EnvKey {
                name: "A".into(),
                present: false,
            },
            EnvKey {
                name: "B".into(),
                present: true,
            },
        ]
    );
    assert_eq!(stored_flags(&f, &set.id), [Some(false), Some(true)]);
}

#[test]
fn an_unknown_presence_is_probed_once_then_recorded() {
    let f = fixture();
    let set = env_set_with_value(&f, "S", "K");
    forget_flags(&f, &set.id);
    assert_eq!(stored_flags(&f, &set.id), [None]);

    let reads = f.memory.get_calls();
    let first = f.core.list_env_sets().unwrap();
    assert!(first[0].keys[0].present);
    // The keychain state and the one unknown key; its answer is now recorded.
    assert_eq!(f.memory.get_calls() - reads, 2);
    assert_eq!(stored_flags(&f, &set.id), [Some(true)]);

    let reads = f.memory.get_calls();
    let second = f.core.list_env_sets().unwrap();
    assert!(second[0].keys[0].present);
    assert_eq!(
        f.memory.get_calls() - reads,
        1,
        "the keychain state only, no key read"
    );
}

#[test]
fn an_unusable_keychain_reads_false_and_keeps_the_record() {
    let f = fixture();
    let set = env_set_with_value(&f, "S", "K");
    assert_eq!(stored_flags(&f, &set.id), [Some(true)]);
    f.memory.fail_with(Some(Failure::Unusable));
    let reads = f.memory.get_calls();
    let listed = f.core.list_env_sets().unwrap();
    // The state check fails straight away; no key is read and the record is left as it was.
    assert_eq!(f.memory.get_calls() - reads, 1);
    assert_eq!(
        (listed[0].keychain, listed[0].keys[0].present),
        (EnvKeychain::Unavailable, false)
    );
    assert_eq!(stored_flags(&f, &set.id), [Some(true)]);
    f.memory.fail_with(None);
    assert!(f.core.list_env_sets().unwrap()[0].keys[0].present);
}

#[test]
fn the_single_read_rechecks_the_keychain_and_records_it() {
    let f = fixture();
    let set = env_set_with_value(&f, "S", "K");
    assert!(f.core.list_env_sets().unwrap()[0].keys[0].present);
    // Removed outside the app: the store still says a value was saved.
    f.core.env_sets.remove(&set.id, "K").unwrap();
    assert!(
        f.core.list_env_sets().unwrap()[0].keys[0].present,
        "the list reads the app's own record"
    );
    let one = f.core.get_env_set(&set.id).unwrap();
    assert!(
        !one.keys[0].present,
        "the single read re-checks the keychain"
    );
    assert_eq!(stored_flags(&f, &set.id), [Some(false)]);
    assert!(!f.core.list_env_sets().unwrap()[0].keys[0].present);
}

#[test]
fn an_invalid_value_changes_no_presence_flag() {
    let f = fixture();
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "S".into(),
            description: String::new(),
            keys: vec!["K".into()],
        })
        .unwrap();
    assert_eq!(stored_flags(&f, &set.id), [Some(false)]);
    assert_eq!(
        code(&f.core.set_env_key(&set.id, "K", "").unwrap_err()),
        (400, "invalid_input")
    );
    assert_eq!(stored_flags(&f, &set.id), [Some(false)]);
    f.core.set_env_key(&set.id, "K", SECRET).unwrap();
    assert_eq!(stored_flags(&f, &set.id), [Some(true)]);
    assert_eq!(
        code(&f.core.set_env_key(&set.id, "K", "").unwrap_err()),
        (400, "invalid_input")
    );
    assert_eq!(stored_flags(&f, &set.id), [Some(true)]);
}

// ---- parameters and rendering ----

#[cfg(unix)]
fn shell_prints(command: &str) -> String {
    let out = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

#[cfg(unix)]
#[test]
fn a_value_with_shell_metacharacters_is_one_word_and_adds_no_command() {
    let f = fixture();
    let marker = f.dir.path().join("pwned");
    let hostile = [
        format!("x'; touch {} #", marker.display()),
        format!("$(touch {})", marker.display()),
        format!("`touch {}`", marker.display()),
        format!("a & touch {}", marker.display()),
        format!("a | touch {}", marker.display()),
        format!("a\ntouch {}", marker.display()),
        "it's \"quoted\" \\ $HOME ${HOME} * ? ~ ; > < ( )".to_owned(),
        "'".to_owned(),
        "''".to_owned(),
    ];
    let workflow = f
        .core
        .create_workflow(&wf(
            "Echo",
            "printf '%s' {{v}}",
            vec![param("v", ParamKind::Text)],
            vec![],
        ))
        .unwrap();
    for value in hostile {
        let rendered = f
            .core
            .render_workflow(&workflow.id, &values(&[("v", &value)]))
            .unwrap()
            .command;
        assert_eq!(shell_prints(&rendered), value, "{rendered}");
        assert!(!marker.exists());
    }
}

#[test]
fn a_placeholder_inside_the_commands_own_quotes_or_a_heredoc_is_refused_at_save() {
    let f = fixture();
    let p = || vec![param("v", ParamKind::Text)];
    for bad in [
        "echo \"{{v}}\"",
        "echo '{{v}}'",
        "echo $'{{v}}'",
        "echo \"a \\\" {{v}}\"",
        "cat <<EOF\n{{v}}\nEOF",
    ] {
        let error = f
            .core
            .create_workflow(&wf("W", bad, p(), vec![]))
            .unwrap_err();
        assert_eq!(code(&error), (400, "invalid_input"), "{bad}");
    }
    assert!(
        f.core
            .create_workflow(&wf("A", "echo 'it''s' {{v}} \"ok\"", p(), vec![]))
            .is_ok()
    );
    assert!(
        f.core
            .create_workflow(&wf("B", "docker ps --format '{{.ID}}' {{v}}", p(), vec![]))
            .is_ok()
    );
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("C", "echo {{missing}}", p(), vec![]))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
}

#[test]
fn rendering_checks_required_choices_paths_and_unknown_values() {
    let f = fixture();
    let mut choice = param("mode", ParamKind::Choice);
    choice.choices = Some(vec!["fast".into(), "slow".into()]);
    choice.required = true;
    let mut path = param("dir", ParamKind::Path);
    path.default = Some("src".into());
    let optional = param("opt", ParamKind::Text);
    let workflow = f
        .core
        .create_workflow(&wf(
            "W",
            "run {{mode}} {{dir}} {{opt}} --",
            vec![choice, path, optional],
            vec![],
        ))
        .unwrap();
    let render = |pairs: &[(&str, &str)]| f.core.render_workflow(&workflow.id, &values(pairs));
    assert_eq!(code(&render(&[]).unwrap_err()), (400, "invalid_input"));
    assert_eq!(
        code(&render(&[("mode", "medium")]).unwrap_err()),
        (400, "invalid_input")
    );
    // A value is quoted for the shell this platform runs (params.rs): `'fast'` under a POSIX
    // shell, `"fast"` under `cmd.exe`. The expectation comes from that one rule, so it cannot
    // drift from the product.
    let quoted = |value: &str| quote(value, Shell::native()).expect("the test values are quotable");
    assert_eq!(
        render(&[("mode", "fast")]).unwrap().command,
        format!("run {} {}  --", quoted("fast"), quoted("src"))
    );
    for bad in ["../x", "a/../b", "/etc/passwd", "-rf", "C:\\x", "~/x"] {
        assert_eq!(
            code(&render(&[("mode", "fast"), ("dir", bad)]).unwrap_err()),
            (400, "invalid_input"),
            "{bad}"
        );
    }
    assert_eq!(
        code(&render(&[("mode", "fast"), ("nope", "1")]).unwrap_err()),
        (400, "invalid_input")
    );
    assert_eq!(
        code(&render(&[("mode", "fast"), ("opt", &"x".repeat(4001))]).unwrap_err()),
        (400, "invalid_input")
    );
}

#[test]
fn a_prompt_fills_its_values_as_typed_in_one_pass() {
    let f = fixture();
    let prompt = f
        .core
        .create_prompt(&PromptDraft {
            name: "P".into(),
            description: String::new(),
            body: "Explain {{error}} and {{other}}.".into(),
            params: vec![
                param("error", ParamKind::Text),
                param("other", ParamKind::Text),
            ],
        })
        .unwrap();
    let text = f
        .core
        .render_prompt(
            &prompt.id,
            &values(&[("error", "{{other}} $(x)"), ("other", "B")]),
        )
        .unwrap()
        .text;
    assert_eq!(text, "Explain {{other}} $(x) and B.");
}

#[test]
fn parameters_are_limited_and_shaped() {
    let f = fixture();
    let many: Vec<Param> = (0..17)
        .map(|n| param(&format!("p{n}"), ParamKind::Text))
        .collect();
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("A", "x", many, vec![]))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    for name in ["Bad", "1a", "a-b", &"a".repeat(33)] {
        let error = f
            .core
            .create_workflow(&wf("B", "x", vec![param(name, ParamKind::Text)], vec![]))
            .unwrap_err();
        assert_eq!(code(&error), (400, "invalid_input"), "{name}");
    }
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf(
                    "C",
                    "x",
                    vec![param("a", ParamKind::Text), param("a", ParamKind::Text)],
                    vec![]
                ))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    let mut one_choice = param("c", ParamKind::Choice);
    one_choice.choices = Some(vec!["only".into()]);
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("D", "x", vec![one_choice], vec![]))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    let mut long_default = param("d", ParamKind::Text);
    long_default.default = Some("x".repeat(501));
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("E", "x", vec![long_default], vec![]))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
}

// ---- limits, names and revisions ----

#[test]
fn counts_sizes_names_and_revisions_are_enforced() {
    let f = fixture();
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("Big", &"x".repeat(4001), vec![], vec![]))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    assert!(
        f.core
            .create_workflow(&wf("Max", &"x".repeat(4000), vec![], vec![]))
            .is_ok()
    );
    assert_eq!(
        code(
            &f.core
                .create_prompt(&PromptDraft {
                    name: "P".into(),
                    description: String::new(),
                    body: "x".repeat(32 * 1024 + 1),
                    params: vec![]
                })
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("MAX", "y", vec![], vec![]))
                .unwrap_err()
        ),
        (409, "name_taken")
    );
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("", "y", vec![], vec![]))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("X", "y", vec![], vec!["nope".into()]))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    let one = f
        .core
        .create_workflow(&wf("One", "y", vec![], vec![]))
        .unwrap();
    let patch = |seen, command: &str| UpdateWorkflow {
        seen_revision: seen,
        name: None,
        description: None,
        command: Some(command.into()),
        params: None,
        env_set_ids: None,
    };
    assert_eq!(
        f.core
            .update_workflow(&one.id, &patch(1, "z"))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(
        code(&f.core.update_workflow(&one.id, &patch(1, "w")).unwrap_err()),
        (409, "revision_conflict")
    );
    for n in 0..198 {
        f.core
            .create_workflow(&wf(&format!("w{n}"), "y", vec![], vec![]))
            .unwrap();
    }
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("over", "y", vec![], vec![]))
                .unwrap_err()
        ),
        (409, "library_limit")
    );
    assert_eq!(f.core.library_summary().unwrap().workflows, 200);
    for n in 0..50 {
        f.core
            .create_env_set(&EnvSetDraft {
                name: format!("s{n}"),
                description: String::new(),
                keys: vec![],
            })
            .unwrap();
    }
    assert_eq!(
        code(
            &f.core
                .create_env_set(&EnvSetDraft {
                    name: "over".into(),
                    description: String::new(),
                    keys: vec![]
                })
                .unwrap_err()
        ),
        (409, "library_limit")
    );
    let sets = f.core.list_env_sets().unwrap();
    let ids: Vec<String> = sets.iter().take(5).map(|s| s.id.clone()).collect();
    assert_eq!(
        code(
            &f.core
                .create_workflow(&wf("sets", "y", vec![], ids))
                .unwrap_err()
        ),
        (400, "invalid_input")
    );
    let limits = serde_json::to_value(f.core.library_summary().unwrap().limits).unwrap();
    assert_eq!(limits["import_bytes"], 2_097_152);
    assert_eq!(limits["env_value_bytes"], 8192);
}

#[test]
fn deleting_a_set_removes_it_from_the_workflows_that_listed_it() {
    let f = fixture();
    let set = f
        .core
        .create_env_set(&EnvSetDraft {
            name: "S".into(),
            description: String::new(),
            keys: vec![],
        })
        .unwrap();
    let w = f
        .core
        .create_workflow(&wf("W", "y", vec![], vec![set.id.clone()]))
        .unwrap();
    f.core.delete_env_set(&set.id).unwrap();
    assert!(f.core.get_workflow(&w.id).unwrap().env_set_ids.is_empty());
}
