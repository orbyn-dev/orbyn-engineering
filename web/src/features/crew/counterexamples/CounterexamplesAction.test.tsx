import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CounterexampleProject } from "../../../generated/CounterexampleProject";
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

const api = { list: vi.fn(), startRun: vi.fn(), cancelRun: vi.fn() };

beforeEach(() => {
  vi.restoreAllMocks();
  act(() => useConnection.setState({ remote: false }));
  api.list.mockReset();
  api.startRun.mockReset();
  api.cancelRun.mockReset();
  vi.mocked(counterexamplesApi).mockReturnValue(api as unknown as ReturnType<typeof counterexamplesApi>);
});
afterEach(() => {
  act(() => useConnection.setState({ remote: false }));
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
});
