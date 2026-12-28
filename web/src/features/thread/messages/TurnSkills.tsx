import { useMemo } from "react";
import type { WireThreadEvent } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { parseRoute, useRoute } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { withoutRewound } from "../../../product/timeline/projection";
import type { TimelineEntry } from "../../../product/timeline/timeline";
import { useOpenState } from "../../../ui/openState";
import { openActivityAt, skillReceipts, trustedReceiptThread, type SkillEvidence } from "../../panels";
import "./turnSkills.css";

type TurnSkill = SkillEvidence & { seq: number };
type Placement = { runId: string; skills: TurnSkill[]; before: boolean };

/** Collapse repeated loads only in the turn disclosure. The first receipt
 * remains the exact link target for each version of the served bytes. */
export function turnSkills(events: readonly WireThreadEvent[], threadId: string): Map<string, TurnSkill[]> {
  const result = new Map<string, TurnSkill[]>();
  for (const [run, receipts] of skillReceipts(withoutRewound(events), threadId)) {
    const seen = new Set<string>();
    const skills: TurnSkill[] = [];
    for (const { skill, seq } of receipts) {
      const key = JSON.stringify([skill.id, skill.source, skill.revision, skill.digest, skill.file ?? ""]);
      if (seen.has(key)) continue;
      seen.add(key);
      skills.push({ ...skill, seq });
    }
    result.set(run, skills);
  }
  return result;
}

export function useTurnSkills(threadId: string, events: readonly WireThreadEvent[] | undefined, entries: TimelineEntry[]) {
  const route = useRoute();
  const local = useConnection((state) => !state.remote);
  const allowed = useWorkspace((state) => trustedReceiptThread(state, threadId)) && local && route.name === "thread" && route.id === threadId;
  const receipts = useMemo(() => allowed && events ? turnSkills(events, threadId) : null, [allowed, events, threadId]);
  return useMemo(() => {
    const rows = new Map<string, Placement>();
    if (!receipts?.size) return rows;
    const placed = new Set<string>();
    for (const entry of entries) {
      if (entry.kind !== "message" || !entry.runId || placed.has(entry.runId) ||
          (entry.role !== "user" && entry.role !== "assistant")) continue;
      const skills = receipts.get(entry.runId);
      if (!skills) continue;
      rows.set(entry.key, { runId: entry.runId, skills, before: entry.role === "assistant" });
      placed.add(entry.runId);
      if (placed.size === receipts.size) break;
    }
    return rows;
  }, [receipts, entries]);
}

export function TurnSkills({ threadId, runId, skills }: Placement & { threadId: string }) {
  const [open, setOpen] = useOpenState(`turn-skills:${runId}`, false);
  const reveal = (skill: TurnSkill) => {
    const route = parseRoute(window.location.hash);
    if (route.name !== "thread" || route.id !== threadId || useConnection.getState().remote ||
        !trustedReceiptThread(useWorkspace.getState(), threadId)) return;
    const state = useThreadLogs.getState();
    if (state.streams[threadId]?.status === "failed") return;
    const log = state.logs[threadId];
    const same = log && turnSkills(log.events, threadId).get(runId)?.some((row) =>
      row.seq === skill.seq && row.id === skill.id && row.source === skill.source &&
      row.digest === skill.digest && row.revision === skill.revision &&
      (row.file ?? "") === (skill.file ?? ""));
    if (same) openActivityAt(threadId, runId, skill.seq);
  };
  return <details className="turn-skills" data-find-skip open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
    <summary>Skills loaded · {skills.length}</summary>
    {open && <ul>{skills.map((skill) => <li key={skill.seq}>
      <span>{skill.id}<small>{skill.source === "Device" ? "Device" :
        `Library · ${skill.revision?.slice(0, 12) ?? "Revision unknown"}`}</small></span>
      <button type="button" aria-label={`See in Activity: ${skill.id}`} onClick={() => reveal(skill)}>See in Activity</button>
    </li>)}</ul>}
  </details>;
}
