import { render } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { ToolItem } from "../../../product/timeline/types";
import { OpenStateScope } from "../../../ui/openState";
import { WorkGroupView } from "../timeline/items";

const cmd = (key: string, command: string, extra: Partial<ToolItem>): ToolItem => ({
  kind: "tool", key, callId: key, seq: 1, ts: "2026-01-01T00:00:00Z", runId: "r-live",
  name: "Bash", args: JSON.stringify({ command }), output: "", result: null, done: false, exitCode: null, ...extra,
});

describe("UX-474: expanded live command group counts only active running commands", () => {
  it("shows Running 1 of 3 commands when two finished and one is still running, then updates when done", async () => {
    const items: ToolItem[] = [
      cmd("cmd-1", "echo one", { exitCode: 0, done: true, result: "one" }),
      cmd("cmd-2", "echo two", { exitCode: 0, done: true, result: "two" }),
      cmd("cmd-3", "sleep 10", { exitCode: null, done: false, result: null }),
    ];
    const renderTrail = (next: ToolItem[], live: boolean) => (
      <OpenStateScope value="t-ux474">
        <WorkGroupView group={{ kind: "work", key: "work:1", items: next }} live={live} />
      </OpenStateScope>
    );
    const view = render(renderTrail(items, true));
    const groupBtn = () => document.querySelector<HTMLButtonElement>(".tcw > button.tcr")!;
    await userEvent.click(groupBtn());
    expect(groupBtn().querySelector(".tla")).toHaveTextContent("Running 1 of 3 commands");
    expect(groupBtn().getAttribute("aria-label")).toContain("Running 1 of 3 commands");

    view.rerender(renderTrail([items[0]!, items[1]!, cmd("cmd-3", "sleep 10", { exitCode: 0, done: true, result: "done" })], false));
    expect(groupBtn().querySelector(".tla")).toHaveTextContent("Ran 3 commands");
  });
});
