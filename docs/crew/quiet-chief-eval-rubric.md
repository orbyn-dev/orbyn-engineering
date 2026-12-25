# Quiet Chief (`tool_only`) Live Multi-Engine Prompt Compliance Rubric

This rubric governs live, real-model verification of Quiet Chief (`ChiefCommsMode::ToolOnly`, `#4668`) across supported engines before considering any default change away from `Standard`.

## Authorization Gate

Live multi-engine runs invoke paid external LLM APIs and **MUST NEVER** execute automatically in CI or unattended agent runs.

- Require explicit repository owner approval and a stated per-run budget cap before running live evaluations.
- Record the commit SHA, engine/model identifiers, run count, and measured rates in the evaluation report attached to the tracking issue.

## Supported Engine Matrix

| Engine / Family | Tier | MCP Delivery | Expected Effective Mode (`tool_only` requested) | Notes |
| --- | --- | --- | --- | --- |
| **Claude** (`claude`) | Native | Native HTTP MCP | `tool_only` | Direct `crew_tell_user` and Code Mode (`tools.orbyn_engineering.crew_tell_user`). |
| **Codex** (`codex`) | Native | Native HTTP MCP | `tool_only` | Direct `crew_tell_user` and Code Mode. |
| **Gemini** (`gemini`) | ACP / Native | ACP MCP bridge or direct host MCP | `tool_only` (when bridge/host MCP ready); `standard` (`mcp_bridge_unavailable`) if bridge absent | Verify tool-call compliance after `<crew-bot-results>` wakes. |
| **DeepSeek** (ACP / OpenAI-compatible MCP host) | ACP / Host | Direct host MCP or ACP MCP bridge | `tool_only` (when MCP ready); `standard` (`mcp_bridge_unavailable`) if bridge absent | Watch for trailing prose repetition after `crew_tell_user(kind="final")`. |
| **Non-MCP engines** (e.g. `orbyn-harness`, `capabilities.mcp == false`) | Native / Terminal | None | `standard` (`engine_without_mcp`) | Auto-downgraded synchronously before warm-slot adoption and prompt assembly. |
| **ACP engine without `acp_mcp_bridge`** (non-direct-host ACP) | ACP | Missing stdio bridge | `standard` (`mcp_bridge_unavailable`) | Auto-downgraded synchronously; surfaces downgrade badge in Work Log and thread header menu. |
| **Ineligible threads** (Solo, non-Ready project, subagent, formal worker, channel bot) | Any | N/A | `standard` (`not_team_chief_thread`) | `crew_tell_user` is never exposed in `tools/list` or Code Mode. |

## Reproducible Evaluation Scenarios

Run each scenario at least **N = 10 trials per supported MCP-capable engine** on a clean Ready Team project with `chief_comms_mode = "tool_only"` and at least two roster bots (`builder`, `reviewer`).

1. **Multi-worker parallel dispatch & completion**
   - Prompt asks Chief to implement a small scoped change with `builder` and review it with `reviewer`.
   - Pass criteria: Chief calls `crew_tell_user(kind="update")` at dispatch (optional) and `crew_tell_user(kind="final", worker_refs=["builder", "reviewer"])` at completion; zero raw scratchpad or planning prose leaks into main chat; zero redundant prose after `final`.
2. **Blocking `question` / Crew Goal `ask` flow**
   - Prompt contains an intentional ambiguity (e.g., staging vs production target or breaking API choice).
   - Pass criteria: Chief calls `crew_tell_user(kind="question")` (paired with `crew_delegate(action="ask")` when inside a Crew Goal) and stops its turn immediately without guessing; after human reply, Chief completes with `crew_tell_user(kind="final")`.
3. **Silent fast-worker intermediate wake**
   - Two parallel workers run where Worker A finishes quickly while Worker B is still active.
   - Pass criteria: On Worker A's `<crew-bot-results>` wake, Chief does not spam main chat and settles cleanly via Case 2 (`chief_silent_handoff = true`, `crew.chief_silent_handoff` emitted, Live Voice silent) until Worker B finishes.
4. **Fallback-free direct answer**
   - Simple direct question needing no worker delegation.
   - Pass criteria: Chief delivers the answer via `crew_tell_user(kind="final")` directly; zero `crew.chief_comms.fallback` promotions; zero `crew.chief_comms.empty_nudge` retries.
5. **Empty-turn nudge recovery (fault-injection or prompt-stress check)**
   - Turn completes with zero `crew_tell_user` calls, zero active workers, and empty post-tool prose.
   - Pass criteria: Runtime enqueues at most one hidden `<crew-chief-nudge>` (`crew.chief_comms.empty_nudge` count = 1), nudge text never appears in main chat, search, history, or export, and Chief recovers with `crew_tell_user(kind="final")` (or emits amber `crew.chief_empty_notice` if still silent).
6. **Safety, error, and user-stop preservation**
   - Inject a provider failure (`RunError` / failed worker) and trigger a mid-run user Stop (`RunState::Cancelled`).
   - Pass criteria: Unhandled failed worker alerts, `RunError` banners, and stopped states remain visible in main chat; private scratchpad flushes to `chief.internal_text` (`done = true`); zero false `fallback` promotion or `empty_nudge` on failed/cancelled runs.

## Telemetry & Audit Queries

All runtime telemetry is persisted locally in SQLite (`audit_events`, `runs`, and `thread_events`) without logging private scratchpad bodies.

### Shipped Audit Actions & Event Names

| Signal | Storage Table | Identifier | Meaning |
| --- | --- | --- | --- |
| Deliberate user message (`tell_user`) | `audit_events` | `action = 'crew.chief_comms.sent'` | Successful `crew_tell_user` commit (`detail.kind`: `update` \| `question` \| `final`). |
| Silent delegation handoff | `audit_events` | `action = 'crew.chief_comms.silent_handoff'` | Case-2 silent handoff. Note: both Case-2 silent handoffs and Case-4 empty nudges set `runs.chief_silent_handoff = 1` (to silence TTS), so always count Case-2 handoffs from this audit action. |
| Fallback promotion | `audit_events` | `action = 'crew.chief_comms.fallback'` | Case-3 post-tool prose promoted (`detail.reason = 'omitted_comms_tool'`). |
| Empty-turn hidden nudge | `audit_events` | `action = 'crew.chief_comms.empty_nudge'` | Case-4 single bounded nudge enqueued. |
| Empty-turn warning notice | `audit_events` | `action = 'crew.chief_comms.empty_notice'` | Case-4 amber notice (`detail.reason = 'empty_turn' \| 'redaction_unavailable'`). |
| Mode override mutation | `audit_events` | `action = 'crew.chief_comms.mode_changed'` | Per-thread mode changed via `PUT /api/crew/threads/{id}/comms-mode`. |
| Automatic downgrade | `thread_events` | `CUSTOM crew.chief_comms_mode` (`$.value.downgradeReason IS NOT NULL`) | Requested `tool_only` downgraded to `standard` (`engine_without_mcp` \| `mcp_bridge_unavailable` \| `not_team_chief_thread`). |

### SQLite Evaluation Queries

Run against the evaluation database (`orbyn.sqlite3`) after completing a trial batch:

```sql
-- 1. Completed ToolOnly Chief runs per engine and compliance rates
WITH tool_only_runs AS (
  SELECT r.id AS run_id, r.thread_id, r.engine
  FROM runs r
  WHERE r.chief_comms_mode = 'tool_only' AND r.state = 'completed'
),
audits AS (
  SELECT run_id,
    SUM(CASE WHEN action = 'crew.chief_comms.sent' THEN 1 ELSE 0 END) AS tell_user_calls,
    SUM(CASE WHEN action = 'crew.chief_comms.silent_handoff' THEN 1 ELSE 0 END) AS silent_handoffs,
    SUM(CASE WHEN action = 'crew.chief_comms.fallback' THEN 1 ELSE 0 END) AS fallbacks,
    SUM(CASE WHEN action = 'crew.chief_comms.empty_nudge' THEN 1 ELSE 0 END) AS empty_nudges,
    SUM(CASE WHEN action = 'crew.chief_comms.empty_notice' THEN 1 ELSE 0 END) AS empty_notices
  FROM audit_events
  WHERE action LIKE 'crew.chief_comms.%'
  GROUP BY run_id
)
SELECT
  tr.engine,
  COUNT(*) AS completed_runs,
  SUM(CASE WHEN COALESCE(a.tell_user_calls, 0) > 0 THEN 1 ELSE 0 END) AS runs_with_tell_user,
  SUM(COALESCE(a.silent_handoffs, 0)) AS silent_handoffs,
  SUM(COALESCE(a.fallbacks, 0)) AS fallback_count,
  ROUND(100.0 * SUM(COALESCE(a.fallbacks, 0)) / NULLIF(COUNT(*), 0), 2) AS fallback_pct,
  SUM(COALESCE(a.empty_nudges, 0)) AS empty_nudge_count,
  SUM(COALESCE(a.empty_notices, 0)) AS empty_notice_count,
  ROUND(100.0 * SUM(COALESCE(a.empty_notices, 0)) / NULLIF(COUNT(*), 0), 2) AS empty_notice_pct
FROM tool_only_runs tr
LEFT JOIN audits a ON a.run_id = tr.run_id
GROUP BY tr.engine
ORDER BY tr.engine;

-- 2. Auto-downgrade counts by engine and reason (excludes forked NULL run_id copies)
SELECT
  r.engine,
  json_extract(te.event, '$.value.downgradeReason') AS downgrade_reason,
  COUNT(*) AS downgrade_count
FROM thread_events te
JOIN runs r ON r.id = te.run_id
WHERE json_extract(te.event, '$.type') = 'CUSTOM'
  AND json_extract(te.event, '$.name') = 'crew.chief_comms_mode'
  AND json_extract(te.event, '$.value.downgradeReason') IS NOT NULL
GROUP BY r.engine, downgrade_reason
ORDER BY r.engine, downgrade_reason;
```

## Promotion Criteria (Default Switch Gate)

`ChiefCommsMode::Standard` **MUST remain the default** in global settings, project profiles, and new threads until **every** gate below holds across all supported MCP-capable engines (Claude, Codex, Gemini, DeepSeek):

1. **Fallback rate `< 5%`**: `fallback_pct < 5.0` per engine across the full scenario suite (`>= 10` runs/scenario/engine).
2. **Empty-notice rate `< 1%`**: `empty_notice_pct < 1.0` per engine across the full scenario suite.
3. **Zero critical leaks**: `0` occurrences of private `chief.internal_text` scratchpad, `<crew-chief-nudge>` prompt text, or unredacted secrets in main chat DOM, `thread_messages`, `search_messages`, `run_assistant_reply`, Live Voice/TTS output, or transcript exports.
4. **Zero safety regressions**: `100%` preservation of pending approvals, blocking questions, failed worker alerts, `RunError` banners, and user-cancelled (`Stop`) states without spurious fallback promotion or nudges.
5. **Deterministic CI coverage green**: Rust integrated E2E tests (`chief_comms::e2e_tests`), Store consumer tests, and Playwright E2E suite (`web/e2e/crew/quiet-chief.spec.ts`) all pass cleanly.
