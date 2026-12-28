import { useEffect, useRef, useState } from "react";
import "../../styles/thread-ask.css";
import type { AccountDevice } from "../../generated/AccountDevice";
import type { AccountView } from "../../generated/AccountView";
import { Dialog } from "../../ui/Dialog";
import { NativeButton } from "../../ui/native";
import { accountApi } from "./api";
import { Failure } from "./Card";
import { ApprovalRequests } from "./ApprovalRequests";
import { ConfirmItsYou } from "./ConfirmItsYou";
import { appLabel } from "./deviceCopy";
import { DeviceRows, DevicesNote } from "./DeviceRows";
import { deviceSyncedAt } from "./syncCopy";
import { useWaited } from "../../lib/motion";
import { useDevices } from "./useAccount";

/** Account › Devices: who is signed in, and Remove for the ones that are not this computer. */
export function DevicesPage({ view }: { view: AccountView }) {
  const devices = useDevices();
  const [asking, setAsking] = useState<AccountDevice | null>(null);
  const [confirming, setConfirming] = useState<AccountDevice | null>(null);
  const [removed, setRemoved] = useState<string | null>(null);
  const [pairing, setPairing] = useState(false);
  const title = useRef<HTMLHeadingElement>(null);
  useEffect(() => { title.current?.focus(); }, []);
  const notice = useRef<HTMLParagraphElement>(null);
  // The row that was removed took the focus with it: the message that says so gets it.
  useEffect(() => { if (removed) notice.current?.focus(); }, [removed]);
  const skeleton = useWaited(devices.status === "loading");
  const failed = devices.status === "error";
  const list = devices.data;
  const syncedAt = deviceSyncedAt(view.sync);

  return (
    <div className="ac-devpage">
      <div className="ac-device-head">
        <h2 className="ac-pagetitle" ref={title} tabIndex={-1}>Devices</h2>
        <NativeButton size="sm" aria-expanded={pairing} aria-controls="device-pairing" onClick={() => setPairing(value => !value)}>
          {pairing ? "Hide instructions" : "Add device"}
        </NativeButton>
      </div>
      <div id="device-pairing" className="ac-pair-steps" hidden={!pairing}>
        <b>Sign in on the device you want to add</b>
        <p>Use {view.session?.email ?? "this account"}. Review the new sign-in here and check the device name, app and location.</p>
        <p>If you started the sign-in, allow it and confirm your password. Type the six digits only on that device.</p>
      </div>
      {failed ? (
        <div className="ac-loadfail" role="alert">
          <Failure>Couldn’t load your devices.</Failure>
          <small>Orbyn didn’t answer.</small>
          <NativeButton size="sm" onClick={devices.reload}>Try again</NativeButton>
        </div>
      ) : null}
      {removed ? <p className="ac-done" role="status" tabIndex={-1} ref={notice}><b>{removed} was removed.</b> It was signed out and stopped syncing.</p> : null}
      <ApprovalRequests fallbackFocusRef={title} />
      <h3 className="ac-devices-label">Signed in{view.session ? ` · ${view.session.email}` : ""}</h3>
      {list ? (
        <div className="ac-last" data-stale={failed || undefined}>
          <DeviceRows devices={list} syncedAt={syncedAt} onRemove={failed ? undefined : setAsking} />
        </div>
      ) : skeleton ? (
        <div className="ac-sk" aria-hidden>
          <div className="ac-skr"><i /><i /></div>
          <div className="ac-skr"><i /><i /></div>
        </div>
      ) : null}
      <DevicesNote platform={view.platform} />
      {list && list.length === 1 && !failed ? (
        <p className="ac-sub"><b>This is the only device signed in.</b> To add another, sign in to Orbyn on it, then approve it from here or any trusted device.</p>
      ) : null}

      {asking ? (
        <Dialog
          title={`Remove ${asking.name}?`}
          onClose={() => setAsking(null)}
          footer={
            <>
              <NativeButton onClick={() => setAsking(null)}>Cancel</NativeButton>
              <NativeButton variant="danger" onClick={() => { setConfirming(asking); setAsking(null); }}>Remove device</NativeButton>
            </>
          }
        >
          <p><b>{appLabel(asking)}</b> · {asking.platform}</p>
          <p>It will be signed out of your account and stop syncing. Threads, code and settings already on it stay on {asking.name.trim() || "that device"}.</p>
        </Dialog>
      ) : null}
      {confirming ? (
        <ConfirmItsYou
          action="remove_device"
          deviceId={confirming.id}
          subject={`To remove ${confirming.name}`}
          onConfirmed={async (nonce) => {
            await accountApi.removeDevice(confirming.id, nonce);
            setRemoved(confirming.name);
            devices.reload();
          }}
          onClose={() => setConfirming(null)}
        />
      ) : null}
    </div>
  );
}
