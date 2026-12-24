use std::collections::BTreeMap;
use std::sync::Arc;

use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, EndpointUrlMode, ProviderProfile, ProviderProtocol,
};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::harness::credentials::{
    CredentialError, HarnessCredentialResolver, InstanceSecretHarnessResolver,
    MemoryHarnessCredentialResolver, RedactedSecret, canonical_harness_credential_ref,
};
use crate::credentials::{INSTANCE_ENV_DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::testing::TempDir;

const VICTIM_KEY: &str = "sk-victim-secret-do-not-hijack-1111";
const CLI_KEY: &str = "sk-cli-instance-secret-preserve-2222";

fn keyed_spec(id: &str, name: &str, url: &str, api_key: Option<&str>) -> UpsertProfileSpec {
    UpsertProfileSpec {
        profile_id: id.into(),
        name: name.into(),
        protocol: ProviderProtocol::OpenAiChatCompletions,
        url_mode: EndpointUrlMode::BaseUrl,
        endpoint_url: url.into(),
        auth_mode: AuthMode::BearerKey,
        credential_ref: None,
        api_key: api_key.map(RedactedSecret::new),
        model_id: "gpt-4o".into(),
        allowed_models: None,
        explicit_local_trust: true,
        extra_headers: BTreeMap::new(),
        max_context_tokens: Some(128_000),
    }
}

fn plan_for(profile: &ManagedProviderProfile) -> AdmittedProviderPlan {
    AdmittedProviderPlan::from_profile(
        &ProviderProfile {
            profile_id: profile.profile_id.clone(),
            revision: profile.revision,
            name: profile.name.clone(),
            protocol: profile.protocol,
            base_url: profile.normalized_route.clone(),
            normalized_route: profile.normalized_route.clone(),
            auth_mode: profile.auth_mode,
            credential_ref: profile.credential_ref.clone(),
            model_id: profile.model_id.clone(),
            capabilities: profile.capabilities.clone(),
            verification: profile.verification,
            explicit_local_trust: profile.explicit_local_trust,
            extra_headers: profile.extra_headers.clone(),
        },
        &profile.model_id,
        0,
    )
    .expect("plan")
}

#[test]
fn rejects_cross_profile_and_non_canonical_harness_credential_ref_hijacking() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let backend = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(backend, INSTANCE_ENV_DEV_SERVICE);
    let resolver = Arc::new(InstanceSecretHarnessResolver::new(secrets));
    let mgr = HarnessConnectionsManager::new(store, resolver.clone());

    let victim = mgr
        .upsert_profile(keyed_spec(
            "victim",
            "Victim",
            "https://api.openai.com/v1",
            Some(VICTIM_KEY),
        ))
        .expect("create victim");
    assert_eq!(
        victim.credential_ref.as_deref(),
        canonical_harness_credential_ref("victim").as_deref()
    );

    // 1. Cross-profile harness ref hijacking rejected (exact case and uppercase prefix).
    for forged in [
        "harness:victim/API_KEY",
        "HARNESS:victim/API_KEY",
        "harness:evil/OTHER_KEY",
        "harness:evil",
    ] {
        let mut evil = keyed_spec("evil", "Evil", "https://api.openai.com/v1", None);
        evil.credential_ref = Some(forged.into());
        let err = mgr.upsert_profile(evil).unwrap_err();
        assert!(
            matches!(err, HarnessConnectionError::InvalidCredential(_)),
            "expected InvalidCredential for forged ref {forged:?}, got {err:?}"
        );
    }

    // 2. Claiming a non-harness ref already owned by another profile is rejected.
    let mut cli_a = keyed_spec("cli-a", "CLI A", "https://api.openai.com/v1", None);
    cli_a.credential_ref = Some("shared-cli/OPENAI_API_KEY".into());
    mgr.upsert_profile(cli_a).expect("create cli-a");

    let mut cli_hijack = keyed_spec("cli-b", "CLI B", "https://api.openai.com/v1", None);
    cli_hijack.credential_ref = Some("shared-cli/OPENAI_API_KEY".into());
    assert!(matches!(
        mgr.upsert_profile(cli_hijack),
        Err(HarnessConnectionError::InvalidCredential(_))
    ));

    // Victim's secret remains completely intact and resolvable.
    let resolved = resolver
        .resolve(&plan_for(&victim))
        .expect("resolve victim")
        .expect("secret");
    assert_eq!(resolved.expose(), VICTIM_KEY);
}

#[test]
fn revoking_or_deleting_external_cli_profile_never_deletes_cli_instance_secret() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let backend = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
    let route = "https://api.openai.com/v1/chat/completions";
    for inst in ["cli-one", "cli-two"] {
        secrets.save(inst, "OPENAI_API_KEY", CLI_KEY).unwrap();
        secrets
            .connection_bindings()
            .set(inst, Some(route), &["OPENAI_API_KEY".into()])
            .unwrap();
    }

    let resolver = Arc::new(InstanceSecretHarnessResolver::new(InstanceSecrets::new(
        backend.clone(),
        INSTANCE_ENV_DEV_SERVICE,
    )));
    let mgr = HarnessConnectionsManager::new(store, resolver.clone());

    let mut p1 = keyed_spec("p-cli-1", "CLI One", "https://api.openai.com/v1", None);
    p1.credential_ref = Some("cli-one/OPENAI_API_KEY".into());
    let saved1 = mgr.upsert_profile(p1).expect("create p1");
    assert!(saved1.has_credential);
    assert_eq!(
        resolver
            .resolve(&plan_for(&saved1))
            .unwrap()
            .unwrap()
            .expose(),
        CLI_KEY
    );

    // Revoking p-cli-1 fails closed in harness without deleting cli-one's CLI keychain item.
    let revoked = mgr.revoke_profile_credential("p-cli-1").expect("revoke");
    assert!(revoked.credential_revoked);
    assert!(!revoked.has_credential);
    assert_eq!(
        resolver.resolve(&plan_for(&saved1)).unwrap_err(),
        CredentialError::Revoked
    );
    let check_secrets = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
    assert_eq!(
        check_secrets.list_keys("cli-one").unwrap().keys,
        vec!["OPENAI_API_KEY".to_owned()]
    );
    assert!(
        check_secrets
            .connection_bindings()
            .get("cli-one")
            .unwrap()
            .is_some()
    );

    // Deleting p-cli-2 also preserves cli-two's CLI keychain secret & binding.
    let mut p2 = keyed_spec("p-cli-2", "CLI Two", "https://api.openai.com/v1", None);
    p2.credential_ref = Some("cli-two/OPENAI_API_KEY".into());
    mgr.upsert_profile(p2).expect("create p2");
    mgr.delete_profile("p-cli-2").expect("delete p2");
    assert_eq!(
        check_secrets.list_keys("cli-two").unwrap().keys,
        vec!["OPENAI_API_KEY".to_owned()]
    );
    assert!(
        check_secrets
            .connection_bindings()
            .get("cli-two")
            .unwrap()
            .is_some()
    );
}

#[test]
fn route_revert_a_to_b_to_a_and_auth_mode_change_fail_closed_across_restart() {
    let dir = TempDir::new();
    let db = dir.path().join("orbyn.sqlite3");
    let backend = Arc::new(MemoryBackend::default());

    let store1 = Arc::new(Store::open(&db, "epoch").unwrap());
    let resolver1 = Arc::new(InstanceSecretHarnessResolver::new(InstanceSecrets::new(
        backend.clone(),
        INSTANCE_ENV_DEV_SERVICE,
    )));
    let mgr1 = HarnessConnectionsManager::new(store1, resolver1);

    // 1. Create at route A with key -> bound.
    let a = mgr1
        .upsert_profile(keyed_spec(
            "moving",
            "Moving",
            "https://a.example.com/v1",
            Some(VICTIM_KEY),
        ))
        .expect("create A");
    assert!(a.has_credential);
    let check_secrets = InstanceSecrets::new(backend.clone(), INSTANCE_ENV_DEV_SERVICE);
    assert!(
        check_secrets
            .connection_bindings()
            .get("harness:moving")
            .unwrap()
            .is_some()
    );

    // 2. Move A -> B without api_key -> clears persisted connection_binding too!
    let b = mgr1
        .upsert_profile(keyed_spec(
            "moving",
            "Moving",
            "https://b.example.com/v1",
            None,
        ))
        .expect("move B");
    assert!(!b.has_credential);
    assert!(
        check_secrets
            .connection_bindings()
            .get("harness:moving")
            .unwrap()
            .is_none(),
        "moving route must clear persisted connection_binding"
    );

    // 3. Revert B -> A without api_key and restart daemon -> MUST stay fail-closed!
    let back_a = mgr1
        .upsert_profile(keyed_spec(
            "moving",
            "Moving",
            "https://a.example.com/v1",
            None,
        ))
        .expect("revert A");
    assert!(!back_a.has_credential);

    let store2 = Arc::new(Store::open(&db, "epoch").unwrap());
    let resolver2 = Arc::new(InstanceSecretHarnessResolver::new(InstanceSecrets::new(
        backend.clone(),
        INSTANCE_ENV_DEV_SERVICE,
    )));
    let mgr2 = HarnessConnectionsManager::new(store2, resolver2.clone());
    assert_eq!(mgr2.hydrate_bound_credentials(), 0);
    let after_restart = mgr2.get_profile("moving").unwrap();
    assert!(!after_restart.has_credential);
    assert_eq!(
        resolver2.resolve(&plan_for(&after_restart)).unwrap_err(),
        CredentialError::BindingMismatch
    );

    // 4. Switch auth_mode (BearerKey -> AnthropicApiKey) on same AnthropicMessages route without key -> fails closed!
    let mut ant_spec = keyed_spec(
        "ant-auth",
        "Anthropic Auth",
        "https://anthropic.example.com/v1",
        Some(VICTIM_KEY),
    );
    ant_spec.protocol = ProviderProtocol::AnthropicMessages;
    ant_spec.auth_mode = AuthMode::BearerKey;
    let bound_ant = mgr2.upsert_profile(ant_spec).expect("create ant");
    assert!(bound_ant.has_credential);
    assert!(
        check_secrets
            .connection_bindings()
            .get("harness:ant-auth")
            .unwrap()
            .is_some()
    );

    let mut switched_auth = keyed_spec(
        "ant-auth",
        "Anthropic Auth",
        "https://anthropic.example.com/v1",
        None,
    );
    switched_auth.protocol = ProviderProtocol::AnthropicMessages;
    switched_auth.auth_mode = AuthMode::AnthropicApiKey;
    let changed_auth = mgr2.upsert_profile(switched_auth).expect("switch auth");
    assert!(!changed_auth.has_credential);
    assert!(
        check_secrets
            .connection_bindings()
            .get("harness:ant-auth")
            .unwrap()
            .is_none(),
        "auth_mode change must clear persisted connection_binding"
    );
    assert_eq!(mgr2.hydrate_bound_credentials(), 0);
    assert_eq!(
        resolver2.resolve(&plan_for(&changed_auth)).unwrap_err(),
        CredentialError::BindingMismatch
    );
}

#[tokio::test]
async fn discover_models_blocks_revoked_harness_ref_without_profile_id_and_memory_resolver_rebinds()
{
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("orbyn.sqlite3"), "epoch").unwrap());
    let secrets =
        InstanceSecrets::new(Arc::new(MemoryBackend::default()), INSTANCE_ENV_DEV_SERVICE);
    let resolver = Arc::new(InstanceSecretHarnessResolver::new(secrets));
    let mgr = HarnessConnectionsManager::new(store, resolver);

    mgr.upsert_profile(keyed_spec(
        "rev-only",
        "Revoked Only",
        "https://api.openai.com/v1",
        Some(VICTIM_KEY),
    ))
    .expect("create");
    mgr.revoke_profile_credential("rev-only").expect("revoke");

    let res = mgr
        .discover_models(
            DiscoverModelsSpec {
                protocol: ProviderProtocol::OpenAiChatCompletions,
                url_mode: EndpointUrlMode::BaseUrl,
                endpoint_url: "https://api.openai.com/v1".into(),
                auth_mode: AuthMode::BearerKey,
                api_key: None,
                profile_id: None,
                credential_ref: Some("harness:rev-only/API_KEY".into()),
                explicit_local_trust: false,
                extra_headers: BTreeMap::new(),
            },
            CancellationToken::new(),
        )
        .await
        .expect("discover result");
    assert!(res.discovered_models.is_empty());
    assert!(
        res.error.as_deref().is_some_and(|e| e.contains("revoked")),
        "expected revoked error, got {:?}",
        res.error
    );

    // MemoryHarnessCredentialResolver::bind_revision_if_route_matches updates revision on matching route.
    let mem = MemoryHarnessCredentialResolver::new();
    let route = "https://api.openai.com/v1/chat/completions";
    mem.put_bound("harness:m1/API_KEY", route, 1, VICTIM_KEY);
    assert!(
        mem.bind_revision_if_route_matches("harness:m1/API_KEY", route, 3)
            .unwrap()
    );
    assert!(mem.has_bound_credential("harness:m1/API_KEY", route, 3));
    assert!(!mem.has_bound_credential("harness:m1/API_KEY", route, 1));
    assert!(
        !mem.bind_revision_if_route_matches("harness:m1/API_KEY", "https://other/v1", 4)
            .unwrap()
    );
    mem.invalidate_credential_binding("harness:m1/API_KEY");
    assert!(
        !mem.bind_revision_if_route_matches("harness:m1/API_KEY", route, 5)
            .unwrap()
    );
}
