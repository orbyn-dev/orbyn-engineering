import { useState } from "react";
import { NativeButton } from "../../ui/native";
import type { AccountView } from "../../generated/AccountView";
import { navigate } from "../../product/state/route";
import type { AccountDevice } from "../../generated/AccountDevice";
import { accountApi } from "./api";
import { ComputeStatus } from "./compute/ComputeStatus";
import { DeviceRows, DevicesNote } from "./DeviceRows";
import { pauseInfo } from "./pauseCopy";
import { deviceSyncedAt, isSyncing, syncRowText } from "./syncCopy";
import { useLayoutWidth } from "../../lib/useLayout";

/** The Account page lists a few devices and Manage devices lists them all: three, two in a narrow window. */
export const shownDevices = (layout: string) => (layout === "phone" || layout === "small" ? 2 : 3);

/** The person's account, and the one sync zone that exists. */
export function SignedInPage({
  view,
  stale = false,
  devices,
  onChanged,
  onError,
  onOpenDevices,
  onConnect,
  onSignOut,
  onSignOutEverywhere,
}: {
  view: AccountView;
  stale?: boolean;
  devices: AccountDevice[] | null;
  onChanged(): void;
  onError(message: string): void;
  onOpenDevices(): void;
  onConnect(): void;
  onSignOut(): void;
  onSignOutEverywhere(): void;
}) {
  const session = view.session;
  const [busy, setBusy] = useState(false);
  const shown = shownDevices(useLayoutWidth());
  if (!session) return null;
  const sync = view.sync;
  const pausedAny = sync.kind === "paused" && sync.reason !== "zone_failed" && sync.reason !== "too_large";
  const pause = pausedAny ? pauseInfo(sync, view.deletion_scheduled) : null;
  const offline = sync.kind === "offline";
  const act = async (work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
      onChanged();
    } catch {
      onError("Couldn’t change sync. Nothing was changed.");
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <div className="ac-id">
        <span className="ac-avb" aria-hidden>{session.email.slice(0, 1).toUpperCase()}</span>
        <div>
          <b>{session.email}</b>
          <span>Signed in on this device · {session.device_name}</span>
        </div>
      </div>
      {view.available && !stale && !view.approval && !view.needs_second_factor ? (
        <ComputeStatus key={JSON.stringify([session.email, session.device_name])} />
      ) : null}
      <h2 className="ac-grp">Sync</h2>
      <div className="ac-row">
        <div>
          <b>Settings sync</b>
          <small>{stale ? syncRowText(sync, true) : syncRowText(sync)}</small>
          {pause?.off && !stale ? <small>{pause.off}</small> : null}
        </div>
        {view.connect !== "connected" ? (
          <NativeButton size="sm" disabled={stale} onClick={onConnect}>Connect settings</NativeButton>
        ) : pausedAny || (isSyncing(sync) && !stale) ? null : offline ? (
          <NativeButton size="sm" disabled>Waiting for a connection</NativeButton>
        ) : (
          <NativeButton size="sm" disabled={busy || stale} onClick={() => void act(() => accountApi.syncNow())}>Sync now</NativeButton>
        )}
        {view.connect !== "connected" ? null : pause ? (
          pause.action.kind === "resume" ? (
            <NativeButton size="sm" disabled={busy || stale || !pause.action.enabled} onClick={() => void act(() => accountApi.resumeSync())}>Resume sync</NativeButton>
          ) : pause.action.kind === "keybindings" ? (
            <NativeButton size="sm" disabled={stale} onClick={() => navigate({ name: "settings", section: "keybindings" })}>Open keybindings</NativeButton>
          ) : pause.action.kind === "retry" ? (
            <NativeButton size="sm" disabled={busy || stale} onClick={() => void act(() => accountApi.syncNow())}>Try again</NativeButton>
          ) : null
        ) : offline ? null : (
          <NativeButton size="sm" disabled={busy || stale} onClick={() => void act(() => accountApi.pauseSync())}>Pause</NativeButton>
        )}
      </div>
      <div className="ac-row">
        <div>
          <b>What syncs</b>
          <small>Appearance, keybindings, chat and diff preferences. Never threads, code, files or secrets.</small>
        </div>
        <span className="ac-aside">Settings only</span>
      </div>
      <div className="ac-row">
        <div>
          <b>Execution profiles</b>
          <small>Stay on each device: a profile sets a permission mode, tier and Autopilot mode, so no other device applies one.</small>
        </div>
        <span className="ac-aside">This device only</span>
      </div>
      <h2 className="ac-grp">Devices{devices ? (devices.length > shown ? ` · ${shown} of ${devices.length}` : ` · ${devices.length}`) : ""}</h2>
      {devices ? <DeviceRows devices={devices.slice(0, shown)} syncedAt={deviceSyncedAt(view.sync)} /> : null}
      <button type="button" className="ac-lnk ac-manage" onClick={onOpenDevices} disabled={stale}>Manage devices</button>
      <DevicesNote platform={view.platform} />
      <h2 className="ac-grp">Account</h2>
      <div className="ac-row">
        <div>
          <b>Sign out</b>
          <small>Signs out on this computer only.</small>
        </div>
        <NativeButton size="sm" onClick={onSignOut} disabled={stale}>Sign out</NativeButton>
      </div>
      <div className="ac-row">
        <div>
          <b>Sign out everywhere</b>
          <small>{view.deletion_scheduled ? "Off while your account is waiting to be deleted." : "Ends every session of your account, this one too. Asks for your password."}</small>
        </div>
        <NativeButton size="sm" onClick={onSignOutEverywhere} disabled={stale}>Sign out everywhere…</NativeButton>
      </div>
    </>
  );
}
