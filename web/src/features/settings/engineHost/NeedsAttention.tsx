import type { EngineStatus } from "../../../api/types";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { Button } from "../../../ui/controls";
import { engineGap, plain, useEngineHosts, type Gap } from "../../enginehost";
import { hasProviderDetail } from "../providers/providerDetailFamily";
import { SettingRow } from "../rows/SettingRow";
import { HostPill } from "./HostParts";
import "./engineHost.css";

/** An engine's gap, once the service reports engine hosts. Not found is left to the engine's own row, which already says it. */
function useGap(engine: EngineStatus): Gap | null {
  const { hosts } = useEngineHosts();
  if (!hosts) return null;
  const gap = engineGap(engine, hosts.find((row) => row.id === engine.id) ?? null);
  return gap && gap.kind !== "not_found" ? gap : null;
}

/**
 * The Needs attention group of the Providers page: the engines that can't run yet, and why. Each row says one thing and offers the
 * one action that can change it, and only where the beta has the page that action opens. Nothing is drawn until the service reports
 * engine hosts.
 */
export function NeedsAttentionGroup({ engines, onOpen }: { engines: EngineStatus[]; onOpen(id: string): void }) {
  const { hosts } = useEngineHosts();
  if (!hosts) return null;
  const rows = engines.flatMap((engine) => {
    const gap = engineGap(engine, hosts.find((row) => row.id === engine.id) ?? null);
    return gap && gap.kind !== "not_found" ? [{ engine, gap }] : [];
  });
  if (rows.length === 0) return null;
  return (
    <>
      <div className="set-grp">Needs attention</div>
      <p className="setting-line-desc eh-caption">Engines that can’t run yet and why.</p>
      <div className="set-tbl eh-table" role="table" aria-label="Needs attention">
        {rows.map(({ engine, gap }) => (
          <div key={engine.id} role="row" className="set-tr">
            <span role="cell"><span className="set-mark set-mark-logo" title={plain(engine.name)}><ProviderLogo engine={engine} size={16} decorative /></span></span>
            <span role="cell"><span className="name">{plain(engine.name)}</span><br /><span className="sub eh-sub">{gap.sentence}</span></span>
            <span role="cell" className="eh-chips"><HostPill chip={gap.chip} /></span>
            <span role="cell" className="row-actions">
              {/* Both actions are rows of the engine's detail page: an engine whose page the beta has not built keeps its words. */}
              {hasProviderDetail(engine) && gap.action === "open" ? <Button small onClick={() => onOpen(engine.id)}>Open</Button> : null}
              {hasProviderDetail(engine) && gap.action === "sign_in_again" ? <Button small onClick={() => onOpen(engine.id)}>Sign in again</Button> : null}
            </span>
          </div>
        ))}
      </div>
    </>
  );
}

/**
 * The card on a provider's detail page for what stops this engine: the SDK missing from the build (a run fails, and only the
 * Claude CLI path still runs it) or an expired sign-in. Sign in with the engine's own command, shown in the Login row above;
 * the app opens nothing here.
 */
export function EngineGapCard({ engine }: { engine: EngineStatus }) {
  const gap = useGap(engine);
  if (!gap) return null;
  const name = plain(engine.name, 60);
  return (
    <section className="setting-group" role="group" aria-label="Needs attention">
      <h2>{gap.kind === "expired" ? "Login" : `${name} SDK missing in this build`}</h2>
      <div className="setting-list">
        {gap.kind === "sdk_missing" ? <SettingRow title="What happens" description={`A run fails with “This build does not include the engine's SDK.”${engine.id === "claude" ? " Claude (CLI) in Claude path still runs it." : ""}`}><HostPill chip={gap.chip} /></SettingRow> : null}
        {gap.kind === "expired" ? <SettingRow title="Login" description={gap.sentence}><HostPill chip={gap.chip} /></SettingRow> : null}
      </div>
    </section>
  );
}
