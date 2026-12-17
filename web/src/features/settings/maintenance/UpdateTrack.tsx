import { Info } from "lucide-react";
import { useRef, useState } from "react";
import type { AppUpdateStatus } from "../../../generated/AppUpdateStatus";
import type { ReleaseChannel } from "../../../generated/ReleaseChannel";
import type { ServerSettings } from "../../../generated/ServerSettings";
import type { UpdateTrack as UpdateTrackValue } from "../../../generated/UpdateTrack";
import { toFailure } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { StatusPill } from "../../../ui/native";
import { api } from "../api";
import { SettingsBanner } from "../rows/SettingsBanner";

const TRACK_LABEL: Record<UpdateTrackValue, string> = {
  stable: "Stable",
  beta: "Beta",
  nightly: "Nightly",
};

const TRACK_DESC: Record<UpdateTrackValue, string> = {
  stable: "Tested releases. Recommended.",
  beta: "Early previews before Stable. Your threads and settings stay.",
  nightly: "A build every night. Newer, and sometimes broken.",
};

const CONFIRM_COPY: Record<Exclude<UpdateTrackValue, "stable">, string> = {
  beta: "Early previews before Stable; threads and settings stay. Switch back anytime for the next check.",
  nightly: "Less tested and may break; threads and settings stay. Switch back anytime for the next check.",
};

/**
 * Update track selector (`update-tracks`, `update-tracks-switch`, `update-tracks-nightly`, `update-tracks-back`).
 * When the feed exposes only Stable (or none), Nightly stays dimmed and disabled.
 * When Beta or Nightly is offered, switching asks once, reflects the active track pill,
 * and offers a one-click "Back to Stable" action.
 */
export function UpdateTrack({
  app,
  settings,
  infoChannel,
  offline,
  checking,
  onSettingsSaved,
  onRefreshUpdates,
  onCheckNow,
  noChannel,
}: {
  app: AppUpdateStatus | undefined;
  settings: ServerSettings | undefined;
  infoChannel: ReleaseChannel | undefined;
  offline: boolean;
  checking: boolean;
  onSettingsSaved(next: ServerSettings): void;
  onRefreshUpdates(): Promise<void>;
  onCheckNow(): void;
  /** A build with no update channel cannot switch tracks: both tracks stay dimmed and disabled. */
  noChannel?: boolean;
}) {
  const [confirmTrack, setConfirmTrack] = useState<Exclude<UpdateTrackValue, "stable"> | null>(null);
  const [switching, setSwitching] = useState(false);
  const [switchError, setSwitchError] = useState<string | null>(null);
  const pending = useRef(false);
  const radioRefs = useRef<Partial<Record<UpdateTrackValue, HTMLDivElement | null>>>({});

  const unavailable = noChannel === true;
  // With no channel the only truthful reading is Stable Current; nothing can be switched until a
  // channel exists, so both tracks are drawn dimmed/disabled and no switch banners appear.
  const selectedTrack: UpdateTrackValue = unavailable ? "stable" : (settings?.update_track ?? app?.track ?? "stable");
  const runningTrack: UpdateTrackValue = unavailable ? "stable" : (infoChannel === "nightly" ? "nightly" : "stable");
  const availableSet = new Set<UpdateTrackValue>(unavailable ? ["stable"] : ["stable", ...(app?.available_tracks ?? [])]);
  const showBeta = !unavailable && (availableSet.has("beta") || selectedTrack === "beta");
  const visibleTracks: UpdateTrackValue[] = unavailable ? ["stable", "nightly"] : (showBeta ? ["stable", "beta", "nightly"] : ["stable", "nightly"]);

  const saveTrack = async (target: UpdateTrackValue, throwOnError: boolean) => {
    if (pending.current || !settings || offline) return;
    pending.current = true;
    setSwitching(true);
    setSwitchError(null);
    try {
      const saved = await api.updateSettings((current) => ({ ...current, update_track: target }));
      onSettingsSaved(saved);
      try {
        await onRefreshUpdates();
      } catch {
        // Keep the saved track; updates polling will catch up.
      }
    } catch (failure) {
      const message = toFailure(failure).message;
      if (throwOnError) throw failure;
      setSwitchError(`Couldn’t switch update track. ${message}`);
    } finally {
      pending.current = false;
      setSwitching(false);
    }
  };

  const choose = (track: UpdateTrackValue) => {
    if (unavailable) return;
    const enabled = availableSet.has(track) || track === selectedTrack;
    if (!enabled || switching || offline || !settings || track === selectedTrack) return;
    setSwitchError(null);
    if (track === "stable") {
      void saveTrack("stable", false);
      return;
    }
    setConfirmTrack(track);
  };

  const moveFocus = (current: UpdateTrackValue, delta: number) => {
    if (unavailable) return;
    const enabled = visibleTracks.filter((track) => availableSet.has(track) || track === selectedTrack);
    const index = enabled.indexOf(current);
    if (index < 0 || enabled.length < 2) return;
    const next = enabled[(index + delta + enabled.length) % enabled.length];
    if (next) radioRefs.current[next]?.focus();
  };

  return (
    <>
      <p className="set-grp">Update track</p>
      <div className="set-tracks" role="radiogroup" aria-label="Update track" aria-busy={switching || undefined} data-update-track={unavailable ? "unavailable" : "configured"}>
        {visibleTracks.map((track) => {
          const isEnabled = !unavailable && (availableSet.has(track) || track === selectedTrack);
          const isChecked = selectedTrack === track;
          const isDisabled = unavailable || !isEnabled || switching || (track !== selectedTrack && (offline || !settings));
          const showCurrentPill = isChecked && !(selectedTrack === "stable" && runningTrack !== "stable");
          const showRunningPill = !isChecked && track === runningTrack && selectedTrack !== runningTrack;
          return (
            <div
              key={track}
              ref={(node) => { radioRefs.current[track] = node; }}
              role="radio"
              data-track={track}
              aria-checked={isChecked}
              aria-disabled={isDisabled || undefined}
              tabIndex={isEnabled ? 0 : -1}
              className={["set-track", isChecked ? "on" : "", !isEnabled ? "off" : ""].filter(Boolean).join(" ")}
              onClick={() => choose(track)}
              onKeyDown={(event) => {
                if (event.key === " " || event.key === "Enter") {
                  event.preventDefault();
                  choose(track);
                } else if (event.key === "ArrowDown" || event.key === "ArrowRight") {
                  event.preventDefault();
                  moveFocus(track, 1);
                } else if (event.key === "ArrowUp" || event.key === "ArrowLeft") {
                  event.preventDefault();
                  moveFocus(track, -1);
                }
              }}
            >
              <span className={isChecked ? "set-radio on" : "set-radio"} aria-hidden />
              <div>
                <b>{TRACK_LABEL[track]}</b>
                <small>{TRACK_DESC[track]}</small>
              </div>
              {showCurrentPill ? <StatusPill tone="done" label="Current" /> : null}
              {showRunningPill ? <StatusPill tone="working" label="Running" /> : null}
            </div>
          );
        })}
      </div>
      {!unavailable && switchError ? <SettingsBanner tone="err">{switchError}</SettingsBanner> : null}
      {!unavailable && selectedTrack !== "stable" ? (
        <SettingsBanner
          tone="info"
          icon={<Info size={16} aria-hidden />}
          actions={
            <Button small busy={switching} disabled={switching || offline || !settings} onClick={() => void saveTrack("stable", false)}>
              Back to Stable
            </Button>
          }
        >
          On {TRACK_LABEL[selectedTrack]}. {selectedTrack === "nightly" ? "Checks daily." : "Checks automatically."}
        </SettingsBanner>
      ) : !unavailable && runningTrack !== "stable" ? (
        <SettingsBanner
          tone="info"
          icon={<Info size={16} aria-hidden />}
          actions={<Button small disabled={offline || checking} onClick={onCheckNow}>Check now</Button>}
        >
          Stable will be installed on the next check. {TRACK_LABEL[runningTrack]} keeps working until then.
        </SettingsBanner>
      ) : null}
      {confirmTrack ? (
        <ConfirmDialog
          title={`Switch to ${TRACK_LABEL[confirmTrack]}?`}
          confirmLabel={`Switch to ${TRACK_LABEL[confirmTrack]}`}
          cancelFocus
          onClose={() => setConfirmTrack(null)}
          onConfirm={() => saveTrack(confirmTrack, true)}
        >
          <p>{CONFIRM_COPY[confirmTrack]}</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
