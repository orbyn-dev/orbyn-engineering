import { ArrowLeft, Loader2 } from "lucide-react";
import { useState } from "react";
import { useWaited } from "../../../lib/motion";
import { useAsync } from "../../../lib/useAsync";
import { NativeButton } from "../../../ui/native";
import { plain } from "../model";
import { devicesPlannedApi, usePlannedApiVersion } from "../planned";
import { ToolRow, ToolStepsView } from "./ToolRow";

/**
 * Tool versions (H31): each tool's installed and latest tested version. The service reads installed versions but has no
 * latest-tested comparison, so a row carries no `latest` and the page draws no comparison; the route is built and the
 * web reads it, and a `404` means an older service, where the page says Planned and shows no rows. The mock answers
 * Ready, Update available and Not checked (offline), and the vendor's steps are mock-only: `serviceVersions` sends no
 * steps, so the built route draws rows with no Show steps and no steps panel. Orbyn downloads nothing: Check now
 * re-reads.
 */
export function ToolVersions({ onBack, initialOpenSteps = [] }: { onBack(): void; initialOpenSteps?: readonly string[] }) {
  const seen = usePlannedApiVersion();
  const read = useAsync(`device-versions:${seen}`, (signal) => devicesPlannedApi().versions(signal));
  const [openSteps, setOpenSteps] = useState<ReadonlySet<string>>(() => new Set(initialOpenSteps));
  const versions = read.status === "ready" ? read.data : null;
  const planned = read.status === "ready" && versions === null;
  const compared = versions?.tools.some((tool) => tool.latest !== null) ?? false;
  const checking = read.status === "loading" || read.refreshing;
  const waited = useWaited(checking);

  return (
    <div className="dev-versions">
      <div className="dev-setup-head">
        <div>
          <h3 className="dev-setup-title">Tool versions</h3>
          {versions && !versions.offline && compared ? <p className="dev-note">Checked when the Devices tab opens and once a day. Orbyn compares each tool with the version it was tested with.</p> : null}
        </div>
        {read.status === "error" ? null : (
          <NativeButton size="sm" variant="ghost" onClick={read.reloadNow} disabled={checking || planned}>{checking ? "Checking…" : versions?.checkedAt ? "Check again" : "Check now"}</NativeButton>
        )}
      </div>
      {read.status === "error" ? (
        <div className="dev-fail" role="alert">
          <span>Could not check for updates. {plain(read.error.message, 200)}</span>
          <NativeButton size="sm" variant="ghost" onClick={read.reloadNow}>Try again</NativeButton>
        </div>
      ) : null}
      {checking ? <p className="dev-note" role="status">{waited ? <Loader2 size={14} strokeWidth={1.5} className="spin" aria-hidden /> : null} Checking…</p> : null}
      {planned ? (
        <p className="dev-planned-line" role="status"><span>Tool versions are not available on this service yet. Orbyn shows the versions it finds once the service has a check; it never downloads or installs a toolchain.</span></p>
      ) : null}
      {versions?.offline ? <p className="dev-setup-message" role="status">Could not check for updates. You are offline, so these are the versions found on this computer.</p> : null}
      {versions && !versions.offline && compared && versions.tools.some((tool) => tool.state === "update") ? (
        <p className="dev-setup-message" role="status">
          {`The installed version of ${versions.tools.filter((tool) => tool.state === "update").map((tool) => plain(tool.name, 80)).join(", ")} is older than the version Orbyn was tested with. Devices still start; some screens may look different.`}
        </p>
      ) : null}
      {versions ? (
        <>
          <ul className="dev-tool-list" aria-label="Tool versions">
            {versions.tools.map((tool) => (
              <ToolRow key={tool.id} tool={tool}>
                {compared && tool.steps ? (
                  <NativeButton size="sm" variant="ghost" onClick={() => setOpenSteps((held) => { const next = new Set(held); if (next.has(tool.id)) next.delete(tool.id); else next.add(tool.id); return next; })}>{openSteps.has(tool.id) ? "Hide steps" : "Show steps"}</NativeButton>
                ) : null}
              </ToolRow>
            ))}
          </ul>
          {(compared ? versions.tools.filter((tool) => openSteps.has(tool.id)) : []).map((tool) => <ToolStepsView key={tool.id} tool={tool} />)}
          <p className="dev-note">{versions.checkedAt ? `Checked ${plain(versions.checkedAt, 40)}` : "Not checked yet"}</p>
        </>
      ) : null}
      <div className="dev-setup-foot">
        <NativeButton size="sm" variant="ghost" icon={<ArrowLeft size={14} strokeWidth={1.5} aria-hidden />} onClick={onBack}>Back to devices</NativeButton>
      </div>
    </div>
  );
}
