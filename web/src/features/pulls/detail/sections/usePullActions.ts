import type { EngineStatus } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { navigate } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { reviewChatChoice } from "./reviewChatChoice";
import type { pullsApi, pullsIn } from "../../api";

export interface UsePullActionsArgs {
  projectId: string;
  number: number;
  api: ReturnType<typeof pullsIn>;
  page: boolean;
  engines: EngineStatus[] | null | undefined;
  pushToast: (message: string) => void;
  refreshAll: () => Promise<void>;
  reloadDetail: () => Promise<void> | void;
  reloadExtras: () => Promise<void> | void;
  reloadChecks: () => Promise<void> | void;
}

export function createPullActions({
  projectId,
  number,
  api,
  page,
  engines,
  pushToast,
  refreshAll,
  reloadDetail,
  reloadExtras,
  reloadChecks,
}: UsePullActionsArgs) {
  const run = async (work: Promise<unknown>, done: string, onFailure?: (failure: unknown) => boolean) => {
    try {
      await work;
      pushToast(done);
      void reloadDetail();
      // A merge can delete the branch a checkout was on.
      void useWorkspace.getState().refreshManaged();
      // What the banner and the tab counts read goes stale with the pull request.
      if (page) {
        void reloadExtras();
        void reloadChecks();
      }
    } catch (failure) {
      if (onFailure?.(failure)) return;
      pushToast(`Couldn't do that. ${toFailure(failure).message}`);
    }
  };
  const update = (change: Parameters<typeof pullsApi.update>[2], done: string) => run(api.update(projectId, number, change), done);
  const act = (action: string, done: string) => run(api.action(projectId, number, action), done);
  const work = async () => {
    try {
      const choice = await reviewChatChoice(projectId, engines, pushToast);
      if (!choice) return;
      const thread = await api.work(projectId, number, choice.engine);
      await refreshAll();
      navigate({ name: "thread", id: thread.id });
    } catch (failure) {
      pushToast(`Couldn't start a thread. ${toFailure(failure).message}`);
    }
  };
  const checkout = async (worktree: boolean) => {
    try {
      const done = await api.checkout(projectId, number, worktree);
      pushToast(done.warning ?? `Checked out ${done.branch}`);
    } catch (failure) {
      pushToast(`Couldn't check it out. ${toFailure(failure).message}`);
    }
  };
  return { run, update, act, work, checkout };
}
