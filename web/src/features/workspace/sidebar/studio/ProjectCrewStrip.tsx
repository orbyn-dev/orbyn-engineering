import { memo, useMemo } from "react";
import type { Thread } from "../../../../api/types";
import { routeHref } from "../../../../product/state/route";
import { BotFace, useCrewProfiles } from "../../../crew";
import type { DelegatedBotSummary } from "../threadBots";
import { deriveProjectCrewStrip } from "./projectDockModel";
import "./projectDock.css";

interface ProjectCrewStripProps {
  focusedProjectId: string | null;
  crewPreview: boolean;
  threads: readonly Thread[];
  botsByThread: ReadonlyMap<string, readonly DelegatedBotSummary[]>;
  unconfiguredProjects: ReadonlySet<string>;
}

export const ProjectCrewStrip = memo(function ProjectCrewStrip({
  focusedProjectId,
  crewPreview,
  threads,
  botsByThread,
  unconfiguredProjects,
}: ProjectCrewStripProps) {
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) =>
    focusedProjectId ? state.projects[focusedProjectId] : undefined,
  );

  const model = useMemo(
    () =>
      deriveProjectCrewStrip({
        focusedProjectId,
        crewPreview,
        threads,
        botsByThread,
        unconfiguredProjects,
        globalProfile,
        projectProfile,
      }),
    [
      focusedProjectId,
      crewPreview,
      threads,
      botsByThread,
      unconfiguredProjects,
      globalProfile,
      projectProfile,
    ],
  );

  if (!model || !focusedProjectId) return null;

  const crewHref = routeHref({
    name: "crew",
    tab: "team",
    repo: focusedProjectId,
  });

  return (
    <section
      className="studio-crew-box"
      aria-label="Project Crew"
      data-crew-strip="true"
    >
      <div className="studio-crew-head">
        <span className="studio-crew-label">Project Crew</span>
        <span
          className={
            model.activeCount > 0
              ? "studio-crew-status"
              : "studio-crew-status is-idle"
          }
        >
          {model.activeCount > 0 ? (
            <>
              <span className="studio-live-dot" aria-hidden="true" />
              <span>{model.activeCount} active</span>
            </>
          ) : (
            <span>Ready</span>
          )}
        </span>
      </div>
      <div className="studio-crew-row">
        {model.members.map((member) => (
          <a
            key={member.id}
            className="studio-crew-item"
            href={crewHref}
            data-crew-role={member.role}
            data-active={member.state !== "idle" ? "true" : undefined}
            aria-label={`${member.label} (${member.state}) — open Project Crew`}
            title={`${member.label} · ${member.state}`}
          >
            <span className="studio-crew-avatar-wrap" aria-hidden="true">
              <span
                className="studio-crew-ring"
                data-role={member.role}
                data-state={member.state}
              />
              <BotFace
                role={member.role}
                faceStyle={member.faceStyle}
                state={member.state}
                size={28}
                halo={false}
              />
            </span>
            <span className="studio-crew-name">{member.label}</span>
          </a>
        ))}
      </div>
    </section>
  );
});
