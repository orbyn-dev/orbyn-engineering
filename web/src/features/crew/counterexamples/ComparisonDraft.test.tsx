import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { CounterexampleComparison } from "../../../generated/CounterexampleComparison";
import type { CounterexampleComparisonView } from "../../../generated/CounterexampleComparisonView";
import type { CounterexampleProject } from "../../../generated/CounterexampleProject";
import { forgetKept } from "../../../lib/keptData";
import { useConnection } from "../../../product/state/connection";
import { counterexamplesApi } from "./api";
import { CounterexamplesAction } from "./CounterexamplesAction";

vi.mock("./api", () => ({ counterexamplesApi: vi.fn() }));

const scenario = {
  id: "s1", projectId: "p1", version: 1, title: "Switching reviews keeps the detail",
  spec: { fixture: "reviewsSwitchIdentity" as const, items: [], rule: "identity" as const, steps: [{ kind: "open" as const }], cache: "cold" as const },
  digest: "d".repeat(64), fixtureDigest: "f".repeat(64), status: "active" as const,
  source: { kind: "manual" as const }, createdAt: "2026-12-16T01:00:00Z", updatedAt: "2026-12-16T01:00:00Z",
};

const variantReady: CounterexampleProject = {
  enabled: true,
  runner: {
    available: true,
    capabilities: {
      name: "orbyn-browser-runner", version: "0.4.2", digest: "r".repeat(64),
      fixtures: [{ fixture: "reviewsSwitchIdentity", version: "1", digest: "f".repeat(64) }],
      maxSchedules: 8, budgetMs: 120000, supportsVariants: true,
    },
  },
  scenarios: [scenario], runs: [], findings: [], comparisons: [],
};

function comparisonView(overrides: Partial<CounterexampleComparison> = {}): CounterexampleComparisonView {
  return {
    comparison: {
      id: "c1", projectId: "p1", scenarioId: "s1", scenarioVersion: 1, scenarioDigest: scenario.digest,
      fixture: "reviewsSwitchIdentity", fixtureDigest: scenario.fixtureDigest, title: "Switching reviews keeps the detail",
      items: [], revision: "runner",
      schedule: { id: 1, label: "s1", steps: [{ kind: "open" }], cache: "cold", replies: [], seed: 1 },
      elapsedMs: 0, candidates: [],
      pairSelection: { pairs: [], candidates: 0, overlappingPairs: 0, skippedUnrelated: 0, truncated: false, exhaustive: true },
      versions: [], interactionClaim: false, state: "running", digest: "c".repeat(64),
      createdAt: "2026-12-16T01:00:00Z", updatedAt: "2026-12-16T01:00:00Z",
      classificationReason: undefined, error: undefined, answer: undefined,
      ...overrides,
    },
    stale: false, canChoose: false, canAcceptBoth: false, canDefer: false, canDismiss: false,
  };
}

const api = { list: vi.fn(), startRun: vi.fn(), cancelRun: vi.fn(), acceptScenario: vi.fn(), compareStart: vi.fn(), cancelComparison: vi.fn() };

beforeEach(() => {
  vi.restoreAllMocks();
  forgetKept();
  act(() => useConnection.setState({ remote: false, offline: false, serviceDown: false }));
  for (const fn of Object.values(api)) fn.mockReset();
  vi.mocked(counterexamplesApi).mockReturnValue(api as unknown as ReturnType<typeof counterexamplesApi>);
});

afterEach(() => {
  vi.useRealTimers();
  forgetKept();
  act(() => useConnection.setState({ remote: false, offline: false, serviceDown: false }));
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function openComparisonForm(setupList?: () => void, userOptions?: Parameters<typeof userEvent.setup>[0]) {
  if (setupList) setupList();
  else api.list.mockResolvedValue(variantReady);
  const user = userEvent.setup(userOptions);
  render(<CounterexamplesAction projectId="p1" threadId="t1" />);
  await user.click(screen.getByRole("button", { name: "Counterexamples" }));
  const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
  const form = await within(dialog).findByRole("form", { name: "Start a comparison" });
  const field = (side: "A" | "B", name: string) =>
    within(within(form).getByRole("group", { name: `Candidate ${side}` })).getByRole("textbox", { name }) as HTMLInputElement;
  const scenarioSelect = within(form).getByRole("combobox", { name: "Scenario" }) as HTMLSelectElement;
  const fillBaseCandidates = async () => {
    await user.type(field("A", "Label"), "Alpha");
    await user.type(field("A", "Frozen revision"), "aaaaaaa");
    await user.type(field("B", "Label"), "Beta");
    await user.type(field("B", "Frozen revision"), "bbbbbbb");
  };
  return { user, dialog, form, field, scenarioSelect, fillBaseCandidates };
}

function expectClearedFields(field: (side: "A" | "B", name: string) => HTMLInputElement, except?: readonly ["A" | "B", string]) {
  for (const side of ["A", "B"] as const) {
    for (const name of ["Label", "Frozen revision", "Repository paths", "Behavior scopes"]) {
      if (except && except[0] === side && except[1] === name) continue;
      expect(field(side, name)).toHaveValue("");
    }
  }
}

function simulateDisabledBlur(button: HTMLButtonElement, dropTarget: HTMLElement = document.body) {
  expect(button).toBeDisabled();
  if (dropTarget === document.body) {
    button.disabled = false;
    button.blur();
    button.disabled = true;
  } else {
    dropTarget.tabIndex = -1;
    dropTarget.focus();
  }
  button.dispatchEvent(new FocusEvent("blur", { relatedTarget: null }));
}

describe("Counterexamples comparison pending edits and focus", () => {
  it("clears an untouched submitted comparison draft when a delayed start succeeds", async () => {
    const pending = deferred<CounterexampleComparisonView>();
    api.compareStart.mockReturnValueOnce(pending.promise);
    const { user, form, field, scenarioSelect, fillBaseCandidates } = await openComparisonForm();
    await fillBaseCandidates();
    await user.type(field("A", "Repository paths"), "src/a.ts");
    await user.type(field("A", "Behavior scopes"), "reviews.identity");
    await user.type(field("B", "Repository paths"), "src/b.ts");
    await user.type(field("B", "Behavior scopes"), "reviews.filter");
    await user.click(within(form).getByRole("button", { name: "Start comparison" }));

    expect(within(form).getByRole("button", { name: /Starting/ })).toBeDisabled();
    expect(api.compareStart).toHaveBeenCalledWith({
      scenarioId: "s1", digest: scenario.digest, threadId: "t1",
      candidates: [
        { id: "candidate-a", label: "Alpha", revision: "aaaaaaa", paths: ["src/a.ts"], behaviors: ["reviews.identity"] },
        { id: "candidate-b", label: "Beta", revision: "bbbbbbb", paths: ["src/b.ts"], behaviors: ["reviews.filter"] },
      ],
    });

    await act(async () => {
      pending.resolve(comparisonView());
      await pending.promise;
    });
    expect(await within(form).findByRole("button", { name: "Start comparison" })).toBeEnabled();
    expect(scenarioSelect).toHaveValue("s1");
    expectClearedFields(field);
  });

  it.each([
    ["candidate A label", "A", "Label", "Later draft"],
    ["candidate B revision", "B", "Frozen revision", "ccccccc"],
    ["optional repository path", "A", "Repository paths", "src/later.ts"],
    ["field reverted back to its submitted value", "A", "Label", "Alpha"],
  ] as const)("preserves later edits to %s made while Start comparison is pending", async (_desc, side, fieldName, nextValue) => {
    const pending = deferred<CounterexampleComparisonView>();
    api.compareStart.mockReturnValueOnce(pending.promise);
    const { user, form, field, fillBaseCandidates } = await openComparisonForm();
    await fillBaseCandidates();
    await user.click(within(form).getByRole("button", { name: "Start comparison" }));
    expect(api.compareStart).toHaveBeenCalledTimes(1);

    const target = field(side, fieldName);
    await user.clear(target);
    if (nextValue === "Alpha") await user.type(target, "Temp");
    await user.clear(target);
    await user.type(target, nextValue);
    expect(target).toHaveValue(nextValue);
    expect(target).toHaveFocus();

    await act(async () => {
      pending.resolve(comparisonView());
      await pending.promise;
    });
    expect(await within(form).findByRole("button", { name: "Start comparison" })).toBeEnabled();
    expect(api.compareStart).toHaveBeenCalledTimes(1);
    expect(target).toHaveValue(nextValue);
    expect(target).toHaveFocus();
    expectClearedFields(field, [side, fieldName]);
  });

  it("preserves a scenario switch made while Start comparison is pending without changing the in-flight request", async () => {
    const second = { ...scenario, id: "s2", title: "Second scenario", digest: "e".repeat(64) };
    const pending = deferred<CounterexampleComparisonView>();
    api.compareStart.mockReturnValueOnce(pending.promise);
    const { user, dialog, form, field, scenarioSelect, fillBaseCandidates } = await openComparisonForm(() => {
      api.list
        .mockResolvedValueOnce({ ...variantReady, scenarios: [scenario, second] })
        .mockResolvedValue({ ...variantReady, scenarios: [scenario, second], comparisons: [comparisonView()] });
    });
    await fillBaseCandidates();
    await user.click(within(form).getByRole("button", { name: "Start comparison" }));
    expect(api.compareStart).toHaveBeenCalledWith(expect.objectContaining({ scenarioId: "s1", digest: scenario.digest }));

    await user.selectOptions(scenarioSelect, "s2");
    expect(scenarioSelect).toHaveValue("s2");
    expect(scenarioSelect).toHaveFocus();

    await act(async () => {
      pending.resolve(comparisonView());
      await pending.promise;
    });
    expect(await within(dialog).findByText("Comparing…")).toBeVisible();
    expect(api.compareStart).toHaveBeenCalledTimes(1);
    expect(scenarioSelect).toHaveValue("s2");
    expect(scenarioSelect).toHaveFocus();
    expectClearedFields(field);
  });

  it.each([
    { hasFocus: false, dropToDialog: false },
    { hasFocus: true, dropToDialog: true },
  ])(
    "preserves draft, restores focus after disabled-control blur (hasFocus=$hasFocus, dropToDialog=$dropToDialog), and retries",
    async ({ hasFocus, dropToDialog }) => {
      vi.spyOn(document, "hasFocus").mockReturnValue(hasFocus);
      const second = { ...scenario, id: "s2", title: "Second scenario", digest: "e".repeat(64) };
      const firstPending = deferred<CounterexampleComparisonView>();
      const secondPending = deferred<CounterexampleComparisonView>();
      api.compareStart.mockReturnValueOnce(firstPending.promise).mockReturnValueOnce(secondPending.promise);

      const { user, dialog, form, field, scenarioSelect, fillBaseCandidates } = await openComparisonForm(() => {
        api.list.mockResolvedValue({ ...variantReady, scenarios: [scenario, second] });
      });
      await user.selectOptions(scenarioSelect, "s2");
      await fillBaseCandidates();
      await user.type(field("A", "Repository paths"), "src/a.ts");

      const submit = within(form).getByRole("button", { name: "Start comparison" });
      submit.focus();
      await user.keyboard("{Enter}");
      simulateDisabledBlur(within(form).getByRole("button", { name: /Starting/ }) as HTMLButtonElement, dropToDialog ? dialog : document.body);
      expect(within(form).getByRole("button", { name: /Starting/ })).not.toHaveFocus();

      await act(async () => {
        firstPending.reject(new ApiFailure("service_unavailable", "Runner busy.", 503));
        await firstPending.promise.catch(() => undefined);
      });
      expect(within(dialog).getByRole("alert")).toHaveTextContent("Runner busy.");
      expect(scenarioSelect).toHaveValue("s2");
      expect(field("A", "Label")).toHaveValue("Alpha");
      expect(field("A", "Repository paths")).toHaveValue("src/a.ts");
      expect(within(form).getByRole("button", { name: "Start comparison" })).toHaveFocus();

      await user.keyboard("{Enter}");
      expect(api.compareStart).toHaveBeenCalledTimes(2);
      expect(api.compareStart.mock.calls[1]![0]).toMatchObject({ scenarioId: "s2", digest: second.digest });
      simulateDisabledBlur(within(form).getByRole("button", { name: /Starting/ }) as HTMLButtonElement, dropToDialog ? dialog : document.body);

      await act(async () => {
        secondPending.resolve(comparisonView({ scenarioId: "s2" }));
        await secondPending.promise;
      });
      expect(within(dialog).queryByRole("alert")).toBeNull();
      expect(within(form).getByRole("button", { name: "Start comparison" })).toHaveFocus();
      expectClearedFields(field);
    },
  );

  it("restores focus when post-submit reload returns a live comparison that later completes", async () => {
    const pending = deferred<CounterexampleComparisonView>();
    api.compareStart.mockReturnValueOnce(pending.promise);
    const { user, dialog, form, fillBaseCandidates } = await openComparisonForm(
      () => {
        api.list
          .mockResolvedValueOnce(variantReady)
          .mockResolvedValueOnce({ ...variantReady, comparisons: [comparisonView({ state: "running" })] })
          .mockResolvedValue({ ...variantReady, comparisons: [comparisonView({ state: "noQuestion" })] });
      },
    );
    await fillBaseCandidates();
    const submit = within(form).getByRole("button", { name: "Start comparison" });
    submit.focus();
    await user.keyboard("{Enter}");
    simulateDisabledBlur(within(form).getByRole("button", { name: /Starting/ }) as HTMLButtonElement);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });

    await act(async () => {
      pending.resolve(comparisonView());
      await pending.promise;
    });
    expect(within(dialog).getByText("Comparing…")).toBeVisible();
    const disabledByLive = within(form).getByRole("button", { name: "Start comparison" }) as HTMLButtonElement;
    simulateDisabledBlur(disabledByLive);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(900);
    });
    expect(within(dialog).getByText("No question")).toBeVisible();
    expect(within(form).getByRole("button", { name: "Start comparison" })).toBeEnabled();
    expect(within(form).getByRole("button", { name: "Start comparison" })).toHaveFocus();
  });

  it("does not steal focus on focus move or primary pointerdown on non-focusable text while pending", async () => {
    const firstPending = deferred<CounterexampleComparisonView>();
    const secondPending = deferred<CounterexampleComparisonView>();
    api.compareStart.mockReturnValueOnce(firstPending.promise).mockReturnValueOnce(secondPending.promise);
    const { user, dialog, form, field, fillBaseCandidates } = await openComparisonForm();
    await fillBaseCandidates();

    const submit = within(form).getByRole("button", { name: "Start comparison" });
    submit.focus();
    await user.keyboard("{Enter}");
    simulateDisabledBlur(within(form).getByRole("button", { name: /Starting/ }) as HTMLButtonElement);
    const labelA = field("A", "Label");
    await user.click(labelA);
    await act(async () => {
      firstPending.reject(new ApiFailure("service_unavailable", "Runner busy.", 503));
      await firstPending.promise.catch(() => undefined);
    });
    expect(labelA).toHaveFocus();

    const retrySubmit = within(form).getByRole("button", { name: "Start comparison" });
    retrySubmit.focus();
    await user.keyboard("{Enter}");
    simulateDisabledBlur(within(form).getByRole("button", { name: /Starting/ }) as HTMLButtonElement);
    fireEvent.pointerDown(within(dialog).getByText(/Executable scenarios/), { isPrimary: true, button: 0, pointerType: "mouse" });
    await act(async () => {
      secondPending.reject(new ApiFailure("service_unavailable", "Runner busy.", 503));
      await secondPending.promise.catch(() => undefined);
    });
    expect(within(form).getByRole("button", { name: "Start comparison" })).toBeEnabled();
    expect(within(form).getByRole("button", { name: "Start comparison" })).not.toHaveFocus();
  });
});
