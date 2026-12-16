import { SnapshotReview } from "./review/SnapshotReview";
import { useEffect } from "react";
import { useSnapshot } from "./runtime";
import { SnapshotSetupDialog } from "./SnapshotSetupDialog";
import { SNAPSHOT_SETUP_AVAILABLE } from "./types";
import "./snapshot.css";

/**
 * The setup dialog, local review and brief capture flash share a single app-level runtime.
 */
export function SnapshotRuntime() {
  const start = useSnapshot((state) => state.start);
  const flashing = useSnapshot((state) => state.flashing);
  useEffect(() => {
    void start();
  }, [start]);
  return (
    <>
      {SNAPSHOT_SETUP_AVAILABLE ? <SnapshotSetupDialog /> : null}
      <SnapshotReview />
      {flashing ? <div className="snapshot-flash" aria-hidden /> : null}
    </>
  );
}
