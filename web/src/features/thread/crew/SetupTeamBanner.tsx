import { navigate } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import type { ProjectSetupStatus } from "../../crew";
import "./crewThread.css";

/** Calm inline prompt shown when Team mode is selected on an unconfigured or stale project profile. */
export function SetupTeamBanner({
  projectId,
  status,
  staleReasons,
  onRunSoloOnce,
}: {
  projectId: string;
  status: ProjectSetupStatus;
  staleReasons?: readonly string[];
  onRunSoloOnce: () => void;
}) {
  if (status === "ready") return null;
  const stale = status === "stale";
  const proposed = status === "proposed";
  const probing = status === "probing";
  const title = stale
    ? "Team setup needs attention"
    : proposed
      ? "Confirm proposed team setup"
      : probing
        ? "Detecting project team setup"
        : "Set up team for this project";
  const detail =
    stale && staleReasons && staleReasons.length > 0
      ? staleReasons.join(" · ")
      : stale
        ? "One or more Crew bot providers need attention before delegating."
        : proposed
          ? "Review and save the proposed team setup before running in Team mode."
          : probing
            ? "Finish team setup before running in Team mode, or choose Run Solo once."
            : "Assign your Chief of Staff and specialist bots before running in Team mode.";

  return (
    <div className="crew-setup-banner" role="status" aria-label="Set up team">
      <div className="crew-setup-banner-copy">
        <span className="crew-setup-banner-title">{title}</span>
        <span className="crew-setup-banner-sub">{detail}</span>
      </div>
      <div className="crew-setup-banner-acts">
        <Button
          small
          tone="primary"
          onClick={() => navigate({ name: "crew", tab: "setup", repo: projectId })}
        >
          Set up team
        </Button>
        <Button small tone="quiet" onClick={onRunSoloOnce}>
          Run Solo once
        </Button>
      </div>
    </div>
  );
}
