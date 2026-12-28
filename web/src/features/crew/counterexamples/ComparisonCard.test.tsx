import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ComparisonFrame } from "../../../generated/ComparisonFrame";
import type { ComparisonQuestion } from "../../../generated/ComparisonQuestion";
import type { CounterexampleComparison } from "../../../generated/CounterexampleComparison";
import type { CounterexampleComparisonView } from "../../../generated/CounterexampleComparisonView";
import type { CounterexampleSample } from "../../../generated/CounterexampleSample";
import type { CounterexampleComparisonItem } from "../../../product/timeline/types";
import { counterexamplesApi } from "./api";
import { ComparisonCard, VisibleFrameView } from "./ComparisonCard";
import { fixtureName, labelsFor, surfaceFor } from "./comparisonText";

vi.mock("./api", () => ({ counterexamplesApi: vi.fn() }));

const oldSettled: ComparisonFrame = { selected: "old", detail: "old", body: "old", actions: ["old"], loading: false };
const blankFrame: ComparisonFrame = { selected: "new", actions: [], loading: true };
const labelledFrame: ComparisonFrame = { selected: "new", detail: "old", body: "old", actions: [], loading: true };
const newSettled: ComparisonFrame = { selected: "new", detail: "new", body: "new", actions: ["new"], loading: false };

const question: ComparisonQuestion = {
  scheduleId: 2,
  target: "new",
  first: { label: "Blank while loading", frames: [oldSettled, blankFrame, newSettled] },
  second: { label: "Keep #41, labelled", frames: [oldSettled, labelledFrame, newSettled] },
  difference: { index: 1, first: blankFrame, second: labelledFrame },
};

function sample(seq: number, fields: Partial<CounterexampleSample>): CounterexampleSample {
  return {
    seq,
    tMs: seq * 16,
    phase: "switching",
    actions: [],
    loading: false,
    completed: false,
    ...fields,
  };
}

const passVersion = (variant: "base" | "a" | "b" | "combined", label: string, candidateId?: string) => ({
  variant,
  label,
  ...(candidateId ? { candidateId } : {}),
  outcome: "pass" as const,
  status: "pass" as const,
  confidence: "inconclusive" as const,
  repeats: 3,
  failures: 0,
  timeline: [] as CounterexampleSample[],
});

const baseComparison: CounterexampleComparison = {
  elapsedMs: 1200,
  id: "c1",
  projectId: "p1",
  scenarioId: "s1",
  scenarioVersion: 1,
  scenarioDigest: "a".repeat(64),
  fixture: "reviewsSwitchIdentity",
  fixtureDigest: "f".repeat(64),
  title: "Switching reviews keeps the detail",
  items: [
    { key: "old", label: "#41", title: "First layer" },
    { key: "new", label: "#42", title: "Second layer" },
  ],
  revision: "e421c7aabbccdd",
  runner: { name: "fake-variant-runner", version: "1", digest: "r".repeat(64) },
  question: "While #42 loads, should the previous review stay visible with its own label?",
  schedule: {
    id: 2,
    label: "reversed replies",
    steps: [{ kind: "open" }, { kind: "select", item: "old" }, { kind: "select", item: "new" }],
    cache: "cold",
    replies: [
      { item: "new", holdMs: 60 },
      { item: "old", holdMs: 1500 },
    ],
    seed: 7,
  },
  candidates: [
    { id: "bot-a", label: "Blank while loading", paths: ["web/src/features/reviews/List.tsx"], behaviors: ["reviews.identity"] },
    { id: "bot-b", label: "Keep #41, labelled", paths: ["web/src/features/reviews/Detail.tsx"], behaviors: ["reviews.identity"] },
  ],
  pairSelection: {
    pairs: [],
    executed: { a: "bot-a", b: "bot-b", sharedBehaviors: ["reviews.identity"], sharedPaths: [], score: 2, reason: "shared behavior reviews.identity" },
    candidates: 2,
    overlappingPairs: 1,
    skippedUnrelated: 0,
    truncated: false,
    exhaustive: false,
  },
  versions: [
    passVersion("base", "Shared base"),
    { ...passVersion("a", "Blank while loading", "bot-a"), timeline: [sample(2, { selected: "new", detail: "new", body: "new", actions: ["new"], loading: false, completed: true })] },
    passVersion("b", "Keep #41, labelled", "bot-b"),
    passVersion("combined", "Blank while loading + Keep #41, labelled"),
  ],
  classification: "clean",
  classificationReason: "Base, A, B and the combined candidate pass on this schedule.",
  interactionClaim: false,
  decision: { outcome: "needed", reason: "Both fixes satisfy the rule, but their visible states differ at state 1.", question },
  state: "awaitingDecision",
  digest: "d".repeat(64),
  findingId: "f1",
  threadId: "t1",
  createdAt: "2026-12-16T01:00:00Z",
  updatedAt: "2026-12-16T01:00:05Z",
};

function makeView(
  overrides: Partial<CounterexampleComparison> = {},
  eligibility: Partial<Pick<CounterexampleComparisonView, "stale" | "staleReason" | "canChoose" | "canAcceptBoth" | "canDefer" | "canDismiss">> = {},
): CounterexampleComparisonView {
  return {
    comparison: { ...baseComparison, ...overrides },
    stale: false,
    canChoose: true,
    canAcceptBoth: true,
    canDefer: true,
    canDismiss: true,
    ...eligibility,
  };
}

const item: CounterexampleComparisonItem = {
  key: "counterexample-comparison:c1:1",
  seq: 1,
  ts: "2026-12-16T01:00:00Z",
  runId: null,
  kind: "counterexample_comparison",
  comparisonId: "c1",
  digest: "d".repeat(64),
  projectId: "p1",
  scenarioId: "s1",
  scenarioVersion: 1,
  findingId: "f1",
  state: "awaitingDecision",
  title: "Switching reviews keeps the detail",
  question: "While #42 loads, should the previous review stay visible with its own label?",
  fallbackMessageId: "crew-counterexample-comparison-c1",
};

const api = { comparison: vi.fn(), decideComparison: vi.fn() };

beforeEach(() => {
  vi.restoreAllMocks();
  api.comparison.mockReset().mockResolvedValue(makeView());
  api.decideComparison.mockReset();
  vi.mocked(counterexamplesApi).mockReturnValue(api as unknown as ReturnType<typeof counterexamplesApi>);
});

async function open() {
  const user = userEvent.setup();
  render(<ComparisonCard item={item} />);
  await screen.findByRole("article", { name: /Counterexample comparison/ });
  return user;
}

describe("ComparisonCard", () => {
  it("shows the question, both recorded panes, the difference in words and the evidence", async () => {
    await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    await within(card).findByRole("region", { name: "Paired replay" });
    expect(within(card).getByText("Question")).toBeVisible();
    expect(within(card).getByText("Needs you")).toBeVisible();
    expect(within(card).getByText("Both fixes pass")).toBeVisible();
    expect(within(card).getByRole("heading", { name: questionTitle() })).toBeVisible();
    // The default frame is the first observable difference.
    expect(within(card).getByRole("img", { name: "Loading: the panel is blank while #42 is selected." })).toBeVisible();
    expect(
      within(card).getByRole("img", {
        name: "Loading: #41 stays visible with its own label and its actions are off while #42 is selected.",
      }),
    ).toBeVisible();
    expect(within(card).getByRole("status")).toHaveTextContent(
      "Fix 1: Loading: the panel is blank while #42 is selected. Fix 2: Loading: #41 stays visible with its own label and its actions are off while #42 is selected.",
    );
    const explain = within(card).getByRole("region", { name: "The difference in words" });
    expect(within(explain).getByText("Before the difference")).toBeVisible();
    expect(within(explain).getByText("At the difference")).toBeVisible();
    expect(within(explain).getByText("At the end")).toBeVisible();
    expect(within(explain).getByText(/Both fixes passed the rule on this replay. They differ only in the visible state at step 2./)).toBeVisible();
    expect(within(card).getByText("The replay as text")).toBeVisible();
    expect(within(card).getByText("both fixes passed")).toBeVisible();
    expect(within(card).getByText("3 repeats each")).toBeVisible();
    expect(within(card).getByText("reviews.switch-identity.v1")).toBeVisible();
    expect(within(card).getByText("fake-variant-runner 1")).toBeVisible();
    expect(within(card).getAllByText(/rev e421c7aa/).length).toBeGreaterThan(0);
  });

  it("drives both panes, the caption and the range from one timeline", async () => {
    const user = await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    const controls = within(card).getByRole("group", { name: "Replay controls" });
    await user.click(within(controls).getByRole("button", { name: /Previous frame/ }));
    expect(within(card).getByRole("status")).toHaveTextContent("Both fixes: #41 is shown: the header and body both belong to #41 and enabled actions belong to #41.");
    await user.click(within(controls).getByRole("button", { name: /Next frame/ }));
    expect(within(card).getByRole("status")).toHaveTextContent("Fix 1: Loading: the panel is blank while #42 is selected.");
    const range = within(controls).getByRole("slider", { name: "Replay both fixes" });
    fireEvent.change(range, { target: { value: "2" } });
    expect(within(card).getByRole("status")).toHaveTextContent("Both fixes: #42 is shown: the header and body both belong to #42 and enabled actions belong to #42.");
    // Play always starts at the first recorded state and never starts by itself.
    await user.click(within(controls).getByRole("button", { name: /^Play both$/ }));
    expect(within(card).getByRole("status")).toHaveTextContent("Both fixes: #41");
    expect(within(controls).getByText("frame 1 of 3")).toBeVisible();
    await user.click(within(controls).getByRole("button", { name: /^Pause$/ }));
    // Arrow keys step the same timeline from the focused control.
    const next = within(controls).getByRole("button", { name: /Next frame/ });
    next.focus();
    await user.keyboard("{ArrowRight}");
    expect(within(card).getByRole("status")).toHaveTextContent("Fix 1: Loading: the panel is blank");
  });

  it("choosing fix 2 saves the answer and shows the saved rule", async () => {
    const ruleSummary =
      "On the Switching reviews keeps the detail scenario, when #42 is selected: #41 stays visible with its own label and no enabled actions until the selected item arrives (chosen behavior: Keep #41, labelled).";
    api.decideComparison.mockResolvedValueOnce(
      makeView(
        { state: "decided", answer: { choice: "chooseFix2", decidedAt: "2026-12-16T01:05:00Z", ruleDecisionId: "decision-1", ruleSummary } },
        { canChoose: false, canAcceptBoth: false, canDefer: false, canDismiss: false },
      ),
    );
    const user = await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    const chooseFix2 = within(card).getByRole("button", { name: "Choose Keep #41, labelled (Fix 2)" });
    expect(chooseFix2).toHaveTextContent("Choose Keep #41, labelled");
    await user.click(chooseFix2);
    expect(api.decideComparison).toHaveBeenCalledWith("c1", { digest: "d".repeat(64), choice: "chooseFix2" });
    expect((await within(card).findAllByText(/Rule saved/)).length).toBeGreaterThan(0);
    const status = within(card).getAllByRole("status").map((node) => node.textContent).join(" ");
    expect(status).toContain(ruleSummary);
    expect(status).toContain("Future changes must do the same.");
    expect(within(card).queryByRole("button", { name: /Choose .* \(Fix 1\)/ })).toBeNull();
    expect(within(card).queryByRole("button", { name: "Accept both" })).toBeNull();
  });

  it("decide later keeps the question open and accept both closes it without a rule", async () => {
    api.decideComparison
      .mockResolvedValueOnce(
        makeView({ state: "deferred", answer: { choice: "decideLater", decidedAt: "2026-12-16T01:05:00Z" } }),
      )
      .mockResolvedValueOnce(
        makeView(
          { state: "acceptedBoth", answer: { choice: "acceptBoth", decidedAt: "2026-12-16T01:06:00Z" } },
          { canChoose: false, canAcceptBoth: false, canDefer: false, canDismiss: false },
        ),
      );
    const user = await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    await user.click(within(card).getByRole("button", { name: "Decide later" }));
    expect(api.decideComparison).toHaveBeenLastCalledWith("c1", { digest: "d".repeat(64), choice: "decideLater" });
    expect((await within(card).findAllByText(/Still open/)).length).toBeGreaterThan(0);
    // The question is still open and can be answered.
    const chooseFix1 = within(card).getByRole("button", { name: "Choose Blank while loading (Fix 1)" });
    expect(chooseFix1).toHaveTextContent("Choose Blank while loading");
    expect(chooseFix1).toBeEnabled();
    await user.click(within(card).getByRole("button", { name: "Accept both" }));
    expect(api.decideComparison).toHaveBeenLastCalledWith("c1", { digest: "d".repeat(64), choice: "acceptBoth" });
    expect((await within(card).findAllByText("Both valid")).length).toBeGreaterThan(0);
    expect(within(card).getAllByText(/Both fixes are accepted on this comparison; no project rule was saved/).length).toBeGreaterThan(0);
    expect(within(card).queryByRole("button", { name: /Choose .* \(Fix 2\)/ })).toBeNull();
  });

  it("dismiss closes the question and records no rule", async () => {
    api.decideComparison.mockResolvedValueOnce(
      makeView(
        { state: "dismissed", answer: { choice: "dismiss", decidedAt: "2026-12-16T01:05:00Z" } },
        { canChoose: false, canAcceptBoth: false, canDefer: false, canDismiss: false },
      ),
    );
    const user = await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    await user.click(within(card).getByRole("button", { name: "Dismiss" }));
    expect(api.decideComparison).toHaveBeenCalledWith("c1", { digest: "d".repeat(64), choice: "dismiss" });
    expect((await within(card).findAllByText("Dismissed")).length).toBeGreaterThan(0);
    expect(within(card).getByText(/No rule was recorded./)).toBeVisible();
    expect(within(card).queryByRole("button", { name: "Accept both" })).toBeNull();
    expect(card.querySelector(".ce-saved")).toHaveFocus();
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
      await open();
      const card = screen.getByRole("article", { name: /Counterexample comparison/ });
      const controls = within(card).getByRole("group", { name: "Replay controls" });
      expect(within(controls).queryByRole("button", { name: /Play both/ })).toBeNull();
      expect(within(controls).getByRole("button", { name: /Previous frame/ })).toBeVisible();
      expect(within(controls).getByRole("button", { name: /Next frame/ })).toBeVisible();
    } finally {
      Object.defineProperty(window, "matchMedia", { writable: true, value: original });
    }
  });

  it("labels a decided comparison whose revision changed as needing replay", async () => {
    api.comparison.mockResolvedValue(
      makeView(
        {
          state: "decided",
          answer: { choice: "chooseFix2", decidedAt: "2026-12-16T01:05:00Z", ruleDecisionId: "decision-1", ruleSummary: "Saved rule." },
        },
        {
          stale: true,
          staleReason: "The checkout revision changed after this comparison.",
          canChoose: false,
          canAcceptBoth: false,
          canDefer: false,
          canDismiss: false,
        },
      ),
    );
    await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    expect(within(card).getByText(/The checkout revision changed after this comparison./)).toBeVisible();
    expect(within(card).getByText(/The old replay stays readable and is labelled as needing replay./)).toBeVisible();
    expect(within(card).getByText("Needs replay")).toBeVisible();
    expect(within(card).getAllByText(/Rule saved/).length).toBeGreaterThan(0);
  });

  it("stale evidence blocks choosing while decide later and dismiss remain available", async () => {
    api.comparison.mockResolvedValue(
      makeView(
        {},
        {
          stale: true,
          staleReason: "The checkout revision changed after this comparison. Replay it before choosing.",
          canChoose: false,
          canAcceptBoth: false,
          canDefer: true,
          canDismiss: true,
        },
      ),
    );
    const user = await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    expect(within(card).getByText("Needs replay")).toBeVisible();
    expect(within(card).getByText(/The checkout revision changed after this comparison./)).toBeVisible();
    expect(within(card).getByRole("button", { name: "Choose Blank while loading (Fix 1)" })).toBeDisabled();
    expect(within(card).getByRole("button", { name: "Choose Keep #41, labelled (Fix 2)" })).toBeDisabled();
    expect(within(card).getByRole("button", { name: "Accept both" })).toBeDisabled();
    expect(within(card).getByRole("button", { name: "Decide later" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Dismiss" })).toBeEnabled();
    // The old replay stays readable.
    expect(within(card).getByRole("region", { name: "Paired replay" })).toBeVisible();
    api.decideComparison.mockResolvedValueOnce(
      makeView({ state: "deferred", answer: { choice: "decideLater", decidedAt: "2026-12-16T01:05:00Z" } }, { stale: true, canChoose: false, canAcceptBoth: false }),
    );
    await user.click(within(card).getByRole("button", { name: "Decide later" }));
    expect(api.decideComparison).toHaveBeenCalledWith("c1", { digest: "d".repeat(64), choice: "decideLater" });
  });

  it("shows the four versions and recorded failure when no question is asked", async () => {
    const combined = {
      variant: "combined" as const,
      label: "Blank while loading + Blank while loading",
      outcome: "fail" as const,
      status: "confirmedFailure" as const,
      confidence: "repeatable" as const,
      violation: "bodyMismatch" as const,
      reason: "The visible body belongs to 'old' while the detail heading names 'new'.",
      repeats: 3,
      failures: 3,
      earliest: sample(1, { selected: "new", detail: "new", body: "old", actions: ["old"] }),
      timeline: [
        sample(0, { selected: "old", detail: "old", body: "old", actions: ["old"] }),
        sample(1, { selected: "new", detail: "new", body: "old", actions: ["old"] }),
        sample(2, { selected: "new", detail: "new", body: "new", actions: ["new"], completed: true }),
      ],
    };
    api.comparison.mockResolvedValue(
      makeView(
        {
          question: undefined,
          classification: "interaction",
          classificationReason:
            "Base, A and B pass, while combining A and B fails repeatably; this supports an interaction claim for this schedule only.",
          interactionClaim: true,
          decision: { outcome: "noObservableDifference", reason: "Both fixes satisfy the rule and show the same visible states." },
          state: "noQuestion",
          versions: [
            passVersion("base", "Shared base"),
            passVersion("a", "Blank while loading", "bot-a"),
            passVersion("b", "Blank while loading", "bot-b"),
            combined,
          ],
        } as Partial<CounterexampleComparison>,
        { canChoose: false, canAcceptBoth: false, canDefer: false, canDismiss: false },
      ),
    );
    render(<ComparisonCard item={{ ...item, question: null, state: "noQuestion" }} />);
    const card = await screen.findByRole("article", { name: /Counterexample comparison/ });
    expect(within(card).getByText("Comparison")).toBeVisible();
    expect(within(card).getByText("Interaction")).toBeVisible();
    const versions = within(card).getByRole("region", { name: "Four-version comparison" });
    for (const label of ["Shared base", "Blank while loading", "Blank while loading + Blank while loading"]) {
      expect(within(versions).getAllByText(label).length).toBeGreaterThan(0);
    }
    expect(within(versions).getByText("Fails")).toBeVisible();
    expect(within(versions).getByText(/3 of 3 repeats failed · body mismatch/)).toBeVisible();
    expect(within(versions).getByText(/Recorded failing frame for Blank while loading \+ Blank while loading: Mismatch: the header says #42/)).toBeVisible();
    expect(within(card).getByText(/No question for you on this comparison./)).toBeVisible();
    expect(within(card).queryByRole("region", { name: "Paired replay" })).toBeNull();
    expect(within(card).queryByRole("button", { name: /Choose .* \(Fix [12]\)/ })).toBeNull();
  });

  it("keeps the recorded question when hydration fails and offers Retry", async () => {
    api.comparison.mockRejectedValueOnce(new Error("offline"));
    render(<ComparisonCard item={item} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t refresh this comparison");
    expect(screen.getByRole("heading", { name: item.question ?? "" })).toBeVisible();
    expect(screen.getByText("Switching reviews keeps the detail")).toBeVisible();
    api.comparison.mockResolvedValueOnce(makeView());
    await userEvent.setup().click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("region", { name: "Paired replay" })).toBeVisible();
  });

  it("shows an inconclusive comparison without inventing a question", async () => {
    api.comparison.mockResolvedValue(
      makeView(
        {
          question: undefined,
          state: "inconclusive",
          error: "The combined build did not start.",
          classification: "inconclusive",
          classificationReason: "The combined build did not start.",
          decision: { outcome: "inconclusive", reason: "At least one candidate's observation is incomplete, so there is nothing safe to ask yet." },
          versions: [
            passVersion("base", "Shared base"),
            passVersion("a", "Blank while loading", "bot-a"),
            passVersion("b", "Keep #41, labelled", "bot-b"),
            { variant: "combined", label: "Blank while loading + Keep #41, labelled", outcome: "inconclusive", status: "inconclusive", confidence: "inconclusive", reason: "The combined build did not start.", repeats: 0, failures: 0, timeline: [] },
          ],
        },
        { canChoose: false, canAcceptBoth: false, canDefer: false, canDismiss: false },
      ),
    );
    render(<ComparisonCard item={{ ...item, question: null, state: "inconclusive" }} />);
    const card = await screen.findByRole("article", { name: /Counterexample comparison/ });
    expect(within(card).getAllByText("Inconclusive").length).toBeGreaterThan(0);
    expect(within(card).getByRole("alert")).toHaveTextContent("The combined build did not start.");
    expect(within(card).queryByRole("region", { name: "Paired replay" })).toBeNull();
  });
});

describe("fixtureName", () => {
  it("names the closed fixtures, including the calibration fixture, and leaves unknown values alone", () => {
    expect(fixtureName("reviewsSwitchIdentity")).toBe("reviews.switch-identity.v1");
    expect(fixtureName("issuesSwitchIdentity")).toBe("issues.switch-identity.v1");
    expect(fixtureName("inboxDraftPreservation")).toBe("inbox.draft-preservation.v1");
    expect(fixtureName("chiefModelInheritance")).toBe("chief.model-inheritance.v1");
    expect(fixtureName("reviewsSwitchIdentityFixture")).toBe("reviews.switch-identity-fixture.v1");
    expect(fixtureName("unknownFixture")).toBe("unknownFixture");
  });
});

describe("fixture-aware card copy", () => {
  it("uses the Issues surface words in the paired replay instead of the Reviews words", async () => {
    api.comparison.mockResolvedValue(makeView({ fixture: "issuesSwitchIdentity" }));
    await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    await within(card).findByRole("region", { name: "Paired replay" });
    expect(card.textContent).toContain("Synthetic issue body #41");
    expect(card.textContent).not.toContain("Synthetic review body");
  });
});

describe("pane-scoped frame container layout", () => {
  it("wraps each paired pane frame in its own stage container and supports standalone VisibleFrameView", async () => {
    await open();
    const card = screen.getByRole("article", { name: /Counterexample comparison/ });
    const replay = await within(card).findByRole("region", { name: "Paired replay" });
    const panes = replay.querySelectorAll(".ce-pane");
    expect(panes).toHaveLength(2);
    for (const pane of panes) {
      const stage = pane.querySelector(".ce-stage");
      expect(stage).not.toBeNull();
      const frame = stage?.querySelector(".ce-frame.ce-pair-frame");
      expect(frame).not.toBeNull();
      expect(frame?.querySelector(".ce-frame-row")).not.toBeNull();
      expect(frame?.querySelector(".ce-frame-detail")).not.toBeNull();
    }

    const { container } = render(
      <div className="ce-stage">
        <VisibleFrameView
          frame={blankFrame}
          labels={labelsFor(baseComparison.items)}
          surface={surfaceFor(baseComparison.fixture)}
          className="ce-frame"
        />
      </div>,
    );
    expect(container.querySelector(".ce-stage > .ce-frame > .ce-frame-row")).not.toBeNull();
    expect(container.querySelector(".ce-stage > .ce-frame > .ce-frame-detail")).not.toBeNull();
  });

  it("queries .ce-frame against its own pane/stage container instead of the outer 460px card container", () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/counterexamples/counterexamples.css"), "utf8");
    expect(css).toMatch(/\.ce-stage\s*\{[^}]*container-type:\s*inline-size;[^}]*container-name:\s*ce-frame;/);
    expect(css).toMatch(/\.ce-pane\s*\{[^}]*container-type:\s*inline-size;[^}]*container-name:\s*ce-frame;/);

    const frameContainerBlock = css.match(/@container\s+ce-frame\s*\(max-width:\s*\d+px\)\s*\{(?:[^{}]|\{[^}]*\})*\}/)?.[0] ?? "";
    expect(frameContainerBlock).toContain(".ce-frame");
    expect(frameContainerBlock).toContain(".ce-frame-row");

    const outerCardBlocks = [...css.matchAll(/@container\s*\(max-width:\s*460px\)\s*\{(?:[^{}]|\{[^}]*\})*\}/g)]
      .map((match) => match[0])
      .join("\n");
    expect(outerCardBlocks).toContain(".ce-panes");
    expect(outerCardBlocks).not.toContain(".ce-frame");

    expect(css).toMatch(/\.ce-pane-head\s*\{[^}]*align-items:\s*flex-start;/);
    expect(css).toMatch(/\.ce-choice\s+\.btn\s*\{[^}]*margin-top:\s*auto;/);
  });
});

function questionTitle(): RegExp {
  return /While #42 loads, should the previous review stay visible with its own label?/;
}
