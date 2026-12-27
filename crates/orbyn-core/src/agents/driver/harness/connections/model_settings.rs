//! Persist only model declarations and preferences. Tool authority stays in probe state.
use std::collections::BTreeMap;

use orbyn_harness::HarnessModelDetails;
use serde::{Deserialize, Serialize};

use super::{HarnessConnectionError, ManagedProviderProfile, UpsertProfileSpec};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessModelSettings {
    pub detected: Option<HarnessModelDetails>,
    pub overrides: Option<HarnessModelDetails>,
    pub preferred_effort: Option<String>,
}

fn valid_tag(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn valid_details(id: &str, d: &HarnessModelDetails) -> bool {
    d.id == id
        && d.name
            .as_deref()
            .is_none_or(|s| s.len() <= 512 && !s.chars().any(char::is_control))
        && [d.context_window, d.max_input_tokens, d.max_output_tokens]
            .into_iter()
            .flatten()
            .all(|v| (1..=u64::from(u32::MAX)).contains(&v))
        && [&d.input_modalities, &d.output_modalities, &d.effort_levels]
            .into_iter()
            .flatten()
            .all(|tags| tags.len() <= 32 && tags.iter().all(|s| valid_tag(s)))
        && d.default_effort.as_deref().is_none_or(|e| {
            valid_tag(e)
                && d.effort_levels
                    .as_ref()
                    .is_none_or(|levels| levels.iter().any(|l| l == e))
        })
        && matches!(
            d.messages_system_prompt_update.as_deref(),
            None | Some("leading-only" | "in-history")
        )
        && matches!(
            d.messages_tool_update.as_deref(),
            None | Some("leading-only" | "addition-only")
        )
}

fn compatible(a: &HarnessModelDetails, b: &HarnessModelDetails) -> bool {
    [
        (a.supports_tools, b.supports_tools),
        (a.supports_parallel_tools, b.supports_parallel_tools),
        (a.supports_streaming, b.supports_streaming),
        (a.supports_structured_output, b.supports_structured_output),
        (a.supports_thinking, b.supports_thinking),
        (a.supports_disabled_thinking, b.supports_disabled_thinking),
        (a.supports_manual_thinking, b.supports_manual_thinking),
        (a.supports_adaptive_thinking, b.supports_adaptive_thinking),
    ]
    .into_iter()
    .all(|pair| pair != (Some(false), Some(true)))
        && [
            (&a.input_modalities, &b.input_modalities),
            (&a.output_modalities, &b.output_modalities),
            (&a.effort_levels, &b.effort_levels),
        ]
        .into_iter()
        .all(|(known, manual)| {
            known
                .as_ref()
                .zip(manual.as_ref())
                .is_none_or(|(k, m)| m.iter().all(|s| k.contains(s)))
        })
        && [
            (a.context_window, b.context_window),
            (a.max_input_tokens, b.max_input_tokens),
            (a.max_output_tokens, b.max_output_tokens),
        ]
        .into_iter()
        .all(|(known, manual)| known.zip(manual).is_none_or(|(k, m)| m <= k))
}

impl HarnessModelSettings {
    pub(super) fn valid(&self, id: &str) -> bool {
        let facts = [self.detected.as_ref(), self.overrides.as_ref()];
        id.len() <= 512
            && facts.into_iter().flatten().all(|d| valid_details(id, d))
            && self
                .detected
                .as_ref()
                .zip(self.overrides.as_ref())
                .is_none_or(|(a, b)| compatible(a, b))
            && self.preferred_effort.as_deref().is_none_or(valid_tag)
    }
}

pub(super) fn apply_settings(
    profile: &mut ManagedProviderProfile,
    spec: &mut UpsertProfileSpec,
    previous: Option<&ManagedProviderProfile>,
    secret: Option<&str>,
) -> Result<(), HarnessConnectionError> {
    let invalid = || {
        HarnessConnectionError::InvalidModelId("Check the model settings and token limits.".into())
    };
    if spec.max_context_tokens == Some(0)
        || (spec.clear_context_limit && spec.max_context_tokens.is_some())
    {
        return Err(invalid());
    }
    if spec.clear_context_limit {
        profile.capabilities.max_context_tokens = None;
    }
    let same_route = previous.filter(|old| {
        old.revision == profile.revision && old.extra_headers == profile.extra_headers
    });
    let enabled = |id: &String| profile.allowed_models.contains(id);
    // An omitted map preserves existing entries. An empty map resets all.
    // Nonempty maps replace named entries only, including an explicit {} reset.
    let mut settings = BTreeMap::new();
    if let Some(old) = same_route
        && !spec.model_settings.as_ref().is_some_and(BTreeMap::is_empty)
    {
        settings.extend(
            old.model_settings
                .iter()
                .filter(|(id, _)| enabled(id))
                .map(|(id, entry)| (id.clone(), entry.clone())),
        );
    }
    if let Some(entries) = spec.model_settings.take() {
        if entries.len() > 8192
            || entries
                .iter()
                .any(|(id, entry)| !enabled(id) || !entry.valid(id))
        {
            return Err(invalid());
        }
        if let Some(key) = secret {
            let encoded = serde_json::to_string(&entries).map_err(|_| invalid())?;
            let escaped = serde_json::to_string(key).map_err(|_| invalid())?;
            if encoded.contains(&escaped[1..escaped.len() - 1]) {
                return Err(invalid());
            }
        }
        for (id, entry) in entries {
            if entry == HarnessModelSettings::default() {
                settings.remove(&id);
            } else {
                settings.insert(id, entry);
            }
        }
        if settings.len() > 8192 {
            return Err(invalid());
        }
    }
    profile.model_settings = settings;
    if previous.is_some() && (same_route.is_none() || secret.is_some()) {
        profile.clear_detected_models();
    }
    if profile
        .model_settings
        .keys()
        .any(|id| !super::super::native_driver::validate_preference(profile, id))
    {
        return Err(HarnessConnectionError::InvalidModelId(
            "Choose an available effort for this model or reset to the provider default.".into(),
        ));
    }
    if let Some(old) = same_route
        && (old.allowed_models != profile.allowed_models
            || old.model_settings != profile.model_settings
            || old.capabilities.max_context_tokens != profile.capabilities.max_context_tokens)
    {
        profile.capabilities.version = old.capabilities.version.saturating_add(1);
    }
    Ok(())
}

impl ManagedProviderProfile {
    pub(super) fn clear_detected_models(&mut self) {
        self.model_settings.retain(|_, entry| {
            entry.detected = None;
            if entry.overrides.is_none() {
                entry.preferred_effort = None;
            }
            entry.overrides.is_some()
        });
    }

    pub(super) fn invalidate_probe(&mut self) {
        self.probe_generation = ulid::Ulid::generate().to_string();
        self.model_evidence.clear();
        self.capabilities.version = self.capabilities.version.saturating_add(1);
        self.reset_primary();
    }
}
