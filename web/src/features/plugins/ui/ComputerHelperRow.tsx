import { RotateCw } from "lucide-react";
import { useEffect, useRef } from "react";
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
  const restartButtonRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef(false);
  const wasRestartingRef = useRef(restarting);

  useEffect(() => {
    if (restarting) {
      wasRestartingRef.current = true;
      return;
    }
    const finished = wasRestartingRef.current && pendingFocusRef.current;
    wasRestartingRef.current = false;
    pendingFocusRef.current = false;
    if (!finished) return;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || active === restartButtonRef.current) {
      restartButtonRef.current?.focus({ preventScroll: true });
    }
  }, [restarting]);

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
            ref={restartButtonRef}
            small
            busy={restarting}
            disabled={restarting}
            icon={<RotateCw size={13} aria-hidden />}
            onClick={() => {
              pendingFocusRef.current = true;
              onRestart();
            }}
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
