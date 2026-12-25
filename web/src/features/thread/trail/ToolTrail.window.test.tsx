import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { ToolItem } from "../../../product/timeline/types";
import { groupWork } from "../../../product/timeline/timeline";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { TimelineRow } from "../timeline/items";
import { TimelineThread } from "../timeline/timelineThread";
import { openAround } from "../view/ThreadFind";

const makeBash = (index: number, extra: Partial<ToolItem> = {}): ToolItem => ({
  kind: "tool", key: `tool:bash:${index}`, callId: `c-${index}`, seq: index, runId: "r-big",
  ts: "2026-11-08T10:00:00.000Z", endedAt: "2026-11-08T10:00:01.000Z", name: "Bash",
  args: JSON.stringify({ command: `echo step-${index}` }), output: "", result: `out-${index}`, done: true, exitCode: 0, ...extra,
});

const renderTrail = (items: ToolItem[], live = false) =>
  render(
    <TimelineThread value="t-win"><OpenStateScope value="t-win"><div className="item">
      {groupWork(items).map((entry) => <TimelineRow key={entry.key} entry={entry} live={live} tools={[]} />)}
    </div></OpenStateScope></TimelineThread>,
  );

beforeEach(() => forgetOpenState());

describe("ToolTrail bounded windowing", () => {
  it("unmounts closed items, windows open trails, keeps showAll on append, and restores focus", async () => {
    const user = userEvent.setup();
    const items = Array.from({ length: 100 }, (_, i) => makeBash(i + 1));
    const view = renderTrail(items);
    const groupButton = () => view.container.querySelector<HTMLButtonElement>("button.tcr")!;
    expect(groupButton()).toHaveAttribute("aria-expanded", "false");
    expect(view.container.querySelectorAll("button.tcr")).toHaveLength(1);
    expect(view.container.querySelector(".tk")).toBeNull();

    await user.click(groupButton());
    expect(view.container.querySelectorAll("button.tcr")).toHaveLength(41);
    expect(screen.getByRole("button", { name: /^echo step-100 / })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^echo step-1 / })).toBeNull();

    await user.click(screen.getByRole("button", { name: /Show earlier 40 steps \(60 hidden\)/ }));
    expect(view.container.querySelectorAll("button.tcr")).toHaveLength(81);

    const finalMore = screen.getByRole("button", { name: /Show earlier 20 steps \(20 hidden\)/ });
    finalMore.focus();
    await user.keyboard("{Enter}");
    expect(view.container.querySelectorAll("button.tcr")).toHaveLength(101);
    expect(screen.getByRole("button", { name: /^echo step-1 / })).toHaveFocus();

    view.rerender(
      <TimelineThread value="t-win"><OpenStateScope value="t-win"><div className="item">
        {groupWork([...items, makeBash(101)]).map((entry) => <TimelineRow key={entry.key} entry={entry} live={false} tools={[]} />)}
      </div></OpenStateScope></TimelineThread>,
    );
    expect(screen.getByRole("button", { name: /^echo step-1 / })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Show earlier/ })).toBeNull();
  });

  it("keeps an active running step visible and reveals closed large trails for Find (including 1 -> 60 live growth)", async () => {
    const user = userEvent.setup();
    const runningBoth = Array.from({ length: 60 }, (_, i) =>
      i === 0 ? makeBash(1, { done: false, result: null, endedAt: undefined, output: "needle-early" })
        : i === 55 ? makeBash(56, { done: false, result: null, endedAt: undefined })
        : makeBash(i + 1, { result: `out-${i + 1}` }),
    );
    const view = renderTrail(runningBoth, true);
    await user.click(view.container.querySelector<HTMLButtonElement>("button.tcr")!);
    expect(screen.getByRole("button", { name: /^echo step-1\b.*running/ })).toBeInTheDocument();
    view.unmount();

    forgetOpenState();
    const growDone = Array.from({ length: 60 }, (_, i) => makeBash(i + 1, { result: i === 0 ? "needle-early" : `out-${i + 1}` }));
    const growView = renderTrail([growDone[0]!], true);
    growView.rerender(
      <TimelineThread value="t-win"><OpenStateScope value="t-win"><div className="item">
        {groupWork(growDone).map((entry) => <TimelineRow key={entry.key} entry={entry} live={false} tools={[]} />)}
      </div></OpenStateScope></TimelineThread>,
    );
    const range = await openAround(growView.container.querySelector<HTMLElement>(".item")!, "needle", 0);
    expect(range?.toString()).toBe("needle");
    expect(range?.startContainer.textContent).toContain("needle-early");
    expect(screen.getByRole("button", { name: /^echo step-1 / })).toBeInTheDocument();
  });
});
