# Conversation

Threads and the runs inside them, from a message being composed to a run settling.

| Module | Owns |
| --- | --- |
| `runs` | Run admission, execution and cleanup, including masked plan context, prerequisite positions and per-attempt receipts |
| `context` | Ordered, budgeted turn-context contributors (`ContextStage`, `contributors`, `dedup`) and metadata-only `ContextProvenance` |
| `runs::context_sources` | Service-attested `context.injection` evidence per attempt: resolved instruction files, run context and brief digests, selected skill inventory, provider confirmation unknown, instruction added/changed/removed/omitted diffs and post-compaction restore; metadata only, never content |
| `session_plan` | Checks eligibility to continue a saved plan in a new Solo session. The store validates prerequisite graphs and preserves step IDs and edges in the new session. |
| `plan_kernel` | Kernel registration of the thread session-plan read: thread-scoped `PlanReader`, `thread.plan.read.v1` query and stable `thread.chief-plan.v1` view id; `Core::session_plan` keeps the original store read as fallback. |
| `delegation` | Child-thread admission; `delegation/approval` owns bounded tool-free approval turns without MCP, session reuse or parent transcript delivery |
| `threads` | Thread operations beyond the store: settling, titles, the lifecycle tick |
| `composer` | What a message needs before sending: attachments, mentions, slash commands |
| `questions` | Questions an engine puts to the person |
| `checkpoints` | Diffs over checkpoints, rewinding and forking a thread |
| `file_changes` | What a run changed, kept as bytes |
| `photo_conversion` | Photo attachment conversion and format handling (JPEG, PNG, WebP) |
| `automations` | Scheduled tasks, webhooks and delegated threads |
| `renders` | Pages an agent publishes for a thread |
| `search` | Finding a message across threads |
| `scratch` | Threads with no project |
| `transcripts` | Conversation transcript reads and formatting |

The crate's [group table](../../README.md#groups) lists every group.
