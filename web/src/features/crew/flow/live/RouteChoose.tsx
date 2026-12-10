import { useMemo, useState } from "react";
import type { FlowTaskRow } from "../../../../generated/FlowTaskRow";
import { useWorkspace } from "../../../../product/state/workspace";
import { RouteCard } from "../../autopilot/approvals/RouteCard";
import { ReassignPicker } from "../../board/ReassignPicker";

/**
 * The Route card of a task that could not start (frame acp-status-crew-start-refused), with "Choose another engine" wired to the same
 * flow as the board's "Reassign engine": the writer picker over every installed engine, then the caller's own confirm (`reassign`, from
 * the task's write). The button is not drawn when the service lists no other installed engine. The service still decides (409).
 */
export function RouteChoose({ row, reassign }: { row: Pick<FlowTaskRow, "id" | "name" | "engine">; reassign(engine: string): void }) {
  const engineList = useWorkspace((state) => state.engines.data);
  const usable = useMemo(() => (engineList ?? []).filter((entry) => entry.installed).map((entry) => entry.id), [engineList]);
  const [picking, setPicking] = useState(false);
  const another = usable.some((one) => one !== row.engine);
  return (
    <>
      <RouteCard task={row.id} onChooseEngine={another ? () => setPicking(true) : undefined} />
      {picking ? (
        <ReassignPicker
          name={row.name}
          current={row.engine ?? null}
          engines={usable}
          onClose={() => setPicking(false)}
          onPick={(engine) => {
            setPicking(false);
            reassign(engine);
          }}
        />
      ) : null}
    </>
  );
}
