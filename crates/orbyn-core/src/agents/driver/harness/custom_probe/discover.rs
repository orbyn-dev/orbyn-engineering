//! Free pre-save `GET /models` discovery probe (zero metered tokens, zero persistence).

use orbyn_harness::{
    AuthMode, CustomEndpointError, CustomEndpointSpec, HarnessModelDetails, ProviderProfile,
    ProviderProtocol, resolve_custom_endpoint, validate_extra_headers,
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::http::{
    DEFAULT_PROBE_TIMEOUT, MAX_DISCOVER_MODELS_BODY_BYTES, build_probe_client, format_http_error,
    read_bounded_body, redirect_err, send_authed,
};
use crate::agents::driver::harness::credentials::RedactedSecret;

/// Result of a free `GET /models` discovery probe (zero metered tokens, zero persistence).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverModelsResult {
    pub discovered_models: Vec<String>,
    #[serde(default)]
    pub model_details: Vec<orbyn_harness::HarnessModelDetails>,
    pub models_probe_url: Option<String>,
    pub error: Option<String>,
}

/// Runs a free `GET /models` preview probe against a validated `CustomEndpointSpec`
/// using an already-resolved ephemeral `secret` (zero metered tokens, zero persistence).
///
/// Reuses the exact same URL, SSRF/loopback, header, redirect, and secret-scrubbing
/// invariants as [`super::probe_custom_endpoint`].
pub async fn discover_models_for_endpoint(
    spec: &CustomEndpointSpec,
    secret: Option<RedactedSecret>,
    cancel: CancellationToken,
) -> Result<DiscoverModelsResult, CustomEndpointError> {
    let (profile, preview) = resolve_custom_endpoint(spec)?;
    let validated_headers = validate_extra_headers(&spec.extra_headers)?;

    let Some(models_url) = preview.models_probe_url.clone() else {
        return Ok(DiscoverModelsResult {
            discovered_models: Vec::new(),
            model_details: Vec::new(),
            models_probe_url: None,
            error: Some("Model listing is not available in full-route mode.".into()),
        });
    };
    if cancel.is_cancelled() {
        return Ok(DiscoverModelsResult {
            discovered_models: Vec::new(),
            model_details: Vec::new(),
            models_probe_url: Some(models_url),
            error: Some("probe cancelled".into()),
        });
    }
    if matches!(
        profile.auth_mode,
        AuthMode::BearerKey | AuthMode::AnthropicApiKey
    ) && secret.is_none()
    {
        return Ok(DiscoverModelsResult {
            discovered_models: Vec::new(),
            model_details: Vec::new(),
            models_probe_url: Some(models_url),
            error: Some("credential is missing".into()),
        });
    }

    let client =
        match build_probe_client(DEFAULT_PROBE_TIMEOUT, preview.is_loopback, secret.as_ref()) {
            Ok(c) => c,
            Err(err) => {
                return Ok(DiscoverModelsResult {
                    discovered_models: Vec::new(),
                    model_details: Vec::new(),
                    models_probe_url: Some(models_url),
                    error: Some(err),
                });
            }
        };

    let listing = ModelListing {
        client: &client,
        profile: &profile,
        secret: secret.as_ref(),
        headers: &validated_headers,
        cancel: &cancel,
        url: &models_url,
    };
    match listing.fetch(DEFAULT_PROBE_TIMEOUT).await {
        Ok(Some((model_details, _))) => Ok(DiscoverModelsResult {
            discovered_models: model_details.iter().map(|m| m.id.clone()).collect(),
            model_details,
            models_probe_url: Some(models_url),
            error: None,
        }),
        result => Ok(DiscoverModelsResult {
            discovered_models: Vec::new(),
            model_details: Vec::new(),
            models_probe_url: Some(models_url),
            error: Some(result.err().unwrap_or_else(|| {
                "Model listing is unavailable. Enter a model ID manually.".into()
            })),
        }),
    }
}

/// Shared by free preview and connection checks. No partial results on failure.
pub(super) struct ModelListing<'a> {
    pub client: &'a reqwest::Client,
    pub profile: &'a ProviderProfile,
    pub secret: Option<&'a RedactedSecret>,
    pub headers: &'a std::collections::BTreeMap<String, String>,
    pub cancel: &'a CancellationToken,
    pub url: &'a str,
}

impl ModelListing<'_> {
    pub async fn fetch(
        &self,
        timeout: std::time::Duration,
    ) -> Result<Option<(Vec<HarnessModelDetails>, bool)>, String> {
        tokio::time::timeout(timeout, self.pages())
            .await
            .map_err(|_| "Model listing timed out.")?
    }

    async fn pages(&self) -> Result<Option<(Vec<HarnessModelDetails>, bool)>, String> {
        use reqwest::StatusCode;
        use std::collections::BTreeSet;
        let mut remaining = MAX_DISCOVER_MODELS_BODY_BYTES;
        let mut models = Vec::new();
        let mut seen = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        let mut req = self.client.get(self.url);
        for page in 0..32 {
            let resp =
                send_authed(req, self.profile, self.secret, self.headers, self.cancel).await?;
            let status = resp.status();
            if status.is_redirection() {
                return Err(redirect_err(status));
            }
            if page == 0
                && matches!(
                    status,
                    StatusCode::NOT_FOUND
                        | StatusCode::METHOD_NOT_ALLOWED
                        | StatusCode::NOT_IMPLEMENTED
                )
            {
                return Ok(None);
            }
            if !status.is_success() {
                return Err(format_http_error(status, resp, self.cancel, self.secret).await);
            }
            let body = read_bounded_body(resp, remaining + 1, self.cancel, self.secret).await?;
            remaining = remaining
                .checked_sub(body.len())
                .ok_or("Model listing exceeds 4 MiB.")?;
            let parsed = super::listing::parse_page(&body, self.secret)?;
            for row in parsed.models {
                if seen.insert(row.id.clone()) {
                    if models.len() == super::listing::MAX_MODELS {
                        return Err("Model listing exceeds 8192 unique models.".into());
                    }
                    models.push(row);
                }
            }
            if self.cancel.is_cancelled() {
                return Err("probe cancelled".into());
            }
            let Some(cursor) = parsed.cursor else {
                return Ok(Some((models, parsed.library_qwen)));
            };
            if self.profile.protocol != ProviderProtocol::AnthropicMessages
                || !cursors.insert(cursor.clone())
            {
                return Err("Model listing has an unsupported or repeated continuation.".into());
            }
            // Never follow provider-supplied URLs or carry credentials across origins.
            req = self.client.get(self.url).query(&[("after_id", cursor)]);
        }
        Err("Model listing exceeds 32 pages.".into())
    }
}
