import { SemStatusPanel, usePluginsStore } from "../../plugins";
import { semStatus } from "../api";
import { settingsLabel } from "../settingsSearch";
import "./semStatus.css";

/**
 * Local-only bundled `sem` status card (Pass 606 · Settings → Advanced → Maintenance).
 * Delegates rendering to `SemStatusPanel` from the Plugins feature while preserving the
 * `settings/api` `semStatus` binding.
 */
export function SemStatusCard() {
  const descriptor = usePluginsStore(
    (state) => state.overview?.plugins.find((plugin) => plugin.id === "sem") ?? null,
  );

  return (
    <SemStatusPanel
      id="maintenance-sem-status"
      title={settingsLabel("maintenance-sem-status")}
      descriptor={descriptor}
      readStatus={semStatus}
    />
  );
}
