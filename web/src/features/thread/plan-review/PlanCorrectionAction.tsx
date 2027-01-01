import { Bookmark, ListChecks } from "lucide-react";
import { createContext, useContext, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { NETWORK_ERROR } from "../../../api/client";
import { canSendPersonKey } from "../../../api/personKey";
import { connectionKind, useConnection } from "../../../product/state/connection";
import { eligiblePlanThread } from "../../../product/state/planStep";
import { parseRoute, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { IconButton } from "../../../ui/controls";
import { AddMemoryDialog, createMemory } from "../../memory";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";
import { useThreadOfTimeline } from "../timeline/timelineThread";

type Scope = { threadId: string; project: string };
type Kind = "correction" | "memory";
type Action = Scope & { open(kind: Kind, text: string, opener: HTMLButtonElement): void };
type Origin = Scope & {
  kind: Kind;
  opener: HTMLButtonElement;
  root: HTMLElement | null;
  key?: string;
};
const MessageAction = createContext<Action | null>(null);

function validScope(scope: Scope) {
  const route = parseRoute(window.location.hash);
  const connection = useConnection.getState();
  const state = useWorkspace.getState();
  return route.name === "thread" && route.id === scope.threadId && !connection.remote &&
    canSendPersonKey() && (eligiblePlanThread(state, scope.threadId) === scope.project || cachedScope(state, scope));
}

function current(scope: Scope) {
  const connection = useConnection.getState();
  return !connectionKind(connection) && validScope(scope) &&
    eligiblePlanThread(useWorkspace.getState(), scope.threadId) === scope.project;
}

// Dialog normally restores its opener. A windowed row may have been replaced
// while editing, so resolve the same message within the original transcript.
function restoreFocus(origin: Origin) {
  if (!current(origin) || document.querySelector("dialog[open]")) return;
  const { opener, root, key, kind } = origin;
  const active = document.activeElement;
  if (active && active !== document.body && active !== root && !active.matches("[data-page-title]")) return;
  const row = key && root?.isConnected
    ? Array.from(root.querySelectorAll<HTMLElement>("[data-message-key]")).find((node) => node.dataset.messageKey === key)
    : null;
  const target = opener.isConnected ? opener : row?.querySelector<HTMLElement>(`[data-message-action="${kind}"]`);
  if (target) target.focus({ preventScroll: true });
  else if (root?.isConnected) root.focus({ preventScroll: true });
}

// Only a transport failure can preserve an already open local preview. Reuse
// the full eligibility check on the retained data, without authorizing writes.
function cachedScope(state: ReturnType<typeof useWorkspace.getState>, scope: Scope) {
  const catalog = state.threadIds[scope.project];
  if (!catalog) return false;
  const failures = [state.projects.error, catalog.error].filter((error) => error !== null);
  if (!failures.length || !failures.every((error) => error.status === 0 && error.code === NETWORK_ERROR)) return false;
  return eligiblePlanThread({
    ...state,
    projects: { ...state.projects, error: null },
    threadIds: { ...state.threadIds, [scope.project]: { ...catalog, error: null } },
  }, scope.threadId) === scope.project;
}

/** Own drafts above the windowed rows. Losing the actual session scope discards them. */
export function PlanCorrectionProvider({ children }: { children: ReactNode }) {
  const threadId = useThreadOfTimeline();
  const route = useRoute();
  const [message, setMessage] = useState<(Origin & { text: string; projectName: string }) | null>(null);
  const returnTo = useRef<Origin | null>(null);
  useLayoutEffect(() => {
    const origin = returnTo.current;
    returnTo.current = null;
    if (!message && origin) restoreFocus(origin);
  }, [message]);
  const project = useWorkspace((state) => {
    const id = threadId && eligiblePlanThread(state, threadId);
    if (id) return state.projects.data?.find((item) => item.id === id);
    return message && message.threadId === threadId && cachedScope(state, message)
      ? "cached" as const : undefined;
  });
  const connection = useConnection((state) => state.remote ? "remote" : connectionKind(state));
  const allowed = connection !== "remote" && canSendPersonKey() && route.name === "thread" && route.id === threadId;
  const projectId = project === "cached" ? message?.project : project?.id;
  const action = useMemo<Action | null>(() => {
    if (!allowed || connection || !project || project === "cached" || !threadId) return null;
    const scope = { threadId, project: project.id };
    return { ...scope, open(kind, text, opener) {
      if (current(scope)) setMessage({
        ...scope, kind, text, opener, projectName: project.name,
        key: opener.closest<HTMLElement>("[data-message-key]")?.dataset.messageKey,
        root: opener.closest<HTMLElement>(".transcript"),
      });
    } };
  }, [allowed, connection, project, threadId]);
  // A failed POST or temporary outage can mark the connection down. Keep edits
  // locally through that outage, but never carry the draft to another project,
  // thread or device.
  const visible = allowed && message && message.threadId === threadId && message.project === projectId;
  if (message && !visible) setMessage(null);
  const close = () => {
    if (message && current(message)) {
      const { threadId, project, kind, opener, root, key } = message;
      returnTo.current = { threadId, project, kind, opener, root, key };
    }
    setMessage((last) => last === message ? null : last);
  };
  return <MessageAction value={action}>
    {children}
    {message && visible && project && createPortal(
      message.kind === "memory" ? <AddMemoryDialog
        projects={[{ id: message.project, name: project === "cached" ? message.projectName : project.name }]}
        defaultProjectId={message.project}
        unavailable={!action}
        messageText={message.text}
        onClose={close}
        onSave={async (input) => {
          if (!current(message) || (input.scope === "project" && input.project_id !== message.project)) {
            throw new Error("Memory unavailable");
          }
          await createMemory(input);
          if (current(message)) useUi.getState().pushToast("Memory saved", "done");
        }}
      /> : <SessionPlanDialog threadId={message.threadId}
        correction={{ text: message.text, current: () => current(message), canReview: () => validScope(message), unavailable: !action }}
        onClose={close} />,
      document.body,
    )}
  </MessageAction>;
}

export function SavedMessageActions({ text, role }: { text: string; role: "user" | "assistant" }) {
  const threadId = useThreadOfTimeline();
  const action = useContext(MessageAction);
  if (!threadId || action?.threadId !== threadId) return null;
  return <>
    {role === "user" && <IconButton label="Revise plan from message" aria-haspopup="dialog"
      data-message-action="correction" onClick={(event) => action.open("correction", text, event.currentTarget)}>
      <ListChecks size={14} aria-hidden />
    </IconButton>}
    <IconButton label="Save as memory" aria-haspopup="dialog" data-message-action="memory"
      onClick={(event) => action.open("memory", text, event.currentTarget)}>
      <Bookmark size={14} aria-hidden />
    </IconButton>
  </>;
}
