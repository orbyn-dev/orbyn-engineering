import "./frame.css";
import "./design.css";
import type { ReactNode } from "react";

/**
 * One drawn screen from the Crew designs of v20 to v23. `width` is a narrow-window frame, `panel` the 320 px side
 * panel, `sheet` a Settings page and `height` the stage a dialog is centred in. The notice stays on every frame: these
 * screens run on drawn sample data and nothing in them reaches a repository.
 */
export function Frame({
  width,
  height,
  panel,
  sheet,
  live,
  children,
}: {
  width?: number;
  height?: number;
  panel?: boolean;
  sheet?: boolean;
  /** A screen on the real routes: the sample-data notice is left out. */
  live?: boolean;
  children: ReactNode;
}) {
  const className = ["cx-frame", panel ? "cx-panel" : "", sheet ? "cx-sheetpage" : "", live ? "cx-live" : ""].filter(Boolean).join(" ");
  return (
    <div className="cx-stage">
      {live ? null : (
        <p className="cx-notice" role="note">
          <strong>Sample data.</strong> Crew is not connected to this app yet, so nothing here changes a repository.
        </p>
      )}
      <div
        className={className}
        style={{
          width: panel ? "min(320px, 100%)" : width !== undefined ? `min(${width}px, 100%)` : undefined,
          minHeight: height,
        }}
      >
        {children}
      </div>
    </div>
  );
}
