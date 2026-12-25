import type { SessionPlanState } from "../../../../generated/SessionPlanState";
import { AWAKE, registerRefresh, topics } from "../../../../lib/dataRefresh";
import { onSessionPlanChanged, readChatHint, readSessionPlan } from "../../api";
import { createThreadRead } from "./threadRead";

const usePlan = createThreadRead<SessionPlanState>(
  (id, signal, fresh, project) => readChatHint(
    JSON.stringify(["session-follow", project, id]),
    () => readSessionPlan(id, signal, { share: !fresh }),
    (state) => !state.plan,
    () => ({ revision: 0, plan: null }),
    signal,
    fresh,
  ),
  (id, invalidate) => {
    const stopEvents = registerRefresh(topics(AWAKE, `session_plan:${id}`, `session-plan:${id}`), invalidate);
    const stopEdits = onSessionPlanChanged((changed) => { if (changed === id) invalidate(); });
    return () => { stopEvents(); stopEdits(); };
  },
);

/** The header, dock and panel share a read. Editors still check the current revision independently. */
export function useSessionPlan(threadId: string, projectId?: string | null) {
  return usePlan(threadId, projectId ?? "");
}
