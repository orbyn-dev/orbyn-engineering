import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { escapeReportOf } from "../../../../../mock/escapeReport";
import { LiveEscapes } from "./LiveEscapes";
import { LogTabs, type LogTab } from "./LogHead";
import { log, posts, row, setupEscapeTest, stubFetch, stubWidth, type Call, type EscapeAnswers } from "./support";

/** Crew Designs v87: the Settings link and the Possible tab strip in the header of the escape log and of the possible list, at every width. */

let calls: Call[] = [];
let answers: EscapeAnswers;

beforeEach(() => {
  ({ calls, answers } = setupEscapeTest({
    possible: { status: 200, body: { project: "p-app", as_of: 1, total: 2, rows: [row({ id: "esc-4" }), row({ id: "esc-5" })] } },
    detail: { status: 200, body: { escape: log().rows[0], events: [], truncated: false, check: null } },
    decide: { status: 200, body: log().rows[0] },
    gap: { status: 200, body: log().rows[0] },
  }));
});
afterEach(() => {
  vi.unstubAllGlobals();
});

const tab = (name: RegExp | string) => screen.getByRole("tab", { name });

describe("the log's header links", () => {
  it("shows Coverage on the log, omits the retired Settings link, and writes nothing", async () => {
    const view = render(<LiveEscapes view="log" />);
    expect(await screen.findByRole("link", { name: "Coverage" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Settings" })).toBeNull();
    expect(posts(calls)).toEqual([]);
    view.unmount();

    render(<LiveEscapes view="possible" />);
    await screen.findByRole("tablist", { name: "Escape log views" });
    expect(screen.queryByRole("link", { name: "Coverage" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Settings" })).toBeNull();
  });
});

describe("the tab strip: All escapes, Possible N and Report", () => {
  it("shows the count the log reads, with All escapes selected on the log and each tab opening its page for the project", async () => {
    render(<LiveEscapes view="log" />);
    const strip = await screen.findByRole("tablist", { name: "Escape log views" });
    await screen.findByRole("tab", { name: "Possible 2" });
    expect(within(strip).getAllByRole("tab").map((entry) => entry.textContent)).toEqual(["All escapes", "Possible 2", "Report"]);
    expect(tab("All escapes")).toHaveAttribute("aria-selected", "true");
    expect(tab(/^Possible/)).toHaveAttribute("aria-selected", "false");
    expect(tab("Report")).toHaveAttribute("aria-selected", "false");
    expect(tab("Report")).toHaveAttribute("href", "#/settings/crew/escapes/dashboard?repo=p-app");
    expect(tab("All escapes")).toHaveAttribute("href", "#/settings/crew/escapes?repo=p-app");
    expect(tab(/^Possible/)).toHaveAttribute("href", "#/settings/crew/escapes/possible?repo=p-app");
    expect(tab(/^Possible/)).toHaveAccessibleName("Possible 2");
  });

  it("selects Possible on the possible list, whose count is the log's, never the sum with the confirmed ones", async () => {
    render(<LiveEscapes view="possible" />);
    expect(await screen.findByText(/2 possible escapes\./)).toBeInTheDocument();
    expect(tab(/^Possible/)).toHaveAttribute("aria-selected", "true");
    expect(tab(/^Possible/)).toHaveTextContent("Possible 2");
    expect(tab("All escapes")).toHaveAttribute("aria-selected", "false");
  });

  it("keeps the tab with 0 when none waits, and draws the count in full with its separator when many do", async () => {
    answers.log = { status: 200, body: log({ possible: 0 }) };
    const view = render(<LiveEscapes view="log" />);
    expect(await screen.findByRole("tab", { name: "Possible 0" })).toBeInTheDocument();
    view.unmount();
    answers.log = { status: 200, body: log({ possible: 3310 }) };
    render(<LiveEscapes view="log" />);
    expect(await screen.findByRole("tab", { name: "Possible 3,310" })).toBeInTheDocument();
  });

  it("reads out an ellipsis as a status while the log is read, and the list still opens", async () => {
    answers.log = "never";
    stubFetch(answers, calls);
    render(<LiveEscapes view="possible" />);
    const status = await screen.findByRole("status");
    expect(status).toHaveTextContent("reading");
    expect(tab(/^Possible/)).toHaveAccessibleName("Possible reading");
    expect(tab(/^Possible/)).toHaveTextContent("Possible …reading");
    expect(await screen.findByText(/2 possible escapes\./)).toBeInTheDocument();
  });

  it("says can’t read, with a dash and never a zero, when the log can’t be read", async () => {
    answers.log = { status: 500, body: { code: "unreadable", message: "The escape log on this device can’t be read." } };
    render(<LiveEscapes view="log" />);
    const possible = await screen.findByRole("tab", { name: "Possible can’t read" });
    expect(possible).toHaveTextContent("Possible –can’t read");
    expect(possible).not.toHaveTextContent("0");
    expect(possible).toHaveAttribute("href", "#/settings/crew/escapes/possible?repo=p-app");
  });

  it("draws the same strip in a 640 px window and in the 320 px panel", async () => {
    stubWidth(600);
    const view = render(<LiveEscapes view="possible" />);
    expect(await screen.findByRole("tab", { name: "Possible 2" })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByText("Dashboard")).toBeNull();
    view.unmount();
    vi.unstubAllGlobals();
    stubFetch(answers, calls);
    render(<LiveEscapes view="possible" panel />);
    expect(await screen.findByRole("tab", { name: "Possible 2" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("button", { name: "Open in Crew" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Settings" })).toBeNull();
    expect(screen.getAllByText(/Confirm$/).length).toBeGreaterThan(0);
  });
});

describe("the possible list when nothing waits", () => {
  it("says so as a neutral state with what would put an escape there, and draws no card, no Confirm and no confirmed table", async () => {
    answers.possible = { status: 200, body: { project: "p-app", as_of: 1, total: 0, rows: [] } };
    answers.log = { status: 200, body: log({ possible: 0 }) };
    render(<LiveEscapes view="possible" />);
    expect(await screen.findByText("Nothing waits for you")).toBeInTheDocument();
    expect(screen.getByText("60-day window.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("button", { name: /^Confirm escape:/ })).toBeNull();
    expect(screen.queryByText(/Confirmed escapes/)).toBeNull();
    expect(tab(/^Possible/)).toHaveAccessibleName("Possible 0");
  });

  it("leaves the window out of the sentence when the log can’t say it, rather than guessing one", async () => {
    answers.possible = { status: 200, body: { project: "p-app", as_of: 1, total: 0, rows: [] } };
    answers.log = { status: 500, body: { code: "unreadable", message: "x" } };
    render(<LiveEscapes view="possible" />);
    expect(await screen.findByText("Nothing waits for you")).toBeInTheDocument();
    expect(screen.queryByText(/day window/)).toBeNull();
  });

  it("a decision reads the count again, so the tab never keeps a number that was acted on", async () => {
    const { default: userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    render(<LiveEscapes view="possible" />);
    const card = (await screen.findAllByText("Confirm"))[0]!;
    await user.click(card);
    await vi.waitFor(() => expect(calls.filter(({ url }) => /\/api\/crew\/escapes\?project=p-app$/.test(url)).length).toBe(2));
    expect(posts(calls)).toHaveLength(1);
  });
});

describe("the way back above the title (Crew Designs v371)", () => {
  it("draws Back to Review above the title in a 640 px window and in the 320 px panel, on the log and the possible list, and not at the full width", async () => {
    const backs: Array<[string, () => void, "log" | "possible", boolean]> = [
      ["window log", () => stubWidth(600), "log", false],
      ["window possible", () => stubWidth(600), "possible", false],
      ["panel log", () => undefined, "log", true],
      ["panel possible", () => undefined, "possible", true],
    ];
    for (const [, draw, view, panel] of backs) {
      draw();
      const mounted = render(<LiveEscapes view={view} panel={panel} />);
      const back = await screen.findByRole("link", { name: "Back to Review" });
      // The link returns to Settings › Crew and sends nothing.
      expect(back).toHaveAttribute("href", "#/settings/crew");
      expect(back.compareDocumentPosition(screen.getByText("Escape log"))).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
      mounted.unmount();
    }
    expect(posts(calls)).toEqual([]);
    stubWidth(1200);
    render(<LiveEscapes view="log" />);
    await screen.findByRole("tablist", { name: "Escape log views" });
    expect(screen.queryByRole("link", { name: "Back to Review" })).toBeNull();
  });
});

describe("keyboard navigation and roving tabindex on LogTabs (UX-648)", () => {
  const views: readonly LogTab[] = ["all", "possible", "report"];
  const hrefs = ["", "/possible", "/dashboard"].map((suffix) => `#/settings/crew/escapes${suffix}?repo=p-app`);

  it.each(views)("uses one Tab stop and wraps arrows/Home/End on %s without navigating or changing selection", async (active) => {
    const user = userEvent.setup();
    const locationBefore = window.location.href;
    render(
      <>
        <button type="button">Before</button>
        <LogTabs project="p-app" tab={active} read={{ status: "ready", data: log(), error: null, refreshing: false }} />
        <button type="button">After</button>
      </>,
    );
    const tabs = within(screen.getByRole("tablist", { name: "Escape log views" })).getAllByRole("tab");
    const index = views.indexOf(active);
    const before = screen.getByRole("button", { name: "Before" });
    const after = screen.getByRole("button", { name: "After" });

    expect(tabs.map((entry) => entry.tabIndex)).toEqual(views.map((entry) => (entry === active ? 0 : -1)));
    expect(tabs.map((entry) => entry.getAttribute("href"))).toEqual(hrefs);

    // Forward and reverse Tab enter only on the active tab.
    before.focus();
    await user.tab();
    expect(tabs[index]).toHaveFocus();
    await user.tab();
    expect(after).toHaveFocus();
    await user.tab({ shift: true });
    expect(tabs[index]).toHaveFocus();
    await user.tab({ shift: true });
    expect(before).toHaveFocus();

    const assertSelectedUnchanged = () => {
      expect(tabs.map((entry) => entry.getAttribute("aria-selected"))).toEqual(views.map((entry) => (entry === active ? "true" : "false")));
      expect(window.location.href).toBe(locationBefore);
    };

    // ArrowRight wraps across all three views.
    tabs[index]!.focus();
    for (let step = 1; step <= 3; step += 1) {
      await user.keyboard("{ArrowRight}");
      expect(tabs[(index + step) % 3]).toHaveFocus();
      assertSelectedUnchanged();
    }

    // ArrowLeft wraps in reverse across all three views.
    for (let step = 1; step <= 3; step += 1) {
      await user.keyboard("{ArrowLeft}");
      expect(tabs[(index + 3 - step) % 3]).toHaveFocus();
      assertSelectedUnchanged();
    }

    // End and Home reach the last and first tabs from any starting view.
    await user.keyboard("{End}");
    expect(tabs[2]).toHaveFocus();
    assertSelectedUnchanged();
    await user.keyboard("{Home}");
    expect(tabs[0]).toHaveFocus();
    assertSelectedUnchanged();

    // After arrowing to an inactive tab, both Shift+Tab and Tab exit cleanly and re-entry restores focus to the active tab.
    tabs[index]!.focus();
    await user.keyboard("{ArrowRight}");
    expect(tabs[(index + 1) % 3]).toHaveFocus();
    await user.tab({ shift: true });
    expect(before).toHaveFocus();
    await user.tab();
    expect(tabs[index]).toHaveFocus();

    await user.keyboard("{ArrowRight}");
    expect(tabs[(index + 1) % 3]).toHaveFocus();
    await user.tab();
    expect(after).toHaveFocus();
    await user.tab({ shift: true });
    expect(tabs[index]).toHaveFocus();
  });

  it("does not intercept modifier-chord Arrow, Home, or End presses", async () => {
    const user = userEvent.setup();
    render(<LogTabs project="p-app" tab="possible" read={{ status: "ready", data: log(), error: null, refreshing: false }} />);
    const tabs = screen.getAllByRole("tab");
    tabs[1]!.focus();
    const prevented: Array<{ key: string; defaultPrevented: boolean }> = [];
    const record = (event: globalThis.KeyboardEvent) => {
      if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
        prevented.push({ key: event.key, defaultPrevented: event.defaultPrevented });
      }
    };
    document.addEventListener("keydown", record);
    try {
      await user.keyboard("{Meta>}{ArrowLeft}{/Meta}");
      expect(tabs[1]).toHaveFocus();
      await user.keyboard("{Alt>}{ArrowLeft}{/Alt}");
      expect(tabs[1]).toHaveFocus();
      await user.keyboard("{Control>}{Home}{/Control}");
      expect(tabs[1]).toHaveFocus();
      await user.keyboard("{Control>}{End}{/Control}");
      expect(tabs[1]).toHaveFocus();
      await user.keyboard("{Shift>}{ArrowRight}{/Shift}");
      expect(tabs[1]).toHaveFocus();
    } finally {
      document.removeEventListener("keydown", record);
    }
    expect(prevented).toEqual([
      { key: "ArrowLeft", defaultPrevented: false },
      { key: "ArrowLeft", defaultPrevented: false },
      { key: "Home", defaultPrevented: false },
      { key: "End", defaultPrevented: false },
      { key: "ArrowRight", defaultPrevented: false },
    ]);
  });

  it("keeps roving tabindex and arrow keys working during loading, error, and omitted Possible counts", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<LogTabs project="p-app" tab="possible" read={{ status: "loading", data: null, error: null, refreshing: false }} />);
    let tabs = screen.getAllByRole("tab");
    expect(tabs.map((entry) => entry.tabIndex)).toEqual([-1, 0, -1]);
    tabs[1]!.focus();
    await user.keyboard("{ArrowLeft}");
    expect(tabs[0]).toHaveFocus();

    rerender(<LogTabs project="p-app" tab="all" read={{ status: "error", data: null, error: new ApiFailure("unreadable", "bad", 500), refreshing: false }} />);
    tabs = screen.getAllByRole("tab");
    expect(tabs.map((entry) => entry.tabIndex)).toEqual([0, -1, -1]);
    tabs[0]!.focus();
    await user.keyboard("{End}");
    expect(tabs[2]).toHaveFocus();

    rerender(<LogTabs project="p-app" tab="report" />);
    tabs = screen.getAllByRole("tab");
    expect(tabs.map((entry) => entry.tabIndex)).toEqual([-1, -1, 0]);
    expect(tabs[1]).toHaveAccessibleName("Possible");
  });

  it("keeps visible focus styles enabled for tab links", () => {
    const baseCss = readFileSync(join(__dirname, "../../../../styles/base.css"), "utf8");
    const crewCss = readFileSync(join(__dirname, "../../shared/design.css"), "utf8");
    expect(baseCss).toMatch(/button:focus-visible,\s*a:focus-visible,\s*summary:focus-visible,\s*\[tabindex\]:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--color-focus\);/);
    expect(crewCss).not.toMatch(/\.cx-cwseg\s+a[^}]*outline:\s*none/);
  });

  it("keeps one sequential Tab stop and arrow wrapping inside all three LiveEscapes hosts", async () => {
    const user = userEvent.setup();
    const rest = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: string, init?: RequestInit) =>
      String(input).includes("/api/crew/escapes/report")
        ? new Response(JSON.stringify(escapeReportOf("figures", 60, 1_793_984_400)), { status: 200 })
        : rest(input, init),
    );

    // 1. Live log host (`all` active, with Possible count)
    const logView = render(<LiveEscapes view="log" />);
    await screen.findByRole("tab", { name: "Possible 2" });
    const logBefore = await screen.findByRole("link", { name: "Coverage" });
    const firstRow = await screen.findByRole("button", { name: "Old returnTo links stopped redirecting" });
    logBefore.focus();
    await user.tab();
    expect(tab("All escapes")).toHaveFocus();
    await user.tab();
    expect(firstRow).toHaveFocus();
    await user.tab({ shift: true });
    expect(tab("All escapes")).toHaveFocus();
    await user.tab({ shift: true });
    expect(logBefore).toHaveFocus();
    tab("All escapes").focus();
    await user.keyboard("{ArrowLeft}");
    expect(tab("Report")).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(tab("All escapes")).toHaveFocus();
    logView.unmount();

    // 2. Live possible host (`possible` active, with Possible count)
    const possibleView = render(
      <>
        <button type="button">Before possible</button>
        <LiveEscapes view="possible" />
      </>,
    );
    await screen.findByText(/2 possible escapes\./);
    const possibleBefore = screen.getByRole("button", { name: "Before possible" });
    const firstConfirm = screen.getAllByRole("button", { name: /^Confirm escape:/ })[0]!;
    possibleBefore.focus();
    await user.tab();
    expect(tab("Possible 2")).toHaveFocus();
    await user.tab();
    expect(firstConfirm).toHaveFocus();
    await user.tab({ shift: true });
    expect(tab("Possible 2")).toHaveFocus();
    await user.tab({ shift: true });
    expect(possibleBefore).toHaveFocus();
    tab("Possible 2").focus();
    await user.keyboard("{ArrowRight}");
    expect(tab("Report")).toHaveFocus();
    await user.keyboard("{Home}");
    expect(tab("All escapes")).toHaveFocus();
    possibleView.unmount();

    // 3. Full report host (`LiveEscapeDashboard`, `report` active)
    render(<LiveEscapes view="dashboard" />);
    await screen.findByRole("img", { name: "Merges and confirmed escapes per week" });
    const ninetyDays = screen.getByRole("button", { name: "90 days" });
    const firstReportLink = screen.getAllByRole("link", { name: "Open the escape log" })[0]!;
    ninetyDays.focus();
    await user.tab();
    expect(tab("Report")).toHaveFocus();
    await user.tab();
    expect(firstReportLink).toHaveFocus();
    await user.tab({ shift: true });
    expect(tab("Report")).toHaveFocus();
    await user.tab({ shift: true });
    expect(ninetyDays).toHaveFocus();
    tab("Report").focus();
    await user.keyboard("{ArrowRight}");
    expect(tab("All escapes")).toHaveFocus();
    await user.keyboard("{ArrowLeft}");
    expect(tab("Report")).toHaveFocus();
  });
});
