import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PullRequest } from "../../../../api/types";
import { pullsApi } from "../../../../api/pulls";
import { useUi } from "../../../../product/state/ui";
import { planOrderedStackMerge, Stack } from "../PullStack";

const makePull = (number: number, head: string, base: string, extra: Partial<PullRequest> = {}): PullRequest => ({
  number,
  title: `PR #${number}`,
  url: `https://github.com/acme/repo/pull/${number}`,
  state: "open",
  head,
  base,
  author: "dev",
  draft: false,
  updated_at: null,
  labels: [],
  review_state: null,
  checks_state: null,
  ...extra,
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useUi.setState({ toasts: [] });
});

describe("planOrderedStackMerge", () => {
  it("orders a shuffled acyclic stack strictly base-first", () => {
    const plan = planOrderedStackMerge([
      makePull(103, "feat/c", "feat/b"),
      makePull(101, "feat/a", "main"),
      makePull(102, "feat/b", "feat/a"),
    ]);
    expect(plan.ok).toBe(true);
    expect(plan.layers.map((layer) => layer.number)).toEqual([101, 102, 103]);
  });

  it("rejects cycles, missing base links, and draft PRs", () => {
    const cycle = planOrderedStackMerge([
      makePull(1, "feat/a", "feat/b"),
      makePull(2, "feat/b", "feat/a"),
    ]);
    expect(cycle.ok).toBe(false);
    if (!cycle.ok) expect(cycle.reason).toMatch(/cycle/i);

    const missing = planOrderedStackMerge([
      makePull(1, "feat/a", "main"),
      makePull(3, "feat/c", "feat/b"),
    ]);
    expect(missing.ok).toBe(false);
    if (!missing.ok) expect(missing.reason).toMatch(/missing base link/i);

    const draft = planOrderedStackMerge([
      makePull(1, "feat/a", "main"),
      makePull(2, "feat/b", "feat/a", { draft: true }),
    ]);
    expect(draft.ok).toBe(false);
    if (!draft.ok) expect(draft.reason).toMatch(/draft/i);
  });
});

describe("Stack", () => {
  it("shows base-first preview steps and reports stop-on-first-failure progress", async () => {
    const layers = [
      makePull(101, "feat/a", "main"),
      makePull(102, "feat/b", "feat/a"),
      makePull(103, "feat/c", "feat/b"),
    ];
    vi.spyOn(pullsApi, "stack").mockResolvedValue({ layers, position: 1 });
    const actionSpy = vi.spyOn(pullsApi, "stackAction").mockResolvedValue([
      { number: 101, ok: true, message: null },
      { number: 102, ok: false, message: "Checks failing" },
    ]);

    render(<Stack projectId="proj-1" number={102} />);

    const openPlan = await screen.findByRole("button", { name: "Merge stack in order" });
    fireEvent.click(openPlan);

    const list = screen.getByRole("list", { name: "Ordered merge plan" });
    const items = list.querySelectorAll("li");
    expect(items).toHaveLength(3);
    expect(items[0]).toHaveTextContent("#101");
    expect(items[1]).toHaveTextContent("#102");
    expect(items[2]).toHaveTextContent("#103");

    fireEvent.click(screen.getByRole("button", { name: "Confirm ordered merge" }));

    await waitFor(() => {
      expect(actionSpy).toHaveBeenCalledWith("proj-1", 102, "merge", "squash");
    });
    expect(items[0]).toHaveTextContent("Merged");
    expect(items[1]).toHaveTextContent("Failed: Checks failing");
    expect(items[2]).toHaveTextContent("Stopped");
  });

  it("blocks ordered merge when a PR in the stack is a draft", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue({
      layers: [
        makePull(201, "feat/a", "main"),
        makePull(202, "feat/b", "feat/a", { draft: true }),
      ],
      position: 0,
    });
    const actionSpy = vi.spyOn(pullsApi, "stackAction");

    render(<Stack projectId="proj-2" number={201} />);
    fireEvent.click(await screen.findByRole("button", { name: "Merge stack in order" }));

    expect(screen.getByRole("alert")).toHaveTextContent(/draft/i);
    expect(screen.getByRole("button", { name: "Confirm ordered merge" })).toBeDisabled();
    expect(actionSpy).not.toHaveBeenCalled();
  });

  it("keeps partial-failure results visible when reload drops open layers below 2 and resets on PR switch", async () => {
    const read = vi.spyOn(pullsApi, "stack")
      .mockResolvedValueOnce({
        layers: [makePull(301, "feat/a", "main"), makePull(302, "feat/b", "feat/a")],
        position: 0,
      })
      .mockResolvedValueOnce({
        layers: [makePull(302, "feat/b", "main")],
        position: 0,
      })
      .mockResolvedValueOnce({
        layers: [makePull(401, "feat/x", "main"), makePull(402, "feat/y", "feat/x")],
        position: 0,
      });
    vi.spyOn(pullsApi, "stackAction").mockResolvedValue([
      { number: 301, ok: true, message: null },
      { number: 302, ok: false, message: "Merge conflict" },
    ]);

    const { rerender } = render(<Stack projectId="proj-3" number={301} />);
    fireEvent.click(await screen.findByRole("button", { name: "Merge stack in order" }));
    fireEvent.click(screen.getByRole("button", { name: "Confirm ordered merge" }));

    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    expect(screen.getByRole("list", { name: "Ordered merge plan" })).toHaveTextContent("Failed: Merge conflict");

    rerender(<Stack projectId="proj-3" number={401} />);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
    expect(screen.queryByRole("list", { name: "Ordered merge plan" })).toBeNull();
  });
});
