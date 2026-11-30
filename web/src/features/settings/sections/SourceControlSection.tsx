import { CloudOff, RefreshCw } from "lucide-react";
import { settingsLabel } from "../settingsSearch";
import { useRef } from "react";
import { useConnection } from "../../../product/state/connection";
import { listForges } from "../api";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { IssueTrackersSettings } from "../../issues";
import { SourceControlWriting } from "./SourceControlWriting";
import { HostRow } from "./HostRow";
import { useHostSwitch } from "./useHostSwitch";

export function SourceControlSection() {
  const forges = useAsync("forges", (signal) => listForges(signal));
  const offline = useConnection((state) => state.offline);
  const hosts = useHostSwitch(forges.reload);
  const scannedAt = useRef<number | null>(null);
  if (forges.status === "ready" && !offline) scannedAt.current = Date.now();
  return (
    <>
      <SourceControlWriting />
      <PreferenceGroups groups={[{ title: "", rows: [{
        key: "auto_pull", title: settingsLabel("source-control-automatic-pull"),
        description: "Keep tracked branches up to date in the background",
      }] }]} />
      <IssueTrackersSettings />
      <div className="set-hosts-head">
        <b>Hosts</b>
        <Button small disabled={offline} icon={<RefreshCw size={13} aria-hidden />} onClick={forges.reload}>Rescan</Button>
      </div>
      {hosts.failed ? <p className="banner" role="alert">Couldn’t change that host. {hosts.failed}</p> : null}
      {offline ? <p className="banner" role="status"><CloudOff size={14} aria-hidden />You’re offline. Showing the last scan{scannedAt.current ? ` from ${new Date(scannedAt.current).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false })}` : ""}. Rescan and sign-in are unavailable.</p> : null}
      {forges.status === "loading" ? (
        <><span className="sr-only" role="status">Rescanning your remotes…</span><Loading label="Checking source control" rows={3} /></>
      ) : forges.status === "error" ? (
        <ErrorState title="Couldn't check source control" failure={forges.error} onRetry={forges.reload} />
      ) : forges.data.length === 0 ? (
        <Empty title="No Git hosts found"><p>Add a project with a remote and they appear here.</p>
          <Button small disabled={offline} icon={<RefreshCw size={13} aria-hidden />} onClick={forges.reload}>Rescan</Button></Empty>
      ) : (
        <div className="set-tbl" role="table" aria-label="Hosts">
          {forges.data.map((forge) => (
            <HostRow
              key={forge.id}
              forge={forge}
              off={hosts.off.includes(forge.id) || forge.enabled === false}
              busy={hosts.busy === forge.id}
              offline={offline}
              onTurn={(on) => void hosts.turn(forge.id, on)}
              onRescan={forges.reload}
            />
          ))}
        </div>
      )}
    </>
  );
}
