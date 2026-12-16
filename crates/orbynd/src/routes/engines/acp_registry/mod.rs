//! ACP Registry agent updates, Option B in-app authentication, and provider configuration.
//!
//! `POST /api/acp/registry/{id}/update` is `Person` + `local_only`.
//! `POST /api/acp/registry/{id}/auth/{login,logout}` and
//! `POST /api/acp/registry/{id}/providers/{set,disable}` are `Person` + `local_only` with
//! `redact_errors` so no secret value ever leaves in an error response.
//! `GET /api/acp/registry/{id}/auth` and `GET /api/acp/registry/{id}/providers` are `Local`.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use orbyn_core::agents::acp_registry::{
    AcpAuthLoginRequest, AcpProviderDisableRequest, AcpProviderSetRequest,
};

use super::engine_credentials::{local_only, redact_errors};
use crate::http::{ApiJson, ApiResult, AppState, LOCAL_USER};

pub fn routes(state: AppState) -> Router<AppState> {
    let update = Router::new()
        .route("/api/acp/registry/{id}/update", post(update_acp_agent))
        .route_layer(from_fn_with_state(state.clone(), local_only));

    let redacted_writes = Router::new()
        .route(
            "/api/acp/registry/{id}/auth/login",
            post(acp_agent_auth_login),
        )
        .route(
            "/api/acp/registry/{id}/auth/logout",
            post(acp_agent_auth_logout),
        )
        .route(
            "/api/acp/registry/{id}/providers/set",
            post(acp_agent_providers_set),
        )
        .route(
            "/api/acp/registry/{id}/providers/disable",
            post(acp_agent_providers_disable),
        )
        .route_layer(from_fn_with_state(state.clone(), local_only))
        .route_layer(from_fn_with_state(state, redact_errors));

    Router::new()
        .merge(update)
        .merge(redacted_writes)
        .route("/api/acp/registry/{id}/auth", get(acp_agent_auth_status))
        .route(
            "/api/acp/registry/{id}/providers",
            get(acp_agent_providers_list),
        )
}

async fn update_acp_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.update_acp_agent_as(&id, LOCAL_USER).await?))
}

async fn acp_agent_auth_status(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.acp_agent_auth_status(&id).await?))
}

async fn acp_agent_auth_login(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<AcpAuthLoginRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.acp_agent_auth_login(&id, body).await?))
}

async fn acp_agent_auth_logout(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.acp_agent_auth_logout(&id).await?))
}

async fn acp_agent_providers_list(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.acp_agent_providers_list(&id).await?))
}

async fn acp_agent_providers_set(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<AcpProviderSetRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(state.core.acp_agent_providers_set(&id, body).await?))
}

async fn acp_agent_providers_disable(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<AcpProviderDisableRequest>,
) -> ApiResult<impl IntoResponse> {
    Ok(Json(
        state.core.acp_agent_providers_disable(&id, body).await?,
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use orbyn_contracts::{CustomEngine, EngineTier};
    use orbyn_core::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
    use orbyn_core::{Core, CoreConfig};
    use serde_json::{Value, json};

    use super::super::fixture::{self, TempDir};

    const SECRET: &str = "sk-route-secret-0123456789abcdef";

    const PEER_JS: &str = r#"
const fs = require("node:fs");
const readline = require("node:readline");
const send = (v) => fs.writeSync(1, JSON.stringify({ jsonrpc: "2.0", ...v }) + "\n");
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  if (!line.trim()) return;
  const msg = JSON.parse(line);
  if (!msg.method) return;
  if (msg.method === "initialize") {
    return send({
      id: msg.id,
      result: {
        protocolVersion: 1,
        authMethods: [
          { id: "key", name: "API Key", type: "env_var", vars: [{ name: "DEMO_KEY", secret: true }] }
        ],
        agentCapabilities: { auth: { logout: {} }, providers: {} }
      }
    });
  }
  if (msg.method === "auth/logout") return send({ id: msg.id, result: { ok: true } });
  if (msg.method === "providers/list") return send({ id: msg.id, result: { providers: [{ id: "p1" }] } });
  if (msg.method === "providers/set") return send({ id: msg.id, result: { saved: true } });
  if (msg.method === "providers/disable") return send({ id: msg.id, result: { disabled: true } });
  send({ id: msg.id, error: { code: -32601, message: "unknown" } });
});
"#;

    struct Served {
        inner: fixture::Served,
    }

    impl Served {
        async fn call(
            &self,
            method: &str,
            path: &str,
            body: Option<Value>,
            person: bool,
        ) -> (u16, Value, String) {
            self.inner
                .call_raw(
                    method,
                    path,
                    body,
                    Some("token"),
                    person.then_some("the-key"),
                    None,
                )
                .await
        }
    }

    fn serve(name: &str, remote: bool) -> Served {
        let folder = TempDir::new(&format!("orbynd-acp-reg-{name}"));
        let dir = folder.path().to_owned();
        let memory = Arc::new(MemoryBackend::default());
        let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Arc::new(
            Core::open(config)
                .unwrap()
                .with_credentials(Credentials::new(memory, DEV_SERVICE)),
        );
        let script = dir.join("peer.cjs");
        std::fs::write(&script, PEER_JS).unwrap();
        core.store
            .save_custom_engine(
                &CustomEngine {
                    id: "acp-demo".into(),
                    name: "Demo".into(),
                    tier: EngineTier::Acp,
                    target: "node".into(),
                    args: vec![script.to_string_lossy().into_owned()],
                },
                "tester",
            )
            .unwrap();
        let inner = fixture::serve_with_core(
            core,
            folder,
            fixture::person_access("the-key"),
            remote,
            "token",
        );
        Served { inner }
    }

    #[tokio::test]
    async fn acp_registry_auth_and_provider_routes_work_and_never_leak_secrets() {
        let served = serve("happy", false);

        let (code, login_val, login_text) = served
            .call(
                "POST",
                "/api/acp/registry/demo/auth/login",
                Some(json!({ "type": "env_var", "vars": { "DEMO_KEY": SECRET } })),
                true,
            )
            .await;
        assert_eq!(code, 200, "{login_text}");
        assert!(!login_text.contains(SECRET));
        assert_eq!(login_val["saved_secret_keys"], json!(["DEMO_KEY"]));

        let (code, status_val, status_text) = served
            .call("GET", "/api/acp/registry/demo/auth", None, false)
            .await;
        assert_eq!(code, 200, "{status_text}");
        assert!(!status_text.contains(SECRET));
        assert_eq!(status_val["can_logout"], true);
        assert_eq!(status_val["can_configure_providers"], true);
        assert_eq!(status_val["saved_secret_keys"], json!(["DEMO_KEY"]));

        let (code, list_val, list_text) = served
            .call("GET", "/api/acp/registry/demo/providers", None, false)
            .await;
        assert_eq!(code, 200, "{list_text}");
        assert_eq!(list_val["providers"][0]["id"], "p1");

        let (code, _, set_text) = served
            .call(
                "POST",
                "/api/acp/registry/demo/providers/set",
                Some(json!({ "provider_id": "p1", "config": { "apiKey": SECRET } })),
                true,
            )
            .await;
        assert_eq!(code, 200, "{set_text}");
        assert!(!set_text.contains(SECRET));

        let (code, _, dis_text) = served
            .call(
                "POST",
                "/api/acp/registry/demo/providers/disable",
                Some(json!({ "provider_id": "p1" })),
                true,
            )
            .await;
        assert_eq!(code, 200, "{dis_text}");

        let (code, logout_val, logout_text) = served
            .call(
                "POST",
                "/api/acp/registry/demo/auth/logout",
                Some(json!({})),
                true,
            )
            .await;
        assert_eq!(code, 200, "{logout_text}");
        assert_eq!(logout_val["logged_out"], true);
        assert_eq!(logout_val["cleared_keys"], json!(["DEMO_KEY"]));
    }

    #[tokio::test]
    async fn acp_registry_write_routes_reject_remote_requests() {
        let served = serve("remote", true);
        for path in [
            "/api/acp/registry/demo/update",
            "/api/acp/registry/demo/auth/login",
            "/api/acp/registry/demo/auth/logout",
            "/api/acp/registry/demo/providers/set",
            "/api/acp/registry/demo/providers/disable",
        ] {
            let (code, _, raw) = served.call("POST", path, Some(json!({})), true).await;
            assert_eq!(code, 403, "remote {path}: {raw}");
        }
    }
}
