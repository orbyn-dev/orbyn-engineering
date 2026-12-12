import type { JSX } from "react";
import type { Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { Button } from "../../../ui/controls";
import { BotFace, BotStatusPill, type BotState } from "../bot-faces";
import { toCanonicalBotRole } from "./botRole";
import { friendlyTaskTitle } from "./crewFormat";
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
} from "./useCrewTeamPresence";

export interface CrewTeamTabProps {
  projectId: string | null;
  projects: readonly Project[];
  activeCrewsCount: number;
  activeLabel?: string;
  presence: TeamPresenceByRole;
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
  activeCrewsCount: number,
  activeLabel?: string,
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

  const safeLabel = activeLabel
    ? friendlyTaskTitle(activeLabel, "Active team run")
    : undefined;
  if (activeCrewsCount > 0) {
    if (role.role === "chief") {
      return {
        state: "thinking",
        pillLabel: "Planning",
        taskLine: safeLabel
          ? `Coordinating ${safeLabel}`
          : role.responsibility,
        sessions: [],
      };
    }
    if (role.role === "build") {
      return {
        state: "working",
        pillLabel: "Building app",
        taskLine: safeLabel
          ? `${safeLabel}${role.isolatedWorktree ? " · isolated worktree" : ""}`
          : role.responsibility,
        sessions: [],
      };
    }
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
  activeCrewsCount,
  activeLabel,
  presence,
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
  const animated = uiAnimations && global.botAnimations !== "off";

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
      <div className="ch-team-grid" role="list" aria-label="Crew team">
        {roles.map((role) => {
          const card = cardPresence(role, presence, activeCrewsCount, activeLabel);
          return (
            <article
              key={role.id}
              className="ch-bot-card"
              role="listitem"
              aria-label={role.name}
              data-presence={card.state}
            >
              <div className="ch-bot-avatar">
                <BotStatusPill
                  className="ch-bot-floating-pill"
                  role={toCanonicalBotRole(role.role)}
                  state={card.state}
                  label={card.pillLabel}
                  animated={animated}
                  phaseSeed={role.id}
                />
                <BotFace
                  role={toCanonicalBotRole(role.role)}
                  state={card.state}
                  size={56}
                  halo
                  animated={animated}
                  phaseSeed={role.id}
                />
              </div>
              <h2 className="ch-card-title">{role.name}</h2>
              <span className="ch-model-pill">
                <ProviderLogo provider={role.provider} size={14} decorative />
                <span className="ch-model-pill-text">
                  {role.provider} · {formatCrewModelLabel(role.model, byEngine[toWireProvider(role.provider)]?.models)}
                </span>
              </span>
              <p className="ch-card-task">{card.taskLine}</p>
              <div className="ch-card-actions">
                <CrewTeamSessionPicker
                  roleName={role.name}
                  sessions={card.sessions}
                  onOpenSession={(threadId) => onOpenSession(role, threadId)}
                />
                <Button
                  tone="quiet"
                  small
                  onClick={() => onEditRole(projectId)}
                >
                  Edit
                </Button>
              </div>
            </article>
          );
        })}
      </div>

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
