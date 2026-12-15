import { useMemo, useState, type JSX } from "react";
import type { Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { NativeButton, StatusPill } from "../../../ui/native";
import { BotFace } from "../bot-faces";
import { CrewHubPlanPeek } from "../redesign/CrewHubPlanPeek";
import { LivingCollabStrip } from "../redesign/LivingCollabStrip";
import { isActiveBotState, resolveCrewRoleCard } from "../redesign/crewRedesignModel";
import { BOT_ROLE_LABELS } from "./botRole";
import type { NeedsState } from "../needsyou/useNeedsYou";
import { TeamRequests, TeamResults, TeamWork } from "./TeamOverview";
import { toWireProvider } from "./crewProfileCodec";
import {
  formatCrewModelLabel,
  useCrewProfiles,
  type CrewRoleConfig,
  type ProjectSetupStatus,
} from "./crewProfileStore";
import { CrewTeamSessionPicker } from "./CrewTeamSessionPicker";
import type { TeamSnapshot } from "./useCrewTeamPresence";

export interface CrewTeamTabProps {
  projectId: string | null;
  projects: readonly Project[];
  team: TeamSnapshot;
  needs: NeedsState | undefined;
  onReviewRequest(id?: string): void;
  onOpenSession(role: CrewRoleConfig, threadId?: string): void;
  onEditRole(projectId: string | null): void;
  onSetupProject(projectId: string): void;
}

function needsSetup(status: ProjectSetupStatus): boolean {
  return (
    status === "unconfigured" ||
    status === "stale" ||
    status === "proposed" ||
    status === "probing"
  );
}

export function CrewTeamTab({
  projectId,
  projects,
  team,
  needs,
  onReviewRequest,
  onOpenSession,
  onEditRole,
  onSetupProject,
}: CrewTeamTabProps): JSX.Element {
  const globalRoles = useCrewProfiles((state) => state.global.roles);
  const globalBotAnimations = useCrewProfiles((state) => state.global.botAnimations);
  const activeProfile = useCrewProfiles((state) =>
    projectId ? state.projects[projectId] : undefined,
  );
  const byEngine = useModelStore((state) => state.byEngine);

  const selectedProject = useMemo(
    () => (projectId ? projects.find((project) => project.id === projectId) : undefined),
    [projectId, projects],
  );

  // Narrow selector returns a primitive string so unrelated project profile updates never re-render this tab.
  const bannerKey = useCrewProfiles((state) => {
    const statusOf = (id: string): ProjectSetupStatus =>
      state.projects[id]?.status ?? "unconfigured";
    const target =
      selectedProject && needsSetup(statusOf(selectedProject.id))
        ? selectedProject
        : projects.find((project) => needsSetup(statusOf(project.id)));
    return target ? `${target.id}::${statusOf(target.id)}` : "";
  });

  const [bannerProjectId, bannerStatus] = bannerKey
    ? (bannerKey.split("::") as [string, ProjectSetupStatus])
    : [null, null];
  const bannerProject = bannerProjectId
    ? projects.find((project) => project.id === bannerProjectId)
    : undefined;

  const resolvedRoles =
    activeProfile && !activeProfile.useGlobalDefaults
      ? activeProfile.roles
      : globalRoles;
  const roles = useMemo(
    () => resolvedRoles.filter((role) => role.enabled),
    [resolvedRoles],
  );

  const uiAnimations = useUi((state) => state.botAnimations);
  const animated = !team.connection && uiAnimations && globalBotAnimations !== "off";

  const resolvedCards = useMemo(
    () => roles.map((role) => resolveCrewRoleCard(role, team)),
    [roles, team],
  );

  const [pickedPeekRoleId, setPickedPeekRoleId] = useState<string | null>(null);
  const defaultPeekRoleId =
    resolvedCards.find((card) => isActiveBotState(card.state))?.role.id ??
    resolvedCards[0]?.role.id ??
    null;
  const selectedPeekRoleId =
    pickedPeekRoleId && resolvedCards.some((card) => card.role.id === pickedPeekRoleId)
      ? pickedPeekRoleId
      : defaultPeekRoleId;

  return (
    <div className="ch-body cr-hub-body">
      <TeamRequests needs={needs} onReview={onReviewRequest} />
      <TeamWork team={team} />

      <section className="ch-overview">
        <h2>Your crew</h2>
        <div
          className="ch-team-grid cr-team-grid"
          role="list"
          aria-label="Crew team"
        >
          {resolvedCards.map((card) => {
            const { role, canonical, state, pillLabel, tone, taskLine, sessions, unavailable } =
              card;
            const isPeeked = role.id === selectedPeekRoleId;
            return (
              <article
                key={role.id}
                className="ch-bot-card cr-bot-card"
                role="listitem"
                aria-label={role.name}
                data-presence={unavailable ? "unknown" : state}
                data-peeked={isPeeked ? "true" : "false"}
              >
                <div className="ch-bot-head">
                  <div className="ch-bot-identity">
                    <BotFace
                      role={canonical}
                      state={state}
                      size={32}
                      reaction={team.reactions[canonical]}
                      halo
                      animated={animated && !unavailable}
                      phaseSeed={role.id}
                    />
                    <div className="ch-bot-titles">
                      <h3 className="ch-card-title">{role.name}</h3>
                      <span className="ch-card-role">
                        {BOT_ROLE_LABELS[role.role]}
                      </span>
                    </div>
                  </div>
                  <StatusPill tone={tone} label={pillLabel} />
                </div>

                <span className="ch-model-pill cr-model-row">
                  <ProviderLogo provider={role.provider} size={14} decorative />
                  <span className="ch-model-pill-text">
                    {role.provider} ·{" "}
                    {formatCrewModelLabel(
                      role.model,
                      byEngine[toWireProvider(role.provider)]?.models,
                    )}
                  </span>
                </span>

                <p className="ch-card-resp">{taskLine}</p>

                <div className="ch-card-footer">
                  <div className="cr-card-actions-left">
                    <NativeButton
                      variant="secondary"
                      size="sm"
                      className="cr-pill-btn"
                      onClick={() => onEditRole(projectId)}
                    >
                      Edit
                    </NativeButton>
                    {!unavailable ? (
                      <CrewTeamSessionPicker
                        roleName={role.name}
                        sessions={sessions}
                        onOpenSession={(threadId) => onOpenSession(role, threadId)}
                      />
                    ) : null}
                  </div>
                  <NativeButton
                    variant="primary"
                    size="sm"
                    className="cr-pill-btn"
                    aria-pressed={isPeeked}
                    onClick={() => setPickedPeekRoleId(role.id)}
                  >
                    Peek
                  </NativeButton>
                </div>
              </article>
            );
          })}
        </div>
      </section>

      <LivingCollabStrip
        cards={resolvedCards}
        selectedRoleId={selectedPeekRoleId}
        animated={animated}
        onSelectRole={setPickedPeekRoleId}
      />

      <CrewHubPlanPeek
        cards={resolvedCards}
        selectedRoleId={selectedPeekRoleId}
        team={team}
        needs={needs}
        animated={animated}
      />

      <TeamResults team={team} />

      {bannerProject ? (
        <section
          className="ch-setup-banner cr-setup-banner"
          aria-label="Project team setup"
        >
          <BotFace
            role="chief_of_staff"
            state="thinking"
            size={28}
            halo
            animated={animated}
          />
          <div className="ch-banner-copy">
            <strong>
              {bannerStatus === "stale"
                ? `${bannerProject.name} · Team setup needs a refresh`
                : bannerStatus === "proposed"
                  ? `${bannerProject.name} · Team proposal ready to review`
                  : bannerStatus === "probing"
                    ? `${bannerProject.name} · Scanning repository for team setup`
                    : `${bannerProject.name} · New project — not set up yet`}
            </strong>
            <span>Chief of Staff can scan this repository and propose roles.</span>
          </div>
          <div className="ch-banner-actions">
            <NativeButton
              variant="primary"
              size="sm"
              className="cr-pill-btn"
              onClick={() => onSetupProject(bannerProject.id)}
            >
              Set up with Chief of Staff
            </NativeButton>
          </div>
        </section>
      ) : null}
    </div>
  );
}
