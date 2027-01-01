//! System, settings, policy, updates, workspace, and terminal `Person` route table for `routes::classes`.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/api/connected/planner",
        "grants Planner read access and reveals the bearer once",
    ),
    (
        "DELETE",
        "/api/connected/planner",
        "revokes Planner read access",
    ),
    (
        "POST",
        "/api/approvals/{id}/decide",
        "the person's yes or no on an engine's request; a worker must not approve itself (owner ruling)",
    ),
    (
        "POST",
        "/api/browser-profiles/{id}/rename",
        "the person renames their own browser profile; only the stored name changes, so a profile open in a tab can be renamed",
    ),
    (
        "PUT",
        "/api/computer/config",
        "enabling Computer Use or changing its control mode grants desktop authority",
    ),
    (
        "PUT",
        "/api/computer/grants",
        "granting or denying per-app Computer Use changes desktop authority",
    ),
    (
        "DELETE",
        "/api/computer/grants/{app_id}",
        "revoking a per-app Computer Use grant changes desktop authority",
    ),
    (
        "POST",
        "/api/computer/helper/restart",
        "restarting the privileged Computer Use helper controls a TCC-owning desktop process",
    ),
    (
        "POST",
        "/api/computer/permissions/open",
        "opening OS privacy settings panes is an interactive desktop action for the person",
    ),
    (
        "POST",
        "/api/diagnostics/storage-hygiene/prune",
        "prunes old tool-call payloads from the local database behind local_only",
    ),
    (
        "POST",
        "/api/ide/handoff",
        "hands off code or diagnostics from the desktop IDE into the person's workspace",
    ),
    (
        "POST",
        "/api/ide/mode",
        "switches between ADE and IDE surfaces and controls desktop shell dock state",
    ),
    (
        "POST",
        "/api/ide/open",
        "opens a file location and focuses the desktop IDE shell",
    ),
    (
        "POST",
        "/api/keybindings/reset",
        "the person resets one of their own keybindings to its built-in default",
    ),
    (
        "PUT",
        "/api/plugins/{id}",
        "enabling or configuring a plugin changes host capabilities",
    ),
    (
        "POST",
        "/api/policy/rules",
        "adds a rule that can auto-allow an engine's tool calls",
    ),
    (
        "DELETE",
        "/api/policy/rules/{id}",
        "removes a rule the person set; changes what is allowed or asked",
    ),
    (
        "PUT",
        "/api/preferences",
        "changes preferences that can set permission defaults",
    ),
    (
        "PUT",
        "/api/projects/{id}/preferences",
        "changes a project's preferences",
    ),
    (
        "POST",
        "/api/questions/{id}/answer",
        "the person's answer to an agent's question",
    ),
    (
        "POST",
        "/api/questions/{id}/dismiss",
        "the person's dismissal of an agent's question",
    ),
    (
        "POST",
        "/api/settings/cursor-auth/cancel",
        "cancels an in-progress Cursor browser sign-in",
    ),
    (
        "POST",
        "/api/settings/cursor-auth/login",
        "starts a per-instance Cursor browser sign-in",
    ),
    (
        "POST",
        "/api/settings/cursor-auth/logout",
        "stops Cursor runs for the instance and clears saved browser credentials",
    ),
    (
        "PUT",
        "/api/settings/engine-credentials/{engine}",
        "turns keeping an engine's API key in the keychain off or on",
    ),
    (
        "PUT",
        "/api/settings/engine-credentials/{engine}/key",
        "saves or replaces an engine's API key in the keychain",
    ),
    (
        "POST",
        "/api/settings/engine-credentials/{engine}/retry",
        "asks the keychain again for an engine's API key state",
    ),
    (
        "DELETE",
        "/api/settings/engine-credentials/{engine}/key",
        "removes an engine's API key from the keychain",
    ),
    (
        "PUT",
        "/api/settings/forge-identities",
        "creates or updates a machine-local forge identity rule",
    ),
    (
        "DELETE",
        "/api/settings/forge-identities/{id}",
        "deletes a machine-local forge identity rule",
    ),
    (
        "PUT",
        "/api/settings/provider-instances/{id}/secrets/{key}",
        "saves or replaces a provider instance secret env var in the keychain",
    ),
    (
        "DELETE",
        "/api/settings/provider-instances/{id}/secrets/{key}",
        "removes a provider instance secret env var from the keychain",
    ),
    (
        "PUT",
        "/api/settings/preferences",
        "changes scoped preferences",
    ),
    (
        "POST",
        "/api/settings/reset-app",
        "Erases all local Orbyn app data and resets the database; only the person may run a full app reset.",
    ),
    (
        "PUT",
        "/api/settings/secrets/formats/{id}",
        "turns a redaction format off or on",
    ),
    (
        "POST",
        "/api/settings/secrets/patterns",
        "adds a redaction pattern",
    ),
    (
        "GET",
        "/api/settings/secrets/patterns/{id}",
        "reads a redaction pattern's text, which can be a secret spelled out",
    ),
    (
        "DELETE",
        "/api/settings/secrets/patterns/{id}",
        "removes a redaction pattern",
    ),
    (
        "PUT",
        "/api/settings/secrets/patterns/{id}",
        "edits a redaction pattern",
    ),
    (
        "PUT",
        "/api/settings/secrets/projects/{id}",
        "lets a project's agents read values unredacted",
    ),
    (
        "PUT",
        "/api/settings/secrets/surfaces",
        "turns redaction off or on for a surface",
    ),
    (
        "POST",
        "/api/vault/items",
        "creates an encrypted local Vault secret",
    ),
    (
        "PATCH",
        "/api/vault/items/{id}",
        "updates or rotates an encrypted local Vault secret",
    ),
    (
        "DELETE",
        "/api/vault/items/{id}",
        "deletes an encrypted local Vault secret",
    ),
    (
        "POST",
        "/api/vault/items/{id}/reveal",
        "decrypts and reveals a local Vault secret's plaintext",
    ),
    (
        "POST",
        "/api/shell/actions",
        "runs a native shell action as the person",
    ),
    (
        "POST",
        "/api/updates/app/apply",
        "replaces the installed app",
    ),
    (
        "POST",
        "/api/updates/app/download",
        "consents to an app download and reserves run admission",
    ),
    (
        "POST",
        "/api/updates/apply-all",
        "installs app and engine updates",
    ),
    (
        "PUT",
        "/api/voice/config",
        "changing voice capture and hotkey settings alters local audio configuration",
    ),
    (
        "PUT",
        "/api/voice/config/chief",
        "changing Voice Agent configuration on services supporting guarded calls",
    ),
    (
        "POST",
        "/api/voice/live/audio",
        "streaming external microphone PCM16 audio into an active live talker session",
    ),
    (
        "POST",
        "/api/voice/live/interrupt",
        "interrupting active full-duplex live talker playback for barge-in",
    ),
    (
        "POST",
        "/api/voice/live/mute",
        "muting or unmuting microphone capture for an active live talker session",
    ),
    (
        "POST",
        "/api/voice/live/start",
        "starting full-duplex live talker activates local microphone and spoken conversation",
    ),
    (
        "POST",
        "/api/voice/live/start-session",
        "opening a Chief microphone session with an explicit owner",
    ),
    (
        "POST",
        "/api/voice/live/stop",
        "stopping an active full-duplex live talker session",
    ),
    (
        "POST",
        "/api/voice/live/stop-session",
        "stopping only the specified live talker session",
    ),
    (
        "POST",
        "/api/voice/live/transcript",
        "injecting externally captured user speech transcripts into an active live talker session",
    ),
    (
        "POST",
        "/api/voice/live/tts-pause",
        "tentatively pausing live talker TTS playback during adaptive barge-in detection",
    ),
    (
        "POST",
        "/api/voice/live/tts-resume",
        "resuming tentatively paused live talker TTS playback after a false-interrupt backchannel",
    ),
    (
        "POST",
        "/api/voice/models/download",
        "downloading a local voice model pack writes verified files into the user's models directory",
    ),
    (
        "POST",
        "/api/voice/refine",
        "refining dictation can send speech text to a selected provider",
    ),
    (
        "POST",
        "/api/voice/preview",
        "previewing a voice plays a spoken sample through local speakers",
    ),
    (
        "POST",
        "/api/voice/start",
        "starting streaming voice capture activates the local microphone",
    ),
    (
        "POST",
        "/api/voice/stop",
        "stopping an active streaming voice capture session",
    ),
    (
        "POST",
        "/api/voice/tts/stop",
        "stopping active voice text-to-speech playback for barge-in",
    ),
    (
        "POST",
        "/api/workspace/rollback",
        "rolls back the skills workspace",
    ),
    (
        "POST",
        "/api/workspace/setup",
        "sets up the skills workspace",
    ),
    (
        "POST",
        "/api/workspace/update",
        "updates the skills workspace the engines read",
    ),
    (
        "GET",
        "/ws/terminal/{thread_id}",
        "opens a shell as the person over the socket",
    ),
    (
        "GET",
        "/ws/terminal/{thread_id}/{terminal}",
        "attaches to a person's shell, which takes keystrokes",
    ),
];
