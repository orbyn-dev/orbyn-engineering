import type { JSX } from "react";
import type { Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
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

export interface CrewTeamTabProps {
  projectId: string | null;
  projects: readonly Project[];
  activeCrewsCount: number;
  activeLabel?: string;
  onOpenSession(role: CrewRoleConfig): void;
  onEditRole(projectId: string | null): void;
  onSetupProject(projectId: string): void;
}

function cardPresence(
  role: CrewRoleConfig,
  activeCrewsCount: number,
  activeLabel?: string,
): { state: BotState; pillLabel: string; taskLine: string } {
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
      };
    }
    if (role.role === "build") {
      return {
        state: "working",
        pillLabel: "Building",
        taskLine: safeLabel
          ? `${safeLabel}${role.isolatedWorktree ? " · isolated worktree" : ""}`
          : role.responsibility,
      };
    }
  }
  return {
    state: "idle",
    pillLabel: "Idle",
    taskLine: role.responsibility,
  };
}

export function CrewTeamTab({
  projectId,
  projects,
  activeCrewsCount,
  activeLabel,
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
          const presence = cardPresence(role, activeCrewsCount, activeLabel);
          return (
            <article
              key={role.id}
              className="ch-bot-card"
              role="listitem"
              aria-label={role.name}
            >
              <div className="ch-bot-avatar">
                <BotStatusPill
                  className="ch-bot-floating-pill"
                  role={toCanonicalBotRole(role.role)}
                  state={presence.state}
                  label={presence.pillLabel}
                  animated={animated}
                />
                <BotFace
                  role={toCanonicalBotRole(role.role)}
                  state={presence.state}
                  size={56}
                  halo
                  animated={animated}
                />
              </div>
              <h2 className="ch-card-title">{role.name}</h2>
              <span className="ch-model-pill">
                {role.provider} · {formatCrewModelLabel(role.model, byEngine[toWireProvider(role.provider)]?.models)}
              </span>
              <p className="ch-card-task">{presence.taskLine}</p>
              <div className="ch-card-actions">
                <Button
                  tone="quiet"
                  small
                  onClick={() => onOpenSession(role)}
                >
                  Open session
                </Button>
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
