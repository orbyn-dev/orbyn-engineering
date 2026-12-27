import { useLiveVoiceCallStore, type LiveVoiceCallState } from "../state/liveVoiceCallStore";

type Receipt = NonNullable<LiveVoiceCallState["handoff"]>;
const labels: Record<Receipt["state"], string> = {
  queued: "Queued", held: "On hold", unavailable: "Status unavailable",
  admitted: "Accepted", starting: "Starting", running: "Running",
  awaiting_approval: "Waiting for approval", completed: "Chief turn completed. Check chat for any delegated work.",
  failed: "Failed", cancelled: "Cancelled", interrupted: "Interrupted",
};

async function viewRun(receipt: Receipt) {
  const { openActivityAt } = await import("../../panels");
  const { handoff, sessionId, threadId, chiefChat } = useLiveVoiceCallStore.getState();
  if (chiefChat && sessionId === receipt.session_id && threadId === receipt.thread_id &&
      handoff?.request_id === receipt.request_id && handoff.run_id && handoff.run_id === receipt.run_id) {
    openActivityAt(threadId, handoff.run_id);
  }
}

export function ChiefHandoff() {
  const receipt = useLiveVoiceCallStore(s => s.handoff);
  const chiefChat = useLiveVoiceCallStore(s => s.chiefChat);
  const sessionId = useLiveVoiceCallStore(s => s.sessionId);
  const threadId = useLiveVoiceCallStore(s => s.threadId);
  if (!receipt) return null;
  const canViewRun = Boolean(
    receipt.run_id &&
    chiefChat &&
    sessionId === receipt.session_id &&
    threadId === receipt.thread_id,
  );
  return <section className="lvo-handoff" aria-label="Latest voice request">
    <div className="lvo-title-row">
      <strong className="lvo-caption" role="status">{receipt.state !== "completed" && "Chief of Staff · "}{labels[receipt.state]}</strong>
      {canViewRun && <button type="button" className="lvo-btn" onClick={() => void viewRun(receipt)}>
        View run
      </button>}
    </div>
    <p className="lvo-caption">{receipt.prompt}</p>
  </section>;
}
