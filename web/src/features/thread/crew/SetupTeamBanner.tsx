import { navigate } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import type { ProjectSetupStatus } from "../../crew";
import "./crewThread.css";

/** Calm inline prompt shown when Team mode is selected on a non-ready project profile. */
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
      ? "Review proposed team setup"
      : probing
        ? "Scanning project for team setup"
        : "Set up team for this project";

  const detail =
    stale && staleReasons && staleReasons.length > 0
      ? staleReasons.join(" · ")
      : stale
        ? "One or more Crew bot providers need attention before delegating."
        : proposed
          ? "Chief of Staff prepared a team proposal. Confirm setup before delegating in Team mode."
          : probing
            ? "Detecting installed providers and repository checks. Finish setup or run Solo once."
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
