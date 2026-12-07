import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { Project } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { BackgroundCreate } from "./autopilot/approvals/BackgroundCreate";
import { CrewDiskFloor } from "./autopilot/approvals/CrewDiskFloor";
import { CrewPanelTab } from "./autopilot/approvals/CrewPanelTab";
import { useCrewPanelFocus } from "./autopilot/approvals/crewPanelFocus";
import { DeviceNotifications } from "./notify/DeviceNotifications";

/**
 * The Crew narrow frames whose layout is decided by CSS at 320, 520 and 640
 * px: kc4-low-disk-floor-narrow, background-create-daily-*-narrow,
 * watch-setup-narrow and kc10-notify-settings-denied-narrow. jsdom lays
 * nothing out, so the real screen proves the content and controls at each
 * width, and the stylesheet source proves the rule that stacks it.
 */
let mock: MockApi;

const DENIED =
  "Notifications are blocked by your computer. Allow them in System Settings › Notifications (Windows: Settings › System › Notifications). Needs you and the board still update.";
const RANGE = {
  turns: "Use 1 to 1000 turns",
  minutes: "Use 1 to 1440 minutes",
  dailyRuns: "Use 1 to 1000 runs a day",
  dailyTurns: "Use 1 to 10000 turns a day",
};
const noop = () => undefined;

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

/** The browser's Notification global: only the static permission the denied frame reads. */
class ComputerNotification {
  static permission: NotificationPermission = "denied";
}

beforeEach(() => {
  mock = installMockFetch();
  // The background dialog and the settings row read the same service the real pages do; direct renders still get their data.
  mock.reset("crew-background-empty");
  useConnection.setState({ remote: false });
  useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project], loading: false, error: null } });
  useUi.setState({ crewNotifications: true, threadNotifications: true });
  useCrewPanelFocus.getState().clear();
  ComputerNotification.permission = "denied";
  vi.stubGlobal("Notification", ComputerNotification);
  window.location.hash = "";
});

describe("kc4-low-disk-floor-narrow", () => {
  it.each([320, 520, 640])("keeps the field, unit and Save reachable at %i px", async (width) => {
    setViewportWidth(width);
    const { container } = render(<div className="settings-page"><CrewDiskFloor /></div>);
    const field = await screen.findByRole("textbox", { name: "Free disk space Crew needs" });
    await waitFor(() => expect(field).toHaveValue("5"));

    expect(field).toHaveAttribute("placeholder", "Enter GB");
    expect(field).toHaveAttribute("inputmode", "numeric");
    expect(screen.getByText("GB")).toBeVisible();
    expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
    const user = userEvent.setup();
    await user.clear(field);
    await user.type(field, "8");
    expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
    expect(screen.queryByRole("alert")).toBeNull();
    expectNoInlineWidthPast(container, width);
  });

  it("declares the 640 px left-aligned control and the settings row that drops it under the text", () => {
    const css = stylesheet("src/features/crew/autopilot/approvals/crewDiskFloor.css");
    const narrow = narrowBlock(css, "@media (max-width: 640px)", ".crew-floor-control");
    expect(narrow).toMatch(/\.crew-floor-control\s*\{[^}]*justify-content: flex-start;/);
    // The 64 px field stays a set size rather than growing the row.
    expect(css).toMatch(/\.crew-floor-field\s*\{[^}]*width: 64px;/s);
    // The settings row wraps its control under the label when it cannot keep the label's 180 px; that is how the
    // 640 px frame drops the control under the text before the 640 px rule moves it to the left edge.
    const settings = stylesheet("src/features/settings/settingsDesign.css");
    expect(settings).toMatch(/\.settings-page \.setting-line:not\(\.setting-line-stacked\)\s*\{[^}]*flex-wrap: wrap;/s);
    expect(settings).toMatch(/\.settings-page \.setting-line:not\(\.setting-line-stacked\) > \.setting-line-control\s*\{[^}]*max-width: 100%;/s);
  });
});

describe("background-create-daily-*-narrow", () => {
  it.each([320, 520, 640])("keeps the daily budget controls and Create reachable at %i px", async (width) => {
    setViewportWidth(width);
    render(<BackgroundCreate project="p-app" onClose={noop} onCreated={noop} />);
    const dialog = await screen.findByRole("dialog", { name: /New background crew/ });

    expect(dialog).toHaveClass("ap-bg-new");
    for (const label of ["Name", "Turns", "Minutes", "Runs a day", "Turns a day"]) {
      expect(within(dialog).getByLabelText(label)).toBeVisible();
    }
    expect(within(dialog).getByRole("button", { name: "Create background crew" })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeEnabled();
    expect(within(dialog).getByText(/Daily budget for each engine/)).toBeVisible();
    expectNoInlineWidthPast(document.body, width);
  });

  it("draws the daily max and min in the 520 px window without a range error", async () => {
    setViewportWidth(520);
    const user = userEvent.setup();
    render(<BackgroundCreate project="p-app" onClose={noop} onCreated={noop} />);
    const dialog = await screen.findByRole("dialog", { name: /New background crew/ });

    const turns = within(dialog).getByLabelText("Turns");
    const minutes = within(dialog).getByLabelText("Minutes");
    const runs = within(dialog).getByLabelText("Runs a day");
    const dailyTurns = within(dialog).getByLabelText("Turns a day");
    expect(turns).toHaveAttribute("min", "1");
    expect(minutes).toHaveAttribute("min", "1");
    expect(runs).toHaveAttribute("min", "1");
    expect(dailyTurns).toHaveAttribute("min", "1");
    expect(turns).toHaveAttribute("max", "1000");
    expect(minutes).toHaveAttribute("max", "1440");
    expect(runs).toHaveAttribute("max", "1000");
    expect(dailyTurns).toHaveAttribute("max", "10000");

    await user.clear(turns); await user.type(turns, "1000");
    await user.clear(minutes); await user.type(minutes, "1440");
    await user.clear(runs); await user.type(runs, "1000");
    await user.clear(dailyTurns); await user.type(dailyTurns, "10000");
    expect(within(dialog).queryByRole("alert")).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Create background crew" })).toBeEnabled();
  });

  it("says every refused daily value under its field at 520 px and creates nothing", async () => {
    setViewportWidth(520);
    const user = userEvent.setup();
    render(<BackgroundCreate project="p-app" onClose={noop} onCreated={noop} />);
    const dialog = await screen.findByRole("dialog", { name: /New background crew/ });

    const turns = within(dialog).getByLabelText("Turns");
    const minutes = within(dialog).getByLabelText("Minutes");
    const runs = within(dialog).getByLabelText("Runs a day");
    const dailyTurns = within(dialog).getByLabelText("Turns a day");
    await user.clear(turns);
    await user.type(turns, "0");
    await user.clear(minutes);
    await user.type(minutes, "1441");
    await user.clear(runs);
    await user.type(runs, "1001");
    await user.clear(dailyTurns);
    await user.type(dailyTurns, "0");

    const alerts = within(dialog).getAllByRole("alert").map((one) => one.textContent);
    expect(alerts).toEqual([RANGE.turns, RANGE.minutes, RANGE.dailyRuns, RANGE.dailyTurns]);
    // Each sentence belongs to its field, not only to the dialog.
    for (const [field, id] of [[turns, "bg-turns"], [minutes, "bg-minutes"], [runs, "bg-daily-runs"], [dailyTurns, "bg-daily-turns"]] as const) {
      expect(field).toHaveAttribute("aria-invalid", "true");
      expect(field).toHaveAttribute("aria-describedby", `${id}-error`);
    }
    const create = within(dialog).getByRole("button", { name: "Create background crew" });
    expect(create).toBeDisabled();
    await user.click(create);
    const writes = vi.mocked(fetch).mock.calls.filter(([, init]) => (init?.method ?? "GET") !== "GET");
    expect(writes).toHaveLength(0);
  });

  it("uses a fluid dialog width and a wrapped segmented control, so a two-up pair can shrink", () => {
    const css = stylesheet("src/features/crew/autopilot/approvals/autopilot.css");
    expect(css).toMatch(/\.dialog\.ap-bg-new\s*\{[^}]*width: min\(600px, calc\(100vw - 32px\)\);/s);
    expect(css).toMatch(/\.ap-bg-new \.segmented\s*\{[^}]*flex-wrap: wrap;[^}]*max-width: 100%;/s);
    expect(css).toMatch(/\.ap-pair\s*\{[^}]*grid-template-columns: repeat\(2, minmax\(0, 1fr\)\);/s);
  });
});

describe("watch-setup-narrow", () => {
  it.each([320, 520, 640])("keeps the watch's command, schedule and failing choice at %i px", async (width) => {
    setViewportWidth(width);
    const user = userEvent.setup();
    render(<BackgroundCreate project="p-app" onClose={noop} onCreated={noop} />);
    const dialog = await screen.findByRole("dialog", { name: /New background crew/ });

    await user.click(within(dialog).getByRole("radio", { name: "Watch" }));
    expect(within(dialog).getByLabelText("Name")).toHaveValue("Fix failing CI");
    expect(within(dialog).getByLabelText("Command")).toBeVisible();
    expect(within(dialog).getByLabelText("Every N hours")).toHaveValue(24);
    expect(within(dialog).getByRole("radio", { name: "Raise Needs you" })).toHaveAttribute("aria-checked", "true");
    expect(within(dialog).getByText("No model call, no model budget")).toBeVisible();
    expect(within(dialog).queryByLabelText("Turns")).toBeNull();

    await user.type(within(dialog).getByLabelText("Command"), "npm test web/nav/redirect");
    const hours = within(dialog).getByLabelText("Every N hours");
    await user.clear(hours);
    await user.type(hours, "1");
    expect(within(dialog).getByRole("button", { name: "Create background crew" })).toBeEnabled();

    await user.click(within(dialog).getByRole("radio", { name: "Start the crew template" }));
    for (const label of ["Turns", "Minutes", "Runs a day", "Turns a day"]) {
      expect(within(dialog).getByLabelText(label)).toBeVisible();
    }
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeEnabled();
    expect(within(dialog).getByRole("button", { name: "Create background crew" })).toBeEnabled();
    expectNoInlineWidthPast(document.body, width);
  });

  it("reuses the watch frame's wrapped controls rule at a narrow width", () => {
    const css = stylesheet("src/features/crew/autopilot/approvals/autopilot.css");
    expect(css).toMatch(/\.dialog\.ap-bg-new\s*\{[^}]*width: min\(600px, calc\(100vw - 32px\)\);/s);
    expect(css).toMatch(/\.ap-bg-new \.segmented\s*\{[^}]*flex-wrap: wrap;[^}]*max-width: 100%;/s);
    expect(css).toMatch(/\.ap-bg-new \.field > label\s*\{[^}]*display: flex;[^}]*gap: 6px;/s);
  });
});

describe("kc10-notify-settings-denied-narrow", () => {
  it.each([320, 520, 640])("keeps the denied line and the on switch reachable at %i px", async (width) => {
    setViewportWidth(width);
    const { container } = render(<DeviceNotifications />);
    const row = container.querySelector(".dn-row");
    expect(row).toHaveAccessibleName("Device notifications");

    const toggle = screen.getByRole("switch", { name: "Device notifications" });
    expect(toggle).toHaveClass("ap-switch");
    expect(toggle).toHaveAttribute("aria-checked", "true");
    expect(toggle).toHaveTextContent("On");
    const status = await screen.findByRole("status");
    expect(status).toHaveClass("dn-status");
    expect(status).toHaveTextContent(DENIED);
    expect(screen.queryByRole("button", { name: "Open General" })).toBeNull();
    expectNoInlineWidthPast(container, width);
  });

  it("declares the 640 px one-column rule that drops the switch under the text", () => {
    const css = stylesheet("src/features/crew/autopilot/approvals/autopilot.css");
    const narrow = narrowBlock(css, "@media (max-width: 640px)", ".dn-row");
    expect(narrow).toMatch(/\.dn-row\s*\{\s*grid-template-columns: minmax\(0, 1fr\);/);
    expect(narrow).toMatch(/\.dn-row \.ap-switch\s*\{[^}]*justify-self: start;[^}]*white-space: nowrap;/);
    expect(narrow).toMatch(/\.dn-status \.btn\s*\{\s*margin-left: 0;/);
    // The denied sentence wraps inside its own box rather than widening the row.
    expect(css).toMatch(/\.dn-status > span\s*\{[^}]*overflow-wrap: anywhere;/s);
  });
});

describe("background-narrow-panel", () => {
  it.each([320, 520, 640])("keeps background cards stacked single-column with daily budget status at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-background-daily-budget");
    const { container } = render(<CrewPanelTab />);
    const list = await screen.findByRole("list", { name: "Background crews" });
    expect(list).toHaveClass("ap-cards");
    expect(within(list).getByText("Daily budget reached")).toHaveClass("ap-chip-dim");
    expect(within(list).getByText(/Next window/)).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expectNoInlineWidthPast(container, width);
  });

  it("declares wrapped card headers and single-column background grids at 640 px and below", () => {
    const css = stylesheet("src/features/crew/autopilot/approvals/autopilot.css");
    expect(css).toMatch(/\.ap-card-top\s*\{[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;/s);
    const narrow = narrowBlock(css, "@media (max-width: 640px)", ".ap-bg-row");
    expect(narrow).toContain(".ap-bg-row");
    expect(narrow).toContain(".ap-bg-crews");
    expect(narrow).toContain(".ap-trig");
    expect(narrow).toContain(".ap-pair");
    expect(narrow).toContain(".ap-bg > .ap-head");
    expect(narrow).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)/);
  });
});

describe("mergequeue-narrow-panel", () => {
  it.each([320, 520, 640])("keeps merge-queue cards single-column with status and tier at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-review-queue");
    useCrewPanelFocus.getState().ask("merge-queue");
    const { container } = render(<CrewPanelTab />);
    const queue = await screen.findByRole("region", { name: "Merge queue" });
    expect(queue).toHaveClass("crew-mq-compact");
    const list = within(queue).getByRole("list", { name: "Merge queue" });
    expect(list).toHaveClass("crew-mq-cards");
    expect(within(list).getAllByRole("listitem")).toHaveLength(3);
    expect(within(list).getByText("Re-checking combined")).toBeVisible();
    expect(screen.queryByRole("region", { name: "How the queue works" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Merging is code" })).toBeNull();
    expectNoInlineWidthPast(container, width);
  });

  it("declares wrapping and zero-min-width compact card rules in review.css and segmented button rules in autopilot.css", () => {
    const reviewCss = stylesheet("src/features/crew/autopilot/review/review.css");
    expect(reviewCss).toMatch(/\.crew-mq-card\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere;/s);
    expect(reviewCss).toMatch(/\.crew-mq-card \.crew-panel-line\s*\{[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;/s);
    const autopilotCss = stylesheet("src/features/crew/autopilot/approvals/autopilot.css");
    expect(autopilotCss).toMatch(/\.ap-crew-tab \.cx-segx button\s*\{/s);
    expect(autopilotCss).toMatch(/\.ap-crew-tab \.cx-segx button\.cx-on\s*\{/s);
  });
});

describe("dash-narrow-panel", () => {
  it.each([320, 520, 640])("keeps dashboard compact tiles single-column at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew");
    useCrewPanelFocus.getState().ask("dashboard");
    const { container } = render(<CrewPanelTab />);
    const dash = await screen.findByRole("region", { name: "Crew dashboard" });
    expect(dash).toHaveAttribute("data-compact", "");
    await waitFor(() => expect(screen.getByRole("button", { name: /Project:/ })).toBeVisible());
    expect(screen.getByRole("radiogroup", { name: "Period" })).toBeVisible();
    expectNoInlineWidthPast(container, width);
  });

  it("declares single-column compact dashboard rules and wrapped panel segmented tabs", () => {
    const dashCss = stylesheet("src/features/crew/dashboard/dashboard.css");
    expect(dashCss).toMatch(/\.cx-dash\[data-compact\]\s*\{[^}]*min-width:\s*0;[^}]*padding:\s*10px 10px 12px;/s);
    expect(dashCss).toMatch(/\.cx-dash\[data-compact\]\s+\.cx-t10pm\s*\{[^}]*position:\s*static/s);
    expect(dashCss).toMatch(/\.cx-dash\[data-compact\]\s+\.cx-t10sel\s*\{[^}]*max-width:\s*100%;[^}]*min-width:\s*0;[^}]*overflow:\s*hidden/s);
    expect(dashCss).toMatch(/\.cx-dash\[data-compact\]\s+\.cx-t10g,\s*\.cx-dash\[data-compact\]\s+\.cx-t10g\.cx-t10two\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)\s*;?/s);
    expect(dashCss).toMatch(/\.cx-dash\[data-compact\]\s+\.cx-t10c\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere/s);
    expect(dashCss).toMatch(/\.cx-dash\[data-compact\]\s+\.cx-t10pop\s*\{[^}]*left:\s*0;[^}]*right:\s*0;[^}]*max-width:\s*100%;[^}]*min-width:\s*0/s);
    const frameCss = stylesheet("src/features/crew/shared/frame.css");
    expect(frameCss).toMatch(/\.cx-frame:has\(\.cx-dash\[data-compact\]\)\s*\{[^}]*overflow:\s*visible;/s);
    const autopilotCss = stylesheet("src/features/crew/autopilot/approvals/autopilot.css");
    expect(autopilotCss).toMatch(/\.ap-crew-tab\s+\.cx-segx\s*\{[^}]*flex-wrap:\s*wrap/s);
    expect(autopilotCss).toMatch(/\.ap-crew-tab\s*>\s*\[role="tabpanel"\]\s*\{[^}]*min-width:\s*0/s);
    expect(autopilotCss).toMatch(/\.ap-crew-tab\s+\.cx-stage\s*\{[^}]*padding-bottom:\s*0;/s);
  });
});

describe("capacity-narrow-panel", () => {
  it.each([320, 520, 640])("keeps capacity status card and High waiting list stacked single-column at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-capacity-over");
    useCrewPanelFocus.getState().ask("capacity");
    const { container } = render(<CrewPanelTab />);
    const panel = await screen.findByRole("region", { name: "Review capacity" });
    expect(await within(panel).findByText("New low-priority starts are paused")).toBeVisible();
    expect(within(panel).getByRole("link", { name: "Limit settings" })).toBeVisible();
    expect(within(panel).getByRole("link", { name: "Open in Crew" })).toBeVisible();
    expectNoInlineWidthPast(container, width);
  });

  it("declares single-column compact capacity panel rules in capacity-live.css", () => {
    const capCss = stylesheet("src/features/crew/capacity/live/capacity-live.css");
    expect(capCss).toMatch(/\.cx-cap-panel,\s*\.cx-cov-panel\s*\{[^}]*flex-direction:\s*column;[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere/s);
    expect(capCss).toMatch(/\.cx-cap-cards\s*\{[^}]*flex-direction:\s*column;[^}]*list-style:\s*none/s);
    expect(capCss).toMatch(/\.cx-cap-card\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere/s);
    expect(capCss).toMatch(/\.cx-cap-card-meta\s*\{[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0/s);
  });
});

describe("capacity-coverage-narrow-panel", () => {
  it.each([320, 520, 640])("keeps coverage summary and area cards stacked single-column at %i px", async (width) => {
    setViewportWidth(width);
    mock.reset("crew-capacity");
    useCrewPanelFocus.getState().ask("coverage");
    const { container } = render(<CrewPanelTab />);
    const panel = await screen.findByRole("region", { name: "Review coverage" });
    expect(await within(panel).findByText("3,660 agent or unconfirmed lines · 62% not read")).toBeVisible();
    expect(within(panel).getByRole("list", { name: "Coverage by area" })).toBeVisible();
    expect(within(panel).getByRole("link", { name: "Open in Crew" })).toBeVisible();
    expectNoInlineWidthPast(container, width);
  });
});
