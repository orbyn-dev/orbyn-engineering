//! Threads, profiles, library, memory, code runs, tools, and security reviews `Person` route table for `routes::classes`.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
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
        "/api/code-runs/{id}/cancel",
        "the person stops a live Code Mode run and denies the approval it waits on; no engine or worker stops another's work (docs/code-mode.md)",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/step-watch",
        "the person selects a repository, pull request and optional plan step to monitor",
    ),
    (
        "DELETE",
        "/api/threads/{id}/pulls/{number}/step-watch",
        "the person stops their monitoring",
    ),
    (
        "POST",
        "/api/threads/{id}/pulls/{number}/step-watch/review",
        "the person asks to review a fresh failure before a Crew handoff",
    ),
    (
        "POST",
        "/api/threads/{id}/session-plan",
        "the person chooses which saved plan will inform future turns in this thread",
    ),
    (
        "POST",
        "/api/threads/{id}/session-plan/continue",
        "only a person may copy a saved checkpoint into a new linked Solo thread",
    ),
    (
        "POST",
        "/api/memory",
        "the person saves a new memory entry on this device",
    ),
    (
        "PATCH",
        "/api/memory/{id}",
        "the person edits a saved memory entry",
    ),
    (
        "POST",
        "/api/memory/{id}/approve",
        "the person approves a pending memory suggestion",
    ),
    (
        "DELETE",
        "/api/memory/{id}",
        "the person forgets a memory or discards a pending suggestion",
    ),
    (
        "POST",
        "/api/memory/{id}/restore",
        "the person restores a forgotten memory within its 10-second Undo window",
    ),
    (
        "POST",
        "/api/tools/inspect-artifact",
        "reads bounded header metadata from one local file selected by the person",
    ),
    (
        "POST",
        "/api/projects/{id}/security-reviews/preview",
        "builds the exact redacted preview and snapshot digest for the person's selected files before a private security review",
    ),
    (
        "GET",
        "/api/projects/{id}/security-reviews",
        "lists owner-only private security review reports for a trusted project",
    ),
    (
        "POST",
        "/api/projects/{id}/security-reviews",
        "runs an explicitly confirmed private security review over selected redacted files and stores the owner-only report",
    ),
    (
        "GET",
        "/api/projects/{id}/security-reviews/{report_id}",
        "reads one owner-only private security review report and its findings",
    ),
    (
        "DELETE",
        "/api/projects/{id}/security-reviews/{report_id}",
        "permanently deletes an owner-only private security review report and its findings from local storage",
    ),
    (
        "PATCH",
        "/api/projects/{id}/security-reviews/{report_id}/findings/{finding_id}",
        "updates the owner's local disposition on one private security review finding",
    ),
    (
        "POST",
        "/api/threads/{id}/handoff-pin",
        "pins a constraint that carries into future context handoffs",
    ),
];
