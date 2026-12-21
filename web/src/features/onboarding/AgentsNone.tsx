import { useState } from "react";
import { RefreshCw } from "lucide-react";
import type { EngineStatus } from "../../api/types";
import { useAsync } from "../../lib/useAsync";
import { engineInstalls } from "./api";
import { NativeButton } from "../../ui/native";

/** One missing agent: its name, and the vendor's own install page when the service keeps one for it. */
function VendorLine({ engine }: { engine: EngineStatus }) {
  const read = useAsync(`engine-installs:${engine.id}`, (signal) => engineInstalls(engine.id, signal), { keep: true });
  const page = read.data?.vendor_page;
  // A failed read is not "this agent has no page": say so, and the list reads it again on Check again.
  if (!page) return <li>{read.status === "error" ? `${engine.name} · couldn’t read its install page` : engine.name}</li>;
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
  // Keyed by the re-read, so each line reads its page again when the person asks to check again.
  const [round, setRound] = useState(0);
  return (
    <section className="welcome-none" aria-labelledby="welcome-none-title">
      <h3 id="welcome-none-title">Install one, then come back</h3>
      <p>Orbyn doesn’t install agents. Install Claude Code, Codex, or OpenCode from its vendor, then check again.</p>
      <ul className="welcome-none-makers" aria-label="Where each maker explains the install">
        {engines.map((engine) => (
          <VendorLine key={`${engine.id}:${round}`} engine={engine} />
        ))}
      </ul>
      <div>
        <NativeButton size="sm" icon={<RefreshCw size={14} strokeWidth={1.5} aria-hidden />} onClick={() => { setRound((n) => n + 1); onCheckAgain(); }}>
          Check again
        </NativeButton>
      </div>
    </section>
  );
}
