import { RefreshCw } from "lucide-react";
import { useState } from "react";
import type { DeviceUsageSummary, UsageReport } from "../../api/types";
import { NativeButton } from "../../ui/native";
import { formatSyncAge } from "./usageModel";
import type { ScanProgress } from "./useUsageScan";

/** A scan older than this is shown dimmed and says how old it is (usage-env-stale). */
export const USAGE_STALE_MS = 24 * 60 * 60 * 1000;

/** The engines whose history this computer holds: the provider filter lists only these. */
export const foundEngines = (report: UsageReport | null) => (report?.engines ?? []).filter((engine) => engine.status !== "no_history");

/** Whether the last scan is old enough to dim the figures. A scan time that can't be read is not called old. */
export function isStale(report: UsageReport, now: number): boolean {
  const at = Date.parse(report.scanned_at);
  return !Number.isNaN(at) && now - at > USAGE_STALE_MS;
}

/** "3 days ago", "26 hours ago": whole units, for a scan old enough to be stale. */
export function scanAge(scannedAt: string, now: number): string {
  const hours = Math.max(0, Math.floor((now - Date.parse(scannedAt)) / 3_600_000));
  const plural = (count: number, unit: string) => `${count} ${unit}${count === 1 ? "" : "s"} ago`;
  return hours < 48 ? plural(hours, "hour") : plural(Math.floor(hours / 24), "day");
}

const files = (count: number) => `${count} ${count === 1 ? "file" : "files"}`;

/** One line per engine, named as the provider picker names it: engines with unreadable files first, then none, then clean. */
export function detailLines(report: UsageReport, nameOf: (engine: string) => string) {
  const rank = (engine: UsageReport["engines"][number]) => (engine.status === "no_history" ? 1 : engine.files_skipped > 0 ? 0 : 2);
  const text = (engine: UsageReport["engines"][number]) => {
    const name = nameOf(engine.engine);
    if (engine.status === "no_history") return `${name}: no history on this computer.`;
    if (engine.files_skipped > 0) return `${name}: ${files(engine.files_skipped)} could not be read.`;
    return `${name}: ${files(engine.files_scanned)} read.`;
  };
  return report.engines
    .map((engine, at) => ({ engine: engine.engine, text: text(engine), path: engine.history_path, rank: rank(engine), at }))
    .sort((x, y) => x.rank - y.rank || x.at - y.at);
}

/** The one line under the filters: what was scanned, with Details and Scan again (usage-env-filter, usage-env-stale). */
export function ScanLine({
  report,
  stale,
  now,
  pending,
  progress,
  selectedDevice,
  devices,
  nameOf,
  onScan,
}: {
  report: UsageReport;
  stale: boolean;
  now: number;
  pending: boolean;
  /** How far a running scan has got; null when none is running or it is not counted yet. */
  progress?: ScanProgress | null;
  selectedDevice?: string;
  devices?: readonly DeviceUsageSummary[];
  nameOf(engine: string): string;
  onScan(): void;
}) {
  const [open, setOpen] = useState(false);
  const read = report.engines.reduce((sum, engine) => sum + engine.files_scanned, 0);
  const unreadable = report.engines.reduce((sum, engine) => sum + engine.files_skipped, 0);
  const at = new Date(report.scanned_at);
  const when = Number.isNaN(at.getTime()) ? report.scanned_at : at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const peer =
    selectedDevice && selectedDevice !== "all" && selectedDevice !== "local"
      ? devices?.find((d) => d.device_id === selectedDevice)
      : undefined;
  return (
    <div className="usage-scan" role="group" aria-label="Scan status">
      <div className="usage-scan-line">
        <span>
          {pending && progress ? (
            <>
              Scanning <b>this computer</b> … {progress.done.toLocaleString("en-US")} of {files(progress.total)}
            </>
          ) : stale ? (
            <>
              {peer ? <>Showing last scan for <b>{peer.device_name}</b></> : "Showing the last scan"}: <b>{scanAge(report.scanned_at, now)}</b> · <b>{files(read)} read</b>
            </>
          ) : devices && devices.length > 1 && (!selectedDevice || selectedDevice === "all") ? (
            <>
              All <b>{devices.length} computers</b> · Scanned this computer at {when} · <b>{files(read)} read</b>
            </>
          ) : selectedDevice && selectedDevice !== "all" && selectedDevice !== "local" ? (
            <>
              Synced from <b>{peer?.device_name ?? selectedDevice}</b>
              {peer ? ` (${formatSyncAge(peer.scanned_at, now)})` : ""} · <b>{files(read)} read</b>
            </>
          ) : (
            <>
              Scanned <b>this computer</b> at {when} · <b>{files(read)} read</b>
            </>
          )}
          {unreadable > 0 && !(pending && progress) ? ` · ${unreadable} unreadable` : ""}
          {pending ? (
            <span className="usage-scan-status" role="status">
              {" · "}Refreshing usage…
            </span>
          ) : null}
        </span>
        <NativeButton
          size="sm"
          variant="secondary"
          aria-expanded={open}
          aria-controls={open ? "usage-scan-details" : undefined}
          onClick={() => setOpen(!open)}
        >
          Details
        </NativeButton>
        <NativeButton
          size="sm"
          variant="secondary"
          disabled={pending}
          icon={<RefreshCw size={12} strokeWidth={1.5} className={pending ? "spin" : undefined} aria-hidden />}
          onClick={onScan}
        >
          Scan again
        </NativeButton>
      </div>
      {open ? (
        <ul id="usage-scan-details" className="usage-scan-details" aria-label="Scan details">
          {detailLines(report, nameOf).map((line) => (
            <li key={line.engine}>
              {line.text}
              {line.path ? <> Read from <code>{line.path}</code>.</> : null}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
