import { RefreshCw } from "lucide-react";
import type { EngineStatus } from "../../api/types";
import { useAsync } from "../../lib/useAsync";
import { engineInstalls } from "./api";
import { Button } from "../../ui/controls";

/** One missing agent: its name, and the vendor's own install page when the service keeps one for it. */
function VendorLine({ engine }: { engine: EngineStatus }) {
  const page = useAsync(`engine-installs:${engine.id}`, (signal) => engineInstalls(engine.id, signal), { keep: true }).data?.vendor_page;
  if (!page) return <li>{engine.name}</li>;
  return (
    <li>
      <a href={page.url} target="_blank" rel="noopener noreferrer">
        {engine.name} · {page.domain}
      </a>
    </li>
  );
}

/** The agents step when the engine list has loaded and no agent is installed: say so, point to the makers, offer a re-read. */
export function AgentsNone({ engines, onCheckAgain }: { engines: readonly EngineStatus[]; onCheckAgain(): void }) {
  return (
    <section className="welcome-none" aria-labelledby="welcome-none-title">
      <h3 id="welcome-none-title">Install one, then come back</h3>
      <p>Claude Code, Codex and OpenCode are installed by their own makers. Orbyn installs nothing itself.</p>
      <ul className="welcome-none-makers" aria-label="Where each maker explains the install">
        {engines.map((engine) => (
          <VendorLine key={engine.id} engine={engine} />
        ))}
      </ul>
      <div>
        <Button small icon={<RefreshCw size={14} aria-hidden />} onClick={onCheckAgain}>
          Check again
        </Button>
      </div>
    </section>
  );
}
