import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CounterexampleFinding } from "../../../generated/CounterexampleFinding";
import type { CounterexampleRun } from "../../../generated/CounterexampleRun";
import type { CounterexampleScenario } from "../../../generated/CounterexampleScenario";
import type { CounterexampleFindingItem } from "../../../product/timeline/types";
import { counterexamplesApi } from "./api";
import { InlineFindingCard } from "./InlineFindingCard";

vi.mock("./api", () => ({ counterexamplesApi: vi.fn() }));

const timeline = [
  { seq: 0, tMs: 0, phase: "loading", selected: "new", actions: [], loading: true, completed: false },
  {
    seq: 1,
    tMs: 16,
    phase: "switching",
    selected: "new",
    detail: "new",
    body: "old",
    actions: ["old"],
    loading: false,
    completed: false,
  },
  {
    seq: 2,
    tMs: 48,
    phase: "settled",
    selected: "new",
    detail: "new",
    body: "new",
    actions: ["new"],
    loading: false,
    completed: true,
  },
];

const finding: CounterexampleFinding = {
  id: "f1",
  projectId: "p1",
  scenarioId: "s1",
  scenarioVersion: 1,
  scenarioDigest: "d".repeat(64),
  runId: "r1",
  digest: "d".repeat(64),
  title: "Switching reviews keeps the detail",
  state: "open",
  confidence: "repeatable",
  violation: "bodyMismatch",
  summary: "The detail header named #42 while the visible body belonged to #41.",
  earliest: timeline[1],
  reduced: {
    steps: [{ kind: "open" }, { kind: "select", item: "new" }],
    replyOrder: ["new", "old"],
    cache: "cold",
    repeats: 3,
    failures: 3,
    earliest: timeline[1],
    timeline,
  },
  attempts: 0,
  sourceRevision: "e421c7aabbccddeeff",
  threadId: "t1",
  createdAt: "2026-12-16T01:00:00Z",
  updatedAt: "2026-12-16T01:00:00Z",
};

const run: CounterexampleRun = {
  id: "r1",
  projectId: "p1",
  scenarioId: "s1",
  scenarioVersion: 1,
  digest: "d".repeat(64),
  fixture: "reviewsSwitchIdentity",
  fixtureDigest: "f".repeat(64),
  revision: "e421c7aabbccddeeff",
  status: "failed",
  report: {
    schedulesPlanned: 8,
    schedulesRun: 8,
    results: [],
    reduced: finding.reduced,
    confidence: "repeatable",
    budgetMs: 120000,
    elapsedMs: 4200,
  },
  runner: { name: "orbyn-browser-runner", version: "0.4.2", digest: "r".repeat(64) },
  threadId: "t1",
  startedAt: "2026-12-16T01:00:00Z",
  finishedAt: "2026-12-16T01:00:05Z",
  createdAt: "2026-12-16T01:00:00Z",
  updatedAt: "2026-12-16T01:00:05Z",
};

const scenario: CounterexampleScenario = {
  id: "s1",
  projectId: "p1",
  version: 1,
  title: "Switching reviews keeps the detail",
  spec: {
    fixture: "reviewsSwitchIdentity",
    items: [
      { key: "old", label: "#41", title: "First layer" },
      { key: "new", label: "#42", title: "Second layer" },
    ],
    rule: "identity",
    steps: [
      { kind: "open" },
      { kind: "select", item: "old" },
      { kind: "select", item: "new" },
    ],
    cache: "cold",
  },
  digest: "d".repeat(64),
  fixtureDigest: "f".repeat(64),
  status: "active",
  source: { kind: "manual" },
  createdAt: "2026-12-16T01:00:00Z",
  updatedAt: "2026-12-16T01:00:00Z",
};

const item: CounterexampleFindingItem = {
  key: "counterexample:f1:1",
  seq: 1,
  ts: "2026-12-16T01:00:00Z",
  runId: null,
  counterexampleRunId: "r1",
  kind: "counterexample_finding",
  findingId: "f1",
  digest: "d".repeat(64),
  projectId: "p1",
  scenarioId: "s1",
  scenarioVersion: 1,
  title: finding.title,
  summary: finding.summary,
  violation: "bodyMismatch",
  confidence: "repeatable",
  reducedSteps: 2,
  ownerBotId: null,
  verifierBotId: null,
  fallbackMessageId: "crew-counterexample-f1",
};

const api = {
  finding: vi.fn(),
  run: vi.fn(),
  scenario: vi.fn(),
  dismissFinding: vi.fn(),
};

beforeEach(() => {
  vi.restoreAllMocks();
  api.finding.mockReset().mockResolvedValue(finding);
  api.run.mockReset().mockResolvedValue(run);
  api.scenario.mockReset().mockResolvedValue(scenario);
  api.dismissFinding.mockReset().mockResolvedValue({ ...finding, state: "dismissed" });
  vi.mocked(counterexamplesApi).mockReturnValue(api as unknown as ReturnType<typeof counterexamplesApi>);
});

async function openReplay() {
  const user = userEvent.setup();
  render(<InlineFindingCard item={item} />);
  await screen.findByRole("article", { name: /Counterexample finding/ });
  await user.click(screen.getByRole("button", { name: /Play 3 s replay/ }));
  return user;
}

describe("InlineFindingCard", () => {
  it("shows the mismatch, the recorded replay and its text equivalent", async () => {
    const user = await openReplay();
    const card = screen.getByRole("article", { name: /Counterexample finding/ });
    expect(within(card).getByText("Fails")).toBeVisible();
    expect(within(card).getAllByText("3 of 3 repeats").length).toBeGreaterThan(0);
    expect(within(card).getByRole("img", { name: /Mismatch: the header says #42/ })).toBeVisible();
    expect(within(card).getByRole("status")).toHaveTextContent("the body belongs to #41");
    expect(within(card).getByText("The replay as text")).toBeVisible();
    // Hydration asks for the recorded scenario version, never the latest.
    expect(api.scenario.mock.calls[0]?.[0]).toBe("s1");
    expect(api.scenario.mock.calls[0]?.[1]).toBe(1);
    // The default frame is the earliest recorded divergence.
    expect(within(card).getByText(/frame 2 of 3/)).toBeVisible();
    await user.click(within(card).getByRole("button", { name: /Next frame/ }));
    expect(within(card).getByRole("status")).toHaveTextContent("#42 is shown");
    await user.click(within(card).getByRole("button", { name: /Previous frame/ }));
    expect(within(card).getByRole("status")).toHaveTextContent("the body belongs to #41");
  });

  it("opens the test and evidence: reduced sequence, reply order and runner", async () => {
    const user = await openReplay();
    const card = screen.getByRole("article", { name: /Counterexample finding/ });
    await user.click(within(card).getByRole("button", { name: /Open test/ }));
    const test = within(card).getByRole("region", { name: "Test and evidence" });
    expect(test).toHaveTextContent("Open Reviews → Select #42");
    expect(test).toHaveTextContent("#42 → #41");
    expect(test).toHaveTextContent("orbyn-browser-runner 0.4.2");
    expect(test).toHaveTextContent("rev e421c7aa");
  });

  it("dismisses a finding with its digest and shows the updated state", async () => {
    const user = userEvent.setup();
    render(<InlineFindingCard item={item} />);
    const card = await screen.findByRole("article", { name: /Counterexample finding/ });
    // The hydrated read after the dismissal returns the dismissed finding.
    api.finding.mockResolvedValue({ ...finding, state: "dismissed" });
    await user.click(within(card).getByRole("button", { name: "Dismiss" }));
    expect(api.dismissFinding).toHaveBeenCalledWith("f1", { digest: finding.digest });
    expect(await within(card).findByText("Dismissed")).toBeVisible();
    expect(within(card).queryByRole("button", { name: "Dismiss" })).toBeNull();
    expect(within(card).getByRole("button", { name: /Open test/ })).toHaveFocus();
  });

  it("starts Play at 0.0 s and steps the same timeline with arrow keys", async () => {
    const user = await openReplay();
    const card = screen.getByRole("article", { name: /Counterexample finding/ });
    const controls = within(card).getByRole("group", { name: "Replay controls" });
    await user.click(within(controls).getByRole("button", { name: /^Play$/ }));
    expect(within(controls).getByText(/frame 1 of 3/)).toBeVisible();
    expect(within(card).getByRole("status")).toHaveTextContent("Loading: the panel is blank");
    const next = within(controls).getByRole("button", { name: /Next frame/ });
    next.focus();
    await user.keyboard("{ArrowRight}");
    expect(within(card).getByRole("status")).toHaveTextContent("the body belongs to #41");
    await user.keyboard("{ArrowLeft}");
    expect(within(card).getByRole("status")).toHaveTextContent("Loading: the panel is blank");
  });

  it("keeps the recorded card when hydration fails and offers Retry", async () => {
    api.finding.mockRejectedValueOnce(new Error("offline"));
    render(<InlineFindingCard item={item} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t refresh this finding");
    expect(screen.getByText(finding.title)).toBeVisible();
    expect(screen.getByText(finding.summary)).toBeVisible();
  });

  it("replaces Play with frame steps under reduced motion", async () => {
    const original = window.matchMedia;
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      value: (query: string) => ({
        matches: query.includes("prefers-reduced-motion"),
        media: query,
        addEventListener: () => undefined,
        removeEventListener: () => undefined,
      }),
    });
    try {
      const user = userEvent.setup();
      render(<InlineFindingCard item={item} />);
      await screen.findByRole("article", { name: /Counterexample finding/ });
      await user.click(screen.getByRole("button", { name: /Play 3 s replay/ }));
      const card = screen.getByRole("article", { name: /Counterexample finding/ });
      const controls = within(card).getByRole("group", { name: "Replay controls" });
      expect(within(controls).queryByRole("button", { name: /^Play$/ })).toBeNull();
      expect(within(controls).getByRole("button", { name: /Previous frame/ })).toBeVisible();
      expect(within(controls).getByRole("button", { name: /Next frame/ })).toBeVisible();
    } finally {
      Object.defineProperty(window, "matchMedia", { writable: true, value: original });
    }
  });

  it("labels a superseded scenario version as stale evidence", async () => {
    api.scenario.mockResolvedValue({ ...scenario, status: "superseded" });
    render(<InlineFindingCard item={item} />);
    const card = await screen.findByRole("article", { name: /Counterexample finding/ });
    expect(await within(card).findByText(/A newer version of this scenario exists/)).toBeVisible();
  });

  it("uses the scenario fixture for the open step and body copy and names the assigned verifier", async () => {
    api.scenario.mockResolvedValue({
      ...scenario,
      spec: { ...scenario.spec, fixture: "issuesSwitchIdentity" },
    });
    api.finding.mockResolvedValue({
      ...finding,
      assignment: {
        ownerBotId: "builder",
        verifierBotId: "reviewer",
        assignedAt: "2026-12-16T00:00:00Z",
      },
    });
    const user = userEvent.setup();
    render(<InlineFindingCard item={item} />);
    const card = await screen.findByRole("article", { name: /Counterexample finding/ });
    expect(await within(card).findByText(/Assigned verifier: @reviewer/)).toBeVisible();
    expect(within(card).queryByText(/Independent check/)).toBeNull();
    await user.click(within(card).getByRole("button", { name: /Play 3 s replay/ }));
    expect(within(card).getByRole("img", { name: /Mismatch: the header says #42/ })).toBeVisible();
    expect(card.querySelector(".ce-stage > .ce-frame > .ce-frame-row")).not.toBeNull();
    expect(card.querySelector(".ce-stage > .ce-frame > .ce-frame-detail")).not.toBeNull();
    await user.click(within(card).getByRole("button", { name: /Open test/ }));
    expect(within(card).getByRole("region", { name: "Test and evidence" })).toHaveTextContent("Open Issues → Select #42");
    expect(card.textContent).toContain("Synthetic issue body #41");
  });
});
