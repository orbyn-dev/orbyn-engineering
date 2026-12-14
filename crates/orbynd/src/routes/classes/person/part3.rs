pub const ROWS: &[(&str, &str, &str)] = &[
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
        "/api/shell/actions",
        "runs a native shell action as the person",
    ),
    (
        "POST",
        "/api/tasks",
        "creates a scheduled task that runs unattended",
    ),
    (
        "PUT",
        "/api/tasks/{id}",
        "edits a scheduled task that runs unattended",
    ),
    (
        "POST",
        "/api/tasks/{id}/enabled",
        "turns a scheduled task on or off",
    ),
    (
        "PATCH",
        "/api/threads/{id}",
        "can set the thread's permission_mode",
    ),
    (
        "POST",
        "/api/threads/import",
        "creates a thread from a file the person picked: untrusted content that becomes history in their project",
    ),
    (
        "POST",
        "/api/threads/{id}/transcripts",
        "attaches a file the person picked as untrusted context for the thread's next message",
    ),
    (
        "PUT",
        "/api/attachments/{id}/source",
        "sets the app name, title and window text that go into the next prompt as untrusted text, so a service-token agent cannot rewrite a Snap Shot the person has already reviewed",
    ),
    (
        "POST",
        "/api/threads/{id}/background-tasks/{task_id}/stop",
        "stops a running background task on the person's machine",
    ),
    (
        "POST",
        "/api/threads/{id}/branches",
        "creates a branch and switches the person's checkout to it",
    ),
    (
        "POST",
        "/api/threads/{id}/branches/switch",
        "moves the person's checkout to another branch",
    ),
    (
        "POST",
        "/api/threads/{id}/computer",
        "computer use on the person's machine",
    ),
    (
        "POST",
        "/api/threads/{id}/console",
        "runs a command as the person in the thread's checkout",
    ),
    (
        "POST",
        "/api/threads/{id}/terminals/{terminal}/answer",
        "types an answer into a terminal as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/diff/unstage",
        "unstages a hunk in the person's checkout index",
    ),
    (
        "POST",
        "/api/threads/{id}/files/mutate",
        "creates, renames or deletes files in the person's checkout",
    ),
    (
        "PUT",
        "/api/threads/{id}/files/content",
        "writes a file in the person's checkout",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/merge",
        "merges a pull request as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/review",
        "submits a review, which can approve, as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/scripts",
        "runs a project script as the person",
    ),
    (
        "DELETE",
        "/api/threads/{id}/terminals/{terminal}/blocks",
        "clears the person's own terminal history: the recorded blocks and their output, never the terminal",
    ),
    (
        "POST",
        "/api/threads/{id}/terminals",
        "opens a shell as the person",
    ),
    (
        "POST",
        "/api/threads/{id}/vcs/refs",
        "creates a ref in the person's repository",
    ),
    (
        "POST",
        "/api/threads/{id}/vcs/refs/switch",
        "moves the person's checkout to another ref",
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
    (
        "POST",
        "/api/issues/trackers/{tracker}/connect",
        "the person connects an issue tracker: a token goes to the keychain and a host is stored",
    ),
    (
        "POST",
        "/api/issues/trackers/{tracker}/disconnect",
        "the person disconnects an issue tracker: its token and host are removed",
    ),
    (
        "POST",
        "/api/issues/start-thread",
        "the person starts a thread from an issue, which creates and links it and queues a message",
    ),
    (
        "POST",
        "/api/threads/{id}/issue-links",
        "the person links a thread to an issue",
    ),
    (
        "POST",
        "/api/threads/{id}/issue-links/remove",
        "the person removes a thread's link to an issue",
    ),
    (
        "POST",
        "/api/issues/item/create",
        "the person creates an issue in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/comment",
        "the person writes a comment on an issue in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/react",
        "the person adds or takes back a reaction in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/update",
        "the person edits an issue's title, body, labels and assignees in their own tracker account",
    ),
    (
        "POST",
        "/api/issues/item/state",
        "the person moves an issue to another of its states in their own tracker account",
    ),
    (
        "POST",
        "/api/profiles",
        "the person saves an execution profile, which can name full access or Autopilot Full",
    ),
    (
        "PUT",
        "/api/profiles/default",
        "sets or clears the default execution profile for new threads and crews",
    ),
    (
        "PATCH",
        "/api/profiles/{id}",
        "the person changes an execution profile, which can name full access or Autopilot Full",
    ),
    (
        "DELETE",
        "/api/profiles/{id}",
        "the person deletes an execution profile",
    ),
    (
        "PUT",
        "/api/threads/{id}/profile",
        "applies a profile to a thread, which can raise its permission mode, or forgets the applied profile",
    ),
    (
        "POST",
        "/api/crew/profile/apply",
        "applies a profile to a crew, which can raise its permission mode and Autopilot mode",
    ),
    (
        "PUT",
        "/api/engines/{id}/code-mode",
        "the person turns Code Mode on or off for an engine, which changes what the engine may call",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/add-folder",
        "the person adds a folder to a project in place; nothing is copied and it starts untrusted",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/create",
        "the person creates a new repository under Orbyn's data",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/clone",
        "the person clones a repository from a remote into Orbyn's data",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/scan",
        "reads a folder or workspace file the person picked, which may be anywhere on disk",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/publish",
        "the person publishes a repository to a host",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/trust",
        "the person trusts a folder, which lets Orbyn run things in it",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/setup-git",
        "the person starts Git in a folder that has none",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/remove",
        "the person stops tracking a repository",
    ),
    (
        "POST",
        "/api/projects/{id}/repos/{repo_id}/clone/cancel",
        "the person stops a running clone",
    ),
    (
        "POST",
        "/api/library/workflows",
        "the person saves a library workflow, a command that can later run in their shell",
    ),
    (
        "PATCH",
        "/api/library/workflows/{id}",
        "the person changes a library workflow, a command that can later run in their shell",
    ),
    (
        "DELETE",
        "/api/library/workflows/{id}",
        "the person deletes a library workflow",
    ),
    (
        "POST",
        "/api/library/workflows/{id}/run",
        "starts a library workflow in the person's shell, with the values of its environment sets",
    ),
    (
        "POST",
        "/api/library/prompts",
        "the person saves a library prompt",
    ),
    (
        "PATCH",
        "/api/library/prompts/{id}",
        "the person changes a library prompt",
    ),
    (
        "DELETE",
        "/api/library/prompts/{id}",
        "the person deletes a library prompt",
    ),
    (
        "POST",
        "/api/library/env-sets",
        "the person creates an environment set",
    ),
    (
        "PATCH",
        "/api/library/env-sets/{id}",
        "the person renames an environment set or changes its key names, which deletes the keychain item of a removed key",
    ),
    (
        "DELETE",
        "/api/library/env-sets/{id}",
        "the person deletes an environment set and every keychain value in it",
    ),
    (
        "POST",
        "/api/library/env-sets/{id}/apply",
        "starts a terminal in the person's shell with the saved values of an environment set",
    ),
    (
        "PUT",
        "/api/library/env-sets/{id}/keys/{key}",
        "the person stores a secret value in the OS keychain",
    ),
    (
        "DELETE",
        "/api/library/env-sets/{id}/keys/{key}",
        "the person removes a secret value from the OS keychain",
    ),
    (
        "POST",
        "/api/library/import",
        "imports an untrusted document into the personal library",
    ),
    (
        "POST",
        "/api/projects/{id}/library/suggestions/copy",
        "the person copies an entry from a repository's committed .orbyn/ file into the device library",
    ),
    (
        "POST",
        "/api/projects/{id}/repo-threads",
        "the person starts a thread in several repositories, which creates a worktree and a branch in each",
    ),
    (
        "POST",
        "/api/threads/{id}/repos",
        "the person adds a repository to a thread, which creates a worktree and a branch in it",
    ),
    (
        "DELETE",
        "/api/threads/{id}/repos/{repo_id}",
        "the person removes a repository from a thread, which removes its worktree",
    ),
    (
        "POST",
        "/api/devices/tools/agent-device/install",
        "the person's explicit click installs the optional agent-device beside Orbyn and never on PATH (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/actions",
        "controls a local device and can expose its screen; every action is a Person write (docs/devices.md)",
    ),
    (
        "PUT",
        "/api/devices/{id}/tools",
        "changes a device's own appearance, text size, location or app permissions; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/push",
        "sends a notification payload to an iOS simulator; person-only and never reachable through the agent path (docs/devices.md)",
    ),
    (
        "POST",
        "/api/devices/{id}/start",
        "boots a local simulator from the person's click; person-only and never reachable through the agent path (docs/devices.md)",
    ),
];
