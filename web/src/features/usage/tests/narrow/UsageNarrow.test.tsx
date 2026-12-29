import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { createFakeUsageServer } from "../../support/fakeUsageServer";
import { engine, model, usageReport } from "../../support/usageTestData";
import { LimitsAsking, LimitsView } from "../../UsageLimits";
import { UsagePage } from "../../UsagePage";

beforeEach(() => {
  vi.unstubAllGlobals();
  const priced = model({ estimated_cost: 12, unpriced_tokens: 0 });
  createFakeUsageServer().setUsage(usageReport([engine({ models: [priced] })]));
  Element.prototype.scrollIntoView = vi.fn();
  useUi.setState({ spendCaps: { monthlyCapUsd: 100, dailyCapUsd: null, alertAtPercent: 80, pauseCrewAtLimit: false } });
});

describe("Usage narrow 320px layout regressions (UX-121)", () => {
  it("renders all 5 tabs, auto-scrolls the active tab, marks horizontal overflow with data-scroll-right, and renders budget figure + progress bar", async () => {
    const user = userEvent.setup();
    render(<UsagePage />);
    await screen.findByRole("row", { name: /local-model/ });

    const tablist = screen.getByRole("tablist", { name: "Usage readings" });
    expect(tablist.querySelectorAll('[role="tab"]')).toHaveLength(5);

    Object.defineProperty(tablist, "scrollWidth", { configurable: true, value: 420 });
    Object.defineProperty(tablist, "clientWidth", { configurable: true, value: 320 });
    Object.defineProperty(tablist, "scrollLeft", { configurable: true, writable: true, value: 0 });
    fireEvent.scroll(tablist);
    expect(tablist).toHaveAttribute("data-scroll-right", "true");

    tablist.scrollLeft = 100;
    fireEvent.scroll(tablist);
    expect(tablist).not.toHaveAttribute("data-scroll-right");

    vi.mocked(Element.prototype.scrollIntoView).mockClear();
    await user.click(screen.getByRole("tab", { name: "Sessions" }));
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledWith({ inline: "nearest", block: "nearest" });

    await user.click(screen.getByRole("tab", { name: "Tokens" }));
    const spend = document.querySelector("[data-usage-spend-caps='true']")!;
    expect(spend.querySelector(".usage-spend-figure")).not.toBeNull();
    expect(spend.querySelector(".usage-spend-track")).not.toBeNull();
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "12");
    expect(spend.querySelector(".usage-spend-actions")).not.toBeNull();
  });

  it("includes right-edge fade, scroll-padding-inline-end, Token breakdown stacking, budget bar ordering, and >= 44px mobile targets in usage.css", () => {
    const css = readFileSync(join(process.cwd(), "src/features/usage/usage.css"), "utf8");
    expect(css).toMatch(/\.usage-tabs\[data-scroll-right="true"\]\s*\{[^}]*mask-image:\s*linear-gradient\(to right,\s*black calc\(100% - 28px\),\s*transparent 100%\);/s);
    expect(css).toMatch(/@media \(max-width: 700px\)[\s\S]*?\.usage-tabs\s*\{[^}]*scroll-padding-inline-end:\s*32px;/s);
    expect(css).toMatch(/@media \(max-width: 700px\)[\s\S]*?\.usage-disclosure > summary\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(css).toMatch(/@media \(max-width: 700px\)[\s\S]*?\.usage-disclosure > summary small\s*\{[^}]*flex:\s*1 0 100%;[^}]*margin-left:\s*0;/s);
    expect(css).toMatch(/@media \(max-width: 640px\)[\s\S]*?\.usage-spend-head\s*\{\s*display:\s*contents;/s);
    expect(css).toMatch(/@media \(max-width: 640px\)[\s\S]*?\.usage-spend-figure\s*\{\s*order:\s*1;[\s\S]*?\.usage-spend-track\s*\{\s*order:\s*2;[\s\S]*?\.usage-spend-actions\s*\{\s*order:\s*3;/s);
    expect(css).toMatch(/@media \(max-width: 640px\), \(pointer: coarse\)[\s\S]*?\.usage-tabs button[\s\S]*?min-height:\s*var\(--hit\);/s);
  });

  it("keeps provider-specific Limits loading status accessible on phone viewports instead of display: none (UX-198)", () => {
    const css = readFileSync(join(process.cwd(), "src/features/usage/usage.css"), "utf8");
    const mobileLimitIntro = css.match(/@media \(max-width: 700px\)[\s\S]*?\.limit-intro\s*\{([^}]*)\}/s);
    expect(mobileLimitIntro).not.toBeNull();
    expect(mobileLimitIntro![1]).not.toMatch(/display:\s*none/);
    expect(mobileLimitIntro![1]).toMatch(/position:\s*absolute;/);
    expect(mobileLimitIntro![1]).toMatch(/clip-path:\s*inset\(50%\);/);

    const nameOf = (id: string) => (id === "codex" ? "Codex" : id);
    const engines = [{ id: "codex", name: "Codex", installed: true, auth: "logged_in", cli_version: "1.0.0", instance_of: null, models: [] }];
    const { rerender } = render(<LimitsAsking nameOf={nameOf} engines={engines as never} />);
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("Asking Codex…");
    expect(screen.getByText("Asking Codex…").closest("[aria-hidden='true'], [aria-hidden='']")).toBeNull();

    rerender(
      <LimitsView
        nameOf={nameOf}
        engines={engines as never}
        data={{
          checked_at: "2026-01-01T00:00:00Z",
          engines: [{ engine: "codex", plan: "Pro", windows: [{ id: "weekly", label: "Weekly limit", used_percent: 42, window_minutes: 10080, resets_at: "2099-01-01T00:00:00Z" }], billed_cents: null, retained_last_good: false }],
          unavailable: [],
        } as never}
      />,
    );
    expect(screen.queryByText("Asking Codex…")).toBeNull();
    expect(screen.getByRole("group", { name: "Weekly limit" })).toBeInTheDocument();
  });
});
