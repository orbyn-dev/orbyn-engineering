//! Credential saves and removals for named connections: every save binds the saved aliases
//! to the connection's current endpoint, and a stale binding is refused rather than moved.

use super::*;

impl Core {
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
        let saved_before = self.saved_aliases_for(&instance);
        let record = self.bindings().get(instance_id).map_err(keychain_error)?;
        if !saved_before.is_empty()
            && !saved_before
                .iter()
                .all(|alias| binding_allows(record.as_ref(), endpoint.as_deref(), alias))
        {
            return Err(binding_required(&[], &saved_before, endpoint.as_deref()));
        }
        let status = self
            .save_instance_secret(instance_id, key, value)
            .map_err(secret_error)?;
        let saved_after = self.saved_aliases_for(&instance);
        self.bindings()
            .set(instance_id, endpoint.as_deref(), &saved_after)
            .map_err(keychain_error)?;
        crate::agents::engines::start_issue::clear_start_issue(instance_id);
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
        self.refresh_binding_after_removal(&instance);
        self.invalidate_readiness(instance_id);
        Ok(status)
    }

    fn refresh_binding_after_removal(&self, instance: &ProviderInstance) {
        let saved = self.saved_aliases_for(instance);
        let Ok(record) = self.bindings().get(&instance.id) else {
            return;
        };
        let Some(record) = record else {
            return;
        };
        if saved.is_empty() {
            let _ = self.bindings().clear(&instance.id);
            return;
        }
        let aliases: Vec<String> = record
            .credential_aliases
            .into_iter()
            .filter(|alias| saved.contains(alias))
            .collect();
        if aliases.is_empty() {
            let _ = self.bindings().clear(&instance.id);
        } else {
            let _ = self
                .bindings()
                .set(&instance.id, record.endpoint.as_deref(), &aliases);
        }
    }

    /// Saves a Claude router token and binds it to the connection's current `base_url`.
    pub fn save_claude_router_token(&self, instance_id: &str, token: &str) -> Result<()> {
        let endpoint = self.engines.claude_instance_config(instance_id)?.2;
        let saved_before = self.saved_aliases(instance_id, true);
        let record = self.bindings().get(instance_id).map_err(keychain_error)?;
        if !saved_before.is_empty()
            && !saved_before
                .iter()
                .all(|alias| binding_allows(record.as_ref(), endpoint.as_deref(), alias))
        {
            return Err(binding_required(&[], &saved_before, endpoint.as_deref()));
        }
        self.claude_router_token_save(instance_id, token)
            .map_err(credential_error)?;
        let saved_after = self.saved_aliases(instance_id, true);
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
        let saved = self.saved_aliases(instance_id, true);
        let record = self.bindings().get(instance_id).map_err(keychain_error)?;
        let Some(record) = record else {
            return Ok(());
        };
        if saved.is_empty() {
            let _ = self.bindings().clear(instance_id);
        } else {
            let aliases: Vec<String> = record
                .credential_aliases
                .into_iter()
                .filter(|alias| saved.contains(alias))
                .collect();
            if aliases.is_empty() {
                let _ = self.bindings().clear(instance_id);
            } else {
                let _ = self
                    .bindings()
                    .set(instance_id, record.endpoint.as_deref(), &aliases);
            }
        }
        Ok(())
    }
}
