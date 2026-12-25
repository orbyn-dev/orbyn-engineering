import { AlertTriangle, ArrowLeft } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { ApiFailure } from "../../api/client";
import { NETWORK_ERROR } from "../../api/client";
import { routeHref, type Route } from "../state/route";
import { useLayoutWidth } from "../../lib/useLayout";
import { useWaited } from "../../lib/motion";
import { Button, LinkButton } from "../../ui/controls";
import { Logo } from "./Logo";

/** A static skeleton, drawn only if the wait outlasts 400 ms. The label is read at once. */
export function Loading({ label, rows = 4 }: { label: string; rows?: number }) {
  const slow = useWaited(true);
  return (
    <div className="loading" role="status">
      <span className="sr-only">{label}</span>
      {slow
        ? Array.from({ length: rows }, (_, at) => <div key={at} className="skeleton" aria-hidden />)
        : null}
    </div>
  );
}

/** Continue the first paint clock when React replaces the static launch surface. */
const bootDocument = typeof document !== "undefined" && Boolean(document.querySelector("#root > .first-paint"));
export function Splash({ label }: { label: string }) {
  const [elapsed] = useState(() => bootDocument ? performance.now() : 0);
  const slow = useWaited(true, Math.max(0, 400 - elapsed));
  const showStage = useWaited(true, Math.max(0, 2000 - elapsed));
  return (
    <main className="logo-splash" data-restored={elapsed >= 400 || undefined}>
      <span className={showStage || elapsed >= 2000 ? "launch-stage" : "sr-only"} role="status">{label}</span>
      {slow || elapsed >= 400 ? <Logo size={64} /> : null}
    </main>
  );
}

/** Full-page recovery surfaces own the screen heading. Inline errors and empty lists do not. */
function RecoveryPage({ title, children, alert }: { title: string; children: ReactNode; alert?: boolean }) {
  return (
    <div className="recovery-page" role={alert ? "alert" : undefined}>
      <Logo size={48} />
      <h1 tabIndex={-1} data-page-title>{title}</h1>
      {children}
    </div>
  );
}

export function MissingPage({ project = false }: { project?: boolean }) {
  return (
    <RecoveryPage title={project ? "Project not found" : "Page not found"}>
      <p>{project ? "It may have been removed." : "The project may have moved, or you may no longer have access."}</p>
      <LinkButton tone="primary" href={routeHref({ name: "home" })}>
        {project ? "Go to threads" : "Back to workspace"}
      </LinkButton>
    </RecoveryPage>
  );
}

export function ErrorState({
  title,
  failure,
  onRetry,
  compact,
  page,
}: {
  title: string;
  failure: ApiFailure;
  onRetry?: () => void;
  compact?: boolean;
  page?: boolean;
}) {
  const code = (failure.code ?? "").trim();
  const showDetails =
    code.length > 0 &&
    code !== NETWORK_ERROR &&
    code !== "unknown" &&
    code !== "http_error";
  const message = failure.code === NETWORK_ERROR ? "Check that the Orbyn service is running." : failure.message;
  const details = showDetails ? (
    <details>
      <summary>Details</summary>
      <code>{code}</code>
    </details>
  ) : null;
  if (page) {
    return (
      <RecoveryPage title={title} alert>
        <p>{message}</p>
        {details}
        {onRetry ? <Button tone="primary" onClick={onRetry}>Retry</Button> : null}
      </RecoveryPage>
    );
  }
  return (
    <div className={compact ? "error-state error-compact" : "error-state"} role="alert">
      <AlertTriangle size={16} aria-hidden />
      <div className="error-text">
        <strong>{title}</strong>
        <span>{message}</span>
        {details}
      </div>
      {onRetry ? (
        <Button small onClick={onRetry}>
          Retry
        </Button>
      ) : null}
    </div>
  );
}

export function Empty({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <p className="empty-title">{title}</p>
      {children}
    </div>
  );
}

/** Screen identity, plus the explicit way back on one-surface layouts. */
/** In the phone layout a page has no sidebar beside it, so its topbar leads back to the thread list. */
export function NarrowBack({ to }: { to?: Route }) {
  const layout = useLayoutWidth();
  if (layout !== "phone") return null;
  // A page inside a section goes back to that section's list; the rest go to the threads.
  const label = to?.name === "pulls" ? "Back to pull requests" : to?.name === "issues" ? "Back to Issues" : to?.name === "skills" ? "Back to skills" : "Back to threads";
  return (
    <a className="icon-btn" href={routeHref(to ?? { name: "home" })} aria-label={label} title={label}>
      <ArrowLeft size={16} aria-hidden />
    </a>
  );
}
