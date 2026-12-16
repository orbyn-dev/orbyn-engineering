import { Shield } from "lucide-react";
import { useRef, useState } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import { plain } from "../model";
import { agentApi, type AgentAccessState, type AgentDeviceDecision, type AgentDeviceRequest } from "../agentApi";
import { AgentPermissionCard } from "./AgentDevice";
import { useAgentAccess } from "./useAgentAccess";
import "./agent.css";

/** Waiting words of the lead row: the service records the mode as an id (`autopilot_full`); a person reads it as words. */
const modeWords = (mode: string): string =>
  plain(mode, 40).split(/[_\s-]+/).filter(Boolean).map((word) => word.charAt(0).toUpperCase() + word.slice(1)).join(" ");

/** All waiting device requests in oldest-first order, falling back to the single `request` field for older services. */
export function pendingRequests(state: AgentAccessState | null | undefined): AgentDeviceRequest[] {
  if (!state) return [];
  return state.requests?.length ? state.requests : state.request ? [state.request] : [];
}

/**
 * The count the Devices tab shows (frame device-agent-panel-waiting, device-agent-panel-waiting-several): how many
 * requests are waiting while agent access is on, otherwise 0. With `on` false it reads nothing.
 */
export function useAgentWaiting(on: boolean): number {
  const read = useAgentAccess("devices-tab", on);
  const state = read.status === "ready" && !read.data.planned ? read.data.state : null;
  return state?.enabled === true ? pendingRequests(state).length : 0;
}

/**
 * H27 step 1: the agent's waiting requests at the top of the Devices panel (oldest first), with the same three answers
 * as the thread's card, or the one-line row when the lead path answered. It reads the one access state every surface
 * shares: answering here hands the answered state to the other readers (the thread's card and the tab's count), and
 * answering there reaches here, so one request is never drawn twice. Off, Planned (an older service) and a state with
 * no request draw nothing: the switch owns the off words. `deviceName` turns the grant's device id into the name the
 * list shows.
 */
export function DevicesAgentRequest({ deviceName }: { deviceName(id: string): string }) {
  const read = useAgentAccess("devices-panel");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [failure, setFailure] = useState("");
  // One answer, one write: the state disables the buttons, and this ref also stops a second click in the same tick.
  const writing = useRef(false);
  const state = read.status === "ready" && !read.data.planned ? read.data.state : null;
  const active = state?.enabled === true ? state : null;
  const requests = pendingRequests(active);
  const grant = active?.grant ?? null;
  const lead = grant !== null && grant.by === "lead" && grant.scope === "thread" ? grant : null;

  const answer = async (id: string, decision: AgentDeviceDecision) => {
    if (writing.current || busyId !== null || !canSendPersonKey()) return;
    writing.current = true;
    setBusyId(id);
    setFailure("");
    try {
      read.setData({ state: await agentApi().answer(id, decision), planned: false });
    } catch (error) {
      setFailure(error instanceof Error ? plain(error.message, 200) || "Couldn’t answer the request." : "Couldn’t answer the request.");
    } finally {
      writing.current = false;
      setBusyId(null);
    }
  };

  if (requests.length === 0 && !lead && !failure) return null;
  return (
    <div className="ag-panel">
      {requests.map((req) => (
        <AgentPermissionCard
          key={req.id}
          request={req}
          mirrored
          busy={busyId === req.id}
          onAnswer={(decision) => void answer(req.id, decision)}
        />
      ))}
      {lead ? (
        <p className="ag-lead">
          <Shield size={13} strokeWidth={1.5} aria-hidden />
          <span>
            Lead allowed <b>{plain(deviceName(lead.device), 60)}</b> <span className="ag-t3">for this thread{lead.mode ? ` · ${modeWords(lead.mode)}` : ""} · Agent access is on</span>
          </span>
        </p>
      ) : null}
      {failure ? <p className="ag-error" role="alert">{failure}</p> : null}
    </div>
  );
}
