import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ToolItem } from "../../../product/timeline/types";
import { setViewportWidth } from "../../../test-support";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { TimelineThread } from "../timeline/timelineThread";
import { callRuns } from "../tools/toolCalls";
import { TrailRun } from "./ToolTrail";

const BASE = Date.parse("2026-11-08T10:00:00.000Z");
const at = (ms: number) => new Date(BASE + ms).toISOString();

const bash = (key: string, command: string, ms: number, extra: Partial<ToolItem> = {}): ToolItem => ({
  kind: "tool",
  key,
  callId: key,
  seq: 1,
  runId: "r1",
  ts: at(0),
  endedAt: at(ms),
  name: "Bash",
  args: JSON.stringify({ command }),
  output: "",
  result: "ok",
  done: true,
  exitCode: 0,
  outcome: "success",
  ...extra,
});

function Scope({ children }: { children: ReactNode }) {
  return (
    <TimelineThread value="t1">
      <OpenStateScope value="t1">{children}</OpenStateScope>
    </TimelineThread>
  );
}

function Trail({ items }: { items: ToolItem[] }) {
  return (
    <Scope>
      <section className="steps tc">
        {callRuns(items).map((run) => (
          <div className="tg" key={run.key}>
            <TrailRun run={run} live={false} />
          </div>
        ))}
      </section>
    </Scope>
  );
}

beforeEach(() => {
  forgetOpenState();
  setViewportWidth(390);
  vi.spyOn(window.history, "back").mockImplementation(() => undefined);
});

afterEach(() => {
  cleanup();
  setViewportWidth(1400);
  vi.restoreAllMocks();
});

describe("tc-phone-sheet: tool-call bottom sheet below 600 px", () => {
  it("opens a bottom sheet dialog from a tool-call row with grabber, sticky Copy and Close, and command/output block", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    const failed = bash("c1", "npm test -- --reporter=dot", 3900, {
      exitCode: 1,
      outcome: "failure",
      result: "1 failed | 47 passed",
    });
    render(<Trail items={[failed]} />);

    const row = screen.getByRole("button", { name: "npm test -- --reporter=dot Failed · exit code 1" });
    expect(row).toHaveAttribute("aria-haspopup", "dialog");
    expect(row).toHaveAttribute("aria-expanded", "false");

    await user.click(row);
    expect(row).toHaveAttribute("aria-expanded", "true");

    const sheet = await screen.findByRole("dialog", { name: "npm test -- --reporter=dot" });
    expect(sheet).toHaveAttribute("aria-modal", "true");
    expect(sheet).toHaveClass("pulls-sheet");
    expect(sheet.querySelector(".pulls-grab")).not.toBeNull();
    expect(sheet.querySelector(".pulls-sheet-top[data-sheet-handle]")).not.toBeNull();

    // Sticky header holds title, Failed status, Copy and Close.
    const head = sheet.querySelector<HTMLElement>(".tc-sheet-head")!;
    expect(head.querySelector("b")).toHaveTextContent("npm test -- --reporter=dot");
    expect(head.querySelector('.native-status-pill[data-tone="failed"]')).toHaveTextContent("Failed · exit code 1");
    const copyButton = within(head).getByRole("button", { name: "Copy" });
    const closeButton = within(head).getByRole("button", { name: "Close" });
    expect(copyButton).toBeInTheDocument();
    expect(closeButton).toBeInTheDocument();

    // Focus moves into the sheet when opened.
    expect(sheet.contains(document.activeElement)).toBe(true);

    // Command/output block lives in the sheet body, not inline under the trail row.
    expect(row.closest(".tcw")?.querySelector(".cb")).toBeNull();
    const body = sheet.querySelector<HTMLElement>(".tc-sheet-body")!;
    expect(within(body).getByText("1 failed | 47 passed")).toBeInTheDocument();
    expect(within(body).getByText("exit 1")).toBeInTheDocument();

    // Header Copy copies output.
    await user.click(copyButton);
    expect(writeText).toHaveBeenCalledWith("1 failed | 47 passed");
    expect(await within(head).findByRole("status")).toHaveTextContent("Copied");

    // Close button dismisses sheet and returns focus to the row.
    await user.click(closeButton);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(row).toHaveFocus());
    await waitFor(() => expect(row).toHaveAttribute("aria-expanded", "false"));
  });

  it("expands a group inline on phone and opens a child command row in the bottom sheet", async () => {
    const user = userEvent.setup();
    render(
      <Trail
        items={[
          bash("c1", "git status --short", 100, { result: " M auth/redirect.ts" }),
          bash("c2", "npm test", 3900, { exitCode: 1, outcome: "failure", result: "AssertionError" }),
        ]}
      />,
    );

    const group = screen.getByRole("button", { name: "Ran 2 commands · 1 failed 4.0s" });
    expect(group.getAttribute("aria-label")).not.toMatch(/,\s*failed$/i);
    await user.click(group);
    expect(group).toHaveAttribute("aria-expanded", "true");
    expect(screen.queryByRole("dialog")).toBeNull();

    const child = screen.getByRole("button", { name: "npm test Failed · exit code 1" });
    await user.click(child);
    const sheet = await screen.findByRole("dialog", { name: "npm test" });
    expect(within(sheet).getByText("AssertionError")).toBeInTheDocument();
  });

  it("closes on Escape and backdrop click, traps Tab inside the dialog, and returns focus to the row", async () => {
    const user = userEvent.setup();
    render(<Trail items={[bash("c1", "echo hi", 100, { result: "hi" })]} />);
    const row = screen.getByRole("button", { name: "echo hi 0.1s" });

    // Escape closes and returns focus.
    await user.click(row);
    const sheet = await screen.findByRole("dialog", { name: "echo hi" });

    // Tab wraps within the sheet controls.
    const buttons = within(sheet).getAllByRole("button");
    const first = buttons[0]!;
    const last = buttons[buttons.length - 1]!;
    last.focus();
    await user.keyboard("{Tab}");
    expect(first).toHaveFocus();
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(last).toHaveFocus();

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(row).toHaveFocus());
    await waitFor(() => expect(row).toHaveAttribute("aria-expanded", "false"));

    // Backdrop scrim click closes and returns focus.
    await user.click(row);
    await screen.findByRole("dialog", { name: "echo hi" });
    const scrim = document.querySelector<HTMLElement>(".pulls-scrim")!;
    fireEvent.mouseDown(scrim);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(row).toHaveAttribute("aria-expanded", "false"));
  });

  it("closes the bottom sheet when widening past 600 px", async () => {
    const user = userEvent.setup();
    const view = render(<Trail items={[bash("c1", "echo hi", 100, { result: "hi" })]} />);
    const row = screen.getByRole("button", { name: "echo hi 0.1s" });
    await user.click(row);
    await screen.findByRole("dialog", { name: "echo hi" });

    setViewportWidth(800);
    view.rerender(<Trail items={[bash("c1", "echo hi", 100, { result: "hi" })]} />);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("pins 36x4 grabber, 80vh max-height, and contained horizontal scroll in the stylesheets", () => {
    const toolcallsCss = readFileSync(resolve(process.cwd(), "src/styles/toolcalls.css"), "utf8");
    const pullsCss = readFileSync(resolve(process.cwd(), "src/features/pulls/pullsToolbar.css"), "utf8");
    expect(pullsCss).toMatch(/\.pulls-grab\s*\{[^}]*width:\s*36px;[^}]*height:\s*4px;/);
    expect(toolcallsCss).toMatch(/\.pulls-sheet:has\(\.tc-sheet-body\)\s*\{[^}]*max-height:\s*80vh;/);
    expect(toolcallsCss).toMatch(/\.tc-sheet-body\s*\{[^}]*overflow-x:\s*hidden;/);
    expect(toolcallsCss).toMatch(/\.tc-sheet-body\s+\.co\s*\{[^}]*max-width:\s*100%;[^}]*overflow-x:\s*auto;/);
  });

  it("announces the exact multi-failure count once on a command group without a trailing duplicate failed suffix (UX-193)", () => {
    render(
      <Trail
        items={[
          bash("c1", "git status --short", 100, { result: "ok" }),
          bash("c2", "npm test", 1900, { exitCode: 1, outcome: "failure", result: "AssertionError" }),
          bash("c3", "npm run lint", 2000, { exitCode: 1, outcome: "failure", result: "lint error" }),
        ]}
      />,
    );
    const group = screen.getByRole("button", { name: "Ran 3 commands · 2 failed 4.0s" });
    expect(group.getAttribute("aria-label")).not.toMatch(/,\s*failed$/i);
  });

  it("UX-525: first Escape closes only Full log and restores Open full log inside the phone sheet; second Escape closes the sheet", async () => {
    const user = userEvent.setup();
    const longOutput = Array.from({ length: 40 }, (_, i) => `line ${i + 1}: pytest passed`).join("\n");
    render(<Trail items={[bash("c-long", "pytest -q", 1200, { result: longOutput })]} />);

    const row = screen.getByRole("button", { name: "pytest -q 1.2s" });
    await user.click(row);
    const sheet = await screen.findByRole("dialog", { name: "pytest -q" });
    const fullLogButton = within(sheet).getByRole("button", { name: /Open full log/ });

    // Open Full log via pointer click.
    await user.click(fullLogButton);
    const fullLogDialog = await screen.findByRole("dialog", { name: "Full log" });
    expect(fullLogDialog).toHaveAttribute("open");

    // First Escape: browser fires keydown Escape then dialog cancel; sheet MUST remain open.
    fireEvent.keyDown(fullLogDialog, { key: "Escape" });
    expect(screen.getByRole("dialog", { name: "pytest -q" })).not.toHaveAttribute("data-closing");
    fireEvent(fullLogDialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Full log" })).toBeNull());
    expect(screen.getByRole("dialog", { name: "pytest -q" })).toBeVisible();
    await waitFor(() => expect(fullLogButton).toHaveFocus());

    // Second Escape: closes the phone sheet and restores focus to the command row.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "pytest -q" })).toBeNull());
    await waitFor(() => expect(row).toHaveFocus());
  });
});
