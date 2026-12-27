use std::sync::Arc;

use orbyn_contracts::{OrgBillingConnectRequest, OrgBillingReconciliationReport, ServerSettings};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::clients::OrgStatement;
use super::*;
use crate::credentials::{MemoryBackend, SecretBackend};
use crate::issues::fake_http::{Reply, Server};
use crate::store::{NewUsageRequest, Store};
use crate::testing::TempDir;

const OPENAI_KEY: &str = "sk-admin-openai-SECRET-998877";
const ANTHROPIC_KEY: &str = "sk-ant-admin-SECRET-554433";
const SVC: &str = ORG_BILLING_DEV_SERVICE;

struct Harness {
    _dir: TempDir,
    store: Arc<Store>,
    backend: Arc<dyn SecretBackend>,
    settings: ServerSettings,
}

impl Harness {
    fn new() -> Self {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("store.sqlite"), "test").unwrap();
        let settings = store.settings().unwrap();
        Self {
            _dir: dir,
            store: Arc::new(store),
            backend: Arc::new(MemoryBackend::default()),
            settings,
        }
    }

    fn connect(&self, provider: &str, key: &str, org_id: Option<&str>, base_url: &str) {
        let req = OrgBillingConnectRequest {
            admin_api_key: key.to_owned(),
            org_id: org_id.map(str::to_owned),
            label: None,
            base_url: Some(base_url.to_owned()),
        };
        connect(&self.backend, SVC, &self.store, provider, &req).unwrap();
    }

    async fn reconcile(
        &self,
        provider: &str,
        since: &str,
        until: &str,
        now: &str,
    ) -> Result<OrgBillingReconciliationReport, OrgBillingError> {
        reconcile_provider_at(
            &self.backend,
            SVC,
            &self.store,
            &self.settings,
            provider,
            Some(since),
            Some(until),
            rfc3339(now),
        )
        .await
    }

    fn seed(&self, key: &str, backend: Option<&str>, at: &str, tokens: (u64, u64), overlap: &str) {
        let harness = match backend {
            Some("claude" | "anthropic") => "claude",
            _ => "codex",
        };
        let cost = (tokens.0 + tokens.1) as f64 / 1000.0;
        self.store
            .record_usage_request(&NewUsageRequest {
                request_key: key.to_owned(),
                workspace: None,
                account: "local-account".to_owned(),
                harness: harness.to_owned(),
                backend: backend.map(str::to_owned),
                endpoint: None,
                runtime_version: None,
                session: Some("sess-1".to_owned()),
                run: Some("run-1".to_owned()),
                bot: Some("crew-builder-bot".to_owned()),
                attempt: 1,
                request_id: Some(key.to_owned()),
                sequence: 1,
                at: at.to_owned(),
                day: at[..10].to_owned(),
                evidence: "provider_response".to_owned(),
                activity: "user".to_owned(),
                model: Some("gpt-4o".to_owned()),
                tier: "standard".to_owned(),
                input_tokens: Some(tokens.0),
                output_tokens: Some(tokens.1),
                cache_read_tokens: None,
                cache_write_tokens: None,
                prompt_tokens: None,
                reasoning_tokens: None,
                reasoning_in_output: false,
                total_tokens: Some(tokens.0 + tokens.1),
                semantics: "delta".to_owned(),
                operation: "billable".to_owned(),
                replaces_key: None,
                reported_cost: Some(cost),
                reported_currency: Some("USD".to_owned()),
                parent_key: None,
                overlap: overlap.to_owned(),
                raw_usage: None,
            })
            .unwrap();
    }
}

fn rfc3339(ts: &str) -> OffsetDateTime {
    OffsetDateTime::parse(ts, &Rfc3339).expect("valid rfc3339")
}

fn ok_json(body: &str) -> Reply {
    Reply::raw(200, body.as_bytes().to_vec())
}

#[tokio::test]
async fn openai_multipage_reconciliation_separates_matched_external_delayed_and_currencies() {
    let h = Harness::new();
    h.seed(
        "o-1",
        Some("openai"),
        "2026-10-10T10:00:00Z",
        (700, 300),
        "none",
    );
    h.seed(
        "o-2",
        Some("openai"),
        "2026-10-11T15:00:00Z",
        (500, 300),
        "none",
    );

    let d10 = rfc3339("2026-10-10T00:00:00Z").unix_timestamp();
    let d11 = rfc3339("2026-10-11T00:00:00Z").unix_timestamp();
    let server = Server::start(
        move |req| match (req.path(), req.param("page").as_deref()) {
            ("/v1/organization/usage/completions", None) => ok_json(&format!(
                r#"{{"data":[{{"start_time":{d10},"results":[{{"input_tokens":1200,"input_cached_tokens":200,"output_tokens":400}}]}}],"has_more":true,"next_page":"u2"}}"#
            )),
            ("/v1/organization/usage/completions", Some("u2")) => ok_json(&format!(
                r#"{{"data":[{{"start_time":{d10},"results":[{{"input_tokens":300,"input_cached_tokens":0,"output_tokens":100}}]}},{{"start_time":{d11},"results":[{{"input_tokens":200,"input_cached_tokens":0,"output_tokens":100}}]}}],"has_more":false}}"#
            )),
            ("/v1/organization/costs", None) => ok_json(&format!(
                r#"{{"data":[{{"start_time":{d10},"results":[{{"amount":{{"value":2.5,"currency":"usd"}}}}]}}],"has_more":true,"next_page":"c2"}}"#
            )),
            ("/v1/organization/costs", Some("c2")) => ok_json(&format!(
                r#"{{"data":[{{"start_time":{d10},"results":[{{"amount":{{"value":0.75,"currency":"eur"}}}}]}},{{"start_time":{d11},"results":[{{"amount":{{"value":0.3,"currency":"usd"}}}}]}}],"has_more":false}}"#
            )),
            _ => Reply::status(404),
        },
    )
    .await;

    h.connect("openai", OPENAI_KEY, Some("org-test-1"), &server.base);
    let report = h
        .reconcile(
            "openai",
            "2026-10-10T00:00:00Z",
            "2026-10-12T00:00:00Z",
            "2026-10-12T12:00:00Z",
        )
        .await
        .unwrap();

    let seen = server.seen();
    assert_eq!(seen.len(), 4);
    let auth = format!("Bearer {OPENAI_KEY}");
    for req in &seen {
        assert_eq!(req.header("authorization"), Some(auth.as_str()));
        assert_eq!(req.header("openai-organization"), Some("org-test-1"));
    }
    assert_eq!(
        (
            report.org_statement.usage_pages_fetched,
            report.org_statement.cost_pages_fetched
        ),
        (2, 2)
    );
    assert_eq!(
        (
            report.local_summary.tokens,
            report.org_statement.tokens,
            report.matched.tokens,
            report.unmatched_external.tokens,
            report.delayed.tokens
        ),
        (1800, 2300, 1300, 1000, 500)
    );
    let usd = report
        .org_statement
        .costs_by_currency
        .iter()
        .find(|c| c.currency == "USD")
        .unwrap();
    let eur = report
        .org_statement
        .costs_by_currency
        .iter()
        .find(|c| c.currency == "EUR")
        .unwrap();
    assert!((usd.amount - 2.8).abs() < 1e-6 && (eur.amount - 0.75).abs() < 1e-6);
    assert!(report.local_summary.estimated_costs_by_currency.is_empty());
    assert!((report.local_summary.reported_costs_by_currency[0].amount - 1.8).abs() < 1e-6);
    let json_out = serde_json::to_string(&report).unwrap();
    assert!(!json_out.contains("crew-builder-bot") && !json_out.contains(OPENAI_KEY));
}

#[tokio::test]
async fn anthropic_multipage_reconciliation_converts_cents_and_verifies_headers() {
    let h = Harness::new();
    h.seed(
        "a-1",
        Some("claude"),
        "2026-10-13T09:00:00Z",
        (600, 400),
        "included_in_history",
    );

    let server = Server::start(
        move |req| match (req.path(), req.param("page").as_deref()) {
            ("/v1/organizations/usage_report/messages", None) => ok_json(
                r#"{"data":[{"starting_at":"2026-10-13T00:00:00Z","results":[{"uncached_input_tokens":500,"cache_read_input_tokens":200,"cache_creation":{"ephemeral_1h_input_tokens":50,"ephemeral_5m_input_tokens":50},"output_tokens":400}]}],"has_more":true,"next_page":"u2"}"#,
            ),
            ("/v1/organizations/usage_report/messages", Some("u2")) => ok_json(
                r#"{"data":[{"starting_at":"2026-10-13T00:00:00Z","results":[{"uncached_input_tokens":200,"cache_read_input_tokens":0,"output_tokens":100}]}],"has_more":false}"#,
            ),
            ("/v1/organizations/cost_report", None) => ok_json(
                r#"{"data":[{"starting_at":"2026-10-13T00:00:00Z","results":[{"amount":"90","currency":"USD"}]}],"has_more":true,"next_page":"c2"}"#,
            ),
            ("/v1/organizations/cost_report", Some("c2")) => ok_json(
                r#"{"data":[{"starting_at":"2026-10-13T00:00:00Z","results":[{"amount":"35","currency":"USD"}]}],"has_more":false}"#,
            ),
            _ => Reply::status(404),
        },
    )
    .await;

    h.connect("anthropic", ANTHROPIC_KEY, None, &server.base);
    let report = h
        .reconcile(
            "anthropic",
            "2026-10-13",
            "2026-10-14",
            "2026-10-15T12:00:00Z",
        )
        .await
        .unwrap();
    for req in &server.seen() {
        assert_eq!(req.header("x-api-key"), Some(ANTHROPIC_KEY));
        assert_eq!(req.header("anthropic-version"), Some("2023-06-01"));
    }
    assert_eq!(
        (
            report.org_statement.tokens,
            report.org_statement.cache_read_tokens,
            report.org_statement.cache_write_tokens
        ),
        (1500, 200, 100)
    );
    assert_eq!(
        (
            report.local_summary.tokens,
            report.matched.tokens,
            report.unmatched_external.tokens
        ),
        (1000, 1000, 500)
    );
    assert!((report.org_statement.costs_by_currency[0].amount - 1.25).abs() < 1e-6);
}

#[test]
fn truncated_statement_emits_explicit_caveat() {
    let h = Harness::new();
    let statement = OrgStatement {
        truncated: true,
        usage_pages_fetched: 100,
        ..OrgStatement::default()
    };
    let report = reconcile::reconcile_statement(
        &h.store,
        &h.settings,
        "openai",
        None,
        rfc3339("2026-10-10T00:00:00Z"),
        rfc3339("2026-10-11T00:00:00Z"),
        rfc3339("2026-10-15T12:00:00Z"),
        &statement,
    )
    .unwrap();
    assert!(
        report
            .caveats
            .iter()
            .any(|c| c.contains("truncated") && c.contains("partial"))
    );
}

#[tokio::test]
async fn live_rows_midday_utc_alignment_and_malformed_or_looping_pages() {
    let h = Harness::new();
    h.seed(
        "l-1",
        None,
        "2026-10-10T08:00:00Z",
        (300, 200),
        "included_in_history",
    );
    h.seed(
        "l-2",
        Some("codex"),
        "2026-10-11T22:00:00Z",
        (300, 200),
        "includes_children",
    );
    h.seed(
        "skip",
        Some("openai"),
        "2026-10-10T08:00:00Z",
        (300, 200),
        "included_in_parent",
    );

    let server = Server::start(|req| match req.path() {
        "/v1/organization/usage/completions" => {
            ok_json(r#"{"data":[],"has_more":true,"next_page":"loop"}"#)
        }
        "/v1/organization/costs" => ok_json(r#"{"data":[],"has_more":false}"#),
        _ => Reply::status(404),
    })
    .await;
    h.connect("openai", OPENAI_KEY, None, &server.base);
    let report = h
        .reconcile(
            "openai",
            "2026-10-10T14:30:00Z",
            "2026-10-11T09:15:00Z",
            "2026-10-15T12:00:00Z",
        )
        .await
        .unwrap();
    assert_eq!(
        (report.since.as_str(), report.until.as_str()),
        ("2026-10-10T00:00:00Z", "2026-10-12T00:00:00Z")
    );
    assert_eq!(report.local_summary.tokens, 1000);
    assert!(report.caveats.iter().any(|c| c.contains("truncated")));
    assert!(report.caveats.iter().any(|c| c.contains("completions")));

    let bad = Server::start(|_| ok_json(r#"{"unexpected":true}"#)).await;
    h.connect("openai", OPENAI_KEY, None, &bad.base);
    let err = h
        .reconcile("openai", "2026-10-10", "2026-10-11", "2026-10-15T12:00:00Z")
        .await
        .unwrap_err();
    assert!(matches!(err, OrgBillingError::ProviderUpstream { .. }));
}

#[tokio::test]
async fn reconcile_withholds_obsolete_reports_without_clobbering_a_rebind_or_disconnect() {
    let h = Harness::new();
    let (store_d, backend_d) = (Arc::clone(&h.store), Arc::clone(&h.backend));
    let server_d = Server::start(move |req| {
        if req.path() == "/v1/organization/usage/completions" {
            disconnect(&backend_d, SVC, &store_d, "openai").unwrap();
        }
        ok_json(r#"{"data":[],"has_more":false}"#)
    })
    .await;
    h.connect("openai", OPENAI_KEY, None, &server_d.base);
    assert_eq!(
        h.reconcile("openai", "2026-10-10", "2026-10-11", "2026-10-15T12:00:00Z")
            .await
            .unwrap_err(),
        OrgBillingError::ConnectionChanged
    );
    assert_eq!(
        list_overview(&h.backend, SVC, &h.store)
            .unwrap()
            .connections[0]
            .status,
        "disconnected"
    );

    let (store_r, backend_r) = (Arc::clone(&h.store), Arc::clone(&h.backend));
    let server_r = Server::start(move |req| {
        if req.path() == "/v1/organization/usage/completions" {
            let req = OrgBillingConnectRequest {
                admin_api_key: OPENAI_KEY.to_owned(),
                org_id: Some("org-rebound".to_owned()),
                label: None,
                base_url: Some("https://rebound.example.com".to_owned()),
            };
            connect(&backend_r, SVC, &store_r, "openai", &req).unwrap();
        }
        ok_json(r#"{"data":[],"has_more":false}"#)
    })
    .await;
    h.connect("openai", OPENAI_KEY, Some("org-initial"), &server_r.base);
    assert_eq!(
        h.reconcile("openai", "2026-10-10", "2026-10-11", "2026-10-15T12:00:00Z")
            .await
            .unwrap_err(),
        OrgBillingError::ConnectionChanged
    );
    let after = list_overview(&h.backend, SVC, &h.store).unwrap();
    assert_eq!(after.connections[0].org_id.as_deref(), Some("org-rebound"));
    assert_eq!(
        after.connections[0].base_url.as_deref(),
        Some("https://rebound.example.com")
    );
    assert_eq!(after.connections[0].last_synced_at, None);
}

#[tokio::test]
async fn reconcile_rejects_a_rotated_key_even_if_public_metadata_is_unchanged() {
    let h = Harness::new();
    let (store, backend) = (Arc::clone(&h.store), Arc::clone(&h.backend));
    let server = Server::start(move |req| {
        if req.path() == "/v1/organization/usage/completions" {
            let meta = read_meta(&store, "openai").unwrap().unwrap();
            let replacement = OrgBillingConnectRequest {
                admin_api_key: "local-replacement-key".to_owned(),
                org_id: meta.org_id,
                label: meta.label,
                base_url: meta.base_url,
            };
            connect(&backend, SVC, &store, "openai", &replacement).unwrap();
        }
        ok_json(r#"{"data":[],"has_more":false}"#)
    })
    .await;
    h.connect("openai", OPENAI_KEY, Some("org-initial"), &server.base);
    let before = read_meta(&h.store, "openai").unwrap().unwrap();
    assert_eq!(
        h.reconcile("openai", "2026-10-10", "2026-10-11", "2026-10-15T12:00:00Z")
            .await
            .unwrap_err(),
        OrgBillingError::ConnectionChanged
    );
    let after = read_meta(&h.store, "openai").unwrap().unwrap();
    assert_ne!(after.connection_id, before.connection_id);
    assert_eq!(after.connected_at, before.connected_at);
    assert_eq!(after.last_synced_at, None);
}

#[tokio::test]
async fn provider_http_errors_401_403_500_redact_admin_key() {
    for (status_code, kind) in [(401, "auth"), (403, "auth"), (429, "rate"), (500, "up")] {
        let h = Harness::new();
        let body = format!("upstream rejected key {OPENAI_KEY}");
        let server =
            Server::start(move |_| Reply::raw(status_code, body.clone().into_bytes())).await;
        h.connect("openai", OPENAI_KEY, None, &server.base);
        let err = reconcile_provider(
            &h.backend,
            SVC,
            &h.store,
            &h.settings,
            "openai",
            Some("2026-10-10"),
            Some("2026-10-11"),
        )
        .await
        .unwrap_err();
        assert!(!err.to_string().contains(OPENAI_KEY) && !format!("{err:?}").contains(OPENAI_KEY));
        match kind {
            "auth" => assert!(
                matches!(err, OrgBillingError::ProviderAuth { status, .. } if status == status_code)
            ),
            "rate" => assert!(matches!(err, OrgBillingError::ProviderRateLimited { .. })),
            "up" => assert!(matches!(
                err,
                OrgBillingError::ProviderUpstream {
                    status: Some(500),
                    ..
                }
            )),
            _ => unreachable!(),
        }
    }
}
