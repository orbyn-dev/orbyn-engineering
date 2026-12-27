//! Only the explicit probe path can create verification evidence.
use std::time::{SystemTime, UNIX_EPOCH};

use orbyn_harness::{CapabilitySnapshot, CustomEndpointCapabilities, VerificationState};
use serde::{Deserialize, Serialize};

use super::{
    CancellationToken, HarnessConnectionError, HarnessConnectionsManager, ManagedProviderProfile,
    ProbePolicy, ProfileConnectionTestResult,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEvidence {
    pub revision: u64,
    pub tested_at_ms: u64,
    pub verification: VerificationState,
    pub capabilities: CapabilitySnapshot,
}

impl ManagedProviderProfile {
    fn tool_declarations(&self, id: &str) -> [Option<bool>; 2] {
        let entry = self.model_settings.get(id);
        [
            entry.and_then(|s| s.detected.as_ref()),
            entry.and_then(|s| s.overrides.as_ref()),
        ]
        .map(|d| d.and_then(|f| f.supports_tools))
    }

    pub(super) fn retain_evidence(&mut self, previous: &Self) {
        if self.probe_generation != previous.probe_generation {
            return;
        }
        for (id, entry) in &previous.model_evidence {
            if self.allows_model(id) && self.tool_declarations(id) == previous.tool_declarations(id)
            {
                self.model_evidence.insert(id.clone(), entry.clone());
            }
        }
        if self.tool_declarations(&self.model_id) != previous.tool_declarations(&self.model_id) {
            self.reset_primary();
        }
    }

    pub(super) fn reset_primary(&mut self) {
        let version = self.capabilities.version;
        self.verification = if self.credential_revoked {
            VerificationState::Restricted
        } else {
            VerificationState::Configured
        };
        self.endpoint_capabilities = Default::default();
        self.capabilities = self
            .endpoint_capabilities
            .to_snapshot(self.capabilities.max_context_tokens);
        self.capabilities.version = version;
        self.tools_permitted = false;
    }

    pub(crate) fn model_proof(&self, id: &str) -> (VerificationState, CapabilitySnapshot) {
        let mut caps = self.capabilities.clone();
        let state = if !self.allows_model(id)
            || self.credential_revoked
            || self.verification == VerificationState::Restricted
        {
            VerificationState::Restricted
        } else if id == self.model_id {
            if !self.tools_permitted {
                caps.observed_tools = None;
            }
            self.verification
        } else if let Some(proof) = self
            .model_evidence
            .get(id)
            .filter(|p| p.revision == self.revision)
        {
            caps = proof.capabilities.clone();
            caps.version = self.capabilities.version;
            caps.max_context_tokens = self.capabilities.max_context_tokens;
            proof.verification
        } else {
            VerificationState::Configured
        };
        if matches!(
            state,
            VerificationState::Configured | VerificationState::Restricted
        ) {
            caps.observed_tools = None;
            caps.observed_streaming = None;
        }
        if self.tool_declarations(id).contains(&Some(false)) {
            caps.observed_tools = Some(false);
        }
        (state, caps)
    }

    pub(super) fn record_probe(
        &mut self,
        id: &str,
        success: bool,
        tested_tools: bool,
        verification: VerificationState,
        observed: CustomEndpointCapabilities,
    ) {
        // A lighter check is not a tool retest. Keep the original timestamp
        // and version so a concurrent explicit tool refusal can still publish.
        if success
            && !tested_tools
            && observed.tools == orbyn_harness::CapabilitySupport::Unverified
        {
            let prior = self.model_proof(id).0;
            if prior == VerificationState::ToolsVerified
                || (prior == VerificationState::TextVerified
                    && verification == VerificationState::Reachable)
            {
                return;
            }
        }
        self.capabilities.version = self.capabilities.version.saturating_add(1);
        if !success {
            self.model_evidence.remove(id);
            if id == self.model_id {
                self.reset_primary();
            }
            return;
        }
        let mut capabilities = observed.to_snapshot(self.capabilities.max_context_tokens);
        capabilities.version = self.capabilities.version;
        if id == self.model_id {
            self.verification = verification;
            self.endpoint_capabilities = observed;
            self.capabilities = capabilities.clone();
            self.tools_permitted = capabilities.tools_verified(verification);
        }
        self.model_evidence.insert(
            id.to_owned(),
            ModelEvidence {
                revision: self.revision,
                tested_at_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
                verification,
                capabilities,
            },
        );
    }
}

#[derive(Debug, Deserialize)]
pub struct ProbeBinding {
    pub revision: u64,
    pub probe_generation: String,
    pub capability_version: u32,
}
impl ProbeBinding {
    pub(super) fn matches(&self, p: &ManagedProviderProfile) -> bool {
        self.revision == p.revision
            && self.probe_generation == p.probe_generation
            && self.capability_version == p.capabilities.version
    }
}

impl HarnessConnectionsManager {
    pub async fn test_model_connection(
        &self,
        profile_id: &str,
        model_id: Option<&str>,
        policy: ProbePolicy,
        cancel: CancellationToken,
    ) -> Result<ProfileConnectionTestResult, HarnessConnectionError> {
        self.test_bound_model_connection(profile_id, model_id, None, policy, cancel)
            .await
    }

    pub async fn test_profile_connection(
        &self,
        profile_id: &str,
        allow_metered_text_probe: bool,
        cancel: CancellationToken,
    ) -> Result<ProfileConnectionTestResult, HarnessConnectionError> {
        let policy = ProbePolicy {
            allow_metered_text_probe,
            allow_metered_tool_probe: false,
            timeout: None,
        };
        self.test_profile_connection_with_policy(profile_id, policy, cancel)
            .await
    }

    pub async fn test_profile_connection_with_policy(
        &self,
        profile_id: &str,
        policy: ProbePolicy,
        cancel: CancellationToken,
    ) -> Result<ProfileConnectionTestResult, HarnessConnectionError> {
        self.test_model_connection(profile_id, None, policy, cancel)
            .await
    }
}
