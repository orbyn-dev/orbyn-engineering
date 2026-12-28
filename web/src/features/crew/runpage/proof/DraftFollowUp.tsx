import { useLayoutEffect, useRef, useState } from "react";
import type { FlowFinding } from "../../../../generated/FlowFinding";
import type { FlowRunPage } from "../../../../generated/FlowRunPage";
import { flowApi } from "../../flow/live/api";
import { cleanText } from "../sanitize";
import { isHead } from "../stale";
import { runReceipt } from "../useRunVerify";
import { restoreFollowUp, useFollowUpAvailable, useOpenFollowUp } from "./followUp";

export function DraftFollowUp({ run, item, findingKey }: {
  run: FlowRunPage;
  item: FlowFinding;
  findingKey: string;
}) {
  const available = useFollowUpAvailable(run);
  return <DraftAction key={String(available)} available={available} run={run} item={item} findingKey={findingKey} />;
}

function DraftAction({ available, run, item, findingKey }: {
  available: boolean;
  run: FlowRunPage;
  item: FlowFinding;
  findingKey: string;
}) {
  const openFollowUp = useOpenFollowUp();
  const request = useRef<AbortController | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const restoreFocusRef = useRef(false);
  const [state, setState] = useState<"idle" | "checking" | "unavailable">("idle");

  // A receipt, target or selection change remounts this action. Losing local
  // access must also retire its read even if access returns before it settles.
  useLayoutEffect(() => () => {
    request.current?.abort();
    request.current = null;
  }, []);

  useLayoutEffect(() => {
    if (!restoreFocusRef.current || state !== "unavailable" || !available) return;
    restoreFocusRef.current = false;
    const button = buttonRef.current;
    if (!button || !button.isConnected || button.disabled) return;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active !== button) return;
    button.focus({ preventScroll: true });
  }, [available, state]);

  async function draft(button: HTMLButtonElement) {
    if (!available || request.current) return;
    const controller = new AbortController();
    request.current = controller;
    const hadFocus = document.activeElement === button;
    restoreFocusRef.current = false;
    const location = window.location.href;
    setState("checking");
    try {
      const [detail, fresh] = await Promise.all([
        flowApi.task(run.task, controller.signal),
        flowApi.run(run.task, controller.signal),
      ]);
      if (controller.signal.aborted || !button.isConnected) return;
      if (location !== window.location.href) {
        setState("idle");
        return;
      }
      const matches = detail.findings.filter((finding) => finding.id === item.id);
      if (detail.row.id !== run.task || detail.crew !== run.crew || detail.row.state !== fresh.state
        || !fresh.follow_up || fresh.follow_up.thread_id !== run.follow_up?.thread_id
        || fresh.follow_up.project_id !== run.follow_up?.project_id
        || JSON.stringify(runReceipt(fresh)) !== JSON.stringify(runReceipt(run))
        || matches.length !== 1 || JSON.stringify(matches[0]) !== JSON.stringify(item)) {
        restoreFocusRef.current = hadFocus;
        setState("unavailable");
        return;
      }
      // Cite only recorded identifiers. Never forward a quote, claim, path or
      // command from the reviewer into the editable message.
      const revision = isHead(item.commit) ? " at " + item.commit : "";
      const reference = `Please review finding ${cleanText(item.id, 100)} from ${cleanText(item.lane, 80)} round ${item.round} on task ${cleanText(run.task, 100)}${revision}.`;
      const opened = openFollowUp(fresh, findingKey, reference, button);
      restoreFocusRef.current = !opened && hadFocus;
      setState(opened ? "idle" : "unavailable");
    } catch {
      if (!controller.signal.aborted) {
        restoreFocusRef.current = hadFocus;
        setState("unavailable");
      }
    } finally {
      if (request.current === controller) request.current = null;
    }
  }

  return (
    <div className="rp-evidence-nav">
      <button type="button" className="btn btn-quiet" disabled={!available || state === "checking"}
        ref={(node) => { buttonRef.current = node; restoreFollowUp(run, findingKey, node); }}
        onClick={(event) => void draft(event.currentTarget)}>
        Draft follow-up
      </button>
      {(!available || state === "unavailable") && <span role="status">Follow-up unavailable. Reopen the run and try again.</span>}
    </div>
  );
}
