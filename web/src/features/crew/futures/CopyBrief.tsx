import { Copy } from "lucide-react";
import { useState } from "react";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import { Button } from "../../../ui/controls";
import { choices, events, fixtures, modes, statuses } from "./labels";

/** A reproducible input and its observations, without thread IDs or provider data. */
export function experimentBrief(record: FuturesExperiment) {
  const input = { operation: record.operation, model: record.model };
  const decision = record.decision;
  return [
    `Futures · ${record.model?.label ?? fixtures[record.operation.fixture]} · ${modes[record.operation.kind]}`,
    "Synthetic replay only. Verify these assumptions against the project before relying on them.",
    events[record.operation.fixture],
    `Revision: ${record.revision}`,
    `Input digest: ${record.digest}`,
    `Status: ${statuses[record.status]}`,
    `Decision: ${decision ? choices[decision.choice] : "No decision recorded"}`,
    ...(decision?.rule ? [`Recorded rule: ${JSON.stringify(decision.rule)}`] : []),
    "Replay input",
    JSON.stringify(input, null, 2),
    "Observed evidence",
    JSON.stringify(record.report ?? null, null, 2),
  ].join("\n");
}

export function CopyBrief({ record }: {record: FuturesExperiment}) {
  const [status, setStatus] = useState<"idle" | "copying" | "copied" | "failed">("idle");
  const brief = experimentBrief(record);
  const copy = async () => {
    setStatus("copying");
    try {
      await navigator.clipboard.writeText(brief);
      setStatus("copied");
    } catch {
      setStatus("failed");
    }
  };
  return <div>
    <div className="futures-line">
      <Button small tone="quiet" icon={<Copy size={14} aria-hidden />} busy={status === "copying"} onClick={() => void copy()}>
        Copy Crew brief
      </Button>
      <span role="status">{status === "copied" ? "Copied. Paste it into Crew when ready." :
        status === "failed" ? "Copy the brief manually below." : "Includes the model, evidence and decision. Nothing is sent."}</span>
    </div>
    {status === "failed" && <textarea aria-label="Crew brief" rows={5} readOnly value={brief}
      onFocus={(event) => event.currentTarget.select()} />}
  </div>;
}
