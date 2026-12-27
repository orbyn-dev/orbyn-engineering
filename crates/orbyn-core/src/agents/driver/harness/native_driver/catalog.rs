//! Model catalog emission, honest auth probing, and reasoning-effort mapping
//! for [`super::OrbynHarnessDriver`].

use std::collections::BTreeSet;

use orbyn_contracts::{AuthState, ModelInfo};
use orbyn_harness::ProviderProfile;

use super::OrbynHarnessConfig;
use crate::agents::driver::ModelCatalog;
use crate::agents::driver::harness::connections::{EffectiveScope, HarnessConnectionsManager};

pub(super) const SETUP_REQUIRED_NOTE: &str =
    "Add an API key or local endpoint in Settings › Orbyn Harness";

pub(super) fn probe_auth_state(
    connections: Option<&HarnessConnectionsManager>,
    has_local_fallback: bool,
) -> (AuthState, Option<String>) {
    match connections {
        Some(mgr) => {
            let usable = mgr
                .list_profiles()
                .is_ok_and(|list| list.iter().any(|p| p.is_usable()));
            if usable {
                (AuthState::LoggedIn, None)
            } else if has_local_fallback {
                (AuthState::NotApplicable, None)
            } else {
                (AuthState::LoggedOut, Some(SETUP_REQUIRED_NOTE.to_owned()))
            }
        }
        None => (AuthState::NotApplicable, None),
    }
}

pub(crate) fn catalog_from_connections(
    connections: Option<&HarnessConnectionsManager>,
    local_fallback: Option<&(OrbynHarnessConfig, ProviderProfile)>,
) -> ModelCatalog {
    if let Some(mgr) = connections
        && let Ok(profiles) = mgr.list_profiles()
        && !profiles.is_empty()
    {
        let global_default_id = mgr
            .resolve_effective_selection(&EffectiveScope::Global)
            .ok()
            .flatten()
            .map(|eff| format!("{}:{}", eff.profile_id, eff.model_id));
        let mut models = Vec::new();
        for p in profiles.iter().filter(|p| p.is_usable()) {
            let mut seen = BTreeSet::new();
            let raw_models: Vec<&str> = if p.allowed_models.is_empty() {
                vec![p.model_id.as_str()]
            } else {
                p.allowed_models.iter().map(String::as_str).collect()
            };
            for model_id in raw_models {
                let mid = model_id.trim();
                if mid.is_empty() || !seen.insert(mid.to_owned()) {
                    continue;
                }
                let full_id = format!("{}:{}", p.profile_id, mid);
                let is_default = global_default_id.as_deref() == Some(full_id.as_str());
                models.push(ModelInfo {
                    id: full_id,
                    label: format!("{} · {}", p.name, mid),
                    description: Some(p.name.clone()),
                    is_default,
                    custom: false,
                    options: vec![if super::routing::is_deepseek_route(
                        p.protocol,
                        &p.normalized_route,
                    ) {
                        crate::agents::driver::effort_option(
                            ["default", "off", "on", "low", "high", "max"],
                            Some("default"),
                        )
                    } else {
                        crate::agents::driver::effort_option(["low", "medium", "high"], None)
                    }],
                    input_modalities: vec!["text".into()],
                    context_window: p.capabilities.max_context_tokens,
                    supports_tools: Some(p.tools_permitted),
                    upgrade: None,
                });
            }
        }
        if !models.is_empty() && !models.iter().any(|m| m.is_default) {
            models[0].is_default = true;
        }
        if !models.is_empty() {
            return ModelCatalog::engine(models);
        }
    }
    if let Some((cfg, p)) = local_fallback {
        return ModelCatalog::engine(vec![ModelInfo {
            id: p.model_id.clone(),
            label: p.model_id.clone(),
            description: Some("Orbyn Harness local model".into()),
            is_default: true,
            custom: false,
            options: Vec::new(),
            input_modalities: vec!["text".into()],
            context_window: None,
            supports_tools: Some(cfg.tools_verified),
            upgrade: None,
        }]);
    }
    ModelCatalog::engine(Vec::new())
}

pub(super) fn normalize_effort(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim().to_ascii_lowercase();
    if trimmed.is_empty()
        || matches!(trimmed.as_str(), "default" | "auto")
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(trimmed)
}

pub(super) fn anthropic_thinking_budget_for_effort(effort: &str) -> Option<u32> {
    match effort {
        "low" => Some(1024),
        "medium" => Some(4096),
        "high" => Some(8192),
        "xhigh" | "max" => Some(16_384),
        _ => None,
    }
}
