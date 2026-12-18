import { Fragment, type ReactNode } from "react";
import { ContributionHost, orderContributions, resolveContributionSurfaceMode, validateContributionEntries, type ContributionEntry } from "../../../../product/contributions/registry";
import { BotFace, resolveConfiguredFaceStyle, useCrewProfiles } from "../../../crew";
import { ComposerVoiceButton } from "../../../voice";

export interface ComposerActionContributionProps {
  threadId: string;
  projectId: string;
  busy: boolean;
  serviceDown: boolean;
  snapshotButton: ReactNode;
  crewModeToggle: ReactNode;
}

function ComposerCrewModeAction({ projectId, busy, serviceDown, crewModeToggle }: Pick<ComposerActionContributionProps, "projectId" | "busy" | "serviceDown" | "crewModeToggle">) {
  const chiefFaceStyle = useCrewProfiles((state) => resolveConfiguredFaceStyle(state.global, state.projects[projectId], "chief_of_staff"));
  return (
    <>
      <span title="Chief of Staff" className="composer-chief">
        <BotFace role="chief_of_staff" faceStyle={chiefFaceStyle} size={28} label="Chief of Staff" animated={serviceDown ? false : undefined} state={busy ? "working" : "idle"} />
      </span>
      {crewModeToggle}
    </>
  );
}

export const COMPOSER_ACTION_CONTRIBUTIONS: readonly ContributionEntry<ComposerActionContributionProps>[] = orderContributions(
  validateContributionEntries<ContributionEntry<ComposerActionContributionProps>>([
    {
      id: "composer.snapshot",
      order: 10,
      when: ({ snapshotButton }) => snapshotButton !== null && snapshotButton !== undefined && snapshotButton !== false,
      render: ({ snapshotButton }) => snapshotButton,
    },
    {
      id: "composer.voice",
      order: 20,
      render: ({ threadId, serviceDown }) => <ComposerVoiceButton threadId={threadId} disabled={serviceDown} />,
    },
    {
      id: "composer.crew-mode",
      order: 30,
      render: ({ projectId, busy, serviceDown, crewModeToggle }) => (
        <ComposerCrewModeAction projectId={projectId} busy={busy} serviceDown={serviceDown} crewModeToggle={crewModeToggle} />
      ),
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
  if (resolveContributionSurfaceMode() === "fallback") {
    return (
      <>
        {COMPOSER_ACTION_CONTRIBUTIONS.map((entry) =>
          !entry.when || entry.when(props) ? <Fragment key={entry.id}>{entry.render(props)}</Fragment> : null,
        )}
      </>
    );
  }
  const ordered = entries === COMPOSER_ACTION_CONTRIBUTIONS ? entries : orderContributions(validateContributionEntries(entries));
  return <>{ordered.map((entry) => <ContributionHost key={entry.id} entry={entry} props={props} resetKey={resetKey} />)}</>;
}
