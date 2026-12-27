//! Single-admission provider routing for [`super::OrbynHarnessDriver`].
//!
//! Resolves the effective provider profile and model once per run, validates
//! session revision bindings (failing closed on destination changes or revoked
//! credentials), pins an immutable [`AdmittedProviderPlan`], and constructs the
//! matching native [`ModelTransport`] strictly from `plan.protocol`.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_harness::protocol::deepseek::DeepSeekThinking;
use orbyn_harness::{
    AdmittedProviderPlan, AnthropicRequestOptions, CacheInputAccounting, ChatRequestOptions,
    DeepSeekChatOptions, DeepSeekMessagesOptions, ModelChunk, ModelTransport, NormalizedUsage,
    ProviderProfile, ProviderProtocol, ResponsesToolDef, ToolDefinition, TurnInput, UsageDelta,
    VerificationState,
};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::OrbynHarnessConfig;
use super::catalog::{anthropic_thinking_budget_for_effort, normalize_effort};
use super::coding::CodingModePolicy;
use crate::agents::driver::RunSpec;
use crate::agents::driver::harness::connections::{
    EffectiveScope, HarnessConnectionError, HarnessConnectionsManager, ManagedProviderProfile,
};
use crate::agents::driver::harness::credentials::HarnessCredentialResolver;
use crate::agents::driver::harness::responses_transport::OpenAiResponsesTransport;
use crate::agents::driver::harness::transport::{AnthropicMessagesTransport, OpenAiChatTransport};
use crate::agents::driver::harness::verify_cmd::ApprovedVerificationProfile;
use crate::error::{CoreError, Result};
use crate::store::Store;

const SESSION_BINDING_PREFIX: &str = "orbyn-harness:v1:";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HarnessSessionBinding {
    pub version: u8,
    pub profile_id: String,
    pub revision: u64,
    pub model_id: String,
}

pub(crate) fn encode_session_binding(plan: &AdmittedProviderPlan) -> Option<String> {
    let binding = HarnessSessionBinding {
        version: 1,
        profile_id: plan.profile_id.clone(),
        revision: plan.revision,
        model_id: plan.requested_model.clone(),
    };
    serde_json::to_string(&binding)
        .ok()
        .map(|json| format!("{SESSION_BINDING_PREFIX}{json}"))
}

pub(crate) fn decode_session_binding(raw: &str) -> Option<HarnessSessionBinding> {
    let parsed: HarnessSessionBinding =
        serde_json::from_str(raw.strip_prefix(SESSION_BINDING_PREFIX)?).ok()?;
    (parsed.version == 1 && !parsed.profile_id.trim().is_empty()).then_some(parsed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteSource {
    ManagedProfile,
    LocalReadOnlyFallback,
}

pub(crate) struct AdmittedRoute {
    pub plan: AdmittedProviderPlan,
    pub source: RouteSource,
    pub raw_endpoint_url: String,
    pub transport: Arc<RoutedTransport>,
}

impl AdmittedRoute {
    pub(crate) fn scrub(&self, text: &str) -> String {
        scrub_endpoint_text(text, &self.plan.normalized_route, &self.raw_endpoint_url)
    }
}

enum TransportKind {
    OpenAiChat(OpenAiChatTransport),
    OpenAiResponses(OpenAiResponsesTransport),
    AnthropicMessages(AnthropicMessagesTransport),
}

/// Protocol-specific `ModelTransport` wrapper accumulating observed usage across steps.
pub(crate) struct RoutedTransport {
    inner: TransportKind,
    usage: Mutex<Option<NormalizedUsage>>,
}

impl RoutedTransport {
    pub(crate) fn from_plan(
        plan: &AdmittedProviderPlan,
        credentials: Arc<dyn HarnessCredentialResolver>,
        tools: Vec<ToolDefinition>,
        raw_url: &str,
    ) -> Result<Self> {
        Self::from_plan_with_effort(plan, credentials, tools, raw_url, None)
    }

    pub(super) fn from_plan_with_effort(
        plan: &AdmittedProviderPlan,
        credentials: Arc<dyn HarnessCredentialResolver>,
        tools: Vec<ToolDefinition>,
        raw_url: &str,
        effort: Option<&str>,
    ) -> Result<Self> {
        Self::from_plan_for_route(
            plan,
            credentials,
            tools,
            raw_url,
            effort,
            is_deepseek_route(plan.protocol, &plan.normalized_route),
        )
    }

    pub(super) fn from_plan_for_route(
        plan: &AdmittedProviderPlan,
        credentials: Arc<dyn HarnessCredentialResolver>,
        tools: Vec<ToolDefinition>,
        raw_url: &str,
        effort: Option<&str>,
        direct_deepseek: bool,
    ) -> Result<Self> {
        let map_err = |msg: String| {
            CoreError::Invalid(scrub_endpoint_text(&msg, &plan.normalized_route, raw_url))
        };
        let normalized_effort = normalize_effort(effort);
        let inner = match plan.protocol {
            ProviderProtocol::OpenAiChatCompletions => {
                let mut t = OpenAiChatTransport::new(plan.clone(), credentials, tools)
                    .map_err(|e| map_err(e.to_string()))?;
                if direct_deepseek {
                    t = t.with_deepseek_options(DeepSeekChatOptions {
                        thinking: DeepSeekThinking::from_effort(effort)
                            .map_err(|msg| CoreError::Invalid(msg.into()))?,
                        ..Default::default()
                    });
                } else if let Some(effort_val) = normalized_effort {
                    t = t.with_request_options(ChatRequestOptions {
                        reasoning_effort: Some(effort_val),
                        ..Default::default()
                    });
                }
                TransportKind::OpenAiChat(t)
            }
            ProviderProtocol::OpenAiResponses => {
                let resp_tools = tools
                    .into_iter()
                    .map(|t| ResponsesToolDef {
                        name: t.name,
                        description: t.description,
                        parameters: t.parameters,
                    })
                    .collect();
                let t = OpenAiResponsesTransport::new(plan.clone(), credentials)
                    .map_err(|e| map_err(e.to_string()))?
                    .with_tools(resp_tools)
                    .with_reasoning_effort(normalized_effort);
                TransportKind::OpenAiResponses(t)
            }
            ProviderProtocol::AnthropicMessages => {
                let mut t = AnthropicMessagesTransport::new(plan.clone(), credentials, tools)
                    .map_err(|e| map_err(e.to_string()))?;
                if direct_deepseek {
                    t = t.with_deepseek_options(DeepSeekMessagesOptions {
                        thinking: DeepSeekThinking::from_effort(effort)
                            .map_err(|msg| CoreError::Invalid(msg.into()))?,
                        ..Default::default()
                    });
                } else if let Some(budget) = normalized_effort
                    .as_deref()
                    .and_then(anthropic_thinking_budget_for_effort)
                {
                    t = t.with_request_options(AnthropicRequestOptions {
                        thinking_budget_tokens: Some(budget),
                        ..Default::default()
                    });
                }
                TransportKind::AnthropicMessages(t)
            }
        };
        Ok(Self {
            inner,
            usage: Mutex::new(None),
        })
    }

    fn record_step_usage(&self) {
        let step = match &self.inner {
            TransportKind::OpenAiChat(t) => t
                .last_usage()
                .map(|d| (d, CacheInputAccounting::InclusiveOfInput)),
            TransportKind::AnthropicMessages(t) => t
                .last_usage()
                .map(|d| (d, CacheInputAccounting::ExclusiveOfInput)),
            TransportKind::OpenAiResponses(t) => t.last_usage().map(|r| {
                (
                    UsageDelta {
                        input_tokens: r.input_tokens,
                        output_tokens: r.output_tokens,
                        cached_read_tokens: r.cached_read_tokens,
                        cache_write_tokens: None,
                        reasoning_tokens: r.reasoning_tokens,
                        total_tokens: r.total_tokens,
                    },
                    CacheInputAccounting::InclusiveOfInput,
                )
            }),
        };
        if let Some((delta, accounting)) = step
            && !delta.is_empty()
            && let Ok(mut guard) = self.usage.lock()
        {
            guard
                .get_or_insert_with(NormalizedUsage::default)
                .merge_turn_usage_with_accounting(&delta, accounting);
        }
    }

    pub(crate) fn take_usage(&self) -> Option<NormalizedUsage> {
        self.usage.lock().ok().and_then(|mut g| g.take())
    }
}

#[async_trait]
impl ModelTransport for RoutedTransport {
    async fn stream_turn(
        &self,
        input: &TurnInput,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> std::result::Result<(), String> {
        let res = match &self.inner {
            TransportKind::OpenAiChat(t) => t.stream_turn(input, chunks, cancel).await,
            TransportKind::OpenAiResponses(t) => t.stream_turn(input, chunks, cancel).await,
            TransportKind::AnthropicMessages(t) => t.stream_turn(input, chunks, cancel).await,
        };
        self.record_step_usage();
        res
    }
}

/// Resolves the effective provider profile once per run, validates any existing
/// session revision binding, pins [`AdmittedProviderPlan`], and builds the
/// matching native [`RoutedTransport`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_admitted_route(
    spec: &RunSpec,
    store: &Store,
    connections: Option<&HarnessConnectionsManager>,
    credentials: Arc<dyn HarnessCredentialResolver>,
    local_fallback: Option<&(OrbynHarnessConfig, ProviderProfile)>,
    coding_policy: &CodingModePolicy,
    verification_profiles: &[ApprovedVerificationProfile],
    crew_delegation_enabled: bool,
) -> Result<AdmittedRoute> {
    let thread = store.thread(&spec.thread_id).ok();
    let project_id = thread.as_ref().map(|t| t.project_id.clone());
    let thread_model = spec
        .model
        .as_deref()
        .or_else(|| thread.as_ref().and_then(|t| t.model.as_deref()))
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let prior_binding = match spec.resume.as_deref() {
        Some(raw) if raw.starts_with("orbyn-harness:") => match decode_session_binding(raw) {
            Some(binding) => Some(binding),
            None => {
                return Err(CoreError::Invalid(
                    "invalid or unsupported harness session binding; rebind required".into(),
                ));
            }
        },
        _ => None,
    };

    if let Some(mgr) = connections
        && let Some((managed, model)) = resolve_managed_selection(
            mgr,
            spec,
            project_id.as_deref(),
            thread_model,
            prior_binding.as_ref(),
        )?
    {
        let resolved = super::resolution::resolve(&managed, &model);
        let effort = resolved.effort(spec.effort.as_deref())?;
        let profile = resolved.constrain(managed_to_provider_profile(&managed));
        return admit_profile(
            &profile,
            &model,
            &managed.endpoint_url,
            RouteSource::ManagedProfile,
            credentials,
            coding_policy,
            verification_profiles,
            crew_delegation_enabled,
            effort.as_deref(),
        );
    }

    if let Some((cfg, local_profile)) = local_fallback {
        if prior_binding.is_some() || thread_model.is_some_and(|id| id != local_profile.model_id) {
            return Err(CoreError::Invalid(
                "Harness selection is unavailable. Choose a configured model.".into(),
            ));
        }
        let model = &local_profile.model_id;
        return admit_profile(
            local_profile,
            model,
            cfg.endpoint_url.trim(),
            RouteSource::LocalReadOnlyFallback,
            credentials,
            coding_policy,
            verification_profiles,
            crew_delegation_enabled,
            spec.effort.as_deref(),
        );
    }

    Err(CoreError::Invalid(
        "No harness provider profile is configured for this scope. Configure a profile and effective model first."
            .into(),
    ))
}

#[allow(clippy::too_many_arguments)]
fn admit_profile(
    profile: &ProviderProfile,
    requested_model: &str,
    raw_url: &str,
    source: RouteSource,
    credentials: Arc<dyn HarnessCredentialResolver>,
    coding_policy: &CodingModePolicy,
    verification_profiles: &[ApprovedVerificationProfile],
    crew_delegation_enabled: bool,
    effort: Option<&str>,
) -> Result<AdmittedRoute> {
    let tools_permitted = profile.capabilities.tools_verified(profile.verification);
    let mut tools = coding_policy.advertised_tools(tools_permitted, verification_profiles);
    if tools_permitted && crew_delegation_enabled {
        tools.push(super::crew::delegate_crew_tool_definition());
    }
    let plan = AdmittedProviderPlan::from_profile(profile, requested_model, tools.len()).map_err(
        |err| {
            CoreError::Invalid(scrub_endpoint_text(
                &err.to_string(),
                &profile.normalized_route,
                raw_url,
            ))
        },
    )?;
    let transport = Arc::new(RoutedTransport::from_plan_with_effort(
        &plan,
        credentials,
        tools,
        raw_url,
        effort,
    )?);
    Ok(AdmittedRoute {
        plan,
        source,
        raw_endpoint_url: raw_url.to_owned(),
        transport,
    })
}

fn explicit_profile(
    mgr: &HarnessConnectionsManager,
    thread_model: Option<&str>,
    prior_binding: Option<&HarnessSessionBinding>,
) -> Result<Option<(ManagedProviderProfile, String)>> {
    let Some((pid, mid)) = thread_model.and_then(|id| id.split_once(':')) else {
        return Ok(None);
    };
    if pid.is_empty() || mid.is_empty() || pid.trim() != pid || mid.trim() != mid {
        return Err(CoreError::Invalid(
            "Invalid Harness model selection.".into(),
        ));
    }
    let lookup = match prior_binding.filter(|b| b.profile_id == pid) {
        Some(b) => mgr.validate_session_binding(pid, b.revision),
        None => mgr.get_profile(pid),
    };
    let profile = match lookup {
        // A legacy bare ID can itself contain a colon. Only the complete
        // string can match the inherited allowlist or configured local model.
        Err(HarnessConnectionError::NotFound(_)) => return Ok(None),
        Err(err) => return Err(map_conn_err(err)),
        Ok(profile) => profile,
    };
    checked_selection(profile, mid.to_owned()).map(Some)
}

fn checked_selection(
    profile: ManagedProviderProfile,
    model: String,
) -> Result<(ManagedProviderProfile, String)> {
    ensure_not_revoked(&profile)?;
    if !profile.is_usable() {
        return Err(CoreError::Invalid(
            "Connect the Harness provider before using this model.".into(),
        ));
    }
    if !profile.allows_model(&model) {
        return Err(CoreError::Invalid(
            "Model unavailable. Choose an enabled Harness model.".into(),
        ));
    }
    Ok((profile, model))
}

/// Match the typed Chief chat's managed selection. A qualified picker entry
/// must resolve as-is, even when another account allows the same model.
pub(crate) fn resolve_chat_profile(
    mgr: &HarnessConnectionsManager,
    project_id: &str,
    model: Option<&str>,
    resume: Option<&str>,
) -> Option<(ProviderProfile, String)> {
    let prior = match resume {
        Some(raw) => Some(decode_session_binding(raw)?),
        None => None,
    };
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let (managed, selected) = match explicit_profile(mgr, model, prior.as_ref()).ok()? {
        Some(selection) => selection,
        None => {
            if !valid_scope_part(project_id) {
                return None;
            }
            let scope = EffectiveScope::Project {
                project_id: project_id.into(),
            };
            inherited_selection(mgr, &scope, model, prior.as_ref()).ok()??
        }
    };
    let resolved = super::resolution::resolve(&managed, &selected);
    resolved.text.then(|| {
        (
            resolved.constrain(managed_to_provider_profile(&managed)),
            selected,
        )
    })
}

fn resolve_managed_selection(
    mgr: &HarnessConnectionsManager,
    spec: &RunSpec,
    project_id: Option<&str>,
    thread_model: Option<&str>,
    prior_binding: Option<&HarnessSessionBinding>,
) -> Result<Option<(ManagedProviderProfile, String)>> {
    if let Some(selection) = explicit_profile(mgr, thread_model, prior_binding)? {
        return Ok(Some(selection));
    }

    inherited_selection(
        mgr,
        &scope_for_run(spec, project_id),
        thread_model,
        prior_binding,
    )
}

fn inherited_selection(
    mgr: &HarnessConnectionsManager,
    scope: &EffectiveScope,
    thread_model: Option<&str>,
    prior_binding: Option<&HarnessSessionBinding>,
) -> Result<Option<(ManagedProviderProfile, String)>> {
    if let Some(b) = prior_binding {
        let profile = mgr
            .validate_session_binding(&b.profile_id, b.revision)
            .map_err(map_conn_err)?;
        let selected = thread_model.unwrap_or(&b.model_id);
        return checked_selection(profile, selected.to_owned()).map(Some);
    }

    let Some(eff) = mgr
        .resolve_effective_selection(scope)
        .map_err(map_conn_err)?
    else {
        return Ok(None);
    };
    let profile = mgr.get_profile(&eff.profile_id).map_err(map_conn_err)?;
    checked_selection(profile, thread_model.map_or(eff.model_id, str::to_owned)).map(Some)
}

fn scope_for_run(spec: &RunSpec, project_id: Option<&str>) -> EffectiveScope {
    let Some(pid) = project_id.map(str::trim).filter(|s| valid_scope_part(s)) else {
        return EffectiveScope::Global;
    };
    if spec.crew_task.is_some() || spec.is_channel_bot() {
        let preset = spec
            .options
            .get("worker_preset")
            .map(String::as_str)
            .or(spec.crew_task.as_deref())
            .map(str::trim)
            .filter(|s| valid_scope_part(s));
        if let Some(worker_preset) = preset {
            return EffectiveScope::CrewWorker {
                project_id: pid.to_owned(),
                worker_preset: worker_preset.to_owned(),
            };
        }
    }
    EffectiveScope::Project {
        project_id: pid.to_owned(),
    }
}

fn valid_scope_part(value: &str) -> bool {
    !value.is_empty() && !value.contains(':') && !value.chars().any(char::is_control)
}

fn ensure_not_revoked(profile: &ManagedProviderProfile) -> Result<()> {
    if profile.credential_revoked || profile.verification == VerificationState::Restricted {
        return Err(map_conn_err(HarnessConnectionError::CredentialRevoked {
            profile_id: profile.profile_id.clone(),
        }));
    }
    Ok(())
}

fn map_conn_err(err: HarnessConnectionError) -> CoreError {
    CoreError::Invalid(err.to_string())
}

pub(crate) fn managed_to_provider_profile(m: &ManagedProviderProfile) -> ProviderProfile {
    ProviderProfile {
        profile_id: m.profile_id.clone(),
        revision: m.revision,
        name: m.name.clone(),
        protocol: m.protocol,
        base_url: m.normalized_route.clone(),
        normalized_route: m.normalized_route.clone(),
        auth_mode: m.auth_mode,
        credential_ref: m.credential_ref.clone(),
        model_id: m.model_id.clone(),
        capabilities: m.capabilities.clone(),
        verification: m.verification,
        explicit_local_trust: m.explicit_local_trust,
        extra_headers: m.extra_headers.clone(),
    }
}

pub(crate) fn scrub_endpoint_text(text: &str, normalized_route: &str, raw_url: &str) -> String {
    let cleaned = text.replace(normalized_route, "[local-endpoint]");
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        cleaned
    } else {
        cleaned.replace(trimmed, "[local-endpoint]")
    }
}

/// Shared by the picker and both native adapters. A compatible gateway may
/// expose a DeepSeek model name without implementing DeepSeek's wire format.
pub(super) fn is_deepseek_route(protocol: ProviderProtocol, route: &str) -> bool {
    protocol != ProviderProtocol::OpenAiResponses
        && reqwest::Url::parse(route).is_ok_and(|url| {
            url.scheme() == "https"
                && url.host_str() == Some("api.deepseek.com")
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
        })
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
