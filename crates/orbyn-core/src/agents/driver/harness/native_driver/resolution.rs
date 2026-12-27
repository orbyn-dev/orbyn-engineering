//! Resolve one exact model for display and admission. Declarations may narrow
//! the transport's options but never replace a successful model-specific probe.
use orbyn_contracts::ModelOption;
use orbyn_harness::{ProviderProfile, ProviderProtocol};

use super::routing::is_deepseek_route;
use crate::agents::driver::effort_option;
use crate::agents::driver::harness::connections::ManagedProviderProfile;
use crate::error::{CoreError, Result};

pub(super) struct ModelResolution {
    levels: Vec<String>,
    preferred: Option<String>,
    pub context: Option<u64>,
    pub tools: bool,
    proof: Option<(
        orbyn_harness::VerificationState,
        orbyn_harness::CapabilitySnapshot,
    )>,
    pub name: Option<String>,
    pub text: bool,
}

impl ModelResolution {
    // A saved preference can outlive a provider capability. UI and dispatch
    // both inherit only current choices. Explicit requests still need validation.
    fn inherited_effort(&self) -> Option<&str> {
        self.preferred
            .as_deref()
            .filter(|v| self.levels.iter().any(|l| l == v))
    }

    pub fn options(&self) -> Vec<ModelOption> {
        if self.levels.is_empty() {
            return Vec::new();
        }
        let preferred = self.inherited_effort().unwrap_or("default");
        vec![effort_option(
            std::iter::once("default").chain(self.levels.iter().map(String::as_str)),
            Some(preferred),
        )]
    }

    pub fn effort(&self, explicit: Option<&str>) -> Result<Option<String>> {
        if !self.text {
            return Err(CoreError::Invalid(
                "Choose a model that accepts and returns text.".into(),
            ));
        }
        let Some(raw) = explicit.or_else(|| self.inherited_effort()) else {
            return Ok(None);
        };
        let value = raw.trim().to_ascii_lowercase();
        if matches!(value.as_str(), "" | "auto" | "default") {
            return Ok(None);
        }
        if self.levels.contains(&value) {
            return Ok(Some(value));
        }
        Err(CoreError::Invalid(
            "This effort is unavailable. Reset effort to provider default in Harness settings or choose another model.".into(),
        ))
    }

    pub fn constrain(&self, mut profile: ProviderProfile) -> ProviderProfile {
        if let Some((verification, capabilities)) = &self.proof {
            profile.verification = *verification;
            profile.capabilities = capabilities.clone();
        }
        profile.capabilities.max_context_tokens = self.context;
        if !self.tools {
            profile.capabilities.observed_tools = None;
        }
        profile
    }
}

// Image inputs use the same origin across Chat, Messages and Responses.
pub(super) fn is_deepseek_origin(route: &str) -> bool {
    reqwest::Url::parse(route).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("api.deepseek.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

pub(super) fn resolve(profile: &ManagedProviderProfile, id: &str) -> ModelResolution {
    let proof = profile.model_proof(id);
    let settings = profile.model_settings.get(id);
    let facts = [
        settings.and_then(|s| s.overrides.as_ref()),
        settings.and_then(|s| s.detected.as_ref()),
    ];
    let details = || facts.into_iter().flatten();
    let deepseek = is_deepseek_route(profile.protocol, &profile.normalized_route);
    let mut levels = Vec::new();
    if details().all(|d| d.supports_thinking != Some(false)) {
        if !deepseek && profile.protocol == ProviderProtocol::AnthropicMessages {
            levels = super::super::messages_thinking::MessagesThinking::for_model(profile, id)
                .levels(facts);
        } else {
            if deepseek {
                levels.extend(["off".to_owned(), "on".to_owned()]);
            }
            let allowed: &[&str] = if deepseek {
                &["low", "high", "max"]
            } else {
                &["none", "minimal", "low", "medium", "high", "xhigh"]
            };
            let reported = details().find_map(|d| d.effort_levels.as_ref());
            if let Some(order) = reported {
                for level in order {
                    if allowed.contains(&level.as_str())
                        && !levels.contains(level)
                        && details().all(|d| {
                            d.effort_levels
                                .as_ref()
                                .is_none_or(|values| values.contains(level))
                        })
                    {
                        levels.push(level.clone());
                    }
                }
            } else if deepseek {
                levels.extend(allowed.iter().map(|v| v.to_string()));
            }
        }
    }
    ModelResolution {
        preferred: settings.and_then(|s| s.preferred_effort.clone()),
        levels,
        context: details()
            .filter_map(|d| d.context_window)
            .chain(profile.capabilities.max_context_tokens)
            .min(),
        tools: proof.1.tools_verified(proof.0),
        proof: Some(proof),
        text: details().all(|d| {
            [&d.input_modalities, &d.output_modalities]
                .into_iter()
                .flatten()
                .all(|list| list.iter().any(|s| s == "text"))
        }),
        name: details()
            .find_map(|d| d.name.clone())
            .filter(|n| !n.trim().is_empty()),
    }
}

pub(in crate::agents::driver::harness) fn validate_preference(
    profile: &ManagedProviderProfile,
    id: &str,
) -> bool {
    let resolved = resolve(profile, id);
    resolved
        .preferred
        .as_deref()
        .is_none_or(|e| resolved.effort(Some(e)).is_ok())
}

/// The choices pinned alongside a provider plan. Nested turns must not
/// reconstruct these from connection-wide defaults.
#[derive(Clone, Default)]
pub(crate) struct TurnPolicy {
    pub(super) effort: Option<String>,
    pub(super) budget: super::super::request_budget::RequestBudget,
}

// The standalone local fallback has no effort declaration in its catalog.
pub(super) fn local_policy(effort: Option<&str>) -> Result<TurnPolicy> {
    if effort.is_some_and(|v| !matches!(v.trim(), "" | "default" | "auto")) {
        return Err(CoreError::UnsupportedOption(
            "The local model has no effort setting.".into(),
        ));
    }
    Ok(TurnPolicy::default())
}

pub(crate) fn managed_turn(
    profile: &ManagedProviderProfile,
    id: &str,
    effort: Option<&str>,
) -> Result<(ProviderProfile, TurnPolicy)> {
    if !profile.is_usable() || !profile.allows_model(id) {
        return Err(CoreError::Invalid(
            "Choose an enabled Harness model.".into(),
        ));
    }
    let resolved = resolve(profile, id);
    let policy = TurnPolicy {
        effort: resolved.effort(effort)?,
        budget: super::super::request_budget::RequestBudget::for_model(
            profile,
            id,
            resolved.context,
        ),
    };
    Ok((
        resolved.constrain(super::routing::managed_to_provider_profile(profile)),
        policy,
    ))
}

#[test]
fn compatible_gateway_paths_do_not_select_deepseek() {
    for (protocol, path) in [
        (ProviderProtocol::OpenAiChatCompletions, "chat/completions"),
        (ProviderProtocol::AnthropicMessages, "anthropic/v1/messages"),
    ] {
        for origin in [
            "https://gateway.example",
            "https://other.deepseek.com",
            "https://api.deepseek.com.example",
            "https://api.deepseek.com@other.example",
            "http://api.deepseek.com",
        ] {
            assert!(!is_deepseek_route(protocol, &format!("{origin}/{path}")));
        }
        assert!(is_deepseek_route(
            protocol,
            &format!("https://api.deepseek.com/{path}")
        ));
    }
}

#[test]
fn sparse_endpoint_recovers_inherited_effort_only() {
    let mut model = ModelResolution {
        levels: vec![],
        preferred: Some("medium".into()),
        context: None,
        tools: false,
        proof: None,
        name: None,
        text: true,
    };
    assert_eq!(model.effort(None).unwrap(), None);
    assert!(model.effort(Some("medium")).is_err());
    model.levels.push("medium".into());
    assert_eq!(model.effort(None).unwrap().as_deref(), Some("medium"));
    assert_eq!(model.effort(Some("default")).unwrap(), None);
}

#[test]
fn managed_turn_pins_exact_effort_limits_and_text_permission() {
    use crate::agents::driver::harness::connections::{
        HarnessConnectionsManager, HarnessModelSettings,
    };
    use crate::agents::driver::harness::credentials::MemoryHarnessCredentialResolver;
    use crate::testing::TempDir;
    use std::sync::Arc;
    let dir = TempDir::new();
    let store =
        Arc::new(crate::store::Store::open(&dir.path().join("orbyn.sqlite3"), "test").unwrap());
    let mgr =
        HarnessConnectionsManager::new(store, Arc::new(MemoryHarnessCredentialResolver::new()));
    let mut spec = super::tests::local_profile_spec("managed", "http://127.0.0.1:18082", "primary");
    spec.allowed_models = Some(vec!["secondary".into(), "audio".into()]);
    let mut models = std::collections::BTreeMap::new();
    models.insert(
        "secondary".into(),
        HarnessModelSettings {
            preferred_effort: Some("high".into()),
            overrides: Some(orbyn_harness::HarnessModelDetails {
                id: "secondary".into(),
                effort_levels: Some(vec!["high".into(), "low".into()]),
                max_output_tokens: Some(256),
                context_window: Some(8192),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    models.insert(
        "audio".into(),
        HarnessModelSettings {
            overrides: Some(orbyn_harness::HarnessModelDetails {
                id: "audio".into(),
                input_modalities: Some(vec!["audio".into()]),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    spec.model_settings = Some(models);
    let profile = mgr.upsert_profile(spec).unwrap();
    use crate::agents::driver::harness::connections::EffectiveScope;
    use crate::agents::selection::{LEGACY_EFFORT, harness_effort};
    let project = "project";
    for (scope, id) in [
        (EffectiveScope::Global, "primary"),
        (
            EffectiveScope::Project {
                project_id: project.into(),
            },
            "secondary",
        ),
        (
            EffectiveScope::CrewWorker {
                project_id: project.into(),
                worker_preset: "reviewer".into(),
            },
            "primary",
        ),
    ] {
        mgr.set_scope_selection(scope, Some("managed".into()), Some(id.into()))
            .unwrap();
    }
    for legacy in [false, true] {
        let mut run = super::tests::test_run_spec("thread", None, None);
        if legacy {
            run.options.insert(LEGACY_EFFORT.into(), "high".into());
        } else {
            run.effort = Some("high".into());
        }
        for crew in [false, true] {
            run.crew_task = crew.then(|| "reviewer".into());
            let (selected, id) =
                super::routing::resolve_managed_selection(&mgr, &run, Some(project), None, None)
                    .unwrap()
                    .unwrap();
            let effort = harness_effort(run.effort.as_deref(), &run.options);
            assert_eq!(id, if crew { "primary" } else { "secondary" });
            assert_eq!(managed_turn(&selected, &id, effort).is_ok(), !crew);
        }
    }
    assert!(local_policy(Some("high")).is_err());
    assert!(local_policy(Some("default")).is_ok());
    let (selected, policy) = managed_turn(&profile, "secondary", None).unwrap();
    assert_eq!(policy.effort.as_deref(), Some("high"));
    assert_eq!(selected.capabilities.max_context_tokens, Some(8192));
    assert!(!selected.capabilities.tools_verified(selected.verification));
    let mut body = serde_json::json!({"messages":[]});
    policy
        .budget
        .apply(&mut body, "max_completion_tokens", &[])
        .unwrap();
    assert_eq!(body["max_completion_tokens"], 256);
    assert_eq!(
        managed_turn(&profile, "secondary", Some("low"))
            .unwrap()
            .1
            .effort
            .as_deref(),
        Some("low")
    );
    assert!(managed_turn(&profile, "secondary", Some("medium")).is_err());
    assert!(managed_turn(&profile, "audio", None).is_err());
    assert!(managed_turn(&profile, "removed", None).is_err());
    assert!(
        managed_turn(&profile, "primary", None)
            .unwrap()
            .1
            .effort
            .is_none()
    );
}
