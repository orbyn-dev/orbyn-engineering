import { Loader2 } from "lucide-react";
import { chipFor, type HostRow } from "../../enginehost";

/** The engine's state word in the provider's heading, with its dot. */
export function StateWord({ word }: { word: "Ready" | "Not found" | "Signed out" }) {
  return <span className={`model-state ${word === "Ready" ? "ok" : "plain"}`}>{word}</span>;
}

/** The engine host's own chip; the SDK row alone carries it. */
export function HostStateChip({ host }: { host: HostRow }) {
  const chip = chipFor(host.state);
  return (
    <span className={`model-state ${chip.tone}`}>
      {chip.spin ? <Loader2 size={11} className="spin" aria-hidden /> : null}{chip.label}
    </span>
  );
}
