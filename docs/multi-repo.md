# Multi-repository projects

A project can hold more than one Git repository, and one thread can work in several of them at once, each on
its own branch. Beta: behind a flag; with the flag off every route here answers `404` and the web app hides
the repository list. Field names follow the T3 Code workspace folder schema (MIT, `9168ca73d`, names only) in
snake_case; the web side's guessed contract, `web/src/features/repos/contract.ts`, is adopted except for the
differences in the last section. The Rust types live in `orbyn-contracts` and generate the web types.

## Model

- A **project** keeps its own folder, which is its first repository (`id` equal to the project id,
  `primary: true`). More repositories are rows of the project (`project_repos`: id, project, path, trusted,
  managed, clone state). A repository belongs to one project; a folder that is already another project's
  repository is refused (`repo_exists`).
- **Trust is per repository.** An untrusted repository is listed so it can be trusted, and it can do
  nothing else: it cannot be added to a thread, started in, cloned into or published (`repo_untrusted`,
  409). Nothing runs in a folder before the person trusts that folder.
- A **multi-repository thread** gets a thread folder under app data, `threads/<thread_id>/`, with one Git
  worktree per repository inside it, `<repo name>/`, each on a new branch of its own cut from the branch the
  person chose. The engine's working directory is the thread folder, which is not a repository. The thread's
  write scope is the set of its worktrees; an approval names the worktree path as every approval does today.
  A single-repository thread is unchanged and has no thread folder.
- At most **8** repositories per thread (`max_per_thread`).
- **Git actions are per repository**: stage, commit, push, pull request, branch and the Changes list take a
  `repo_id`, default the project's primary repository, so a one-repository thread sees no change. A commit
  or push never spans repositories. See "Per-repository Git routes" below.
- Removing a repository from a project stops tracking it. Files, branches and the threads that used it stay;
  a thread that still has a worktree of it keeps working.

## Routes

`{id}` is the project id: the selected checkout's `members[0].project_id`. Reads are not Person-class. Every
write is, and goes in `ENFORCED` and `PERSON_ROUTES` (`personKey.ts`).

| Route | Person | Answers |
|---|---|---|
| `GET /api/projects/{id}/repos` | no | `ReposView`; `404` when the flag is off |
| `POST /api/projects/{id}/repos/add-folder` | **yes** | `RepoRow`. Body `{ path }`. In place; nothing is copied |
| `POST /api/projects/{id}/repos/create` | **yes** | `RepoRow`. Body `{ name }`. A new folder under `clone_directory`, then `git init` |
| `POST /api/projects/{id}/repos/clone` | **yes** | `RepoRow` with `clone.state: "cloning"`. Body `{ source }`; runs in the background |
| `POST /api/projects/{id}/repos/{repo_id}/publish` | **yes** | `RepoRow`. Body `PublishLinkedRepository` with an explicit Azure DevOps or Forgejo provider |
| `POST /api/projects/{id}/repos/{repo_id}/trust` | **yes** | `RepoRow` |
| `POST /api/projects/{id}/repos/{repo_id}/setup-git` | **yes** | `RepoRow`. `git init` in a folder that has none |
| `POST /api/projects/{id}/repos/{repo_id}/remove` | **yes** | `204` |
| `POST /api/projects/{id}/repos/{repo_id}/clone/cancel` | **yes** | `RepoRow`; stops a running clone and removes its partial folder |
| `POST /api/projects/{id}/repo-threads` | **yes** | `Thread`. Body `StartThreadInput` |
| `GET /api/threads/{id}/repos` | no | `ThreadRepo[]`; `404` when the thread is not a multi-repository thread |
| `POST /api/threads/{id}/repos` | **yes** | `ThreadRepo`. Body `{ repo_id }`; adds a trusted repository of the project |

### Per-repository Git routes

No new Git routes. The thread routes that exist take an optional `repo_id`, in the JSON body for a `POST` and
in the query for a `GET`; absent means the primary repository, so a one-repository thread is unchanged:

- `POST /api/threads/{id}/git/action` (stage, commit, push, create a branch and the rest of its actions): body
  `repo_id`. The action runs in that repository's worktree only.
- `GET /api/threads/{id}/commits` and the Changes reads: query `repo_id`; each changed file in the answer
  carries its `repo_id` and a repo-relative path.
- `POST /api/threads/{id}/pulls` (link or open a pull request), `.../pulls/{number}/merge` and `.../review`:
  `repo_id` says which repository's pull request; a thread may link one pull request per repository.

- **File reads and writes name their repository.** The web app's hunk revert, its undo and its inline line
  edit are all one read and one write of a file: `GET /api/threads/{id}/files/content?path=` and
  `PUT /api/threads/{id}/files/content` with `{ path, content, base_revision }`. There is no separate hunk-revert
  route. Both take `repo_id` (query on the read, body on the write); absent means the primary repository. The
  service resolves `path` against that repository's worktree only and refuses a path that does not belong to it
  (`400 invalid_input`: absolute, `..`, a symlink out of the worktree), so a same-named file in another repository is
  never read or written. The `revision` a read returns belongs to that repository's file, so a write with
  another repository's revision is a conflict. A `repo_id` that is not one of the thread's repositories is
  `404 not_found`; an untrusted one is `409 repo_untrusted`. The write stays Person-class.

A `repo_id` that is not one of the thread's repositories is `404 not_found`; one whose repository is no longer
trusted is `409 repo_untrusted`. These routes keep the class they have today (the Person-class ones stay
Person-class; push stays as the existing route classifies it). Removing a non-primary repository from a thread is now built (`DELETE /api/threads/{id}/repos/{repo_id}`, see "As built: pull requests and removal"), while `POST .../repos/{repo_id}/remove` above removes it from the project only.

Repository settings (default branch, setup and cleanup scripts) are not in the beta: they are the project's
settings today, applied to every repository. Per-repository settings are Planned.

## Shapes

```ts
type RepoRow = { id; name; path; is_git; trusted; branch: string | null; branches: string[]; has_remote: boolean;
                 primary: boolean;
                 clone: { state: "cloning" | "failed"; percent: number | null; message?: string | null } | null };
type ReposView = { repositories: RepoRow[]; clone_directory: string | null; max_per_thread: number };
type PublishLinkedRepository = { expected_branch: string; name?: string; private: boolean; host_url: string } & (
  | { forge: "azure"; project: string }
  | { forge: "forgejo"; owner: string }
);
type StartThreadInput = { repos: { repo_id: string; base_branch: string }[]; engine: string;
                          model: string | null; permission_mode: PermissionMode; message?: string };
type ThreadRepo = { repo_id; name; branch; base_branch?: string | null; added: number; deleted: number;
                    trusted: boolean; files?: string[] };
```

- `ThreadRepo.files`: **confirmed.** The paths of this repository's changed files, relative to the
  repository root. A change in the Changes list carries `repo_id` and a repo-relative path, so two
  repositories can each have a `README.md`. Absent when the service has not read the changes yet.
- `ThreadRepo.base_branch`: **confirmed.** The branch this repository's worktree branch was cut from: the
  repository's `StartRepoChoice.base_branch` at the start, or the branch checked out in that repository when
  it was added later. Absent only for a repository stored before the service recorded it (migration 90): the
  base is then not known and is never guessed. The Changes panel's branch-ahead check compares the selected
  repository against it, and keeps the older base when it is absent.
- `StartThreadInput.permission_mode`: **confirmed.** The thread is created in that mode, checked against the
  engine's `permission_modes`; a mode the engine does not offer is `400 permission_mode_unsupported`
  (Cursor refuses what it cannot enforce, as for a single-repository thread). `model` of `null` is the
  engine's default. `message` is the optional first message.
- `clone_directory` is under app data (`repos/`); `null` until the service has made it.
- A repository being cloned has `clone` set and `branches: []`; a failed clone stays in the list with
  `clone.state: "failed"` and a message until it is removed or the clone is retried by a new `clone`.

## Task folders, folder scan and workspace import

All three are in T3 Code at `9168ca73d` (`workspaceFolders.ts`: `TaskFolder`, `WorkspaceScanFoldersInput`,
`TASK_FOLDER_DEFAULT_REPOSITORIES_MAX`); none is "not in the beta". Same flag as the rest of this document.

### Task folder

The thread folder in "Model" is the task folder. `StartThreadInput` adds an optional `branch_name`: when given,
every repository's worktree is cut on that new branch name (each from its own `base_branch`); absent, the
service makes one name and uses it in every repository, so one thread is one branch name across repositories.
Names follow the usual branch-name checks; a name already used in any chosen repository is `409 invalid`
and nothing is created. Between 2 and `max_per_thread` (8) repositories make a task folder; one repository is
the unchanged single-repository thread.

| Route | Person | Answers |
|---|---|---|
| `GET /api/threads/{id}/task-folder` | no | `TaskFolder`; `404` when the thread has no task folder |

```ts
type TaskFolder = { root: string; branch: string; repos: ThreadRepo[]; max_per_thread: number };
```

`root` is shown as text only. Each `ThreadRepo` is also the worktree's name inside `root` (`name`, a safe
folder name), so a repository's worktree is `<root>/<name>`. The web app reads the task folder, never a
field of `Thread`. Adding a repository later is the existing `POST /api/threads/{id}/repos`: it cuts the
thread's `branch` there from that repository's default branch and answers `repo_limit` (409) past 8.

### Folder scan

`POST /api/projects/{id}/repos/scan`, **Person-class** (it reads a folder the person picked; it writes
nothing). Body `{ path }`. The path is untrusted and is checked as `add-folder` checks it (rule 4 in "Clone and
path input"): it must exist, be a directory (or a `.code-workspace` file, see below), be canonicalized, not
be inside Orbyn's data directory. Answer:

```ts
type RepoScan = { path: string; is_git: boolean; code_workspace_file: string | null;
                  folders: ScannedFolder[]; truncated: boolean };
type ScannedFolder = { name: string; path: string; is_git: boolean; source: "child" | "code_workspace";
                       in_project: boolean; refused: "outside" | "missing" | "not_directory" | null };
```

- `child`: the directories one level under `path`. A symbolic link is not followed; a name that starts with a
  dot is skipped; at most 200 entries are looked at and 64 returned, then `truncated: true`. `is_git` is a
  `.git` directory or file in it. Nothing deeper than one level is read.
- `name` is the folder's own name; `path` is canonical. Both are untrusted text.
- `in_project` is true when the folder is already a repository of any project.
- Nothing is added and nothing is trusted. The person adds a result through `add-folder`, one call each
  (Person-class), and trusts it through `trust`.

### Workspace import (`.code-workspace`)

The same route. When `path` is a `.code-workspace` file, or a folder with exactly one at its top, the service
reads that file (at most 256 KiB, JSON with comments and trailing commas; anything else is `400 invalid_input`)
and returns its `folders` as `source: "code_workspace"` entries, `code_workspace_file` naming the file. An
entry is `{ path, name? }`, at most 64; each is resolved against the file's folder and canonicalized.
A folder that resolves outside the file's own folder, or whose path has a drive prefix, is listed with
`refused: "outside"` and cannot be added by import, so a workspace file cannot point the app at an arbitrary
place (the person can still pick that folder with `add-folder`). A folder that does not exist is `refused:
"missing"`; a file, `"not_directory"`. No setting in the file other than `folders` is read; tasks, launch
settings and extensions are ignored, and nothing in it is run. Listed folders are untrusted like every added
folder: they go to `add-folder` and then wait for `trust`.

## Errors

The usual `{ code, message }`. `repo_untrusted` (409), `repo_exists` (409), `repo_limit` (409: more than
`max_per_thread`), `clone_refused` (400), `not_git` (409: an action that needs Git on a folder that has
none), `permission_mode_unsupported` (400), `not_found` (404), `invalid_input` (400). A scan that finds nothing is
an answer with an empty `folders`, not an error.

## Clone and path input

Source text, a folder path and a repository name are all untrusted. The service checks every one again,
whatever the page checked.

1. A clone source is an `https://` URL, an `ssh://` URL or an scp-style `user@host:path`. Anything else is
   `clone_refused`: a source that starts with `-` (Git reads it as an option), `ext::`, `fd::`, `file://`,
   a local path, a URL with a newline or control character, or one with a user name and password in it.
   A local folder joins a project only through `add-folder`, never through `clone`.
2. Git is run with the source after `--`, `GIT_ALLOW_PROTOCOL=https:ssh`, `GIT_TERMINAL_PROMPT=0`,
   `protocol.ext.allow=never`, `protocol.file.allow=never`, no submodule recursion and no template hooks.
   A clone has a 10 minute limit and is cancellable.
3. The destination is chosen by the service, never the caller: a folder name from the source's last path
   segment (letters, digits, `-`, `_`, `.`; no leading dot; a number appended when taken) under
   `clone_directory`, canonicalized and checked to be inside it after every symlink is resolved. A name or
   path containing `..`, a separator or a drive prefix is refused.
4. `add-folder` takes a path the person picked: it must exist, be a directory, not be inside Orbyn's data
   directory, and not be another project's repository. Paths, names, branch names and remote URLs are shown
   as text only, never as a link, command or markup.

## As built: project repositories

Behind `CoreConfig::multi_repo` (on by default; `ORBYN_MULTI_REPO=0` or `=false` opts out): with it off every route below answers `404`. Built: the repository list,
`add-folder`, `create`, `clone`, `cancel`, `trust`, `setup-git`, `remove` and the folder scan with `.code-workspace` import. The
repository threads, the thread's repository routes, the task folder and `repo_id` on the Git and file routes are built too (see the
sections below). Publishing a linked repository supports Azure DevOps and Forgejo.

- **Storage.** Table `project_repos` (migration 64): id, project, name, path (unique), trusted, is_git, managed, clone state and message.
  The project's own folder is not a row; it is the first row of the list (`primary`, `id` the project id), and `trust` and `setup-git` on it
  go to the project's own trust and Git init. `remove` on it is `400`.
- **Names.** A repository's `name` is a safe folder name (letters, digits, `-`, `_`, `.`; no leading dot; at most 64) taken from the
  folder or source, unique within the project (`-2`, `-3` appended). It is what a task folder's worktree will be called.
- **Trust.** `add-folder` and `clone` start untrusted; `create` starts trusted (Orbyn made an empty folder). `trust` is refused while a
  clone is running. `setup-git` on an untrusted folder is `409 repo_untrusted`. A folder that is any project's folder or any project's
  repository is `409 repo_exists`; one inside Orbyn's data, or the skills library, is `400`. A project holds at most 64 extra
  repositories (`409 repo_limit`).
- **Clone.** The source passes the rules in "Clone and path input" (`400 clone_refused`; the check runs before anything is stored). A clone
  runs in the background into `<data>/repos/.incoming-<id>`, then is renamed to `<data>/repos/<name>`, with `GIT_ALLOW_PROTOCOL=https:ssh`,
  `GIT_TERMINAL_PROMPT=0`, no helpers, no file protocol, no submodules, no template hooks and a 10 minute limit. The row answers
  `clone.state: "cloning"` at once and ends as no `clone` (done) or `failed` with a message of at most 300 characters; a failed clone stays
  listed until it is removed. `percent` is always `null`. `cancel` stops a running clone (`400` when none runs) and answers the row as
  failed, "Cancelled."; a clone running when the core stops is marked failed at the next start. A repository that is cloned still has to
  be trusted.
- **Scan.** As the section above, `RepoScan` and `ScannedFolder` in `orbyn-contracts`; at most 200 entries looked at, 64 returned; a
  workspace file over 256 KiB, not JSON (comments and trailing commas allowed) or without `folders` is `400`.
- **Errors added:** `repo_exists`, `repo_untrusted`, `repo_limit` (409), `clone_refused` (400), `not_git` (409; for the thread slice).

## As built: web UI

The web client for the project repository routes (`web/src/features/repos/`) uses the generated types (`RepoRow`, `ReposView`,
`RepoClone`, `RepoScan`, `ScannedFolder`) and was checked against `crates/orbynd/src/routes/scm/repos.rs`. Real against the first guess:

- **Scan source** is `"child" | "code_workspace"` on the wire (snake_case, as every generated enum). The guess and this document's first
  draft said `code-workspace`; the page dropped such entries as unknown, so a workspace import listed nothing. Fixed in the client and above.
- **Clone** is `state: "cloning" | "failed"`; `percent` is optional and always `null` or absent, so a running clone shows "Cloning" with no
  figure or bar. A cancelled clone is `failed` with the message `Cancelled.`; `cancel` answers that row (not Git, untrusted, no branches),
  and the row stays listed until `remove`.
- **Trust.** `create` starts trusted with Git; `add-folder` and `clone` start untrusted. The service refuses `setup-git` on an untrusted
  folder (`409 repo_untrusted`) and `trust` while a clone is running, so the row's state is trust first: a folder that is not trusted
  is shown as Not trusted (with Trust…) whether or not it holds Git, and only a trusted folder with no Git offers Set up Git. A cloning or
  failed row offers no Trust. The Create dialog says it starts trusted; the Add a folder and Clone dialogs say they do not.
- **Publish** requires a trusted project and trusted linked repository with its own Git checkout, a committed branch and no `origin`.
  The repository id must belong to the project and identify a linked folder. The primary project keeps its own publish route.
  The dialog sends the displayed branch as `expected_branch`. A changed branch stops publication before a remote is created.
  The person chooses Azure DevOps or Forgejo explicitly. Sending only `name` and `visibility` fails validation. A missing
  or unsupported provider cannot fall back to GitHub. The service checks the host switch, creates a repository through
  the selected CLI, pushes only the pinned commit and verifies the tracking branch before returning the updated `RepoRow`.
  If the remote was created but the push was not confirmed, inspect the host and local origin before retrying.
- **Answers and codes.** `remove` is `204` with no body. A `404` on the list is "not offered": nothing is drawn, no error is shown and
  no other call is made. Error codes pass through as `{ code, message }`: `repo_exists`, `repo_limit`, `repo_untrusted` (409),
  `clone_refused`, `invalid_input` (400), `not_found` (404), `unsupported` (422).
- `StartThreadInput`, `TaskFolder`, `ThreadRepo` and the `repo_id` request fields are the generated types; the mock (`web/mock/repos.ts`, hidden behind the preview flag)
  follows the generated shapes and the service's answers above.

Thread repositories and `repo_id` on Git and file calls, real against the first guess (`ThreadRepo`, `repo_id`; closes #1046):

- **A diff file carries no `repo_id`.** The Changes panel assumed `GET .../diff` returned every repository's files, each marked with its
  repository. The service answers ONE repository's files per read (`?repo_id=`, absent is the primary) and `FileDiff` has no repository
  field. The panel now reads once per trusted repository of `GET .../repos` and marks each file itself; a thread with no repositories
  reads once, as before. An untrusted repository reports no changes (`files: null`) and its reads are `409 repo_untrusted`, so it is not
  read; if every read fails the Changes show the error. A line comment made on one of those files names the repository the
  file came from and carries its `repo_id` when that is another repository, so it is drawn only under that repository's file
  and the message the agent receives says `<repo name>/<path>`; two repositories' files of one path keep their own comments.
  The primary repository is the thread's own checkout, which carries no `repo_id` anywhere else either, so a comment on its
  file names it without one and stays the same file as that tab's comments. An ordinary thread's comments name no repository.
- **`ThreadRepo.files` is `string[] | null`** (null for an untrusted repository); `ThreadRepo.pull_request` is now built and carried on the repository (`#2735` / "As built: pull requests and removal" below). The menu on a
  repository's group offers Commit, Push and Create pull request when no pull request is open, and switches to Review and Merge (`?repo_id=` omitted for the primary) while `ThreadRepo.pull_request` is open; the Pull requests screen (`#/pulls`), header PR chip, and Watch switch also scope by `repo_id`.
- **Where `repo_id` goes** is as built above: query on the diff, commits, branches and file reads, body on the git action, branch writes
  and file write. `api.diff`, `api.branches`, `api.createBranch` and `api.switchBranch` now take it (they had none).
- **Hunk revert, undo and line edit** send `repo_id` on the read and the write; the revision of a repository's read goes back on a write
  to that same repository. A Markdown file shown rendered read the primary checkout's file at the same path; it now reads the file of its
  own repository.
- **Errors.** `409 repo_untrusted` is not a changed file: a hunk or line write shows the service's message, not "The file has changed";
  the file conflict is `409 file_conflict` and keeps its message. A git action on an untrusted repository opens the existing trust
  prompt; a `404` says it is not one of the thread's repositories. `GET .../repos` `404` is an ordinary thread (or the flag off): nothing
  draws and nothing is said.
- **Repository choice (header Git menu and pickers).** A thread in two or more repositories shows one chip, "Repository: <name>", beside the
  header Git button, in the branch dialog and, in the Commit and Branch scopes, under the Changes header. The choice is shared by those
  places for the thread (kept in memory, the primary by default: the repository whose id is the project's, else the first). Every read
  and write they make carries its `repo_id`: `GET .../branches` and `.../commits` in the query, `POST .../git/action`, `.../branches`
  and `.../branches/switch` in the body; the primary's calls leave it out. A commit or branch comparison is one repository's, so those
  two scopes read the diff of the chosen repository only. An ordinary thread (or one in a single repository) gets no chip and no call
  changes (no extra argument at all). If the chosen repository can't answer Git questions, the Git menu stays so another can be picked,
  with its Git items off. Names from the service are drawn as one capped line of text.
- **Trust from a refused write.** `409 repo_untrusted` on a hunk revert, undo or line edit adds a "Trust repository…" button to the
  notice, which opens the same trust dialog the repository's Git menu opens (one click, one write, busy guard). Trusting clears the
  notice and re-reads; the refused write is not repeated, the person tries again. It is offered for a multi-repository thread only.
- **Editor and file tabs of a repository's file.** A file tab can name a repository: another repository's id is
  `["t", path, repo_id]`, the thread's primary repository's `["t", path, repo_id, "primary"]`, and an ordinary thread's tab is still
  `["t", path]` (byte for byte what older sessions saved; those restore as before).
  "Open" and "Open in editor" on a changed file of another repository open that tab, with the repo-relative path, instead of a notice.
  The read is `GET .../files/content?path=&repo_id=`, the write sends `repo_id` in the body with the revision of that repository's own
  read, and the editor session is keyed by repository and path, so the same path in two repositories is two files that never share
  text. The title line names the repository and the tab's tooltip reads `README.md (name)`. `409 file_conflict` keeps its Changed on
  disk banner (Keep mine, Reload); `409 repo_untrusted` on a read or a write shows the service's message and the existing trust
  dialog, keeps the text and repeats nothing; a path outside the repository (`400`) or a repository that is not the thread's (`404`) is
  said in words. A text file of that tab is drawn like the thread's own: Markdown and its siblings render, with Source and line
  comments beside Preview, and any other text is the editor; a line comment carries that repository's `repo_id` and name, so the
  chip and the message the agent receives name its file. The bar and the tab menu add that file to the message too, once the
  panel has read the repository's name: the file chip carries the same client-only `repo_id` and name, so the message names
  `<name>/<path>`, and a copy and paste of the chip reads that repository's file through the existing `repo_id` (a chip field,
  not a route one). Copy path
  is the file's absolute path, `<thread folder>/<name>/<path>` — where the task folder puts a repository's worktree — built from
  the thread's own `cwd` and the repository's name, both already served; a one-repository thread is unchanged.
  The primary repository's tab carries that identity too, with the project's own repository id: its reads, writes and failures stay
  the thread's own (no `repo_id` is sent, the editor session is keyed as before, and `file_conflict`, `repo_untrusted` and 404 are
  handled exactly as the thread's file always was), while its bar and tab menu now name the repository — the file chip carries the
  client-only name and no `repo_id`, so the message says `<name>/<path>`, Copy path is `<thread folder>/<name>/<path>`, and its line
  comments name the repository too. Changed files of the primary repository and files of the explorer's primary repository tree open
  that tab when a tab is what is wanted (a binary file's Open; Open in editor still opens the outside editor, as before); an
  ordinary thread and a thread in one repository still open `["t", path]` and are unchanged. A link in another
  repository's rendered Markdown opens that repository's tab, and an image or video it draws loads from that repository's worktree;
  an absolute path is left as written there, because the thread's task folder holds every worktree and asking it without the
  `repo_id` would read whichever same-named file the folder holds. The Changes panel's rendered Markdown still resolves against the
  thread's folder. Its
  image, PDF, video, audio, font, archive, document, binary and truncated files load from their own repository's
  worktree: the client sends `repo_id` on `GET .../files/raw`, whose bytes, `Range` answers, inline-or-attachment decision and
  `download` are that repository's file (see "As built: repo_id on Git and file calls"). The service's `previews/file` and
  `files/open` take one now too: the file-tab menu's outside editor, the binary view's Reveal/Open in editor and the viewer's Open in
  browser and Open in editor buttons send it for a foreign tab.
- **Turn totals.** The turn picker's per-turn figures were the primary repository's alone. The picker now reads
  `GET .../turn-totals` once when it opens; the service sums each completed turn over the thread's trusted repositories from
  Git's `--numstat` without patches, counting an untrusted or unreadable repository in `skipped` so the row says
  "N repo not counted" instead of counting them as zero changes; a turn with no readable repository has no figures.
  `ThreadRepo.added`, `deleted` and `files` are against `HEAD`, not per turn, so they are not used. An ordinary thread totals its
  one repository; an older service without the route (404/405) falls back to per-turn `GET .../diff?scope=turn&run=` reads, one per
  trusted repository with its `repo_id`. A run keeps a checkpoint in every trusted repository's worktree, so each repository's
  turn read answers; an untrusted repository keeps none and is not read. Observed against a real service before the summary route:
  a run in two repositories, held at an approval while a file was written into each worktree, made the turn picker's one row
  `+4 −0 · 2 files` with no repository uncounted, and each repository's turn read named that repository's own file
  (`turn-primary.txt` and `turn-second.txt`).
- **The 200-file cap.** A repository's `ThreadRepo.files` is cut at 200 by the service. A repository group whose list holds 200
  says "200 shown" quietly on its header. Observed against a real service with 206 and 199 changed files:
  `ThreadRepo.files` answered 200 and 199, and only the repository at the cap drew the note. The list draws 50 rows at a
  time and Show more files draws the rest, and the groups are built from the rows drawn, so a repository whose first
  changed file falls past the first page has no group header — and no note — until the person presses Show more files.
- **The Changes footer's Create pull request** follows the thread's chosen repository: its linked-pull read and branch-ahead check
  carry the repository's `repo_id` (left out for the primary) and the dialog acts on that repository only, so a linked pull request
  there keeps the button off. The branch-ahead check compares the selected repository against the base that repository's worktree
  was cut from (`ThreadRepo.base_branch`, migration 90), and keeps the older base (the picked base, the thread's worktree base or
  `main`) when the service has none: an ordinary thread, or a repository stored before migration 90. The offer counts the chosen
  repository's own changes: the working-tree, turn and thread lists hold every trusted repository's files, and another
  repository's change is not this one's to carry. The dialog keeps the repository it was opened for until it closes, so a
  repository read that fails while it is open cannot move the pull request to the primary or drop the note naming the repository it
  acts on. The offer also follows the chosen repository's Git availability: a primary checkout that cannot answer Git questions no
  longer hides Create pull request for another repository that can, and a chosen repository that cannot answer hides the offer. An
  ordinary thread has no choice and no call changes.
- **Publish repository.** Settings → Repositories uses the linked repository's own route for Azure DevOps and Forgejo.
  The primary publish route always acts on the project's own folder. Pull requests, Review, Merge and Watch scope by
  repository via `repo_id` (see "As built: pull requests and removal" below).
- **Verified against a live service.** The project repository screens and the thread's repository routes ran against a real
  `orbynd` with `ORBYN_MULTI_REPO=1`: `web/e2e/real/multi-repo.spec.ts`, 3 passed @ app 7734e4991 + spec 3152baf7;
  `web/e2e/real/multi-repo-repositories.spec.ts`, 7 passed @ app f2b539677 + spec f2b539677, 26 Nov 2026; and
  `web/e2e/real/multi-repo-scan.spec.ts`, 2 passed @ app 97068179d + spec 97068179d, 26 Nov 2026. The Changes grouping ran
  in `web/e2e/real/multi-repo-changes.spec.ts` (2 passed in #1592's evidence, which records no app or spec run id). The
  repository choice in the header Git menu, the branch dialog and the commit picker also ran
  (`web/e2e/real/multi-repo-git.spec.ts`, 4 passed, recorded 26 Nov 2026 in the commit that added the spec, 4d147ab08;
  that record names no app or spec revision): the reads of the chosen repository carry its `repo_id` in the query and the
  primary's carry none, the dialog's write names it in the body, a branch created there is in that repository's worktree
  alone and the Git menu's commit lands only there. The primary-worktree assertions the commit case gained afterwards
  (a1fa807ea, 27 Nov 2026: a pending file written into the primary worktree before the commit, whose `HEAD` and
  `git status --porcelain` must be unchanged after it) were not covered by that run. Run again on the current head,
  28 Nov 2026: 4 passed (48.2s) @ app ccf98d924 + spec ccf98d924, those assertions included. Every multi-repository spec ran
  again on the current head, 30 Nov 2026: 27 passed (7m18s) @ app 56806c22a + spec f66c44f7d (multi-repo 3, repositories 7,
  scan 2, git 4, changes 4 — the two tests above included — file-read 3, foreign-actions 4). That run adds the turn totals
  and the 200-file cap above, and the Changes list's Open in editor opening another repository's file tab with its
  `files/content?repo_id=` read, so that item leaves the unrun list. Per-repository push and pull requests run against a
  real `orbynd` with `ORBYN_MULTI_REPO=1` and the stand-in `gh` across `web/e2e/real/multi-repo-pulls.spec.ts` (including
  the `#2735` Pull requests screen test), `web/e2e/real/multi-repo-pr-chip.spec.ts`, and
  `web/e2e/real/multi-repo-same-number.spec.ts`.

### As built: web UI (repo threads)

The new-thread dialog, the Repos popover and the client now use the generated `StartThreadInput`, `StartRepoChoice`, `AddThreadRepo`,
`TaskFolder` and `ThreadRepo`; this replaces "Still hand-written in `contract.ts`" above. Read against `routes/repos.rs` and
`orbyn-core/src/repos/threads.rs`. Real against the first guess:

- **Paths, methods, bodies and answers matched** (`POST .../repo-threads` answers the `Thread`; `POST /api/threads/{id}/repos` `{ repo_id }`
  answers `ThreadRepo`; `GET .../task-folder`). `StartThreadInput.message` and `branch_name` are `string | null` and sent only when set.
- **One repository is `400`, not a normal start.** The dialog allowed "Start in 1 repository". The service refuses fewer than two
  (`400 invalid_input`), so Start is off below two ticked repositories, with a note that one repository uses the normal New thread. Past the
  limit (checked first) is `409 repo_limit`; the dialog also stops ticking at `max_per_thread` from the list.
- **A taken branch name is `400 invalid_input`** ("<repo> already has a branch named <name>."), not `409`. A base branch that is not a local
  branch is `400 invalid_input` too, and a repository still cloning is `400`, not `repo_untrusted`.
- **Messages are the service's own and are shown as written**, with the dialog kept open: `repo_limit`, `not_git`, `invalid_input`,
  `not_found` and `permission_mode_unsupported` (this one with a short lead-in). `409 repo_untrusted` also reads the repository list again
  and offers "Trust <name>…" (the existing trust dialog, one click one write) for each chosen repository that list now shows as not trusted.
  Trusting does not start the thread; the person presses Start again. The client check (two to eight, a branch name by
  `git check-ref-format`) only keeps the button honest; the service decides.
- **Task folder.** The Repos popover shows `root` as text with a copy button, the one branch, and "N of `max_per_thread` repositories",
  read again after an add. `404` (ordinary thread, flag off) draws nothing. A start opens the new thread (`navigate`).
- **Add a repository** uses the popover's existing "Add a repository to this thread…" menu, which lists trusted, finished, Git repositories
  of the project that are not in the thread; the service's refusal (`repo_limit`, `repo_untrusted`, `not_git`, `400` already in the thread,
  a taken branch name, no branch checked out) shows as a notice and the list stays as it was. One click, one write, busy guard.
- **The thread's repository tree.** The left bar's Files view shows a thread in two or more repositories as one checkout row under its
  project's Worktrees, labelled with the thread's branch and marked as the thread's own. The repository chip above it (the explorer's own,
  sharing the choice of the header Git menu and the Changes panel: the thread's primary until the person picks another) names the
  repository shown. Its tree is read through `GET /api/threads/{id}/files?path=&repo_id=` (no `repo_id` for the primary, so it reads as
  the service's default). A file the row lists opens as its repository's tab: the primary repository's is the thread's own tab for
  reads, writes and failures and names the repository (see "Editor and file tabs of a repository's file"), while another repository's
  tab carries its `repo_id` on the read and the write rather than being resolved against the thread's task folder. A thread in one repository, and every ordinary
  thread, keeps the explorer it had: no chip, no checkout row and no call to that route. Known limits: the route answers no change
  letters (the service cuts a folder at 5,000 entries and its answer says nothing about it, so the level is shown as complete), no
  file watcher covers the thread's worktree, so the tree reads again when the project's data changes (a finished run, for one) or the
  person presses Refresh, and on re-entering the thread; the repository list is read again with the thread's Changes (a run that ended,
  a repository added or trusted), so one added to a running thread can be picked. A file the row lists opens its tab, which draws it
  by what it holds; another repository's file is dragged into the message and added from its own row, the drag carrying that
  repository's client-only `repo_id` and name, so the mention and the file chip name `<name>/<path>` and a pasted chip reads that
  repository's file rather than the thread's own copy of the path (its Open in editor, Open in browser, Reveal and line comments
  carry the `repo_id`, and a comment on another repository's file is context for the next message, never a service write; a line
  comment made in the Changes panel names its file's repository as well, so two repositories' files of one path keep their own
  comments and the engine is told which repository the comment is about). The primary repository's file is neither dragged nor added from its row:
  that row is the thread's own checkout, whose composer chips name a checkout's path, while its tab — opened from that row or
  from a changed file — names the repository and keeps the thread's own reads, writes and failures (see "Editor and file tabs of
  a repository's file"), so its Copy path is `<thread folder>/<name>/<path>` and its line comments and chip name the repository
  too. `GET .../files/metadata` still has no web caller: no screen shows a file's metadata. No frame
  draws this row, so it reuses a worktree row (branch label, Git icon, current dot). The explorer's chip is drawn (frame
  `repo-choice-explorer`, [orbyn-designs](https://github.com/orbyn-dev/orbyn-designs) pass 448): the repository chip the header, Changes and branch dialogs draw, under the
  Threads | Files switch and above the tree, for a thread in two or more repositories only. It is the same choice as the header's
  (picking in either changes both; the primary by default), and `e2e/real/multi-repo-explorer-chip.spec.ts` runs it against a real service.
- **First message and delete.** The new-thread dialog asks for an optional First message; a trimmed non-empty one is sent as `message`
  and the service queues it as the thread's first turn. The delete confirm of one multi-repository thread says every repository's worktree
  stays on disk when it holds changes; several threads, a thread in one repository and a failed repository read keep the existing words
  (the service removes the clean worktrees; see "As built: pull requests and removal").
- **Not done.** `GET .../files/metadata` still has no web caller. `ThreadRepo.pull_request`, `repo_id` on pull request routes and on `FileDiff` and removing a repository are now in the service ("As built: pull requests and removal"); the web side draws them (below).
- **Verified against a live service.** The new-thread dialog, its `POST .../repo-threads`, the task folder read and the Repos popover
  ran against a real `orbynd` with `ORBYN_MULTI_REPO=1`: `web/e2e/real/multi-repo.spec.ts`, 3 passed @ app 7734e4991 + spec
  3152baf7 (a repository added later joins the thread); `web/e2e/real/multi-repo-repositories.spec.ts`, 7 passed @ app f2b539677
  + spec f2b539677, 26 Nov 2026 (the Repos chip's 390 px phone sheet). The repository choice in the header Git menu, the branch
  dialog and the commit picker also ran (`web/e2e/real/multi-repo-git.spec.ts`, 4 passed); the rest of the routes above are
  checked with the mock (which applies the rules they state) and request-level tests of the client.

## As built: repo_id on Git and file calls

Behind the same flag. Migration 66 adds `thread_repos` (thread, repo id, position, name, branch, worktree path), and
migration 90 adds the base branch each row's worktree was cut from; a thread with no rows is an ordinary thread and
nothing below changes for it. The rows are written by thread creation in the next slice.

- **Where `repo_id` goes.** Body: `POST /api/threads/{id}/git/action`, `POST .../branches`, `POST .../branches/switch`,
  `PUT .../files/content`, `POST .../previews/file`, `POST .../files/open` and `POST .../paths/resolve` (`GitAction`,
  `CreateBranch`, `SwitchBranch`, `WriteFile`, `OpenPreviewFile`, `OpenInEditor`, `ResolveThreadPath`). Query: `GET .../commits`,
  `GET .../diff`, `GET .../branches`, `GET .../files/content` and `GET .../files/search`. Absent is the primary
  repository (position 0). The file search is what the command palette's Go to file and Search in project read, so
  both answer the repository the explorer's chip names, and a hit opens as that repository's tab. The palette reads the
  thread's repository list before it searches, so a list still on its way cannot answer the primary while the chip names
  another; a settled, ordinary or failed read searches the primary as before. The service's `409 repo_untrusted` is shown
  in the palette with the shared trust prompt instead of an empty list.
- **One resolver.** Every thread Git and file call reads the thread through one function that, for a multi-repository thread,
  returns it with its `cwd` set to the chosen repository's worktree. So the repository is the only thing that changes: the path of a
  file is resolved inside that worktree by the usual guard (a path that leaves it, an absolute path or a link out is refused), and a
  file `revision` belongs to that repository's file. In Core the route sets the repository with `orbyn_core::in_repo(repo_id, work)`;
  work spawned from inside does not inherit it.
- **Raw bytes.** `GET .../files/raw` takes `repo_id` in the query when it is given: the bytes, the `Range`, `If-Range` and
  `If-None-Match` answers, the inline-or-attachment decision and `download` are the named repository's file, read with the same
  guard rooted at that repository's worktree. Absent is the primary, so every older client is unchanged; preview, download, zip and
  office views all read this route. Unknown, ordinary-thread and flag-off `repo_id`s are `404` as everywhere else. The web client
  sends it for another repository's media, archive, document and download (the file tab above); a text file of another repository
  stays the editor.
- **Preview and outside editor.** `POST .../previews/file` and `POST .../files/open` take `repo_id` in the body when it is given: the
  previewed file, and the file the editor opens, are the named repository's, resolved with the same guard rooted at that repository's
  worktree, so a path that leaves it is refused and the same relative path is each repository's own file. Absent keeps the older
  meaning (a path relative to the thread's own folder, which is the task folder of a multi-repository thread, as a terminal link's
  is), so every older client is unchanged. Unknown, ordinary-thread and flag-off `repo_id`s are `404` as everywhere else.
- **Navigation coordinates are one repository's too.** `POST /api/threads/{id}/paths/resolve` resolves the reference in the
  repository its `repo_id` names, the primary one when absent, so a link to a repository's file is never looked for in the task
  folder and the answer's `checkout_path` is relative to that repository's worktree. The request's `cwd` is the thread's own
  stored folder (the task folder) and so is the answer's: the thread's move is still `409 stale_owner`, and it is that folder,
  not a worktree, that a client fences against.
- **A task-folder reference names its repository in its first segment.** A thread-basis reference is written relative to the
  task folder, whose children are the repositories' worktrees: `planner/src/x.ts` is the thread's `planner` repository's
  `src/x.ts`, never the primary repository's `planner/src/x.ts`. The resolver maps the first segment to the thread repository
  whose worktree folder it is, with the platform's own case rules, and resolves the rest inside that worktree; an untrusted
  repository among them answers `409 repo_untrusted`. The answer's `repo_id` names the repository the coordinates belong to
  (absent for an ordinary thread, and for a repository that is not the thread's), so the web opens that repository's tab and
  its read and write carry the `repo_id`; a reference under no repository's folder keeps its older meaning after the
  repeated-workspace strip, which is the primary repository's worktree.
- **Refusals.** A `repo_id` on an ordinary thread, one that is not the thread's, or any `repo_id` with the flag off is `404 not_found`. A
  repository whose row in the project is untrusted is `409 repo_untrusted` for every call; a repository removed from the project keeps
  working in a thread that already has its worktree.
- **Known limit: Jujutsu status is the primary project's.** `GET /api/threads/{id}/jj` reads no `repo_id`, and sending
  one is ignored rather than refused: the answer is the thread's own checkout's status, or `null`. A Jujutsu checkout Orbyn
  reads is a `.jj` folder with no `.git` of its own, so it is not a Git repository and cannot be a repository of a
  multi-repository thread (`409 not_git`), and the thread's other repositories are Git ones with no jj state to ask for:
  the primary project is the whole answer.
- **`GET /api/threads/{id}/repos`** answers `ThreadRepo[]` (`repo_id`, `name`, `branch`, `base_branch`, `added`, `deleted`, `trusted`,
  `files` at most 200 repo-relative paths): lines and files changed against `HEAD`, read with the hardened Git. `404` for an ordinary
  thread.
- **Pull requests per repository.** See "As built: pull requests and removal" below.

## As built: repository threads and the task folder

Behind the same flag; migration 93 adds `checkpoint_repositories`, one row per repository a run was snapshotted
in, so a turn or thread diff can read in the repository it names (the run's own `checkpoints` row keeps the
first repository's ends). Built: `POST /api/projects/{id}/repo-threads`,
`GET /api/threads/{id}/task-folder`, `POST /api/threads/{id}/repos`, and `repo_id` on the file tree and metadata reads and on
navigation coordinates.

- **Start.** `StartThreadInput { repos, engine, model, permission_mode, message?, branch_name? }`, answered with the `Thread`. Two to eight
  repositories (`409 repo_limit` past 8; fewer than two is `400`, one repository uses the normal start); each `base_branch` must be a
  local branch of that repository (`400`); a repository chosen twice is `400`. Every chosen repository, the project's own folder
  included, must be trusted, finished cloning and a Git repository: `409 repo_untrusted`, `400`, `409 not_git`. All of that is
  checked before anything is created. `permission_mode` must be one the engine offers (`400 permission_mode_unsupported`).
- **Branch.** One name for every repository: `branch_name` (a valid branch name, at most 200 characters), else `orbyn/<first 8 characters
  of the thread id>`. A repository that already has the name refuses the start (`400`), so nothing is overwritten. Each stored row
  records the base its worktree was cut from (`ThreadRepo.base_branch`, migration 90), so the choice survives the start.
- **Folder.** `<data>/threads/<thread id>/`, one worktree per repository at `<folder>/<name>` made with
  `git worktree add -b <branch> -- <path> refs/heads/<base>`. The folder is not a repository. The thread's `cwd` is the folder, so the
  engine's working directory and write scope contain every worktree and approvals name the absolute worktree path as always. If any
  worktree, the thread or its rows cannot be made, the worktrees and branches made so far, the folder and the thread are removed. The
  primary repository (the project's own folder, when chosen) is position 0; `permission_mode` is applied after creation and the optional
  `message` is queued as the first turn.
- **Reads.** `GET .../task-folder` answers `TaskFolder { root, branch, repos: ThreadRepo[], max_per_thread }`, `404` for an ordinary
  thread. `GET .../files` and `.../files/metadata` take `repo_id` too, so the tree of one repository can be shown;
  `POST .../paths/resolve` takes it on the body, so a link to one repository's file resolves in that repository.
- **Adding a repository** (`POST /api/threads/{id}/repos` `{ repo_id }`, `ThreadRepo`): a trusted repository of the project that is not
  in the thread, on the thread's branch cut from that repository's current branch (`400` when none is checked out, when it already has
  the branch name or is already in the thread; `409 repo_limit` at 8, `409 repo_untrusted`). Both writes are Person-class. The row
  records that current branch as its `base_branch`, since it is the branch the worktree was cut from.
- **Not built.** Per-repository settings.

## As built: pull requests and removal

- **Links are per repository.** A pull request link is stored by (thread, repository, number) (migration 70). Every link made before it moved
  to the thread's own project, which is its primary repository (a test keeps old links alive). A repository id is the project id for the
  primary and the repository row id for the others, as everywhere else. `GET /api/projects/{id}/pulls/{number}/linked-threads` matches
  the project's own repository only, so another repository's #12 never lists a thread.
- **`repo_id` on the thread pull request routes.** `?repo_id=` on `GET` and `POST /api/threads/{id}/pulls`, `POST .../pulls/refresh`,
  `GET` and `DELETE .../pulls/{number}`, `POST .../pulls/{number}/review` and `.../merge`, and on the watches (`GET .../watches`,
  `POST`/`DELETE .../pulls/{number}/watch`). Absent means the primary repository, so every older client is unchanged. Unknown, untrusted or
  flag-off repositories are refused as for the Git routes. A watch is kept by (thread, repository, number) (migration 92), so two
  repositories can both watch a #12; every watch made before it moved to the thread's own project, which is its primary repository.
  Unlinking a link drops that repository's watch. The watch pass refreshes the open links of each repository of a thread and reads each
  watch in its own repository's worktree.
- **Viewed-file marks per repository (`#2885`).** Non-GitHub (and fallback) viewed-file marks are stored by `(project, repo_id, number, path)`
  in `pull_files_viewed` (migration 107; pre-migration marks move to the project's own repository id). `GET /api/projects/{id}/pulls/{number}/files`
  and `POST /api/projects/{id}/pulls/{number}/viewed` scope viewed marks by `?repo_id=` (omitted or the project's own id means the primary
  repository), so two non-GitHub repositories with the same pull request number keep independent viewed marks.
- **`ThreadRepo.pull_request`.** The repository's open pull request with the highest number, else the latest one it has; absent when none.
- **`FileDiff.repo_id`.** Set on a thread diff of a multi-repository thread: the repository asked for, else the primary. Absent for an
  ordinary thread.
- **Deleting a multi-repository thread** removes each worktree that holds nothing to lose: a change, an untracked file or an ignored file
  keeps it, and so does a worktree outside the thread's own folder. Branches are kept, as for a single-repository thread. The folder is
  removed when empty. What was kept is in the `repo.thread.delete` audit row.
- **`DELETE /api/threads/{id}/repos/{repo_id}`** (Person-class, `204`) removes a repository from a multi-repository thread: the same worktree
  rule (`400` with "Commit or discard its changes first" when it holds something), no run in flight, never the primary repository.
  Its pull request links go with it; the branch is kept. `404` for an unknown repository.

Web side of pull requests and removal (verified in unit tests and against live `orbynd` + `stand-in-gh` in `web/e2e/real/multi-repo-pulls.spec.ts`, `web/e2e/real/multi-repo-pr-chip.spec.ts`, and `web/e2e/real/multi-repo-same-number.spec.ts`):

- **Repository menu.** Shows the repository's own pull request from `ThreadRepo.pull_request`. While it is open the menu offers Review and Merge
  (`threadReview`, `threadMerge`, `?repo_id=` left out for the primary) in place of Create pull request; a merged or closed one is named and
  Create pull request returns. The merge here sends no `remove_agent_credits`, so credits follow the account setting.
- **Remove from thread.** A button on each non-primary row of the Repos popover, behind a confirm dialog; the service's `400` message is shown as written.
- **Diff.** The service answers one repository per read, so the Changes panel still reads once per trusted repository; `FileDiff.repo_id` is not needed to group.
- **Merge dialog.** The "Remove agent credits" switch is the person's choice for that merge and is sent as `remove_agent_credits` (the account setting when untouched).
- **Pull requests screen per repository (`#2735`).** Picking a multi-repository project on `#/pulls` reads `pullsApi.projectRepos`
  and reveals the `Repository` toolbar selector (`All repositories` plus each repository with its open count, searchable from 7
  repositories on). Each repository reads `GET /api/projects/{id}/pulls` independently (`?repo_id=` for non-primary repositories,
  omitted for the primary), so arrived rows render while slower repositories still show skeletons and failures isolate to a
  per-repository banner with `Retry`. `All repositories` labels rows with their repository name; picking one repository scopes the
  list, updates `Open`/`Drafts` counts, omits the repository name from row sublines, and shows a repository-named empty state when
  empty. `usePullDetails` keys rows by `(project_id, repo_id, number)` and sends `repo_id` in `/api/pulls/details`, `RowMergeDialog`
  wraps `MergeDialog` in `PullRepoScope`, and opening a pull request enters `PullDetail` scoped via `PullRepoScope`, showing `#<number> · <repo>`, `Repository` in the status card, and the `Merge and Review act on <repo> only; the other repositories’ pull requests in this thread are not touched.` note under Merge.
- **Header PR chip and Watch switch.** The header PR chip, its list and its Watch switch read every repository of the
  thread: the primary with no `repo_id`, and one `?repo_id=` read per other repository (up to 8). The chip counts what they answered.
  The popover is one combined list, each row named by its repository (`orbyn-planner #31`), with a watch kept per (repository, number);
  Watch and Unlink send that row's `repo_id` (none for the primary). A failed repository read names itself in one muted line with Retry,
  which reads only the failed repositories, while the other repositories' rows stay; a thread in one repository (or one whose list has
  not settled) keeps the old reads and rows, with no repository name and no `repo_id`. The mergeable detail read stays the primary
  repository's: other repositories' rows keep the label they have without it.

## Not in the beta

Per-repository settings, a thread that spans repositories of more than one project, committing across
repositories at once, and moving a thread between repositories. Each is a later row.

## Differences from the web side's guessed contract

- `RepoRow` adds `primary`.
- `create` (a new folder with `git init`) and `clone/cancel` are new calls; `startThread` is the route
  `repo-threads`, and `StartThreadInput` adds an optional `message`.
- `trust` on a repository is the only way an untrusted one becomes usable; `add-folder` does not trust.
- `threadRepos` answering `null` is a `404` from the route.
- The Changes list and Git actions gain `repo_id`.
- Linked publication uses the provider-specific `PublishLinkedRepository` shape above and returns the updated `RepoRow`. The Git actions in ONE repository (commit, push, pull request, merge, review) send the routes in "Per-repository Git routes" with `repo_id`, and removing a non-primary repository from a thread (`DELETE /api/threads/{id}/repos/{repo_id}`) plus `ThreadRepo.pull_request` are now built (see "As built: pull requests and removal"). A git pull stays unbuilt, and no call spans repositories.

## Tests

A clone source of `-x`, `ext::sh`, `file:///etc`, `fd::1`, a path, or with a newline is refused and starts no
process; a source is passed after `--`; a destination never leaves `clone_directory` through a name with
`..`, a separator or a symlink; an untrusted repository cannot be added to a thread or started in; a thread
over the limit is refused; each write route needs the person key; a failed clone is listed and removed on
`remove`; per-repository commit touches only that repository's worktree; a permission mode the engine
does not offer is refused before anything is created; a scan never follows a symlink, caps its results
and adds nothing; a workspace folder outside the file's folder is listed `refused` and not added; a
`repo_id` on a file write never resolves a path in another repository; `.../previews/file` and
`.../files/open` read the named repository's file, refuse a path outside its worktree, and are `404` for
an unknown or ordinary-thread `repo_id`; `.../files/raw` reads the named repository's bytes, refuses a
path outside its worktree, and is `404` for an unknown or ordinary-thread `repo_id`; a task folder uses
one branch name in every repository and a taken name creates nothing; a diff, commits, a commit or branch
comparison and a turn's checkpoint read the repository their `repo_id` names, the primary (the first
stored repository) when it is absent, and run Git in that repository's worktree rather than the task
folder; a run keeps a checkpoint in every trusted repository's worktree, so its turn and thread diffs read there
instead of answering `404` from the task folder, and a restore moves every trusted worktree while an ordinary
thread's restore stays in the engine's own folder. A restore is refused while another live thread works in the
thread's own folder or in any worktree it would move, not only in the task folder; one restore runs at a time, and
a worktree whose files changed after its own safety snapshot is left as it is rather than overwritten; a rewind
that restores one repository and then fails on another writes what did move and names the repository it could not
(`workspace.restore.failed`, keeping the success row `workspace.restore` as it was); navigation coordinates
resolve in the repository their `repo_id` names too, the primary when absent, so a repository's file is found in
its own worktree and the task folder is never the checkout, and a thread that moved answers `409 stale_owner`;
an unknown repository is `404` and an untrusted one is refused. A primary repository's file tab names its
repository in its chip, Copy path and line comments while its read and write send no `repo_id`, and an
ordinary thread's file tab, chip and paths are unchanged.

## Cross-repository compatibility (#6090)

Verifies two trusted Git repositories of a project (a **service** repository and a distinct **client** repository) across all four combinations of `(service_current | service_candidate) × (client_current | client_candidate)` using an explicitly authorized non-shell command.

- **Feature flags.** Requires both `CoreConfig::multi_repo` (`ORBYN_MULTI_REPO`) and `CoreConfig::repo_compatibility` (`ORBYN_REPO_COMPATIBILITY`, default on; `0` or `false` opts out). When `multi_repo` is off routes answer `404 repositories not found`; when `repo_compatibility` is off routes answer `404 repo_compatibility not found`.
- **Routes.** Reads are `Local`; mutations and runs are `Person` routes (listed in `ENFORCED`, `PERSON`, `tests/routes.json`, and `personKey.ts`):

| Route | Person | Answers |
|---|---|---|
| `GET /api/projects/{id}/compat` | no | `CompatMatrix[]` |
| `POST /api/projects/{id}/compat` | **yes** | `CompatMatrix` (resolves all 4 refs to 40-char SHAs) |
| `GET /api/projects/{id}/compat/{matrix_id}` | no | `CompatMatrix` |
| `POST /api/projects/{id}/compat/{matrix_id}/run` | **yes** | `CompatMatrix` (starts background execution of non-passing/stale cells, or all 4 when all pass) |
| `POST /api/projects/{id}/compat/{matrix_id}/update` | **yes** | `CompatMatrix` (bumps `generation`, cancels active run, selectively invalidates changed cells) |
| `POST /api/projects/{id}/compat/{matrix_id}/cancel` | **yes** | `CompatMatrix` (cancels active run and cleans disposable worktrees) |
| `DELETE /api/projects/{id}/compat/{matrix_id}` | **yes** | `204` |

- **Trust, pinning & isolation.** Both repositories must belong to the project, be distinct Git repositories (`409 not_git` otherwise), and be trusted (`409 repo_untrusted` otherwise); trust is re-verified before each cell starts, during execution and before recording the result. Losing access cancels the run. Refs starting with `-` or containing invalid syntax are rejected (`400 invalid_input`); valid refs are pinned to immutable 40-char SHAs via `git rev-parse --verify <ref>^{commit}`. Each cell runs in two detached disposable worktrees under `<data_dir>/compat/<matrix_id>/<pair>/{service,client}` guarded by an RAII `Drop` cleanup guard (`git worktree remove --force` for those exact paths only, then staging directory removal), leaving original checkouts untouched.
- **Execution & redaction.** Commands (`command[0]` + `command[1..]`, `timeout_secs` in `1..=600`, no NUL/control characters, never shell-interpolated and never derived from issue text or candidate repos) spawn directly via `orbyn_host::child_env::for_tool` + `ManagedChild` with `ORBYN_COMPAT_SERVICE_DIR`, `ORBYN_COMPAT_CLIENT_DIR`, `ORBYN_COMPAT_SERVICE_SHA`, `ORBYN_COMPAT_CLIENT_SHA`, and `ORBYN_COMPAT_PAIR`. The tool resolves before changing directories. Exit 0 passes, exit 1 reports a contract mismatch, and other exits or a signal are execution errors. Stdout/stderr are redacted via `orbyn_redaction::redact` and capped at 16 KiB.
- **Selective invalidation & late-result rejection.** Updating a matrix increments `generation` and cancels any active run. Changing a single revision marks only the 2 cells using that revision `stale: true, outcome: "unknown"` and preserves the other 2 cells; changing the check spec or environment fingerprint invalidates all 4 cells. Run admission and result settlement re-resolve refs and compare the platform, executable and absolute-file argument paths, sizes and modification times. A change refreshes the pins and requires a new Run request. This fingerprint does not attest to transitive dependencies or file content. Before persisting any cell result, SQLite requires a running cell and verifies `(generation, service_sha, client_sha, check_fingerprint, environment_fingerprint)` still match and discards late results.
- **Rollout/rollback planner & recovery.** Only non-stale `pass` cells count as verified. Both endpoints must pass. A declared stateful change leaves rollback unknown pending separate recovery evidence. Rollout (`CurrentCurrent -> CandidateCandidate`) and rollback (`CandidateCandidate -> CurrentCurrent`) orders (`client_first`, `service_first`, `either_order`, `blocked`, `unknown`) are evaluated separately, and `stateful_caveat` always warns that passing checks verify code interfaces only and cannot prove stateful/schema data rollback is safe. On service startup, `compat_recover()` marks any `running` cell rows as `cancelled` (`"Interrupted by service restart"`, never `pass`) and removes only known matrix pair directories. Only trusted repositories are used to remove the matching Git registrations. Unrelated worktrees and directories are preserved.
