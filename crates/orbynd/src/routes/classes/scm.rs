//! Projects, repositories, pull requests, worktrees, and issues `Person` route table for `routes::classes`.

pub(super) const PERSON: &[(&str, &str, &str)] = &[
    (
        "GET",
        "/api/projects/{id}/forge-access",
        "probes the repository with the person's active forge account",
    ),
    (
        "PUT",
        "/api/projects/{id}/forge-access",
        "changes which forge handles this checkout's origin",
    ),
    (
        "PUT",
        "/api/projects/{id}/forge-identity",
        "pins or clears the forge account used for this repository",
    ),
    (
        "POST",
        "/api/projects/{id}/git/init",
        "turns the person's folder into a repository (writes .git in it)",
    ),
    (
        "POST",
        "/api/projects/{id}/issue-tracker",
        "the person chooses the tracker and scope the project's issues come from",
    ),
    (
        "POST",
        "/api/projects/{id}/publish",
        "publishes the project to the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/close",
        "closes pull requests on the forge as the person",
    ),
    (
        "PATCH",
        "/api/projects/{id}/pulls/{number}",
        "edits a pull request on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/action",
        "closes, reopens, reverts or deletes the branch of a pull request as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/comments",
        "posts a comment on the forge as the person",
    ),
    (
        "PATCH",
        "/api/projects/{id}/pulls/{number}/comments/{comment}",
        "edits the person's comment on the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/comments/{comment}/react",
        "reacts on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/labels",
        "changes a pull request's labels on the forge",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/reviewers",
        "requests or removes reviewers on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/stack",
        "merges or updates a stack of pull requests as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/threads/{thread}/resolve",
        "resolves a review thread on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/merge",
        "merges a pull request as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/checks/rerun",
        "re-runs failed jobs of a check on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/review",
        "submits a review, which can approve, as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/viewed",
        "marks a file viewed or unviewed on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/pulls/{number}/work-items",
        "links or unlinks an Azure Boards work item on the forge as the person",
    ),
    (
        "POST",
        "/api/projects/{id}/trust",
        "grants a project's own settings and scripts authority to run",
    ),
    (
        "POST",
        "/api/projects/{id}/workflows/{run}/approve",
        "approves a workflow run on the forge",
    ),
    (
        "POST",
        "/api/threads/{id}/worktree/restore",
        "recreates a missing checkout on disk at the confirmed branch tip",
    ),
    (
        "DELETE",
        "/api/projects/{id}/worktrees/{worktree}",
        "removes a worktree and every file in it",
    ),
    (
        "PUT",
        "/api/projects/{id}/worktrees/{worktree}/files/content",
        "saves an edit in the selected checkout",
    ),
    (
        "POST",
        "/api/projects/{id}/worktrees/{worktree}/files/open-outside",
        "opens or reveals a checkout file in an external editor or the system file manager",
    ),
    (
        "POST",
        "/api/projects/{id}/worktrees/{worktree}/stage",
        "changes the selected Git index",
    ),
    (
        "GET",
        "/api/projects/{id}/worktrees/{worktree}/terminals",
        "lists the person’s checkout shells",
    ),
    (
        "POST",
        "/api/projects/{id}/worktrees/{worktree}/terminals",
        "opens a shell in the selected checkout",
    ),
    (
        "PATCH",
        "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}",
        "renames a checkout shell",
    ),
    (
        "DELETE",
        "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}",
        "closes a checkout shell",
    ),
    (
        "GET",
        "/api/projects/{id}/worktrees/{worktree}/terminals/{terminal}/scrollback",
        "reads private output from a checkout shell",
    ),
    (
        "GET",
        "/ws/projects/{id}/worktrees/{worktree}/terminals/{terminal}",
        "attaches to a checkout shell and accepts keystrokes",
    ),
    (
        "POST",
        "/api/projects/{id}/worktrees/{worktree}/file-actions",
        "explorer writes to the person's files",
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
        "/api/issues/matches/dismiss",
        "the person dismisses a suggested related issue locally",
    ),
    (
        "POST",
        "/api/issues/matches/undismiss",
        "the person restores a dismissed related issue locally",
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
        "/api/projects/{id}/compat",
        "the person creates a cross-repository compatibility matrix with an explicit command",
    ),
    (
        "POST",
        "/api/projects/{id}/compat/{matrix_id}/run",
        "the person runs the compatibility verification matrix across all four revision pairs",
    ),
    (
        "POST",
        "/api/projects/{id}/compat/{matrix_id}/update",
        "the person updates pinned revisions or check command on a compatibility matrix",
    ),
    (
        "POST",
        "/api/projects/{id}/compat/{matrix_id}/cancel",
        "the person cancels a running compatibility verification matrix",
    ),
    (
        "DELETE",
        "/api/projects/{id}/compat/{matrix_id}",
        "the person deletes a cross-repository compatibility matrix",
    ),
];
