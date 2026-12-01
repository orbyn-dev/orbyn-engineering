import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BackgroundCards, BackgroundPageView, type BackgroundCrew } from "./autopilot/approvals/Background";
import { RestartHistory } from "./flow/live/RestartHistory";

/**
 * The keyboard and screen-reader basics of the Crew screens built since the last pass: Restart history, the Background
 * crews table and its side-panel cards. jsdom has no layout, so this checks what a person with a keyboard or a reader
 * meets: every control has a name, the order is the document's own, Space and Enter act, and a busy switch keeps focus.
 */
const INTERACTIVE = "button, a[href], input, select, textarea, [role='switch'], [role='tab'], [role='menuitem'], [role='checkbox'], [role='radio']";

function expectNamedControls(root: HTMLElement) {
  for (const control of Array.from(root.querySelectorAll<HTMLElement>(INTERACTIVE))) {
    expect(control, `${control.tagName} ${control.className}`).toHaveAccessibleName();
  }
  // Nothing jumps the document's own tab order.
  for (const el of Array.from(root.querySelectorAll<HTMLElement>("[tabindex]"))) {
    expect(Number(el.getAttribute("tabindex")), `tabindex on ${el.tagName} ${el.className}`).toBeLessThanOrEqual(0);
  }
}

const crews: BackgroundCrew[] = [
  { id: "ci", name: "Fix failing CI", template: "fix_ci", startsWhen: "When CI fails on main", lastRun: "Sat 7 Nov, 15:11 · 12 turns, 9 min", enabled: true, status: "Needs review", mode: "full" },
  { id: "sec", name: "Security advisories", template: "security_advisory", startsWhen: "When a dependency update opens", lastRun: null, enabled: false, status: "Idle", mode: "off" },
];

afterEach(() => vi.unstubAllGlobals());

describe("Restart history", () => {
  it("is a named region with a heading and a list, and each time is a machine-readable time", async () => {
    const lines = [{ id: 1, at: "2026-11-30T14:21:00", kind: "resumed", round: 3 }, { id: 2, at: "2026-11-30T14:22:00", kind: "cancelled" }];
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ task_id: "t", lines, total: 2, next_offset: null }), { status: 200 })));
    const { container } = render(<RestartHistory id="t" />);
    const region = await screen.findByRole("region", { name: "Restart history" });
    expect(within(region).getByRole("heading", { name: "Restart history", level: 3 })).toBeVisible();
    expect(within(region).getAllByRole("listitem")).toHaveLength(2);
    const times = Array.from(region.querySelectorAll("time"));
    expect(times).toHaveLength(2);
    for (const time of times) expect(time.getAttribute("datetime")).toMatch(/^2026-11-30T14:2[12]/);
    expectNamedControls(container);
  });
});

describe("Background crews table", () => {
  it("names every switch by its crew, and each name is distinct", () => {
    const { container } = render(<BackgroundPageView view={{ crews, runs: [] }} onToggle={() => undefined} />);
    expectNamedControls(container);
    const switches = screen.getAllByRole("switch");
    expect(switches).toHaveLength(2);
    expect(new Set(switches.map((one) => one.getAttribute("aria-label"))).size).toBe(2);
    expect(switches[0]).toHaveAttribute("aria-checked", "true");
    expect(switches[1]).toHaveAttribute("aria-checked", "false");
  });

  it("reaches a switch by Tab and turns it with Space and Enter, one write each", async () => {
    const user = userEvent.setup();
    const onToggle = vi.fn();
    render(<BackgroundPageView view={{ crews, runs: [] }} onToggle={onToggle} />);
    const first = screen.getAllByRole("switch")[0]!;
    for (let i = 0; i < 20 && document.activeElement !== first; i += 1) await user.tab();
    expect(first).toHaveFocus();
    await user.keyboard(" ");
    expect(onToggle).toHaveBeenCalledTimes(1);
    expect(onToggle).toHaveBeenLastCalledWith(crews[0], false);
    await user.keyboard("{Enter}");
    expect(onToggle).toHaveBeenCalledTimes(2);
  });

  it("keeps focus on a switch whose write is in flight and sends nothing for another press", async () => {
    const user = userEvent.setup();
    const onToggle = vi.fn();
    render(<BackgroundPageView view={{ crews, runs: [] }} onToggle={onToggle} busy={new Set(["ci"])} />);
    const first = screen.getAllByRole("switch")[0]!;
    expect(first).toHaveAttribute("aria-disabled", "true");
    first.focus();
    expect(first).toHaveFocus();
    await user.keyboard(" ");
    expect(onToggle).not.toHaveBeenCalled();
  });

  it("is a table with named column headers", () => {
    render(<BackgroundPageView view={{ crews, runs: [] }} onToggle={() => undefined} />);
    const table = screen.getByRole("table", { name: "Background crews" });
    expect(within(table).getAllByRole("columnheader").length).toBeGreaterThan(3);
    expect(within(table).getAllByRole("row")).toHaveLength(crews.length + 1);
  });
});

describe("Background crew cards in the side panel", () => {
  it("are a labelled list of buttons, each named by its crew and state, in document order", async () => {
    const user = userEvent.setup();
    const onOpen = vi.fn();
    const { container } = render(<BackgroundCards crews={crews} onOpen={onOpen} />);
    expectNamedControls(container);
    expect(screen.getByRole("list", { name: "Background crews" })).toBeVisible();
    const cards = screen.getAllByRole("button");
    expect(cards[0]).toHaveAccessibleName(/Fix failing CI.*Needs review/);
    expect(cards[1]).toHaveAccessibleName(/Security advisories.*Idle/);
    await user.tab();
    expect(cards[0]).toHaveFocus();
    await user.tab();
    expect(cards[1]).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onOpen).toHaveBeenCalledWith(crews[1]);
    await user.keyboard(" ");
    expect(onOpen).toHaveBeenCalledTimes(2);
  });
});
