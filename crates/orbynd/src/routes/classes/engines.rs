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
        "/api/acp/registry/{id}/update",
        "updates an agent the person installed from the registry",
    ),
    (
        "POST",
        "/api/acp/registry/{id}/auth/login",
        "signs the person into an installed ACP registry agent",
    ),
    (
        "POST",
        "/api/acp/registry/{id}/auth/logout",
        "signs the person out of an installed ACP registry agent",
    ),
    (
        "POST",
        "/api/acp/registry/{id}/providers/set",
        "configures a provider on an installed ACP registry agent",
    ),
    (
        "POST",
        "/api/acp/registry/{id}/providers/disable",
        "disables a provider on an installed ACP registry agent",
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
    (
        "POST",
        "/api/engines/{id}/auth/login",
        "starts an interactive Claude Code sign-in flow for the person",
    ),
    (
        "POST",
        "/api/engines/{id}/auth/code",
        "submits the person's one-time Claude Code sign-in code",
    ),
    (
        "GET",
        "/api/engines/{id}/auth/status",
        "reads the person's active Claude Code sign-in flow status",
    ),
    (
        "POST",
        "/api/engines/{id}/auth/cancel",
        "cancels the person's active Claude Code sign-in flow",
    ),
    (
        "POST",
        "/api/engines/{id}/auth/logout",
        "signs the person out of Claude Code",
    ),
    (
        "GET",
        "/api/engines/{id}/router-token",
        "checks whether a Claude router auth token is saved in the person's keychain",
    ),
    (
        "PUT",
        "/api/engines/{id}/router-token",
        "saves a Claude router auth token into the person's keychain",
    ),
    (
        "DELETE",
        "/api/engines/{id}/router-token",
        "removes a Claude router auth token from the person's keychain",
    ),
    (
        "PUT",
        "/api/engines/{id}/config",
        "edits the person's provider configuration file",
    ),
    (
        "POST",
        "/api/engines/{id}/config/reset",
        "removes the person's provider profile overrides",
    ),
    (
        "POST",
        "/api/engines/{id}/config/restore",
        "restores the previous version of the person's provider profile",
    ),
    (
        "POST",
        "/api/engines/{id}/mcp/{server}/auth/start",
        "starts an MCP server OAuth sign-in flow for the person",
    ),
    (
        "POST",
        "/api/engines/{id}/mcp/{server}/auth/callback",
        "submits an MCP server OAuth callback URL for the person",
    ),
    (
        "POST",
        "/api/engines/{id}/mcp/{server}/reconnect",
        "reconnects an MCP server on the person's Claude session",
    ),
    (
        "GET",
        "/api/engines/{id}/reset-credits",
        "reads available Claude rate-limit reset credits for the person",
    ),
    (
        "POST",
        "/api/engines/{id}/reset-credits/redeem",
        "redeems one of the person's Claude rate-limit reset credits",
    ),
    (
        "POST",
        "/api/engines/{id}/codex-auth/start",
        "starts Codex authentication or submits a Codex API key",
    ),
    (
        "POST",
        "/api/engines/{id}/codex-auth/cancel",
        "cancels an in-flight Codex sign-in flow",
    ),
    (
        "POST",
        "/api/engines/{id}/codex-auth/logout",
        "signs out of the Codex engine account",
    ),
    (
        "POST",
        "/api/engines/{id}/codex-auth/mcp-oauth",
        "starts OAuth sign-in for a Codex MCP server",
    ),
    (
        "POST",
        "/api/engines/{id}/codex-auth/install-managed",
        "downloads and activates the pinned managed Codex runtime",
    ),
    (
        "PUT",
        "/api/settings/provider-instances/{id}/endpoint",
        "changes a provider connection's endpoint and binds its saved credentials to it",
    ),
    (
        "POST",
        "/api/settings/provider-instances/{id}/rebind",
        "binds a provider connection's saved credentials to its current endpoint",
    ),
    (
        "PUT",
        "/api/engines/{id}/behavior",
        "saves the person's Orbyn-only default model and effort for a provider connection",
    ),
    (
        "DELETE",
        "/api/engines/{id}/behavior",
        "clears the person's Orbyn-only default model and effort for a provider connection",
    ),
    (
        "PUT",
        "/api/projects/{project_id}/behavior/role-defaults/{role}",
        "saves a project role's default selection",
    ),
    (
        "DELETE",
        "/api/projects/{project_id}/behavior/role-defaults/{role}",
        "clears a project role's default selection",
    ),
    (
        "PUT",
        "/api/engines/{id}/executable",
        "points a provider connection at a chosen executable",
    ),
    (
        "DELETE",
        "/api/engines/{id}/executable",
        "returns a provider connection to Orbyn's default executable",
    ),
    (
        "PUT",
        "/api/usage/billing/org/{provider}",
        "saves an optional organization billing admin API key in the OS keychain",
    ),
    (
        "DELETE",
        "/api/usage/billing/org/{provider}",
        "disconnects organization billing and deletes its admin API key from the OS keychain",
    ),
    (
        "POST",
        "/api/harness/discover-models",
        "probes a direct harness endpoint's free model listing before saving",
    ),
    (
        "POST",
        "/api/harness/profiles",
        "creates or edits a direct harness provider profile and its destination route",
    ),
    (
        "DELETE",
        "/api/harness/profiles/{id}",
        "deletes a direct harness provider profile",
    ),
    (
        "PUT",
        "/api/harness/profiles/{id}/secret",
        "saves a write-only API key in the OS keychain bound to a direct harness provider profile's route",
    ),
    (
        "POST",
        "/api/harness/profiles/{id}/revoke",
        "revokes a direct harness provider profile credential and marks it restricted",
    ),
    (
        "POST",
        "/api/harness/profiles/{id}/test",
        "runs an explicit connection probe against a direct harness provider profile",
    ),
    (
        "PUT",
        "/api/harness/effective-model",
        "saves the person's scoped default harness provider profile and model selection",
    ),
];
