import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PullsToolbar } from "../PullsToolbar";
import { defaultSort, noFilters, pullData } from "../../model/pullModel";

const TOOLBAR_CSS = readFileSync(join(process.cwd(), "src/features/pulls/pullsToolbar.css"), "utf8");

function ToolbarHarness({ projectId = null, repoId = null }: { projectId?: string | null; repoId?: string | null }) {
  const [filters, setFilters] = useState({ ...noFilters, project: projectId });
  const [selectedRepo, setSelectedRepo] = useState<string | null>(repoId);
  const [sort, setSort] = useState(defaultSort);
  const [text, setText] = useState("");
  const [tokens, setTokens] = useState<string[]>([]);
  return (
    <PullsToolbar
      openCount={8} draftCount={1} loading={false} filters={filters} onFilters={setFilters}
      sort={sort} onSort={setSort} text={text} onText={setText} tokens={tokens} onTokens={setTokens}
      onSubmit={() => undefined}
      projects={[{ id: "p1", name: "extremely-long-monorepo-workspace-name-for-reviews", color: "blue", count: 8 }]}
      allCount={8}
      repositories={[
        { id: "r1", name: "very-long-repository-service-backend-monorepo", color: "blue", count: 5 },
        { id: "r2", name: "docs", color: "green", count: 3 },
      ]}
      selectedRepo={selectedRepo} onSelectRepo={setSelectedRepo}
      authors={["ada", "grace"]} labels={[{ name: "bug", count: 3 }]}
      shown={8} phone oneRepo={false} has={{ ...pullData, commentCount: true }}
    />
  );
}

type ScrollerCfg = {
  scroller: HTMLElement;
  clientWidth: number;
  layoutOf: () => { items: Map<HTMLElement, { left: number; width: number }>; scrollWidth: number };
};

function setupScrollers(scale: number, configs: ScrollerCfg[]) {
  for (const cfg of configs) {
    cfg.scroller.style.overflowX = "auto";
    Object.defineProperty(cfg.scroller, "clientWidth", { value: cfg.clientWidth, configurable: true });
    Object.defineProperty(cfg.scroller, "scrollWidth", { get: () => cfg.layoutOf().scrollWidth, configurable: true });
  }
  const origRect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    for (const cfg of configs) {
      if (this === cfg.scroller) return new DOMRect(0, 120 * scale, cfg.clientWidth * scale, 36 * scale);
      const entry = cfg.layoutOf().items.get(this);
      if (entry) return new DOMRect((entry.left - cfg.scroller.scrollLeft) * scale, 120 * scale, entry.width * scale, 28 * scale);
    }
    return origRect.call(this);
  });
}

afterEach(() => {
  document.documentElement.style.removeProperty("zoom");
  vi.restoreAllMocks();
});

describe("UX-591: pulls toolbar horizontal trigger visibility", () => {
  it("reserves 36px trailing padding and scroll-padding-inline to clear the 32px phone mask fade", () => {
    const phoneBlock = TOOLBAR_CSS.match(/@media \(max-width:\s*599px\)\s*\{([\s\S]*?)\n\}/)?.[1] ?? "";
    expect(phoneBlock).toMatch(/\.pulls-tbp,\s*\.pulls-sels\s*\{[^}]*padding:\s*0 36px 8px 16px;[^}]*scroll-padding-inline:\s*16px 36px;/s);
    expect(phoneBlock).toMatch(/mask-image:\s*linear-gradient\(to right,\s*#000 calc\(100% - 32px\),\s*transparent\);/);
  });

  it("scrolls Sort clear of the 32px fade under zoom: 1.25 on focus, after choosing Most comments, and preserves position on Escape", async () => {
    const user = userEvent.setup();
    document.documentElement.style.setProperty("zoom", "1.25");
    render(<ToolbarHarness />);
    const sels = document.querySelector<HTMLElement>(".pulls-sels")!;
    const projectBtn = screen.getByRole("button", { name: "All projects" });
    const filtersBtn = screen.getByRole("button", { name: "Filters" });
    const sortBtn = screen.getByRole("button", { name: "Sort: Updated" });

    setupScrollers(1.25, [{
      scroller: sels,
      clientWidth: 256,
      layoutOf: () => {
        const sortWidth = (sortBtn.textContent ?? "").includes("Most comments") ? 168 : 112;
        return {
          items: new Map([[projectBtn, { left: 16, width: 120 }], [filtersBtn, { left: 142, width: 93.6 }], [sortBtn, { left: 241.6, width: sortWidth }]]),
          scrollWidth: Math.ceil(241.6 + sortWidth + 36),
        };
      },
    }]);

    filtersBtn.focus();
    await user.keyboard("{Tab}");
    expect(sortBtn).toHaveFocus();
    expect(sels.scrollLeft).toBe(134);
    expect(sortBtn.getBoundingClientRect().right / 1.25).toBeLessThanOrEqual(220);

    await user.keyboard("{Enter}");
    await user.click(within(screen.getByRole("menu", { name: "Sort" })).getByRole("menuitemradio", { name: "Most comments" }));
    expect(sortBtn).toHaveTextContent("Sort: Most comments");
    expect(sortBtn).toHaveFocus();
    expect(sels.scrollLeft).toBe(190);
    expect(sortBtn.getBoundingClientRect().left / 1.25).toBeGreaterThanOrEqual(16);
    expect(sortBtn.getBoundingClientRect().right / 1.25).toBeLessThanOrEqual(220);

    await waitFor(() => expect(document.querySelector(".pulls-pop")).toBeNull());
    await user.keyboard("{Enter}{Escape}");
    expect(sortBtn).toHaveFocus();
    expect(sels.scrollLeft).toBe(190);
  });

  it("reveals clipped Repository after Tab from a long Project and Escape, then restores leading scroll on Shift+Tab", async () => {
    const user = userEvent.setup();
    document.documentElement.style.setProperty("zoom", "1.25");
    render(<ToolbarHarness projectId="p1" repoId="r1" />);
    const sels = document.querySelector<HTMLElement>(".pulls-sels")!;
    const projectBtn = screen.getByRole("button", { name: "extremely-long-monorepo-workspace-name-for-reviews" });
    const repoBtn = screen.getByRole("button", { name: "very-long-repository-service-backend-monorepo" });
    const filtersBtn = screen.getByRole("button", { name: "Filters" });
    const sortBtn = screen.getByRole("button", { name: "Sort: Updated" });

    setupScrollers(1.25, [{
      scroller: sels,
      clientWidth: 256,
      layoutOf: () => ({
        items: new Map([[projectBtn, { left: 16, width: 198.8 }], [repoBtn, { left: 220.8, width: 128.8 }], [filtersBtn, { left: 355.6, width: 80 }], [sortBtn, { left: 441.6, width: 112 }]]),
        scrollWidth: 590,
      }),
    }]);

    projectBtn.focus();
    await user.keyboard("{Tab}");
    expect(repoBtn).toHaveFocus();
    expect(sels.scrollLeft).toBe(130);
    expect(repoBtn.getBoundingClientRect().left / 1.25).toBeGreaterThanOrEqual(16);
    expect(repoBtn.getBoundingClientRect().right / 1.25).toBeLessThanOrEqual(220);

    await user.keyboard("{Enter}{Escape}");
    expect(repoBtn).toHaveFocus();
    expect(sels.scrollLeft).toBe(130);

    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(projectBtn).toHaveFocus();
    expect(sels.scrollLeft).toBe(0);
    expect(projectBtn.getBoundingClientRect().left / 1.25).toBeGreaterThanOrEqual(16);
  });

  it("does not scroll when triggers fit, when overflow-x is visible, or when an over-wide button is already start-aligned", async () => {
    const user = userEvent.setup();
    document.documentElement.style.setProperty("zoom", "1.25");
    render(<ToolbarHarness projectId="p1" />);
    const sels = document.querySelector<HTMLElement>(".pulls-sels")!;
    const pills = document.querySelector<HTMLElement>(".pulls-tbp")!;
    const projectBtn = screen.getByRole("button", { name: "extremely-long-monorepo-workspace-name-for-reviews" });
    const filtersBtn = screen.getByRole("button", { name: "Filters" });
    const openPill = screen.getByRole("button", { name: "Open · 8" });
    const mergedPill = screen.getByRole("button", { name: "Merged" });

    setupScrollers(1.25, [
      { scroller: sels, clientWidth: 256, layoutOf: () => ({ items: new Map([[projectBtn, { left: 16, width: 240 }], [filtersBtn, { left: 262, width: 80 }]]), scrollWidth: 380 }) },
      { scroller: pills, clientWidth: 256, layoutOf: () => ({ items: new Map([[openPill, { left: 16, width: 80 }], [mergedPill, { left: 102, width: 80 }]]), scrollWidth: 320 }) },
    ]);

    projectBtn.focus();
    expect(sels.scrollLeft).toBe(0);

    // Already inside [16, 220] at non-zero scrollLeft=40 -> must remain 40 unchanged.
    pills.scrollLeft = 40;
    mergedPill.focus();
    expect(pills.scrollLeft).toBe(40);

    pills.scrollLeft = 10;
    openPill.focus();
    expect(pills.scrollLeft).toBe(0);

    sels.style.overflowX = "visible";
    sels.scrollLeft = 0;
    await user.click(filtersBtn);
    expect(sels.scrollLeft).toBe(0);
  });
});
