import { WorkerTranscript } from "../trail/blocks/WorkerTranscript";
import { useState } from "react";
import { ArrowUpLeft, Check, Loader2, X } from "lucide-react";
import type { Thread } from "../../../api/types";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { useWorkerParent } from "../background/workerReturn";
import { Button } from "../../../ui/controls";
import { threadRunState } from "../../workspace";
import type { SubagentActivity } from "../../../product/timeline/types";
import { parsed } from "../../../product/timeline/toolTrace";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { pluralize, subagentTask } from "../tools/toolCalls";
import { Kvs } from "../trail/blocks/BlockParts";

const DONE = /^(completed|done|finished|success)/i;
const FAILED = /^(failed|errored|error|cancel)/i;

const chipKey = (agent: SubagentActivity) => JSON.stringify([agent.id, agent.parentToolCallId, agent.agentThreadId]);

const subagentName = (agent: SubagentActivity): string =>
  agent.agentPath?.split(/[/\\]/).filter(Boolean).pop() ?? agent.tool ?? "Subagent";

const hasDetail = (agent: SubagentActivity): boolean =>
  Boolean(
    agent.model ||
    agent.effort ||
    (agent.toolCount !== undefined && agent.toolCount > 0) ||
    (agent.recentTools && agent.recentTools.length > 0) ||
    agent.recentText ||
    agent.transcriptPath || agent.agentThreadId,
  );

function detailRowsOf(agent: SubagentActivity): [string, string][] {
  const rows: [string, string][] = [];
  const modelLine = [agent.model, agent.effort].filter(Boolean).join(" · ");
  if (modelLine) rows.push(["Model", modelLine]);
  if (agent.toolCount !== undefined && agent.toolCount > 0) {
    rows.push(["Used", pluralize(agent.toolCount, "tool call", "tool calls")]);
  }
  if (agent.recentTools && agent.recentTools.length > 0) {
    rows.push(["Tools", agent.recentTools.join(", ")]);
  }
  if (agent.recentText) rows.push(["Activity", agent.recentText]);
  return rows;
}

/** Delegated agents the engine reported on this turn, one chip each, above the composer. */
export function SubagentChips({ agents, parentId = "" }: { parentId?: string; agents: readonly SubagentActivity[] }) {
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const selected = selectedId ? agents.find((agent) => chipKey(agent) === selectedId && hasDetail(agent)) ?? null : null;
  const callId = selected?.parentToolCallId ?? selected?.id;
  const args = useThreadLogs((state) => {
    if (!callId) return null;
    const item = state.logs[parentId]?.items.find((entry) => entry.kind === "tool" && entry.callId === callId);
    return item?.kind === "tool" ? item.args : null;
  });
  if (agents.length === 0) return null;
  const detailRows = selected ? detailRowsOf(selected) : [];
  return (
    <>
      <ul className="subagent-chips" aria-label="Subagents">
        {agents.map((agent) => {
          const key = chipKey(agent);
          const status = agent.status ?? "";
          const name = subagentName(agent);
          const state = DONE.test(status) ? "done" : FAILED.test(status) ? "failed" : "running";
          const statusLabel = status ? status.replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase() : "working";
          const meta = [agent.model, agent.effort].filter(Boolean).join(" · ");
          const icon =
            state === "running" ? (
              <Loader2 size={12} className="spin" aria-hidden />
            ) : state === "done" ? (
              <Check size={12} aria-hidden />
            ) : (
              <X size={12} aria-hidden />
            );
          const content = (
            <>
              {icon}
              <span>{name}</span>
              {meta ? <span className="subagent-chip-status">· {meta}</span> : null}
              <span className="subagent-chip-status">{statusLabel}</span>
            </>
          );
          const inspectable = hasDetail(agent);
          return (
            <li key={key} className="subagent-chip" data-state={state}>
              {inspectable ? (
                <button
                  type="button"
                  className="subagent-chip-btn"
                  data-worker-chip={agent.parentToolCallId ?? agent.id}
                  data-worker-child={agent.agentThreadId}
                  aria-expanded={selected === agent}
                  onClick={() => setSelectedId((current) => (current === key ? null : key))}
                >
                  {content}
                </button>
              ) : (
                content
              )}
            </li>
          );
        })}
      </ul>
      {selected ? (
        <div className="cb subagent-detail" role="region" aria-label={`${subagentName(selected)} details`}>
          {detailRows.length > 0 && <Kvs rows={detailRows} />}
          <div className="cf">
            <WorkerTranscript parentId={parentId} callId={callId ?? ""} agent={selected}
              task={(args && subagentTask(parsed(args))) || subagentName(selected)} />
          </div>
        </div>
      ) : null}
    </>
  );
}

/** A delegated thread runs by itself, so this stands where the composer would be. */
export function SubagentBar({ thread }: { thread: Thread }) {
  const parent = thread.lifecycle?.parent_thread_id ?? null;
  const openParent = useWorkerParent(thread.id, parent);
  const state = threadRunState(thread);
  return (
    <div className="subagent-bar" role="status">
      <strong>{thread.model ?? thread.engine}</strong>
      {thread.effort ? <span>{thread.effort}</span> : null}
      <span>{state ? runStateLabels[state] : "Idle"}</span>
      <span className="composer-spacer" />
      <span className="subagent-bar-note">Runs on its own</span>
      {parent ? (
        <Button small tone="quiet" icon={<ArrowUpLeft size={14} aria-hidden />} onClick={openParent}>
          Open parent
        </Button>
      ) : null}
    </div>
  );
}
