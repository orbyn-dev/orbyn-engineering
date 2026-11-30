import type { ServiceProcess } from "../../../generated/ServiceProcess";
import { uptime } from "../../../lib/format";
import { Button } from "../../../ui/controls";
import type { HostRow } from "../../enginehost";
import { HostProcessRows } from "../engineHost/HostProcesses";
import { SettingRow } from "../rows/SettingRow";

/** The service's processes under Processes, above the engine hosts. Pause and Resume are left out where the service cannot take them. */
export function ServiceProcesses({ processes, hosts, reloadHosts, canPause, onPause, onStop }: {
  processes: ServiceProcess[];
  hosts: HostRow[];
  reloadHosts(): void;
  canPause: boolean;
  onPause(process: ServiceProcess): void;
  onStop(process: ServiceProcess): void;
}) {
  if (processes.length === 0 && hosts.length === 0) return <p className="setting-line-desc">Nothing is running long.</p>;
  return <ul className="setting-list" aria-label="Processes">
    <HostProcessRows rows={hosts} reload={reloadHosts} />
    {processes.map((process) => {
      const pausedSeconds = process.paused_seconds;
      return <li key={process.pid}>
        <SettingRow title={process.name} description={pausedSeconds !== null ? `Paused ${uptime(pausedSeconds)}` : `Running ${uptime(process.running_seconds)}`}>
          {canPause ? <Button small tone="quiet" aria-label={`${pausedSeconds !== null ? "Resume" : "Pause"} ${process.name}`} onClick={() => onPause(process)}>{pausedSeconds !== null ? "Resume" : "Pause"}</Button> : null}
          <button type="button" className="set-red-link" aria-label={`Stop ${process.name}`} onClick={() => onStop(process)}>Stop</button>
        </SettingRow>
      </li>;
    })}
  </ul>;
}
