import type { JSX } from "react";
import type { Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { Button } from "../../../ui/controls";
import { BotFace, BotStatusPill, type BotState } from "../bot-faces";
import { BOT_ROLE_LABELS, toCanonicalBotRole } from "./botRole";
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
import {
  presenceTaskLine,
  type LiveTeamSession,
  type TeamPresenceByRole,
  type TeamSnapshot,
} from "./useCrewTeamPresence";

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

interface CardPresence {
  state: BotState;
  pillLabel: string;
  taskLine: string;
  sessions: readonly LiveTeamSession[];
}

function cardPresence(
  role: CrewRoleConfig,
  presence: TeamPresenceByRole,
): CardPresence {
  const canonical = toCanonicalBotRole(role.role);
  const live = presence[canonical];
  if (live && live.sessions.length > 0) {
    return {
      state: live.state,
      pillLabel: live.label,
      taskLine: presenceTaskLine(live.sessions, role.responsibility),
      sessions: live.sessions,
    };
  }

  return {
    state: "idle",
    pillLabel: "Idle",
    taskLine: role.responsibility,
    sessions: [],
  };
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
  const global = useCrewProfiles((state) => state.global);
  const storedProjects = useCrewProfiles((state) => state.projects);
  const byEngine = useModelStore((state) => state.byEngine);

  const activeProfile = projectId ? storedProjects[projectId] : undefined;
  const resolvedRoles =
    activeProfile && !activeProfile.useGlobalDefaults
      ? activeProfile.roles
      : global.roles;
  const roles = resolvedRoles.filter((role) => role.enabled);
  const uiAnimations = useUi((state) => state.botAnimations);
  const animated = !team.connection && uiAnimations && global.botAnimations !== "off";

  const statusOf = (id: string): ProjectSetupStatus =>
    storedProjects[id]?.status ?? "unconfigured";

  const needsSetup = (status: ProjectSetupStatus) =>
    status === "unconfigured" || status === "stale" || status === "proposed" || status === "probing";

  const selectedProject = projectId
    ? projects.find((project) => project.id === projectId)
    : undefined;
  const bannerProject =
    selectedProject && needsSetup(statusOf(selectedProject.id))
      ? selectedProject
      : projects.find((project) => needsSetup(statusOf(project.id)));
  const bannerStatus = bannerProject ? statusOf(bannerProject.id) : null;

  return (
    <div className="ch-body">
      <TeamRequests needs={needs} onReview={onReviewRequest} />
      <TeamWork team={team} />
      <section className="ch-overview">
        <h2>Your crew</h2>
        <div className="ch-team-grid" role="list" aria-label="Crew team">
          {roles.map((role) => {
            const card = cardPresence(role, team.presence);
            const unavailable = card.sessions.length === 0 && (team.connection || team.unavailable || team.pending);
            const state = unavailable ? "idle" : card.state;
            const label = team.connection === "offline" ? "Offline" : team.connection === "service-down" ? "Disconnected"
              : team.connection === "refreshing" || team.pending ? "Refreshing…" : unavailable ? "Status unavailable" : card.pillLabel;
            const canonical = toCanonicalBotRole(role.role);
            return (
              <article
                key={role.id}
                className="ch-bot-card"
                role="listitem"
                aria-label={role.name}
                data-presence={unavailable ? "unknown" : state}
              >
                <div className="ch-bot-avatar">
                  <BotStatusPill
                    className="ch-bot-floating-pill"
                    role={canonical}
                    state={state}
                    label={label}
                    animated={animated && !unavailable}
                    phaseSeed={role.id}
                  />
                  <BotFace
                    role={canonical}
                    state={state}
                    size={48}
                    reaction={team.reactions[canonical]}
                    halo
                    animated={animated && !unavailable}
                    phaseSeed={role.id}
                  />
                </div>
                <h3 className="ch-card-title">{role.name}</h3>
                <p className="ch-card-task">{BOT_ROLE_LABELS[role.role]}</p>
                {!unavailable ? <div className="ch-card-actions">
                  <CrewTeamSessionPicker
                    roleName={role.name}
                    sessions={card.sessions}
                    onOpenSession={(threadId) => onOpenSession(role, threadId)}
                  />
                </div> : null}
                <details className="ch-role-details">
                  <summary>Bot details</summary>
                  <span className="ch-model-pill">
                    <ProviderLogo provider={role.provider} size={14} decorative />
                    <span className="ch-model-pill-text">
                      {role.provider} · {formatCrewModelLabel(role.model, byEngine[toWireProvider(role.provider)]?.models)}
                    </span>
                  </span>
                  <p className="ch-card-task">{team.connection ? role.responsibility : card.taskLine}</p>
                  <Button tone="quiet" small onClick={() => onEditRole(projectId)}>Edit</Button>
                </details>
              </article>
            );
          })}
        </div>
      </section>
      <TeamResults team={team} />

      {bannerProject ? (
        <section className="ch-setup-banner" aria-label="Project team setup">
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
            <Button
              tone="primary"
              small
              onClick={() => onSetupProject(bannerProject.id)}
            >
              Set up with Chief of Staff
            </Button>
          </div>
        </section>
      ) : null}
    </div>
  );
}
