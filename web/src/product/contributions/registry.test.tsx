import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ContributionErrorBoundary, ContributionHost, orderContributions, resolveContributionSurfaceMode, setContributionSurfaceModeForTest, validateContributionEntries, type ContributionEntry } from "./registry";

const entry = (id: string, order = 0, extra: Partial<ContributionEntry<{ on?: boolean }>> = {}): ContributionEntry<{ on?: boolean }> => ({
  id, order, render: () => <span>{id}</span>, ...extra,
});

afterEach(() => { setContributionSurfaceModeForTest(null); vi.restoreAllMocks(); });

describe("contribution registry", () => {
  it("rejects non-string, malformed, and duplicate IDs in dev/test and logs+dedupes in prod", () => {
    for (const bad of ["", "Upper", ".leading", "trailing-", "has:colon", "a".repeat(97), null as unknown as string, 42 as unknown as string]) {
      expect(() => validateContributionEntries([entry(bad)], true)).toThrow(/Invalid contribution id/);
    }
    expect(() => validateContributionEntries([entry("a.1"), entry("a.1")], true)).toThrow(/Duplicate contribution id/);
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    const safe = validateContributionEntries([entry("valid.id"), entry("Bad!"), entry(undefined as unknown as string), entry("valid.id"), entry("z")], false);
    expect(safe.map((e) => e.id)).toEqual(["valid.id", "z"]);
    expect(err).toHaveBeenCalledTimes(3);
  });

  it("orders deterministically by (order, id) and resolves surface mode override", () => {
    const ordered = orderContributions([entry("b.row", 20), entry("a.row", 20), entry("first", 10), entry("a.row-2", 20)]);
    expect(ordered.map((e) => e.id)).toEqual(["first", "a.row", "a.row-2", "b.row"]);
    expect(resolveContributionSurfaceMode()).toBe("contributions");
    setContributionSurfaceModeForTest("fallback");
    expect(resolveContributionSurfaceMode()).toBe("fallback");
  });

  it("isolates throwing render and throwing fallback (sync or component) without unmounting siblings", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const boom = (): never => { throw new Error("boom"); };
    const BadFallback = () => { throw new Error("fallback-component-boom"); };
    const entries: ContributionEntry<{ on?: boolean }>[] = [
      entry("ok.before", 10),
      entry("disabled.row", 20, { when: ({ on }) => Boolean(on) }),
      entry("boom.null", 30, { render: boom }),
      entry("boom.fallback", 40, { render: boom, fallback: () => <span>safe-fallback</span> }),
      entry("boom.bad-sync-fb", 45, { render: boom, fallback: boom }),
      entry("boom.bad-comp-fb", 46, { render: boom, fallback: () => <BadFallback /> }),
      entry("ok.after", 50),
    ];
    render(<div>{entries.map((e) => <ContributionHost key={e.id} entry={e} props={{ on: false }} />)}</div>);
    expect(screen.getByText("ok.before")).toBeVisible();
    expect(screen.queryByText("disabled.row")).toBeNull();
    expect(screen.getByText("safe-fallback")).toBeVisible();
    expect(screen.getByText("ok.after")).toBeVisible();
  });

  it("resets ContributionErrorBoundary when id or resetKey changes", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const Flaky = ({ fail }: { fail: boolean }) => { if (fail) throw new Error("fail"); return <span>recovered</span>; };
    const view = render(<ContributionErrorBoundary id="c.1" resetKey={1}><Flaky fail /></ContributionErrorBoundary>);
    expect(screen.queryByText("recovered")).toBeNull();
    view.rerender(<ContributionErrorBoundary id="c.1" resetKey={1}><Flaky fail={false} /></ContributionErrorBoundary>);
    expect(screen.queryByText("recovered")).toBeNull();
    view.rerender(<ContributionErrorBoundary id="c.1" resetKey={2}><Flaky fail={false} /></ContributionErrorBoundary>);
    expect(screen.getByText("recovered")).toBeVisible();
    view.rerender(<ContributionErrorBoundary id="c.1" resetKey={2}><Flaky fail /></ContributionErrorBoundary>);
    expect(screen.queryByText("recovered")).toBeNull();
    view.rerender(<ContributionErrorBoundary id="c.2" resetKey={2}><Flaky fail={false} /></ContributionErrorBoundary>);
    expect(screen.getByText("recovered")).toBeVisible();
  });
});
