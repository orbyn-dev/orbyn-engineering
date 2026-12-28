use std::sync::Arc;

use orbyn_contracts::ProviderInstance;

use crate::app::{Core, CoreConfig};
use crate::credentials::{
    Credentials, DEV_SERVICE, MemoryBackend, ROUTER_TOKEN_ALIAS,
    default_connection_binding_service, default_instance_env_service,
};

#[tokio::test]
async fn stale_acl_on_named_connection_recovers_on_explicit_save_and_protects_other_readable_keys()
{
    let dir = crate::testing::TempDir::new();
    let backend = Arc::new(MemoryBackend::default());
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    let mut core = Core::open(cfg).unwrap();
    core.credentials = Credentials::new(backend.clone(), DEV_SERVICE);

    let ds_id = "deepseek-acl-recover";
    let claude_id = "claude-acl-recover";
    let instances = vec![
        ProviderInstance {
            id: ds_id.into(),
            driver: "deepseek".into(),
            name: Some("DeepSeek ACL".into()),
            server_url: Some("https://api.example.com".into()),
            enabled: true,
            ..ProviderInstance::default()
        },
        ProviderInstance {
            id: claude_id.into(),
            driver: "claude".into(),
            name: Some("Claude ACL".into()),
            base_url: Some("https://router.example.com".into()),
            enabled: true,
            ..ProviderInstance::default()
        },
    ];
    let value = serde_json::to_string(&instances).unwrap();
    core.store
        .change_settings(|_| {
            Ok((
                (),
                vec![crate::store::scoped_settings::SettingWrite::Global {
                    key: "pref:provider_instances".into(),
                    value: Some(value),
                }],
            ))
        })
        .unwrap();

    let env_svc = default_instance_env_service();
    let binding_svc = default_connection_binding_service();

    // 1. Seed DeepSeek secret + binding, then mark all three items as stale-ACL denied.
    core.save_connection_secret(ds_id, "DEEPSEEK_API_KEY", "sk-old-ds")
        .unwrap();
    backend.deny_item_access(env_svc, &format!("{ds_id}/__keys__"));
    backend.deny_item_access(env_svc, &format!("{ds_id}/DEEPSEEK_API_KEY"));
    backend.deny_item_access(binding_svc, ds_id);

    // Explicit save replaces the stale index, secret, and binding cleanly.
    let status = core
        .save_connection_secret(ds_id, "DEEPSEEK_API_KEY", "sk-new-ds")
        .unwrap();
    assert_eq!(status.keys, vec!["DEEPSEEK_API_KEY".to_owned()]);
    assert!(!backend.is_item_acl_denied(env_svc, &format!("{ds_id}/__keys__")));
    assert!(!backend.is_item_acl_denied(env_svc, &format!("{ds_id}/DEEPSEEK_API_KEY")));
    assert!(!backend.is_item_acl_denied(binding_svc, ds_id));

    // Explicit remove clears a stale binding when no saved credentials remain.
    backend.deny_item_access(env_svc, &format!("{ds_id}/__keys__"));
    backend.deny_item_access(env_svc, &format!("{ds_id}/DEEPSEEK_API_KEY"));
    backend.deny_item_access(binding_svc, ds_id);
    let removed = core
        .remove_connection_secret(ds_id, "DEEPSEEK_API_KEY")
        .unwrap();
    assert!(removed.keys.is_empty());
    assert!(!backend.is_item_acl_denied(binding_svc, ds_id));
    assert!(backend.bytes(binding_svc, ds_id).is_none());

    // 2. If another readable credential exists and the binding is ACL-denied, saving a new
    // key must fail closed rather than silently rebinding the readable credential.
    core.save_connection_secret(ds_id, "OTHER_KEY", "sk-other")
        .unwrap();
    backend.deny_item_access(binding_svc, ds_id);
    let err = core
        .save_connection_secret(ds_id, "DEEPSEEK_API_KEY", "sk-second")
        .unwrap_err();
    assert_eq!(err.code(), "keychain_access_denied");
    assert!(backend.is_item_acl_denied(binding_svc, ds_id));

    // 3. Claude router token stale-ACL recovery via save_claude_router_token.
    core.save_claude_router_token(claude_id, "sk-old-router")
        .unwrap();
    backend.deny_item_access(DEV_SERVICE, &format!("claude-router:{claude_id}"));
    backend.deny_item_access(binding_svc, claude_id);
    core.save_claude_router_token(claude_id, "sk-new-router")
        .unwrap();
    assert!(!backend.is_item_acl_denied(DEV_SERVICE, &format!("claude-router:{claude_id}")));
    assert!(!backend.is_item_acl_denied(binding_svc, claude_id));
    let binding = core.bindings().get(claude_id).unwrap().unwrap();
    assert_eq!(
        binding.credential_aliases,
        vec![ROUTER_TOKEN_ALIAS.to_owned()]
    );
}
