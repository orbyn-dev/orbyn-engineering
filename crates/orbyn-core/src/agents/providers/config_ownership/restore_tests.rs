use super::*;

use crate::testing::TempDir;
use orbyn_contracts::{ConfigEdit, ProviderConfigPreviewRequest};

fn edit(key: &str, value: Option<&str>) -> ConfigEdit {
    ConfigEdit {
        key: key.to_owned(),
        value: value.map(str::to_owned),
    }
}

fn codex_plan(dir: &TempDir) -> ProfilePlan {
    ProfilePlan {
        engine: "codex".into(),
        connection: None,
        kind: AdapterKind::CodexToml,
        path: dir.path().join("config.toml"),
        orbyn_defaults: BTreeMap::new(),
        managed_policy: None,
        admin: None,
        shared: false,
        shared_warning: None,
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("orbyn-data"),
    }
}

fn claude_plan(dir: &TempDir) -> ProfilePlan {
    ProfilePlan {
        engine: "claude".into(),
        connection: None,
        kind: AdapterKind::ClaudeJson,
        path: dir.path().join("settings.json"),
        orbyn_defaults: BTreeMap::new(),
        managed_policy: Some(dir.path().join("managed-settings.json")),
        admin: None,
        shared: false,
        shared_warning: None,
        forced_read_only: None,
        scope_note: None,
        data_dir: dir.path().join("orbyn-data"),
    }
}

fn view(plan: &ProfilePlan) -> ProviderConfigView {
    plan.preview(&ProviderConfigPreviewRequest {
        edits: Vec::new(),
        reset: false,
        mcp_edits: Vec::new(),
    })
    .unwrap()
    .config
}

fn generation(plan: &ProfilePlan) -> String {
    view(plan).generation.expect("supported generation")
}

fn refused(error: CoreError) -> (u16, &'static str) {
    match error {
        CoreError::Refused { status, code, .. } => (status, code),
        other => panic!("expected a refused error, got {other:?}"),
    }
}

fn snapshot_file(plan: &ProfilePlan) -> std::path::PathBuf {
    super::snapshot::snapshot_file(plan)
}

fn rewrite_snapshot(plan: &ProfilePlan, change: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    let path = snapshot_file(plan);
    let mut value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    change(value.as_object_mut().unwrap());
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
}

const CODEX_FILE: &str = "# Codex profile, kept by hand.\n\
model = \"gpt-6-astra\" # base model\n\
profile = \"work\"\n\
custom_setting = true\n\n[profiles.work]\n# work profile\nmodel = \"gpt-6-mini\"\n";

const CLAUDE_FILE: &str = "{\n  \"model\": \"claude-sonnet-4\",\n  \"env\": { \"KEEP_ME\": \"1\" },\n  \"unknown\": true\n}\n";

#[test]
fn a_write_keeps_a_private_previous_snapshot_and_restore_brings_the_old_file_back() {
    let dir = TempDir::new();
    let plan = codex_plan(&dir);
    std::fs::write(&plan.path, CODEX_FILE).unwrap();
    let before = std::fs::read(&plan.path).unwrap();
    let gen0 = generation(&plan);
    assert!(view(&plan).previous.is_none(), "nothing was replaced yet");

    let written = plan
        .write(&[edit("model", Some("gpt-6-new"))], false, &gen0)
        .unwrap();
    let gen1 = written.config.generation.clone().unwrap();
    assert_ne!(gen1, gen0, "a write changes the file generation");
    let previous = written
        .config
        .previous
        .clone()
        .expect("a prior version is kept");
    assert_eq!(
        previous.generation, gen1,
        "restorable from the current generation"
    );
    assert_eq!(
        previous.sha256,
        crate::util::sha256_hex(&before),
        "the hash names the prior bytes"
    );
    assert!(
        previous.written_at.ends_with('Z'),
        "{}",
        previous.written_at
    );
    assert_eq!(written.prior_generation.as_deref(), Some(gen0.as_str()));

    // The snapshot lives under Orbyn's private data folder, owner-only on unix.
    let file = snapshot_file(&plan);
    assert!(file.is_file(), "{}", file.display());
    assert!(file.starts_with(dir.path().join("orbyn-data").join("provider-profiles")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(file.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }

    // Reads show metadata only; the prior bytes never come back through the view.
    let shown = view(&plan);
    assert_eq!(
        shown.previous.as_ref().map(|p| p.sha256.clone()),
        Some(previous.sha256.clone())
    );
    let text = serde_json::to_string(&shown).unwrap();
    assert!(
        !text.contains("kept by hand"),
        "comments stay private: {text}"
    );
    assert!(
        !text.contains("custom_setting"),
        "unknown fields stay private: {text}"
    );
    assert!(
        !text.contains("work profile"),
        "prior bytes stay private: {text}"
    );

    let restored = plan.restore(&gen1).unwrap();
    assert_eq!(
        std::fs::read(&plan.path).unwrap(),
        before,
        "the exact prior file, comments and unknown fields included"
    );
    assert_eq!(restored.prior_generation.as_deref(), Some(gen1.as_str()));
    assert_eq!(
        restored.config.generation.as_deref(),
        Some(gen0.as_str()),
        "restoring changes the generation back to the restored content"
    );
    assert!(
        restored.config.previous.is_none(),
        "the snapshot is consumed"
    );
    assert!(
        !file.exists(),
        "the kept version is removed after a restore"
    );
    let changed = restored
        .changes
        .iter()
        .find(|change| change.key == "model")
        .expect("the restored model is reported")
        .clone();
    assert_eq!(changed.before.as_deref(), Some("gpt-6-new"));
    assert_eq!(changed.after.as_deref(), Some("gpt-6-mini"));

    // Nothing is left to restore again.
    let (status, code) = refused(plan.restore(&gen0).unwrap_err());
    assert_eq!((status, code), (404, "no_previous_version"));
}

#[test]
fn a_stale_generation_is_refused_and_an_external_change_drops_the_snapshot() {
    let dir = TempDir::new();
    let plan = codex_plan(&dir);
    std::fs::write(&plan.path, CODEX_FILE).unwrap();
    let gen0 = generation(&plan);
    plan.write(&[edit("model", Some("gpt-6-new"))], false, &gen0)
        .unwrap();
    let current = generation(&plan);
    let after_write = std::fs::read(&plan.path).unwrap();

    // The file changed since the caller's generation: conflict, nothing restored or lost.
    let (status, code) = refused(plan.restore(&gen0).unwrap_err());
    assert_eq!((status, code), (409, "config_conflict"));
    assert_eq!(std::fs::read(&plan.path).unwrap(), after_write);
    assert!(
        snapshot_file(&plan).is_file(),
        "a stale request leaves the snapshot"
    );

    // An edit outside Orbyn makes the kept version outdated; reads no longer offer it, and
    // a restore at the new generation says there is none.
    let mut edited = String::from_utf8(after_write.clone()).unwrap();
    edited.push_str("# edited outside Orbyn\n");
    std::fs::write(&plan.path, edited).unwrap();
    assert!(view(&plan).previous.is_none());
    let current_now = generation(&plan);
    assert_ne!(current_now, current);
    let (status, code) = refused(plan.restore(&current_now).unwrap_err());
    assert_eq!((status, code), (404, "no_previous_version"));
    assert!(!snapshot_file(&plan).exists());
}

#[test]
fn a_previous_version_expires_after_the_retention_window() {
    let dir = TempDir::new();
    let plan = codex_plan(&dir);
    std::fs::write(&plan.path, CODEX_FILE).unwrap();
    let gen0 = generation(&plan);
    plan.write(&[edit("model", Some("gpt-6-new"))], false, &gen0)
        .unwrap();
    let current = generation(&plan);

    // Six days old stays restorable.
    let six_days = crate::util::format_unix(
        time::OffsetDateTime::now_utc().unix_timestamp() - 6 * 24 * 60 * 60,
    );
    rewrite_snapshot(&plan, |snapshot| {
        snapshot.insert("written_at".into(), Value::String(six_days));
    });
    assert!(view(&plan).previous.is_some());

    // Eight days old has expired: hidden from reads and refused on restore, then pruned.
    let eight_days = crate::util::format_unix(
        time::OffsetDateTime::now_utc().unix_timestamp() - 8 * 24 * 60 * 60,
    );
    rewrite_snapshot(&plan, |snapshot| {
        snapshot.insert("written_at".into(), Value::String(eight_days));
    });
    assert!(
        view(&plan).previous.is_none(),
        "an expired version is not offered"
    );
    assert!(
        !snapshot_file(&plan).exists(),
        "the expired snapshot is pruned"
    );
    let (status, code) = refused(plan.restore(&current).unwrap_err());
    assert_eq!((status, code), (404, "no_previous_version"));
}

#[test]
fn a_new_profile_has_no_previous_version_and_a_failed_write_keeps_the_last_good_one() {
    let dir = TempDir::new();
    let plan = codex_plan(&dir);
    let gen_absent = generation(&plan);
    let created = plan
        .write(&[edit("model", Some("gpt-6-first"))], false, &gen_absent)
        .unwrap();
    assert!(created.config.exists);
    assert!(
        created.config.previous.is_none(),
        "nothing existed before the first write"
    );
    let gen1 = created.config.generation.clone().unwrap();
    let (status, code) = refused(plan.restore(&gen1).unwrap_err());
    assert_eq!((status, code), (404, "no_previous_version"));

    // A successful write now keeps the prior version; a refused or invalid later write leaves it.
    let first_bytes = std::fs::read(&plan.path).unwrap();
    let second = plan
        .write(&[edit("model", Some("gpt-6-second"))], false, &gen1)
        .unwrap();
    let prior = second.config.previous.clone().expect("prior version kept");
    assert_eq!(prior.sha256, crate::util::sha256_hex(&first_bytes));
    let (status, code) = refused(
        plan.write(&[edit("model", Some("gpt-6-third"))], false, &gen1)
            .unwrap_err(),
    );
    assert_eq!((status, code), (409, "config_conflict"));
    assert!(
        plan.write(
            &[edit("model", Some("bad\nvalue"))],
            false,
            &prior.generation
        )
        .is_err()
    );
    assert_eq!(
        view(&plan).previous.as_ref().map(|p| p.sha256.clone()),
        Some(prior.sha256),
        "a refused write does not replace the kept prior version"
    );
}

#[test]
fn a_restore_respects_a_managed_policy_that_changed_since_the_snapshot() {
    let dir = TempDir::new();
    let plan = claude_plan(&dir);
    std::fs::write(&plan.path, CLAUDE_FILE).unwrap();
    let gen0 = generation(&plan);
    plan.write(&[edit("model", Some("claude-opus-4"))], false, &gen0)
        .unwrap();
    let current = generation(&plan);
    let current_bytes = std::fs::read(&plan.path).unwrap();

    // A managed policy now locks the model, so restoring the old value is refused.
    std::fs::write(
        plan.managed_policy.as_ref().unwrap(),
        r#"{"model": "claude-locked"}"#,
    )
    .unwrap();
    let (status, code) = refused(plan.restore(&current).unwrap_err());
    assert_eq!((status, code), (409, "config_locked"));
    assert_eq!(std::fs::read(&plan.path).unwrap(), current_bytes);
    assert!(snapshot_file(&plan).is_file());

    // An unreadable policy makes locks unknown, so a restore is refused rather than guessed.
    std::fs::write(plan.managed_policy.as_ref().unwrap(), "{not json").unwrap();
    let (status, code) = refused(plan.restore(&current).unwrap_err());
    assert_eq!((status, code), (409, "config_locks_unknown"));
    assert_eq!(std::fs::read(&plan.path).unwrap(), current_bytes);

    // Without the lock the restore succeeds and keeps the unknown fields.
    std::fs::remove_file(plan.managed_policy.as_ref().unwrap()).unwrap();
    let restored = plan.restore(&current).unwrap();
    assert_eq!(std::fs::read(&plan.path).unwrap(), CLAUDE_FILE.as_bytes());
    assert!(restored.config.previous.is_none());
}

#[test]
fn an_unreadable_or_tampered_snapshot_is_refused_and_removed() {
    let dir = TempDir::new();
    let plan = codex_plan(&dir);
    std::fs::write(&plan.path, CODEX_FILE).unwrap();
    let gen0 = generation(&plan);
    let write = |plan: &ProfilePlan, model: &str, expected: &str| {
        plan.write(&[edit("model", Some(model))], false, expected)
            .unwrap()
    };
    let _ = write(&plan, "gpt-6-a", &gen0);
    let current = generation(&plan);
    let current_bytes = std::fs::read(&plan.path).unwrap();

    // Tampered bytes no longer match the stored hash.
    rewrite_snapshot(&plan, |snapshot| {
        snapshot.insert(
            "bytes".into(),
            Value::String("model = \"tampered\"\n".into()),
        );
    });
    let (status, code) = refused(plan.restore(&current).unwrap_err());
    assert_eq!((status, code), (422, "previous_unreadable"));
    assert_eq!(std::fs::read(&plan.path).unwrap(), current_bytes);
    assert!(!snapshot_file(&plan).exists());

    // A corrupt store file is reported the same way and removed.
    let _ = write(&plan, "gpt-6-b", &current);
    let current = generation(&plan);
    std::fs::write(snapshot_file(&plan), "{not json").unwrap();
    let (status, code) = refused(plan.restore(&current).unwrap_err());
    assert_eq!((status, code), (422, "previous_unreadable"));
    assert!(!snapshot_file(&plan).exists());

    // An over-large store file is never read into memory as a snapshot.
    let _ = write(&plan, "gpt-6-c", &current);
    let current = generation(&plan);
    std::fs::write(snapshot_file(&plan), vec![b'x'; 2 * 1024 * 1024]).unwrap();
    let (status, code) = refused(plan.restore(&current).unwrap_err());
    assert_eq!((status, code), (422, "previous_unreadable"));
    assert!(!snapshot_file(&plan).exists());

    // A store entry that is a symbolic link is unreadable too, and is removed rather than
    // followed.
    #[cfg(unix)]
    {
        let _ = write(&plan, "gpt-6-d", &current);
        let current = generation(&plan);
        let target = dir.path().join("elsewhere.json");
        std::fs::write(&target, "{}").unwrap();
        let file = snapshot_file(&plan);
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&target, &file).unwrap();
        let (status, code) = refused(plan.restore(&current).unwrap_err());
        assert_eq!((status, code), (422, "previous_unreadable"));
        assert!(!file.exists(), "the link itself is removed, never followed");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{}");
    }
}

#[test]
fn a_symlink_profile_and_an_oversized_profile_are_refused_for_restore() {
    let dir = TempDir::new();
    let plan = codex_plan(&dir);

    // A profile too large for Orbyn is never snapshotted or restored.
    std::fs::write(&plan.path, vec![b'x'; 1024 * 1024 + 1]).unwrap();
    let error = plan.restore("sha256:whatever").unwrap_err();
    match error {
        CoreError::Unsupported(reason) => assert!(reason.contains("too large"), "{reason}"),
        other => panic!("expected unsupported, got {other:?}"),
    }
    assert!(
        !plan.data_dir.exists(),
        "nothing is kept for an unreadable profile"
    );

    #[cfg(unix)]
    {
        let dir = TempDir::new();
        let plan = codex_plan(&dir);
        let real = dir.path().join("real.toml");
        std::fs::write(&real, CODEX_FILE).unwrap();
        std::os::unix::fs::symlink(&real, &plan.path).unwrap();
        let error = plan.restore("sha256:whatever").unwrap_err();
        match error {
            CoreError::Unsupported(reason) => {
                assert!(reason.contains("symbolic link"), "{reason}")
            }
            other => panic!("expected unsupported, got {other:?}"),
        }
        assert_eq!(std::fs::read(&real).unwrap(), CODEX_FILE.as_bytes());
        assert!(!snapshot_file(&plan).exists());
    }
}
