use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::http::{HeaderMap, header};
use orbyn_core::util::{secrets_match, sha256_hex};

use crate::http::ApiFailure;

use super::{
    Access, CallerClass, PERSON_HEADER, PERSON_PROTOCOL_PREFIX, PersonRefusal, REFUSAL_WINDOW,
    RefusalSink, refusal_target,
};

/// Most `(route, caller)` pairs remembered. Routes come from the matched-pattern table, so the real count is far below
/// this; the bound keeps the map small whatever a caller sends.
const REFUSAL_KEYS: usize = 1024;

pub(super) struct Refusals {
    sink: RefusalSink,
    clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    seen: Mutex<HashMap<(String, CallerClass), Instant>>,
}

/// The key a request presents: the header, or on a WebSocket upgrade the `orbyn.person.` subprotocol.
fn person_candidate(headers: &HeaderMap) -> Option<&str> {
    if let Some(value) = headers
        .get(PERSON_HEADER)
        .and_then(|value| value.to_str().ok())
    {
        return Some(value);
    }
    let upgrade = headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    if !upgrade {
        return None;
    }
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .find_map(|protocol| protocol.trim().strip_prefix(PERSON_PROTOCOL_PREFIX))
}

impl Access {
    /// Audits each refused `Person` call through `sink`, once per route and caller class a minute.
    pub fn with_refusal_audit(self, sink: RefusalSink) -> Self {
        self.with_refusal_audit_clock(sink, Arc::new(Instant::now))
    }

    /// As [`Self::with_refusal_audit`] with the clock the window reads, so a test needs no minute of waiting.
    pub fn with_refusal_audit_clock(
        mut self,
        sink: RefusalSink,
        clock: Arc<dyn Fn() -> Instant + Send + Sync>,
    ) -> Self {
        self.refusals = Some(Refusals {
            sink,
            clock,
            seen: Mutex::new(HashMap::new()),
        });
        self
    }

    /// The answer's code, which `person_check` gives for a refusal: a service with no shell has no key.
    fn refusal_code(&self) -> &'static str {
        if self.person_key_sha256.is_some() {
            "person_required"
        } else {
            "desktop_required"
        }
    }

    /// Who is calling, from the credential and the origin. `require_auth` has already passed.
    pub fn caller_class(&self, headers: &HeaderMap) -> CallerClass {
        if self.cookie_valid(headers) || headers.contains_key(header::ORIGIN) {
            CallerClass::Browser
        } else {
            CallerClass::ServiceToken
        }
    }

    /// `person_check` for a handler that checks the key for part of its request (`FIELD_LEVEL`). A refusal is audited
    /// through the same path as the route-level one, under `field`, and returned unchanged. `route` is the matched route
    /// pattern (`MatchedPath`), never the URL.
    pub fn person_check_field(
        &self,
        headers: &HeaderMap,
        method: &str,
        route: &str,
        field: &'static str,
    ) -> Result<(), ApiFailure> {
        self.person_check(headers).inspect_err(|_| {
            self.audit_person_refusal(method, route, Some(field), self.caller_class(headers));
        })
    }

    /// Writes one audit row for a refused `Person` call unless the same route, field and class already wrote one this
    /// minute. A failed write is logged and nothing more: the caller still gets its refusal.
    pub fn audit_person_refusal(
        &self,
        method: &str,
        route: &str,
        field: Option<&'static str>,
        caller: CallerClass,
    ) {
        let Some(refusals) = &self.refusals else {
            return;
        };
        let now = (refusals.clock)();
        {
            let mut seen = refusals
                .seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let key = (refusal_target(method, route, field), caller);
            if seen
                .get(&key)
                .is_some_and(|last| now.saturating_duration_since(*last) < REFUSAL_WINDOW)
            {
                return;
            }
            if seen.len() >= REFUSAL_KEYS {
                seen.retain(|_, last| now.saturating_duration_since(*last) < REFUSAL_WINDOW);
                if seen.len() >= REFUSAL_KEYS {
                    return;
                }
            }
            seen.insert(key, now);
        }
        let refusal = PersonRefusal {
            method: method.to_owned(),
            route: route.to_owned(),
            field,
            caller,
            code: self.refusal_code(),
        };
        if let Err(error) = (refusals.sink)(&refusal) {
            tracing::warn!(%error, "could not audit a refused person route");
        }
    }

    /// Records this launch's person key, as a digest only. The caller hands the key itself to the desktop
    /// shell on the ready line and keeps it nowhere else.
    pub fn with_person_key(mut self, key: Option<&str>) -> Self {
        self.person_key_sha256 = key.map(|key| sha256_hex(key.as_bytes()));
        self
    }

    /// Development builds only, and off unless asked for: lets a `Person` route through with no key, so
    /// web tests and local development work without a desktop shell. Not compiled into a release build.
    #[cfg(debug_assertions)]
    pub fn with_dev_person_override(mut self, open: bool) -> Self {
        self.dev_person_open = open;
        self
    }

    /// Whether this request may use a `Person` route: it carries this launch's person key. A service with
    /// no desktop shell has no key, and answers `desktop_required`.
    pub fn person_check(&self, headers: &HeaderMap) -> Result<(), ApiFailure> {
        #[cfg(debug_assertions)]
        if self.dev_person_open {
            return Ok(());
        }
        let Some(digest) = &self.person_key_sha256 else {
            return Err(ApiFailure::forbidden(
                "desktop_required",
                "This action is only available in the desktop app.",
            ));
        };
        if person_candidate(headers).is_some_and(|candidate| secrets_match(candidate, digest)) {
            Ok(())
        } else {
            Err(ApiFailure::forbidden(
                "person_required",
                "This action needs the person at the desktop app.",
            ))
        }
    }
}
