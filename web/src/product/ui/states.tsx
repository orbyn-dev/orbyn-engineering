import { AlertTriangle, ArrowLeft } from "lucide-react";
import { useState, type ReactNode, type Ref } from "react";
import type { ApiFailure } from "../../api/client";
import { NETWORK_ERROR } from "../../api/client";
import { routeHref, type Route } from "../state/route";
import { useLayoutWidth } from "../../lib/useLayout";
import { useWaited } from "../../lib/motion";
import { NativeButton } from "../../ui/native";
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

export function ErrorState({
  title,
  failure,
  onRetry,
  retryRef,
  compact,
  heading = "strong",
  hint,
}: {
  title: string;
  failure: ApiFailure;
  onRetry?: () => void;
  retryRef?: Ref<HTMLButtonElement>;
  compact?: boolean;
  heading?: "h1" | "h2" | "strong";
  hint?: string;
}) {
  const code = (failure.code ?? "").trim();
  const showDetails =
    code.length > 0 &&
    code !== NETWORK_ERROR &&
    code !== "unknown" &&
    code !== "http_error";
  return (
    <div className={compact ? "error-state error-compact" : "error-state"} role="alert">
      <AlertTriangle size={16} aria-hidden />
      <div className="error-text">
        {heading === "h1" ? (
          <h1 className="error-title" data-page-title tabIndex={-1}>{title}</h1>
        ) : heading === "h2" ? (
          <h2 className="error-title">{title}</h2>
        ) : (
          <strong>{title}</strong>
        )}
        <span>
          {hint ?? (failure.code === NETWORK_ERROR ? "Check that the Orbyn service is running." : failure.message)}
        </span>
        {showDetails ? (
          <details>
            <summary>Details</summary>
            <code>{code}</code>
          </details>
        ) : null}
      </div>
      {onRetry ? (
        <NativeButton ref={retryRef} size="sm" onClick={onRetry}>
          Retry
        </NativeButton>
      ) : null}
    </div>
  );
}

export function Empty({
  title,
  heading = "p",
  children,
}: {
  title: string;
  heading?: "h1" | "h2" | "p";
  children?: ReactNode;
}) {
  return (
    <div className="empty">
      {heading === "h1" ? (
        <h1 className="empty-title" data-page-title tabIndex={-1}>{title}</h1>
      ) : heading === "h2" ? (
        <h2 className="empty-title">{title}</h2>
      ) : (
        <p className="empty-title">{title}</p>
      )}
      {children}
    </div>
  );
}

/** In the phone layout a page has no sidebar beside it, so its topbar leads back to the thread list. */
export function NarrowBack({ to }: { to?: Route }) {
  const layout = useLayoutWidth();
  if (layout !== "phone") return null;
  // A page inside a section goes back to that section's list; the rest go to the threads.
  const label =
    to?.name === "pulls"
      ? "Back to pull requests"
      : to?.name === "issues"
        ? "Back to Issues"
        : to?.name === "skills"
          ? "Back to skills"
          : to?.name === "plugins"
            ? "Back to plugins"
            : "Back to threads";
  return (
    <a className="icon-btn" href={routeHref(to ?? { name: "home" })} aria-label={label} title={label}>
      <ArrowLeft size={16} aria-hidden />
    </a>
  );
}
