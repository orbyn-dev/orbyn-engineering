//! The class of every protected route: `Local` is opened by the service token alone, `Person` is a route where acting as
//! the person matters (design: `docs/worker-token-isolation.md`, #441). A `Person` route listed in [`ENFORCED`] also needs
//! this launch's person key (`x-orbyn-person`), which only the desktop shell holds. Browser mode and the CLI cannot use an
//! enforced route (owner ruling): the answer is `403 desktop_required`. Since step 3 every `Person` route is enforced, and a
//! test fails for a `Person` route that is not.
//!
//! The rule for `Person`: the route decides or grants something only the person may (an approval, a trust or policy
//! grant, redaction), acts on the person's files or shell, moves a checkout (initialises git, creates or switches a branch or
//! ref: ruling F3, so a service-token agent cannot move the checkout under the person), replaces the app, or writes account or Crew state behind
//! `local_only`. Reads, an engine's own thread work and settings that grant nothing stay `Local`. The exception is a read that returns a secret itself: `GET /api/settings/secrets/patterns/{id}` returns a
//! pattern's text, which can be the secret spelled out, so a service-token agent must not read it.
//!
//! Left `Local` on purpose: `POST /api/threads/{id}/git/action` (push). Two routes are `Local` as a whole but check the key
//! in their handler for part of the request, listed in [`FIELD_LEVEL`]: `POST /api/projects/{id}/pulls/{number}/checkout` when its
//! body has `worktree: false` (a switch in the project's checkout), `POST /api/threads/{id}/runs` when its body raises
//! `permission_mode` above the thread's current mode, and `POST /agui/threads/{id}` when its `resume[]` is non-empty (it
//! answers an interrupt, as `decide` does). `/agui/threads/{id}` reads only `threadId`, `runId` and `resume`; `queue` and
//! `steer` take model, effort and options but no `permission_mode`. `PATCH /api/threads/{id}` also takes it and is `Person`
//! as a whole.
//!
//! `Person` routes are listed here with a reason each. Every other protected route is `"local"` in `tests/routes.json`,
//! one line each, so a new route must be classified in a diff: the route-table test fails for a route with no class.
//!
//! The terminal sockets are `GET` routes a browser opens with `new WebSocket`, which cannot set a header, and the key must
//! not be in the URL. The page offers it as the subprotocol `orbyn.person.<key>` beside `orbyn.v1` (the only one the upgrade
//! answers); [`require_person`] reads it on an upgrade request only (`http/access.rs`).
//!
//! To add a `Person` route: one row in [`PERSON`], one line in [`ENFORCED`], one in the web client's list
//! (`web/src/api/personKey.ts`), and a row in `tests/routes.json`. Tests fail for an entry that is not a `Person` route or not
//! a registered route, and for a `Person` route that is not enforced.

use axum::body::Body;
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use std::sync::Arc;

use crate::http::{ApiFailure, access::Access};

mod account;
mod crew;
mod devices;
mod enforced;
mod engines;
mod scm;
mod system;
mod threads;

pub use enforced::ENFORCED;

/// Routes that stay `Local` as a whole but check the key in their handler for part of the request body (docs/worker-token-isolation.md,
/// "field-level"): `(method, path, field)`. A test fails for an entry that is not a `local` row of `tests/routes.json`, and
/// the web client sends the key on these routes too (`web/src/api/personKey.ts`).
#[cfg(test)]
pub const FIELD_LEVEL: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/threads/{id}/runs",
        "permission_mode above the thread's current mode (routes/runs.rs)",
    ),
    (
        "POST",
        "/agui/threads/{id}",
        "a non-empty resume[], which answers an interrupt (routes/stream.rs)",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/checkout",
        "worktree false, which switches the project's own checkout (routes/pulls.rs)",
    ),
];

/// Whether a request for this method and matched route pattern needs the person key.
/// A `HEAD` is answered by the route's `GET` handler (status and headers, no body), so it takes the `GET` row: otherwise a
/// service-token agent could ask `HEAD` whether a protected pattern exists.
fn needs_key(method: &str, pattern: &str) -> bool {
    let method = if method == "HEAD" { "GET" } else { method };
    ENFORCED.iter().any(|(m, p)| (*m, *p) == (method, pattern))
        && PERSON.iter().any(|(m, p, _)| (*m, *p) == (method, pattern))
}

/// Refuses an enforced `Person` route without this launch's person key, with 403. Runs after `require_auth`, so a
/// request with no credential still answers 401, and inside the route, so the matched pattern is known.
pub async fn require_person(
    State(access): State<Arc<Access>>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, ApiFailure> {
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_owned())
        .filter(|path| needs_key(request.method().as_str(), path));
    if let Some(route) = route
        && let Err(refusal) = access.person_check(request.headers())
    {
        // The row names the method and the matched pattern, never the URL, a header or a body.
        access.audit_person_refusal(
            request.method().as_str(),
            &route,
            None,
            access.caller_class(request.headers()),
        );
        return Err(refusal);
    }
    Ok(next.run(request).await)
}

type PersonEntry = (&'static str, &'static str, &'static str);

const PERSON_PARTS: &[&[PersonEntry]] = &[
    account::PERSON,
    engines::PERSON,
    devices::PERSON,
    system::PERSON,
    crew::AUTONOMY,
    crew::PROJECTS,
    crew::RUNTIME,
    scm::PERSON,
    threads::PERSON,
];

pub(super) const fn slices_len<T>(parts: &[&[T]]) -> usize {
    let mut len = 0;
    let mut i = 0;
    while i < parts.len() {
        len += parts[i].len();
        i += 1;
    }
    len
}

pub(super) const fn concat_slices<T: Copy, const N: usize>(parts: &[&[T]], fill: T) -> [T; N] {
    let mut out = [fill; N];
    let mut out_i = 0;
    let mut p = 0;
    while p < parts.len() {
        let slice = parts[p];
        let mut i = 0;
        while i < slice.len() {
            out[out_i] = slice[i];
            out_i += 1;
            i += 1;
        }
        p += 1;
    }
    out
}

const PERSON_LEN: usize = slices_len(PERSON_PARTS);
static PERSON_DATA: [PersonEntry; PERSON_LEN] =
    concat_slices::<PersonEntry, PERSON_LEN>(PERSON_PARTS, ("", "", ""));

/// `(method, path, why)` for each `Person` route.
pub static PERSON: &[(&str, &str, &str)] = &PERSON_DATA;

#[cfg(test)]
mod tests;
