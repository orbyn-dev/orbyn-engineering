# Source control

Source control on a thread's checkout, always through the person's own installed tools and login.

| Module | Owns |
| --- | --- |
| `scm` | Source control actions on a thread's checkout: git actions and branches (`mod.rs`), threadless branch changes and PR actions (`branch`), pull request reads and linking (`pulls`), comments, reviews and merges (`review`), stacks and checkouts (`stack`), pull request watching (`watch`), forge status and publishing (`forges`), the kept answers pull request and forge reads come from (`read_cache`) |
| `scm::list_key` | Cache keys shared by pull readers and Planner |
| `scm::planner` | The Planner progress view of live threads and cached pull request lists, including background reads and retained rows (`refresh`) |
| `scm::writing` | Diff-derived text for a confirmed Git action: the writing request (`mod.rs`), the bounded checkout reads (`candidate`) and the writing style (`style`) |
| `hunk_staging` | Determines which hunks of a working diff are already staged in the index |
| `branch_names` | The branch name a new worktree starts on: static and semantic naming are deterministic and bounded to a valid ref unique against the project's branches; custom naming reads the name an engine writes from the stored instructions, else the purpose |
| `git` | Git through the installed CLI, worktrees in the sibling `<repo>-wt` root |
| `jj` | Non-colocated Jujutsu checkouts, read through the installed `jj` |
| `forge` | GitHub, GitLab, Azure DevOps and Forgejo through the installed CLIs. `Forge` and the public functions (`mod.rs`), one CLI call (`process`), answer parsing (`parse`, `github`, `gitlab`), list details (`details`), reads (`pulls`), comments and reviews (`review`), edits and merges (`merge`), creating and publishing (`create`, `publish`), Azure and Forgejo operations (`azure`, `forgejo`, `lifecycle`), repository access and local custom Forgejo mappings (`access`), sign-in status and the starred-repository read (`status`), uncached commit-bound Crew queue receipts (`crew`), and pinned same-repository Crew advisory comments (`crew_review`) |
| `repository` | Which registered checkouts the app already has name one repository: the lookup by `owner/name` over local Git identity, with no forge call |
| `forge::cache` | Short-lived memory of GitHub pull request details |
| `pull_guides` | An agent's reading order for one pull request |

Each folder's `mod.rs` is its front door: the old paths such as `source_control::forge::list_pulls` still resolve through its re-exports. Larger folders keep their tests in a `tests.rs` beside `mod.rs` (`forge` also has `revision_tests.rs`); small modules such as `forge::cache`, `scm::writing::style`, `branch_names`, `git`, `jj` and `pull_guides` keep theirs inline.

The crate's [group table](../../README.md#groups) lists every group.

## Azure DevOps and Forgejo

- `forge/status.rs` reports the selected Azure CLI account and checks for the
  `azure-devops` extension. Organization-specific DevOps credentials can differ.
  `forge/azure/transport.rs` binds calls to the origin's organization, project
  and repository. Repository viewer identity may be unknown.
- `gt` 2 or later provides the Forgejo API path. Active accounts appear as
  `user @ https://host/path`. A credential must be available for that instance.
  Legacy `tea` provides basic PR operations only. Use the detail's capabilities
  for action availability.
- `scm/forges.rs` checks publication access. `forge/publish.rs` verifies the
  destination and pushes a pinned commit to a new repository. Azure uses an
  existing project's visibility. Forgejo creates a repository under the
  verified personal account with the requested visibility.
- `forge/crew/goals.rs` handles Azure draft goals and existing Forgejo PR
  verification. Queue receipts and advisory comments have separate eligibility
  checks.
