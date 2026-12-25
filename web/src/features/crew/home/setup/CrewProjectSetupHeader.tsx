import type { JSX } from "react";
import { routeHref } from "../../../../product/state/route";
import { NarrowBack } from "../../../../product/ui/states";
import { NativeButton } from "../../../../ui/native";
import { BotFace } from "../../bot-faces";
import type { resolveConfiguredBotAvatar } from "../crewProfileModel";
import type { CrewGlobalDefaults, ProjectCrewProfile, ProjectSetupStatus } from "../crewProfileTypes";

export function cloneSetupDraft(profile: ProjectCrewProfile): ProjectCrewProfile {
  return {
    ...profile,
    checks: [...profile.checks],
    roles: profile.roles.map((role) => ({ ...role })),
    ...(profile.staleReasons ? { staleReasons: [...profile.staleReasons] } : {}),
  };
}

export function withInheritedGlobalDefaults(
  profile: ProjectCrewProfile,
  global: CrewGlobalDefaults,
): ProjectCrewProfile {
  return {
    ...profile,
    roles: global.roles.map((role) => ({ ...role })),
    maxParallelBots: global.maxParallelBots,
    turnLimit: global.turnLimit,
    worktreeCleanup: global.worktreeCleanup,
    defaultThreadMode: null,
    chiefCommsMode: null,
    chiefWakeCeiling: null,
  };
}

type ResolvedAvatar = ReturnType<typeof resolveConfiguredBotAvatar>;

export function CrewProjectSetupHeader({
  embedded,
  projectName,
  saving,
  locked,
  savedNotice,
  onCancel,
  onSave,
}: {
  embedded: boolean;
  projectName: string;
  saving: boolean;
  locked: boolean;
  savedNotice: boolean;
  onCancel: () => void;
  onSave: () => void;
}): JSX.Element {
  if (embedded) {
    return (
      <div className="ch-embedded-bar" role="region" aria-label={`Team setup actions for ${projectName}`}>
        <div className="ch-embedded-status">
          {savedNotice ? <span role="status" className="ch-saved-note">{projectName} · Saved</span> : null}
        </div>
        <div className="ch-header-actions">
          <NativeButton variant="ghost" size="sm" disabled={saving} onClick={onCancel}>Discard</NativeButton>
          <NativeButton variant="primary" size="sm" disabled={locked} busy={saving} onClick={onSave}>
            Save team setup
          </NativeButton>
        </div>
      </div>
    );
  }
  return (
    <header className="topbar ch-header">
      <div className="ch-crumbs">
        <NarrowBack />
        <a className="ch-crumb-link" href={routeHref({ name: "crew", tab: "team" })}>Crew</a>
        <span className="ch-crumb-seg">
          <span className="ch-crumb-sep" aria-hidden="true">/</span>
          <span className="ch-crumb-project">{projectName}</span>
        </span>
        <div className="ch-crumb-seg">
          <span className="ch-crumb-sep" aria-hidden="true">/</span>
          <h1 className="ch-title" data-page-title tabIndex={-1}>Team setup</h1>
        </div>
      </div>
      <div className="ch-header-actions">
        <NativeButton variant="ghost" size="sm" disabled={saving} onClick={onCancel}>Cancel</NativeButton>
        <NativeButton variant="primary" size="sm" disabled={locked} busy={saving} onClick={onSave}>
          Save team setup
        </NativeButton>
      </div>
    </header>
  );
}

export function CrewSetupProposalBanner({
  probing,
  status,
  projectName,
  installedProviders,
  chiefAvatar,
  animated,
}: {
  probing: boolean;
  status: ProjectSetupStatus;
  projectName: string;
  installedProviders: readonly string[];
  chiefAvatar: ResolvedAvatar;
  animated: boolean;
}): JSX.Element | null {
  if (!probing && status !== "stale" && status !== "proposed") return null;
  return (
    <section className="ch-proposal-banner cr-proposal-banner" aria-label="Chief of Staff proposal">
      <BotFace
        role="chief_of_staff"
        faceStyle={chiefAvatar.faceStyle}
        shape={chiefAvatar.silhouetteShape}
        color={chiefAvatar.color}
        sunglasses={chiefAvatar.sunglasses}
        phaseSeed="chief"
        state={probing ? "thinking" : "idle"}
        size={24}
        halo
        animated={animated}
      />
      <span className="ch-banner-line">
        {probing
          ? `Scanning ${projectName} for repository stack, checks, and providers…`
          : status === "stale"
            ? "Review unavailable providers and models, or re-scan to replace this setup."
            : `Chief of Staff proposal · Detected ${installedProviders.join(", ")} for ${projectName}.`}
      </span>
    </section>
  );
}

export function CrewSetupStatusAlerts({
  loading,
  probing,
  selectionBlocked,
  saveFailed,
  onRetry,
}: {
  loading: "reading" | "failed" | "ready";
  probing: boolean;
  selectionBlocked: string;
  saveFailed: boolean;
  onRetry: () => void;
}): JSX.Element {
  return (
    <>
      {loading === "reading" && !probing && <p role="status">Reading team setup…</p>}
      {loading === "failed" && (
        <div className="ch-partial-error" role="alert">
          <span>Couldn’t load team setup. Reload it before editing.</span>
          <NativeButton variant="secondary" size="sm" onClick={onRetry}>
            Retry
          </NativeButton>
        </div>
      )}
      {selectionBlocked && <p role="alert" className="field-error">{selectionBlocked}</p>}
      {saveFailed && <p role="alert" className="field-error">Couldn’t save team setup. Review your changes and try again.</p>}
    </>
  );
}
