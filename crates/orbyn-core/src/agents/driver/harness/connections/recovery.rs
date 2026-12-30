//! An older service rewrites the registry without model settings or probe generations.
//! The companion keeps preferences only. No saved proof can cross that boundary.
use super::*;
use crate::util::sha256_hex;
use orbyn_harness::HarnessModelDetails;

const MODELS: &str = "harness_connections:models:v1";
type Settings = BTreeMap<String, HarnessModelSettings>;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
    binding: String,
    generation: String,
    settings: Settings,
    pending: Settings,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Pending(BTreeMap<String, Record>);

fn storage(error: impl std::fmt::Display) -> HarnessConnectionError {
    HarnessConnectionError::Storage(error.to_string())
}

// Do not copy endpoint headers or credentials to the companion.
fn binding(p: &ManagedProviderProfile) -> Result<String, HarnessConnectionError> {
    let identity = serde_json::to_vec(&(
        &p.profile_id,
        p.revision,
        &p.normalized_route,
        p.protocol,
        p.url_mode,
        p.auth_mode,
        &p.credential_ref,
        p.explicit_local_trust,
        &p.extra_headers,
    ))
    .map_err(storage)?;
    Ok(sha256_hex(&identity))
}

impl HarnessConnectionsManager {
    pub(super) fn load_state(&self) -> Result<PersistedConnectionsState, HarnessConnectionError> {
        let (main, models) = self
            .store
            .setting_pair(STORAGE_KEY, MODELS)
            .map_err(storage)?;
        let Some(main) = main else {
            return Ok(Default::default());
        };
        let mut state: PersistedConnectionsState = serde_json::from_str(&main).map_err(storage)?;
        let models = models.as_deref().unwrap_or("{}");
        let saved: BTreeMap<String, Record> = serde_json::from_str(models).map_err(storage)?;
        for (id, mut record) in saved {
            let Some(p) = state.profiles.get_mut(&id) else {
                continue;
            };
            if p.probe_generation.is_empty() {
                // A legacy writer cannot prove it kept the same key. Use a stable
                // replacement generation until the next write and require new checks.
                let restricted = p.verification == VerificationState::Restricted;
                p.invalidate_probe();
                if restricted {
                    p.verification = VerificationState::Restricted;
                }
                let current = binding(p)?;
                p.probe_generation =
                    sha256_hex(format!("{}{current}", record.generation).as_bytes());
                if restricted || p.credential_revoked || record.binding != current {
                    continue;
                }
                record.generation.clone_from(&p.probe_generation);
                record.pending.append(&mut record.settings);
                record
                    .pending
                    .retain(|model, entry| p.allows_model(model) && entry.valid(model));
                for (model, entry) in &record.pending {
                    p.model_settings.insert(model.clone(), limits_only(entry));
                }
            }
            if !record.pending.is_empty()
                && record.generation == p.probe_generation
                && record.binding == binding(p)?
                && !p.credential_revoked
            {
                record.settings.clear();
                state.pending.0.insert(id, record);
            }
        }
        // Profiles predating both records need a stable first generation too.
        for p in state.profiles.values_mut() {
            if p.credential_status == CredentialStatus::Legacy {
                if p.owns_key()
                    && !p.credential_revoked
                    && p.auth_mode != AuthMode::NoneLocalTrusted
                {
                    p.legacy_key_possible = true;
                } else {
                    p.credential_status = CredentialStatus::Missing;
                }
            }
            if p.probe_generation.is_empty() {
                p.probe_generation = binding(p)?;
            }
        }
        Ok(state)
    }

    pub(super) fn save_state(
        &self,
        state: &PersistedConnectionsState,
    ) -> Result<(), HarnessConnectionError> {
        let mut saved = BTreeMap::new();
        for (id, p) in &state.profiles {
            let mut record = Record {
                binding: binding(p)?,
                generation: p.probe_generation.clone(),
                settings: p.model_settings.clone(),
                pending: Settings::new(),
            };
            if let Some(old) = state.pending.0.get(id)
                && old.generation == record.generation
                && old.binding == record.binding
                && !p.credential_revoked
            {
                record.pending.clone_from(&old.pending);
                record.pending.retain(|model, _| p.allows_model(model));
            }
            for id in record.pending.keys() {
                record.settings.remove(id);
            }
            saved.insert(id, record);
        }
        let main = serde_json::to_string(state).map_err(storage)?;
        let models = serde_json::to_string(&saved).map_err(storage)?;
        self.store
            .set_settings_atomic(&[(STORAGE_KEY, &main), (MODELS, &models)])
            .map_err(storage)
    }
}

fn limits_only(entry: &HarnessModelSettings) -> HarnessModelSettings {
    let deny = |value: Option<bool>| value.filter(|&v| !v);
    let text_only = |v: &[String]| v.iter().filter(|s| s.as_str() == "text").cloned().collect();
    let limits = |d: &HarnessModelDetails| HarnessModelDetails {
        id: d.id.clone(),
        context_window: d.context_window,
        max_input_tokens: d.max_input_tokens,
        max_output_tokens: d.max_output_tokens,
        supports_tools: deny(d.supports_tools),
        supports_parallel_tools: deny(d.supports_parallel_tools),
        supports_streaming: deny(d.supports_streaming),
        supports_structured_output: deny(d.supports_structured_output),
        supports_thinking: deny(d.supports_thinking),
        supports_adaptive_thinking: deny(d.supports_adaptive_thinking),
        supports_manual_thinking: deny(d.supports_manual_thinking),
        supports_disabled_thinking: deny(d.supports_disabled_thinking),
        effort_levels: d.effort_levels.as_ref().map(|_| Vec::new()),
        input_modalities: d.input_modalities.as_deref().map(text_only),
        output_modalities: d.output_modalities.as_deref().map(text_only),
        ..Default::default()
    };
    HarnessModelSettings {
        detected: entry.detected.as_ref().map(limits),
        overrides: entry.overrides.as_ref().map(limits),
        preferred_effort: None,
    }
}

impl Pending {
    pub(super) fn edited(&mut self, id: &str, patch: Option<&Settings>) {
        if let (Some(record), Some(edits)) = (self.0.get_mut(id), patch) {
            record
                .pending
                .retain(|model, _| !edits.is_empty() && !edits.contains_key(model));
        }
    }

    pub(super) fn recheck(
        &mut self,
        p: &mut ManagedProviderProfile,
        model: &str,
        listing: &[HarnessModelDetails],
    ) {
        let Some(record) = self.0.get_mut(&p.profile_id) else {
            return;
        };
        let Some(saved) = record.pending.get(model) else {
            return;
        };
        let Some(fresh) = listing.iter().find(|row| row.id == model) else {
            return;
        };
        // A successful text check alone cannot substantiate a past image,
        // reasoning or other capability declaration on a reused profile ID.
        if let Some(manual) = &saved.overrides
            && !confirmed(fresh, manual)
        {
            return;
        }
        let mut restored = saved.clone();
        restored.detected = Some(fresh.clone());
        if !restored.valid(model) {
            return;
        }
        p.model_settings.insert(model.to_owned(), restored);
        if super::super::native_driver::validate_preference(p, model) {
            record.pending.remove(model);
        } else {
            p.model_settings
                .insert(model.to_owned(), limits_only(saved));
        }
    }
}

// valid() also checks that explicit lists are subsets of the new declarations.
fn confirmed(d: &HarnessModelDetails, m: &HarnessModelDetails) -> bool {
    [
        (d.supports_tools, m.supports_tools),
        (d.supports_parallel_tools, m.supports_parallel_tools),
        (d.supports_streaming, m.supports_streaming),
        (d.supports_structured_output, m.supports_structured_output),
        (d.supports_thinking, m.supports_thinking),
        (d.supports_disabled_thinking, m.supports_disabled_thinking),
        (d.supports_manual_thinking, m.supports_manual_thinking),
        (d.supports_adaptive_thinking, m.supports_adaptive_thinking),
    ]
    .into_iter()
    .all(|pair| pair != (None, Some(true)))
        && (m.effort_levels.is_none() || d.effort_levels.is_some())
        && [&m.input_modalities, &m.output_modalities]
            .into_iter()
            .zip([&d.input_modalities, &d.output_modalities])
            .all(|(manual, fresh)| {
                fresh.is_some() || manual.iter().flatten().all(|id| id == "text")
            })
        && m.messages_system_prompt_update
            .as_ref()
            .is_none_or(|v| Some(v) == d.messages_system_prompt_update.as_ref())
        && m.messages_tool_update
            .as_ref()
            .is_none_or(|v| Some(v) == d.messages_tool_update.as_ref())
}
