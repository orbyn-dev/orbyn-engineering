//! Fast companion provider/model auto-resolution reusing `orbyn-harness` `RoutedTransport`.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::VoiceConfig;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, ModelChunk, ModelTransport,
    ProviderProfile, ProviderProtocol, ToolDefinition, TurnInput, TurnLimits, VerificationState,
    normalize_and_validate_route,
};
use orbyn_voice::live::LiveToolSpec;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::prompt::format_context_with_history;
use super::{FastTalkerModelClient, FastTalkerRequest};
use crate::agents::driver::harness::connections::EffectiveScope;
use crate::agents::driver::harness::credentials::{
    HarnessCredentialResolver, MemoryHarnessCredentialResolver,
};
use crate::agents::driver::harness::native_driver::{RoutedTransport, TurnPolicy, managed_turn};
use crate::app::Core;

const OPENAI_URL: &str = "https://api.openai.com/v1/chat/completions";
const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
const DEEPSEEK_URL: &str = "https://api.deepseek.com/chat/completions";

const VERIFIED_CAPS: CapabilitySnapshot = CapabilitySnapshot {
    declared_tools: true,
    observed_tools: Some(true),
    declared_streaming: true,
    observed_streaming: Some(true),
    max_context_tokens: None,
    version: 1,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vendor {
    Anthropic,
    OpenAi,
    Gemini,
    DeepSeek,
    Other,
}

fn host_of(route: &str) -> String {
    let rest = route.split_once("://").map_or(route, |(_, r)| r);
    rest.split(['/', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn vendor_for_route(protocol: ProviderProtocol, route: &str) -> Vendor {
    let h = host_of(route);
    let matches_dom = |d: &str| h == format!("api.{d}") || h.ends_with(&format!(".{d}"));
    if matches_dom("deepseek.com") {
        Vendor::DeepSeek
    } else if matches_dom("anthropic.com") || protocol == ProviderProtocol::AnthropicMessages {
        Vendor::Anthropic
    } else if matches_dom("openai.com") {
        Vendor::OpenAi
    } else if h == "generativelanguage.googleapis.com" {
        Vendor::Gemini
    } else {
        Vendor::Other
    }
}

fn is_first_party_host(route: &str) -> bool {
    matches!(
        host_of(route).as_str(),
        "api.anthropic.com"
            | "api.openai.com"
            | "generativelanguage.googleapis.com"
            | "api.deepseek.com"
    )
}

fn vendor_hint(model: &str) -> Option<Vendor> {
    let l = model.trim().to_ascii_lowercase();
    let s = l.strip_prefix("models/").unwrap_or(&l);
    match () {
        _ if s.starts_with("claude-") => Some(Vendor::Anthropic),
        _ if ["gpt-", "o1-", "o3-", "o4-"]
            .iter()
            .any(|p| s.starts_with(p)) =>
        {
            Some(Vendor::OpenAi)
        }
        _ if s.starts_with("gemini-") => Some(Vendor::Gemini),
        _ if s.starts_with("deepseek-") => Some(Vendor::DeepSeek),
        _ => None,
    }
}

/// Picks the fastest lightweight model for `route`/`protocol`, honoring a vendor-compatible
/// `override_model` (and stripping `"models/"` for Gemini OpenAI-compat routes).
pub(crate) fn select_fast_model(
    protocol: ProviderProtocol,
    route: &str,
    model_id: &str,
    allowed: &[String],
    override_model: Option<&str>,
) -> String {
    let vendor = vendor_for_route(protocol, route);
    if let Some(m) = override_model
        .map(str::trim)
        .filter(|s| !s.is_empty() && vendor_hint(s).is_none_or(|v| v == vendor))
    {
        let cleaned = if vendor == Vendor::Gemini {
            m.strip_prefix("models/").unwrap_or(m)
        } else {
            m
        };
        return cleaned.to_owned();
    }
    let fb = |d: &str| {
        if is_first_party_host(route) {
            d
        } else {
            model_id
        }
        .to_owned()
    };
    let (needles, fallback): (&[&str], String) = match vendor {
        Vendor::Anthropic => (&["haiku"], fb("claude-haiku-4-5")),
        Vendor::OpenAi => (
            &["gpt-5-mini", "gpt-4.1-mini", "gpt-4o-mini", "mini", "nano"],
            fb("gpt-4o-mini"),
        ),
        Vendor::Gemini => (&["flash-lite", "flash"], fb("gemini-2.5-flash")),
        Vendor::DeepSeek => (&["deepseek-chat"], "deepseek-chat".into()),
        Vendor::Other => (
            &["mini", "flash", "haiku", "nano", "small", "fast"],
            model_id.into(),
        ),
    };
    needles
        .iter()
        .find_map(|n| {
            allowed.iter().find(|m| {
                let l = m.to_ascii_lowercase();
                l.contains(n) && !l.contains("native-audio")
            })
        })
        .cloned()
        .unwrap_or(fallback)
}

struct HarnessFastTalkerClient {
    account: (String, u64),
    model_id: String,
    thread_id: String,
    transport: Arc<RoutedTransport>,
}

fn build_client(
    profile: &ProviderProfile,
    policy: &TurnPolicy,
    model_id: &str,
    creds: Arc<dyn HarnessCredentialResolver>,
    tools: &[LiveToolSpec],
    tid: &str,
) -> Option<Arc<dyn FastTalkerModelClient>> {
    let plan = AdmittedProviderPlan::from_profile(profile, model_id, tools.len()).ok()?;
    let defs = tools
        .iter()
        .map(|t| ToolDefinition {
            name: t.name.clone(),
            description: t.description.clone(),
            parameters: t.parameters.clone(),
        })
        .collect();
    let tr = RoutedTransport::from_plan(&plan, creds, defs, &plan.normalized_route, policy).ok()?;
    Some(Arc::new(HarnessFastTalkerClient {
        account: (profile.profile_id.clone(), profile.revision),
        model_id: plan.requested_model,
        thread_id: tid.into(),
        transport: Arc::new(tr),
    }))
}

#[async_trait]
impl FastTalkerModelClient for HarnessFastTalkerClient {
    fn model_id(&self) -> &str {
        &self.model_id
    }
    fn account(&self) -> Option<(String, u64)> {
        Some(self.account.clone())
    }
    async fn stream_turn(
        &self,
        req: &FastTalkerRequest,
        chunks: mpsc::Sender<ModelChunk>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        let input = TurnInput {
            images: Vec::new(),
            run_id: req.turn_id.clone(),
            thread_id: self.thread_id.clone(),
            user_prompt: req.user_prompt.clone(),
            context: format_context_with_history(&req.system_prompt, &req.history),
            model: Some(self.model_id.clone()),
            limits: TurnLimits::default(),
            tool_results: req.tool_results.clone(),
        };
        self.transport.stream_turn(&input, chunks, cancel).await
    }
}

fn resolve_from_managed(
    core: &Core,
    tid: &str,
    ovr: Option<&str>,
    tools: &[LiveToolSpec],
    only: Option<Vendor>,
) -> Option<Arc<dyn FastTalkerModelClient>> {
    let scope = match core.store.thread(tid).ok().map(|t| t.project_id) {
        Some(pid) if !pid.trim().is_empty() => EffectiveScope::Project { project_id: pid },
        _ => EffectiveScope::Global,
    };
    let mut out = Vec::new();
    if let Ok(Some(eff)) = core.harness_connections.resolve_effective_selection(&scope)
        && let Ok(p) = core.harness_connections.get_profile(&eff.profile_id)
        && p.is_usable()
    {
        out.push(p);
    }
    for p in core.harness_connections.list_profiles().unwrap_or_default() {
        if p.is_usable() && !out.iter().any(|c| c.profile_id == p.profile_id) {
            out.push(p);
        }
    }
    let creds = core.harness_connections.credentials();
    out.into_iter()
        .filter(|p| only.is_none_or(|w| vendor_for_route(p.protocol, &p.normalized_route) == w))
        .find_map(|p| {
            let m = select_fast_model(
                p.protocol,
                &p.normalized_route,
                &p.model_id,
                &p.allowed_models,
                ovr,
            );
            let m = if ovr.is_none() && (!p.allows_model(&m) || !tools.is_empty()) {
                &p.model_id
            } else {
                &m
            };
            let (prof, policy) = managed_turn(&p, m, None).ok()?;
            if !tools.is_empty() && !prof.capabilities.tools_verified(prof.verification) {
                return None;
            }
            build_client(&prof, &policy, m, Arc::clone(&creds), tools, tid)
        })
}

fn lazy_secret(core: &Core, vendor: Vendor) -> Option<Zeroizing<String>> {
    let live = |k| core.credentials.voice_live_key_secret(k).ok().flatten();
    let eng = |k| {
        core.engine_spawn_secret(k)
            .ok()
            .flatten()
            .map(|s| Zeroizing::new(s.expose().to_owned()))
    };
    match vendor {
        Vendor::OpenAi => live("openai_realtime"),
        Vendor::Gemini => live("gemini_live").or_else(|| eng("antigravity-gemini")),
        Vendor::DeepSeek => eng("deepseek"),
        Vendor::Anthropic | Vendor::Other => None,
    }
}

fn resolve_from_keys(
    core: &Core,
    tid: &str,
    ovr: Option<&str>,
    tools: &[LiveToolSpec],
    only: Option<Vendor>,
) -> Option<Arc<dyn FastTalkerModelClient>> {
    use Vendor::{DeepSeek, Gemini, OpenAi};
    let oai = ProviderProtocol::OpenAiChatCompletions;
    let specs = [
        (OpenAi, "voice-openai", OPENAI_URL, "gpt-4o-mini"),
        (Gemini, "voice-gemini", GEMINI_URL, "gemini-2.5-flash"),
        (DeepSeek, "voice-deepseek", DEEPSEEK_URL, "deepseek-chat"),
    ];
    specs
        .into_iter()
        .filter(|s| only.is_none_or(|w| w == s.0))
        .find_map(|(v, id, url, def)| {
            let secret = lazy_secret(core, v)?;
            let route = normalize_and_validate_route(url, false).ok()?;
            let model = select_fast_model(oai, &route, def, &[], ovr);
            let cred_ref = format!("voice-fast/{id}");
            let resolver = Arc::new(MemoryHarnessCredentialResolver::new());
            resolver.put_bound(&cred_ref, &route, 1, secret.as_str());
            let profile = ProviderProfile {
                profile_id: id.into(),
                revision: 1,
                name: id.into(),
                protocol: oai,
                base_url: route.clone(),
                normalized_route: route,
                auth_mode: AuthMode::BearerKey,
                credential_ref: Some(cred_ref),
                model_id: model.clone(),
                capabilities: VERIFIED_CAPS,
                verification: VerificationState::ToolsVerified,
                explicit_local_trust: false,
                extra_headers: BTreeMap::new(),
            };
            build_client(
                &profile,
                &TurnPolicy::default(),
                &model,
                resolver,
                tools,
                tid,
            )
        })
}

fn chief_chat_profile(core: &Core, tid: &str) -> Option<(ProviderProfile, String, TurnPolicy)> {
    use crate::agents::driver::harness::native_driver::{
        ORBYN_HARNESS_ENGINE_ID, resolve_chat_profile,
    };
    let thread = core.store.thread(tid).ok()?;
    if thread.engine != ORBYN_HARNESS_ENGINE_ID
        || !core.is_team_chief_thread(&thread)
        || !core.store.project(&thread.project_id).ok()?.trusted
    {
        return None;
    }
    let resume = core.store.engine_session(tid).ok()?;
    resolve_chat_profile(
        &core.harness_connections,
        &thread.project_id,
        thread.model.as_deref(),
        resume.as_deref(),
        crate::agents::selection::harness_effort(thread.effort.as_deref(), &thread.options),
    )
}

impl Core {
    /// Resolve exactly as a spoken turn would, without starting the microphone,
    /// admitting a run or exposing any provider configuration.
    pub fn voice_chief_model(&self, tid: &str) -> Option<crate::plugins::voice::ChiefChatModel> {
        let (profile, model, _) = chief_chat_profile(self, tid)?;
        let plan = AdmittedProviderPlan::from_profile(&profile, &model, 0).ok()?;
        Some(crate::plugins::voice::ChiefChatModel {
            thread_id: tid.into(),
            profile_id: profile.profile_id,
            model_id: plan.requested_model,
            tools_available: profile.capabilities.tools_verified(profile.verification),
        })
    }
}

type ChiefClient = (Vec<LiveToolSpec>, Arc<dyn FastTalkerModelClient>);

/// Resolve again for every turn. The composer persists its picker change on
/// selection, independently of sending a message.
pub(crate) fn resolve_chief_chat_client(core: &Core, tid: &str) -> Option<ChiefClient> {
    let (profile, model, policy) = chief_chat_profile(core, tid)?;
    let tools = if profile.capabilities.tools_verified(profile.verification) {
        vec![super::handoff::tool()]
    } else {
        vec![]
    };
    let client = build_client(
        &profile,
        &policy,
        &model,
        core.harness_connections.credentials(),
        &tools,
        tid,
    )?;
    Some((tools, client))
}

/// Resolves the fastest available direct streaming LLM client for `FastCompanion` mode.
/// Returns `None` when no direct streaming credentials exist (cleanly falling back to `DirectThread`).
pub(crate) fn resolve_fast_talker_client(
    core: &Core,
    thread_id: &str,
    voice_cfg: Option<&VoiceConfig>,
    tools: &[LiveToolSpec],
) -> Option<Arc<dyn FastTalkerModelClient>> {
    let ovr = voice_cfg.and_then(VoiceConfig::effective_fast_talker_model);
    let wanted = ovr.and_then(vendor_hint);
    wanted
        .into_iter()
        .map(Some)
        .chain(std::iter::once(None))
        .find_map(|only| {
            resolve_from_managed(core, thread_id, ovr, tools, only)
                .or_else(|| resolve_from_keys(core, thread_id, ovr, tools, only))
        })
}

#[test]
fn fast_model_vendor_and_override_compatibility() {
    use ProviderProtocol::{AnthropicMessages as Anth, OpenAiChatCompletions as Oai};
    let sel = |p, u, d, allow: &[&str], over| {
        let a: Vec<_> = allow.iter().map(|s| (*s).to_owned()).collect();
        select_fast_model(p, u, d, &a, over)
    };
    let ua = "https://api.anthropic.com/v1/messages";
    let ug = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
    let ud = "https://api.deepseek.com/chat/completions";
    let ul = "http://127.0.0.1:11434/v1/chat/completions";
    let (ca, ha) = ("claude-sonnet-4-5", "claude-3-5-haiku-latest");
    assert_eq!(sel(Anth, ua, ca, &[ha], None), ha);
    assert_eq!(
        sel(Anth, ua, ca, &[], Some("gpt-4o-mini")),
        "claude-haiku-4-5"
    );
    let go = Some("models/gemini-2.5-flash-lite");
    assert_eq!(
        sel(Oai, ug, "gemini-2.5-pro", &["gemini-2.5-flash"], go),
        "gemini-2.5-flash-lite"
    );
    assert_eq!(
        sel(Oai, ud, "deepseek-reasoner", &["deepseek-chat"], None),
        "deepseek-chat"
    );
    assert_eq!(
        sel(Oai, ul, "llama3.2:latest", &["llama3.2:latest"], None),
        "llama3.2:latest"
    );
}
