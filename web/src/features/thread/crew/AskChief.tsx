import type { Thread } from "../../../api/types";
import { chipId, CHIP_EXCERPT_LIMIT } from "../../../product/composer/composerContext";
import { runHandlers } from "../../../product/shell/shortcuts";
import { navigate, parseRoute } from "../../../product/state/route";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";

export function isHistoricalRecord(thread: Thread | undefined) {
  return ["side", "subagent", "crew"].includes(thread?.lifecycle?.relation ?? "");
}

/** Carry a removable reference into the owner’s draft. Never post or edit its text. */
export function AskChief({ threadId, label, detail, sourceId, projectId }: {
  threadId: string; projectId?: string; label: string; detail?: string | null; sourceId?: string | null;
}) {
  const canAsk = (state: ReturnType<typeof useWorkspace.getState>) => {
    const owner = state.threads[threadId];
    if (!owner || state.missingThreads[threadId] || owner.project_removed || owner.lifecycle?.archived_at || isHistoricalRecord(owner)) return false;
    if (projectId && projectId !== owner.project_id) return false;
    const source = sourceId ? state.threads[sourceId] : undefined;
    return !source || (source.project_id === owner.project_id && source.lifecycle?.parent_thread_id === threadId);
  };
  const enabled = useWorkspace(canAsk);
  const ask = () => {
    if (!canAsk(useWorkspace.getState())) return;
    const text = [label, detail].filter(Boolean).join(" · ").slice(0, CHIP_EXCERPT_LIMIT);
    useComposerChips.getState().add(threadId, { kind: "citation", id: chipId(), threadId: sourceId ?? threadId, text });
    useUi.getState().closePanel();
    const route = parseRoute(window.location.hash);
    if (route.name !== "thread" || route.id !== threadId) navigate({ name: "thread", id: threadId });
    requestAnimationFrame(() => {
      const current = parseRoute(window.location.hash);
      if (current.name === "thread" && current.id === threadId) runHandlers("composer.focus");
    });
  };
  return <Button small tone="quiet" disabled={!enabled} title={enabled ? undefined : "Parent chat unavailable"} onClick={ask}>Ask Chief of Staff</Button>;
}
