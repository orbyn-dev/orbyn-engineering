import { SemStatusPanel } from "../../plugins";
import { semStatus } from "../api";
import { settingsLabel } from "../settingsSearch";
import "./semStatus.css";

/**
 * Local-only bundled `sem` status card (Pass 606 · Settings → Advanced → Maintenance).
 * Delegates rendering to `SemStatusPanel` from the Plugins feature while preserving the
 * `settings/api` `semStatus` binding.
 */
export function SemStatusCard() {
  return (
    <SemStatusPanel
      id="maintenance-sem-status"
      title={settingsLabel("maintenance-sem-status")}
      readStatus={semStatus}
    />
  );
}
