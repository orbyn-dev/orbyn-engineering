import { ListChecks } from "lucide-react";
import { createContext, useContext, useMemo, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { canSendPersonKey } from "../../api/personKey";
import { connectionKind, useConnection } from "../../product/state/connection";
import { eligiblePlanThread } from "../../product/state/planStep";
import { parseRoute, useRoute } from "../../product/state/route";
import { useWorkspace } from "../../product/state/workspace";
import { IconButton } from "../../ui/controls";
import { SessionPlanDialog } from "./SessionPlanDialog";
import { useThreadOfTimeline } from "./timelineThread";

type Scope = { threadId: string; project: string };
type Action = Scope & { open(text: string): void };
const Correction = createContext<Action | null>(null);

function current({ threadId, project }: Scope) {
  const route = parseRoute(window.location.hash);
  const connection = useConnection.getState();
  return route.name === "thread" && route.id === threadId && !connection.remote &&
    !connectionKind(connection) && canSendPersonKey() && eligiblePlanThread(useWorkspace.getState(), threadId) === project;
}

/** Own the draft above the windowed rows. Losing the actual session scope discards it. */
export function PlanCorrectionProvider({ children }: { children: ReactNode }) {
  const threadId = useThreadOfTimeline();
  const route = useRoute();
  const project = useWorkspace((state) => threadId && eligiblePlanThread(state, threadId));
  const local = useConnection((state) => !state.remote && !connectionKind(state));
  const [message, setMessage] = useState<(Scope & { text: string }) | null>(null);
  const allowed = local && canSendPersonKey() && route.name === "thread" && route.id === threadId;
  const action = useMemo<Action | null>(() => {
    if (!allowed || !project || !threadId) return null;
    const scope = { threadId, project };
    return { ...scope, open(text) {
      if (current(scope)) setMessage({ ...scope, text });
    } };
  }, [allowed, project, threadId]);
  const visible = message && action && message.threadId === action.threadId && message.project === action.project;
  if (message && !visible) setMessage(null);
  return <Correction value={action}>
    {children}
    {message && visible && createPortal(
      <SessionPlanDialog threadId={message.threadId} correction={{ text: message.text, current: () => current(message) }}
        onClose={() => setMessage(null)} />,
      document.body,
    )}
  </Correction>;
}

export function PlanCorrectionAction({ text }: { text: string }) {
  const threadId = useThreadOfTimeline();
  const action = useContext(Correction);
  if (!threadId || action?.threadId !== threadId) return null;
  return <IconButton label="Revise plan from message" aria-haspopup="dialog" onClick={() => action.open(text)}>
    <ListChecks size={14} aria-hidden />
  </IconButton>;
}
