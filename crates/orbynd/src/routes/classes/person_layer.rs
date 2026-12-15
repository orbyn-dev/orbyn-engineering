use super::{ENFORCED, PERSON};
use axum::body::Body;
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use std::sync::Arc;

use crate::http::{ApiFailure, access::Access};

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
