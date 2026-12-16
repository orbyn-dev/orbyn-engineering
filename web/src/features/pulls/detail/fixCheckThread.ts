import type { EngineStatus, PullCheck } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { reviewChatChoice } from "./sections/reviewChatChoice";
import { threadApi } from "../api";

/** Builds the initial prompt describing a failing PR check for a new thread. */
export function failingCheckPrompt({
  number,
  pullTitle,
  check,
  repoId,
  projectId,
}: {
  number: number;
  pullTitle?: string;
  check?: PullCheck;
  repoId?: string;
  projectId: string;
}): string {
  const header = pullTitle
    ? `Fix the failing check on pull request #${number} (${pullTitle}).`
    : `Fix the failing check on pull request #${number}.`;
  const lines = [header];
  if (check) lines.push(`Check: ${check.name}`);
  if (check?.description) lines.push(`Failure summary: ${check.description}`);
  if (check?.url) lines.push(`Log: ${check.url}`);
  if (repoId && repoId !== projectId) lines.push(`Repository: ${repoId}`);
  return lines.join("\n");
}

/** Creates a thread pre-seeded in its composer with a failing PR check's context and navigates to it without sending. */
export async function fixCheckInThread({
  projectId,
  repoId,
  number,
  pullTitle,
  check,
  engines,
  refreshAll,
  pushToast,
}: {
  projectId: string;
  repoId?: string;
  number: number;
  pullTitle?: string;
  check?: PullCheck;
  engines: EngineStatus[] | null;
  refreshAll(): Promise<void>;
  pushToast(text: string): void;
}): Promise<void> {
  const title = check ? `Fix ${check.name} on #${number}` : `Fix failing checks on #${number}`;
  const prompt = failingCheckPrompt({ number, pullTitle, check, repoId, projectId });
  try {
    const choice = await reviewChatChoice(projectId, engines, pushToast);
    if (!choice) return;
    const thread = await threadApi.createThread({
      project_id: projectId,
      ...choice,
      title,
      worktree: null,
      skill_profile: null,
    });
    useUi.getState().setDraft(thread.id, prompt);
    useWorkspace.getState().putThread(thread);
    await refreshAll();
    navigate({ name: "thread", id: thread.id });
  } catch (failure) {
    pushToast(`Couldn't start a thread. ${toFailure(failure).message}`);
  }
}
