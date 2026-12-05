import { Shield } from "lucide-react";
import { useRef, useState } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import { plain } from "../model";
import { agentApi, type AgentDeviceDecision } from "../agentApi";
import { AgentPermissionCard } from "./AgentDevice";
import { useAgentAccess } from "./useAgentAccess";
import "./agent.css";

/** Waiting words of the lead row: the service records the mode as an id (`autopilot_full`); a person reads it as words. */
const modeWords = (mode: string): string =>
  plain(mode, 40).split(/[_\s-]+/).filter(Boolean).map((word) => word.charAt(0).toUpperCase() + word.slice(1)).join(" ");

/**
 * The count the Devices tab shows (frame device-agent-panel-waiting): 1 while the service holds a waiting request and
 * agent access is on, otherwise 0. The service's state carries one request (the newest), so the count never passes 1.
 * With `on` false it reads nothing.
 */
export function useAgentWaiting(on: boolean): number {
  const read = useAgentAccess("devices-tab", on);
  const state = read.status === "ready" && !read.data.planned ? read.data.state : null;
  return state?.enabled === true && state.request !== null ? 1 : 0;
}

/**
 * H27 step 1: the agent's waiting request at the top of the Devices panel, with the same three answers as the thread's
 * card, or the one-line row when the lead path answered. It reads the one access state every surface shares: answering
 * here hands the answered state to the other readers (the thread's card and the tab's count), and answering there
 * reaches here, so one request is never drawn twice. Off, Planned (an older service) and a state with no request draw
 * nothing: the switch owns the off words. `deviceName` turns the grant's device id into the name the list shows.
 */
export function DevicesAgentRequest({ deviceName }: { deviceName(id: string): string }) {
  const read = useAgentAccess("devices-panel");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  // One answer, one write: the state disables the buttons, and this ref also stops a second click in the same tick.
  const writing = useRef(false);
  const state = read.status === "ready" && !read.data.planned ? read.data.state : null;
  const active = state?.enabled === true ? state : null;
  const request = active?.request ?? null;
  const grant = active?.grant ?? null;
  const lead = grant !== null && grant.by === "lead" && grant.scope === "thread" ? grant : null;

  const answer = async (decision: AgentDeviceDecision) => {
    if (!request || writing.current || busy || !canSendPersonKey()) return;
    writing.current = true;
    setBusy(true);
    setFailure("");
    try {
      read.setData({ state: await agentApi().answer(request.id, decision), planned: false });
    } catch (error) {
      setFailure(error instanceof Error ? plain(error.message, 200) || "Couldn’t answer the request." : "Couldn’t answer the request.");
    } finally {
      writing.current = false;
      setBusy(false);
    }
  };

  if (!request && !lead && !failure) return null;
  return (
    <div className="ag-panel">
      {request ? <AgentPermissionCard request={request} onAnswer={(decision) => void answer(decision)} busy={busy} /> : null}
      {lead ? (
        <p className="ag-lead">
          <Shield size={13} aria-hidden />
          <span>
            Lead allowed <b>{plain(deviceName(lead.device), 60)}</b> <span className="ag-t3">for this thread{lead.mode ? ` · ${modeWords(lead.mode)}` : ""} · Agent access is on</span>
          </span>
        </p>
      ) : null}
      {failure ? <p className="ag-error" role="alert">{failure}</p> : null}
    </div>
  );
}
