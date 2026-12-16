//! Connections: endpoint binding, explicit rebind and connection tests for named provider
//! instances. A saved credential is bound to the endpoint it was saved for; changing the endpoint
//! requires an explicit rebind, and the binding is enforced where the credential is released to a
//! spawn (Claude router token and ACP instance secrets). No credential value leaves this module.

use orbyn_contracts::{
    ConnectionTestResult, ConnectionTestStage, ProviderInstance, ProviderInstanceBinding,
    ProviderInstanceBindingResult, ProviderInstanceEndpointRequest, ProviderInstanceRebindRequest,
    ReadinessStageStatus, ReadinessStep,
};

use crate::agents::providers::instance_store;
use crate::app::Core;
use crate::credentials::{
    BindingRecord, CredentialError, Failure, InstanceSecretError, InstanceSecretStatus,
    ROUTER_TOKEN_ALIAS, binding_allows, host_of,
};
use crate::error::{CoreError, Result};

fn endpoint_error(message: &str) -> CoreError {
    CoreError::Refused {
        status: 422,
        code: "invalid_endpoint",
        message: message.to_owned(),
        detail: serde_json::Value::Null,
    }
}

fn binding_required(provided: &[String], required: &[String], endpoint: Option<&str>) -> CoreError {
    CoreError::Refused {
        status: 409,
        code: "endpoint_binding_required",
        message: "The endpoint changed or the saved credential is not bound to it. Rebind every saved credential before Orbyn uses it."
            .to_owned(),
        detail: serde_json::json!({
            "endpoint": endpoint,
            "required_aliases": required,
            "provided_aliases": provided,
        }),
    }
}

fn credential_not_found(alias: &str) -> CoreError {
    CoreError::Refused {
        status: 404,
        code: "credential_not_found",
        message: format!("No saved credential is named {alias}."),
        detail: serde_json::json!({ "alias": alias }),
    }
}

fn keychain_error(failure: Failure) -> CoreError {
    match failure {
        Failure::Unusable => CoreError::Refused {
            status: 503,
            code: "keychain_unavailable",
            message: "There is no usable keychain on this computer.".into(),
            detail: serde_json::Value::Null,
        },
        Failure::Blocked => CoreError::Refused {
            status: 409,
            code: "keychain_blocked",
            message: "The keychain refused for now. Unlock it and try again.".into(),
            detail: serde_json::Value::Null,
        },
        Failure::Other => CoreError::Refused {
            status: 503,
            code: "keychain_failed",
            message: "The keychain could not be used. Try again.".into(),
            detail: serde_json::Value::Null,
        },
    }
}

fn secret_error(error: InstanceSecretError) -> CoreError {
    let (status, code, message) = match error {
        InstanceSecretError::InvalidInstanceId => (
            400,
            "invalid_instance_id",
            "Invalid provider instance id.",
        ),
        InstanceSecretError::InvalidKey => (400, "invalid_key", "Invalid environment variable name."),
        InstanceSecretError::RefusedKey => (
            400,
            "refused_key",
            "This environment variable name is not allowed.",
        ),
        InstanceSecretError::InvalidValue => (
            400,
            "invalid_value",
            "The secret value is empty, too long, or contains a NUL byte.",
        ),
        InstanceSecretError::TooManyKeys => (
            400,
            "too_many_keys",
            "Too many secrets are saved for this instance.",
        ),
        InstanceSecretError::Unavailable => (
            503,
            "keychain_unavailable",
            "There is no usable keychain on this computer.",
        ),
        InstanceSecretError::Blocked => (
            409,
            "keychain_blocked",
            "The keychain refused for now. Unlock it and try again.",
        ),
        InstanceSecretError::Failed => (
            503,
            "keychain_failed",
            "The keychain could not be used. Try again.",
        ),
    };
    CoreError::Refused {
        status,
        code,
        message: message.to_owned(),
        detail: serde_json::Value::Null,
    }
}

fn credential_error(error: CredentialError) -> CoreError {
    let (status, code, message) = match error {
        CredentialError::UnknownEngine => (
            404,
            "not_found",
            "This engine does not keep a router token.",
        ),
        CredentialError::Off => (
            409,
            "opt_in_off",
            "Keeping a token for this engine is off.",
        ),
        CredentialError::InvalidKey => (
            400,
            "invalid_key",
            "The token is empty, too long or has a space or line break.",
        ),
        CredentialError::Unavailable => (
            503,
            "keychain_unavailable",
            "There is no usable keychain on this computer.",
        ),
        CredentialError::Blocked => (
            409,
            "keychain_blocked",
            "The keychain refused for now. Unlock it and try again.",
        ),
        CredentialError::Failed => (
            503,
            "keychain_failed",
            "The keychain could not be used. Try again.",
        ),
    };
    CoreError::Refused {
        status,
        code,
        message: message.to_owned(),
        detail: serde_json::Value::Null,
    }
}

/// Validates an endpoint for this connection's driver. Empty clears it (provider default).
pub(crate) fn validate_endpoint(instance: &ProviderInstance, raw: &str) -> Result<Option<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(endpoint_error(
            "Use one http:// or https:// URL with no spaces or control characters.",
        ));
    }
    let url = reqwest::Url::parse(trimmed)
        .map_err(|_| endpoint_error("That is not a valid endpoint URL."))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(endpoint_error(
            "An endpoint URL cannot contain a user name or password.",
        ));
    }
    let Some(host) = url.host_str() else {
        return Err(endpoint_error("The endpoint URL needs a host."));
    };
    let claude = instance.driver == "claude";
    let allowed = match url.scheme() {
        "https" => !host.is_empty(),
        "http" if claude => matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1"),
        "http" => true,
        _ => false,
    };
    if !allowed {
        return Err(endpoint_error(if claude {
            "Use an https:// URL, or http:// on this computer (localhost or loopback)."
        } else {
            "Use an http:// or https:// URL."
        }));
    }
    Ok(Some(trimmed.to_owned()))
}

fn check_requested_aliases(requested: &[String], saved: &[String]) -> Result<()> {
    for alias in requested {
        if !saved.iter().any(|known| known == alias) {
            return Err(credential_not_found(alias));
        }
    }
    Ok(())
}

fn ensure_requested_covers(requested: &[String], saved: &[String], endpoint: Option<&str>) -> Result<()> {
    if saved.iter().any(|alias| !requested.iter().any(|given| given == alias)) {
        return Err(binding_required(requested, saved, endpoint));
    }
    Ok(())
}

impl Core {
    fn bindings(&self) -> crate::credentials::ConnectionBindings {
        self.credentials.connection_bindings()
    }

    /// Saved credential names for a connection: instance environment keys and, for Claude,
    /// the router token's `ANTHROPIC_AUTH_TOKEN` alias. Never values.
    fn saved_aliases(&self, instance_id: &str, claude: bool) -> Vec<String> {
        let mut aliases = self
            .instance_secret_keys(instance_id)
            .map(|status| status.keys)
            .unwrap_or_default();
        if claude && self.claude_router_token_saved(instance_id).unwrap_or(false) {
            aliases.push(ROUTER_TOKEN_ALIAS.to_owned());
        }
        aliases.sort();
        aliases.dedup();
        aliases
    }

    fn saved_aliases_for(&self, instance: &ProviderInstance) -> Vec<String> {
        self.saved_aliases(&instance.id, instance.driver == "claude")
    }

    fn binding_view(
        &self,
        instance: &ProviderInstance,
        record: Option<BindingRecord>,
    ) -> ProviderInstanceBinding {
        let current = instance_store::declared_endpoint(instance);
        let saved = self.saved_aliases_for(instance);
        match record {
            Some(record) => ProviderInstanceBinding {
                instance_id: instance.id.clone(),
                endpoint: record.endpoint,
                host: record.host,
                credential_aliases: record.credential_aliases,
                saved_credential_aliases: saved,
                bound: true,
                bound_at: Some(record.bound_at),
            },
            None => ProviderInstanceBinding {
                instance_id: instance.id.clone(),
                host: host_of(current.as_deref()),
                endpoint: current,
                credential_aliases: Vec::new(),
                saved_credential_aliases: saved,
                bound: false,
                bound_at: None,
            },
        }
    }

    async fn instance_row(&self, instance_id: &str) -> Result<instance_store::InstancesRow> {
        instance_store::read_row(self).await
    }

    fn find_instance<'a>(
        &self,
        row: &'a instance_store::InstancesRow,
        instance_id: &str,
    ) -> Result<&'a ProviderInstance> {
        row.instances
            .iter()
            .find(|instance| instance.id == instance_id)
            .ok_or_else(|| CoreError::NotFound(format!("provider instance {instance_id}")))
    }

    /// The persisted endpoint binding and saved credential names for one connection.
    pub async fn provider_instance_binding(
        &self,
        instance_id: &str,
    ) -> Result<ProviderInstanceBinding> {
        let row = self.instance_row(instance_id).await?;
        let instance = self.find_instance(&row, instance_id)?.clone();
        let record = self.bindings().get(instance_id).map_err(keychain_error)?;
        Ok(self.binding_view(&instance, record))
    }

    /// Changes a connection's endpoint and explicitly binds every saved credential to it.
    /// An endpoint change with saved credentials is refused unless every saved alias is named.
    pub async fn set_provider_instance_endpoint(
        &self,
        instance_id: &str,
        request: &ProviderInstanceEndpointRequest,
    ) -> Result<ProviderInstanceBindingResult> {
        let row = self.instance_row(instance_id).await?;
        if let Some(expected) = &request.expected_revision
            && expected != &row.revision
        {
            return Err(CoreError::SettingsConflict);
        }
        let index = row
            .instances
            .iter()
            .position(|instance| instance.id == instance_id)
            .ok_or_else(|| CoreError::NotFound(format!("provider instance {instance_id}")))?;
        let instance = row.instances[index].clone();
        let new_endpoint = validate_endpoint(&instance, &request.endpoint)?;
        let old_endpoint = instance_store::declared_endpoint(&instance);
        let saved = self.saved_aliases_for(&instance);
        check_requested_aliases(&request.credential_aliases, &saved)?;
        if !saved.is_empty() {
            ensure_requested_covers(
                &request.credential_aliases,
                &saved,
                new_endpoint.as_deref(),
            )?;
        }
        let endpoint_changed = old_endpoint != new_endpoint;
        let mut updated = instance.clone();
        if instance.driver == "claude" {
            updated.base_url.clone_from(&new_endpoint);
        } else {
            updated.server_url.clone_from(&new_endpoint);
        }
        let revision = if endpoint_changed {
            let mut list = row.instances.clone();
            list[index] = updated.clone();
            instance_store::write_row(self, &row.revision, &row.membership_version, &list).await?
        } else {
            row.revision.clone()
        };
        let record = if saved.is_empty() {
            let _ = self.bindings().clear(instance_id);
            None
        } else {
            match self
                .bindings()
                .set(instance_id, new_endpoint.as_deref(), &saved)
            {
                Ok(record) => Some(record),
                Err(failure) => {
                    if endpoint_changed {
                        let _ = instance_store::write_row(
                            self,
                            &revision,
                            &row.membership_version,
                            &row.instances,
                        )
                        .await;
                    }
                    return Err(keychain_error(failure));
                }
            }
        };
        Ok(ProviderInstanceBindingResult {
            binding: self.binding_view(&updated, record),
            instance: updated,
        })
    }

    /// Explicitly binds every saved credential to the connection's current endpoint.
    pub async fn rebind_provider_instance(
        &self,
        instance_id: &str,
        request: &ProviderInstanceRebindRequest,
    ) -> Result<ProviderInstanceBindingResult> {
        let row = self.instance_row(instance_id).await?;
        if let Some(expected) = &request.expected_revision
            && expected != &row.revision
        {
            return Err(CoreError::SettingsConflict);
        }
        let instance = self.find_instance(&row, instance_id)?.clone();
        let endpoint = instance_store::declared_endpoint(&instance);
        let saved = self.saved_aliases_for(&instance);
        check_requested_aliases(&request.credential_aliases, &saved)?;
        if !saved.is_empty() {
            ensure_requested_covers(
                &request.credential_aliases,
                &saved,
                endpoint.as_deref(),
            )?;
        }
        if saved.is_empty() {
            let _ = self.bindings().clear(instance_id);
            return Ok(ProviderInstanceBindingResult {
                binding: self.binding_view(&instance, None),
                instance,
            });
        }
        let record = self
            .bindings()
            .set(instance_id, endpoint.as_deref(), &saved)
            .map_err(keychain_error)?;
        Ok(ProviderInstanceBindingResult {
            binding: self.binding_view(&instance, Some(record)),
            instance,
        })
    }

    /// Tests a connection without a model request: one empty GET checks the endpoint, and
    /// the shared readiness probe checks the runtime, sign-in and model list. No credential
    /// is sent, and the probe sends no prompt.
    pub async fn test_provider_instance(&self, instance_id: &str) -> Result<ConnectionTestResult> {
        let row = self.instance_row(instance_id).await?;
        let instance = self.find_instance(&row, instance_id)?.clone();
        let current = instance_store::declared_endpoint(&instance);
        let saved = self.saved_aliases_for(&instance);
        let record = self.bindings().get(instance_id).map_err(keychain_error)?;
        if !saved.is_empty()
            && !saved
                .iter()
                .all(|alias| binding_allows(record.as_ref(), current.as_deref(), alias))
        {
            return Err(binding_required(&[], &saved, current.as_deref()));
        }
        let checked_at = crate::util::now();
        let result = |ok: bool, stage: ConnectionTestStage, message: String| ConnectionTestResult {
            ok,
            stage,
            message,
            checked_at: checked_at.clone(),
            sends_no_paid_traffic: true,
        };
        if let Some(url) = current.as_deref() {
            let check = crate::operations::health::check_url(&self.http, url).await;
            if !check.reachable {
                let message = match check.message.as_deref() {
                    Some(reason) => format!("{} did not answer: {reason}", check.host),
                    None => format!("{} did not answer.", check.host),
                };
                return Ok(result(false, ConnectionTestStage::Reachable, message));
            }
        }
        let readiness = self.engine_readiness(instance_id, true).await?;
        let not_ready = |step: ReadinessStep, fallback: &str| -> Option<String> {
            match readiness
                .stages
                .iter()
                .find(|stage| stage.step == step)
            {
                Some(stage) if stage.status == ReadinessStageStatus::Ready => None,
                Some(stage) => Some(stage.detail.clone().unwrap_or_else(|| fallback.to_owned())),
                None => Some(fallback.to_owned()),
            }
        };
        let checks = [
            (ReadinessStep::RuntimeInstalled, ConnectionTestStage::Reachable, "The runtime was not found."),
            (ReadinessStep::RuntimeReachable, ConnectionTestStage::Reachable, "The runtime did not answer."),
            (ReadinessStep::Authenticated, ConnectionTestStage::Authenticated, "Sign-in could not be confirmed."),
            (ReadinessStep::ModelAvailable, ConnectionTestStage::Models, "No model list was returned."),
        ];
        for (step, stage, fallback) in checks {
            if let Some(detail) = not_ready(step, fallback) {
                let message = if current.is_some() && stage == ConnectionTestStage::Reachable {
                    format!("The endpoint answered, but the runtime is not ready: {detail}")
                } else {
                    detail
                };
                return Ok(result(false, stage, message));
            }
        }
        match readiness
            .stages
            .iter()
            .find(|stage| stage.step == ReadinessStep::SessionStartable)
        {
            Some(stage) if stage.status == ReadinessStageStatus::Failed => Ok(result(
                false,
                ConnectionTestStage::Session,
                stage
                    .detail
                    .clone()
                    .unwrap_or_else(|| "The last session start failed.".to_owned()),
            )),
            Some(stage) if stage.status == ReadinessStageStatus::Ready => Ok(result(
                true,
                ConnectionTestStage::Session,
                "The connection answered, signed in, listed models and can start a session."
                    .to_owned(),
            )),
            _ => Ok(result(
                true,
                ConnectionTestStage::Models,
                "Signed in and models are listed. Session start is not confirmed by this probe."
                    .to_owned(),
            )),
        }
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
                let _ = self.bindings().set(
                    instance_id,
                    record.endpoint.as_deref(),
                    &aliases,
                );
            }
        }
        Ok(())
    }
}
