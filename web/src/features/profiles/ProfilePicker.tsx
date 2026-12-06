import { Layers } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { ApiFailure } from "../../api/client";
import type { Thread } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { ConfirmDialog } from "../../ui/Dialog";
import { Menu, type MenuItem } from "../../ui/Menu";
import { Presence } from "../../ui/Presence";
import { profilesApi, useProfiles, useProfilesOffered } from "./api";
import type { Profile, ProfileApplication, ProfileGrant } from "./contract";
import { useEngineOptions } from "./ProfilesSettings";
import { availabilityText, grantsFromFailure, grantsOf, grantText, plain, profileLine, usable } from "./model";
import "./profiles.css";

/** What a thread last got from a profile in this session, overriding before `refreshThread` lands or when tests pass a stub thread. */
type LocalApplication =
  | {
      kind: "applied";
      baseline: ProfileApplication | null;
      application: ProfileApplication;
      model: string | undefined;
      mode: string | undefined;
      synced: boolean;
    }
  | {
      kind: "cleared";
      baseline: ProfileApplication;
    };
const applied = new Map<string, LocalApplication>();
const appliedListeners = new Set<() => void>();
const notifyApplied = () => { for (const listener of appliedListeners) listener(); };
/** For tests and a swapped client: the chip forgets what it last applied. */
export const forgetApplications = (): void => { applied.clear(); notifyApplied(); };

function sameApplication(a: ProfileApplication | null, b: ProfileApplication | null): boolean {
  if (a === null || b === null) return a === b;
  return a.profile_id === b.profile_id && a.applied_at === b.applied_at && a.revision === b.revision;
}

const FAILURE_TEXT = new Map<string, string>([
  ["revision_conflict", "That profile changed. Open the menu again to see what it sets now."],
  ["run_active", "The thread’s engine can’t change during a run. Wait for the turn to end, then apply the profile."],
  ["not_found", "That profile or thread is gone."],
]);

export interface ProfileMenuItemsOptions {
  profiles: readonly Profile[];
  activeId?: string;
  activeName?: string;
  engineName(id: string | null): string;
  includeNoProfile?: boolean;
  onClear?(): void;
  onSelect(profile: Profile): void;
}

/**
 * Shared profile menu items for both the standalone composer picker and the folded narrow composer submenu.
 * Includes availability disabled state + reason and optional leading `"No profile"` selection/clear entry.
 */
export function profileMenuItems({
  profiles,
  activeId,
  activeName,
  engineName,
  includeNoProfile = false,
  onClear,
  onSelect,
}: ProfileMenuItemsOptions): MenuItem[] {
  const sorted = [...profiles].sort((a, b) => Number(b.builtin) - Number(a.builtin));
  const profileItems: MenuItem[] = sorted.map((profile, index) => {
    const state = availabilityText(profile.availability, engineName(profile.engine));
    const ok = usable(profile);
    const selected = activeId !== undefined ? activeId === profile.id : activeName === profile.name;
    return {
      label: plain(profile.name, 40),
      selected,
      leadCheck: true,
      separatorBefore: includeNoProfile && index === 0,
      disabled: !ok,
      title: ok ? undefined : `${state?.text ?? "This engine can’t run now."} Edit the profile to pick another engine.`,
      content: (
        <span className="prf-pick">
          <b>{plain(profile.name, 40)}</b>
          <small>{profileLine(profile, engineName(profile.engine))}</small>
          {!ok && state?.text ? <small>{state.text}</small> : null}
        </span>
      ),
      onSelect: () => onSelect(profile),
    };
  });
  if (includeNoProfile) {
    return [
      {
        label: "No profile",
        selected: activeId === undefined && activeName === undefined,
        leadCheck: true,
        onSelect: onClear,
      },
      ...profileItems,
    ];
  }
  if ((activeId !== undefined || activeName !== undefined) && onClear) {
    return [
      ...profileItems,
      { label: "Clear profile", separatorBefore: true, leadCheck: true, onSelect: onClear },
    ];
  }
  return profileItems;
}

export interface ThreadProfilePicker {
  ready: boolean;
  chip: string;
  busy: boolean;
  items(options?: { includeNoProfile?: boolean }): MenuItem[];
  confirmDialog: ReactNode;
}

function resolveCurrent(thread: Thread): { application: ProfileApplication | null; edited: boolean } {
  const local = applied.get(thread.id);
  const server = thread.profile_application ?? null;
  if (!local) {
    return { application: server, edited: server?.customized ?? false };
  }
  if (local.kind === "cleared") {
    // Mask only the baseline application that was cleared; any newer server application wins.
    if (sameApplication(server, local.baseline)) {
      return { application: null, edited: false };
    }
    return { application: server, edited: server?.customized ?? false };
  }
  if (local.synced) {
    if (!sameApplication(server, local.application)) {
      return { application: server, edited: server?.customized ?? false };
    }
  } else if (server && !sameApplication(server, local.application) && !sameApplication(server, local.baseline)) {
    return { application: server, edited: server.customized };
  }
  const active = server && sameApplication(server, local.application) ? server : local.application;
  const diverged = thread.model !== local.model || thread.lifecycle?.permission_mode !== local.mode;
  return { application: active, edited: active.customized || diverged };
}

/**
 * Shared state and grant-confirmation flow for applying or clearing a profile on a thread, shared between
 * the composer `ProfilePicker` chip and the folded narrow composer `Profile` submenu.
 */
export function useProfilePicker({
  thread,
  enabled = true,
  onError,
}: {
  thread: Thread;
  enabled?: boolean;
  onError(message: string | null): void;
}): ThreadProfilePicker {
  // The list is read only once the service has answered the probe, so a service without the feature is asked once, not per composer.
  const offered = useProfilesOffered() && enabled;
  const { list, reload } = useProfiles(offered);
  const { name: engineName } = useEngineOptions();
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const [confirm, setConfirm] = useState<{ profile: Profile; grants: ProfileGrant[] } | null>(null);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const [, bump] = useState(0);
  useEffect(() => {
    const listener = () => bump((n) => n + 1);
    appliedListeners.add(listener);
    return () => { appliedListeners.delete(listener); };
  }, []);
  const serverApplication = thread.profile_application ?? null;

  useEffect(() => {
    const local = applied.get(thread.id);
    if (!local) return;
    if (local.kind === "cleared") {
      if (!sameApplication(serverApplication, local.baseline)) {
        applied.delete(thread.id);
      }
      return;
    }
    if (sameApplication(serverApplication, local.application)) {
      if (!local.synced) local.synced = true;
    } else if (local.synced || (serverApplication !== null && !sameApplication(serverApplication, local.baseline))) {
      applied.delete(thread.id);
    }
  }, [thread.id, serverApplication?.profile_id, serverApplication?.applied_at, serverApplication?.revision]);

  const profiles = list?.profiles ?? [];
  const { application, edited } = resolveCurrent(thread);
  const exists = application !== null && profiles.some((profile) => profile.id === application.profile_id);
  const chip = !application
    ? "No profile"
    : !exists
      ? (edited ? `${plain(application.name, 24)} (removed), edited` : `${plain(application.name, 24)} (removed)`)
      : (edited ? `${plain(application.name, 24)}, edited` : plain(application.name, 24));

  const apply = async (profile: Profile, ack: ProfileGrant[]) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    onError(null);
    try {
      const baseline = thread.profile_application ?? null;
      const answer = await profilesApi().applyToThread(thread.id, { profile_id: profile.id, seen_revision: profile.revision, ...(ack.length > 0 ? { ack_grants: ack } : {}) });
      if (answer.application) {
        applied.set(thread.id, { kind: "applied", baseline, application: answer.application, model: answer.applied.model, mode: answer.applied.permission_mode, synced: false });
      }
      await refreshThread(thread.id);
      // The thread now carries the values the service set; the chip compares against them.
      const fresh = useWorkspace.getState().threads[thread.id];
      const nextApplication = fresh?.profile_application ?? answer.application;
      if (nextApplication) {
        applied.set(thread.id, {
          kind: "applied",
          baseline,
          application: nextApplication,
          model: fresh?.model ?? answer.applied.model,
          mode: fresh?.lifecycle?.permission_mode ?? answer.applied.permission_mode,
          synced: sameApplication(thread.profile_application ?? null, nextApplication),
        });
      } else {
        applied.delete(thread.id);
      }
      notifyApplied();
    } catch (error) {
      if (error instanceof ApiFailure && error.code === "confirm_required" && ack.length === 0) {
        const named = grantsFromFailure(error.detail);
        setConfirm({ profile, grants: named.length > 0 ? named : grantsOf(profile) });
      } else if (error instanceof ApiFailure) {
        if (error.code === "revision_conflict") reload();
        const known = FAILURE_TEXT.get(error.code);
        onError(`Couldn’t apply ${plain(profile.name, 40)}. ${known ?? plain(error.message, 200)}`);
      } else {
        onError(`Couldn’t apply ${plain(profile.name, 40)}. Something went wrong.`);
      }
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };

  const clear = async () => {
    if (!application || pending.current) return;
    pending.current = true;
    setBusy(true);
    onError(null);
    try {
      await profilesApi().applyToThread(thread.id, { profile_id: null });
      if (thread.profile_application) {
        applied.set(thread.id, { kind: "cleared", baseline: thread.profile_application });
      } else {
        applied.delete(thread.id);
      }
      await refreshThread(thread.id);
      notifyApplied();
    } catch (error) {
      if (error instanceof ApiFailure) {
        onError(`Couldn’t clear the profile. ${FAILURE_TEXT.get(error.code) ?? plain(error.message, 200)}`);
      } else {
        onError("Couldn’t clear the profile. Something went wrong.");
      }
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };

  const choose = (profile: Profile) => {
    const grants = grantsOf(profile);
    if (grants.length > 0) setConfirm({ profile, grants });
    else void apply(profile, []);
  };

  const confirmDialog = confirm ? (
    <ConfirmDialog
      title={`Apply ${plain(confirm.profile.name, 40)}?`}
      confirmLabel="Apply"
      tone="danger"
      cancelFocus
      onClose={() => setConfirm(null)}
      onConfirm={async () => { const held = confirm; setConfirm(null); await apply(held.profile, held.grants); }}
    >
      <p>This profile grants:</p>
      <ul className="prf-grants">{confirm.grants.map((code) => <li key={code}>{grantText(code)}</li>)}</ul>
      <p className="field-hint">You are asked again the next time you apply it.</p>
    </ConfirmDialog>
  ) : null;

  return {
    ready: offered && list !== null,
    chip,
    busy,
    items: (options) =>
      list
        ? profileMenuItems({
            profiles: list.profiles,
            activeId: application?.profile_id,
            activeName: application?.name,
            engineName,
            includeNoProfile: options?.includeNoProfile,
            onClear: () => void clear(),
            onSelect: choose,
          })
        : [],
    confirmDialog,
  };
}

/**
 * The composer's profile picker (frame `profile-picker-composer`; docs/execution-profiles-and-library.md, "Where a profile can be
 * applied"). Hidden unless the service has the profiles route. Choosing a profile is one Person write that sets the thread's engine,
 * model and permission mode once; the picks beside it then show the result. A profile that grants full access or Autopilot Full asks
 * for one confirm that lists the grants, every time. A profile whose engine is not startable is disabled with its reason: Orbyn
 * never falls back to another engine. The chip reads "Name, edited" once the thread's model or permission mode differs from what
 * the profile set, or "Name (removed)" if the profile has been deleted.
 */
export function ProfilePicker(props: { thread: Thread; disabled: boolean; onError(message: string | null): void; picker?: ThreadProfilePicker }) {
  return props.picker ? <PickerButton picker={props.picker} disabled={props.disabled} /> : <StandalonePicker {...props} />;
}

function StandalonePicker({ thread, disabled, onError }: { thread: Thread; disabled: boolean; onError(message: string | null): void }) {
  const picker = useProfilePicker({ thread, onError });
  return (
    <>
      <PickerButton picker={picker} disabled={disabled} />
      {picker.confirmDialog}
    </>
  );
}

function PickerButton({ picker, disabled }: { picker: ThreadProfilePicker; disabled: boolean }) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  if (!picker.ready) return null;

  return (
    <>
      <button type="button" className="composer-control prf-chip" aria-haspopup="menu" aria-label={`Profile: ${picker.chip}`} disabled={disabled || picker.busy}
        onClick={(event) => { const box = event.currentTarget.getBoundingClientRect(); setMenu({ x: box.left, y: box.top - 4 }); }}>
        <Layers size={14} aria-hidden /><span>{picker.chip}</span>
      </button>
      <Presence>
        {menu ? <Menu x={menu.x} y={menu.y} origin="bottom left" label="Profiles" items={picker.items()} footer="Choosing a profile sets the engine, model and permission mode for this thread. You can still change each one." onClose={() => setMenu(null)} /> : null}
      </Presence>
    </>
  );
}
