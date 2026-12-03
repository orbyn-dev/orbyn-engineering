import { Eye } from "lucide-react";
import { NotVerified } from "./ToolsShared";

/**
 * Show elements stays Planned: the service's `DeviceToolsState` has no accessibility tree and no change for it, so
 * there is no control to offer. The tab keeps the frame's row and its reason rather than pretending a switch works.
 */
export function AccessibilityPane() {
  return (
    <>
      <NotVerified />
      <div className="dt-row">
        <span className="dt-row-icon" aria-hidden><Eye size={14} /></span>
        <div className="dt-row-label">
          <b>Show elements</b>
          <small>Outlines need a live screen.</small>
        </div>
        <span className="dt-value">Planned</span>
      </div>
    </>
  );
}
