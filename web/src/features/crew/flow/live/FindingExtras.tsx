import type { FlowFindingDismissal } from "../../../../generated/FlowFindingDismissal";
import type { FlowRouteRejection } from "../../../../generated/FlowRouteRejection";
import { plain, when } from "./model";

/** Rejected candidate engines from `FlowRoute.rejected`, shown in both the task zoom and lane detail Route cards. */
export function RouteRejected({ rejected }: { rejected?: readonly FlowRouteRejection[] | null }) {
  if (!rejected || rejected.length === 0) return null;
  return (
    <div className="fv-route-rejected">
      <h4>Rejected</h4>
      <ul className="fv-rejected-list">
        {rejected.map((item, idx) => (
          <li key={`${item.engine}:${item.why}:${idx}`}>
            <b>{item.engine}</b>
            <span className="fv-badge">{plain(item.why)}</span>
            <span className="fv-muted">{item.reason}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Person dismissal details for a finding, showing formatted timestamp and optional reason. */
export function FindingDismissalNote({ dismissal }: { dismissal?: FlowFindingDismissal | null }) {
  if (!dismissal) return null;
  return (
    <p className="fv-find-dismissed">
      <span>Dismissed {when(new Date(dismissal.at * 1000).toISOString())}</span>
      {dismissal.reason ? <span> · {dismissal.reason}</span> : null}
    </p>
  );
}
