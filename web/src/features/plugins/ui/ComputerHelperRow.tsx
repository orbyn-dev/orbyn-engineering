import { RotateCw } from "lucide-react";
import { Button } from "../../../ui/controls";
import { StatusPill } from "../../../ui/native";

export interface ComputerHelperRowProps {
  running: boolean;
  bundlePath?: string;
  restarting: boolean;
  error: string | null;
  onRestart: () => void;
}

export function ComputerHelperRow({
  running,
  bundlePath,
  restarting,
  error,
  onRestart,
}: ComputerHelperRowProps) {
  return (
    <div className="plugins-helper-block" data-testid="computer-helper-row">
      <div className="plugins-helper-row">
        <div className="plugins-grant-meta plugins-helper-meta">
          <div className="plugins-helper-title">
            <strong>Orbyn Computer Use.app</strong>
            <span role="status" aria-live="polite">
              <StatusPill
                tone={running ? "done" : "idle"}
                label={running ? "Running" : "Stopped"}
              />
            </span>
          </div>
          {bundlePath ? (
            <span className="plugins-mono plugins-helper-path" title={bundlePath}>
              {bundlePath}
            </span>
          ) : null}
        </div>
        <div className="plugins-grant-actions">
          <Button
            small
            busy={restarting}
            disabled={restarting}
            icon={<RotateCw size={13} aria-hidden />}
            onClick={onRestart}
          >
            Restart helper
          </Button>
        </div>
      </div>
      {error ? (
        <div
          className="plugins-banner plugins-banner-err"
          role="alert"
          data-testid="computer-helper-error"
        >
          <span>{error}</span>
        </div>
      ) : null}
    </div>
  );
}
