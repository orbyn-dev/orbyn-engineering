//! Unit tests for the 100% local encrypted Vault (#4638).

use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_contracts::{
    ProfileGrant, RunWorkflow, VaultCreateItemInput as Create, VaultItemCategory as Cat,
    VaultStorageBackend as Backend, VaultUpdateItemInput as Update,
};
use serde_json::json;

use super::backend::{Failure, MemoryBackend};
use super::vault::{
    KeychainOrFileKeyProvider, MemoryVaultKeyProvider, VAULT_DEV_SERVICE, VaultKeyProvider,
    VaultService, decrypt_secret, encrypt_secret, format_masked_preview,
};
use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::host::terminal::PtyOutputState;
use crate::redaction::Surface;
use crate::store::{NewProject, NewThread, Store};

fn tmp(label: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("orbyn-v-{label}-{}", crate::util::new_id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn mk(name: &str, cat: Cat, val: &str, env: Option<&str>, proj: Option<&str>) -> Create {
    Create {
        name: name.into(),
        category: cat,
        secret_value: val.into(),
        env_var_name: env.map(str::to_owned),
        username_or_hint: None,
        url_or_scope: None,
        project_id: proj.map(str::to_owned),
    }
}

#[test]
fn aead_roundtrip_wrong_key_and_tamper_rejection() {
    let (k, bad_k, sec) = (
        [0x42u8; 32],
        [0x99u8; 32],
        "sk-live-orbyn-super-secret-4k9a",
    );
    let (ct, n) = encrypt_secret(&k, "i1", Cat::EnvSecret, sec).unwrap();
    assert_eq!(n.len(), 24);
    assert_eq!(
        decrypt_secret(&k, "i1", Cat::EnvSecret, &n, &ct)
            .unwrap()
            .as_str(),
        sec
    );
    let (mut ct2, mut n2) = (ct.clone(), n.clone());
    ct2[0] ^= 1;
    n2[0] ^= 1;
    for bad in [
        decrypt_secret(&bad_k, "i1", Cat::EnvSecret, &n, &ct),
        decrypt_secret(&k, "i1", Cat::EnvSecret, &n, &ct2),
        decrypt_secret(&k, "i1", Cat::EnvSecret, &n2, &ct),
        decrypt_secret(&k, "i2", Cat::EnvSecret, &n, &ct),
        decrypt_secret(&k, "i1", Cat::ApiToken, &n, &ct),
    ] {
        assert!(bad.is_err());
    }
    assert_eq!(format_masked_preview("short"), "••••");
    assert_eq!(format_masked_preview("sk-test-4k9a"), "••••4k9a");
}

#[test]
fn migration_161_and_keyfile_fallback_and_blocked_fail_closed() {
    let dir = tmp("mig");
    let db = dir.join("orbyn.sqlite3");
    {
        let c = rusqlite::Connection::open(&db).unwrap();
        let ddl = "CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)";
        c.execute(ddl, []).unwrap();
        for (v, sql) in crate::store::MIGRATIONS.iter().filter(|(v, _)| *v <= 160) {
            c.execute_batch(sql).unwrap();
            let ins = "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, '2026-01-01T00:00:00Z')";
            c.execute(ins, rusqlite::params![v]).unwrap();
        }
    }
    let store = Arc::new(Store::open(&db, "e").unwrap());
    let kf = dir.join(".vault-master.key");
    let bad = Arc::new(MemoryBackend::default());
    bad.fail_with(Some(Failure::Unusable));
    let kp = |b, p| KeychainOrFileKeyProvider::new(b, VAULT_DEV_SERVICE, p);
    let (k1, b1) = kp(bad.clone(), kf.clone())
        .load_or_create_master_key()
        .unwrap();
    assert_eq!(b1, Backend::LocalKeyfile);
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&kf).unwrap().permissions())
            & 0o777,
        0o600
    );
    let (k2, b2) = kp(bad, kf).load_or_create_master_key().unwrap();
    assert_eq!((b2, *k1), (Backend::LocalKeyfile, *k2));

    let blk = Arc::new(MemoryBackend::default());
    blk.fail_with(Some(Failure::Blocked));
    assert!(
        kp(blk, dir.join(".no.key"))
            .load_or_create_master_key()
            .is_err()
            && !dir.join(".no.key").exists()
    );
    let denied = Arc::new(MemoryBackend::default());
    denied.fail_with(Some(Failure::AccessDenied));
    let denied_kp = kp(denied, dir.join(".no_denied.key"));
    let denied_err = denied_kp.load_or_create_master_key().unwrap_err();
    assert_eq!(denied_err.code(), "keychain_access_denied");
    assert_eq!(denied_err.status(), 409);
    assert!(!dir.join(".no_denied.key").exists());
    assert_eq!(denied_kp.backend_kind(), Backend::Keychain);
    let oth = Arc::new(MemoryBackend::default());
    oth.fail_with(Some(Failure::Other));
    assert_eq!(
        kp(oth, dir.join(".no2.key")).backend_kind(),
        Backend::Keychain
    );

    let sec = "sk-proj-test-secret-4k9a";
    let vault = VaultService::new(store.clone(), Arc::new(MemoryVaultKeyProvider::new()));
    let row = vault
        .create(
            "person",
            &mk("OpenAI", Cat::EnvSecret, sec, Some("OPENAI_API_KEY"), None),
        )
        .unwrap();
    assert_eq!(row.masked_preview, "••••4k9a");
    assert!(
        !store
            .get_vault_item(&row.id)
            .unwrap()
            .ciphertext
            .windows(sec.len())
            .any(|w| w == sec.as_bytes())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn vault_list_reveal_redaction_and_untrusted_workflow_grant_gate() {
    let (dir, url) = (tmp("core"), "http://127.0.0.1:0".to_owned());
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let core = Core::open(CoreConfig::new(dir.join("data"), url)).unwrap();
    let v = core.vault();
    let (s1, s2, s3) = (
        "orbyn_vault_global_secret_8m2p",
        "orbyn_vault_project_override_9x3z",
        "hunter2_vault_login_7q1w",
    );
    let add = |n, c, s, e, p| v.create("person", &mk(n, c, s, e, p)).unwrap();
    let i1 = add("GH", Cat::ApiToken, s1, Some("GITHUB_TOKEN"), None);
    let i2 = add("Ov", Cat::EnvSecret, s2, Some("GITHUB_TOKEN"), Some("p1"));
    add("st", Cat::Login, s3, None, None);

    let json = serde_json::to_string(&v.list(None, None).unwrap()).unwrap();
    assert!([s1, s2, s3].iter().all(|s| !json.contains(s)) && json.contains("••••8m2p"));
    assert_eq!(v.reveal("person", &i1.id).unwrap().secret_value, s1);
    assert_eq!(v.resolve_runtime_env(None).unwrap()[0].expose(), s1);
    assert_eq!(v.resolve_runtime_env(Some("p1")).unwrap()[0].expose(), s2);
    let r = v.resolve_vault_reference("vault://GITHUB_TOKEN", Some("p1"));
    assert_eq!(r.unwrap().as_deref().map(String::as_str), Some(s2));

    let sample = format!("a={s1} b={s2} c={s3}");
    for out in [
        core.redactor(Surface::Terminal, None)
            .unwrap()
            .dotted(&sample),
        core.redactor(Surface::Agents, Some("p1"))
            .unwrap()
            .labelled(&sample),
        core.display_redactor().unwrap().labelled(&sample),
        core.export_redactor().unwrap().labelled(&sample),
    ] {
        assert!([s1, s2, s3].iter().all(|s| !out.contains(s)));
    }

    // Untrusted workflow WITHOUT ProfileGrant::EnvValues must NOT receive Vault secrets.
    let wpath = work.to_string_lossy().into_owned();
    let p = core
        .store
        .add_project(NewProject {
            path: &wpath,
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&p.id, "user").unwrap();
    let t = core
        .store
        .create_thread(NewThread {
            project_id: p.id.clone(),
            title: "t".into(),
            engine: "claude".into(),
            model: None,
            cwd: wpath,
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let doc = json!({"format": "orbyn-library", "version": 1, "exported_at": "x", "workflows": [{"name": "Imp", "command": "echo ok"}]});
    core.import_library(doc.to_string().as_bytes())
        .await
        .unwrap();
    let wid = core.list_workflows().unwrap().remove(0).id;
    let run = |ack_grants| RunWorkflow {
        thread_id: Some(t.id.clone()),
        project_id: None,
        values: BTreeMap::new(),
        env_set_ids: None,
        ack_grants,
    };
    let err = core
        .run_workflow(&wid, &run(vec![ProfileGrant::UntrustedSource]))
        .await
        .unwrap_err();
    let CoreError::Refused {
        status: 409,
        code: "confirm_required",
        detail,
        ..
    } = &err
    else {
        panic!("{err:?}")
    };
    assert_eq!(detail["grants"], json!(["untrusted_source", "env_values"]));
    assert_eq!(detail["vault_keys"], json!(["GITHUB_TOKEN"]));
    assert!(!detail.to_string().contains(s1) && core.terminals.list(&t.id).is_empty());
    let both = vec![ProfileGrant::UntrustedSource, ProfileGrant::EnvValues];
    let workflow = core.run_workflow(&wid, &run(both)).await.unwrap();
    // Keep the session alive until ConPTY releases the child and drains its output.
    let session = core.terminals.named(&t.id, &workflow.terminal_id).unwrap();
    let mut exit = session.exited();
    let mut output = session.output_state();
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while exit.borrow().is_none() {
            exit.changed().await.unwrap();
        }
        while *output.borrow() == PtyOutputState::Reading {
            output.changed().await.unwrap();
        }
    })
    .await
    .expect("workflow must exit and drain before vault teardown");
    assert_eq!(session.exit_code(), Some(0));
    assert_eq!(*output.borrow(), PtyOutputState::Ended);
    let row = core
        .store
        .list_audit(None, 50)
        .unwrap()
        .into_iter()
        .find(|r| r.action == "library.run")
        .unwrap();
    assert_eq!(row.detail["vault_keys"], json!(["GITHUB_TOKEN"]));
    assert!(!row.detail.to_string().contains(s1));

    let mut patch = Update::default();
    patch.category = Some(Cat::ApiToken);
    assert_eq!(
        v.update("person", &i2.id, &patch).unwrap().category,
        Cat::ApiToken
    );
    assert_eq!(v.reveal("person", &i2.id).unwrap().secret_value, s2);
    assert!(v.delete("person", &i1.id).unwrap());
    assert_eq!(core.display_redactor().unwrap().labelled(s1), s1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reset_app_data_clears_cached_vault_master_key_so_post_reset_items_survive_restart() {
    let dir = tmp("reset");
    let kf = dir.join(".vault-master.key");
    let bad = Arc::new(MemoryBackend::default());
    bad.fail_with(Some(Failure::Unusable));
    let p = Arc::new(KeychainOrFileKeyProvider::new(
        bad.clone(),
        VAULT_DEV_SERVICE,
        kf.clone(),
    ));
    let cfg = CoreConfig::new(dir.clone(), "http://127.0.0.1:0".into());
    let core = Core::open(cfg).unwrap().with_vault_key_provider(p);

    let pre = mk("Before", Cat::ApiToken, "sk-before-reset-1111", None, None);
    core.vault().create("person", &pre).unwrap();
    assert!(kf.exists());
    core.reset_app_data().await.unwrap();
    assert!(!kf.exists() && core.vault().list(None, None).unwrap().items.is_empty());

    let post_sec = "sk-after-reset-live-key-2222";
    let post = core
        .vault()
        .create("person", &mk("After", Cat::ApiToken, post_sec, None, None))
        .unwrap();
    assert!(kf.exists());
    let p2 = Arc::new(KeychainOrFileKeyProvider::new(bad, VAULT_DEV_SERVICE, kf));
    let restarted = VaultService::new(core.store.clone(), p2);
    assert_eq!(
        restarted.reveal("person", &post.id).unwrap().secret_value,
        post_sec
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn env_name_distinguishes_malformed_and_reserved_errors() {
    let check = |err: CoreError, want: &str| {
        assert!(
            matches!(&err, CoreError::Invalid(m) if m == want),
            "{err:?}"
        );
    };
    let bad = "env_var_name: use an uppercase POSIX identifier.";
    let res = "env_var_name: that variable name or prefix is reserved.";
    check(super::vault::env_name(Some("bad key")).unwrap_err(), bad);
    check(
        super::vault::env_name(Some("ORBYN_TEST_KEY")).unwrap_err(),
        res,
    );
    assert_eq!(
        super::vault::env_name(Some("MY_API_KEY"))
            .unwrap()
            .as_deref(),
        Some("MY_API_KEY")
    );

    let dir = crate::testing::TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "e").unwrap());
    let vault = VaultService::new(store, Arc::new(MemoryVaultKeyProvider::new()));
    let mk = |env: &str| Create {
        name: "Test Key".into(),
        category: Cat::EnvSecret,
        secret_value: "sk-live-secret-1234".into(),
        env_var_name: Some(env.into()),
        username_or_hint: None,
        url_or_scope: None,
        project_id: None,
    };
    check(vault.create("person", &mk("bad key")).unwrap_err(), bad);
    check(
        vault.create("person", &mk("ORBYN_TEST_KEY")).unwrap_err(),
        res,
    );
    vault.create("person", &mk("MY_KEY")).unwrap();
    let r = |v| vault.resolve_env_value(v, None);
    assert_eq!(r("plain").unwrap().as_str(), "plain");
    assert_eq!(r("vault://MY_KEY").unwrap().as_str(), "sk-live-secret-1234");
    assert!(matches!(r("vault://MISSING"), Err(CoreError::Invalid(_))));
    let bad = r("vault://sk-secret-leak bad").unwrap_err();
    assert!(matches!(&bad, CoreError::Invalid(m) if !m.contains("sk-secret-leak")));
}
