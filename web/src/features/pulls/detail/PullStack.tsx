import { Check, Layers, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { PullBulkResult, PullRequest } from "../../../api/types";
import { projectPullsChanged } from "../model/pullTopics";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { pullsIn } from "../api";
import { repoPart, usePullRepo } from "./pullRepo";

export type OrderedStackPlan =
  | { ok: true; layers: PullRequest[] }
  | { ok: false; reason: string; layers: PullRequest[] };

/** Validates an acyclic, ready PR chain and orders it strictly base-first. */
export function planOrderedStackMerge(layers: readonly PullRequest[]): OrderedStackPlan {
  if (layers.length === 0) {
    return { ok: false, reason: "Stack has no pull requests to merge.", layers: [] };
  }
  const byHead = new Map<string, PullRequest>();
  const seenNumbers = new Set<number>();
  for (const pull of layers) {
    const head = typeof pull.head === "string" ? pull.head.trim() : "";
    const base = typeof pull.base === "string" ? pull.base.trim() : "";
    if (!head || !base) {
      return { ok: false, reason: `Pull request #${pull.number} is missing a branch name.`, layers: [...layers] };
    }
    if (head === base) {
      return { ok: false, reason: `Pull request #${pull.number} targets its own head branch.`, layers: [...layers] };
    }
    if (seenNumbers.has(pull.number)) {
      return { ok: false, reason: `Pull request #${pull.number} appears more than once in the stack.`, layers: [...layers] };
    }
    seenNumbers.add(pull.number);
    if (byHead.has(head)) {
      return { ok: false, reason: `Duplicate head branch '${head}' in stack.`, layers: [...layers] };
    }
    byHead.set(head, pull);
  }

  const childrenByBase = new Map<string, PullRequest[]>();
  const roots: PullRequest[] = [];
  for (const pull of layers) {
    const base = pull.base.trim();
    if (byHead.has(base)) {
      const list = childrenByBase.get(base) ?? [];
      list.push(pull);
      childrenByBase.set(base, list);
      if (list.length > 1) {
        return { ok: false, reason: `Stack branches at '${base}' and cannot merge in a single order.`, layers: [...layers] };
      }
    } else {
      roots.push(pull);
    }
  }

  if (roots.length === 0) {
    return { ok: false, reason: "Stack contains a cycle.", layers: [...layers] };
  }
  if (roots.length > 1) {
    return { ok: false, reason: "Stack has a missing base link.", layers: [...layers] };
  }

  const ordered: PullRequest[] = [];
  const visited = new Set<number>();
  let current: PullRequest | undefined = roots[0];
  while (current) {
    if (visited.has(current.number)) {
      return { ok: false, reason: "Stack contains a cycle.", layers: [...layers] };
    }
    visited.add(current.number);
    ordered.push(current);
    current = childrenByBase.get(current.head.trim())?.[0];
  }

  if (ordered.length !== layers.length) {
    return { ok: false, reason: "Stack contains a cycle or missing base link.", layers: [...layers] };
  }

  for (const pull of ordered) {
    if (pull.state !== "open") {
      return { ok: false, reason: `Pull request #${pull.number} is ${pull.state} and cannot be merged.`, layers: ordered };
    }
    if (pull.draft) {
      return { ok: false, reason: `Pull request #${pull.number} is a draft. Mark it ready before merging.`, layers: ordered };
    }
  }

  return { ok: true, layers: ordered };
}

/** Where this pull request sits among the ones stacked on each other. */
export function Stack({ projectId, number, onOpen }: { projectId: string; number: number; onOpen?(number: number): void }) {
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const stackKey = `pull-stack:${projectId}${repoPart(repoId)}:${number}`;
  const stack = useAsync(stackKey, (signal) => api.stack(projectId, number, signal), { refreshOn: projectPullsChanged(projectId) });
  const [method, setMethod] = useState("squash");
  const [planOpen, setPlanOpen] = useState(false);
  const [busy, setBusy] = useState<"merge" | "rebase" | null>(null);
  const [results, setResults] = useState<PullBulkResult[] | null>(null);
  const [snapshotLayers, setSnapshotLayers] = useState<PullRequest[] | null>(null);
  const activeKeyRef = useRef(stackKey);
  activeKeyRef.current = stackKey;
  const orderTriggerRef = useRef<HTMLButtonElement>(null);
  const planBoxRef = useRef<HTMLDivElement>(null);
  const restoreOrderFocusRef = useRef(false);
  const pushToast = useUi((state) => state.pushToast);

  useEffect(() => {
    setPlanOpen(false);
    setBusy(null);
    setResults(null);
    setSnapshotLayers(null);
  }, [stackKey]);

  useLayoutEffect(() => {
    if (planOpen || !restoreOrderFocusRef.current) return;
    restoreOrderFocusRef.current = false;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    orderTriggerRef.current?.focus({ preventScroll: true });
  }, [planOpen]);

  const cancelOrderedPlan = () => {
    const active = document.activeElement;
    restoreOrderFocusRef.current = !active || active === document.body || active === document.documentElement || Boolean(planBoxRef.current?.contains(active));
    setPlanOpen(false);
    setResults(null);
    setSnapshotLayers(null);
  };

  const rawLayers = stack.data?.layers;
  const planLayers = snapshotLayers ?? rawLayers;
  const plan = useMemo(() => planOrderedStackMerge(planLayers ?? []), [planLayers]);
  const layers = rawLayers ?? [];

  const hasPartialFailure = Boolean(planOpen && results && results.some((row) => !row.ok));
  if ((!stack.data || layers.length < 2) && !hasPartialFailure) return null;
  const position = stack.data?.position ?? 0;

  const resultByNumber = new Map(results?.map((row) => [row.number, row]) ?? []);
  const firstFailure = results?.find((row) => !row.ok) ?? null;

  const act = (action: "merge" | "rebase") => {
    if (busy !== null) return;
    const requestKey = stackKey;
    setBusy(action);
    api.stackAction(projectId, number, action, action === "merge" ? method : undefined).then(
      (outcome) => {
        if (activeKeyRef.current !== requestKey) return;
        const failed = outcome.find((result) => !result.ok);
        pushToast(failed ? `Stopped at #${failed.number}. ${failed.message ?? ""}` : "Stack updated");
        stack.reload();
      },
      (failure: unknown) => {
        if (activeKeyRef.current !== requestKey) return;
        pushToast(`Couldn't do that. ${toFailure(failure).message}`);
      },
    ).finally(() => {
      if (activeKeyRef.current === requestKey) setBusy(null);
    });
  };

  const runOrderedMerge = async () => {
    if (!plan.ok || busy !== null) return;
    const requestKey = stackKey;
    const plannedSnapshot = plan.layers;
    setBusy("merge");
    setResults(null);
    setSnapshotLayers(plannedSnapshot);
    try {
      const outcome = await api.stackAction(projectId, number, "merge", method);
      if (activeKeyRef.current !== requestKey) return;
      setResults(outcome);
      const failed = outcome.find((result) => !result.ok);
      if (!failed) setSnapshotLayers(null);
      pushToast(failed ? `Stopped at #${failed.number}. ${failed.message ?? ""}` : "Stack merged in order");
      stack.reload();
    } catch (failure: unknown) {
      if (activeKeyRef.current !== requestKey) return;
      setSnapshotLayers(null);
      pushToast(`Couldn't do that. ${toFailure(failure).message}`);
    } finally {
      if (activeKeyRef.current === requestKey) setBusy(null);
    }
  };

  return (
    <nav className="pull-stack" aria-label="Stack">
      <div className="pull-stack-bar">
        <Layers size={14} aria-hidden />
        <span>
          {position + 1} of {layers.length}
        </span>
        {layers.map((layer) => (
          <button
            type="button"
            key={layer.number}
            aria-current={layer.number === number ? "true" : undefined}
            onClick={() => onOpen?.(layer.number)}
          >
            #{layer.number}
          </button>
        ))}
        <NativeSelect
          ariaLabel="Stack merge method"
          value={method}
          options={[
            { value: "squash", label: "Squash" },
            { value: "merge", label: "Merge" },
            { value: "rebase", label: "Rebase" },
          ]}
          onChange={setMethod}
        />
        <Button small disabled={busy !== null} onClick={() => act("merge")}>
          Merge stack
        </Button>
        <Button
          ref={orderTriggerRef}
          small
          disabled={busy !== null}
          aria-expanded={planOpen}
          onClick={() => {
            setPlanOpen((open) => !open);
            if (planOpen) {
              setResults(null);
              setSnapshotLayers(null);
            }
          }}
        >
          Merge stack in order
        </Button>
        <Button small disabled={busy !== null} onClick={() => act("rebase")}>
          Rebase stack
        </Button>
      </div>
      {planOpen ? (
        <div ref={planBoxRef} className="pull-stack-plan-box">
          <div className="pull-stack-plan-head">
            <strong>Base-first merge order</strong>
            <span className="muted">Stops at the first failure.</span>
          </div>
          <ol className="pull-stack-plan" aria-label="Ordered merge plan">
            {plan.layers.map((layer, index) => {
              const row = resultByNumber.get(layer.number);
              const status = row
                ? row.ok
                  ? "merged"
                  : "failed"
                : busy === "merge"
                  ? "merging"
                  : firstFailure
                    ? "stopped"
                    : layer.draft
                      ? "draft"
                      : layer.state !== "open"
                        ? layer.state
                        : "ready";
              return (
                <li key={layer.number} className="pull-stack-step" data-status={status}>
                  <span className="pull-stack-step-index">{index + 1}.</span>
                  <button type="button" className="pull-stack-step-link" onClick={() => onOpen?.(layer.number)}>
                    #{layer.number}
                  </button>
                  <span className="pull-stack-step-branch muted">
                    {layer.head} → {layer.base}
                  </span>
                  <span className="pull-stack-step-status">
                    {status === "merged" ? <><Check size={12} aria-hidden /> Merged</> : null}
                    {status === "failed" ? <><X size={12} aria-hidden /> Failed{row?.message ? `: ${row.message}` : ""}</> : null}
                    {status === "merging" ? "Merging…" : null}
                    {status === "stopped" ? "Stopped" : null}
                    {status === "draft" ? "Draft" : null}
                    {status === "ready" ? "Ready" : null}
                    {status !== "merged" && status !== "failed" && status !== "merging" && status !== "stopped" && status !== "draft" && status !== "ready" ? status : null}
                  </span>
                </li>
              );
            })}
          </ol>
          {!plan.ok ? (
            <p className="pull-stack-plan-error" role="alert">
              {plan.reason}
            </p>
          ) : null}
          <div className="pull-stack-plan-actions">
            <Button small disabled={!plan.ok || busy !== null} onClick={() => void runOrderedMerge()}>
              {busy === "merge" ? "Merging stack…" : "Confirm ordered merge"}
            </Button>
            <Button small tone="quiet" disabled={busy !== null} onClick={cancelOrderedPlan}>
              Cancel
            </Button>
          </div>
        </div>
      ) : null}
    </nav>
  );
}
