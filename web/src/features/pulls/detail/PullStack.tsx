import { Layers } from "lucide-react";
import { useState } from "react";
import { projectPullsChanged } from "../model/pullTopics";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { pullsIn } from "../api";
import { repoPart, usePullRepo } from "./pullRepo";

/** Where this pull request sits among the ones stacked on each other. */
export function Stack({ projectId, number, onOpen }: { projectId: string; number: number; onOpen?(number: number): void }) {
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const stack = useAsync(`pull-stack:${projectId}${repoPart(repoId)}:${number}`, (signal) => api.stack(projectId, number, signal), { refreshOn: projectPullsChanged(projectId) });
  const [method, setMethod] = useState("squash");
  const pushToast = useUi((state) => state.pushToast);
  if (!stack.data || stack.data.layers.length < 2) return null;
  const { layers, position } = stack.data;
  const act = (action: string) => {
    api.stackAction(projectId, number, action, action === "merge" ? method : undefined).then(
      (results) => {
        const failed = results.find((result) => !result.ok);
        pushToast(failed ? `Stopped at #${failed.number}. ${failed.message ?? ""}` : "Stack updated");
        stack.reload();
      },
      (failure: unknown) => pushToast(`Couldn't do that. ${toFailure(failure).message}`),
    );
  };
  return (
    <nav className="pull-stack" aria-label="Stack">
      <Layers size={14} aria-hidden />
      <span>
        {position + 1} of {layers.length}
      </span>
      {layers.map((layer) => (
        <button
          type="button"
          key={layer.number}
          aria-current={layer.number === number ? "true" : undefined}
          onClick={() => onOpen?.(layer.number)}
        >
          #{layer.number}
        </button>
      ))}
      <NativeSelect
        ariaLabel="Stack merge method"
        value={method}
        options={[
          { value: "squash", label: "Squash" },
          { value: "merge", label: "Merge" },
          { value: "rebase", label: "Rebase" },
        ]}
        onChange={setMethod}
      />
      <Button small onClick={() => act("merge")}>
        Merge stack
      </Button>
      <Button small onClick={() => act("rebase")}>
        Rebase stack
      </Button>
    </nav>
  );
}
