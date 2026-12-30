import { Focus, Plus, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { viewportBounds } from "../../ui/usePopover";
import type { PointChatAction, PointChatView } from "./model";

type Sheet = "choose" | "discard" | number | null;
type Props = { view: PointChatView; act: (action: PointChatAction) => void; onUnsentChange?: (hasUnsent: boolean) => void };

const FOCUS_RING_CLEARANCE = 4;

function parseScrollMargin(value: string): number {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : 0;
}

function findScrollContainer(target: HTMLElement): HTMLElement | null {
  let parent = target.parentElement;
  while (parent) {
    if (parent.classList.contains("pc-window")) return parent;
    const { overflowY } = getComputedStyle(parent);
    if ((overflowY === "auto" || overflowY === "scroll") && parent.scrollHeight > parent.clientHeight) {
      return parent;
    }
    parent = parent.parentElement;
  }
  return null;
}

function isOutsideScrollport(target: HTMLElement, scroller: HTMLElement): boolean {
  const containerRect = scroller.getBoundingClientRect();
  const targetRect = target.getBoundingClientRect();
  if (containerRect.height <= 0 || targetRect.height <= 0) return false;
  const { scale } = viewportBounds();
  const style = getComputedStyle(target);
  const topMargin = Math.max(FOCUS_RING_CLEARANCE, parseScrollMargin(style.scrollMarginTop)) * scale;
  const bottomMargin = Math.max(FOCUS_RING_CLEARANCE, parseScrollMargin(style.scrollMarginBottom)) * scale;
  const viewTop = containerRect.top + scroller.clientTop * scale;
  const viewBottom = scroller.clientHeight > 0
    ? Math.min(containerRect.bottom, viewTop + scroller.clientHeight * scale)
    : containerRect.bottom;
  return targetRect.top - topMargin < viewTop || targetRect.bottom + bottomMargin > viewBottom;
}

export function revealControl(target: HTMLElement | null): void {
  if (!target) return;
  const scroller = findScrollContainer(target);
  if (scroller && !isOutsideScrollport(target, scroller)) return;
  target.scrollIntoView?.({ block: "nearest" });
}

export function focusPanelControl(target: HTMLElement | null, fallback?: HTMLElement | null): void {
  const el = target ?? fallback ?? null;
  if (!el) return;
  el.focus({ preventScroll: true });
  if (target) revealControl(target);
}

function isFocusDropped(container: HTMLElement | null): boolean {
  const active = document.activeElement;
  if (!active || active === document.body || active === document.documentElement || active === container) {
    return true;
  }
  return !!container?.contains(active) && active instanceof HTMLElement && "disabled" in active && Boolean((active as HTMLButtonElement).disabled);
}

function focusRecoveryTarget(node: HTMLElement): HTMLElement | null {
  return (
    node.querySelector<HTMLElement>("[data-initial]:not(:disabled), textarea:not(:disabled), [data-selection-retry]:not(:disabled)") ??
    node.querySelector<HTMLElement>("button:enabled")
  );
}

function pendingStatusLabel(kind: PointChatAction["kind"] | null): string {
  switch (kind) {
    case "send": return "Sending…";
    case "draft": return "Adding to draft…";
    case "add":
    case "replace": return "Selecting…";
    case "remove": return "Removing selection…";
    case "choose": return "Updating conversation…";
    case "text": return "Updating selection…";
    case "retry": return "Retrying…";
    default: return "Working…";
  }
}

export function Panel({ view, act, onUnsentChange }: Props) {
  const [question, setQuestion] = useState(view.prompt ?? "");
  const [sheet, setSheet] = useState<Sheet>(null);
  const panel = useRef<HTMLElement>(null);
  const [pending, setPending] = useState(false);
  const [pendingKind, setPendingKind] = useState<PointChatAction["kind"] | null>(null);
  const { phase, picks, destinations, selected } = view;
  const busy = view.busy || pending;
  const busyLabel = pendingStatusLabel(pendingKind);
  function submit(action: PointChatAction) {
    setPending(true);
    setPendingKind(action.kind);
    act(action);
  }
  const destination = destinations[selected];
  const editing = phase === "edit" || phase === "expired";
  const hasRetryWork = phase === "retry" && (Boolean((view.prompt ?? question).trim()) || picks.length > 0);
  const hasUnsent = (editing && (Boolean(question) || picks.length > 0)) || hasRetryWork;
  const reason = destination?.reason;
  const blocked = busy || !destination || !!reason || !picks.length;
  const canSend = !blocked && view.canSend !== false && !!question.trim();

  useEffect(() => {
    onUnsentChange?.(hasUnsent);
  }, [hasUnsent, onUnsentChange]);

  useEffect(() => {
    setPending(false);
    if (!view.busy) setPendingKind(null);
    if (view.prompt === "") setQuestion("");
    if (view.confirm) setSheet("discard");
    else if (!editing || view.phase === "expired") setSheet(null);
  }, [view, editing]);

  useEffect(() => {
    const node = panel.current;
    const focus = node?.querySelector<HTMLElement>("[data-initial]:not(:disabled), textarea:not(:disabled)") ??
      node?.querySelector<HTMLElement>("button:enabled") ?? null;
    focusPanelControl(focus, node);
  }, [sheet, phase, view.collapsed]);

  // Restore focus when an action, selection change, or recovery unmounts or disables the active control.
  useEffect(() => {
    const node = panel.current;
    if (!node) return;
    if (busy) {
      if (typeof sheet === "number") revealControl(node.querySelector<HTMLElement>("[data-initial]"));
      return;
    }
    if (!isFocusDropped(node)) return;
    focusPanelControl(focusRecoveryTarget(node));
  }, [busy, view, sheet]);

  function dismiss() {
    if (sheet !== null) return setSheet(null);
    if ((editing && (question || picks.length)) || hasRetryWork) return setSheet("discard");
    act({ kind: editing ? "discard" : "cancel" });
  }

  function pickAction(kind: "replace" | "remove" | "choose", index: number) {
    setSheet(null);
    submit({ kind, index });
  }

  function body() {
    if (sheet === "discard") return <>
      <h3>{phase === "retry" ? "Discard this unsent message?" : "Discard this question and selection?"}</h3>
      <p>{phase === "retry" ? "Delivery wasn’t confirmed. Closing now discards your draft and retry." : "Your original draft stays unchanged."}</p>
      <footer>
        <button disabled={busy} onClick={() => act({ kind: "discard" })}>Discard</button>
        <button data-initial className="pc-primary" onClick={dismiss}>{phase === "retry" ? "Keep" : "Keep editing"}</button>
      </footer>
    </>;
    if (phase === "expired") return <>
      <h3>Selection expired</h3>
      <p>Choose the area again to include it in your message.</p>
      {busy && <p role="status">{busyLabel}</p>}
      <footer><button onClick={dismiss}>Cancel</button>
        <button className="pc-primary" disabled={busy} onClick={() => submit({ kind: "add" })}>Retake</button></footer>
    </>;
    if (phase !== "edit") return <Result view={{ ...view, busy, prompt: view.prompt ?? question }} act={submit} onClose={dismiss} busyLabel={busyLabel} />;
    if (!picks.length && view.error) return <>
      <h3>{destinations.length ? "Selection unavailable" : "Choose a project"}</h3>
      <p role="alert">{view.error}</p>
      {busy && <p role="status">{busyLabel}</p>}
      <footer>
        <button onClick={dismiss}>Cancel</button>
        {destinations.length ? <>
          <button onClick={() => act({ kind: "open_settings" })}>Set up Point and Chat</button>
          <button data-selection-retry className="pc-primary" disabled={busy} onClick={() => submit({ kind: "add" })}>Try again</button>
        </> : <button className="pc-primary" onClick={() => act({ kind: "open_thread" })}>Open in Orbyn</button>}
      </footer>
    </>;
    if (sheet === "choose") return <>
      <h3>Choose a conversation</h3>
      <div className="pc-list">{destinations.map(({ label, reason }, index) =>
        <button key={index} aria-pressed={index === selected} disabled={busy || !!reason}
          onClick={() => pickAction("choose", index)}>{label}{reason && <small>{reason}</small>}</button>)}</div>
      <footer><button onClick={dismiss}>Cancel</button></footer>
    </>;
    if (typeof sheet === "number") {
      const pick = picks[sheet];
      if (pick) return <>
        <h3>{pick.label}</h3>
        {localImage(pick.image) && (
          <img
            className="pc-preview"
            src={pick.image}
            alt={pick.label}
            onLoad={() => {
              const active = document.activeElement;
              if (active instanceof HTMLElement && active !== panel.current && panel.current?.contains(active)) {
                revealControl(active);
              }
            }}
          />
        )}
        <p>{pick.text && view.includeText !== false ? "Selected text" : "Image only"}</p>
        {pick.text && view.includeText !== false && <p>{pick.text}</p>}
        {busy && <p role="status">{busyLabel}</p>}
        <footer>
          {pick.text && view.includeText !== false &&
            <button disabled={busy} onClick={() => submit({ kind: "text", enabled: false })}>Remove text</button>}
          <button disabled={busy} onClick={() => pickAction("replace", sheet)}>Replace</button>
          <button disabled={busy} onClick={() => pickAction("remove", sheet)}>Remove</button>
          <button data-initial className="pc-primary" onClick={dismiss}>Done</button>
        </footer>
      </>;
    }
    const hasPicks = picks.length > 0;
    const statusText = [
      picks.length > 1 ? `${picks.length} selections` : "",
      destination?.notice?.trim() ?? "",
    ].filter(Boolean).join(" · ");
    return <>
      <div className="pc-actions">
        {picks.map(({ label, image }, index) => <span key={index} className="pc-chip">
          <button aria-label={label} onClick={() => setSheet(index)}>
            {localImage(image) ? <img alt="" src={image} /> : <Focus size={14} />}{label}
          </button>
          <button disabled={busy} aria-label={`Remove ${label}`} onClick={() => pickAction("remove", index)}><X size={14} /></button>
        </span>)}
        <button className="pc-plain" disabled={busy || view.canAdd === false} onClick={() => submit({ kind: "add" })}>
          <Plus size={14} />{hasPicks ? "Add another" : "Add selection"}
        </button>
        <button className="pc-end" onClick={dismiss}>Cancel</button>
      </div>
      {!hasPicks && <p>Add a selection to send or add to draft. Your question stays here.</p>}
      <textarea value={question} readOnly={busy} aria-label="Question" placeholder="Ask about this selection…"
        maxLength={120000} onChange={(event) => setQuestion(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
          event.preventDefault();
          if (canSend && !event.repeat) submit({ kind: "send", prompt: question });
        }} />
      {view.expiring && hasPicks && (
        <div>
          <p role="status">
            {picks.length === 1
              ? `${picks[0]!.label} expires in 1 minute.`
              : `All ${picks.length} selections expire in 1 minute. Choose one to replace:`}
          </p>
          <div className="pc-actions">
            {picks.map(({ label }, index) => (
              <button key={index} disabled={busy} onClick={() => pickAction("replace", index)}>
                Retake {label}
              </button>
            ))}
          </div>
        </div>
      )}
      {busy && <p role="status">{busyLabel}</p>}
      {(view.error || reason) && <p role="alert">{view.error || reason}</p>}
      <div className="pc-actions">
        <button className="pc-plain pc-dest" disabled={busy} onClick={() => setSheet("choose")}>
          {destination?.label ?? "Choose a conversation"} ▾
        </button>
        <button className="pc-end" disabled={blocked || view.canDraft === false}
          onClick={() => submit({ kind: "draft", prompt: question })}>Add to draft</button>
        <button className="pc-primary" disabled={!canSend} onClick={() => submit({ kind: "send", prompt: question })}>Send</button>
      </div>
      {statusText && <small role={busy || (view.expiring && hasPicks) ? undefined : "status"}>{statusText}</small>}
    </>;
  }

  return <main ref={panel} tabIndex={-1} aria-label="Point and Chat" className="pc-card"
    onKeyDown={(event) => {
      if (event.key === "Escape" && !event.nativeEvent.isComposing && !event.repeat) {
        event.preventDefault();
        dismiss();
      }
    }}>{body()}</main>;
}

function localImage(url?: string) {
  return url && /^data:image\/(png|jpeg|webp);base64,/.test(url);
}

function Result({ view, act, onClose, busyLabel }: Props & { onClose: () => void; busyLabel: string }) {
  const audience = view.destinations[view.selected]?.label;
  const retry = view.phase === "retry";
  const approval = view.phase === "approval";
  const terminal = view.status ?? "Reply";
  const status = approval ? "Needs approval" : view.phase === "reply" ? terminal : "Working";
  if (view.collapsed && !retry) return <button onClick={() => act({ kind: "expand" })}>
    {audience} · {status}
  </button>;
  const hasPrompt = Boolean(view.prompt?.trim());
  return <>
    <h3>{audience}</h3>
    {hasPrompt && <p className="pc-question">{view.prompt}</p>}
    {retry ? <>
      <p role="alert">{view.error ?? view.message ?? "Couldn’t confirm delivery."}</p>
      {view.busy && <p role="status">{busyLabel}</p>}
    </> :
      <div role="status"><b>{status}</b><p>{view.message ?? (approval && "Review the requested action in the conversation.")}</p></div>}
    <footer>
      <button onClick={onClose}>Close</button>
      {!retry && <button onClick={() => act({ kind: "collapse" })}>Collapse</button>}
      <button className={retry ? "" : "pc-primary"} onClick={() => act({ kind: "open_thread" })}>
        {retry ? "Open in Orbyn" : approval ? "Review request" : "Open thread"}
      </button>
      {retry && <button data-initial disabled={view.busy} className="pc-primary" onClick={() => act({ kind: "retry" })}>Try again</button>}
    </footer>
  </>;
}
