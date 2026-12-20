import { Loader2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { AccountView } from "../../generated/AccountView";
import { Dialog } from "../../ui/Dialog";
import { NativeButton } from "../../ui/native";
import { accountApi } from "./api";
import { Failure } from "./Card";
import { ConfirmItsYou } from "./ConfirmItsYou";
import { NETWORK_TEXT, problemOf } from "./problem";
import { useVisibilityPoll } from "./useCountdown";
import { useShellLive } from "../../lib/dataRefresh";

const changes = (count: number) => `${count} settings ${count === 1 ? "change" : "changes"}`;

function Lists({ stops }: { stops: string[] }) {
  return (
    <div className="ac-two">
      <div>
        <b>Stays on this computer</b>
        <ul>
          <li>Threads, projects and the Crew ledger</li>
          <li>Your settings (kept as they are)</li>
          <li>Provider sign-ins</li>
        </ul>
      </div>
      <div>
        <b>Stops</b>
        <ul>{stops.map((line) => <li key={line}>{line}</li>)}</ul>
      </div>
    </div>
  );
}

/** How long "Sync now, then sign out" waits for the upload before it says it could not finish. */
export const SYNC_WAIT_MS = 15_000;

type Phase = "ask" | "syncing" | "stuck" | "failed";

/** Sign out of this computer. Needs no connection; unsynced settings changes are kept or discarded by choice. */
export function SignOutDialog({ view, reload, onClose, onDone }: { view: AccountView; reload(): void; onClose(): void; onDone(): void }) {
  const waiting = view.sync.waiting;
  const offline = view.sync.kind === "offline";
  const [discard, setDiscard] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [phase, setPhase] = useState<Phase>("ask");
  const startedWith = useRef<number | null>(null);
  // The wait ends 15 s after it started, not 15 s after the last change in the status.
  const deadline = useRef(0);
  const [signingOut, setSigningOut] = useState(false);
  const signing = useRef(false);

  const fail = (error: unknown) => {
    const found = problemOf(error);
    setProblem(found.kind === "network" ? NETWORK_TEXT : "Couldn’t finish signing out. Check this computer’s account page.");
    setBusy(false);
    setPhase("failed");
    // The session may be gone even though the request failed: read the account again.
    reload();
  };

  const finish = async (discardChanges: boolean) => {
    if (signing.current) return;
    signing.current = true;
    setBusy(true);
    setSigningOut(true);
    setProblem(null);
    try {
      await accountApi.signOut(discardChanges);
      onDone();
    } catch (error) {
      signing.current = false;
      setSigningOut(false);
      fail(error);
    }
  };

  // Only a visible choice is sent: if the changes went out while the dialog was open, nothing is discarded.
  const run = () => void finish(waiting > 0 && discard);

  const syncFirst = async () => {
    setBusy(true);
    setProblem(null);
    startedWith.current = view.sync.last_synced ?? 0;
    deadline.current = Date.now() + SYNC_WAIT_MS;
    try {
      await accountApi.syncNow();
      setPhase("syncing");
    } catch (error) {
      fail(error);
    }
  };

  const reloadRef = useRef(reload);
  reloadRef.current = reload;
  const syncing = phase === "syncing";
  const uploaded = syncing && (view.sync.waiting === 0 || (view.sync.last_synced ?? 0) > (startedWith.current ?? 0));
  const live = useShellLive();
  useVisibilityPoll(syncing && !uploaded && !live, 1000, () => reloadRef.current());

  // Sync now only wakes the worker. Wait until nothing is waiting, or a newer sync shows, then sign out.
  useEffect(() => {
    if (!syncing) return;
    if (uploaded) {
      void finish(false);
      return;
    }
    const giveUp = setTimeout(() => { setPhase("stuck"); setBusy(false); }, Math.max(0, deadline.current - Date.now()));
    return () => clearTimeout(giveUp);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [syncing, uploaded]);

  const stops = ["Settings sync", "Access to your account on this computer", "This device’s keys and its sealed sync copy, deleted from this computer"];
  const choice = (
    <fieldset className="ac-choice" disabled={busy}>
      <legend className="sr-only">What happens to the changes that haven’t synced</legend>
      <label>
        <input type="radio" name="unsynced" checked={!discard} onChange={() => setDiscard(false)} />
        <span><b>Keep unsynced changes on this device</b><small>They stay here and sync the next time you sign in.</small></span>
      </label>
      <label>
        <input type="radio" name="unsynced" checked={discard} onChange={() => setDiscard(true)} />
        <span><b>Discard them</b><small>They are deleted from this device and are not synced to your other devices.</small></span>
      </label>
    </fieldset>
  );

  let title = "Sign out of this computer?";
  let lead = "Signing out deletes this device’s keys and its sealed sync copy from this computer. Orbyn keeps working here without an account. Other devices stay signed in.";
  if (offline) {
    title = "Sign out while offline?";
    lead = "You’re offline. This computer will sign out now; its entry in your device list stays until you remove it from another device.";
  } else if (waiting > 0) {
    title = `Sign out with ${waiting} ${waiting === 1 ? "change" : "changes"} not synced?`;
    lead = `${changes(waiting)} ${waiting === 1 ? "hasn’t" : "haven’t"} reached your other devices yet. Choose what happens to them. Signing out also deletes this device’s keys and its sealed sync copy from this computer.`;
  }
  if (phase === "failed") {
    return (
      <Dialog title={title} onClose={onClose} footer={<NativeButton variant="primary" onClick={onClose}>OK</NativeButton>}>
        <Failure>{problem}</Failure>
      </Dialog>
    );
  }
  if (phase !== "ask") {
    const stuck = phase === "stuck";
    return (
      <Dialog
        title={title}
        onClose={onClose}
        busy={signingOut}
        footer={
          <>
            <NativeButton onClick={onClose} disabled={signingOut} data-dialog-focus>Cancel</NativeButton>
            {stuck ? <NativeButton variant="danger" onClick={() => void finish(false)} disabled={busy}>Sign out, keep changes</NativeButton> : null}
          </>
        }
      >
        {stuck ? (
          <p>Couldn’t finish syncing. Your changes are kept on this computer and sync the next time you sign in.</p>
        ) : (
          <p className="ac-wait" role="status"><Loader2 size={12} strokeWidth={1.5} className="spin" aria-hidden />Syncing your changes before signing out…</p>
        )}
        {problem ? <Failure>{problem}</Failure> : null}
      </Dialog>
    );
  }
  return (
    <Dialog
      title={title}
      onClose={onClose}
      busy={busy}
      footer={
        <>
          <NativeButton onClick={onClose} disabled={busy} data-dialog-focus>Cancel</NativeButton>
          {waiting > 0 && !offline ? <NativeButton onClick={() => void syncFirst()} disabled={busy}>Sync now, then sign out</NativeButton> : null}
          <NativeButton variant="danger" onClick={run} disabled={busy}>Sign out</NativeButton>
        </>
      }
    >
      <p>{lead}</p>
      {offline || waiting === 0 ? <Lists stops={stops} /> : null}
      {offline && waiting > 0 ? <p className="ac-sub">{changes(waiting)} {waiting === 1 ? "hasn’t" : "haven’t"} synced.</p> : null}
      {waiting > 0 ? choice : null}
      {problem ? <Failure>{problem}</Failure> : null}
    </Dialog>
  );
}

/** Sign out everywhere: the explanation, then the password, then the action. While deletion is scheduled it only explains. */
export function SignOutEverywhere({ view, devices, onClose, onDone, onThisComputer }: { view: AccountView; devices: number | null; onClose(): void; onDone(): void; onThisComputer(): void }) {
  const [confirming, setConfirming] = useState(false);
  if (view.deletion_scheduled) {
    return (
      <Dialog
        title="Deletion is scheduled."
        onClose={onClose}
        footer={
          <>
            <NativeButton onClick={onThisComputer}>Sign out of this computer only</NativeButton>
            <NativeButton variant="primary" onClick={onClose}>OK</NativeButton>
          </>
        }
      >
        <p>Orbyn can’t sign out every session right now. Sign out everywhere is off while your account is waiting to be deleted. Signing out of this computer only still works.</p>
        <p>To sign out every device, wait until the deletion is cancelled or completed.</p>
      </Dialog>
    );
  }
  if (confirming) {
    return (
      <ConfirmItsYou
        action="sign_out_everywhere"
        subject="To sign out every device"
        onConfirmed={async (nonce) => {
          await accountApi.signOutEverywhere(nonce);
          onDone();
        }}
        onClose={onClose}
      />
    );
  }
  return (
    <Dialog
      title="Sign out everywhere?"
      onClose={onClose}
      footer={
        <>
          <NativeButton onClick={onClose} data-dialog-focus>Cancel</NativeButton>
          <NativeButton variant="danger" onClick={() => setConfirming(true)}>Sign out everywhere</NativeButton>
        </>
      }
    >
      <p>Every session of your account ends, this one too, and this computer goes back to the signed-out state. Each device keeps its own data and works without an account.</p>
      <div className="ac-two">
        <div>
          <b>Stays</b>
          <ul>
            <li>Threads, projects and settings on each device</li>
            <li>Provider sign-ins</li>
            <li>Each device in your device list, until someone removes it</li>
          </ul>
        </div>
        <div>
          <b>Stops</b>
          <ul>
            <li>Every session of your account, this one too</li>
            <li>{devices === null ? "Settings sync on every device" : `Settings sync on all ${devices} devices`}</li>
          </ul>
        </div>
      </div>
    </Dialog>
  );
}
