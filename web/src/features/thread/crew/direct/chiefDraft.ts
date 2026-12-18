import { chipId, CHIP_EXCERPT_LIMIT } from "../../../../product/composer/composerContext";
import { runHandlers } from "../../../../product/shell/shortcuts";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";

/** The parent conversation a bot pane may address with a quote or a Chief-addressed message. */
export function chiefAddressTarget(parentThreadId: string, projectId: string): boolean {
  const state = useWorkspace.getState();
  const owner = state.threads[parentThreadId];
  if (!owner || state.missingThreads[parentThreadId] || owner.project_removed) return false;
  if (owner.lifecycle?.archived_at) return false;
  if (["side", "subagent", "crew"].includes(owner.lifecycle?.relation ?? "")) return false;
  return owner.project_id === projectId;
}

export interface ChiefDraftInput {
  parentThreadId: string;
  projectId: string;
  botName: string;
  workerThreadId?: string | null;
  /** What the citation chip says, e.g. "U2 · Builder" or "U2 · Builder · excerpt". */
  citation: string;
  /** Text carried into the parent draft; empty for a pure quote. */
  text?: string;
  /** Close the side panel first when it covers the thread (narrow/overlay layouts). */
  closePanel?: boolean;
  /** Navigate when the parent is not the current thread. */
  navigateToParent?: () => void;
}

/**
 * Carries an addressed reference (and optional text) into the Chief draft. Never posts, never edits
 * a bot's own draft and never moves attachments. Returns false when the parent cannot receive it.
 */
export function addToChiefDraft(input: ChiefDraftInput): boolean {
  if (!chiefAddressTarget(input.parentThreadId, input.projectId)) return false;
  const excerpt = input.citation.trim().slice(0, CHIP_EXCERPT_LIMIT);
  if (excerpt) {
    useComposerChips.getState().add(input.parentThreadId, {
      kind: "citation",
      id: chipId(),
      threadId: input.workerThreadId || input.parentThreadId,
      text: excerpt,
    });
  }
  const typed = input.text?.trim() ?? "";
  if (typed) {
    const current = useUi.getState().drafts[input.parentThreadId] ?? "";
    const next = current.trim() ? current.trimEnd() + "\n\n" + typed : typed;
    useUi.getState().setDraft(input.parentThreadId, next);
  }
  if (input.closePanel) useUi.getState().closePanel();
  input.navigateToParent?.();
  requestAnimationFrame(() => {
    runHandlers("composer.focus");
  });
  return true;
}
