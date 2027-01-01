//! Who may reach the service. Every route checks `Host` and `Origin`, which
//! defeats DNS rebinding; `/api`, `/agui` and `/ws` also need the per-launch
//! token or a remote session cookie, except scoped reads such as Planner progress.

mod middleware;
mod person;
mod session;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_core::util::sha256_hex;

pub use middleware::{guard_origin, require_auth};
use person::Refusals;
use session::Remote;

/// Answers whether one render was published with this frame token: the thread id,
/// the render id and the token from the URL. Core owns the folders and the digest,
/// so the middleware asks rather than reads.
pub type FrameCheck = Arc<dyn Fn(&str, &str, &str) -> bool + Send + Sync>;

/// Who made a refused `Person` call, as far as the credential tells. A process that holds the service token (the CLI, or an engine
/// that read `service.json`) is not told apart from another: there is no per-worker token yet
/// (`docs/worker-token-isolation.md`, rollout 4), so a worker shows up here as `service_token`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallerClass {
    /// The per-launch service token with no browser origin.
    ServiceToken,
    /// A remote session cookie, or a request that carries a browser `Origin`.
    Browser,
}

impl CallerClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ServiceToken => "service_token",
            Self::Browser => "browser",
        }
    }
}

/// One refused `Person` call, for the audit log. Only the method, the matched route pattern (never the URL, so no ids or
/// queries), the caller class and the answer's code: no body, header or token.
#[derive(Clone, Debug)]
pub struct PersonRefusal {
    pub method: String,
    pub route: String,
    /// The name of the one request field a handler refused (`FIELD_LEVEL`), a fixed label and never a value. `None` for a
    /// route that is `Person` as a whole.
    pub field: Option<&'static str>,
    pub caller: CallerClass,
    pub code: &'static str,
}

/// Writes one refusal to the audit log. An error is logged by the caller and never changes the refusal.
pub type RefusalSink = Arc<dyn Fn(&PersonRefusal) -> Result<(), String> + Send + Sync>;

/// A repeat of the same route by the same class inside this window writes no second row.
pub const REFUSAL_WINDOW: Duration = Duration::from_secs(60);

/// The audit target: `METHOD route`, plus ` [field]` for a handler-level refusal.
pub fn refusal_target(method: &str, route: &str, field: Option<&str>) -> String {
    match field {
        Some(field) => format!("{method} {route} [{field}]"),
        None => format!("{method} {route}"),
    }
}

pub struct Access {
    token_sha256: String,
    allowed_hosts: Vec<String>,
    remote: Option<Remote>,
    desktop: bool,
    /// `None` until the service hands core's check in, and then no frame token opens
    /// anything.
    frames: Option<FrameCheck>,
    /// The multiplexed streams this service holds open (`GET /api/stream`).
    pub streams: Arc<super::mux::Hub>,
    /// SHA-256 of this launch's person key. `None` unless a desktop shell owns the service, and then no
    /// request can present a valid key. The key itself is never stored here.
    person_key_sha256: Option<String>,
    /// Where a refused `Person` call is audited. `None` until the service hands core's writer in.
    refusals: Option<Refusals>,
    /// Development builds only: a `Person` route needs no key (`ORBYN_DEV_DISABLE_PERSON_KEY`).
    #[cfg(debug_assertions)]
    dev_person_open: bool,
}

/// The request header that carries the person key. Only a `Person` route reads it.
pub const PERSON_HEADER: &str = "x-orbyn-person";

/// A browser cannot set a header on a WebSocket, and the key must not go in the URL, so a socket offers it as a
/// subprotocol: `orbyn.person.<key>`, beside [`SOCKET_PROTOCOL`]. The offer is read only on an upgrade request.
pub const PERSON_PROTOCOL_PREFIX: &str = "orbyn.person.";

/// The one subprotocol a terminal socket selects. A browser fails a socket that offered protocols and was answered with
/// none, and the answer must never echo the key.
pub const SOCKET_PROTOCOL: &str = "orbyn.v1";

impl Access {
    pub fn new(token: &str, allowed_hosts: Vec<String>, remote_key_sha256: Option<String>) -> Self {
        Self {
            token_sha256: sha256_hex(token.as_bytes()),
            desktop: false,
            allowed_hosts: allowed_hosts
                .into_iter()
                .map(|host| host.to_ascii_lowercase())
                .collect(),
            remote: remote_key_sha256.map(|key_sha256| Remote {
                key_sha256,
                sessions: Mutex::new(HashMap::new()),
            }),
            frames: None,
            streams: Arc::default(),
            person_key_sha256: None,
            refusals: None,
            #[cfg(debug_assertions)]
            dev_person_open: false,
        }
    }

    /// Only a shell-owned process accepts the two exact native asset origins.
    pub fn with_desktop(mut self, desktop: bool) -> Self {
        self.desktop = desktop;
        self
    }

    /// Teaching this who may open a published page's frame. The service passes a check
    /// over core's render folders; without it a frame token opens nothing.
    pub fn with_frames(mut self, frames: FrameCheck) -> Self {
        self.frames = Some(frames);
        self
    }
}
