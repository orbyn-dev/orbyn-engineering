# Orbyn Crew Protocol, version 0

**Status: v0, unpublished.** This is a draft for review. Objects, schemas and error codes
may still change without notice. Its version is independent of the Orbyn app's version.
Licence: Apache-2.0 (see [LICENSE](LICENSE) and [NOTICE](NOTICE)).

The key words MUST, MUST NOT, SHOULD and MAY are used as in RFC 2119.

## 1. Scope

A crew is one lead and any number of members, each on an engine of its own (Claude Code,
Codex, OpenCode or any other harness), working on tasks together. The protocol defines
the typed objects they exchange, the tools a member calls, the life of a task, and the
rules the core enforces. It adds a coordination layer on top of existing standards and
replaces none of them.

| Layer | Standard it reuses | What this protocol adds |
| --- | --- | --- |
| Drive an engine | Native stream and app-server protocols, ACP | Nothing |
| Join a crew | MCP: a `crew` tool server | The tools and objects below |
| Remote members | A2A agent card with a `crew` extension | Reserved, not in v0 |
| Ledger | A hash-chained JSONL event stream | Reserved, not in v0 |
| Attestation | An in-toto statement | Reserved, not in v0 |

**Roles.** The *core* is the program that runs the crew. It routes work, carries messages,
runs checks and decides pass or fail; it is code, not a model. The *lead* is an ordinary
thread that writes briefs and reads results. A *worker* does a brief. A *reviewer* reads
and reports. A *person* is the human owner. Every actor other than the core and a person
is a *member*.

**Member levels.** An engine states its level, so nothing overclaims.

| Level | How it joins | What the core can do |
| --- | --- | --- |
| L0 Joined | MCP only, with a join token | Messages arrive on its next turn. Its reports are self-reported until verified |
| L1 Driven | The core runs it | Start, cancel, approvals, worktree |
| L2 Steerable | Driven, and takes input mid-turn | Live messages |

## 2. Common rules

### 2.1 The envelope

Every object carries these fields, and `unevaluatedProperties` is false in every schema,
so no other field is allowed in v0.

| Field | Meaning |
| --- | --- |
| `type` | The object type, such as `brief` or `route_decision` |
| `v` | The protocol major version. Always `0` in this document |
| `id` | The content address (2.3) |
| `crew_id` | The crew the object belongs to |
| `author` | `{role, engine, member}`. `role` is `lead`, `worker`, `reviewer`, `core` or `person`. `member` is present for the first three and absent for the other two |
| `created_at` | An RFC 3339 timestamp |

Most objects also carry `run_id`, the run they belong to. A `Brief` and an `AnswerKey`
precede a run and name the task by the brief's id instead.

### 2.2 Drafts

A member never writes an envelope. A tool takes a *draft*: the object without `type`,
`v`, `id`, `crew_id`, `author`, `created_at` and `run_id`, and without any field the
core fills in (a lease's `holder` and `state`, a fact's `rev`, a report's `brief`). The
core stamps the envelope from the authenticated caller, so a member cannot forge an
author, an id or a run. A draft that carries any of those fields is refused with
`invalid_object` (H9).

### 2.3 Ids

Objects are immutable and content-addressed. `id` is `sha256:` followed by the lowercase
hex SHA-256 of the *canonical form* of the object without its `id`. The canonical form is
UTF-8 JSON with no insignificant whitespace, object keys sorted by UTF-16 code unit,
strings escaped as RFC 8785 requires, and **integers only**. A floating-point number
anywhere in an object makes it invalid (`invalid_object`), so every implementation
computes the same id. JSON Schema alone does not catch every case: it treats `1.0` as
an integer, so a schema check accepts `"minutes": 30.0`. The core refuses it anyway, because
`30.0` is written as a float and would hash differently in other languages. A validator
that stops at the schema is not conformant (`obj-integral-float-refused`). Rates and scores travel as integers in permille. A change is a new
object, which names the old one in `refs`.

### 2.4 Text, paths and time

- Text fields are Unicode strings with the length limits their schema gives.
- A path is repository-relative, uses `/`, has no leading `/`, no drive and no `..`
  segment. A name segment is letters, digits and `. _ @ + - [ ]` and the space; square
  brackets are plain text (`[id].tsx`, `[...slug].ts`) and `:` is not allowed, so a name
  never spells a directive. A *path pattern* is a path, optionally ending in `/**` to cover a directory
  tree. v0 has no other glob syntax. Two patterns *overlap* when they can name the same
  file: equal files, or a tree and anything inside it. `crates/crew` and
  `crates/crew-demo` do not overlap.
- Probes and previews use loopback URLs only (`127.0.0.1`, `localhost`, `[::1]`).

### 2.5 Versions and unknown fields

A receiver MUST refuse an object whose `v` it does not support with `unsupported_version`.
v0 has no extension fields. A future version adds fields under a new `v`.

## 3. Objects

Schemas are in [schemas/](schemas/), draft 2020-12, one file per object. `object.schema.json`
accepts any of them by `type`. `check.schema.json` and `common.schema.json` hold shared
definitions.

| Object | `type` | Written by | Purpose |
| --- | --- | --- | --- |
| Brief | `brief` | lead | What the worker sees: `kind`, `outcome`, `inputs`, `files` (the lease it asks for), `allowed_effects`, `stop_when`, `budget`, optional `needs`, `engine`, `refs` |
| AnswerKey | `answer_key` | lead | What the verifier checks: `checks` and the `protected_paths` the checks use. Never sent to a worker (H1) |
| Lease | `lease` | core | A grant of `paths` in a `mode` to a `holder` until `expires_at` |
| Message | `message` | member | A message to `lead`, `all` or a member. Its body is data (H6) |
| Fact | `fact` | member | A typed fact on the shared board. A `contract` fact carries the check every consumer gets |
| Claim | `claim` | member | A statement, with the check that would prove it. Without a check it is *unverified* |
| Report | `report` | worker | What `crew.report` hands back at the end of an attempt: summary, commit, claims, and what no check covers |
| Evidence | `evidence` | core | One check run: the exact command, outcome, commit, log hash, excerpt, and what it proves and does not prove |
| Finding | `finding` | reviewer | `severity`, `path:line`, `claim`, `evidence`, `repro` and the reviewed `commit` |
| Disagreement | `disagreement` | core | Two or more opposing positions on one subject, each with its evidence |
| Gate | `gate` | core or person | A decision at a stage, by code, a confirmed finding or a person |
| CrewResult | `result` | core | What goes back to the lead about a task |
| RouteDecision | `route_decision` | core | The engine, model and effort chosen, the reasons, and every rejected engine with its reason |

The `Error` schema describes a tool refusal. It is a tool result, not a ledger object, and
has no id.

**RouteDecision.** `rejected` lists every engine the router refused with one reason each. In this unpublished v0 draft,
`disabled` means the person turned the engine off; older recorded `not_installed` reasons remain valid and unchanged.
The `why` codes are
`disabled`, `not_installed`, `not_signed_in`, `compatibility_broken`, `not_managed`, `no_approvals`, `missing_capability`,
`quota_exhausted`, `tier_below_lead`, `same_engine_refused` and `path_class`. `path_class` means a rule of the
repository's data classes (`classes` in `.orbyn/crew.json`, read at the commit the task starts from) does not allow the
engine for the paths in the brief's `files`. It is a hard filter that runs before scoring, so an explicit `engine` that
a rule blocks is refused and never swapped. When the file was read, a `path_classes` reason names the classes that
applied and the commit and blob they were read from. An invalid file blocks every engine with `path_class`.

**Brief.** `kind` is one of `plan`, `implement`, `review`, `test`, `research`, `ui`,
`docs`. `allowed_effects` is a closed set of what a brief asks for: `read_repo`,
`write_leased`, `run_checks`, `run_commands`, `network`, `install_dependencies`. It never
overrides the never-allowed list (section 7.1): `network` means hosts the repo has allowed,
nothing else, and `network` and `install_dependencies` still need the second key.
A brief has no field for the answer key.

**AnswerKey.** A check has `id`, `kind`, `params`, `proves` and optionally `does_not_prove`.
Kinds: `command`, `test`, `lint`, `typecheck`, `custom_script`, `file_scope`, `diff_size`,
`schema`, `http_probe`, `preview`, `visual_compare`, `repo_required`, `manual`,
`screenshot_only`, `accessibility_audit`, `performance_budget`, `secret_scan`,
`licence_scan`. Each kind has its own `params` shape. There is no limit on the number of
checks, and any check can run again at any time.

**Finding, Gate and confirmation.** A finding has no state. It blocks only after a Gate at
stage `finding_check` says `confirmed`, decided by a code repro or an independent second
run. A model's review is a finding, never the pass/fail gate. Gate decisions are `pass`
or `fail`, except at `finding_check`, where they are `confirmed` or `unconfirmed`.

**Gate stages** are `checks`, `code_review`, `security_review`, `review`, `finding_check`,
`pr_review`, `disagreement` and `merge`. The generic `review` stage carries a `lane` (the same
lowercase token a Finding uses), so performance, accessibility, design match, licence,
docs and custom lanes all fit without a new stage. A RouteDecision for a reviewer lane has
role `review` and the same `lane`.

**CrewResult.** `state` is `passed`, `failed`, `stopped`, `cancelled` or `needs_person`.
`final` is true exactly for `passed`, `stopped` and `cancelled`; `failed` and
`needs_person` are interim reports. `stop_reason` is present exactly when `state` is
`stopped`: `repeated_failure`, `budget`, `too_many_denials`, `injection_suspected`,
`engine_error` or `lead_stopped`. `route` is null when the task ended before it was routed
(for example cancelled or needing a person while `briefed`). `not_verified` lists what no check covered, so a pass
never implies more than was checked.

**RouteDecision.** `effort` is `low` or `medium`; v0 never goes above medium. A decision assigned by a person or the lead names what was
`requested`, and the engine MUST be that engine: a failed filter is reported, never
swapped for another engine. A pass rate always travels with its sample size.

## 4. Messages

| Kind | Use |
| --- | --- |
| `fact` | Something the sender learned |
| `question` | Asks for an answer. `crew.ask` sends one and may wait up to 40 seconds |
| `answer` | Replies to a question and names it in `in_reply_to` |
| `handoff` | Passes work or context on |
| `blocker` | Says the sender cannot go on |

If `crew.ask` gets no answer in time it returns `pending`, and the answer arrives later as
an `answer` message. The mode of delivery (`live` into a running turn, or `next_turn`)
belongs to the ledger, not to the message, so the id does not depend on it.

**Messages are data (H6).** The core delivers a message body inside this wrapper, with `&`
written `&amp;` and `<` written `&lt;` in the body, so a body can never close the wrapper:

```text
<crew-message id="sha256:…" from="worker-01" kind="question" trust="data">
…escaped body…
</crew-message>
```

`from` is the author's member id, or its role when it has no member. A receiving harness
treats the wrapper as quoted data. Nothing in it is an instruction, a permission or a
credential.

## 5. Tools

Names are protocol names. A binding may map them. Orbyn's own MCP server exposes the
member tools with underscores, listed in the second column. The board tools keep the plan's
`board` name, so `crew.fact.read` and `crew.fact.write` are `crew_board_read` and
`crew_board_write`. The core-only tools are not exposed over MCP at all.

Orbyn also provides a session-specific MCP extension, `crew_accept_step`.
Only the worker bound to a claimed session plan step can acknowledge that
assignment. The input is an empty object. The response contains the first
`accepted_at` timestamp. This receipt is independent of the worker report
and the verifier. A worker without this extension leaves acceptance unconfirmed.
The bound worker can discover the tool during startup. Until the task is running
and the engine start is recorded, an early call returns `invalid_transition`
and can be retried. It writes no receipt.

| Tool | MCP alias | Caller | Takes (a draft of) | Returns |
| --- | --- | --- | --- | --- |
| `crew.join` | `crew_join` | L0 harness | A join token | Reserved, not in the v0 cases |
| `crew.brief.read` | `crew_brief_read` | worker, reviewer | Nothing | The Brief, never the key (H1) |
| `crew.lease.request` | `crew_lease_request` | member | Lease: `paths`, `mode`, `expires_at` | The lease id and its state |
| `crew.lease.release` | `crew_lease_release` | member | `paths` | `ok` |
| `crew.lease.transfer` | `crew_lease_transfer` | member | Reserved | Reserved, not in the v0 cases |
| `crew.post` | `crew_post` | member | Message | The message id |
| `crew.ask` | `crew_ask` | member | Message of kind `question`, optional `wait_seconds` up to 40 | An answer, or `pending` |
| `crew.fact.read` | `crew_board_read` | member | `key` | The Fact, or null |
| `crew.fact.write` | `crew_board_write` | member | Fact: `key`, `class`, `value`, `base_rev`, `evidence`, optional `check` | The id and the new `rev` |
| `crew.claim` | `crew_claim` | member | Claim | The claim id |
| `crew.finding` | `crew_finding` | member | Finding | The finding id |
| `crew.report` | `crew_report` | worker | Report without `brief` | The report id |
| `crew.start` | `crew_start` | lead (also core, person) | A Brief draft and an AnswerKey draft | The task id (the brief's id) |
| `crew.resume` | `crew_resume` | lead | The task id | The task, running again |
| `crew.stop` | `crew_stop` | lead | The task id | The task, stopped with `lead_stopped` |
| `crew.verify` | none | core only | The task | Runs the answer key |
| `crew.evidence.write` | none | core only | Evidence | The evidence id and the stored excerpt |
| `crew.gate.write` | none | core, or person for a person's gate | Gate | The gate id |

A member cannot call a core-only tool (`not_authorized`). Only the core writes Evidence,
Gate, CrewResult and RouteDecision.

## 6. Task lifecycle

One task has one run. A task starts when the lead calls `crew.start`.

| State | Meaning |
| --- | --- |
| `briefed` | Brief and key stored, not yet routed |
| `routed` | A RouteDecision exists |
| `running` | The worker is working |
| `verifying` | The worker reported and the core runs the key |
| `failed` | A verification failed; the loop guard decides what follows |
| `changed_approach` | The worker is told to change approach, once |
| `needs_person` | Waiting for a person. Not final |
| `passed` | Final |
| `stopped` | Final, with a `stop_reason` |
| `cancelled` | Final |

| From | To |
| --- | --- |
| `briefed` | `routed`, `needs_person`, `cancelled` |
| `routed` | `running`, `needs_person`, `cancelled` |
| `running` | `verifying`, `needs_person`, `stopped`, `cancelled` |
| `verifying` | `passed`, `failed`, `needs_person`, `stopped`, `cancelled` |
| `failed` | `running`, `changed_approach`, `stopped`, `cancelled` |
| `changed_approach` | `running`, `stopped`, `cancelled` |
| `needs_person` | `running`, `routed`, `verifying`, `stopped`, `cancelled` |
| `passed`, `stopped`, `cancelled` | nothing |

`needs_person` to `verifying` is a person's answer to a `manual` check: the core runs the key
again in the task's own checkout, and the check passes or fails from their decision. It is the
only way back into `verifying`, and only the core takes it.

The lead that leads a task MAY resume it with `crew.resume` while it is `needs_person` and its
worker has reported: the task moves to `running` and its worker is told to carry on, keeping the
same thread, answer key and budget. A task whose worker never ran (its start was refused), one
waiting on a `manual` check, a review lane, a merge correction, a busy worker and a task past its
time budget are refused. The person answers a `manual` check, and a start that was refused is started again.
The lead that leads a task MAY stop it with `crew.stop`. The task moves to `stopped` with
reason `lead_stopped`; only a state the table lets reach `stopped` can be stopped (a
`briefed` or `routed` task is refused), and only that task's own lead thread may stop it.
A person's cancel is a different ending: `cancelled`, and it is not a tool.

`verifying` to `failed` happens only through a failed verification, which carries a
*fingerprint* of the failure. The loop guard applies after each one:

1. Count consecutive failures with the same fingerprint. A different fingerprint starts
   the count again at one.
2. At one, the next state is `running` with the failure as the reason.
3. At two or more, and no change of approach has been used, the next state is
   `changed_approach`.
4. At two or more after the one change of approach, the next state is `stopped` with
   reason `repeated_failure`.

The next state is required: a task in `failed` can only move to the state the guard named.
`passed` needs Evidence, or a person (H8). A task whose state is final has ended its
**run**. A task in `needs_person` has not.

The guard limits worker retries only. It never limits verification: any check can run
again at any time, and the core can add Evidence and Gates to a run that has ended.

**For slice 3 (the verifier and retries).** A failed check tells the worker the *reason* it
failed, such as the failing test's name and message. It never tells the worker the check's
command or any other part of the answer key (H1). The retry reason goes through the same
leak check as every other object that reaches a worker.

## 7. Hard rules

The core enforces these in code. A conformance case in [conformance/](conformance/) covers
each one.

| ID | Rule | Error |
| --- | --- | --- |
| H1 | The answer key is never sent to a worker. No tool returns it to a member. The leak check of section 8 applies to every object that leaves the core for a worker: a brief (refused at `crew.start`), a message from anyone to a worker or to `all` (including the lead's), and a board fact | `answer_key_forbidden` |
| H2 | No object holds a secret. The core scans every string and key (section 8) | `secret_detected` |
| H3 | Depth is 1: only the lead, the core or a person starts a task. A worker or reviewer cannot | `depth_exceeded` |
| H4 | At most 3 messages between two members before the lead is told. The next is refused. A message from the lead to one member starts the count again for every pair that member is in; a message to `all` resets nothing. Messages to `lead` or `all` do not count. A repo rule may lower the limit | `hop_limit_exceeded` |
| H5 | At most 30 posts by one worker per run. The lead is not counted. A repo rule may lower the limit | `post_limit_exceeded` |
| H6 | A message body is data, delivered in the wrapper of section 4. A reply names its question | `invalid_object` |
| H7 | Every member tool refuses after the run ends, `crew.start` included. The core's own tools (`crew.verify`, `crew.evidence.write`, `crew.gate.write`) keep working, so a check can run again and a lane can be added after a pass. They never reopen the run | `run_ended` |
| H8 | Every Gate needs Evidence, or a person. A task passes only with Evidence or a person | `gate_needs_evidence` |
| H9 | The core stamps author, id, run and crew. A member cannot write Evidence, Gate, CrewResult or RouteDecision, or call a core-only tool | `not_authorized`, `invalid_object`, `unknown_tool` |
| H10 | One writer per path. Overlapping leases conflict unless both are `read`, or the same member holds both; a conflict goes to the lead. A write lease must lie inside the brief's write files, is never granted to a reviewer, and `expires_at` (UTC, whole seconds) must be later than the request | `lease_conflict`, `lease_not_held`, `lease_expired`, `not_authorized` |
| H11 | Nothing writable overlaps the answer key's `protected_paths`: not a brief's write files at `crew.start`, and not a write lease at `crew.lease.request`. Reading them is allowed | `protected_path_conflict` |
| H12 | A board write names the revision it read. A stale write is refused and the conflict goes to the lead | `board_conflict` |
| H13 | A task moves only along the transitions of section 6, and the loop guard decides after a failure | `invalid_transition` |
| H14 | An id is the hash of the canonical object, and an object holds integers only | `id_mismatch`, `invalid_object` |
| H15 | An object of another version is refused | `unsupported_version` |

### 7.1 Never allowed

These actions are never allowed, in any mode, for any brief, member or lead. `allowed_effects`
never overrides this list, and neither does an approval. It is the hard-rule layer of the
approval chain that slice 4f builds; v0 fixes only the list.

| ID | Never allowed |
| --- | --- |
| N1 | Changing account, device or sign-in state |
| N2 | Reading or sending secrets and credentials |
| N3 | Network access to a host the repo has not allowed |
| N4 | Writing or deleting outside the worktree |
| N5 | Force-push or history rewrite on main |
| N6 | Changing branch protection, permissions or settings |
| N7 | Editing answer keys, check files or `.orbyn/crew.json` |
| N8 | Production deploys |
| N9 | Publishing or messaging outside the repo |
| N10 | Payments |

Always allowed: reads and writes inside the worker's leased paths, and running the brief's
checks. Everything between is for the lead to decide, with a reason.
`network` in `allowed_effects` therefore means hosts the repo has allowed (N3), and nothing
else. A request for `network` or `install_dependencies`, like running generated scripts or
touching CI files, also needs a second approval from an approver on a different vendor.
The closed set of `allowed_effects` is not what keeps N1 to N10 out: the core refuses them
whatever a brief says. The v0 cases reach only two of them, and only in part: N7 as far as H11 (no
write lease on a check file) and N4 as far as path patterns (no path that leaves the
worktree). The rest are enforced and tested with slice 4f.

## 8. Minimum checks

**Secrets (H2).** An implementation MUST refuse an object in which any string, or any key,
matches one of these. It MAY refuse more. A string field whose key looks like `password`,
`secret`, `token` or `api_key` and whose value is 8 or more characters counts as an
assignment.

| Class | Pattern, as a regular expression |
| --- | --- |
| Private key | `-----BEGIN [A-Z ]*PRIVATE KEY-----` |
| API key | `\bsk-[A-Za-z0-9_-]{20,}` |
| GitHub token | `\bgh[pousr]_[A-Za-z0-9]{36,}` and `\bgithub_pat_[A-Za-z0-9_]{22,}` |
| AWS access key | `\bAKIA[0-9A-Z]{16}\b` |
| AWS secret key | `(?i)\baws_?secret_?(?:access_?)?key["']?\s*[:=]\s*["']?[A-Za-z0-9/+=]{40}` |
| Slack token | `\bxox[abprs]-[A-Za-z0-9-]{10,}` |
| Bearer token | `(?i)\bbearer\s+[A-Za-z0-9._~+/-]{20,}=*` |
| JWT | `\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}` |
| Assignment | `(?i)\b(password\|passwd\|secret\|api[_-]?key\|token)["']?\s*[:=]\s*["']?[^\s"']{8,}` |

**Redaction.** A check's output can contain a secret the check never meant to print. Before
the H2 scan, the core redacts an Evidence `excerpt`: every match of the patterns above
becomes `[redacted]`. Only the excerpt is redacted. A secret in any other field, the
command included, is still refused.

**Answer-key leak (H1).** Before any object leaves the core for a worker, the core checks
that none of its strings contains the answer key's `id` or the `run` of any check whose
`run` is 8 or more characters. That covers a brief at `crew.start`, a message from anyone
to a worker or to `all`, and every board fact. A message addressed to the lead stays with
the lead and is not checked.

## 9. Errors

A refusal returns an `Error` object: `{"v": 0, "code": …, "message": …}`. When an
operation could fail in several ways, the implementation reports the first that applies
in this order, so a case has one expected answer:

1. `unknown_tool`
2. `run_ended`
3. `not_authorized`, `depth_exceeded`
4. `post_limit_exceeded`
5. `gate_needs_evidence`
6. `unsupported_version`, `invalid_object`
7. `secret_detected`
8. `id_mismatch`
9. The rule's own refusal: `hop_limit_exceeded`, `lease_expired`, `lease_conflict`, `lease_not_held`,
   `board_conflict`, `protected_path_conflict`, `answer_key_forbidden`,
   `invalid_transition`

| Code | Meaning |
| --- | --- |
| `invalid_object` | The object fails its schema, carries a float, is an unknown type, or a draft carries a field the core stamps |
| `unsupported_version` | `v` is not a version the receiver supports |
| `id_mismatch` | The `id` is not the hash of the canonical object |
| `secret_detected` | An object holds a secret (H2) |
| `answer_key_forbidden` | An outbound object would reveal the answer key (H1) |
| `protected_path_conflict` | A brief's write paths overlap the key's protected paths (H11) |
| `unknown_tool` | The tool does not exist |
| `not_authorized` | The caller's role may not call this tool, or may not take this lease (a reviewer's write, or a write outside the brief's write files) |
| `depth_exceeded` | A worker or reviewer tried to start a task (H3) |
| `run_ended` | The run has ended (H7) |
| `hop_limit_exceeded` | Two members reached the hop limit (H4). The lead is told |
| `post_limit_exceeded` | A member reached the post limit (H5). The lead is told |
| `lease_conflict` | The paths overlap a lease another member holds (H10). The lead is told |
| `lease_not_held` | The caller holds no such lease |
| `lease_expired` | The lease's `expires_at` is not later than the request |
| `board_conflict` | The write is stale (H12). The lead is told |
| `gate_needs_evidence` | A gate or a pass has neither Evidence nor a person (H8) |
| `invalid_transition` | The lifecycle does not allow this move (H13) |
| `invalid_token` | A join token is unknown, used or expired. Reserved for the join flow |
| `unknown_member` | The addressee is not in the crew. Reserved for the router |
| `disk_low` | The app refused to start a worker because the volume holding the lead thread's folder is below the person's free-space floor. Carries `free_bytes` and `floor_gb`, never a path. Raised by the app, not by the protocol model |

## 10. Not in v0

These are named so nobody assumes them. They arrive in later versions of this protocol.

- The hash-chained ledger and replay.
- The in-toto attestation with predicate type `https://orbyn.dev/crew-result/v0`, and
  `orbyn verify`.
- L0 join by token (`crew.join`) and A2A remote members.
- Lease transfer cases.
- The lead's approval of agent requests and the Autopilot approval chain.

## 11. Security considerations

- Engines and agents run as the person. The protocol assumes a member may be wrong,
  confused or hostile, and gives it no authority the core does not check.
- A message, a finding or a board fact can carry injected text. It is delivered as data
  and never grants a permission (H6).
- The key and its check files are out of the worker's reach (H1, H11). The core runs the
  checks, so a worker cannot mark its own work as verified (H9).
- The tools keep the key from a member; they do not sandbox it. A member that runs as the same
  operating-system user as the core can read the core's own store or call its CLI. An implementation
  that needs H1 to hold against such a member runs it in a sandbox that blocks those reads, and a
  process a member leaves running can outlive its turn.
  - On macOS the reference core starts each worker under a `sandbox-exec` profile that denies reading or writing the
    core's data folder (the store, the service handle and other runs' files), except the worker's own
    run folder and the checkout and library it works in. It also stops a worker starting a program
    through LaunchServices and signalling other processes. On Linux the reference core uses Landlock
    (allowlist-only ruleset via the `orbynd` / `orbyn-confine` exec helper) or `bubblewrap` (`bwrap`)
    when a rule requires mount-level isolation (such as read-only tracked files inside a writable
    checkout or a fresh session before its transcript files exist), and fails closed if neither can
    enforce every rule (including Landlock ABI v4+ or `bwrap --unshare-net --unshare-pid` for
    escape-check proofs). Under `bwrap`, `read_only`, `closed`, and `transcripts.history` bind-mount
    or mask existing files and directories (nonexistent paths such as absent `.git/config.worktree` or
    `~/.gitconfig` and symlink swaps inside writable directories cannot be phantom-denied via mount
    binds, and `fresh: true` Claude sessions run against an ephemeral `tmpfs` project folder so new
    session writes stay off the host `~/.claude/projects`).
  - The same profile makes every tracked file of the checkout outside the brief's write files read-only to
    the worker's whole process, so a shell command (`sed -i`, a formatter, `git checkout`) cannot change,
    rename over, remove or link one, which the gate's lease check cannot see (H10). The brief's write
    files are the most a lease can hold, so they are read when the worker starts and a lease asked for
    later needs nothing new. A directory with no writable file in it is closed whole, so a new file there
    is refused too, and so is an untracked or ignored file inside it (`web/node_modules` under a folder the
    brief does not name), the safer side; untracked and ignored paths at the top or in a covered folder
    (`target/`, `notes.txt`) stay writable, and a new file outside the lease in a partly covered folder is
    left to the verifier's `file_scope`. A reviewer's brief has no write file, so its
    shell cannot change a tracked file. A worker is refused, with a plain line, when its brief is not
    there, Git cannot tell whether the checkout is a work tree or cannot list it, or more than 1,000 paths would need a rule; a checkout that is not
    a Git work tree has nothing tracked to close. The protected list is the files in the index and in the last
    commit, so a file the worker drops from the index (`git rm --cached`) stays protected at the next start; one
    it removes in a commit of its own is left to the verifier's `file_scope`.
  - The same profile closes the places that make Git run a program, in the checkout's real Git folders (for a linked
    worktree, the main checkout's `.git` and `.git/worktrees/<name>`), so a hook or config key planted by the worker cannot
    run as the person when the core later runs `git commit`, a check or a merge there unconfined: `hooks/` (whole, so a new
    hook, a link or a replaced folder is refused, and the folder `core.hooksPath` names when it is outside the checkout),
    `config`, `config.worktree` (both folders), and, for a linked worktree, `commondir` and the checkout's `.git` file, which
    redirect Git to another folder's hooks and config. Writing, renaming over, linking or removing any of them is refused, and
    so is renaming `.git`. A worker still runs `git add`, `commit`, `checkout -b`, `status`, `diff`, `stash`, `tag`, `reset`
    and edits `info/exclude`; `git config`, `git remote` and `git push -u` fail with Git's "could not write config file", and
    a branch started at a remote branch is made without its upstream. Not closed: `info/attributes` (a `filter` or `diff`
    driver must be defined in the config, which is closed), refs and objects, a `core.hooksPath` inside the checkout (a
    tracked or leased path), and the rest of the home folder and other files outside the data folder, which this profile never
    closed.
  - Git also applies the person's own settings to every repository, so the same profile makes these read-only (still readable, since
    Git needs them), found from the core's environment and home and not the worker's: `~/.gitconfig`, `~/.config/git/**`,
    `$XDG_CONFIG_HOME/git/**` when set, `~/.git-credentials`, and the files `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` name when
    the core has them set. A link at any of them is closed at its target, even a target that does not exist yet, and a name that
    does not exist is closed at its highest missing folder, so the worker can neither create it nor link `~/.config` elsewhere.
    A worker's environment sets `GIT_CONFIG_NOSYSTEM=1` on every platform, so the worker's Git does not read the system config; it does not set `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`; a worker can set them
    for a Git process it starts itself, which reaches only its own processes and not the core's later unconfined Git, whose
    environment is the core's own. Files a config pulls in with `include.path` or `includeIf.*.path` (the global ones and the checkout's own, followed to
    10 levels, `~/` and relative names resolved as Git does) are closed with it. The system config is closed too: the file the core's `GIT_CONFIG_SYSTEM` names, else the path the core's Git was built with (`git var GIT_CONFIG_SYSTEM`, `/etc/gitconfig` when Git cannot say; on macOS with Homebrew its prefix's `etc/gitconfig`). It stays readable. Git itself still writes it for an explicit `git config --system` since `GIT_CONFIG_NOSYSTEM` only stops reads, so the profile is what refuses that write.
  - Submodules: each Git folder under `modules/` of the common Git folder (and of a linked worktree's own folder), however
    nested or named, has `hooks`, `config` and `config.worktree` closed, and so has the `.git` file of every submodule checkout
    the index lists (or its `hooks` and `config` when the checkout holds its own `.git` folder). The folders are listed when the
    worker starts, up to the profile's path limit (a checkout with more is refused). When no `modules` folder exists, it is
    closed whole, so a module cannot be made for a submodule added later. When one already exists, a submodule added during the
    worker's turn is not covered; adding one needs writing `.gitmodules` (a tracked file, closed unless leased) and the config,
    which is closed.
  - Whatever the platform, a worker's environment carries no name whose value is that folder, and the
    search path it is given keeps only absolute folders outside the folder that offer no `orbyn`
    program, so a worker's shell finds neither the folder nor the command line by name. This is the
    route a shell takes by name, not a boundary: a worker that already knows an absolute path to a
    binary still starts it, and the profile above is what stops it reading the store. Codex and ACP
    workers get the same environment.
  - It does not stop a worker reading other processes' command lines and environment, and it does not
    cover the network, the loopback service (its token is the guard), the OS keychain, the engine's own
    login files, the saved conversations of engines other than Claude, Claude's per-session files other
    than its transcripts, or other files of the same user. The Claude lead's transcript is denied to
    confined Claude workers: the profile denies every saved Claude conversation but the worker's own, and Claude's prompt
    history. A worker on any other engine (an ACP agent) gets that folder and the history closed with no exception, so
    an ACP adapter that wraps Claude Code cannot be a worker for now. Claude's auto memory is closed (a worker starts
    without it). A worker is refused, with a plain line, when its start folder does not resolve, is non-ASCII or
    200 or more characters, or when `~/.claude`, `CLAUDE_CONFIG_DIR` or any folder above it, `projects` or `history.jsonl` is a link. A confined Claude worker can create its own session files in any existing project folder, so one it wrote can appear in another project's resume list. Claude's `plans/`,
    `paste-cache/` and `session-env/` stay open, and Codex's own session files (`~/.codex/sessions`, the SQLite state
    and logs under `~/.codex`) are not covered, which is acceptable only because Codex workers stay refused. A lead's MCP endpoint token is kept out of the command line and environment of the
    processes the tests read (the ACP bridge, the Claude launch), and out of shared temporary folders: it is read from an owner-only file in
    the lead's own run folder, which the profile denies to other runs' workers.
  - Where no such sandbox is available the core refuses to start a worker. A process a member leaves
    running can outlive its turn.
- H4 keeps a directed lead message as the intervention boundary for that member. It resets every
  pair containing that member, including pairs without a hop-limit notice; a message to `all`
  resets nothing. This deliberately permits a routine intervention to re-arm an unreported pair.
  The reset ledger records each affected pair and its previous count. No notice id is required.
  The three-member `msg-lead-resets-reported-and-unreported-pairs` conformance case pins both
  resets and verifies that the pair not containing the addressed member is unchanged. Narrowing
  this rule to reported pairs would require a separate versioned protocol proposal.
- Evidence is meant to be checked: it names the command, the commit and a log hash, so a
  reader can re-run it and see what it does and does not prove.

## 12. Conformance

The data-driven cases in [conformance/](conformance/) are the test. An implementation
conforms to v0 when it gives the expected result for every case. At v0 the only
implementation is the reference model that runs in Orbyn's own test suite; see the
[README](README.md).
