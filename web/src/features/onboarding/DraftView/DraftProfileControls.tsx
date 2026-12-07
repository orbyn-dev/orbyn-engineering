import { Layers } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { EngineStatus, PermissionMode, Thread } from "../../../api/types";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { grantsOf, grantText, plain, profileLine, profilesApi, usable, useProfiles, type ApplyProfileAnswer, type Profile, type ProfileGrant } from "../../profiles";

/** Applies the chosen draft profile to a newly created thread and updates the workspace store entry. */
export async function applyDraftProfileToThread(
  thread: Thread,
  profile: Profile,
  ackGrants: ProfileGrant[],
  putThread: (thread: Thread) => void,
): Promise<ApplyProfileAnswer> {
  const appliedAnswer = await profilesApi().applyToThread(thread.id, {
    profile_id: profile.id,
    seen_revision: profile.revision,
    ...(ackGrants.length > 0 ? { ack_grants: ackGrants } : {}),
  });
  putThread({
    ...thread,
    engine: appliedAnswer.applied.engine ?? thread.engine,
    model: appliedAnswer.applied.model ?? thread.model,
    ...(appliedAnswer.application ? { profile_application: appliedAnswer.application } : {}),
    ...(appliedAnswer.applied.permission_mode && thread.lifecycle
      ? { lifecycle: { ...thread.lifecycle, permission_mode: appliedAnswer.applied.permission_mode } }
      : {}),
  });
  return appliedAnswer;
}

/** Manages default-profile pre-selection, draft overrides, profile chip UI, picker menu, and grant confirmation. */
export function useDraftProfile({
  scope,
  unmanaged,
  modelDefaults,
  chosenAccess,
  setAccess,
}: {
  scope: string | null;
  unmanaged: boolean;
  modelDefaults: {
    installed: EngineStatus[];
    engine: EngineStatus | null;
    loading: boolean;
    error: string | null;
    explicit: boolean;
    choose: (choice: { engine: string; model: string | null; effort: string | null }) => void;
  };
  chosenAccess: PermissionMode;
  setAccess: (mode: PermissionMode) => void;
}) {
  const { installed, engine, choose: setChoice } = modelDefaults;
  const { list: profileList } = useProfiles();
  const [profileMenu, setProfileMenu] = useState<{ x: number; y: number } | null>(null);
  const [confirmDefault, setConfirmDefault] = useState<{ profile: Profile; grants: ProfileGrant[]; background: boolean } | null>(null);
  const [draftOverride, setDraftOverride] = useState<{
    scope: string | null;
    modelEdited: boolean;
    accessEdited: boolean;
    profileId: string | null | undefined;
  }>({ scope: null, modelEdited: false, accessEdited: false, profileId: undefined });
  const scoped = draftOverride.scope === scope
    ? draftOverride
    : { scope, modelEdited: false, accessEdited: false, profileId: undefined };

  const isProfileStartable = useCallback((candidate: Profile | null): candidate is Profile => {
    if (!candidate || !usable(candidate)) return false;
    if (candidate.engine !== null) {
      const target = installed.find((entry) => entry.id === candidate.engine);
      return target !== undefined && !isUnmanaged(target);
    }
    return engine !== null && !unmanaged;
  }, [installed, engine, unmanaged]);
  const defaultProfile = profileList?.default_profile_id
    ? (profileList.profiles.find((one) => one.id === profileList.default_profile_id) ?? null)
    : null;
  const selectedProfile = scoped.profileId === null
    ? null
    : typeof scoped.profileId === "string"
      ? (profileList?.profiles.find((one) => one.id === scoped.profileId) ?? null)
      : (isProfileStartable(defaultProfile) ? defaultProfile : null);
  const activeProfile = !unmanaged && isProfileStartable(selectedProfile) ? selectedProfile : null;
  const profileEdited = activeProfile !== null && (scoped.modelEdited || scoped.accessEdited);

  useEffect(() => {
    if (scoped.profileId !== undefined || !isProfileStartable(defaultProfile)) return;
    if (modelDefaults.loading || modelDefaults.error) return;
    const switchesEngine = !scoped.modelEdited && !modelDefaults.explicit && defaultProfile.engine !== null && engine?.id !== defaultProfile.engine;
    if (unmanaged && !switchesEngine) return;
    if (!scoped.accessEdited && chosenAccess !== defaultProfile.permission_mode) {
      setAccess(defaultProfile.permission_mode);
    }
    if (switchesEngine && defaultProfile.engine !== null) {
      setChoice({ engine: defaultProfile.engine, model: null, effort: null });
    }
  }, [
    defaultProfile,
    isProfileStartable,
    chosenAccess,
    setAccess,
    setChoice,
    modelDefaults.loading,
    modelDefaults.error,
    modelDefaults.explicit,
    engine?.id,
    unmanaged,
    scoped.profileId,
    scoped.accessEdited,
    scoped.modelEdited,
  ]);

  const applyDraftProfile = (profile: Profile) => {
    setDraftOverride({ scope, modelEdited: false, accessEdited: false, profileId: profile.id });
    setAccess(profile.permission_mode);
    if (profile.engine !== null) {
      setChoice({ engine: profile.engine, model: null, effort: null });
    }
  };

  const prepareForSend = (ackGrants: ProfileGrant[], background: boolean): { proceed: true; profile: Profile | null } | { proceed: false } => {
    const target = !unmanaged && activeProfile && !profileEdited ? activeProfile : null;
    if (target && ackGrants.length === 0) {
      const grants = grantsOf(target);
      if (grants.length > 0) {
        setConfirmDefault({ profile: target, grants, background });
        return { proceed: false };
      }
    }
    return { proceed: true, profile: target };
  };

  const chip = profileList && !unmanaged && activeProfile ? (
    <button
      type="button"
      className="composer-control prf-chip"
      aria-haspopup="menu"
      aria-label={`Profile: ${plain(activeProfile.name, 24)}${profileEdited ? ", edited" : ""}`}
      onClick={(event) => {
        const box = event.currentTarget.getBoundingClientRect();
        setProfileMenu({ x: box.left, y: box.top - 4 });
      }}
    >
      <Layers size={14} aria-hidden />
      <span>{plain(activeProfile.name, 24)}{profileEdited ? ", edited" : ""}</span>
    </button>
  ) : null;

  const renderOverlays = (onConfirmGrants: (grants: ProfileGrant[], background: boolean) => Promise<void>) => (
    <>
      <Presence>{profileMenu && profileList ? (
        <Menu
          x={profileMenu.x}
          y={profileMenu.y}
          origin="bottom left"
          label="Draft profiles"
          onClose={() => setProfileMenu(null)}
          items={[
            ...[...profileList.profiles].sort((a, b) => Number(b.builtin) - Number(a.builtin)).map((profile) => {
              const ok = isProfileStartable(profile);
              return {
                label: plain(profile.name, 40),
                selected: activeProfile?.id === profile.id,
                disabled: !ok,
                content: (
                  <span className="prf-pick">
                    <b>{plain(profile.name, 40)}</b>
                    <small>{profileLine(profile, profile.engine ?? "Keep the thread’s engine")}</small>
                  </span>
                ),
                onSelect: () => applyDraftProfile(profile),
              };
            }),
            {
              label: "Clear profile",
              separatorBefore: true,
              onSelect: () => setDraftOverride({ ...scoped, profileId: null }),
            },
          ]}
        />
      ) : null}</Presence>
      {confirmDefault ? (
        <ConfirmDialog
          title={`Apply ${plain(confirmDefault.profile.name, 40)}?`}
          confirmLabel="Apply"
          tone="danger"
          cancelFocus
          onClose={() => setConfirmDefault(null)}
          onConfirm={async () => {
            const held = confirmDefault;
            setConfirmDefault(null);
            await onConfirmGrants(held.grants, held.background);
          }}
        >
          <p>This profile grants:</p>
          <ul className="prf-grants">{confirmDefault.grants.map((code) => <li key={code}>{grantText(code)}</li>)}</ul>
          <p className="field-hint">You are asked again the next time you apply it.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );

  return {
    hasActiveProfile: activeProfile !== null,
    markModelEdited: () => setDraftOverride({ ...scoped, modelEdited: true }),
    markAccessEdited: () => setDraftOverride({ ...scoped, accessEdited: true }),
    prepareForSend,
    chip,
    renderOverlays,
  };
}
