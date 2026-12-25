import { useEffect, useState } from "react";
import { onRedactionChange, readSecrets } from "../../../api/redaction";
import type { RedactionSettings } from "../../../generated/RedactionSettings";
import { useAsync } from "../../../lib/useAsync";
import { navigate, routeHref } from "../../../product/state/route";

/**
 * Neutral header chip shown beside the branch when "What agents read" redaction is off for this thread's project.
 * Never red: nothing failed, and clicking opens Settings › Privacy & Redaction › Manage.
 */
export function RedactionOffChip({ projectId }: { projectId: string }) {
  const read = useAsync("settings-secrets", (signal) => readSecrets(signal), { keep: true });
  const [live, setLive] = useState<RedactionSettings | null>(null);
  useEffect(() => onRedactionChange(setLive), []);
  const settings = live ?? read.data;
  const off = settings !== null && (!settings.agents || settings.projects_off.some((project) => project.id === projectId));
  if (!off) return null;
  const target = { name: "settings", section: "secrets", row: "projects-off" } as const;
  return (
    <a
      className="page-sub-item redact-off-chip"
      href={routeHref(target)}
      title="Redaction is off for this project"
      aria-label="Redaction off — open Settings › Privacy & Redaction › Manage"
      onClick={(event) => {
        event.preventDefault();
        navigate(target);
      }}
    >
      <span className="redact-off-dot" aria-hidden="true" />
      <span>Redaction off</span>
    </a>
  );
}
