//! Engines and ACP `Person` route table for `routes::classes`.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/acp/registry/{id}",
        "installs an agent from the registry",
    ),
    (
        "DELETE",
        "/api/acp/registry/{id}",
        "removes an agent the person installed from the registry",
    ),
    (
        "POST",
        "/api/engine-host/{family}/restart",
        "restarts an engine host, which ends the runs on it and resets its crash history",
    ),
    (
        "POST",
        "/api/engine-host/{family}/stop",
        "stops an engine host, which ends the runs on it",
    ),
    (
        "POST",
        "/api/projects/{project_id}/engines/{engine}/notice/acknowledge",
        "the person's acknowledgement of an engine's one-time notice, which lets runs without approvals start in the project",
    ),
    (
        "POST",
        "/api/threads/{id}/send-without-approvals",
        "runs one turn on an engine that never asks, without the mode the thread saved",
    ),
    (
        "POST",
        "/api/engines/custom",
        "registers a program to run as an engine",
    ),
    (
        "DELETE",
        "/api/engines/custom/{id}",
        "removes an engine the person registered",
    ),
    (
        "POST",
        "/api/engines/probe-binary",
        "runs a program the caller names",
    ),
    (
        "POST",
        "/api/engines/update-all",
        "updates all engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/install",
        "installs engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/install-recommended",
        "installs engine software",
    ),
    (
        "POST",
        "/api/engines/{id}/native-sessions/delete",
        "deletes a native session stored for the person's engine",
    ),
    (
        "POST",
        "/api/engines/{id}/update",
        "updates engine software",
    ),
    (
        "PUT",
        "/api/engines/{id}/code-mode",
        "the person turns Code Mode on or off for an engine, which changes what the engine may call",
    ),
    (
        "PUT",
        "/api/engines/antigravity/config",
        "changes how Antigravity signs in and saves or removes its API key in the keychain",
    ),
    (
        "POST",
        "/api/engines/antigravity/auth/start",
        "starts a Google sign-in flow for Antigravity",
    ),
    (
        "POST",
        "/api/engines/antigravity/auth/submit",
        "submits a Google sign-in code or callback URL for Antigravity",
    ),
    (
        "POST",
        "/api/engines/antigravity/auth/cancel",
        "cancels an in-progress Google sign-in flow for Antigravity",
    ),
    (
        "POST",
        "/api/engines/antigravity/auth/logout",
        "signs Antigravity out and clears its local tokens and keychain API keys",
    ),
    (
        "POST",
        "/api/engines/antigravity/runtime/install",
        "downloads and activates the managed Antigravity runtime",
    ),
    (
        "DELETE",
        "/api/engines/antigravity/runtime",
        "removes the managed Antigravity runtime",
    ),
];
