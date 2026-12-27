//! Free pre-save `GET /models` discovery probe (zero metered tokens, zero persistence).

use orbyn_harness::{
    AuthMode, CustomEndpointError, CustomEndpointSpec, resolve_custom_endpoint,
    validate_extra_headers,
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

    let req = client.get(&models_url);
    let resp = match send_authed(req, &profile, secret.as_ref(), &validated_headers, &cancel).await
    {
        Ok(resp) => resp,
        Err(err) => {
            drop(secret);
            return Ok(DiscoverModelsResult {
                discovered_models: Vec::new(),
                model_details: Vec::new(),
                models_probe_url: Some(models_url),
                error: Some(err),
            });
        }
    };
    let status = resp.status();
    if status.is_redirection() {
        drop(secret);
        return Ok(DiscoverModelsResult {
            discovered_models: Vec::new(),
            model_details: Vec::new(),
            models_probe_url: Some(models_url),
            error: Some(redirect_err(status)),
        });
    }
    if !status.is_success() {
        let msg = format_http_error(status, resp, &cancel, secret.as_ref()).await;
        drop(secret);
        return Ok(DiscoverModelsResult {
            discovered_models: Vec::new(),
            model_details: Vec::new(),
            models_probe_url: Some(models_url),
            error: Some(msg),
        });
    }
    let body = match read_bounded_body(
        resp,
        MAX_DISCOVER_MODELS_BODY_BYTES,
        &cancel,
        secret.as_ref(),
    )
    .await
    {
        Ok(body) => body,
        Err(err) => {
            drop(secret);
            return Ok(DiscoverModelsResult {
                discovered_models: Vec::new(),
                model_details: Vec::new(),
                models_probe_url: Some(models_url),
                error: Some(err),
            });
        }
    };
    match super::listing::parse_discovered_models(&body, secret.as_ref()) {
        Ok(model_details) => Ok(DiscoverModelsResult {
            discovered_models: model_details.iter().map(|m| m.id.clone()).collect(),
            model_details,
            models_probe_url: Some(models_url),
            error: None,
        }),
        Err(err) => Ok(DiscoverModelsResult {
            discovered_models: Vec::new(),
            model_details: Vec::new(),
            models_probe_url: Some(models_url),
            error: Some(err),
        }),
    }
}
