import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";
import { ApiFailure, request } from "../../../api/client";
import type { ThreadGateEvidence } from "../../../generated/ThreadGateEvidence";
import type { ThreadGateState } from "./gateTypes";

export const checkLabels = {
  unknown: "Checks unknown",
  pending: "Checks pending",
  passed: "Checks passed",
  blocked: "Checks blocked",
  stale: "Checks stale",
} satisfies Record<ThreadGateEvidence["status"], string>;

export const checkReasons = {
  unknown: "There is no conclusive check result for this attempt.",
  pending: "Checks for this attempt are still in progress.",
  passed: "The checks passed on the reviewed commit.",
  blocked: "The checks blocked this attempt. Review the task before continuing.",
  stale: "The checkout changed. The earlier result no longer applies.",
} satisfies Record<ThreadGateEvidence["status"], string>;

export async function readRunEvidence(threadId: string, signal?: AbortSignal, runId?: string): Promise<ThreadGateState | null> {
  if (!runId) return null;
  const path = `/api/threads/${encodeURIComponent(threadId)}/runs/${encodeURIComponent(runId)}/gate`;
  try {
    const evidence = await request<ThreadGateEvidence>("GET", path, undefined, signal, { share: true });
    // Unsupported services and ordinary threads provide no assignment evidence.
    if (typeof evidence?.task_id !== "string" || !evidence.task_id.trim() || !Object.hasOwn(checkLabels, evidence.status)) return null;
    const { status, reviewed_commit: reviewed, current_commit: current } = evidence;
    if ((status === "passed" || status === "blocked") && (!reviewed || reviewed !== current)) {
      return { kind: "evidence", runId, evidence: { ...evidence, status: reviewed && current ? "stale" : "unknown" } };
    }
    return { kind: "evidence", runId, evidence };
  } catch (error) {
    if (error instanceof ApiFailure && [401, 403, 404, 405].includes(error.status)) return null;
    throw error;
  }
}

type Evidence = Extract<ThreadGateState, { kind: "evidence" }>;
interface Read {
  value: Evidence | null;
  listeners: Set<() => void>;
  controller?: AbortController;
  generation?: string;
}

/** Only mounted readers retain evidence. The launcher, compact bar and panel always agree. */
const reads = new Map<string, Read>();

function publish(read: Read, value: Evidence | null) {
  read.value = value;
  for (const listener of read.listeners) listener();
}

function refresh(read: Read, thread: string, run: string, generation: string) {
  if (read.controller && generation === read.generation) return;
  read.controller?.abort();
  const controller = new AbortController();
  read.controller = controller;
  read.generation = generation;
  if (read.value) {
    publish(read, { ...read.value, unavailable: false,
      evidence: { ...read.value.evidence, status: "unknown", reviewed_commit: null, current_commit: null } });
  }
  void readRunEvidence(thread, controller.signal, run).then((result) => {
    if (!controller.signal.aborted) publish(read, result?.kind === "evidence" ? result : null);
  }, () => {
    if (!controller.signal.aborted && read.value) publish(read, { ...read.value, unavailable: true });
  }).finally(() => {
    if (read.controller === controller) delete read.controller;
  });
}

export function useRunEvidence(thread: string, run: string | undefined, project: string | undefined, generation: string) {
  const key = JSON.stringify([project, thread, run]);
  const revision = useRef(generation);
  useEffect(() => {
    revision.current = generation;
    const read = reads.get(key);
    if (read && run && read.generation !== generation) refresh(read, thread, run, generation);
  }, [generation, key, run, thread]);
  const subscribe = useCallback((listener: () => void) => {
    if (!run) return () => {};
    const read: Read = reads.get(key) ?? { value: null, listeners: new Set() };
    reads.set(key, read);
    read.listeners.add(listener);
    const recheck = () => refresh(read, thread, run, revision.current);
    recheck();
    window.addEventListener("focus", recheck);
    return () => {
      window.removeEventListener("focus", recheck);
      read.listeners.delete(listener);
      if (!read.listeners.size) {
        read.controller?.abort();
        reads.delete(key);
      }
    };
  }, [key, run, thread]);
  return useSyncExternalStore(subscribe, () => reads.get(key)?.value ?? null);
}
