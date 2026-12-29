//! Middleware that notes a person is here and keeps cached status fresh.

use axum::extract::{Request, State};
use axum::response::Response;

use crate::http::AppState;

fn is_read_method(method: &axum::http::Method) -> bool {
    matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD)
}

fn notes_activity(method: &axum::http::Method, route: &str, path: &str) -> bool {
    route != "/api/projects/{id}/session-plans/search"
        && !is_read_method(method)
        && !matches!(
            path,
            "/api/settings/project-scopes" | "/api/settings/preferences/query"
        )
}

fn changes_checkouts(method: &axum::http::Method, route: &str, path: &str) -> bool {
    route != "/api/projects/{id}/session-plans/search"
        && !is_read_method(method)
        && moves_checkouts(method, path)
}

/// A request that changes something means a person is here, which puts off an
/// automatic update. Reads don't count: a window left open polls.
pub async fn note_activity(
    State(state): State<AppState>,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or("operation", axum::extract::MatchedPath::as_str);
    let timing = state
        .core
        .timings
        .span(&format!("{} {route}", request.method()));
    // This read uses a body to keep private search terms out of URLs.
    if notes_activity(request.method(), route, request.uri().path()) {
        state.core.updates.note_activity();
    }
    // A write to a project, thread, task, queue, clone or the workspace may move a branch or
    // a worktree, so the cached workspace status is dropped, whether or not the request
    // succeeded and without telling the windows: the one that wrote reads again, and a
    // change to the library itself announces itself. Settings, engines, usage and the like
    // cannot move a checkout.
    let changes = changes_checkouts(request.method(), route, request.uri().path());
    let response = next.run(request).await;
    if changes {
        state.core.workspace.invalidate_status();
        state.core.explorer.invalidate();
    }
    timing.finish(response.status().as_u16() < 400);
    response
}

/// Whether a write to this path can move a branch or a worktree.
fn moves_checkouts(method: &axum::http::Method, path: &str) -> bool {
    if is_read_method(method) {
        return false;
    }
    if *method == axum::http::Method::PATCH
        && path
            .strip_prefix("/api/threads/")
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
    {
        return false;
    }
    const PREFIXES: [&str; 11] = [
        "/api/projects",
        "/api/threads",
        "/api/workspace",
        "/api/watches",
        "/api/tasks",
        "/api/queue",
        "/api/clones",
        "/api/runs",
        "/api/approvals",
        "/api/history",
        "/api/storage",
    ];
    PREFIXES.iter().any(|prefix| {
        path.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use super::{changes_checkouts, moves_checkouts, notes_activity};

    #[test]
    fn head_requests_are_reads_not_activity_or_checkout_writes() {
        for path in [
            "/api/projects",
            "/api/threads/t1/files/raw",
            "/api/projects/p1/icon/raw",
        ] {
            assert!(!notes_activity(&Method::HEAD, path, path));
            assert!(!changes_checkouts(&Method::HEAD, path, path));
            assert!(!moves_checkouts(&Method::HEAD, path));
            assert!(!notes_activity(&Method::GET, path, path));
            assert!(!changes_checkouts(&Method::GET, path, path));
        }
        assert!(notes_activity(
            &Method::POST,
            "/api/threads",
            "/api/threads"
        ));
        assert!(changes_checkouts(
            &Method::POST,
            "/api/threads",
            "/api/threads"
        ));
    }

    #[test]
    fn only_writes_that_can_move_a_checkout_drop_the_workspace_status() {
        assert!(moves_checkouts(&Method::POST, "/api/threads/t1/git/action"));
        assert!(moves_checkouts(&Method::POST, "/api/threads"));
        assert!(moves_checkouts(&Method::DELETE, "/api/threads/t1"));
        assert!(!moves_checkouts(&Method::PATCH, "/api/threads/t1"));
        assert!(moves_checkouts(&Method::PATCH, "/api/threads/t1/worktree"));
        assert!(moves_checkouts(
            &Method::POST,
            "/api/projects/p1/pulls/close"
        ));
        assert!(moves_checkouts(&Method::POST, "/api/workspace/setup"));
        assert!(!moves_checkouts(&Method::PUT, "/api/settings/preferences"));
        assert!(!moves_checkouts(
            &Method::POST,
            "/api/engines/claude/update"
        ));
        assert!(!moves_checkouts(&Method::POST, "/api/usage/refresh"));
        assert!(!moves_checkouts(&Method::POST, "/api/threadsx"));
    }
}
