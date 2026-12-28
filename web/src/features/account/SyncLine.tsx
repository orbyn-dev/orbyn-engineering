import { Check, CloudOff, Settings } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { navigate } from "../../product/state/route";
import { IconButton } from "../../ui/controls";
import { NativeButton } from "../../ui/native";
import { usePopover, viewportBounds, type ViewportBounds } from "../../ui/usePopover";
import type { AccountView } from "../../generated/AccountView";
import { accountApi } from "./api";
import { Failure } from "./Card";
import { requestConnect } from "./changes";
import { pauseInfo } from "./pauseCopy";
import { NETWORK_TEXT, problemOf } from "./problem";
import { lastSynced, syncLine } from "./syncCopy";
import { useAccount } from "./useAccount";
import "./account.css";

/** The account while it is signed in on this computer; null otherwise, so nothing of it shows. */
export function useSignedInAccount(): { view: AccountView; reload(): void } | null {
  const account = useAccount();
  const view = account.data;
  return view?.available && view.session ? { view, reload: account.reload } : null;
}

/**
 * The Settings list's Account category, with its third answer kept apart: `on` is false until the account read answers, and
 * `known` says whether that false is the service's own "off" or only the read's start value. A page-local note waits on
 * `known`, so a gate that is on elsewhere is never called off while the read is in flight; a failed read stays unknown.
 *
 * `known` waits for this mount's own read, not for any `ready` answer: a revisit draws the answer a previous mount kept,
 * so `ready` alone can be true before this mount has heard anything. The flag is set once the view has left `loading`
 * with no refresh in flight, and a foreground reload cannot satisfy it on its own.
 */
export function useAccountGate(): { on: boolean; known: boolean } {
  const view = useAccount();
  const [settledHere, setSettledHere] = useState(false);
  useEffect(() => {
    if (!settledHere && view.status !== "loading" && !view.refreshing) setSettledHere(true);
  }, [settledHere, view.status, view.refreshing]);
  return { on: view.data?.available === true, known: settledHere && view.status === "ready" };
}

const changes = (count: number) => `${count} ${count === 1 ? "change" : "changes"}`;

function Status({ view }: { view: AccountView }) {
  const line = syncLine(view.sync);
  return (
    <span className="ac-st" data-tone={line.tone}>
      {line.done ? <Check size={12} strokeWidth={1.5} aria-hidden /> : line.tone === "bad" ? <span className="ac-d" aria-hidden /> : view.sync.kind === "offline" ? <CloudOff size={12} strokeWidth={1.5} aria-hidden /> : null}
      {line.label}
    </span>
  );
}

const POPOVER_MARGIN = 8;
const POPOVER_WIDTH = 304;

function syncPopoverStyle(rect: DOMRect, place: "above" | "below", bounds: ViewportBounds) {
  const { scale, width: viewportWidth, height: viewportHeight } = bounds;
  const width = Math.min(POPOVER_WIDTH, Math.max(0, viewportWidth - POPOVER_MARGIN * 2));
  const maxLeft = Math.max(POPOVER_MARGIN, viewportWidth - POPOVER_MARGIN - width);
  const desiredLeft = place === "above" ? rect.left / scale : rect.right / scale - width;
  const left = Math.min(Math.max(POPOVER_MARGIN, desiredLeft), maxLeft);
  return place === "above"
    ? { left, bottom: viewportHeight - rect.top / scale + POPOVER_MARGIN }
    : { left, top: rect.bottom / scale + POPOVER_MARGIN };
}

function SyncPopover({ view, anchor, place, reload, onClose }: { view: AccountView; anchor: HTMLElement; place: "above" | "below"; reload(): void; onClose(): void }) {
  const root = useRef<HTMLDivElement>(null);
  usePopover({ kind: "fields", root, trigger: () => anchor, onClose });
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const sync = view.sync;
  const rect = anchor.getBoundingClientRect();
  const style = syncPopoverStyle(rect, place, viewportBounds());
  const refused = sync.kind === "paused" && (sync.reason === "zone_failed" || sync.reason === "too_large");
  const paused = sync.kind === "paused" && !refused;
  const pause = paused ? pauseInfo(sync, view.deletion_scheduled) : null;
  const offline = sync.kind === "offline";
  const last = lastSynced(sync);
  const act = async (work: () => Promise<void>) => {
    setBusy(true);
    setProblem(null);
    try {
      await work();
      reload();
    } catch (error) {
      setProblem(problemOf(error).kind === "network" ? NETWORK_TEXT : "Couldn’t change sync. Nothing was changed.");
      reload();
    } finally {
      setBusy(false);
    }
  };

  let title = "Up to date";
  let detail = "Your settings are the same on every signed-in computer.";
  if (sync.kind === "not_connected") {
    title = "Not connected";
    detail = "This computer’s settings stay here. Connect them to your account to sync appearance, keybindings and chat and diff preferences.";
  } else if (refused) {
    title = "Couldn’t sync";
    detail = `The server didn’t accept ${changes(Math.max(1, sync.waiting))}. Nothing was lost; it is kept here.`;
  } else if (offline) {
    title = "Offline";
    detail = `No connection. ${changes(sync.waiting)} ${sync.waiting === 1 ? "is" : "are"} saved on this computer and will send when you’re back online.`;
  } else if (paused) {
    title = "Paused";
    detail = pause?.detail ?? "Sync is paused.";
  } else if (sync.kind !== "online" || sync.waiting > 0) {
    title = "Syncing…";
    detail = "Sending or receiving your settings.";
  }
  return createPortal(
    <div ref={root} className="ac-pop" role="dialog" aria-label="Sync" style={style}>
      <h2>Sync</h2>
      <div className="ac-big">{title === "Up to date" ? <Check size={14} strokeWidth={1.5} aria-hidden /> : null}{title}</div>
      <p className="ac-sub">{detail}</p>
      {sync.kind === "not_connected" ? null : (
      <div className="ac-zone">
        <b>Settings</b>
        <span>{sync.waiting} waiting</span>
        <small>
          {refused ? `${changes(Math.max(1, sync.waiting))} couldn’t be sent${last ? ` · last synced ${last}` : ""}` : last ? `Last synced ${last}` : "Not synced yet"}
        </small>
      </div>
      )}
      <div className="ac-acts">
        {pause ? (
          pause.action.kind === "resume" ? (
            <NativeButton variant="secondary" size="sm" disabled={busy || !pause.action.enabled} onClick={() => void act(() => accountApi.resumeSync())}>Resume sync</NativeButton>
          ) : pause.action.kind === "keybindings" ? (
            <NativeButton variant="secondary" size="sm" onClick={() => { onClose(); navigate({ name: "settings", section: "keybindings" }); }}>Open keybindings</NativeButton>
          ) : pause.action.kind === "retry" ? (
            <NativeButton variant="secondary" size="sm" disabled={busy} onClick={() => void act(() => accountApi.syncNow())}>Try again</NativeButton>
          ) : null
        ) : sync.kind === "not_connected" ? (
          <NativeButton size="sm" variant="primary" onClick={() => { onClose(); requestConnect(); navigate({ name: "settings", section: "account" }); }}>Connect settings</NativeButton>
        ) : (
          <>
            <NativeButton variant="secondary" size="sm" disabled={busy || offline} onClick={() => void act(() => accountApi.syncNow())}>
              {refused ? "Try again" : "Sync now"}
            </NativeButton>
            <NativeButton variant="secondary" size="sm" disabled={busy} onClick={() => void act(() => accountApi.pauseSync())}>Pause sync</NativeButton>
          </>
        )}
      </div>
      {problem ? <Failure>{problem}</Failure> : null}
      {pause?.off ? <p className="ac-sub">{pause.off}</p> : null}
      <button type="button" className="ac-lnk" onClick={() => { onClose(); navigate({ name: "settings", section: "account" }); }}>Account settings</button>
    </div>,
    document.body,
  );
}

/** The sidebar footer while signed in: avatar and sync status that opens the popover, and the Settings gear. */
export function SyncFooter({ view, reload, settingsCurrent }: { view: AccountView; reload(): void; settingsCurrent: boolean }) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const line = syncLine(view.sync);
  const email = view.session?.email ?? "";
  return (
    <div className="ac-foot">
      <button
        ref={button}
        type="button"
        className="ac-me"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`Account and sync: ${line.label}`}
        data-on={open || undefined}
        onClick={(event) => {
          // Returning from Settings can leave the sidebar sliding under the first click.
          // Settle its entrance before the popover measures and watches the trigger.
          if (!open) {
            const sidebar = event.currentTarget.closest(".sidebar");
            for (const motion of sidebar?.getAnimations?.() ?? []) {
              if ("transitionProperty" in motion && motion.transitionProperty === "translate") motion.finish();
            }
          }
          setOpen((was) => !was);
        }}
      >
        <span className="ac-avs" aria-hidden>{email.slice(0, 1).toUpperCase()}</span>
        <Status view={view} />
      </button>
      <IconButton label="Settings" pressed={settingsCurrent} onClick={() => navigate({ name: "settings", section: null })}>
        <Settings size={15} strokeWidth={1.5} aria-hidden />
      </IconButton>
      {open && button.current ? <SyncPopover view={view} anchor={button.current} place="above" reload={reload} onClose={() => setOpen(false)} /> : null}
    </div>
  );
}

/** Below the width where the sidebar folds away its footer is hidden too: one icon in the title bar, in the same tone. */
export function SyncTitleButton({ view, reload }: { view: AccountView; reload(): void }) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const line = syncLine(view.sync);
  return (
    <>
      <button
        ref={button}
        type="button"
        className="tbi ac-tbi"
        data-tone={line.tone}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`Sync: ${line.label}`}
        onClick={() => setOpen((was) => !was)}
      >
        {line.done ? <Check size={16} strokeWidth={1.5} aria-hidden /> : line.tone === "bad" ? <span className="ac-d" aria-hidden /> : view.sync.kind === "offline" ? <CloudOff size={16} strokeWidth={1.5} aria-hidden /> : <span className="ac-spin" aria-hidden />}
      </button>
      {open && button.current ? <SyncPopover view={view} anchor={button.current} place="below" reload={reload} onClose={() => setOpen(false)} /> : null}
    </>
  );
}
