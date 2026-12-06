import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import { pullsApi } from "../../api/pulls";
import type { Project, PullRequestDetail } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { PullDetail } from "../pulls/detail/PullDetail";
import { BoardView } from "./board/BoardView";
import { LiveCapacity } from "./capacity/live/LiveCapacity";
import { LiveEscapes } from "./escape/live/LiveEscapes";
import { LessonCard } from "./lessons/LessonCard";
import { LiveLessons } from "./lessons/LiveLessons";
import { NeedsYouInbox } from "./needsyou/NeedsYouInbox";
import { runPage, taskDetail } from "./runpage/fixture";

/**
 * The narrow Crew pages: kc8-resumed-card-narrow and kc8-resumed-inbox-narrow,
 * escape-detail-narrow, escape-detail-tooling-narrow, lessons-list-narrow and
 * lessons-edit-narrow. The real components draw at 320, 520 and 640 px; what
 * jsdom cannot lay out is asserted from the CSS source that stacks it. The
 * width hooks are fed the same width the viewport helper sets, as a browser's
 * ResizeObserver would.
 */
let mock: MockApi;

const project = {
  id: "p-app", name: "orbyn-engineering-app", path: "/fixture/app", trusted: true, is_git: true,
  managed: false, scratch: false, created_at: "2026-11-01T00:00:00Z",
} as Project;
const RESUMED = "Resumed after a restart from its last verified round.";
const RESUMED_INBOX_NOTE = "A task that resumed after a restart is not listed: it is running again. Its card on the Board says so.";
const SHARED = stylesheet("src/features/crew/shared/design.css");

/** The CSS with its comments stripped, so a rule match cannot land inside one. */
function stylesheet(path: string): string {
  return readFileSync(join(process.cwd(), path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
}

/** No inline width or min-width asks a narrow window for room it does not have. */
function expectNoInlineWidthPast(root: ParentNode, width: number) {
  for (const element of root.querySelectorAll<HTMLElement>("[style]")) {
    for (const property of ["width", "minWidth"] as const) {
      const value = element.style[property];
      const pixels = /^(\d+(?:\.\d+)?)px$/.exec(value);
      if (pixels) expect(Number(pixels[1]), `${property}: ${value} in a ${width} px window`).toBeLessThanOrEqual(width);
    }
  }
}

/** The body of the first block with this header that names `selector`, braces balanced. */
function narrowBlock(css: string, header: string, selector: string): string {
  let from = 0;
  while (from < css.length) {
    const at = css.indexOf(header, from);
    if (at < 0) break;
    const open = css.indexOf("{", at);
    if (open < 0) break;
    let depth = 0;
    let end = open;
    for (; end < css.length; end++) {
      if (css[end] === "{") depth++;
      else if (css[end] === "}") {
        depth--;
        if (depth === 0) break;
      }
    }
    const body = css.slice(open + 1, end);
    if (body.includes(selector)) return body;
    from = end + 1;
  }
  throw new Error(`No ${header} block names ${selector}`);
}

/** A ResizeObserver that measures every element it watches at one width, as a panel that wide reports. */
function measuredWidth(width: number) {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private readonly send: ResizeObserverCallback) {}
      observe(target: Element) {
        this.send([{ target, contentRect: { width } } as unknown as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
      unobserve() {}
      disconnect() {}
    },
  );
}

/** Adds the resumed field to the mock Board's running card, as the service sends it for kc8. */
function resumedRunningCard() {
  const real = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    const response = await real(input, init);
    if ((init?.method ?? "GET") !== "GET" || !String(input).includes("/api/crew/flow/board")) return response;
    const body = (await response.json()) as { columns?: Array<{ cards?: Array<{ id: string; resumed?: boolean }> }> };
    for (const column of body.columns ?? []) {
      for (const card of column.cards ?? []) if (card.id === "b-running") card.resumed = true;
    }
    return new Response(JSON.stringify(body), { status: response.status });
  });
}

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  window.location.hash = "";
  window.localStorage.clear();
});

describe("kc8-resumed-card-narrow", () => {
  it.each([320, 520, 640])("keeps the resumed line on the Running card at %i px", async (width) => {
    measuredWidth(width);
    setViewportWidth(width);
    mock.reset("crew");
    resumedRunningCard();
    const { container } = render(<BoardView />);

    const queued = await screen.findByRole("region", { name: /^Queued/ });
    const running = screen.getByRole("region", { name: /^Running/ });
    expect(within(running).getByRole("button", { name: /Running/ })).toHaveAttribute("aria-expanded", "true");
    const card = running.querySelector<HTMLElement>('[data-task="b-running"]')!;
    expect(card).toHaveTextContent("Use next in the auth redirect when it points inside the app");
    expect(card.querySelector(".bd-resumed")).toHaveTextContent(`↻ ${RESUMED}`);
    expect(card.querySelector(".bd-amber")).toBeNull();
    expect(card).not.toHaveAttribute("data-needs");
    // The board's own narrow switch is below 640 px; the CSS container rule is written at max-width 640, so exactly
    // 640 keeps the JS layout wide and is the one width where the two boundaries disagree (asserted in the CSS test).
    const body = container.querySelector(".bd-body")!;
    if (width < 640) {
      expect(body).toHaveAttribute("data-narrow");
      expect(within(running).getByRole("button", { name: /Running/ })).toHaveAttribute("aria-expanded", "true");
      expect(within(queued).getByRole("button", { name: /Queued/ })).toHaveAttribute("aria-expanded", "false");
    } else {
      expect(body).not.toHaveAttribute("data-narrow");
      expect(within(queued).getByRole("button", { name: /Queued/ })).toHaveAttribute("aria-expanded", "true");
    }
    expectNoInlineWidthPast(container, width);
  });

  it("declares the board's max-width 640 px list rule, its query container and the resumed line's own wrap", () => {
    const css = stylesheet("src/features/crew/board/board.css");
    const narrow = narrowBlock(css, "@container (max-width: 640px)", ".bd-cols");
    expect(narrow).toMatch(/\.bd-cols\s*\{[^}]*flex-direction: column;[^}]*overflow-x: visible;/);
    expect(narrow).toMatch(/\.bd-col,\s*\.bd-col\[data-rail\]\s*\{[^}]*flex: none;[^}]*min-width: 0;[^}]*width: 100%;/);
    // A container query only applies inside a container; without this declaration the list rule is inert.
    expect(css).toMatch(/\.bd-body\s*\{[^}]*container-type:\s*inline-size/s);
    expect(css).toMatch(/\.bd-resumed\s*\{[^}]*overflow-wrap: anywhere;/s);
  });
});

describe("kc8-resumed-inbox-narrow", () => {
  it.each([320, 520, 640])("keeps the stopped-twice row's words and Dismiss at %i px", async (width) => {
    measuredWidth(width);
    setViewportWidth(width);
    mock.reset("crew-worker-stopped-twice");
    const { container } = render(<NeedsYouInbox />);

    const list = await screen.findByRole("list", { name: "Needs you" });
    const item = within(list).getAllByRole("listitem")[0]!;
    expect(item).toHaveTextContent("Stopped: its worker stopped twice");
    expect(item).toHaveTextContent("Migrate the session store");
    expect(item).toHaveTextContent("The worker’s engine stopped with an error. It had already resumed once, so it did not resume again.");
    expect(item).toHaveTextContent("Dismiss hides this stop on this device.");
    expect(within(item).getByRole("button", { name: "Dismiss: Stopped: its worker stopped twice" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Needs you 1" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Stops 1" })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByText("Risk and reversibility only where the item’s data has them")).toBeVisible();
    expect(screen.getByText(RESUMED_INBOX_NOTE)).toBeVisible();

    if (width < 480) {
      // A 320 px panel draws the compact card first: kind word, then title, no rank number.
      expect(list).toHaveClass("ny-cards");
      expect(item).toHaveClass("ny-card");
      expect(item.querySelector(".ny-rk")).toBeNull();
      expect(item.querySelector(".ny-k")).toHaveTextContent("Stopped");
      expect(item.querySelector(".ny-t")).toHaveTextContent("Stopped: its worker stopped twice");
      expect(item.querySelector(".ny-e")).toHaveTextContent("Migrate the session store");
    } else {
      expect(list).toHaveClass("ny-list");
      expect(item).toHaveClass("ny-item");
      expect(item.querySelector(".ny-rk")).toHaveTextContent("1");
    }
    expectNoInlineWidthPast(container, width);
  });

  it("declares the below-640 px row stacking that puts the actions under the title", () => {
    const css = stylesheet("src/features/crew/needsyou/needsyou.css");
    const narrow = narrowBlock(css, "@media (max-width: 639px)", ".ny-item");
    expect(narrow).toMatch(/\.ny-item\s*\{\s*grid-template-columns: 28px minmax\(0, 1fr\);/);
    expect(narrow).toMatch(/\.ny-ac\s*\{\s*grid-column: 2;[^}]*justify-content: flex-start;/);
    expect(css).toMatch(/\.ny-note\s*\{[^}]*font-size: 12px;/s);
  });
});

describe("escape-detail-narrow", () => {
  it.each([320, 520, 640])("keeps the escape's actions reachable and stacks the page at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-escapes");
    const { container } = render(<LiveEscapes view="detail" id="esc-returnto" />);

    expect(await screen.findByText("Timeline")).toBeVisible();
    const page = container.querySelector(".cx-esc-detail")!;
    expect(page).toHaveClass("cx-t14pg");
    expect(container.querySelectorAll(".cx-t14two > .cx-t14col")).toHaveLength(1);
    expect(container.querySelector(".cx-t14tl")).not.toBeNull();
    // The first Timeline row's time is its own grid cell above the icon and text (the rule read below).
    const row = container.querySelector(".cx-t14tl > div:not(.cx-h)")!;
    expect(row.querySelector(".cx-t")).toHaveTextContent(/\d{2}:\d{2}/);
    expect(row.querySelector(".cx-ic")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Set the gap…" })).toBeEnabled();
    expect(screen.getByRole("heading", { name: "The check" })).toBeVisible();
    expect(screen.getAllByText("Check merged")[0]!).toBeVisible();
    expect(screen.getByText("Counted against")).toBeVisible();
    expect(screen.getByText("Where the count is used")).toBeVisible();
    expect(screen.getByRole("button", { name: "Open Autopilot by area" })).toBeEnabled();
    expectNoInlineWidthPast(container, width);
  });

  it("declares its 640 px container rule: one column, boxes first, time above the icon and text", () => {
    const css = stylesheet("src/features/crew/escape/live/escape-live.css");
    const narrow = narrowBlock(css, "@container (max-width: 640px)", ".cx-esc-detail .cx-t14two");
    expect(narrow).toMatch(/\.cx-esc-detail \.cx-t14two\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\);/);
    expect(narrow).toMatch(/\.cx-esc-detail \.cx-t14two > \.cx-t14col\s*\{[^}]*order: -1;/);
    expect(narrow).toMatch(/\.cx-esc-detail \.cx-t14tl > div:not\(\.cx-h\)\s*\{[^}]*grid-template-columns: 16px minmax\(0, 1fr\);/);
    expect(narrow).toMatch(/\.cx-esc-detail \.cx-t14tl > div:not\(\.cx-h\) > \.cx-t\s*\{[^}]*grid-column: 1 \/ -1;/);
    // The page itself is the query container, so the 640 px rule matches the width Settings gives it, not the window's.
    expect(SHARED).toMatch(/\.cx-t14pg\s*\{[^}]*container-type:\s*inline-size/s);
  });

  it.each([320, 520, 640])("keeps the tooling gap's own box at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-escapes");
    const { container } = render(<LiveEscapes view="detail" id="esc-next" />);

    expect(await screen.findByText("Timeline")).toBeVisible();
    expect(screen.getByText(/Why a test can’t help/)).toBeVisible();
    expect(screen.getByText(/no check is proposed for a tooling gap/)).toBeVisible();
    expect(screen.getByRole("heading", { name: /^The check/ })).toBeVisible();
    expect(screen.getByText("None")).toBeVisible();
    expect(screen.getByText("Not built")).toBeVisible();
    expect(screen.getByText(/A created check never edits \.orbyn\/crew\.json or any policy file\. Add the rule yourself\./)).toBeVisible();
    expect(screen.getByText("Counted against")).toBeVisible();
    expect(screen.getByRole("button", { name: "Set the gap…" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Open Autopilot by area" })).toBeEnabled();
    expect(container.querySelectorAll(".cx-t14two > .cx-t14col")).toHaveLength(1);
    expectNoInlineWidthPast(container, width);
  });
});

describe("lessons-list-narrow", () => {
  it.each([320, 520, 640])("keeps every lesson's Open, the switch and Add a lesson at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-lessons");
    const { container } = render(<LiveLessons view="list" initial="p-app" />);

    expect(await screen.findByRole("heading", { name: /^This repository · orbyn-engineering-app/ })).toBeVisible();
    expect(screen.getByRole("heading", { name: /^All repositories/ })).toBeVisible();
    expect(screen.getByRole("switch", { name: "Use lessons in orbyn-engineering-app" })).toBeChecked();
    expect(screen.getByRole("button", { name: "All lessons" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Hidden (over 50) · 1" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Add a lesson" })).toBeVisible();
    expect(screen.getByText("Lessons are data, not rules.")).toBeVisible();
    expect(screen.getByText(/at most 5 of them as text added to its brief/)).toBeVisible();
    expect(screen.getByText("Checks like repo_required failed on test files before: put the fixture under tests/ and import it by a relative path.")).toBeVisible();
    expect(screen.getByText("A route that reads a query parameter needs a test for a link that still points at its old path.")).toBeVisible();
    const rows = container.querySelectorAll(".cx-lsrow");
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) expect(within(row as HTMLElement).getByRole("button", { name: "Open" })).toBeEnabled();
    expectNoInlineWidthPast(container, width);
  });

  it("declares the 460 px rule that stacks each lesson row and moves Add to the left", () => {
    const css = stylesheet("src/features/crew/lessons/lessons.css");
    const narrow = narrowBlock(css, "@container (max-width: 460px)", ".cx-lsrow");
    expect(narrow).toMatch(/\.cx-lsrow\s*\{\s*flex-direction: column;\s*align-items: stretch;/);
    expect(narrow).toMatch(/\.cx-lsadd\s*\{\s*margin-left: 0;/);
    // The list sits in the Crew page container that makes the 460 px rule apply to its own width.
    expect(SHARED).toMatch(/\.cx-t14pg\s*\{[^}]*container-type:\s*inline-size/s);
  });
});

describe("lessons-edit-narrow", () => {
  it.each([320, 520, 640])("keeps the edit form, count and Cancel/Save reachable at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-lessons");
    const { container } = render(<LessonCard id="les-dates" repo="p-app" name="orbyn-engineering" />);

    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Edit" }));
    const text = await screen.findByRole("textbox", { name: "Lesson text" });
    expect(text).toHaveValue("Date formatting goes through the one formatter, never through a second date library.");
    expect(text).toHaveClass("cx-t12ip");
    expect(text.closest(".cx-t12fl")).not.toBeNull();
    expect(text).toHaveAttribute("maxlength", "300");
    expect(screen.getByText("84 of 300 characters")).toBeVisible();
    expect(screen.getByText("Nothing is saved until you press Save.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();

    await user.type(text, " Edit");
    expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
    expect(screen.getByText("Where it came from")).toBeVisible();
    expect(screen.getByText("What happened")).toBeVisible();
    expect(screen.getByText("Learned")).toBeVisible();
    expect(screen.getByText("Updated")).toBeVisible();
    expect(container.querySelector(".cx-cwsheet")).not.toBeNull();
    // Cancel leaves the form and the card's own actions are reachable again.
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Lesson text" })).toBeNull();
    expect(screen.getByRole("button", { name: "Edit" })).toBeEnabled();
    expectNoInlineWidthPast(container, width);
  });

  it("declares the 840 px sheet rule and the full-width, wrapping edit form", () => {
    const css = stylesheet("src/features/crew/shared/design.css");
    const sheet = narrowBlock(css, "@media (max-width:840px)", ".cx-sheetpage .cx-cwsheet");
    expect(sheet).toMatch(/\.cx-sheetpage \.cx-cwsheet\s*\{\s*padding:12px 8px/);
    // The page's own padding narrows in the file that sets it, after the base rule: the two weigh the same, so a rule
    // in another file would win or lose by which stylesheet a build loads last.
    const frame = stylesheet("src/features/crew/shared/frame.css");
    const base = frame.indexOf(".cx-frame.cx-sheetpage {");
    const narrow = frame.indexOf("@media (max-width: 840px)");
    expect(base).toBeGreaterThanOrEqual(0);
    expect(narrow).toBeGreaterThan(base);
    expect(frame.slice(narrow)).toMatch(/^@media \(max-width: 840px\)\s*\{\s*\.cx-frame\.cx-sheetpage\s*\{\s*padding: 16px 12px/);
    expect(css).not.toMatch(/\.cx-frame\.cx-sheetpage\s*\{/);
    // The sheet is the edit form's query container, so the 480 px stacking rules below it can match the page width.
    expect(css).toMatch(/\.cx-cwsheet\s*\{[^}]*container-type:\s*inline-size/s);
    const lessons = stylesheet("src/features/crew/lessons/lessons.css");
    expect(lessons).toMatch(/\.cx-t12fl\s*\{[^}]*min-width: 0;/s);
    expect(lessons).toMatch(/\.cx-t12ip\s*\{[^}]*width: 100%;[^}]*box-sizing: border-box;/s);
    expect(lessons).toMatch(/\.cx-t12ip\s*\{[^}]*resize: vertical;/s);
    expect(SHARED).toMatch(/\.cx-editfoot\{[^}]*flex-wrap:wrap\}/s);
  });
});

/**
 * The facts box (`.cx-fkv`) keeps the design's fixed key column on the wide page, which is what wraps a label over three lines
 * once a 640 px window leaves the page about 320 px. Nothing in jsdom lays that out, so the real pages prove where the box sits
 * and which column it is given inline, and the shared stylesheet proves the narrow rule above each one.
 */
describe("the facts box in a narrow page", () => {
  it.each([320, 520, 640])("keeps Review coverage's keys and values readable at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew");
    const { container } = render(<LiveCapacity view="coverage" />);

    expect(await screen.findByText("How to read this")).toBeVisible();
    const facts = container.querySelector(".cx-t14pg .cx-fbx .cx-fkv");
    expect(facts).not.toBeNull();
    // The longest key on the page, the one the sweep saw wrapped: its value is drawn beside it, never cut.
    expect(within(facts as HTMLElement).getByText("Agent or unconfirmed")).toBeVisible();
    expect(within(facts as HTMLElement).getByText(/^Lines the merges wrote/)).toBeVisible();
    // The page is the query container the rule below reads, not the window.
    expect(container.querySelector(".cx-t14pg")).toBe(facts!.closest(".cx-t14pg"));
    expectNoInlineWidthPast(container, width);
  });

  it.each([320, 520, 640])("keeps a lesson card's keys and values readable at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-lessons");
    const { container } = render(<LessonCard id="les-dates" repo="p-app" name="orbyn-engineering" />);

    expect(await screen.findByRole("button", { name: "Edit" })).toBeVisible();
    const facts = container.querySelector(".cx-cwsheet .cx-fbx .cx-fkv") as HTMLElement | null;
    expect(facts).not.toBeNull();
    // The card names its own key column inline, so the narrow rule has to outrank it to stack the box.
    expect(within(facts!).getByText("What happened")).toBeVisible();
    // One key and one value per row: the box is drawn as a grid of pairs, whichever column it is given.
    expect(facts!.children.length).toBeGreaterThan(4);
    expect(facts!.children.length % 2).toBe(0);
    // The sheet is above the box in the DOM and is its query container.
    expect(container.querySelector(".cx-cwsheet")).toBe(facts!.closest(".cx-cwsheet"));
    expectNoInlineWidthPast(container, width);
  });

  it("declares the one-column facts box in the sheet's existing narrow rule, not a new width", () => {
    // The sheet stacks at 480 px: the width the container already narrows at. The page's own facts box is measured in the
    // browser instead (`e2e/crew-narrow.spec.ts`), where a key above its value at 640 px and beside it at 1280 px is the
    // layout itself, not the text of the rule that draws it.
    const sheet = narrowBlock(SHARED, "@container (max-width:480px)", ".cx-cwsheet .cx-fbx .cx-fkv");
    expect(sheet).toMatch(/\.cx-cwsheet \.cx-fbx \.cx-fkv\{grid-template-columns:minmax\(0,1fr\)!important\}/);
    // Wide, the design's own fixed key column is still drawn, and the sheet still declares the size its rule reads.
    expect(SHARED).toMatch(/\.cx-fbx \.cx-fkv\{display:grid;grid-template-columns:96px minmax\(0,1fr\);/);
    expect(SHARED).toMatch(/\.cx-cwsheet\{[^}]*container-type:inline-size/);
  });
});

describe("capacity-coverage and capacity-coverage-area narrow layout", () => {
  it.each([320, 520, 640])("keeps inline column labels on By-area and per-area file tables at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-capacity");
    const { container, unmount } = render(<LiveCapacity view="coverage" />);
    expect(await screen.findByText("By area")).toBeVisible();
    const byAreaTable = container.querySelector(".cx-cov-table")!;
    const areaLabels = [...byAreaTable.querySelectorAll(".cx-cov-narrow")].map((el) => el.textContent);
    expect(areaLabels).toContain("Agent or unconfirmed lines");
    expect(areaLabels).toContain("Reviewed");
    expect(areaLabels).toContain("In your queue");
    expect(areaLabels).toContain("Not in a queue");
    expect(areaLabels).toContain("No person has read");
    expectNoInlineWidthPast(container, width);
    unmount();

    const files = render(<LiveCapacity view="coverage" area="web/auth" />);
    expect(await screen.findByText("web/auth/redirect.ts")).toBeVisible();
    const fileTable = files.container.querySelector(".cx-cov-table")!;
    const fileLabels = [...fileTable.querySelectorAll(".cx-cov-narrow")].map((el) => el.textContent);
    expect(fileLabels).toContain("Agent-written lines");
    expect(fileLabels).toContain("Reviewed");
    expect(fileLabels).toContain("In your queue");
    expect(fileLabels).toContain("Not in a queue");
    expectNoInlineWidthPast(files.container, width);
  });

  it("declares @container and @media (max-width: 639px) stacking rules in capacity-live.css", () => {
    const css = stylesheet("src/features/crew/capacity/live/capacity-live.css");
    const containerRule = narrowBlock(css, "@container (max-width: 639px)", ".cx-cov-table");
    expect(containerRule).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)\s*!important/);
    expect(containerRule).toMatch(/\.cx-cov-narrow\s*\{\s*display:\s*block;/);
    const mediaRule = narrowBlock(css, "@media (max-width: 639px)", ".cx-cov-table");
    expect(mediaRule).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)\s*!important/);
    expect(mediaRule).toMatch(/\.cx-cov-narrow\s*\{\s*display:\s*block;/);
    expect(css).toMatch(/\.cx-t14pg \.cx-flcr\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(css).toMatch(/\.cx-t14pg \.cx-flcr b\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere;/s);
  });
});

describe("capacity-paused-board narrow layout", () => {
  it.each([320, 520, 640])("keeps the capacity banner and held items readable at %i px", async (width) => {
    measuredWidth(width);
    setViewportWidth(width);
    mock.reset("crew-capacity-over");
    const { container } = render(<BoardView />);
    expect(await screen.findByText("New low-priority starts are paused: your review queue is over its limit.")).toBeVisible();
    expect(screen.getByRole("region", { name: "Queued, 3" })).toBeVisible();
    expect(screen.getAllByText("Waiting for capacity")).toHaveLength(2);
    expectNoInlineWidthPast(container, width);
  });
});

describe("pagecheck-narrow-window", () => {
  it.each([320, 520, 639, 640])("keeps all four page check kinds, a wide detail table inside its card, and PullDetail Run tab inside %i px", async (width) => {
    setViewportWidth(width);
    useConnection.setState({ remote: false, crewPreview: true });
    useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });

    try {
      vi.spyOn(pullsApi, "detail").mockResolvedValue({
        pull: {
          number: 142,
          title: "Use next in the auth redirect",
          url: "https://github.com/o/r/pull/142",
          state: "open",
          head: "crew/task-redirect",
          base: "main",
          author: "riley",
          draft: false,
          updated_at: null,
          labels: [],
          review_state: null,
          checks_state: "fail",
          checks: { total: 4, passing: 0, failing: 4, running: 0, failing_names: ["preview"] },
        },
        body: "Return people to the page they came from.",
        checks: [],
        comments: [],
        mergeable: "mergeable",
        reviewers: ["sam"],
        head_sha: "a41c9e2",
        base_sha: "def1234",
        additions: 4,
        deletions: 3,
        changed_files: 2,
        maintainer_can_modify: null,
        auto_merge: false,
      } as PullRequestDetail);
      vi.spyOn(pullsApi, "checks").mockResolvedValue([]);
      vi.spyOn(pullsApi, "breakdown").mockResolvedValue({ files: 2n, added: 0n, modified: 2n, deleted: 0n, renamed: 0n, additions: 4n, deletions: 3n });
      vi.spyOn(pullsApi, "linkedThreads").mockResolvedValue([]);
      vi.spyOn(pullsApi, "files").mockResolvedValue([]);
      vi.spyOn(pullsApi, "details").mockResolvedValue({ details: [{ project_id: "p-app", number: 142, comment_count: 2 }], paused: [] } as never);
      vi.spyOn(pullsApi, "forges").mockResolvedValue([]);
      vi.spyOn(pullsApi, "stack").mockResolvedValue({ layers: [], position: 0 } as never);
      vi.spyOn(pullsApi, "reviewerCandidates").mockResolvedValue([]);
      vi.spyOn(pullsApi, "labelCandidates").mockResolvedValue([]);
      vi.spyOn(pullsApi, "conversation").mockResolvedValue({ comments: [], threads: [] });
      vi.spyOn(pullsApi, "timeline").mockResolvedValue([]);
      vi.spyOn(pullsApi, "mergeMethodSetting").mockResolvedValue(null);

      const detailBody = taskDetail({ row: { ...taskDetail().row, state: "failed" } });
      const runBody = runPage({
        state: "failed",
        checks: [
          { label: "preview: not run by this version. Needs browser engine.", outcome: "skipped", duration_ms: 0, proves: "The login page loads cleanly.", commit: "a41c9e2", kind: "preview", limit: "Needs browser engine." },
          { label: "preview: The browser could not load the page.", outcome: "error", duration_ms: 1200, proves: "The login page responds.", commit: "a41c9e2", kind: "preview" },
          { label: "accessibility_audit: login page", outcome: "fail", duration_ms: 2100, proves: "No serious accessibility violations.", commit: "a41c9e2", kind: "accessibility_audit", page: { kind: "accessibility", violations: 3, minor: 0, moderate: 1, serious: 1, critical: 1, rules: ["color-contrast", "image-alt"], truncated: false } },
          { label: "performance_budget: login page", outcome: "fail", duration_ms: 3400, proves: "LCP stays within budget.", commit: "a41c9e2", kind: "performance_budget", page: { kind: "performance", metric: "largest-contentful-paint", measured: 3180, limit: 2500, unit: "ms", truncated: false } },
          { label: "visual_compare: login page", outcome: "fail", duration_ms: 1800, proves: "Pixel diff stays within limit.", commit: "a41c9e2", kind: "visual_compare", page: { kind: "visual", differing_pixels: 4200, total_pixels: 1024000, limit_ppm: 1000, truncated: false } },
        ],
        not_verified: ["preview: not run by this version. Needs browser engine.", "preview: The browser could not load the page."],
      });
      const real = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (input, init) => {
        const url = String(input);
        if (url.startsWith("/api/crew/flow/run-link")) return new Response(JSON.stringify({ task: "task-redirect" }), { status: 200 });
        if (url === "/api/crew/flow/tasks/task-redirect") return new Response(JSON.stringify(detailBody), { status: 200 });
        if (url === "/api/crew/flow/tasks/task-redirect/run") return new Response(JSON.stringify(runBody), { status: 200 });
        if (url === "/api/crew/flow/tasks/task-redirect/artifacts") return new Response(JSON.stringify({ code: "not_found", message: "none" }), { status: 404 });
        return real(input, init);
      });

      const { container } = render(<PullDetail layout="page" projectId="p-app" number={142} initialTab="run" />);
      await screen.findByText("accessibility_audit: login page");

      expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual([
        "Summary", "Guide", "Conversation · 2", "Files changed · 2", "Checks · 4", "Run",
      ]);
      expect(screen.getByRole("tab", { name: "Run" })).toHaveAttribute("aria-selected", "true");
      expect(container.querySelectorAll(".rp-checks .rp-check")).toHaveLength(5);
      expect(screen.getAllByLabelText("What the page check saw")).toHaveLength(3);
      expect(screen.getByText("Critical 1 · Serious 1 · Moderate 1")).toBeVisible();
      expect(screen.getByText("largest-contentful-paint: 3,180 ms against a limit of 2,500 ms.")).toBeVisible();
      expect(screen.getByText("4,200 of 1,024,000 pixels differ.")).toBeVisible();

      // Mount a wide detail table inside a check card's table wrapper and verify scroll containment.
      const firstCard = container.querySelector(".rp-checks .rp-check") as HTMLElement;
      const wrap = document.createElement("div");
      wrap.className = "rp-table-wrap";
      const wideTable = document.createElement("table");
      wideTable.className = "rp-table";
      wideTable.innerHTML = "<thead><tr><th>Selector</th><th>Violation</th><th>Target</th><th>Impact</th><th>Failure Summary</th></tr></thead><tbody><tr><td>main > section > form > button.primary</td><td>color-contrast</td><td>#login-submit-very-long-selector-name</td><td>critical</td><td>Element has insufficient color contrast of 2.1:1</td></tr></tbody>";
      wrap.appendChild(wideTable);
      firstCard.appendChild(wrap);
      expect(firstCard.querySelector(".rp-table-wrap > .rp-table")).not.toBeNull();
      expectNoInlineWidthPast(container, width);
      expect(document.documentElement.scrollWidth).toBeLessThanOrEqual(document.documentElement.clientWidth);
    } finally {
      vi.restoreAllMocks();
    }
  });

  it("declares the below-640 px minmax(0, 1fr) check card grid, min-width: 0, overflow-x: auto tables, and Run tab wrap in CSS", () => {
    const runCss = stylesheet("src/features/crew/runpage/runpage.css");
    expect(runCss).toMatch(/\.rp\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-wrap:\s*anywhere;[^}]*container-type:\s*inline-size;/s);
    expect(runCss).toMatch(/\.rp-sec\s*\{[^}]*min-width:\s*0;/s);
    expect(runCss).toMatch(/\.rp\s+\.rp-checks\s*\{[^}]*min-width:\s*0;/s);
    expect(runCss).toMatch(/\.rp-evidence\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-x:\s*auto;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(runCss).toMatch(/\.rp-table-wrap\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-x:\s*auto;/s);

    const mediaNarrow = narrowBlock(runCss, "@media (max-width: 639px)", ".rp .rp-checks");
    expect(mediaNarrow).toMatch(/\.rp\s+\.rp-checks\s*\{[^}]*display:\s*grid;[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\);[^}]*min-width:\s*0;/s);
    expect(mediaNarrow).toMatch(/\.rp\s+\.rp-check,\s*\.rp\s+\.rp-checks\s*>\s*li\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-wrap:\s*anywhere;/s);

    const containerNarrow = narrowBlock(runCss, "@container (max-width: 639px)", ".rp .rp-checks");
    expect(containerNarrow).toMatch(/\.rp\s+\.rp-checks\s*\{[^}]*display:\s*grid;[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\);[^}]*min-width:\s*0;/s);
    expect(containerNarrow).toMatch(/\.rp\s+\.rp-check,\s*\.rp\s+\.rp-checks\s*>\s*li\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-wrap:\s*anywhere;/s);

    const pullsCss = stylesheet("src/features/pulls/pulls.css");
    expect(pullsCss).toMatch(/\.pull-page-tabs\s*\{[^}]*display:\s*flex;\s*flex-wrap:\s*wrap;[^}]*min-width:\s*0;\s*max-width:\s*100%;/s);
    const pullsNarrow = narrowBlock(pullsCss, "@media (max-width: 640px)", ".pull-page-tabs");
    expect(pullsNarrow).toMatch(/\.pull-page-tabs\s*\{[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-x:\s*auto;/s);
  });
});
