import { Smartphone } from "lucide-react";
import { useRef, useState } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import { NativeButton, StatusPill, ToggleSwitch } from "../../../ui/native";
import { plain } from "../model";
import { agentApi, type AgentDeviceDecision, type AgentDeviceGrant, type AgentDeviceRequest } from "../agentApi";
import { useAgentAccess } from "./useAgentAccess";
import "./agent.css";

const OFF = "Off. Agents cannot use devices.";
const ON = "On. An agent can use a device when a run asks.";
const PLANNED = "Agent access is not available on this service yet; it always stays off.";

/** The service's own sentence, never replaced by generic copy; an empty or non-Error failure gets the caller's fallback. */
const serviceMessage = (error: unknown, fallback: string): string => {
  const said = error instanceof Error ? plain(error.message, 200) : "";
  return said || fallback;
};

/**
 * The person's own switch (H27). It reads the real `GET /api/devices/agent-access` when it opens and on focus or a visible
 * tab. Off is the default; reading the state never turns it on, and only this switch's click asks the service to. The switch
 * shows the service's `enabled`, so it stays off until the service says the pinned install exists. A 404 read is an older
 * service and draws the Planned note. A refusal, or an off state that carries a reason, is shown as the service's sentence.
 */
export function AgentAccessSetting() {
  const read = useAgentAccess();
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  // One click, one write: the state disables the button, and this ref also stops a second click in the same tick.
  const writing = useRef(false);
  const data = read.status === "ready" ? read.data : null;
  const state = data?.state ?? null;
  const planned = data?.planned === true;
  const enabled = state?.enabled === true;
  const canWrite = canSendPersonKey();
  const status = planned ? PLANNED : enabled ? ON : OFF;
  const reason = state && !state.enabled ? state.reason ?? "" : "";
  const notice = failure
    || (read.status === "error" ? plain(read.error.message, 200) : "")
    || reason;

  const toggle = async () => {
    if (writing.current || busy || planned || read.status !== "ready" || !canWrite) return;
    writing.current = true;
    setBusy(true);
    setFailure("");
    try {
      const answer = await agentApi().setAccess(!enabled);
      // The answer is the state read back, so the switch draws what the service says, not the value that was asked for.
      read.setData({ state: answer, planned: false });
    } catch (error) {
      setFailure(serviceMessage(error, "Couldn’t change agent access."));
    } finally {
      writing.current = false;
      setBusy(false);
    }
  };

  return (
    <section className="ag-access" aria-label="Agent access">
      <div className="ag-access-head">
        {canWrite ? (
          <ToggleSwitch
            className="ag-toggle"
            checked={enabled}
            onChange={() => void toggle()}
            label="Let agents use devices"
            description="Agents can open a device, tap, type and take screenshots. They cannot install apps or change device settings without asking."
            disabled={busy || planned || read.status !== "ready"}
          />
        ) : (
          <div className="ag-access-label">
            <b>Let agents use devices</b>
            <p className="ag-note">Agents can open a device, tap, type and take screenshots. They cannot install apps or change device settings without asking.</p>
          </div>
        )}
      </div>
      <p className="ag-status" role="status">
        {planned ? <><StatusPill tone="idle" label="Unavailable" /> <span>{PLANNED}</span></> : <span>{status}</span>}
      </p>
      {notice ? <p className="ag-error" role="alert">{notice}</p> : null}
    </section>
  );
}

/**
 * One agent's request to use one device. It waits for an answer and never grants anything by being drawn: Deny,
 * Allow once and Allow for this thread are the only paths, and a page that cannot send the person key draws none of
 * them. The Planned state keeps the three paths but disables them.
 */
export function AgentPermissionCard({ request, onAnswer, planned = false, busy = false, mirrored = false }: {
  request: AgentDeviceRequest;
  onAnswer(decision: AgentDeviceDecision): void;
  planned?: boolean;
  busy?: boolean;
  mirrored?: boolean;
}) {
  const canWrite = canSendPersonKey();
  return (
    <div className="ag-ask" role="group" aria-label="Device permission request">
      <StatusPill tone="waiting" label="Needs you" />
      <p className="ag-question">
        Let <b>{plain(request.agent, 60)}</b> use the <b>{plain(request.device, 60)}</b> simulator?
      </p>
      {mirrored ? <p className="ag-mirror">Same request · mirrored in thread</p> : null}
      <p className="ag-why">It can open the device, tap, type and take screenshots. It cannot install apps without asking again.</p>
      <div className="ag-actions">
        {planned ? <StatusPill tone="idle" label="Unavailable" /> : null}
        {canWrite ? (
          <>
            <NativeButton size="sm" variant="ghost" disabled={planned || busy} onClick={() => onAnswer("deny")}>Deny</NativeButton>
            <NativeButton size="sm" variant="secondary" disabled={planned || busy} onClick={() => onAnswer("once")}>Allow once</NativeButton>
            <NativeButton size="sm" variant="primary" disabled={planned || busy} onClick={() => onAnswer("thread")}>Allow for this thread</NativeButton>
          </>
        ) : null}
      </div>
    </div>
  );
}

/**
 * The thread header's running-as chip (device-agent-permission-granted). Its tooltip says who and until when. It is
 * shown only while a grant exists; clicking it opens the Device tab. Nothing here changes the grant.
 */
export function AgentDeviceChip({ grant, onOpen }: { grant: AgentDeviceGrant; onOpen(): void }) {
  const until = grant.scope === "thread" ? "this thread" : "this once";
  return (
    <button
      type="button"
      className="ag-chip"
      aria-label="Device"
      title={`${plain(grant.agent, 60)} · ${until}`}
      onClick={onOpen}
    >
      <Smartphone size={12} strokeWidth={1.5} aria-hidden />
      Device
    </button>
  );
}
