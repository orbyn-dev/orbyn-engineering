import { useMemo, type JSX } from "react";
import type { Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { NativeButton, StatusPill } from "../../../ui/native";
import { BotFace, normalizeBotSilhouette, resolveBotColor } from "../bot-faces";
import { resolveCrewRoleCard } from "../redesign/crewRedesignModel";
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
    const target = selectedProject && needsSetup(statusOf(selectedProject.id)) ? selectedProject : null;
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

  return (
    <div className="ch-body cr-hub-body">
      <TeamRequests needs={needs} onReview={onReviewRequest} />
      <TeamWork team={team} />

      <section className="ch-overview ch-roster">
        <h2>Your crew</h2>
        {roles.length === 0 ? <p>No roles are enabled. Choose Add bot to set up this project.</p> : null}
        <div
          className="ch-team-grid cr-team-grid"
          role="list"
          aria-label="Crew team"
        >
          {resolvedCards.map((card) => {
            const { role, canonical, state, pillLabel, tone, taskLine, sessions, unavailable } =
              card;
            const roleShape = role.faceStyle === "mochi"
              ? normalizeBotSilhouette(role.savedFace?.face_shape, canonical)
              : undefined;
            const roleColor = resolveBotColor(role.savedFace?.face_color, canonical);
            return (
              <article
                key={role.id}
                className="ch-bot-card cr-bot-card"
                role="listitem"
                aria-label={role.name}
                data-presence={unavailable ? "unknown" : state}
              >
                <div className="ch-bot-head">
                  <div className="ch-bot-identity">
                    <BotFace
                      role={canonical}
                      faceStyle={role.faceStyle}
                      shape={roleShape}
                      color={roleColor.id ?? roleColor.bg}
                      state={state}
                      size={32}
                      reaction={team.reactions[canonical]}
                      halo
                      animated={animated && !unavailable}
                      phaseSeed={sessions[0]?.botId ?? role.id}
                    />
                    <div className="ch-bot-titles">
                      <h3 className="ch-card-title">{role.name}</h3>
                      {role.name !== BOT_ROLE_LABELS[role.role] && (
                        <span className="ch-card-role">{BOT_ROLE_LABELS[role.role]}</span>
                      )}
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
                        chief={role.role === "chief"} roleName={role.name}
                        sessions={sessions}
                        onOpenSession={(threadId) => onOpenSession(role, threadId)}
                      />
                    ) : null}
                  </div>
                </div>
              </article>
            );
          })}
        </div>
      </section>

      <TeamResults team={team} />

      {bannerProject ? (
        <section
          className="ch-setup-banner cr-setup-banner"
          aria-label="Project team setup"
        >
          {(() => {
            const chiefRole = resolvedRoles.find((r) => r.role === "chief");
            const chiefStyle = chiefRole?.faceStyle;
            const chiefColor = resolveBotColor(chiefRole?.savedFace?.face_color, "chief_of_staff");
            const chiefShape = !chiefStyle || chiefStyle === "mochi"
              ? normalizeBotSilhouette(chiefRole?.savedFace?.face_shape, "chief_of_staff")
              : undefined;
            return (
              <BotFace
                role="chief_of_staff"
                faceStyle={chiefStyle}
                shape={chiefShape}
                color={chiefColor.id ?? chiefColor.bg}
                phaseSeed="chief"
                state={bannerStatus === "probing" ? "thinking" : "idle"}
                size={28}
                halo
                animated={animated}
              />
            );
          })()}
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
