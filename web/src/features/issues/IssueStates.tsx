import { CircleDot, Copy, RefreshCw, Search, X } from "lucide-react";
import type { ReactNode } from "react";
import { navigate } from "../../product/state/route";
import { Button } from "../../ui/controls";
import { TRACKER_KINDS, type IssueList, type TrackerKind, type TrackerRow } from "./contract";
import { TRACKER_BADGES, trackerName } from "./model";

/** The one-block states of the list: nothing to show, no way to reach the tracker, no tracker at all. */
export function Block({ icon, title, children, actions, heading = true, className }: { icon: ReactNode; title: string; children?: ReactNode; actions?: ReactNode; heading?: boolean; className?: string }) {
  return (
    <div className={className ? `iss-block ${className}` : "iss-block"}>
      {icon}
      {heading ? <h2>{title}</h2> : <b>{title}</b>}
      {children ? <p>{children}</p> : null}
      {actions ? <div className="iss-block-actions">{actions}</div> : null}
    </div>
  );
}

export const NotReported = () => (
  <Block icon={<CircleDot size={16} aria-hidden />} title="Issues are not available">
    This service does not report issues.
  </Block>
);

export const NoIssues = ({ where, state }: { where: string; state: "open" | "closed" | "all" }) => (
  <Block icon={<CircleDot size={16} aria-hidden />} title={state === "all" ? "No issues" : `No ${state} issues`}>
    <span>{state === "all" ? `Issues from ${where} show up here.` : `${state === "open" ? "Open" : "Closed"} issues from ${where} show up here.`}</span>{" "}
    <span>Issues are created in the tracker itself.</span>
  </Block>
);

export const Unreachable = ({ who, onRetry, onCopy }: { who: string; onRetry(): void; onCopy(): void }) => (
  <Block
    icon={<X size={16} aria-hidden />}
    title={`Can’t reach ${who}`}
    actions={
      <>
        <Button tone="primary" icon={<RefreshCw size={14} aria-hidden />} onClick={onRetry}>Retry</Button>
        <Button tone="secondary" icon={<Copy size={14} aria-hidden />} onClick={onCopy}>Copy details</Button>
      </>
    }
  >
    {who === "the tracker" ? "The tracker" : who} did not answer. Your issues are not changed. Orbyn tries again when you press Retry.
  </Block>
);

/**
 * A tracker that did not answer while the list has something to show: one strip per failure above the rows, NoMatch or
 * NoIssues. Retry asks for the whole list again.
 */
export function FailedStrips({ failed, onRetry }: { failed: IssueList["failed"]; onRetry(): void }) {
  return (
    <div className="iss-strips">
      {failed.map(({ tracker, message }) => (
        <div key={tracker} className="iss-strip" role="alert">
          <span>{trackerName(tracker)} can’t be reached: {message}</span>
          <Button tone="quiet" small onClick={onRetry}>Retry</Button>
        </div>
      ))}
    </div>
  );
}

/**
 * A connected tracker with no stored scope and nothing in the list: it reads nothing until the project is added to it
 * (issues-list-add-project). A quiet line, not an alert: nothing went wrong, the tracker has nowhere to read from.
 */
export function NoScopeStrips({ trackers }: { trackers: TrackerKind[] }) {
  return (
    <div className="iss-strips">
      {trackers.map((tracker) => (
        <div key={tracker} className="iss-strip iss-strip-quiet" role="status">
          <span>{trackerName(tracker)}: Add the project to read its issues.</span>
        </div>
      ))}
    </div>
  );
}

/**
 * Every selected tracker failed and there is nothing to list: the failed block takes the rows' place, and NoIssues and
 * NoMatch do not draw either, however the filters stand.
 */
export function FailedTrackers({ failed, onRetry, onCopy }: { failed: IssueList["failed"]; onRetry(): void; onCopy(): void }) {
  const one = failed.length === 1 ? failed[0]! : null;
  return (
    <Block
      className="iss-failed"
      icon={<X size={16} aria-hidden />}
      title={one ? `${trackerName(one.tracker)} can’t be reached` : `Can’t reach ${failed.length} trackers`}
      actions={
        <>
          <Button tone="primary" icon={<RefreshCw size={14} aria-hidden />} onClick={onRetry}>Retry</Button>
          <Button tone="secondary" icon={<Copy size={14} aria-hidden />} onClick={onCopy}>Copy details</Button>
        </>
      }
    >
      {one ? (
        <>{one.message} Your issues are not changed.</>
      ) : (
        <>
          {failed.map(({ tracker, message }, at) => (
            <span key={tracker}>
              {trackerName(tracker)}: {message}
              {at < failed.length - 1 ? <br /> : null}
            </span>
          ))}
          <br />
          Your issues are not changed.
        </>
      )}
    </Block>
  );
}

export const NoMatch = ({ words, onClear }: { words: string; onClear(): void }) => (
  <div className="iss-nomatch">
    <Search size={20} aria-hidden />
    <b>No issue matches</b>
    <p>{words}</p>
    <Button icon={<X size={14} aria-hidden />} tone="primary" onClick={onClear}>Clear filters</Button>
  </div>
);

const BLURB: Record<TrackerKind, string> = {
  github: "Uses your GitHub sign-in",
  gitlab: "GitLab.com or your own server",
  azure_devops: "Work items in an organisation",
  forgejo: "Your own Forgejo or Codeberg",
  linear: "Teams and projects",
};

/**
 * No list until a tracker is connected. Connect goes to Settings, Source control, which owns the sign-in: the UI never
 * takes a token, the service keeps it in the keychain.
 */
export function NotConnected({ rows }: { rows: TrackerRow[] }) {
  const known = TRACKER_KINDS.map((tracker) => rows.find((row) => row.tracker === tracker) ?? { tracker, connected: false });
  return (
    <div className="iss-connect">
      <h2>Connect a tracker</h2>
      <p>Orbyn needs one tracker to list issues. Pick the one this project uses. Nothing is posted or changed without you.</p>
      <ul>
        {known.map((row) => (
          <li key={row.tracker}>
            <span className="iss-badge" aria-hidden>{TRACKER_BADGES[row.tracker]}</span>
            <span className="iss-connect-name"><b>{trackerName(row.tracker)}</b><span>{BLURB[row.tracker]}</span></span>
            {row.connected ? (
              <span className="iss-quiet">Connected</span>
            ) : (
              <Button small onClick={() => navigate({ name: "settings", section: "source-control" })}>Connect</Button>
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}
