import { useEngineHosts, listLine } from "../../enginehost";
import { HostChip, TryAgain, hostActionLabel } from "./HostParts";
import "./engineHost.css";

/** The first letter of an engine's name, as the provider rows' mark. */
const mark = (name: string) => name.trim().charAt(0).toUpperCase();

/**
 * The Engine host group at the end of the Providers page: one row per engine family, with its state chip and one
 * line about what it is doing. Nothing is drawn until the service reports at least one host.
 */
export function EngineHostGroup() {
  const { hosts, reload } = useEngineHosts();
  if (!hosts || hosts.length === 0) return null;
  return (
    <>
      <div className="set-grp">Engine host</div>
      <p className="setting-line-desc eh-caption">One helper program runs each engine family. Orbyn starts it, stops it when it is idle and restarts it if it crashes.</p>
      <div className="set-tbl eh-table" role="table" aria-label="Engine host">
        {hosts.map((row) => {
          const actionLabel = hostActionLabel(row);
          return (
            <div key={row.id} role="row" className="set-tr">
              <span role="cell"><span className="set-mark">{mark(row.name)}</span></span>
              <span role="cell"><span className="name">{row.name}</span><br /><span className="sub eh-sub">{listLine(row)}</span></span>
              <span role="cell" className="eh-chips"><HostChip state={row.state} /></span>
              <span role="cell">{actionLabel ? <TryAgain row={row} label={actionLabel} onDone={reload} /> : null}</span>
            </div>
          );
        })}
      </div>
    </>
  );
}
