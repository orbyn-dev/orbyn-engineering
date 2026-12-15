//! Exchange a trusted Engineering session for a short-lived, read-only Hub grant.
//! Neither bearer leaves this adapter. Only fixed paths and paired origins are allowed.
use std::time::Duration;

use orbyn_contracts::{AccountCompute, AccountComputeJob};
use orbyn_device_client as dc;
use serde::{Deserialize, de::DeserializeOwned};

use crate::account::{DeviceError, SessionInfo};

fn refused() -> DeviceError {
    DeviceError::Server { retryable: false }
}

fn hub_origin(engine: Option<&str>) -> Result<&'static str, DeviceError> {
    match engine {
        Some("https://api.orbyn.dev") => Ok("https://compute.orbyn.dev"),
        Some("https://api-staging.orbyn.dev") => Ok("https://compute-staging.orbyn.dev"),
        Some("http://127.0.0.1:8080") => Ok("http://127.0.0.1:19090"),
        _ => Err(refused()),
    }
}

fn current(
    store: &impl dc::KeyStore,
    expected: &SessionInfo,
) -> Result<dc::Zeroizing<String>, DeviceError> {
    store
        .load()
        .map_err(|_| refused())?
        .filter(|id| id.device_id == expected.device_id && id.email == expected.email)
        .and_then(|id| id.session)
        .map(|session| session.token)
        .ok_or(DeviceError::ReauthRequired)
}

pub(super) async fn snapshot<T: dc::DeviceApi, S: dc::KeyStore, C: dc::Clock>(
    client: &dc::DeviceClient<T, S, C>,
    expected: &SessionInfo,
) -> Result<AccountCompute, DeviceError> {
    let origin = hub_origin(client.api().base_url())?;
    let hub = dc::HttpApi::new(origin)
        .map_err(|_| refused())?
        .with_body_limit(128 * 1024);
    let token = current(client.store(), expected)?;
    let unchanged = || {
        if current(client.store(), expected)? != token {
            return Err(DeviceError::ReauthRequired);
        }
        Ok(())
    };
    tokio::time::timeout(
        Duration::from_secs(12),
        fetch(client.api(), &hub, &token, unchanged),
    )
    .await
    .map_err(|_| DeviceError::Offline)?
}

#[derive(Deserialize)]
struct Grant<'a> {
    access_token: &'a str,
    token_type: &'a str,
    expires_in: u64,
    scope: &'a str,
}

#[derive(Deserialize)]
struct Queue {
    active_nodes: u32,
    queued_jobs: u32,
    running_shards: u32,
    paused: bool,
}

#[derive(Deserialize)]
struct Nodes {
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    status: String,
}
#[derive(Deserialize)]
struct Jobs {
    jobs: Vec<AccountComputeJob>,
}

async fn send(api: &impl dc::DeviceApi, request: dc::Request) -> Result<dc::Response, DeviceError> {
    let response = api.send(request).await.map_err(|_| DeviceError::Offline)?;
    match response.status {
        200 => Ok(response),
        429 => Err(DeviceError::RateLimited {
            retry_after: Duration::from_secs(60),
        }),
        _ => Err(refused()),
    }
}

async fn read<T: DeserializeOwned>(
    hub: &impl dc::DeviceApi,
    path: &str,
    grant: &str,
) -> Result<T, DeviceError> {
    let response = send(
        hub,
        dc::Request {
            method: dc::Method::Get,
            path: path.into(),
            bearer: Some(dc::Zeroizing::new(grant.to_owned())),
            body: None,
        },
    )
    .await?;
    serde_json::from_slice(&response.body).map_err(|_| refused())
}

async fn fetch(
    engine: &impl dc::DeviceApi,
    hub: &impl dc::DeviceApi,
    token: &dc::Zeroizing<String>,
    unchanged: impl Fn() -> Result<(), DeviceError>,
) -> Result<AccountCompute, DeviceError> {
    let response = send(
        engine,
        dc::Request {
            method: dc::Method::Post,
            path: "/v1/oauth/engineering-compute".into(),
            bearer: Some(token.clone()),
            body: Some(dc::Zeroizing::new(b"{}".to_vec())),
        },
    )
    .await?;
    if response.body.len() > 4096 {
        return Err(refused());
    }
    let grant: Grant<'_> = serde_json::from_slice(&response.body).map_err(|_| refused())?;
    let key = grant.access_token;
    if grant.token_type != "Bearer"
        || grant.scope != "compute:read"
        || !(1..=60).contains(&grant.expires_in)
        || key.len() != 47
        || !key.starts_with("ocw_")
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(refused());
    }
    unchanged()?;
    let (queue, nodes, jobs) = tokio::try_join!(
        read::<Queue>(hub, "/v1/queue", key),
        read::<Nodes>(hub, "/v1/nodes", key),
        read::<Jobs>(hub, "/v1/jobs?limit=5", key),
    )?;
    unchanged()?;
    if jobs.jobs.len() > 5 {
        return Err(refused());
    }
    Ok(AccountCompute {
        active_nodes: queue.active_nodes,
        total_nodes: nodes.nodes.len().try_into().map_err(|_| refused())?,
        ready_nodes: nodes
            .nodes
            .iter()
            .filter(|node| node.status == "ready")
            .count()
            .try_into()
            .map_err(|_| refused())?,
        queued_jobs: queue.queued_jobs,
        running_shards: queue.running_shards,
        paused: queue.paused,
        recent_jobs: jobs.jobs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const GRANT: &str = "ocw_0123456789012345678901234567890123456789012";

    struct Engine(u16, Value);
    struct Hub(AtomicUsize);

    fn answer(status: u16, body: &Value) -> dc::Response {
        dc::Response {
            status,
            retry_after: None,
            body: dc::Zeroizing::new(body.to_string().into_bytes()),
        }
    }

    fn engine() -> Engine {
        Engine(
            200,
            json!({"access_token":GRANT,"token_type":"Bearer","scope":"compute:read","expires_in":60}),
        )
    }

    fn session() -> dc::Zeroizing<String> {
        dc::Zeroizing::new("test-parent".to_owned())
    }

    impl dc::DeviceApi for Engine {
        async fn send(&self, request: dc::Request) -> Result<dc::Response, dc::DeviceError> {
            assert_eq!(request.method, dc::Method::Post);
            assert_eq!(request.path, "/v1/oauth/engineering-compute");
            assert!(request.bearer == Some(session()));
            assert!(request.body.is_some_and(|body| body.as_slice() == b"{}"));
            Ok(answer(self.0, &self.1))
        }
    }

    impl dc::DeviceApi for Hub {
        async fn send(&self, request: dc::Request) -> Result<dc::Response, dc::DeviceError> {
            assert_eq!(request.method, dc::Method::Get);
            assert!(request.body.is_none());
            assert!(request.bearer.is_some_and(|token| token.as_str() == GRANT));
            self.0.fetch_add(1, Ordering::Relaxed);
            let value = match request.path.as_str() {
                "/v1/queue" => {
                    json!({"active_nodes":1,"queued_jobs":2,"running_shards":3,"paused":false})
                }
                "/v1/nodes" => {
                    json!({"nodes":[{"status":"ready","device_id":"private"},{"status":"offline"}]})
                }
                "/v1/jobs?limit=5" => {
                    json!({"jobs":[{"job_id":"private","state":"running","kind":"single"}]})
                }
                _ => panic!("unexpected Hub route"),
            };
            Ok(answer(200, &value))
        }
    }

    #[test]
    fn exact_origins_only() {
        for (engine, hub) in [
            ("https://api.orbyn.dev", "https://compute.orbyn.dev"),
            (
                "https://api-staging.orbyn.dev",
                "https://compute-staging.orbyn.dev",
            ),
            ("http://127.0.0.1:8080", "http://127.0.0.1:19090"),
        ] {
            assert_eq!(hub_origin(Some(engine)).unwrap(), hub);
        }
        for url in [
            "http://api.orbyn.dev",
            "https://api.orbyn.dev.example",
            "https://api.orbyn.dev/path",
            "https://user@api.orbyn.dev",
            "http://localhost:8080",
            "http://127.0.0.1:8081",
        ] {
            assert!(hub_origin(Some(url)).is_err());
        }
        assert!(hub_origin(None).is_err());
    }

    #[tokio::test]
    async fn only_a_grant_reaches_hub_and_only_counts_and_enums_reach_the_window() {
        let hub = Hub(AtomicUsize::new(0));
        let result = fetch(&engine(), &hub, &session(), || Ok(())).await.unwrap();
        assert_eq!(hub.0.load(Ordering::Relaxed), 3);
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({
                "active_nodes":1,"total_nodes":2,"ready_nodes":1,"queued_jobs":2,"running_shards":3,
                "paused":false,"recent_jobs":[{"state":"running","kind":"single"}]
            })
        );
        for job in [
            json!({"state":"private","kind":"single"}),
            json!({"state":"running","kind":"private"}),
        ] {
            assert!(serde_json::from_value::<AccountComputeJob>(job).is_err());
        }
    }

    #[tokio::test]
    async fn refuses_bad_grants_and_rate_limits_before_contacting_hub() {
        let hub = Hub(AtomicUsize::new(0));
        for (field, value) in [
            ("access_token", json!("test-parent")),
            ("scope", json!("compute:write")),
            ("token_type", json!("Basic")),
            ("expires_in", json!(0)),
            ("expires_in", json!(61)),
        ] {
            let mut source = engine();
            source.1[field] = value;
            assert!(fetch(&source, &hub, &session(), || Ok(())).await.is_err());
        }
        assert!(matches!(
            fetch(&Engine(429, json!({})), &hub, &session(), || Ok(())).await,
            Err(DeviceError::RateLimited { .. })
        ));
        assert_eq!(hub.0.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn account_change_during_exchange_or_reads_discards_the_snapshot() {
        for changed_at in [0, 1] {
            let checks = AtomicUsize::new(0);
            let hub = Hub(AtomicUsize::new(0));
            let result = fetch(&engine(), &hub, &session(), || {
                if checks.fetch_add(1, Ordering::Relaxed) == changed_at {
                    Err(DeviceError::ReauthRequired)
                } else {
                    Ok(())
                }
            })
            .await;
            assert!(matches!(result, Err(DeviceError::ReauthRequired)));
            assert_eq!(hub.0.load(Ordering::Relaxed), 3 * changed_at);
        }
    }
}
