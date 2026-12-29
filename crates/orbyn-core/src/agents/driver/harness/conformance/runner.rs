//! Execution engine for the provider conformance suite.
//!
//! Exercises real Orbyn transports (`OpenAiChatTransport`, `OpenAiResponsesTransport`,
//! `AnthropicMessagesTransport`) against the in-process loopback SSE fixture server.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_harness::{
    AdmittedProviderPlan, AuthMode, CapabilitySnapshot, DeepSeekChatOptions,
    DeepSeekMessagesOptions, HarnessEvent, HostPort, ModelTransport, ProviderProfile,
    ProviderProtocol, ResponsesToolDef, ToolDefinition, ToolOutcome, ToolProposal, TurnInput,
    TurnLimits, TurnOutcome, UsageDelta, VerificationState, run_turn_with_host,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::{
    AnthropicMessagesTransport, HarnessCredentialResolver, MemoryHarnessCredentialResolver,
    OpenAiChatTransport, OpenAiResponsesTransport, TransportError,
};

use super::fixture::{self, FixtureResp, FixtureServer};
use super::reconcile_usage::{op_restart_reconciliation, op_usage_and_unknown_price};
use super::{
    ConformanceOperation, ConformanceProfileKind, OFFLINE_FIXTURE_PROVENANCE, OperationResult,
    ProfileQualificationRecord,
};

const CRED_REF: &str = "conformance/API_KEY";
const SECRET_V1: &str = "sk-conformance-v1-secret-0001";
const SECRET_V2: &str = "sk-conformance-v2-secret-0002";

pub(super) enum ProfileTransport {
    OpenAiChat(Arc<OpenAiChatTransport>),
    OpenAiResponses(Arc<OpenAiResponsesTransport>),
    Anthropic(Arc<AnthropicMessagesTransport>),
}

impl ProfileTransport {
    pub(super) fn as_model_transport(&self) -> Arc<dyn ModelTransport> {
        match self {
            Self::OpenAiChat(t) => Arc::clone(t) as Arc<dyn ModelTransport>,
            Self::OpenAiResponses(t) => Arc::clone(t) as Arc<dyn ModelTransport>,
            Self::Anthropic(t) => Arc::clone(t) as Arc<dyn ModelTransport>,
        }
    }

    pub(super) fn last_usage_delta(&self) -> Option<UsageDelta> {
        match self {
            Self::OpenAiChat(t) => t.last_usage(),
            Self::Anthropic(t) => t.last_usage(),
            Self::OpenAiResponses(t) => t.last_usage().map(|u| UsageDelta {
                input_tokens: u.input_tokens,
                output_tokens: u.output_tokens,
                cached_read_tokens: u.cached_read_tokens,
                cache_write_tokens: None,
                reasoning_tokens: u.reasoning_tokens,
                total_tokens: u.total_tokens,
            }),
        }
    }
}

#[derive(Default)]
pub(super) struct RecordingHost(Mutex<Vec<ToolProposal>>);

impl RecordingHost {
    pub(super) fn calls(&self) -> Vec<ToolProposal> {
        self.0.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl HostPort for RecordingHost {
    async fn execute_tool(&self, p: ToolProposal, _cancel: CancellationToken) -> ToolOutcome {
        if let Ok(mut g) = self.0.lock() {
            g.push(p.clone());
        }
        let path = p
            .arguments
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        ToolOutcome::Completed {
            content: format!("fixture-contents:{path}"),
            truncated: false,
        }
    }
}

pub(super) async fn run_profile(kind: ConformanceProfileKind) -> ProfileQualificationRecord {
    let mut operations = BTreeMap::new();
    for op in ConformanceOperation::ALL {
        let result = match run_operation(kind, op).await {
            Ok(()) => OperationResult::Passed,
            Err(reason) => OperationResult::Failed(reason),
        };
        operations.insert(op, result);
    }
    let (slug, _, model_revision) = kind.meta();
    let ok = |op| matches!(operations.get(&op), Some(OperationResult::Passed));
    ProfileQualificationRecord {
        profile_kind: kind,
        protocol: kind.protocol(),
        server_version: format!("{slug}-fixture/1.0"),
        model_revision: model_revision.to_owned(),
        provenance: OFFLINE_FIXTURE_PROVENANCE.to_owned(),
        usage_verified: ok(ConformanceOperation::UsageAccountingAndUnknownPrice),
        silent_feature_loss_detected: false,
        qualified_for_tools: ok(ConformanceOperation::MixedTextAndToolCalls)
            && ok(ConformanceOperation::InvalidToolArguments)
            && ok(ConformanceOperation::RestartReconciliation),
        operations,
    }
}

async fn run_operation(
    kind: ConformanceProfileKind,
    op: ConformanceOperation,
) -> Result<(), String> {
    match op {
        ConformanceOperation::MixedTextAndToolCalls => op_mixed_text_and_tools(kind).await,
        ConformanceOperation::InvalidToolArguments => {
            op_expect_failure(
                kind,
                "bad-args",
                move || fixture::invalid_tool_args(kind),
                |msg| {
                    let l = msg.to_ascii_lowercase();
                    (l.contains("argument")
                        || l.contains("json")
                        || l.contains("invalid tool")
                        || l.contains("malformed"))
                    .then_some(())
                    .ok_or_else(|| format!("invalid-tool-args error unspecific: {msg}"))
                },
            )
            .await
        }
        ConformanceOperation::Refusal => {
            op_expect_failure(
                kind,
                "refusal",
                move || fixture::refusal(kind),
                |msg| {
                    let l = msg.to_ascii_lowercase();
                    (l.contains("refus") || l.contains("content_filter"))
                        .then_some(())
                        .ok_or_else(|| format!("refusal error missing refusal/filter: {msg}"))
                },
            )
            .await
        }
        ConformanceOperation::Truncation => {
            op_expect_failure(
                kind,
                "trunc",
                move || fixture::truncation(kind),
                |msg| {
                    let l = msg.to_ascii_lowercase();
                    (l.contains("truncat")
                        || l.contains("length")
                        || l.contains("max_tokens")
                        || l.contains("max_output_tokens")
                        || l.contains("incomplete"))
                    .then_some(())
                    .ok_or_else(|| format!("truncation error unspecific: {msg}"))
                },
            )
            .await
        }
        ConformanceOperation::MidStreamCancellation => op_mid_stream_cancellation(kind).await,
        ConformanceOperation::CredentialRotationAndRevocation => {
            op_cred_rotation_and_revoke(kind).await
        }
        ConformanceOperation::RateLimit429 => op_rate_limit_429(kind).await,
        ConformanceOperation::RestartReconciliation => op_restart_reconciliation(kind).await,
        ConformanceOperation::UsageAccountingAndUnknownPrice => {
            op_usage_and_unknown_price(kind).await
        }
        ConformanceOperation::RedirectRejection => {
            op_expect_failure(kind, "redir", fixture::redirect_302, |msg| {
                let l = msg.to_ascii_lowercase();
                if !(l.contains("redirect") || l.contains("302")) {
                    Err(format!("expected redirect error, got: {msg}"))
                } else if msg.contains(SECRET_V1) {
                    Err("secret leaked in redirect rejection error".into())
                } else {
                    Ok(())
                }
            })
            .await
        }
    }
}

pub(super) type ProfileSetup = (
    AdmittedProviderPlan,
    Arc<MemoryHarnessCredentialResolver>,
    ProfileTransport,
);

pub(super) fn setup_profile(
    kind: ConformanceProfileKind,
    srv: &FixtureServer,
) -> Result<ProfileSetup, String> {
    let auth_mode = match kind.protocol() {
        ProviderProtocol::AnthropicMessages => AuthMode::AnthropicApiKey,
        ProviderProtocol::OpenAiChatCompletions | ProviderProtocol::OpenAiResponses => {
            AuthMode::BearerKey
        }
    };
    let (slug, route_path, model_revision) = kind.meta();
    let profile = ProviderProfile {
        profile_id: format!("conformance-{slug}"),
        revision: 1,
        name: format!("Conformance {kind:?}"),
        protocol: kind.protocol(),
        base_url: srv.url(route_path),
        normalized_route: String::new(),
        auth_mode,
        credential_ref: Some(CRED_REF.to_owned()),
        model_id: model_revision.to_owned(),
        capabilities: CapabilitySnapshot {
            declared_tools: true,
            observed_tools: Some(true),
            ..Default::default()
        },
        verification: VerificationState::ToolsVerified,
        explicit_local_trust: true,
        extra_headers: std::collections::BTreeMap::new(),
    };
    let plan = AdmittedProviderPlan::from_profile(&profile, model_revision, 0)
        .map_err(|e| format!("failed to admit plan for {kind:?}: {e}"))?;
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    creds.put_bound(CRED_REF, &plan.normalized_route, plan.revision, SECRET_V1);
    let resolver = Arc::clone(&creds) as Arc<dyn HarnessCredentialResolver>;

    let tools = vec![
        ToolDefinition {
            name: "read_file".into(),
            description: "Read a file".into(),
            parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        },
        ToolDefinition {
            name: "write_file".into(),
            description: "Write a file".into(),
            parameters: json!({"type": "object", "properties": {"path": {"type": "string"}, "content": {"type": "string"}}}),
        },
    ];
    let transport = match kind.protocol() {
        ProviderProtocol::OpenAiChatCompletions => {
            let mut t = OpenAiChatTransport::new(plan.clone(), resolver, tools)
                .map_err(|e| e.to_string())?;
            if kind == ConformanceProfileKind::DeepSeekChat {
                t = t.with_deepseek_options(DeepSeekChatOptions::default());
            }
            ProfileTransport::OpenAiChat(Arc::new(t))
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
            ProfileTransport::OpenAiResponses(Arc::new(
                OpenAiResponsesTransport::new(plan.clone(), resolver)
                    .map_err(|e| e.to_string())?
                    .with_tools(resp_tools),
            ))
        }
        ProviderProtocol::AnthropicMessages => {
            let mut t = AnthropicMessagesTransport::new(plan.clone(), resolver, tools)
                .map_err(|e| e.to_string())?;
            if kind == ConformanceProfileKind::DeepSeekMessages {
                t = t.with_deepseek_options(DeepSeekMessagesOptions::default());
            }
            ProfileTransport::Anthropic(Arc::new(t))
        }
    };
    Ok((plan, creds, transport))
}

pub(super) fn turn_input(run_id: &str, prompt: &str) -> TurnInput {
    TurnInput {
        images: Vec::new(),
        run_id: run_id.to_owned(),
        thread_id: format!("thr-{run_id}"),
        user_prompt: prompt.to_owned(),
        context: "Conformance verification turn.".into(),
        model: None,
        limits: TurnLimits::default(),
        tool_results: Vec::new(),
    }
}

pub(super) async fn run_turn_collect(
    transport: &ProfileTransport,
    host: Arc<dyn HostPort>,
    input: TurnInput,
    cancel: CancellationToken,
) -> (String, Option<TurnOutcome>) {
    let (tx, mut rx) = mpsc::channel(64);
    let turn = run_turn_with_host(input, transport.as_model_transport(), host, tx, cancel);
    let drain = async move {
        let (mut text, mut outcome) = (String::new(), None);
        while let Some(ev) = rx.recv().await {
            match ev {
                HarnessEvent::TextDelta { delta, .. } => text.push_str(&delta),
                HarnessEvent::Finished(o) => outcome = Some(o),
                _ => {}
            }
        }
        (text, outcome)
    };
    tokio::join!(turn, drain).1
}

async fn op_expect_failure<F, C>(
    kind: ConformanceProfileKind,
    run_id: &str,
    resp_fn: F,
    check_msg: C,
) -> Result<(), String>
where
    F: Fn() -> FixtureResp + Send + Sync + 'static,
    C: FnOnce(&str) -> Result<(), String>,
{
    let srv = FixtureServer::start(move |_, _| resp_fn()).await?;
    let (_, _, transport) = setup_profile(kind, &srv)?;
    let host = Arc::new(RecordingHost::default());
    let (_, outcome) = run_turn_collect(
        &transport,
        Arc::clone(&host) as Arc<dyn HostPort>,
        turn_input(run_id, "exercise failure path"),
        CancellationToken::new(),
    )
    .await;
    match outcome {
        Some(TurnOutcome::Failed(msg)) => check_msg(&msg)?,
        other => return Err(format!("expected Failed for {run_id}, got {other:?}")),
    }
    if !host.calls().is_empty() {
        return Err(format!("host executed a tool during {run_id} failure path"));
    }
    Ok(())
}

async fn op_mixed_text_and_tools(kind: ConformanceProfileKind) -> Result<(), String> {
    let srv = FixtureServer::start(move |idx, _| match idx {
        0 => fixture::mixed_turn_0(kind),
        _ => fixture::simple_ok(kind, "Done inspecting Cargo.toml."),
    })
    .await?;
    let (_, _, transport) = setup_profile(kind, &srv)?;
    let host = Arc::new(RecordingHost::default());
    let (text, outcome) = run_turn_collect(
        &transport,
        Arc::clone(&host) as Arc<dyn HostPort>,
        turn_input("mix-1", "Read Cargo.toml"),
        CancellationToken::new(),
    )
    .await;
    if outcome != Some(TurnOutcome::Completed) {
        return Err(format!("expected Completed, got {outcome:?}"));
    }
    let calls = host.calls();
    if calls.len() != 1 || calls[0].name != "read_file" {
        return Err(format!("expected 1 read_file call, got {calls:?}"));
    }
    if !text.contains("Checking file...") || !text.contains("Done inspecting Cargo.toml.") {
        return Err(format!("mixed text missing expected segments: {text:?}"));
    }
    let reqs = srv.recorded();
    let expected_path = match kind {
        ConformanceProfileKind::OpenAiResponses => "/v1/responses",
        _ => kind.meta().1,
    };
    if reqs.len() != 2 || reqs[0].path != expected_path {
        return Err(format!(
            "unexpected request path/count: count={}, path={:?}, expected={expected_path}",
            reqs.len(),
            reqs.first().map(|r| r.path.as_str())
        ));
    }
    if !reqs[1].body.contains("fixture-contents:Cargo.toml") {
        return Err("second turn request did not carry tool result".into());
    }
    Ok(())
}

async fn op_mid_stream_cancellation(kind: ConformanceProfileKind) -> Result<(), String> {
    let (sent, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let (sent_c, release_c) = (Arc::clone(&sent), Arc::clone(&release));
    let srv = FixtureServer::start(move |_, _| {
        fixture::cancel_hold(kind, Arc::clone(&sent_c), Arc::clone(&release_c))
    })
    .await?;
    let (_, _, transport) = setup_profile(kind, &srv)?;
    let host = Arc::new(RecordingHost::default()) as Arc<dyn HostPort>;
    let cancel = CancellationToken::new();
    let (tx, mut rx) = mpsc::channel(32);

    let handle = tokio::spawn(run_turn_with_host(
        turn_input("cancel", "stream"),
        transport.as_model_transport(),
        host,
        tx,
        cancel.clone(),
    ));
    sent.notified().await;
    let mut terminal = None;
    while let Some(ev) = rx.recv().await {
        match ev {
            HarnessEvent::TextDelta { .. } => cancel.cancel(),
            HarnessEvent::Finished(o) => terminal = Some(o),
            _ => {}
        }
    }
    release.notify_one();
    handle
        .await
        .map_err(|e| format!("cancellation task panicked: {e}"))?;
    if terminal != Some(TurnOutcome::Cancelled) {
        return Err(format!("expected Cancelled, got {terminal:?}"));
    }
    Ok(())
}

async fn op_cred_rotation_and_revoke(kind: ConformanceProfileKind) -> Result<(), String> {
    let srv = FixtureServer::start(move |_, _| fixture::simple_ok(kind, "auth-ok")).await?;
    let (plan, creds, transport) = setup_profile(kind, &srv)?;
    let host = Arc::new(RecordingHost::default()) as Arc<dyn HostPort>;

    for (run_id, secret) in [("cred-1", SECRET_V1), ("cred-2", SECRET_V2)] {
        creds.put_bound(CRED_REF, &plan.normalized_route, plan.revision, secret);
        let (_, out) = run_turn_collect(
            &transport,
            Arc::clone(&host),
            turn_input(run_id, "ping"),
            CancellationToken::new(),
        )
        .await;
        if out != Some(TurnOutcome::Completed) {
            return Err(format!("{run_id} turn failed: {out:?}"));
        }
    }
    creds.revoke(CRED_REF);
    let (_, out3) = run_turn_collect(
        &transport,
        host,
        turn_input("cred-3", "ping"),
        CancellationToken::new(),
    )
    .await;
    match out3 {
        Some(TurnOutcome::Failed(msg)) => {
            if !msg.to_ascii_lowercase().contains("revoked") {
                return Err(format!("expected revoked error, got: {msg}"));
            }
            if msg.contains(SECRET_V1) || msg.contains(SECRET_V2) {
                return Err("secret leaked in revocation error".into());
            }
        }
        other => return Err(format!("expected Failed after revocation, got {other:?}")),
    }

    let reqs = srv.recorded();
    if reqs.len() != 2 {
        return Err(format!("expected 2 requests, got {}", reqs.len()));
    }
    let hdr = match kind.protocol() {
        ProviderProtocol::AnthropicMessages => "x-api-key",
        ProviderProtocol::OpenAiChatCompletions | ProviderProtocol::OpenAiResponses => {
            "authorization"
        }
    };
    let get_h = |i: usize| reqs[i].headers.get(hdr).cloned().unwrap_or_default();
    if !get_h(0).contains(SECRET_V1) || !get_h(1).contains(SECRET_V2) {
        return Err("rotated credential header did not propagate".into());
    }
    Ok(())
}

async fn op_rate_limit_429(kind: ConformanceProfileKind) -> Result<(), String> {
    let srv = FixtureServer::start(|_, _| fixture::rate_limit_429()).await?;
    let (_, _, transport) = setup_profile(kind, &srv)?;
    let (tx, _rx) = mpsc::channel(8);
    let (input, cancel) = (turn_input("rl", "go"), CancellationToken::new());
    let check_typed = |res: Result<(), TransportError>| match res {
        Err(TransportError::RateLimited {
            retry_after_secs: Some(7),
        }) => Ok(()),
        other => Err(format!("expected RateLimited(7), got {other:?}")),
    };
    match &transport {
        ProfileTransport::OpenAiChat(t) => {
            check_typed(t.stream_turn_typed(&input, tx, cancel).await)
        }
        ProfileTransport::Anthropic(t) => {
            check_typed(t.stream_turn_typed(&input, tx, cancel).await)
        }
        ProfileTransport::OpenAiResponses(t) => match t.stream_turn(&input, tx, cancel).await {
            Err(msg) if msg.contains("429") => Ok(()),
            other => Err(format!("expected 429 error, got {other:?}")),
        },
    }
}
