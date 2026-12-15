//! Codex authentication flows (ChatGPT browser, device code, API key), logout, and MCP OAuth.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use orbyn_contracts::{
    CodexAuthMethod, CodexAuthPhase, CodexAuthStartRequest, CodexAuthStatus,
    CodexManagedRuntimeStatus, CodexMcpOauthRequest, CodexMcpOauthResponse,
};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc, oneshot};
use zeroize::Zeroizing;

use super::CALL_TIMEOUT;
use super::runtime::*;
use crate::agents::driver::pipes::spawn_engine_with;
use crate::agents::driver::rpc::{Inbound, RpcClient};
use crate::error::{CoreError, Result};
use crate::host::process::ManagedChild;
use crate::util::new_id;

const FLOW_TTL: Duration = Duration::from_secs(300);
type ChangedHook = Arc<dyn Fn() + Send + Sync>;

struct ActiveFlow {
    status: CodexAuthStatus,
    login_id: Option<String>,
    rpc: Option<RpcClient>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

struct AuthSession {
    rpc: RpcClient,
    inbound: mpsc::Receiver<Inbound>,
    _child: ManagedChild,
}

#[derive(Default)]
pub struct CodexAuthDesk {
    flows: Arc<Mutex<HashMap<String, ActiveFlow>>>,
    on_changed: RwLock<Option<ChangedHook>>,
}

impl CodexAuthDesk {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_on_changed(&self, hook: ChangedHook) {
        if let Ok(mut s) = self.on_changed.write() {
            *s = Some(hook);
        }
    }

    fn hook(&self) -> Option<ChangedHook> {
        self.on_changed.read().ok().and_then(|g| g.clone())
    }

    fn notify(&self) {
        if let Some(h) = self.hook() {
            h();
        }
    }

    pub async fn status(
        &self,
        engine_id: &str,
        program: &str,
        shadow: Option<&Path>,
        data_dir: Option<&Path>,
    ) -> CodexAuthStatus {
        let managed = managed_runtime_status(program, data_dir);
        let snap = self
            .flows
            .lock()
            .await
            .get(engine_id)
            .map(|f| f.status.clone());
        let busy = snap.as_ref().is_some_and(|s| is_busy(s.phase));
        let live = if !busy && resolve_codex_executable(program, data_dir).is_ok() {
            spawn_auth(program, shadow, data_dir, None)
                .await
                .ok()
                .map(|s| async move { fetch_account(&s.rpc).await.ok() })
        } else {
            None
        };
        let live = if let Some(f) = live { f.await } else { None };
        let mut st = snap.unwrap_or_else(|| empty_status(engine_id, shadow, managed.clone()));
        st.shadow_home = shadow.is_some();
        st.managed = managed;
        apply_account(&mut st, live);
        st
    }

    pub async fn start(
        &self,
        engine_id: &str,
        program: &str,
        shadow: Option<&Path>,
        data_dir: Option<&Path>,
        req: CodexAuthStartRequest,
    ) -> Result<CodexAuthStatus> {
        let key = Zeroizing::new(req.api_key.unwrap_or_default().trim().to_string());
        if req.method == CodexAuthMethod::ApiKey && key.is_empty() {
            return Err(CoreError::Invalid("API key is required.".into()));
        }
        self.stop_active(engine_id).await;
        let flow_id = format!("auth_{}", new_id());
        let s = spawn_auth(program, shadow, data_dir, None).await?;
        let mut st = empty_status(engine_id, shadow, managed_runtime_status(program, data_dir));
        st.flow_id = Some(flow_id.clone());
        st.method = Some(req.method);

        if req.method == CodexAuthMethod::ApiKey {
            let p = json!({ "type": "apiKey", "apiKey": key.as_str() });
            let ok = s.rpc.call("account/login/start", p, CALL_TIMEOUT).await;
            drop(key);
            if ok.is_err() {
                return Err(unavail("Codex did not accept the API key."));
            }
            let live = fetch_account(&s.rpc).await.ok();
            drop(s);
            st.phase = CodexAuthPhase::Succeeded;
            apply_account(&mut st, live);
            self.flows.lock().await.insert(
                engine_id.into(),
                ActiveFlow {
                    status: st.clone(),
                    login_id: None,
                    rpc: None,
                    cancel_tx: None,
                },
            );
            self.notify();
            return Ok(st);
        }

        let (typ, ukey) = match req.method {
            CodexAuthMethod::Chatgpt => ("chatgpt", "authUrl"),
            _ => ("chatgptDeviceCode", "verificationUrl"),
        };
        let reply = s
            .rpc
            .call_detailed("account/login/start", json!({ "type": typ }), CALL_TIMEOUT)
            .await
            .map_err(|e| map_login_error(req.method, &e.error))?;
        let login_id = str_field(&reply, "loginId");
        st.phase = CodexAuthPhase::Waiting;
        st.auth_url = Some(validate_http_url(reply.get(ukey).and_then(Value::as_str))?);
        if req.method == CodexAuthMethod::DeviceCode {
            st.user_code = Some(validate_code(
                reply.get("userCode").and_then(Value::as_str),
            )?);
        }

        let (tx, rx) = oneshot::channel();
        let af = ActiveFlow {
            status: st.clone(),
            login_id: login_id.clone(),
            rpc: Some(s.rpc.clone()),
            cancel_tx: Some(tx),
        };
        self.flows.lock().await.insert(engine_id.into(), af);
        let hook = self.hook();
        let flows = Arc::clone(&self.flows);
        let eid = engine_id.into();
        tokio::spawn(watch_login(flows, hook, eid, flow_id, login_id, s, rx));
        Ok(st)
    }

    pub async fn cancel(
        &self,
        engine_id: &str,
        program: &str,
        shadow: Option<&Path>,
        data_dir: Option<&Path>,
    ) -> Result<CodexAuthStatus> {
        self.stop_active(engine_id).await;
        Ok(self.status(engine_id, program, shadow, data_dir).await)
    }

    pub async fn logout(
        &self,
        engine_id: &str,
        program: &str,
        shadow: Option<&Path>,
        data_dir: Option<&Path>,
    ) -> Result<CodexAuthStatus> {
        self.stop_active(engine_id).await;
        let s = spawn_auth(program, shadow, data_dir, None).await?;
        s.rpc
            .call("account/logout", Value::Null, Duration::from_secs(30))
            .await?;
        drop(s);
        self.flows.lock().await.remove(engine_id);
        self.notify();
        Ok(self.status(engine_id, program, shadow, data_dir).await)
    }

    pub async fn start_mcp_oauth(
        &self,
        program: &str,
        shadow: Option<&Path>,
        data_dir: Option<&Path>,
        req: CodexMcpOauthRequest,
    ) -> Result<CodexMcpOauthResponse> {
        let srv = req.server.trim();
        if srv.is_empty() {
            return Err(CoreError::Invalid("MCP server name is required.".into()));
        }
        let cwd = req
            .cwd
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        let s = spawn_auth(program, shadow, data_dir, cwd.as_deref()).await?;
        if is_mcp_connected(&s.rpc, srv).await {
            return Ok(mcp_resp(srv, true, None, None, "connected"));
        }
        let tp = json!({ "ephemeral": true, "sandbox": "read-only", "cwd": cwd.unwrap_or_else(std::env::temp_dir) });
        let started = s.rpc.call("thread/start", tp, CALL_TIMEOUT).await?;
        let tid = started
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or_else(|| unavail("No thread id."))?;
        let lp = json!({ "name": srv, "threadId": tid });
        let oauth = s
            .rpc
            .call("mcpServer/oauth/login", lp, CALL_TIMEOUT)
            .await?;
        let url_val = oauth
            .get("authorizationUrl")
            .or_else(|| oauth.get("authorization_url"));
        let url = validate_http_url(url_val.and_then(Value::as_str))?;
        let flow_id = format!("mcp_{}", new_id());
        tokio::spawn(watch_mcp(s, srv.into(), self.hook()));
        Ok(mcp_resp(srv, false, Some(url), Some(flow_id), "waiting"))
    }

    pub async fn install_managed(
        &self,
        engine_id: &str,
        http: &reqwest::Client,
        data_dir: &Path,
    ) -> Result<CodexManagedRuntimeStatus> {
        let status = super::runtime::install_managed_codex(http, data_dir).await?;
        self.flows.lock().await.remove(engine_id);
        self.notify();
        Ok(status)
    }

    async fn stop_active(&self, engine_id: &str) {
        let (rpc, login_id, tx) = {
            let mut g = self.flows.lock().await;
            let Some(f) = g.get_mut(engine_id) else {
                return;
            };
            if is_busy(f.status.phase) {
                f.status.phase = CodexAuthPhase::Cancelled;
                f.status.message = Some("Cancelled.".into());
            }
            f.status.auth_url = None;
            f.status.user_code = None;
            (f.rpc.take(), f.login_id.take(), f.cancel_tx.take())
        };
        if let (Some(rpc), Some(id)) = (rpc, login_id) {
            let _ = rpc
                .call(
                    "account/login/cancel",
                    json!({ "loginId": id }),
                    Duration::from_secs(5),
                )
                .await;
        }
        if let Some(tx) = tx {
            let _ = tx.send(());
        }
    }
}

fn is_busy(phase: CodexAuthPhase) -> bool {
    matches!(
        phase,
        CodexAuthPhase::Starting | CodexAuthPhase::Waiting | CodexAuthPhase::Verifying
    )
}
fn unavail(msg: &str) -> CoreError {
    CoreError::EngineUnavailable(msg.into())
}
fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn apply_account(st: &mut CodexAuthStatus, live: Option<(Option<String>, Option<String>)>) {
    let Some((acc, plan)) = live else { return };
    if acc.is_some() {
        st.account = acc;
        if st.phase == CodexAuthPhase::Idle {
            st.phase = CodexAuthPhase::Succeeded;
        }
    }
    if plan.is_some() {
        st.plan = plan;
    }
}

#[rustfmt::skip]
fn empty_status(engine: &str, shadow: Option<&Path>, managed: CodexManagedRuntimeStatus) -> CodexAuthStatus {
    CodexAuthStatus { engine: engine.into(), flow_id: None, phase: CodexAuthPhase::Idle, method: None, auth_url: None, user_code: None, account: None, plan: None, message: None, shadow_home: shadow.is_some(), managed }
}

#[rustfmt::skip]
fn mcp_resp(srv: &str, connected: bool, url: Option<String>, flow_id: Option<String>, status: &str) -> CodexMcpOauthResponse {
    CodexMcpOauthResponse { server: srv.into(), already_connected: connected, authorization_url: url, flow_id, status: status.into() }
}

async fn watch_mcp(mut s: AuthSession, srv: String, hook: Option<ChangedHook>) {
    let until = tokio::time::Instant::now() + FLOW_TTL;
    while let Ok(Some(ev)) = tokio::time::timeout_at(until, s.inbound.recv()).await {
        if let Inbound::Notification { method, params } = ev
            && method == "mcpServer/oauthLogin/completed"
            && params
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|n| n == srv)
        {
            if let Some(h) = hook.as_ref() {
                h();
            }
            break;
        }
    }
}

async fn watch_login(
    flows: Arc<Mutex<HashMap<String, ActiveFlow>>>,
    hook: Option<ChangedHook>,
    engine_id: String,
    flow_id: String,
    login_id: Option<String>,
    mut s: AuthSession,
    mut cancel_rx: oneshot::Receiver<()>,
) {
    let until = tokio::time::Instant::now() + FLOW_TTL;
    let outcome = loop {
        tokio::select! {
            _ = &mut cancel_rx => break None,
            _ = tokio::time::sleep_until(until) => break Some((CodexAuthPhase::Failed, None, None, Some("Sign-in timed out.".into()))),
            ev = s.inbound.recv() => match ev {
                None => break Some((CodexAuthPhase::Failed, None, None, Some("Codex sign-in process exited.".into()))),
                Some(Inbound::Notification { method, params }) if method == "account/login/completed" => {
                    let got = params.get("loginId").and_then(Value::as_str);
                    if let (Some(w), Some(g)) = (login_id.as_deref(), got) && w != g { continue; }
                    if params.get("success").and_then(Value::as_bool).unwrap_or(false) {
                        let (acc, plan) = fetch_account(&s.rpc).await.unwrap_or((None, None));
                        break Some((CodexAuthPhase::Succeeded, acc, plan, None));
                    }
                    let msg = str_field(&params, "error").unwrap_or_else(|| "Codex sign-in failed.".into());
                    break Some((CodexAuthPhase::Failed, None, None, Some(msg)));
                }
                Some(_) => {}
            }
        }
    };
    if let Some((phase, acc, plan, msg)) = outcome {
        let mut g = flows.lock().await;
        if let Some(f) = g.get_mut(&engine_id)
            && f.status.flow_id.as_deref() == Some(&flow_id)
        {
            f.status.phase = phase;
            f.status.auth_url = None;
            f.status.user_code = None;
            apply_account(&mut f.status, Some((acc, plan)));
            f.status.message = msg;
            f.rpc = None;
            f.cancel_tx = None;
        }
        drop(g);
        if let Some(h) = hook {
            h();
        }
    }
}

async fn spawn_auth(
    program: &str,
    shadow: Option<&Path>,
    data_dir: Option<&Path>,
    cwd: Option<&Path>,
) -> Result<AuthSession> {
    let command = resolve_codex_executable(program, data_dir)?;
    let mut args = vec![OsString::from("app-server")];
    let mut env_home = None;
    if let Some(sh) = shadow {
        materialize_shadow_home(&resolve_shared_codex_home(), sh)?;
        args.extend(codex_home_launch_args(sh));
        env_home = Some(sh.to_string_lossy().into_owned());
    }
    let env: Vec<(&str, &str)> = env_home
        .as_deref()
        .map(|h| ("CODEX_HOME", h))
        .into_iter()
        .collect();
    let run_cwd = cwd.map_or_else(std::env::temp_dir, Path::to_path_buf);
    let p = spawn_engine_with(&command, &args, &run_cwd, &env)?;
    let (rpc, inbound) = RpcClient::start(p.stdin, p.stdout, false);
    let init = json!({ "clientInfo": { "name": "orbyn", "version": env!("CARGO_PKG_VERSION") }, "capabilities": { "experimentalApi": true } });
    rpc.call("initialize", init, CALL_TIMEOUT).await?;
    rpc.notify("initialized", None).await?;
    Ok(AuthSession {
        rpc,
        inbound,
        _child: p.child,
    })
}

async fn fetch_account(rpc: &RpcClient) -> Result<(Option<String>, Option<String>)> {
    let p = json!({ "refreshToken": false });
    let r = rpc.call("account/read", p, CALL_TIMEOUT).await?;
    let Some(acc) = r.get("account").filter(|v| !v.is_null()) else {
        return Ok((None, None));
    };
    Ok(match acc.get("type").and_then(Value::as_str) {
        Some("chatgpt") => (str_field(acc, "email"), str_field(acc, "planType")),
        Some("apiKey") => (Some("API key".into()), None),
        _ => (None, None),
    })
}

async fn is_mcp_connected(rpc: &RpcClient, server: &str) -> bool {
    let p = json!({ "serverName": server, "detail": "toolsAndAuthOnly" });
    let Ok(r) = rpc.call("mcpServerStatus/list", p, CALL_TIMEOUT).await else {
        return false;
    };
    r.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|s| {
            s.get("name").and_then(Value::as_str) == Some(server)
                && s.get("authStatus").and_then(Value::as_str) == Some("connected")
        })
}

fn validate_http_url(raw: Option<&str>) -> Result<String> {
    let url = raw.map(str::trim).unwrap_or("");
    let ok = (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 4096
        && !url.chars().any(char::is_whitespace);
    ok.then(|| url.into())
        .ok_or_else(|| unavail("Codex returned an invalid authorization URL."))
}

fn validate_code(raw: Option<&str>) -> Result<String> {
    let c = raw.map(str::trim).unwrap_or("");
    (!c.is_empty() && c.len() <= 256)
        .then(|| c.into())
        .ok_or_else(|| unavail("Codex returned an invalid device code."))
}

fn map_login_error(method: CodexAuthMethod, err: &CoreError) -> CoreError {
    if method == CodexAuthMethod::DeviceCode {
        let l = err.to_string().to_ascii_lowercase();
        if l.contains("device code login is not enabled")
            || l.contains("device_code_disabled")
            || l.contains("403")
            || l.contains("404")
        {
            return unavail(
                "Device-code login is disabled for this ChatGPT workspace. Enable device code login in your ChatGPT security settings or use Browser Sign-In / API Key.",
            );
        }
    }
    unavail(&err.to_string())
}

#[cfg(test)]
#[rustfmt::skip]
mod tests {
    use super::*;

    #[test]
    fn validates_urls_codes_and_device_hint() {
        assert!(validate_http_url(Some("https://auth.openai.com/authorize?x=1")).is_ok());
        assert!(validate_http_url(Some("http://127.0.0.1:1455/callback")).is_ok());
        assert!(validate_http_url(Some("javascript:alert(1)")).is_err());
        assert!(validate_code(Some("ABCD-1234")).is_ok());
        assert!(validate_code(Some(&"X".repeat(257))).is_err());
        let mapped = map_login_error(CodexAuthMethod::DeviceCode, &CoreError::EngineUnavailable("device code login is not enabled (403)".into()));
        assert!(mapped.to_string().contains("security settings"));
    }
}
