import { useEffect, useState, type ReactNode } from "react";
import { useCrewFlag, useCrewProfiles, type CrewThreadMode } from "../../crew";
import { SetupTeamBanner, ThreadModeToggle } from "../../thread";

/**
 * Provides the Team | Solo mode toggle, inline "Set up team" prompt, and SetupGate guard
 * for `DraftView` when Crew Preview is active and a project is selected.
 */
export function useDraftCrewControls(projectId: string | null, busy: boolean): {
  mode: CrewThreadMode;
  setupBlocked: boolean;
  blockedMessage: string;
  modeToggle: ReactNode;
  setupBanner: ReactNode;
} {
  const crewEnabled = useCrewFlag();
  const globalMode = useCrewProfiles((state) => state.global.defaultThreadMode);
  const storedProfile = useCrewProfiles((state) =>
    projectId ? state.projects[projectId] : undefined,
  );
  const hydrateProject = useCrewProfiles((state) => state.hydrateProject);
  const [modeOverride, setModeOverride] = useState<CrewThreadMode | null>(null);
  const [soloOnce, setSoloOnce] = useState(false);

  useEffect(() => {
    setModeOverride(null);
    setSoloOnce(false);
    if (!crewEnabled || !projectId) return;
    const abort = new AbortController();
    void hydrateProject(projectId, abort.signal);
    return () => abort.abort();
  }, [crewEnabled, projectId, hydrateProject]);

  const mode: CrewThreadMode =
    modeOverride ?? storedProfile?.defaultThreadMode ?? globalMode;
  const profileStatus = storedProfile?.status ?? "unconfigured";

  const modeToggle: ReactNode =
    crewEnabled && projectId !== null ? (
      <ThreadModeToggle
        mode={mode}
        disabled={busy}
        onChange={(next) => {
          setModeOverride(next);
          setSoloOnce(false);
        }}
      />
    ) : null;

  const setupBlocked =
    crewEnabled &&
    projectId !== null &&
    mode === "team" &&
    !soloOnce &&
    (profileStatus === "unconfigured" || profileStatus === "stale");

  const blockedMessage =
    profileStatus === "stale" && storedProfile?.staleReasons && storedProfile.staleReasons.length > 0
      ? `Team setup needs attention: ${storedProfile.staleReasons.join(" · ")}. Use Set up team or Run Solo once.`
      : "Set up your project team before starting in Team mode, or choose Run Solo once.";

  const setupBanner: ReactNode = setupBlocked ? (
    <SetupTeamBanner
      projectId={projectId}
      status={profileStatus}
      staleReasons={storedProfile?.staleReasons}
      onRunSoloOnce={() => {
        setSoloOnce(true);
        setModeOverride("solo");
      }}
    />
  ) : null;

  return { mode, setupBlocked, blockedMessage, modeToggle, setupBanner };
}
