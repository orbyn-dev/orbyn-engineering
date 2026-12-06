import { Loader2, Pause } from "lucide-react";
import { useEffect, useRef } from "react";
import type { PreviewTab } from "../../../api/types";
import { Button } from "../../../ui/controls";

/** Top banner showing active agent control, user takeover state, and hand-back confirmation (pb-h16-agent-active, pb-h16-handed-back). */
export function AgentControlBanner({
  tab,
  busy,
  disabled,
  onTakeOver,
  onHandBack,
}: {
  tab: PreviewTab;
  busy: boolean;
  disabled: boolean;
  onTakeOver(): void;
  onHandBack(): void;
}) {
  const actionRef = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(false);

  const paused = tab.agent_control === "paused";
  const handedBack = tab.agent_control === "handed_back" && tab.control !== "human";
  const agentActive = tab.agent_control === "active" && tab.control !== "human";

  useEffect(() => {
    if (!busy && restoreFocus.current) {
      restoreFocus.current = false;
      actionRef.current?.focus();
    }
  }, [busy, tab.agent_control]);

  if (!paused && !handedBack && !agentActive) return null;

  const state = paused ? "paused" : handedBack ? "handed-back" : "agent-active";
  const text = paused
    ? "You have control"
    : handedBack
      ? "Handed back. Agent is continuing."
      : "Agent is using Preview";

  const handleAction = (work: () => void) => {
    restoreFocus.current = document.activeElement === actionRef.current;
    work();
  };

  return (
    <div className="browser-agent-banner" data-agent-state={state} data-agent-control={tab.agent_control} role="status" aria-live="polite">
      {paused ? <Pause size={13} aria-hidden /> : <Loader2 size={13} className="spin" aria-hidden />}
      <span className="browser-agent-banner-text">{text}</span>
      {handedBack ? null : (
        <Button
          ref={actionRef}
          small
          tone={paused ? "primary" : "quiet"}
          busy={busy}
          disabled={disabled}
          onClick={() => handleAction(paused ? onHandBack : onTakeOver)}
        >
          {paused ? "Hand back" : "Take over"}
        </Button>
      )}
    </div>
  );
}
