import { useContext } from "react";
import { Button } from "../../../ui/controls";
import { hostLink, hostName, PullHost } from "./pullHost";

export function ProviderNotice({ section, message, error, retry }: {
  section?: string;
  message?: string;
  error?: { status: number; code: string } | null;
  retry?(): void;
}) {
  const detail = useContext(PullHost);
  const link = hostLink(detail);
  const host = hostName(detail);
  const stale = error?.code === "pull_head_changed";
  const denied = error?.status === 401 || error?.status === 403;
  const unsupported = error?.status === 422 || error?.code === "unsupported";
  return (
    <section className="pull-card pull-provider-notice">
      {section ? <strong>{section} unavailable</strong> : null}
      <span className="muted">{message ?? (stale ? "This pull request changed. Refresh it to review the latest commit."
        : denied ? "Check your account and permissions in " + host + "."
        : unsupported ? "View this section in " + host + "."
        : "Try again or check the pull request in " + host + ".")}</span>
      <div className="pull-form-actions">
        {retry && !denied && !unsupported ? <Button small onClick={retry}>{stale ? "Refresh pull request" : "Retry"}</Button> : null}
        {link ? <a href={link} target="_blank" rel="noreferrer">Open in {host}</a> : null}
      </div>
    </section>
  );
}
