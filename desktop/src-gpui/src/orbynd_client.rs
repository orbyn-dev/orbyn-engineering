//! Loopback-only HTTP client for `orbynd`'s `/api/ide/*` coordination routes.
//!
//! Uses `Authorization: Bearer <token>` and never sends `x-orbyn-person`.

use orbyn_contracts::{IdeOpenFileRequest, IdeSelectionHandoff, IdeStatus, SetIdeMode};
use reqwest::Client;
use thiserror::Error;
use url::Url;

use crate::bridge::{OrbynOriginGuard, OriginGuardError};

/// Error returned by [`OrbyndIdeClient`].
#[derive(Debug, Error)]
pub enum OrbyndClientError {
    #[error("rejected non-loopback orbynd base URL: {0}")]
    InvalidOrigin(#[from] OriginGuardError),
    #[error("invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("orbynd returned HTTP {status}: {body}")]
    UnexpectedStatus { status: u16, body: String },
}

/// Async loopback-only client for `orbynd`'s `/api/ide/*` endpoints.
#[derive(Clone)]
pub struct OrbyndIdeClient {
    base_url: Url,
    token: String,
    http: Client,
}

impl OrbyndIdeClient {
    /// Creates a new client after validating that `base_url` is a loopback `http` origin.
    pub fn new(base_url: &str, token: impl Into<String>) -> Result<Self, OrbyndClientError> {
        let _guard = OrbynOriginGuard::from_orbynd_url(base_url)?;
        let normalized = format!("{}/", base_url.trim_end_matches('/'));
        let parsed = Url::parse(&normalized)?;
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()?;
        Ok(Self {
            base_url: parsed,
            token: token.into(),
            http,
        })
    }

    fn endpoint(&self, path: &str) -> Result<Url, OrbyndClientError> {
        Ok(self.base_url.join(path.trim_start_matches('/'))?)
    }

    /// `GET /api/ide/status`
    pub async fn status(&self) -> Result<IdeStatus, OrbyndClientError> {
        let resp = self
            .http
            .get(self.endpoint("/api/ide/status")?)
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// `POST /api/ide/mode`
    pub async fn set_mode(&self, req: &SetIdeMode) -> Result<IdeStatus, OrbyndClientError> {
        let resp = self
            .http
            .post(self.endpoint("/api/ide/mode")?)
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// `POST /api/ide/open`
    pub async fn open_file(
        &self,
        req: &IdeOpenFileRequest,
    ) -> Result<IdeStatus, OrbyndClientError> {
        let resp = self
            .http
            .post(self.endpoint("/api/ide/open")?)
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        parse_json_response(resp).await
    }

    /// `POST /api/ide/handoff`
    pub async fn handoff(&self, req: &IdeSelectionHandoff) -> Result<(), OrbyndClientError> {
        let resp = self
            .http
            .post(self.endpoint("/api/ide/handoff")?)
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        if resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            Err(OrbyndClientError::UnexpectedStatus { status, body })
        }
    }
}

async fn parse_json_response<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T, OrbyndClientError> {
    if resp.status().is_success() {
        Ok(resp.json::<T>().await?)
    } else {
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        Err(OrbyndClientError::UnexpectedStatus { status, body })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{IdeDockState, IdeMode};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn rejects_non_loopback_base_urls() {
        for bad in [
            "https://example.com",
            "http://example.com:4242",
            "http://192.168.1.10:4242",
            "https://127.0.0.1:4242",
            "vscode-webview://extension-host",
            "file:///tmp/orbynd",
        ] {
            let err = OrbyndIdeClient::new(bad, "tok").err().expect("must reject");
            assert!(
                matches!(err, OrbyndClientError::InvalidOrigin(_)),
                "unexpected error for {bad}: {err}"
            );
        }

        assert!(OrbyndIdeClient::new("http://127.0.0.1:4242", "tok").is_ok());
        assert!(OrbyndIdeClient::new("http://localhost:4242", "tok").is_ok());
        assert!(OrbyndIdeClient::new("http://[::1]:4242", "tok").is_ok());
    }

    #[tokio::test]
    async fn sends_bearer_auth_only_and_never_sends_person_key_header() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 4096];
            let n = socket.read(&mut buf).await.expect("read");
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();

            let body = serde_json::to_string(&IdeStatus {
                available: true,
                mode: IdeMode::Ide,
                dock: IdeDockState::Docked,
                host: Some("rscode-gpui".to_string()),
                project_id: None,
                worktree_path: None,
                active_file: None,
                reason: None,
            })
            .expect("serialize status");
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            socket
                .write_all(response.as_bytes())
                .await
                .expect("write response");
            raw
        });

        let client =
            OrbyndIdeClient::new(&format!("http://{addr}"), "test-bearer-123").expect("client");
        let status = client.status().await.expect("status");
        assert!(status.available);
        assert_eq!(status.mode, IdeMode::Ide);

        let raw_req = server.await.expect("server join");
        let lower = raw_req.to_ascii_lowercase();
        assert!(raw_req.starts_with("GET /api/ide/status HTTP/1.1"));
        assert!(lower.contains("authorization: bearer test-bearer-123"));
        assert!(!lower.contains("x-orbyn-person"));
    }
}
