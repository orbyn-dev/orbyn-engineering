import { Ellipsis } from "lucide-react";
import { useRef, useState } from "react";
import type { ForgeStatus } from "../../../generated/ForgeStatus";
import { Button } from "../../../ui/controls";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { StatusPill } from "../../../ui/native";
import "./hostRows.css";

/** One host of Settings › Source control: on, with its status and a More menu; or off, quieter, with Turn on. */
export function HostRow({ forge, off, busy, offline, onTurn, onRescan }: {
  forge: ForgeStatus;
  off: boolean;
  busy: boolean;
  offline: boolean;
  onTurn(on: boolean): void;
  onRescan(): void;
}) {
  const button = useRef<HTMLButtonElement>(null);
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const setup = forge.id === "azure" || forge.id === "forgejo";
  const hint = off || forge.problem ? null
    : forge.id === "azure" && !forge.installed ? "Install Azure CLI and run az extension add --name azure-devops."
    : forge.id === "forgejo" && !forge.installed ? "Install gt 2 or later, or tea for basic access."
    : forge.id === "forgejo" && forge.program === "tea" ? "Install gt 2 or later for code review."
    : null;
  const sub =
    forge.problem ??
    (forge.id === "github" && forge.host_accounts !== undefined
      ? forge.host_accounts
          .map((entry) => (entry.available ? `@${entry.account}` : `@${entry.account} (unavailable)`))
          .join(", ")
      : forge.host_accounts && forge.host_accounts.length > 0
        ? forge.host_accounts
            .map((entry) => (entry.available ? `@${entry.account}` : `@${entry.account} (unavailable)`))
            .join(", ")
        : forge.accounts.join(", "));
  return (
    <div role="row" className="set-tr set-host" data-off={off || undefined}>
      <span role="cell"><span className="set-mark">{forge.name.charAt(0).toUpperCase()}</span></span>
      <span role="cell">
        <span className="name">{forge.name}</span>
        {sub ? <><br /><span className="sub">{sub}</span></> : null}
        {hint ? <><br /><span className="sub">{hint}</span></> : null}
      </span>
      <span role="cell">
        {off ? <span className="set-off"><i aria-hidden />Off</span>
          : forge.problem && !forge.signed_in ? <StatusPill tone="waiting" label={setup ? "Setup required" : "Can’t reach " + forge.name} />
          : forge.signed_in ? <StatusPill tone="done" label="Signed in" />
          : <StatusPill tone="idle" label={forge.installed ? "Not signed in" : "Not installed"} />}
      </span>
      <span role="cell" className="set-host-actions">
        {off ? (
          <Button small tone="quiet" disabled={busy} onClick={() => onTurn(true)}>Turn on</Button>
        ) : (
          <>
            <button
              ref={button}
              type="button"
              className="set-host-more"
              aria-label={`More for ${forge.name}`}
              aria-haspopup="menu"
              aria-expanded={at !== null}
              disabled={busy}
              onClick={() => {
                const box = button.current?.getBoundingClientRect();
                setAt(at ? null : { x: box?.left ?? 0, y: (box?.bottom ?? 0) + 4 });
              }}
            >
              <Ellipsis size={14} aria-hidden />
            </button>
            <Presence>
              {at ? (
                <Menu
                  x={at.x}
                  y={at.y}
                  label={`${forge.name} actions`}
                  items={[
                    { label: "Turn off", onSelect: () => onTurn(false) },
                    { label: "Rescan", disabled: offline, onSelect: onRescan },
                  ]}
                  onClose={() => setAt(null)}
                />
              ) : null}
            </Presence>
          </>
        )}
      </span>
    </div>
  );
}
