//! Credential saves and removals for named connections: every save binds the saved aliases
//! to the connection's current endpoint, and a stale binding is refused rather than moved.

use super::*;

impl Core {
    /// Saved readable aliases (skips ACL-denied stores, fails closed on other keychain errors).
    fn inspect_aliases_before_save(&self, instance_id: &str, claude: bool) -> Result<Vec<String>> {
        let mut aliases = match self.instance_secret_keys(instance_id) {
            Ok(status) => {
                if !status.available {
                    return Err(keychain_error(Failure::Unusable));
                }
                status.keys
            }
            Err(InstanceSecretError::KeychainAccessDenied) => Vec::new(),
            Err(err) => return Err(secret_error(err)),
        };
        if claude {
            match self.claude_router_token_saved(instance_id) {
                Ok(true) => aliases.push(ROUTER_TOKEN_ALIAS.to_owned()),
                Ok(false) | Err(CredentialError::AccessDenied) => {}
                Err(err) => return Err(credential_error(err)),
            }
        }
        aliases.sort();
        aliases.dedup();
        Ok(aliases)
    }

    fn verify_binding_before_explicit_save(
        &self,
        instance_id: &str,
        claude: bool,
        target_alias: &str,
        endpoint: Option<&str>,
    ) -> Result<()> {
        let readable_before = self.inspect_aliases_before_save(instance_id, claude)?;
        match self.bindings().get(instance_id) {
            Ok(record) => {
                if !readable_before.is_empty()
                    && !readable_before
                        .iter()
                        .all(|alias| binding_allows(record.as_ref(), endpoint, alias))
                {
                    return Err(binding_required(&[], &readable_before, endpoint));
                }
                Ok(())
            }
            // Never silently rebind *other* readable credentials when the binding is unreadable.
            Err(Failure::AccessDenied)
                if !readable_before.iter().any(|alias| alias != target_alias) =>
            {
                Ok(())
            }
            Err(failure) => Err(keychain_error(failure)),
        }
    }

    fn aliases_to_bind_after_save(
        &self,
        instance_id: &str,
        claude: bool,
        newly_saved_alias: &str,
    ) -> Result<Vec<String>> {
        let mut aliases = self.inspect_aliases_before_save(instance_id, claude)?;
        if !aliases.iter().any(|alias| alias == newly_saved_alias) {
            aliases.push(newly_saved_alias.to_owned());
        }
        aliases.sort();
        aliases.dedup();
        Ok(aliases)
    }

    /// Saves a write-only secret environment variable for a connection and binds it to the
    /// connection's current endpoint. A stale or missing binding on existing credentials is
    /// refused so saving one credential never silently moves the others.
    pub fn save_connection_secret(
        &self,
        instance_id: &str,
        key: &str,
        value: &str,
    ) -> Result<InstanceSecretStatus> {
        let Some(instance) = instance_store::list(&self.store)?
            .into_iter()
            .find(|instance| instance.id == instance_id)
        else {
            return self
                .save_instance_secret(instance_id, key, value)
                .map_err(secret_error);
        };
        let endpoint = instance_store::declared_endpoint(&instance);
        let claude = instance.driver == "claude";
        self.verify_binding_before_explicit_save(instance_id, claude, key, endpoint.as_deref())?;
        let status = self
            .save_instance_secret(instance_id, key, value)
            .map_err(secret_error)?;
        let saved_after = self.aliases_to_bind_after_save(instance_id, claude, key)?;
        self.bindings()
            .set(instance_id, endpoint.as_deref(), &saved_after)
            .map_err(keychain_error)?;
        crate::agents::engines::start_issue::clear_signed_out_start_issue(instance_id);
        self.engines.invalidate_statuses_sync();
        self.invalidate_readiness(instance_id);
        Ok(status)
    }

    /// Removes a secret environment variable for a connection and keeps the binding's aliases
    /// in step; with no saved credentials left the binding is cleared.
    pub fn remove_connection_secret(
        &self,
        instance_id: &str,
        key: &str,
    ) -> Result<InstanceSecretStatus> {
        let Some(instance) = instance_store::list(&self.store)?
            .into_iter()
            .find(|instance| instance.id == instance_id)
        else {
            return self
                .remove_instance_secret(instance_id, key)
                .map_err(secret_error);
        };
        let status = self
            .remove_instance_secret(instance_id, key)
            .map_err(secret_error)?;
        crate::agents::engines::start_issue::clear_signed_out_start_issue(instance_id);
        self.engines.invalidate_statuses_sync();
        self.invalidate_readiness(instance_id);
        self.refresh_binding_after_removal(&instance)?;
        Ok(status)
    }

    fn refresh_binding_after_removal(&self, instance: &ProviderInstance) -> Result<()> {
        let saved = self.saved_aliases_for(instance)?;
        self.sync_binding_aliases(&instance.id, &saved)
    }

    fn sync_binding_aliases(&self, instance_id: &str, saved: &[String]) -> Result<()> {
        let record = match self.bindings().get(instance_id) {
            Ok(Some(record)) => record,
            Ok(None) => return Ok(()),
            Err(Failure::AccessDenied) if saved.is_empty() => {
                self.bindings().clear(instance_id).map_err(keychain_error)?;
                return Ok(());
            }
            Err(failure) => return Err(keychain_error(failure)),
        };
        if saved.is_empty() {
            self.bindings().clear(instance_id).map_err(keychain_error)?;
            return Ok(());
        }
        let aliases: Vec<String> = record
            .credential_aliases
            .into_iter()
            .filter(|alias| saved.contains(alias))
            .collect();
        if aliases.is_empty() {
            self.bindings().clear(instance_id).map_err(keychain_error)?;
        } else {
            self.bindings()
                .set(instance_id, record.endpoint.as_deref(), &aliases)
                .map_err(keychain_error)?;
        }
        Ok(())
    }

    /// Saves a Claude router token and binds it to the connection's current `base_url`.
    pub fn save_claude_router_token(&self, instance_id: &str, token: &str) -> Result<()> {
        let endpoint = self.engines.claude_instance_config(instance_id)?.2;
        self.verify_binding_before_explicit_save(
            instance_id,
            true,
            ROUTER_TOKEN_ALIAS,
            endpoint.as_deref(),
        )?;
        self.claude_router_token_save(instance_id, token)
            .map_err(credential_error)?;
        let saved_after = self.aliases_to_bind_after_save(instance_id, true, ROUTER_TOKEN_ALIAS)?;
        self.bindings()
            .set(instance_id, endpoint.as_deref(), &saved_after)
            .map_err(keychain_error)?;
        Ok(())
    }

    /// Removes a Claude router token and updates the endpoint binding's aliases.
    pub fn remove_claude_router_token(&self, instance_id: &str) -> Result<()> {
        let _ = self.engines.claude_instance_config(instance_id)?;
        self.claude_router_token_remove(instance_id)
            .map_err(credential_error)?;
        let saved = self.saved_aliases(instance_id, true)?;
        self.sync_binding_aliases(instance_id, &saved)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_contracts::{EngineStartIssueKind, ProviderInstance};

    use crate::agents::engines::start_issue::{clear_start_issue, note_start_issue, start_issue};
    use crate::app::{Core, CoreConfig};
    use crate::credentials::{Credentials, DEV_SERVICE, MemoryBackend};

    #[tokio::test]
    async fn named_secret_save_and_remove_invalidate_statuses_and_clear_only_signed_out() {
        let dir = crate::testing::TempDir::new();
        let memory = Arc::new(MemoryBackend::default());
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.engines.lookup_latest = false;
        let mut core = Core::open(cfg).unwrap();
        core.credentials = Credentials::new(memory, DEV_SERVICE);

        let id = "deepseek-status-cache-test";
        let instance = ProviderInstance {
            id: id.into(),
            driver: "deepseek".into(),
            name: Some("DeepSeek Work".into()),
            enabled: true,
            ..ProviderInstance::default()
        };
        let value = serde_json::to_string(&vec![instance]).unwrap();
        core.store
            .change_settings(|_| {
                Ok((
                    (),
                    vec![crate::store::scoped_settings::SettingWrite::Global {
                        key: "pref:provider_instances".into(),
                        value: Some(value.clone()),
                    }],
                ))
            })
            .unwrap();

        clear_start_issue(id);
        note_start_issue(id, EngineStartIssueKind::SignedOut, "Signed out.");

        // Populate EngineManager::statuses cache with a non-refresh read.
        let before = core.engines.statuses(false).await.unwrap();
        let before_entry = before.iter().find(|s| s.id == id).expect("instance listed");
        assert_eq!(
            before_entry.start_issue.as_ref().map(|i| i.kind),
            Some(EngineStartIssueKind::SignedOut)
        );

        // Saving a secret invalidates the cached status list and clears SignedOut.
        core.save_connection_secret(id, "DEEPSEEK_API_KEY", "sk-named-secret")
            .unwrap();
        assert!(start_issue(id).is_none());
        let after_save = core.engines.statuses(false).await.unwrap();
        let after_save_entry = after_save
            .iter()
            .find(|s| s.id == id)
            .expect("instance listed");
        assert!(after_save_entry.start_issue.is_none());

        // An unrelated Failed start issue must survive secret save/remove.
        note_start_issue(id, EngineStartIssueKind::Failed, "Runtime crashed.");
        core.remove_connection_secret(id, "DEEPSEEK_API_KEY")
            .unwrap();
        assert_eq!(
            start_issue(id).map(|i| i.kind),
            Some(EngineStartIssueKind::Failed)
        );
        let after_remove = core.engines.statuses(false).await.unwrap();
        let after_remove_entry = after_remove
            .iter()
            .find(|s| s.id == id)
            .expect("instance listed");
        assert_eq!(
            after_remove_entry.start_issue.as_ref().map(|i| i.kind),
            Some(EngineStartIssueKind::Failed)
        );
        clear_start_issue(id);
    }

    struct FailingSecretsBackend(crate::credentials::Failure);

    impl crate::credentials::SecretBackend for FailingSecretsBackend {
        fn get(
            &self,
            service: &str,
            _account: &str,
        ) -> std::result::Result<Option<zeroize::Zeroizing<Vec<u8>>>, crate::credentials::Failure>
        {
            // Simulate bindings being readable (empty) while secret index / router token reads fail.
            if service.contains("connection-bindings") {
                return Ok(None);
            }
            Err(self.0)
        }

        fn set(
            &self,
            _service: &str,
            _account: &str,
            _bytes: &[u8],
        ) -> std::result::Result<(), crate::credentials::Failure> {
            Err(self.0)
        }

        fn delete(
            &self,
            _service: &str,
            _account: &str,
        ) -> std::result::Result<(), crate::credentials::Failure> {
            Err(self.0)
        }
    }

    #[tokio::test]
    async fn saved_aliases_propagates_keychain_errors_instead_of_skipping_binding_checks() {
        for (failure, expected_code) in [
            (crate::credentials::Failure::Blocked, "keychain_blocked"),
            (
                crate::credentials::Failure::AccessDenied,
                "keychain_access_denied",
            ),
            (
                crate::credentials::Failure::Unusable,
                "keychain_unavailable",
            ),
        ] {
            let dir = crate::testing::TempDir::new();
            let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
            cfg.engines.lookup_latest = false;
            cfg.engines.known_engine_ids = Some(Vec::new());
            let mut core = Core::open(cfg).unwrap();
            core.credentials =
                Credentials::new(Arc::new(FailingSecretsBackend(failure)), DEV_SERVICE);

            let instances = vec![
                ProviderInstance {
                    id: "claude-blocked".into(),
                    driver: "claude".into(),
                    name: Some("Claude Blocked".into()),
                    base_url: Some("https://api.example.com".into()),
                    enabled: true,
                    ..ProviderInstance::default()
                },
                ProviderInstance {
                    id: "deepseek-blocked".into(),
                    driver: "deepseek".into(),
                    name: Some("DeepSeek Blocked".into()),
                    server_url: Some("https://api.example.com".into()),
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
                            value: Some(value.clone()),
                        }],
                    ))
                })
                .unwrap();

            for id in ["claude-blocked", "deepseek-blocked"] {
                assert_eq!(
                    core.provider_instance_binding(id).await.unwrap_err().code(),
                    expected_code,
                    "provider_instance_binding must fail closed for {id} ({failure:?})"
                );
                assert_eq!(
                    core.test_provider_instance(id).await.unwrap_err().code(),
                    expected_code,
                    "test_provider_instance must fail closed for {id} ({failure:?})"
                );
                assert_eq!(
                    core.set_provider_instance_endpoint(
                        id,
                        &orbyn_contracts::ProviderInstanceEndpointRequest {
                            endpoint: "https://other.example.com".into(),
                            credential_aliases: Vec::new(),
                            expected_revision: None,
                        },
                    )
                    .await
                    .unwrap_err()
                    .code(),
                    expected_code,
                    "set_provider_instance_endpoint must fail closed for {id} ({failure:?})"
                );
                assert_eq!(
                    core.rebind_provider_instance(
                        id,
                        &orbyn_contracts::ProviderInstanceRebindRequest {
                            credential_aliases: Vec::new(),
                            expected_revision: None,
                        },
                    )
                    .await
                    .unwrap_err()
                    .code(),
                    expected_code,
                    "rebind_provider_instance must fail closed for {id} ({failure:?})"
                );
                assert_eq!(
                    core.save_connection_secret(id, "API_KEY", "sk-secret")
                        .unwrap_err()
                        .code(),
                    expected_code,
                    "save_connection_secret must fail closed for {id} ({failure:?})"
                );
            }
        }
    }

    #[tokio::test]
    async fn remove_connection_secret_propagates_keychain_binding_update_errors() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use zeroize::Zeroizing;

        use crate::credentials::{Failure, SecretBackend};

        struct FailBindingWrites {
            inner: MemoryBackend,
            fail_writes: AtomicBool,
        }

        impl SecretBackend for FailBindingWrites {
            fn get(
                &self,
                service: &str,
                account: &str,
            ) -> std::result::Result<Option<Zeroizing<Vec<u8>>>, Failure> {
                self.inner.get(service, account)
            }

            fn set(
                &self,
                service: &str,
                account: &str,
                bytes: &[u8],
            ) -> std::result::Result<(), Failure> {
                if self.fail_writes.load(Ordering::SeqCst) && service.contains("connection-binding")
                {
                    return Err(Failure::Unusable);
                }
                self.inner.set(service, account, bytes)
            }

            fn delete(&self, service: &str, account: &str) -> std::result::Result<(), Failure> {
                if self.fail_writes.load(Ordering::SeqCst) && service.contains("connection-binding")
                {
                    return Err(Failure::Unusable);
                }
                self.inner.delete(service, account)
            }
        }

        let dir = crate::testing::TempDir::new();
        let backend = Arc::new(FailBindingWrites {
            inner: MemoryBackend::default(),
            fail_writes: AtomicBool::new(false),
        });
        let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        cfg.engines.lookup_latest = false;
        let mut core = Core::open(cfg).unwrap();
        core.credentials = Credentials::new(backend.clone(), DEV_SERVICE);

        let id = "deepseek-binding-fail-test";
        let instance = ProviderInstance {
            id: id.into(),
            driver: "deepseek".into(),
            name: Some("DeepSeek Work".into()),
            enabled: true,
            ..ProviderInstance::default()
        };
        let value = serde_json::to_string(&vec![instance]).unwrap();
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

        core.save_connection_secret(id, "API_KEY", "sk-one")
            .unwrap();
        core.save_connection_secret(id, "EXTRA_KEY", "sk-two")
            .unwrap();

        // Failing binding set when one alias remains must propagate instead of swallowing.
        backend.fail_writes.store(true, Ordering::SeqCst);
        let set_err = core
            .remove_connection_secret(id, "EXTRA_KEY")
            .expect_err("binding set failure must propagate");
        assert_eq!(set_err.code(), "keychain_unavailable");

        // Failing binding clear when the last alias is removed must also propagate.
        let clear_err = core
            .remove_connection_secret(id, "API_KEY")
            .expect_err("binding clear failure must propagate");
        assert_eq!(clear_err.code(), "keychain_unavailable");
    }
}
