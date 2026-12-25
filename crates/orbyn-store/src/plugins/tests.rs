//! Migration 141, plugin state persistence, computer app grants, audit action queries, and health checks.

use orbyn_contracts::{
    AppConsentDecision, ComputerMode, ComputerUseConfig, PolicyEffect,
    UpsertAppConsentGrantRequest, VoiceConfig, VoiceEngineKind,
};
use serde_json::json;

use crate::error::CoreError;
use crate::migrations::MIGRATIONS;
use crate::testing::TempDir;
use crate::tests::fixture;
use crate::{AuditRecord, NewProject, NewThread, Store};

#[test]
fn migration_142_to_148_upgrade_from_133_preserving_existing_rows_and_passes_health_check() {
    let dir = TempDir::new();
    let path = dir.path().join("upgrade-141.sqlite3");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .unwrap();
    for (version, sql) in MIGRATIONS.iter().filter(|(version, _)| *version <= 133) {
        conn.execute_batch(sql).unwrap();
        conn.execute(
            "INSERT INTO schema_migrations VALUES (?1, 'fixture')",
            [version],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO projects (id, path, name, is_git, trusted, created_at)
         VALUES ('proj-1', '/repo', 'repo', 1, 1, '2026-01-01T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO threads (id, project_id, title, engine, cwd, created_at, updated_at)
         VALUES ('thread-1', 'proj-1', 'Existing thread', 'fake', '/repo', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('keep-me', 'still-here')",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&path, "epoch-141").unwrap();
    let upgrade = store
        .upgrade()
        .expect("expected upgrade from 133 to the latest schema");
    assert_eq!(upgrade.from, 133);
    assert_eq!(upgrade.to, MIGRATIONS.last().unwrap().0);
    store.quick_health_check().unwrap();

    assert_eq!(store.project("proj-1").unwrap().name, "repo");
    assert_eq!(store.thread("thread-1").unwrap().title, "Existing thread");
    assert_eq!(
        store.setting("keep-me").unwrap().as_deref(),
        Some("still-here")
    );
    assert!(store.list_plugin_states().unwrap().is_empty());
    assert!(store.list_computer_app_grants().unwrap().is_empty());
}

#[test]
fn plugin_states_crud_and_typed_configs_stay_decoupled() {
    let f = fixture();

    f.store.quick_health_check().unwrap();
    assert!(matches!(
        f.store.upsert_plugin_state("   ", true, &json!({})),
        Err(CoreError::Invalid(_))
    ));

    let default_computer = f.store.computer_use_config().unwrap();
    assert!(!default_computer.enabled);
    assert_eq!(default_computer.mode, ComputerMode::Off);
    assert!(default_computer.pointer_pause);
    assert!(default_computer.double_esc_abort);

    let default_voice = f.store.voice_config().unwrap();
    assert!(!default_voice.enabled);
    assert_eq!(default_voice.engine, VoiceEngineKind::BuiltinSherpa);
    assert_eq!(default_voice.hotkey, "Option+Shift+Space");
    assert!(default_voice.floating_pill);
    assert!(!default_voice.tts_replies);
    assert!(!default_voice.include_active_window_default);
    assert_eq!(
        default_voice.mode,
        orbyn_contracts::VoiceInputMode::Dictation
    );
    assert_eq!(
        default_voice.live_provider,
        orbyn_contracts::LiveTalkerProvider::LocalHybrid
    );

    // Enabling Computer Use with mode=Off normalizes to GuideOnly and leaves Voice untouched.
    let saved_computer = f
        .store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Off,
            pointer_pause: false,
            double_esc_abort: true,
        })
        .unwrap();
    assert!(saved_computer.enabled);
    assert_eq!(saved_computer.mode, ComputerMode::GuideOnly);
    assert_eq!(f.store.computer_use_config().unwrap(), saved_computer);
    assert_eq!(f.store.voice_config().unwrap(), default_voice);
    assert!(
        f.store
            .get_plugin_state("streaming_voice")
            .unwrap()
            .is_none()
    );

    // Saving Voice leaves Computer Use untouched.
    let saved_voice = f
        .store
        .save_voice_config(&VoiceConfig {
            enabled: false,
            engine: VoiceEngineKind::OsNative,
            hotkey: "Control+Space".into(),
            floating_pill: false,
            tts_replies: true,
            include_active_window_default: true,
            mode: orbyn_contracts::VoiceInputMode::PushToTalk,
            live_provider: orbyn_contracts::LiveTalkerProvider::GeminiLive,
            tts_rate: Some(1.2),
            locale: Some("en-US".into()),
            voice_name: Some("Puck".into()),
            turn_end_silence_ms: Some(550),
            ..VoiceConfig::default()
        })
        .unwrap();
    assert_eq!(f.store.voice_config().unwrap(), saved_voice);
    assert_eq!(f.store.computer_use_config().unwrap(), saved_computer);

    // Disabling Computer Use forces mode to Off even if Controlled was passed.
    let disabled_computer = f
        .store
        .save_computer_use_config(&ComputerUseConfig {
            enabled: false,
            mode: ComputerMode::Controlled,
            pointer_pause: true,
            double_esc_abort: false,
        })
        .unwrap();
    assert!(!disabled_computer.enabled);
    assert_eq!(disabled_computer.mode, ComputerMode::Off);

    // Direct upsert with disabled row still forces mode=Off and fills missing fields from defaults.
    f.store
        .upsert_plugin_state("computer_use", false, &json!({ "mode": "controlled" }))
        .unwrap();
    let from_partial = f.store.computer_use_config().unwrap();
    assert!(!from_partial.enabled);
    assert_eq!(from_partial.mode, ComputerMode::Off);
    assert!(from_partial.pointer_pause);
    assert!(from_partial.double_esc_abort);

    // Extra plugin row appears ordered by plugin_id.
    f.store
        .upsert_plugin_state("alpha_plugin", true, &json!({ "k": 1 }))
        .unwrap();
    let states = f.store.list_plugin_states().unwrap();
    let ids: Vec<&str> = states.iter().map(|s| s.plugin_id.as_str()).collect();
    assert_eq!(ids, vec!["alpha_plugin", "computer_use", "streaming_voice"]);
}

#[test]
fn computer_app_grants_crud_validation_lookup_consume_and_audit() {
    let f = fixture();

    // Validation rejects empty trimmed required fields and bad icon_data_url.
    for bad in [
        UpsertAppConsentGrantRequest {
            app_id: "   ".into(),
            bundle_or_aumid: "com.example.App".into(),
            display_name: "App".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        },
        UpsertAppConsentGrantRequest {
            app_id: "app-1".into(),
            bundle_or_aumid: "".into(),
            display_name: "App".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        },
        UpsertAppConsentGrantRequest {
            app_id: "app-1".into(),
            bundle_or_aumid: "com.example.App".into(),
            display_name: " \t ".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        },
        UpsertAppConsentGrantRequest {
            app_id: "app-1".into(),
            bundle_or_aumid: "com.example.App".into(),
            display_name: "App".into(),
            icon_data_url: Some("https://example.com/icon.png".into()),
            decision: AppConsentDecision::AlwaysAllow,
        },
        UpsertAppConsentGrantRequest {
            app_id: "app-1".into(),
            bundle_or_aumid: "com.example.App".into(),
            display_name: "App".into(),
            icon_data_url: Some(format!("data:image/png;base64,{}", "a".repeat(32_800))),
            decision: AppConsentDecision::AlwaysAllow,
        },
    ] {
        assert!(matches!(
            f.store.upsert_computer_app_grant(&bad),
            Err(CoreError::Invalid(_))
        ));
    }

    let safari = f
        .store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: " safari ".into(),
            bundle_or_aumid: " com.apple.Safari ".into(),
            display_name: " Safari ".into(),
            icon_data_url: Some("data:image/png;base64,AAAA".into()),
            decision: AppConsentDecision::AllowOnce,
        })
        .unwrap();
    assert_eq!(safari.app_id, "safari");
    assert_eq!(safari.bundle_or_aumid, "com.apple.Safari");
    assert_eq!(safari.display_name, "Safari");
    assert_eq!(safari.decision, AppConsentDecision::AllowOnce);

    let notes = f
        .store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "notes".into(),
            bundle_or_aumid: "com.apple.Notes".into(),
            display_name: "notes".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        })
        .unwrap();

    // Ordered by display_name COLLATE NOCASE ASC, app_id ASC.
    let listed = f.store.list_computer_app_grants().unwrap();
    assert_eq!(listed, vec![notes.clone(), safari.clone()]);

    assert_eq!(
        f.store.get_computer_app_grant("safari").unwrap(),
        Some(safari.clone())
    );
    assert_eq!(
        f.store.find_computer_app_grant("safari").unwrap(),
        Some(safari.clone())
    );
    assert_eq!(
        f.store.find_computer_app_grant("com.apple.Safari").unwrap(),
        Some(safari)
    );

    // consume_allow_once_grant deletes allow_once strictly by exact primary-key app_id, leaves always_allow alone.
    assert!(
        !f.store
            .consume_allow_once_grant("com.apple.Safari")
            .unwrap()
    );
    assert!(!f.store.consume_allow_once_grant("SAFARI").unwrap());
    assert!(f.store.consume_allow_once_grant("safari").unwrap());
    assert!(!f.store.consume_allow_once_grant("safari").unwrap());
    assert!(f.store.get_computer_app_grant("safari").unwrap().is_none());
    assert!(!f.store.consume_allow_once_grant("notes").unwrap());
    assert_eq!(
        f.store.get_computer_app_grant("notes").unwrap(),
        Some(notes)
    );

    assert!(f.store.delete_computer_app_grant("notes").unwrap());
    assert!(!f.store.delete_computer_app_grant("notes").unwrap());
    assert!(f.store.list_computer_app_grants().unwrap().is_empty());

    let upserts = f
        .store
        .list_audit_by_action("computer.grant.upsert", None, 20)
        .unwrap();
    assert_eq!(upserts.len(), 2);
    assert_eq!(upserts[0].target, "notes");
    assert_eq!(upserts[1].target, "safari");

    let deletes = f
        .store
        .list_audit_by_action("computer.grant.delete", None, 20)
        .unwrap();
    assert_eq!(deletes.len(), 1);
    assert_eq!(deletes[0].target, "notes");
}

#[test]
fn list_audit_by_action_filters_action_and_optional_thread_id() {
    let f = fixture();
    let project = f
        .store
        .add_project(NewProject {
            path: "/repo-other",
            name: "other",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let other_thread = f
        .store
        .create_thread(NewThread {
            project_id: project.id,
            title: "other".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/repo-other".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap()
        .id;

    let record = |action: &str, thread_id: Option<&str>, target: &str| AuditRecord {
        actor: "person".into(),
        action: action.into(),
        target: target.into(),
        decision: Some(PolicyEffect::Allow),
        source: "test".into(),
        thread_id: thread_id.map(str::to_owned),
        run_id: None,
        detail: json!({ "target": target }),
    };

    f.store
        .append_audit(&record("custom.action", Some(&f.thread), "t1"))
        .unwrap();
    f.store
        .append_audit(&record("other.action", Some(&f.thread), "t2"))
        .unwrap();
    f.store
        .append_audit(&record("custom.action", Some(&other_thread), "t3"))
        .unwrap();
    f.store
        .append_audit(&record("custom.action", None, "t4"))
        .unwrap();

    let all_custom = f
        .store
        .list_audit_by_action("custom.action", None, 10)
        .unwrap();
    assert_eq!(
        all_custom
            .iter()
            .map(|e| e.target.as_str())
            .collect::<Vec<_>>(),
        vec!["t4", "t3", "t1"]
    );

    let limited = f
        .store
        .list_audit_by_action("custom.action", None, 2)
        .unwrap();
    assert_eq!(
        limited
            .iter()
            .map(|e| e.target.as_str())
            .collect::<Vec<_>>(),
        vec!["t4", "t3"]
    );

    let thread_only = f
        .store
        .list_audit_by_action("custom.action", Some(&f.thread), 10)
        .unwrap();
    assert_eq!(
        thread_only
            .iter()
            .map(|e| e.target.as_str())
            .collect::<Vec<_>>(),
        vec!["t1"]
    );
}

#[test]
fn upsert_computer_app_grant_rejects_protected_password_and_auth_apps() {
    use super::{is_protected_computer_app, is_protected_computer_target};
    let f = fixture();

    for protected in [
        "com.apple.Passwords",
        "com.apple.keychainaccess",
        "com.apple.SecurityAgent",
        "CredentialUIBroker.exe",
        "1Password",
        "/Applications/1Password.app",
        "/Applications/Passwords.app/",
        "Keychain Access",
        "com.bitwarden.desktop",
        "org.keepassxc.keepassxc",
    ] {
        assert!(is_protected_computer_app(protected), "{protected}");
        assert!(is_protected_computer_target(protected), "{protected}");
    }
    for target in ["AXSecureTextField", "secure_text_field", "password=foo"] {
        assert!(is_protected_computer_target(target), "{target}");
    }
    assert!(!is_protected_computer_app("com.apple.Safari"));
    assert!(!is_protected_computer_target("@s1:e2"));

    for (app_id, bundle, name) in [
        ("passwords", "com.apple.Passwords", "Passwords"),
        ("passwords-slash", "/Applications/Passwords.app/", "Other"),
        ("keychain", "com.apple.keychainaccess", "Keychain"),
        ("uac", "CredentialUIBroker.exe", "Credential UI"),
        ("op", "com.agilebits.onepassword", "1Password"),
        ("kc-display", "com.example.App", "Keychain Access"),
    ] {
        for decision in [
            AppConsentDecision::AlwaysAllow,
            AppConsentDecision::AllowOnce,
            AppConsentDecision::Deny,
        ] {
            let res = f
                .store
                .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
                    app_id: app_id.into(),
                    bundle_or_aumid: bundle.into(),
                    display_name: name.into(),
                    icon_data_url: None,
                    decision,
                });
            assert!(
                matches!(res, Err(CoreError::Invalid(_))),
                "{app_id} {decision:?}"
            );
        }
    }
    assert!(f.store.list_computer_app_grants().unwrap().is_empty());
}

#[test]
fn computer_app_grants_purge_allow_once_and_keep_always_allow_across_restart() {
    let dir = TempDir::new();
    let path = dir.path().join("grants-restart.sqlite3");

    let store = Store::open(&path, "epoch-1").unwrap();
    let once = store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "Safari".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AllowOnce,
        })
        .unwrap();
    let always = store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "notes".into(),
            bundle_or_aumid: "com.apple.Notes".into(),
            display_name: "Notes".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        })
        .unwrap();
    assert_eq!(store.list_computer_app_grants().unwrap().len(), 2);
    assert_eq!(once.decision, AppConsentDecision::AllowOnce);
    drop(store);

    let reopened = Store::open(&path, "epoch-2").unwrap();
    assert!(reopened.get_computer_app_grant("safari").unwrap().is_none());
    assert_eq!(
        reopened.get_computer_app_grant("notes").unwrap(),
        Some(always.clone())
    );
    assert_eq!(reopened.list_computer_app_grants().unwrap(), vec![always]);
}

#[test]
fn upsert_computer_app_grant_preserves_icon_and_friendly_display_name_on_conflict() {
    let f = fixture();
    let icon_v1 = "data:image/png;base64,AAAA".to_owned();
    let icon_v2 = "data:image/png;base64,BBBB".to_owned();

    let created = f
        .store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "com.apple.Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "Safari".into(),
            icon_data_url: Some(icon_v1.clone()),
            decision: AppConsentDecision::AllowOnce,
        })
        .unwrap();
    assert_eq!(created.display_name, "Safari");
    assert_eq!(created.icon_data_url.as_deref(), Some(icon_v1.as_str()));

    // Updating with icon_data_url=None and bundle-ID display_name preserves icon & friendly name.
    let updated = f
        .store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "com.apple.Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "com.apple.Safari".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        })
        .unwrap();
    assert_eq!(updated.decision, AppConsentDecision::AlwaysAllow);
    assert_eq!(updated.display_name, "Safari");
    assert_eq!(updated.icon_data_url.as_deref(), Some(icon_v1.as_str()));
    assert_eq!(
        f.store.get_computer_app_grant("com.apple.Safari").unwrap(),
        Some(updated)
    );

    // Explicit new friendly name and explicit new icon do update cleanly.
    let renamed = f
        .store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "com.apple.Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "Safari Technology Preview".into(),
            icon_data_url: Some(icon_v2.clone()),
            decision: AppConsentDecision::Deny,
        })
        .unwrap();
    assert_eq!(renamed.display_name, "Safari Technology Preview");
    assert_eq!(renamed.icon_data_url.as_deref(), Some(icon_v2.as_str()));
    assert_eq!(renamed.decision, AppConsentDecision::Deny);

    // Distinct app_id-shaped display_name also preserves an existing friendly name.
    let custom = f
        .store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "app-custom-1".into(),
            bundle_or_aumid: "com.example.Custom".into(),
            display_name: "My Custom App".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AllowOnce,
        })
        .unwrap();
    assert_eq!(custom.display_name, "My Custom App");
    let custom_updated = f
        .store
        .upsert_computer_app_grant(&UpsertAppConsentGrantRequest {
            app_id: "app-custom-1".into(),
            bundle_or_aumid: "com.example.Custom".into(),
            display_name: "app-custom-1".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AlwaysAllow,
        })
        .unwrap();
    assert_eq!(custom_updated.display_name, "My Custom App");
}

#[test]
fn voice_config_preserves_all_fields_across_toggles_and_legacy_blobs() {
    let f = fixture();
    let legacy =
        json!({ "engine": "os_native", "hotkey": "Control+Space", "floating_pill": false });
    f.store
        .upsert_plugin_state("streaming_voice", true, &legacy)
        .unwrap();
    let mut cfg = VoiceConfig {
        enabled: true,
        engine: VoiceEngineKind::OsNative,
        hotkey: "Control+Space".into(),
        floating_pill: false,
        ..VoiceConfig::default()
    };
    assert_eq!(f.store.voice_config().unwrap(), cfg);

    cfg.tts_replies = true;
    cfg.include_active_window_default = true;
    cfg.mode = orbyn_contracts::VoiceInputMode::Continuous;
    cfg.live_provider = orbyn_contracts::LiveTalkerProvider::OpenAiRealtime;
    cfg.tts_rate = Some(1.35);
    cfg.locale = Some("vi-VN".into());
    cfg.voice_name = Some("sage".into());
    cfg.turn_end_silence_ms = Some(520);
    cfg.live_turn_detection = Some(orbyn_contracts::LiveTurnDetectionMode::ServerVad);
    cfg.live_turn_eagerness = Some(orbyn_contracts::LiveTurnEagerness::Medium);
    cfg.live_model = Some("gpt-realtime".into());
    for enabled in [true, false, true] {
        cfg.enabled = enabled;
        f.store.save_voice_config(&cfg).unwrap();
        assert_eq!(f.store.voice_config().unwrap(), cfg);
    }
}
