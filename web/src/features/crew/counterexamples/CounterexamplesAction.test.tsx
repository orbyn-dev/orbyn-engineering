import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { CounterexampleComparisonView } from "../../../generated/CounterexampleComparisonView";
import type { CounterexampleProject } from "../../../generated/CounterexampleProject";
import { forgetKept } from "../../../lib/keptData";
import { useConnection } from "../../../product/state/connection";
import { counterexamplesApi } from "./api";
import { CounterexamplesAction } from "./CounterexamplesAction";

vi.mock("./api", () => ({ counterexamplesApi: vi.fn() }));

const scenario = {
  id: "s1",
  projectId: "p1",
  version: 1,
  title: "Switching reviews keeps the detail",
  spec: { fixture: "reviewsSwitchIdentity" as const, items: [], rule: "identity" as const, steps: [{ kind: "open" as const }], cache: "cold" as const },
  digest: "d".repeat(64),
  fixtureDigest: "f".repeat(64),
  status: "active" as const,
  source: { kind: "manual" as const },
  createdAt: "2026-12-16T01:00:00Z",
  updatedAt: "2026-12-16T01:00:00Z",
};

const unavailable: CounterexampleProject = {
  enabled: true,
  runner: { available: false, reason: "No Counterexamples runner is configured on this device." },
  scenarios: [scenario],
  runs: [],
  findings: [],
  comparisons: [],
};

const ready: CounterexampleProject = {
  enabled: true,
  runner: {
    available: true,
    capabilities: {
      name: "orbyn-browser-runner",
      version: "0.4.2",
      digest: "r".repeat(64),
      fixtures: [{ fixture: "reviewsSwitchIdentity", version: "1", digest: "f".repeat(64) }],
      maxSchedules: 8,
      budgetMs: 120000,
      supportsVariants: false,
    },
  },
  scenarios: [scenario],
  runs: [],
  findings: [],
  comparisons: [],
};

const variantReady: CounterexampleProject = {
  ...ready,
  runner: {
    ...ready.runner,
    capabilities: { ...ready.runner.capabilities!, supportsVariants: true },
  },
};

function comparisonView(overrides: Record<string, unknown> = {}): CounterexampleComparisonView {
  return {
    comparison: {
      id: "c1",
      projectId: "p1",
      scenarioId: "s1",
      scenarioVersion: 1,
      title: "Switching reviews keeps the detail",
      state: "running",
      versions: [],
      candidates: [],
      classificationReason: undefined,
      error: undefined,
      answer: undefined,
      ...overrides,
    },
    stale: false,
    canChoose: false,
    canAcceptBoth: false,
    canDefer: false,
    canDismiss: false,
  } as unknown as CounterexampleComparisonView;
}

const api = {
  list: vi.fn(),
  startRun: vi.fn(),
  cancelRun: vi.fn(),
  acceptScenario: vi.fn(),
  compareStart: vi.fn(),
  cancelComparison: vi.fn(),
};

beforeEach(() => {
  vi.restoreAllMocks();
  forgetKept();
  act(() => useConnection.setState({ remote: false, offline: false, serviceDown: false }));
  api.list.mockReset();
  api.startRun.mockReset();
  api.cancelRun.mockReset();
  api.acceptScenario.mockReset();
  api.compareStart.mockReset();
  api.cancelComparison.mockReset();
  vi.mocked(counterexamplesApi).mockReturnValue(api as unknown as ReturnType<typeof counterexamplesApi>);
});
afterEach(() => {
  vi.useRealTimers();
  forgetKept();
  act(() => useConnection.setState({ remote: false, offline: false, serviceDown: false }));
});

async function open() {
  const user = userEvent.setup();
  render(<CounterexamplesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Counterexamples" }));
  return user;
}

describe("Counterexamples composer action", () => {
  it("reports an unavailable runner and never enables Run", async () => {
    api.list.mockResolvedValue(unavailable);
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Runner unavailable.");
    expect(within(dialog).getByText("Nothing runs and nothing passes until one is verified.", { exact: false })).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Run" })).toBeDisabled();
  });

  it("shows the empty states without inventing a finding or a pass", async () => {
    api.list.mockResolvedValue({ ...ready, scenarios: [] });
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    expect(within(dialog).getByText(/No scenarios yet/)).toBeVisible();
    expect(within(dialog).getByText(/No finding is recorded/)).toBeVisible();
  });

  it("keeps a draft scenario from running until a person accepts it", async () => {
    api.list.mockResolvedValue({ ...ready, scenarios: [{ ...scenario, id: "s2", status: "draft" as const }] });
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    const run = await within(dialog).findByRole("button", { name: "Run" });
    expect(run).toBeDisabled();
    expect(run).toHaveAttribute("title", "A person accepts a draft before it can run.");
    expect(within(dialog).getByText("Draft")).toBeVisible();
  });

  it("starts a bounded run with the scenario digest and shows the live state until cancelled", async () => {
    const running = {
      id: "r1",
      projectId: "p1",
      scenarioId: "s1",
      scenarioVersion: 1,
      digest: scenario.digest,
      fixture: "reviewsSwitchIdentity" as const,
      fixtureDigest: scenario.fixtureDigest,
      revision: "runner",
      status: "running" as const,
      createdAt: "2026-12-16T01:00:00Z",
      updatedAt: "2026-12-16T01:00:00Z",
    };
    api.list.mockResolvedValueOnce(ready).mockResolvedValue({ ...ready, runs: [running] });
    api.startRun.mockResolvedValue(running);
    api.cancelRun.mockResolvedValue({ ...running, status: "cancelled" });
    const user = await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    const run = await within(dialog).findByRole("button", { name: "Run" });
    await user.click(run);
    expect(api.startRun).toHaveBeenCalledWith("s1", { digest: scenario.digest, threadId: "t1" });
    expect(await within(dialog).findByText(/Running Switching reviews keeps the detail/)).toBeVisible();
    const stop = within(dialog).getByRole("button", { name: "Stop" });
    expect(stop).toBeEnabled();
    await user.click(stop);
    expect(api.cancelRun).toHaveBeenCalledWith("r1");
  });

  it("accepts a draft scenario with its digest", async () => {
    const draft = { ...scenario, id: "s2", status: "draft" as const };
    api.list.mockResolvedValueOnce({ ...ready, scenarios: [draft] }).mockResolvedValue({ ...ready, scenarios: [{ ...draft, status: "active" as const }] });
    api.acceptScenario.mockResolvedValue({ ...scenario, id: "s2" });
    const user = await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    await user.click(await within(dialog).findByRole("button", { name: "Accept" }));
    expect(api.acceptScenario).toHaveBeenCalledWith("s2", { digest: draft.digest });
    expect(await within(dialog).findByRole("button", { name: "Run" })).toBeEnabled();
  });

  it("lists comparisons, stops a running one and starts a comparison from active candidates", async () => {
    const running = comparisonView();
    const stopped = comparisonView({ state: "inconclusive", error: "The comparison was cancelled." });
    api.list.mockResolvedValueOnce({ ...variantReady, comparisons: [running] }).mockResolvedValue({ ...variantReady, comparisons: [stopped] });
    api.cancelComparison.mockResolvedValue(stopped);
    const user = await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    const comparisons = await within(dialog).findByRole("region", { name: "Comparisons" });
    expect(within(comparisons).getByText("Switching reviews keeps the detail")).toBeVisible();
    expect(within(comparisons).getByText("Comparing…")).toBeVisible();
    await user.click(within(comparisons).getByRole("button", { name: "Stop" }));
    expect(api.cancelComparison).toHaveBeenCalledWith("c1");
    expect(await within(comparisons).findByText("Inconclusive")).toBeVisible();
  });

  it("starts a variant comparison with two candidate forms and the scenario digest", async () => {
    api.list.mockResolvedValue(variantReady);
    api.compareStart.mockResolvedValue(comparisonView());
    const user = await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    const comparisons = await within(dialog).findByRole("region", { name: "Comparisons" });
    expect(within(comparisons).getByText(/No comparisons yet/)).toBeVisible();
    const labels = within(comparisons).getAllByLabelText("Label");
    const revisions = within(comparisons).getAllByLabelText("Frozen revision");
    const paths = within(comparisons).getAllByLabelText("Repository paths");
    const behaviors = within(comparisons).getAllByLabelText("Behavior scopes");
    await user.type(labels[0]!, "Blank while loading");
    await user.type(revisions[0]!, "aaaaaaa");
    await user.type(paths[0]!, "web/src/a.ts");
    await user.type(behaviors[0]!, "reviews.identity");
    await user.type(labels[1]!, "Keep #41, labelled");
    await user.type(revisions[1]!, "bbbbbbb");
    await user.type(paths[1]!, "web/src/b.ts");
    await user.type(behaviors[1]!, "reviews.identity");
    await user.click(within(comparisons).getByRole("button", { name: "Start comparison" }));
    expect(api.compareStart).toHaveBeenCalledWith({
      scenarioId: "s1",
      digest: scenario.digest,
      candidates: [
        { id: "candidate-a", label: "Blank while loading", paths: ["web/src/a.ts"], behaviors: ["reviews.identity"], revision: "aaaaaaa" },
        { id: "candidate-b", label: "Keep #41, labelled", paths: ["web/src/b.ts"], behaviors: ["reviews.identity"], revision: "bbbbbbb" },
      ],
      threadId: "t1",
    });
  });

  it("labels only the live scenario as Running while another active scenario stays Run", async () => {
    const second = { ...scenario, id: "s2", title: "Second scenario" };
    const running = {
      id: "r1",
      projectId: "p1",
      scenarioId: "s1",
      scenarioVersion: 1,
      digest: scenario.digest,
      fixture: "reviewsSwitchIdentity" as const,
      fixtureDigest: scenario.fixtureDigest,
      revision: "runner",
      status: "running" as const,
      createdAt: "2026-12-16T01:00:00Z",
      updatedAt: "2026-12-16T01:00:00Z",
    };
    api.list.mockResolvedValue({ ...ready, scenarios: [scenario, second], runs: [running] });
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    expect(await within(dialog).findByRole("button", { name: "Running" })).toBeDisabled();
    const runs = within(dialog).getAllByRole("button", { name: "Run" });
    expect(runs).toHaveLength(1);
    expect(runs[0]).toBeDisabled();
  });

  it("hides stale project controls and stops the 900ms poll loop on 401/403", async () => {
    vi.useFakeTimers();
    const running = {
      id: "r1",
      projectId: "p1",
      scenarioId: "s1",
      scenarioVersion: 1,
      digest: scenario.digest,
      fixture: "reviewsSwitchIdentity" as const,
      fixtureDigest: scenario.fixtureDigest,
      revision: "runner",
      status: "running" as const,
      createdAt: "2026-12-16T01:00:00Z",
      updatedAt: "2026-12-16T01:00:00Z",
    };
    api.list
      .mockResolvedValueOnce({ ...ready, runs: [running] })
      .mockRejectedValueOnce(new ApiFailure("unauthorized", "Session expired.", 401))
      .mockRejectedValueOnce(new ApiFailure("service_unavailable", "Service temporarily unavailable.", 503))
      .mockResolvedValueOnce(ready);
    render(<CounterexamplesAction projectId="p1" threadId="t1" />);
    fireEvent.click(screen.getByRole("button", { name: "Counterexamples" }));
    await act(async () => {
      await Promise.resolve();
    });
    const dialog = screen.getByRole("dialog", { name: "Counterexamples" });
    expect(within(dialog).getByRole("button", { name: "Stop" })).toBeEnabled();
    expect(api.list).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(900);
    });
    expect(api.list).toHaveBeenCalledTimes(2);
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Session expired.");
    expect(within(dialog).getByRole("button", { name: "Retry" })).toBeVisible();
    expect(within(dialog).queryByRole("button", { name: "Stop" })).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Run" })).toBeNull();
    expect(within(dialog).queryByRole("region", { name: "Scenarios" })).toBeNull();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(api.list).toHaveBeenCalledTimes(2);

    // A transient 503 after 401 must not resurrect stale project controls.
    fireEvent.click(within(dialog).getByRole("button", { name: "Retry" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(api.list).toHaveBeenCalledTimes(3);
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Service temporarily unavailable.");
    expect(within(dialog).queryByRole("button", { name: "Stop" })).toBeNull();
    expect(within(dialog).queryByRole("region", { name: "Scenarios" })).toBeNull();

    // A fresh ready response clears the auth latch and restores controls.
    fireEvent.click(within(dialog).getByRole("button", { name: "Retry" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(api.list).toHaveBeenCalledTimes(4);
    expect(within(dialog).getByRole("button", { name: "Run" })).toBeEnabled();
  });

  it("disables mutating controls and stops polling on transient read errors", async () => {
    vi.useFakeTimers();
    const running = {
      id: "r1",
      projectId: "p1",
      scenarioId: "s1",
      scenarioVersion: 1,
      digest: scenario.digest,
      fixture: "reviewsSwitchIdentity" as const,
      fixtureDigest: scenario.fixtureDigest,
      revision: "runner",
      status: "running" as const,
      createdAt: "2026-12-16T01:00:00Z",
      updatedAt: "2026-12-16T01:00:00Z",
    };
    const draft = { ...scenario, id: "s2", title: "Draft scenario", status: "draft" as const };
    api.list
      .mockResolvedValueOnce({ ...variantReady, scenarios: [scenario, draft], runs: [running] })
      .mockRejectedValueOnce(new ApiFailure("service_unavailable", "Service temporarily unavailable.", 503));
    render(<CounterexamplesAction projectId="p1" threadId="t1" />);
    fireEvent.click(screen.getByRole("button", { name: "Counterexamples" }));
    await act(async () => {
      await Promise.resolve();
    });
    const dialog = screen.getByRole("dialog", { name: "Counterexamples" });
    expect(within(dialog).getByRole("button", { name: "Stop" })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: "Accept" })).toBeEnabled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(900);
    });
    expect(api.list).toHaveBeenCalledTimes(2);
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Service temporarily unavailable.");
    expect(within(dialog).getByRole("button", { name: "Stop" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Accept" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Start comparison" })).toBeDisabled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(api.list).toHaveBeenCalledTimes(2);
  });

  it("pauses polling while disconnected and triggers a fresh reload on reconnect", async () => {
    vi.useFakeTimers();
    const running = {
      id: "r1",
      projectId: "p1",
      scenarioId: "s1",
      scenarioVersion: 1,
      digest: scenario.digest,
      fixture: "reviewsSwitchIdentity" as const,
      fixtureDigest: scenario.fixtureDigest,
      revision: "runner",
      status: "running" as const,
      createdAt: "2026-12-16T01:00:00Z",
      updatedAt: "2026-12-16T01:00:00Z",
    };
    api.list
      .mockResolvedValueOnce({ ...ready, runs: [running] })
      .mockResolvedValueOnce(ready);
    render(<CounterexamplesAction projectId="p1" threadId="t1" />);
    fireEvent.click(screen.getByRole("button", { name: "Counterexamples" }));
    await act(async () => {
      await Promise.resolve();
    });
    const dialog = screen.getByRole("dialog", { name: "Counterexamples" });
    expect(within(dialog).getByRole("button", { name: "Stop" })).toBeEnabled();
    expect(api.list).toHaveBeenCalledTimes(1);

    act(() => useConnection.setState({ serviceDown: true }));
    expect(within(dialog).getByRole("button", { name: "Stop" })).toBeDisabled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(api.list).toHaveBeenCalledTimes(1);

    await act(async () => {
      useConnection.setState({ serviceDown: false });
      await Promise.resolve();
    });
    expect(api.list).toHaveBeenCalledTimes(2);
    expect(within(dialog).getByRole("button", { name: "Run" })).toBeEnabled();
  });

  it("dispatches only one request on rapid double-click of Run before re-render", async () => {
    let resolveRun!: () => void;
    api.list.mockResolvedValue(ready);
    api.startRun.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveRun = resolve;
        }),
    );
    api.startRun.mockResolvedValue(undefined);
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    const run = await within(dialog).findByRole("button", { name: "Run" });
    act(() => {
      fireEvent.click(run);
      fireEvent.click(run);
    });
    expect(api.startRun).toHaveBeenCalledTimes(1);
    await act(async () => {
      resolveRun();
      await Promise.resolve();
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Run" }));
      await Promise.resolve();
    });
    expect(api.startRun).toHaveBeenCalledTimes(2);
  });

  it("dispatches only one request on rapid double-click of Start comparison before re-render", async () => {
    let resolveCompare!: () => void;
    api.list.mockResolvedValue(variantReady);
    api.compareStart.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveCompare = resolve;
        }),
    );
    api.compareStart.mockResolvedValue(comparisonView());
    const user = await open();
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    const comparisons = await within(dialog).findByRole("region", { name: "Comparisons" });
    const fillCandidates = async () => {
      const labels = within(comparisons).getAllByLabelText("Label");
      const revisions = within(comparisons).getAllByLabelText("Frozen revision");
      await user.type(labels[0]!, "Candidate A");
      await user.type(revisions[0]!, "aaaaaaa");
      await user.type(labels[1]!, "Candidate B");
      await user.type(revisions[1]!, "bbbbbbb");
    };
    await fillCandidates();
    const submit = within(comparisons).getByRole("button", { name: "Start comparison" });
    act(() => {
      fireEvent.click(submit);
      fireEvent.click(submit);
    });
    expect(api.compareStart).toHaveBeenCalledTimes(1);
    await act(async () => {
      resolveCompare();
      await Promise.resolve();
    });
    await fillCandidates();
    await act(async () => {
      fireEvent.click(within(comparisons).getByRole("button", { name: "Start comparison" }));
      await Promise.resolve();
    });
    expect(api.compareStart).toHaveBeenCalledTimes(2);
  });
});
