import type { WireThreadEvent } from "../../../api/types";
import type { useWorkspace } from "../../../product/state/workspace";

export interface SkillEvidence {
  id: string;
  source: "Library" | "Device";
  digest: string;
  revision: string | null;
}

/** Only the service's explicit load receipt establishes provenance. Never display file bodies or local paths. */
export function skillEvidence(value: unknown): SkillEvidence | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  if (Object.keys(value).length !== 4) return null;
  const { skill_id: id, source, digest, library_revision: revision } = value as Record<string, unknown>;
  // Library folders may contain spaces or Unicode. Device-local skills use
  // the lowercase slug grammar in tools/local_skills.rs.
  if (typeof id !== "string" || !id.trim() || id === "." || id === ".." ||
    /[\\/:\p{Cc}\p{Cf}]|\[(?:redacted|masked|hidden)\]|•{4}/iu.test(id) ||
    (source !== "library" && source !== "device") || typeof digest !== "string" || !/^[a-f0-9]{64}$/i.test(digest)) return null;
  if (source === "device" && (id.length > 64 || !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(id) ||
    /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])$/.test(id))) return null;
  if (revision !== null && (source !== "library" || typeof revision !== "string" || !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(revision))) return null;
  return { id, source: source === "library" ? "Library" : "Device", digest, revision };
}

interface SkillReceipt {
  skill: SkillEvidence;
  seq: number;
  ts: string;
}

/** Pass the visible events after applying rewinds. Preserve individual loads in
 * Activity, but reject ambiguous starts, foreign runs and malformed receipts. */
export function skillReceipts(events: readonly WireThreadEvent[], threadId: string): Map<string, SkillReceipt[]> {
  const result = new Map<string, SkillReceipt[]>();
  if (!events.some(({ event }) => event.type === "CUSTOM" && event.name === "skill.loaded")) return result;
  const started = new Set<string>();
  let active: string | null = null;
  let last = 0;
  for (const { thread_id, run_id, event, seq, ts } of events) {
    if (thread_id !== threadId) continue;
    if (!Number.isSafeInteger(seq) || seq <= last) return new Map();
    last = seq;
    if (event.type === "RUN_STARTED") {
      active = run_id?.trim() && event.runId === run_id && event.threadId === threadId && !started.has(run_id)
        ? run_id : null;
      if (run_id) {
        if (!active) result.delete(run_id);
        started.add(run_id);
      }
      continue;
    }
    if (!active || active !== run_id) continue;
    if (event.type === "RUN_FINISHED" || event.type === "RUN_ERROR") {
      if (event.type === "RUN_FINISHED" && (event.threadId !== threadId || event.runId !== active)) result.delete(active);
      active = null;
      continue;
    }
    if (event.type !== "CUSTOM" || event.name !== "skill.loaded") continue;
    const skill = skillEvidence(event.value);
    if (!skill) continue;
    const skills = result.get(active) ?? [];
    skills.push({ skill, seq, ts });
    result.set(active, skills);
  }
  return result;
}

export function trustedReceiptThread(state: ReturnType<typeof useWorkspace.getState>, id: string) {
  const thread = state.threads[id];
  return !!thread && thread.id === id && !thread.scratch && !thread.source && !thread.imported_at &&
    !thread.project_removed && !thread.lifecycle?.parent_thread_id && !state.projects.error &&
    !state.missingThreads[id] && !state.threadIds[thread.project_id]?.error &&
    !!state.projects.data?.some((project) => project.id === thread.project_id && project.trusted &&
      !project.scratch && !project.library && project.path !== state.managed.data?.library?.path);
}
