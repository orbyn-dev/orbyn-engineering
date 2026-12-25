import type { CSSProperties, ReactNode } from "react";
import { ContributionHost, orderContributions, validateContributionEntries, type ContributionEntry } from "../../../../product/contributions/registry";
import { useWorkspace } from "../../../../product/state/workspace";
import { BotFace, resolveConfiguredBotAvatar, useBotStateReaction, useCrewProfiles } from "../../../crew";
import { ComposerVoiceButton } from "../../../voice";

export interface ComposerActionContributionProps {
  threadId: string;
  projectId: string;
  busy: boolean;
  serviceDown: boolean;
  snapshotButton: ReactNode;
  crewModeToggle: ReactNode;
  crewActions: ReactNode;
}

function ComposerCrewModeAction({ threadId, projectId, busy, serviceDown, crewModeToggle }: Pick<ComposerActionContributionProps, "threadId" | "projectId" | "busy" | "serviceDown" | "crewModeToggle">) {
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const chiefAvatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, "chief_of_staff");
  const lastRunState = useWorkspace((state) => (threadId ? state.threads[threadId]?.last_run_state ?? null : null));
  const activeRunId = useWorkspace((state) => (threadId ? state.threads[threadId]?.active_run?.id ?? null : null));
  const chiefState = busy ? "working" : "idle";
  const chiefReaction = useBotStateReaction(`composer:${threadId || projectId}`, chiefState, { lastRunState, activeRunId });
  return (
    <div
      className="composer-plus-chief"
      role="group"
      aria-label="Chief of Staff and reply scope"
      style={{ "--composer-bot-accent": chiefAvatar.colorHex } as CSSProperties}
    >
      <span title="Chief of Staff" className="composer-chief">
        <BotFace
          role="chief_of_staff"
          faceStyle={chiefAvatar.faceStyle}
          shape={chiefAvatar.silhouetteShape}
          color={chiefAvatar.colorHex}
          phaseSeed={threadId || projectId || "chief"}
          size={28}
          label="Chief of Staff"
          animated={serviceDown ? false : undefined}
          state={chiefState}
          reaction={chiefReaction}
        />
      </span>
      <span className="composer-plus-chief-name">
        <b>Chief of Staff</b>
        {crewModeToggle ? <small>Reply scope</small> : null}
      </span>
      {crewModeToggle}
    </div>
  );
}

export const COMPOSER_ACTION_CONTRIBUTIONS: readonly ContributionEntry<ComposerActionContributionProps>[] = orderContributions(
  validateContributionEntries<ContributionEntry<ComposerActionContributionProps>>([
    {
      id: "composer.crew-mode",
      order: 5,
      when: ({ crewModeToggle }) => crewModeToggle !== null && crewModeToggle !== undefined && crewModeToggle !== false,
      render: ({ threadId, projectId, busy, serviceDown, crewModeToggle }) => (
        <ComposerCrewModeAction threadId={threadId} projectId={projectId} busy={busy} serviceDown={serviceDown} crewModeToggle={crewModeToggle} />
      ),
    },
    {
      id: "composer.snapshot",
      order: 10,
      when: ({ snapshotButton }) => snapshotButton !== null && snapshotButton !== undefined && snapshotButton !== false,
      render: ({ snapshotButton }) => snapshotButton,
    },
    {
      id: "composer.voice",
      order: 20,
      render: ({ threadId, serviceDown }) => <ComposerVoiceButton threadId={threadId} disabled={serviceDown} menu />,
    },
    {
      id: "composer.crew-actions",
      order: 30,
      render: ({ crewActions }) => crewActions,
    },
  ]),
);

export function ComposerActionContributions({
  props,
  resetKey,
  entries = COMPOSER_ACTION_CONTRIBUTIONS,
}: {
  props: ComposerActionContributionProps;
  resetKey?: unknown;
  entries?: readonly ContributionEntry<ComposerActionContributionProps>[];
}) {
  const ordered = entries === COMPOSER_ACTION_CONTRIBUTIONS ? entries : orderContributions(validateContributionEntries(entries));
  return <>{ordered.map((entry) => <ContributionHost key={entry.id} entry={entry} props={props} resetKey={resetKey} />)}</>;
}
