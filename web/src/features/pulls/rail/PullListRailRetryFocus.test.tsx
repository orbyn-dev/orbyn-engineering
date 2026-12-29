import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../../api/pulls";
import type { PullList } from "../../../api/types";
import { forgetKept } from "../../../lib/keptData";
import { useConnection } from "../../../product/state/connection";
import { setViewportWidth } from "../../../test-support";
import { PullsPage } from "../list/PullsPage";
import type { PullRowEntry } from "../model/pullModel";
import { noFilters } from "../model/pullModel";
import { PullListRail } from "./PullListRail";

const makeRow = (number: number, title: string): PullRowEntry => ({
  project_id: "p1",
  pull: {
    number,
    title,
    url: `https://github.com/o/r/pull/${number}`,
    state: "open",
    draft: false,
    head: `feat/pr-${number}`,
    base: "main",
    author: "riley",
    labels: [],
    updated_at: null,
    review_state: null,
    checks_state: null,
  },
});

const baseRailProps = {
  selected: null as { project: string; number: number; repo?: string } | null,
  filters: noFilters,
  onFilters: vi.fn(),
  openCount: 0,
  draftCount: 0,
  loading: false,
  projectName: () => "orbyn-engineering",
  onSelect: vi.fn(),
  onRefresh: vi.fn(),
  emptyLabel: "No open pull requests",
};

const mockSignedInForge = () =>
  vi.spyOn(pullsApi, "forges").mockResolvedValue([
    {
      id: "github",
      name: "GitHub",
      program: "gh",
      installed: true,
      version: null,
      signed_in: true,
      enabled: true,
      accounts: [],
      viewer: "riley",
      problem: null,
    },
  ]);

afterEach(() => {
  vi.restoreAllMocks();
  forgetKept();
  setViewportWidth(1200);
  window.history.replaceState(null, "", "#/pulls");
  useConnection.setState({ crewPreview: false });
});

describe("UX-569 PullListRail retry focus recovery", () => {
  it("moves focus to the selected PR row after successful keyboard retry and keeps Tab/Shift+Tab working", async () => {
    const user = userEvent.setup();
    const rows = [makeRow(142, "Fix login redirect loop"), makeRow(143, "Add dark mode tokens")];
    const onRetry = vi.fn();

    const { rerender } = render(
      <>
        <PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={onRetry} />
        <button type="button">Edit description</button>
      </>,
    );

    const retry = screen.getByRole("button", { name: "Retry" });
    retry.focus();
    await user.keyboard("{Enter}");
    expect(onRetry).toHaveBeenCalledOnce();

    rerender(
      <>
        <PullListRail
          {...baseRailProps}
          rows={rows}
          selected={{ project: "p1", number: 143 }}
          openCount={2}
          onRetry={undefined}
        />
        <button type="button">Edit description</button>
      </>,
    );

    const selectedOption = screen.getByRole("option", { name: /Add dark mode tokens/ });
    expect(selectedOption).toHaveFocus();

    await user.tab();
    expect(screen.getByRole("button", { name: "Edit description" })).toHaveFocus();

    await user.tab({ shift: true });
    expect(selectedOption).toHaveFocus();

    await user.tab({ shift: true });
    expect(screen.getByRole("button", { name: "Closed" })).toHaveFocus();
  });

  it("moves focus to the first PR row when no row is selected (phone/tablet layout)", async () => {
    const user = userEvent.setup();
    const rows = [makeRow(142, "Fix login redirect loop"), makeRow(143, "Add dark mode tokens")];
    const onRetry = vi.fn();

    const { rerender } = render(<PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={onRetry} />);
    const retry = screen.getByRole("button", { name: "Retry" });
    retry.focus();
    await user.keyboard(" ");
    expect(onRetry).toHaveBeenCalledOnce();

    rerender(<PullListRail {...baseRailProps} rows={rows} selected={null} openCount={2} onRetry={undefined} />);
    expect(screen.getByRole("option", { name: /Fix login redirect loop/ })).toHaveFocus();
  });

  it("moves focus to the Pull requests tab when a successful keyboard retry recovers empty", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={vi.fn()} />);

    screen.getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");

    rerender(<PullListRail {...baseRailProps} rows={[]} loading />);
    rerender(<PullListRail {...baseRailProps} rows={[]} loading={false} onRetry={undefined} />);

    expect(screen.getByText("No open pull requests")).toBeVisible();
    expect(screen.getByRole("tab", { name: "Pull requests" })).toHaveFocus();

    await user.tab();
    expect(screen.getByRole("searchbox", { name: "Filter pull requests" })).toHaveFocus();
  });

  it("handles repeated failure whether Retry stays mounted or remounts after loading", async () => {
    const user = userEvent.setup();
    const onRetry = vi.fn();
    const { rerender } = render(<PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={onRetry} />);

    const firstRetry = screen.getByRole("button", { name: "Retry" });
    firstRetry.focus();
    await user.keyboard("{Enter}");

    // Variant A: loading unmounts Retry, then repeated failure remounts a fresh Retry button.
    rerender(<PullListRail {...baseRailProps} rows={[]} loading onRetry={undefined} />);
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();

    rerender(<PullListRail {...baseRailProps} rows={[]} countsUnavailable loading={false} onRetry={() => onRetry()} />);
    const remountedRetry = screen.getByRole("button", { name: "Retry" });
    expect(remountedRetry).not.toBe(firstRetry);
    expect(remountedRetry).toHaveFocus();

    // Variant B: Retry stays mounted during a second failure, then recovers on the third attempt.
    await user.keyboard("{Enter}");
    rerender(<PullListRail {...baseRailProps} rows={[]} countsUnavailable loading={false} onRetry={() => onRetry()} />);
    expect(screen.getByRole("button", { name: "Retry" })).toHaveFocus();

    await user.keyboard("{Enter}");
    rerender(
      <PullListRail
        {...baseRailProps}
        rows={[makeRow(142, "Fix login redirect loop")]}
        selected={{ project: "p1", number: 142 }}
        openCount={1}
        onRetry={undefined}
      />,
    );
    expect(screen.getByRole("option", { name: /Fix login redirect loop/ })).toHaveFocus();
  });

  it("cancels pending retry focus when a still-mounted Retry blurs to document.body after repeated failure", async () => {
    const user = userEvent.setup();
    const onRetry = vi.fn();
    const { rerender } = render(<PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={onRetry} />);

    const retry = screen.getByRole("button", { name: "Retry" });
    retry.focus();
    await user.keyboard("{Enter}");

    // Repeated failure leaves Retry mounted with loading=false and refreshing=false.
    rerender(<PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={onRetry} />);
    expect(retry).toHaveFocus();

    // User blurs the still-mounted Retry button (e.g. clicks non-focusable background -> body).
    await act(async () => {
      retry.blur();
    });
    expect(document.activeElement).toBe(document.body);

    // Later background recovery must not steal focus away from document.body.
    rerender(
      <PullListRail
        {...baseRailProps}
        rows={[makeRow(142, "Fix login redirect loop")]}
        selected={{ project: "p1", number: 142 }}
        openCount={1}
        onRetry={undefined}
      />,
    );
    expect(document.activeElement).toBe(document.body);
  });

  it("cancels pending retry focus when switching state filter or project while a retry is pending", async () => {
    const user = userEvent.setup();
    const onFilters = vi.fn();
    const onRetry = vi.fn();
    const { rerender } = render(
      <PullListRail {...baseRailProps} filters={noFilters} onFilters={onFilters} rows={[]} countsUnavailable onRetry={onRetry} />,
    );

    screen.getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");

    // Switching state filter pill clears pending retry focus even if focus returns to body.
    fireEvent.click(screen.getByRole("button", { name: "Merged" }));
    expect(onFilters).toHaveBeenCalledWith({ ...noFilters, states: ["merged"], draft: "all" });
    rerender(
      <PullListRail
        {...baseRailProps}
        filters={{ ...noFilters, states: ["merged"], draft: "all" }}
        onFilters={onFilters}
        rows={[makeRow(142, "Merged PR")]}
        selected={{ project: "p1", number: 142 }}
        onRetry={undefined}
      />,
    );
    expect(document.activeElement).toBe(document.body);

    // Switching filters.project externally while pending also cancels restoration.
    rerender(<PullListRail {...baseRailProps} filters={noFilters} rows={[]} countsUnavailable onRetry={onRetry} />);
    screen.getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");
    rerender(
      <PullListRail
        {...baseRailProps}
        filters={{ ...noFilters, project: "p2" }}
        rows={[makeRow(200, "Other project PR")]}
        selected={{ project: "p2", number: 200 }}
        onRetry={undefined}
      />,
    );
    expect(document.activeElement).toBe(document.body);
  });

  it("does not steal focus if the user deliberately moves focus elsewhere while loading or before clicking", async () => {
    const user = userEvent.setup();
    const rows = [makeRow(142, "Fix login redirect loop")];
    const onRetry = vi.fn();

    const { rerender } = render(
      <>
        <PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={onRetry} />
        <button type="button">Outside control</button>
      </>,
    );

    screen.getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");

    rerender(
      <>
        <PullListRail {...baseRailProps} rows={[]} loading onRetry={undefined} />
        <button type="button">Outside control</button>
      </>,
    );

    const search = screen.getByRole("searchbox", { name: "Filter pull requests" });
    search.focus();

    rerender(
      <>
        <PullListRail {...baseRailProps} rows={rows} selected={{ project: "p1", number: 142 }} openCount={1} onRetry={undefined} />
        <button type="button">Outside control</button>
      </>,
    );
    expect(search).toHaveFocus();

    rerender(
      <>
        <PullListRail {...baseRailProps} rows={[]} countsUnavailable onRetry={onRetry} />
        <button type="button">Outside control</button>
      </>,
    );
    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    rerender(
      <>
        <PullListRail {...baseRailProps} rows={rows} selected={{ project: "p1", number: 142 }} openCount={1} onRetry={undefined} />
        <button type="button">Outside control</button>
      </>,
    );
    expect(outside).toHaveFocus();
  });

  it.each([
    ["desktop", 1400],
    ["tablet", 900],
    ["phone", 390],
  ] as const)(
    "restores focus cleanly in PullsPage after a delayed recovery at %s (%d px)",
    async (_label, width) => {
      setViewportWidth(width);
      forgetKept();
      let resolveDelayed!: (value: PullList) => void;
      const list = vi
        .spyOn(pullsApi, "list")
        .mockRejectedValueOnce(new Error("network down"))
        .mockImplementationOnce(() => new Promise<PullList>((resolve) => { resolveDelayed = resolve; }));
      mockSignedInForge();

      const user = userEvent.setup();
      render(<PullsPage />);

      const retry = await screen.findByRole("button", { name: "Retry" });
      retry.focus();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(list).toHaveBeenCalledTimes(2));

      await act(async () => {
        resolveDelayed({ pulls: [makeRow(142, "Recovered PR #142")], failed: [] });
      });

      expect(await screen.findByRole("option", { name: /Recovered PR #142/ })).toHaveFocus();
    },
  );

  it("preserves deliberate focus moved during a delayed PullsPage retry response", async () => {
    setViewportWidth(1400);
    forgetKept();
    let resolveDelayed!: (value: PullList) => void;
    const list = vi
      .spyOn(pullsApi, "list")
      .mockRejectedValueOnce(new Error("network down"))
      .mockImplementationOnce(() => new Promise<PullList>((resolve) => { resolveDelayed = resolve; }));
    mockSignedInForge();

    const user = userEvent.setup();
    render(<PullsPage />);

    const retry = await screen.findByRole("button", { name: "Retry" });
    retry.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));

    const search = screen.getByRole("searchbox", { name: "Filter pull requests" });
    search.focus();

    await act(async () => {
      resolveDelayed({ pulls: [makeRow(142, "Recovered PR #142")], failed: [] });
    });

    await screen.findByRole("option", { name: /Recovered PR #142/ });
    expect(search).toHaveFocus();
  });
});
