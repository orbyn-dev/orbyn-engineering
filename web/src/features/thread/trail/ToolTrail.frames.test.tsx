// The tool-call frames of the Engineer designs (tc-*): each test draws the stage's trail with the real rows and blocks and reads
// the words the app shows. Where the app's words differ from the stage's, the app's are asserted. Layout (row heights, the
// fade, scrolling, the ring) needs a real browser and is not asserted here.
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import type { PlanItem, ToolItem } from "../../../product/timeline/types";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { TimelineThread } from "../timelineThread";
import { callRuns } from "../toolCalls";
import { PlanRow } from "./PlanRow";
import { TrailRun } from "./ToolTrail";

const BASE = Date.parse("2026-11-08T10:00:00.000Z");
const at = (ms: number) => new Date(BASE + ms).toISOString();
let serial = 0;

/** A finished call that took `ms`, answered with a success outcome. */
const call = (name: string, args: unknown, ms: number, extra: Partial<ToolItem> = {}): ToolItem => {
  serial += 1;
  return {
    kind: "tool",
    key: `tool:${name}:${serial}`,
    callId: `c${serial}`,
    seq: serial,
    runId: "r",
    ts: at(0),
    endedAt: at(ms),
    name,
    args: JSON.stringify(args),
    output: "",
    result: "ok",
    done: true,
    exitCode: null,
    outcome: "success",
    ...extra,
  };
};
const bash = (command: string, ms: number, result = "", extra: Partial<ToolItem> = {}) => call("Bash", { command }, ms, { exitCode: 0, result, ...extra });
/** A call the engine has started and not answered. */
const pending = (name: string, args: unknown, extra: Partial<ToolItem> = {}) =>
  call(name, args, 0, { result: null, done: false, endedAt: undefined, outcome: undefined, ...extra });

/** Freezes the clock so a running call's duration is exact; only Date is faked. */
const freeze = (ms: number) => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(BASE + ms));
};

function Scope({ children }: { children: ReactNode }) {
  return (
    <TimelineThread value="t1">
      <OpenStateScope value="t1">{children}</OpenStateScope>
    </TimelineThread>
  );
}

/** The calls as rows by kind, without the five-call split of a work group. */
function Trail({ items, live = false, children }: { items: ToolItem[]; live?: boolean; children?: ReactNode }) {
  return (
    <Scope>
      <section className="steps tc">
        {callRuns(items).map((run) => (
          <div className="tg" key={run.key}>
            <TrailRun run={run} live={live} />
          </div>
        ))}
      </section>
      {children}
    </Scope>
  );
}

const rows = () => [...document.querySelectorAll<HTMLButtonElement>("button.tcr")];
/** Rows on the page now: a closed group keeps its calls mounted but hidden. */
const visible = () => rows().filter((row) => !row.closest("[hidden]"));
const names = (list: HTMLElement[] = visible()) => list.map((row) => row.getAttribute("aria-label"));
const blockOf = (row: HTMLElement) => row.closest<HTMLElement>(".tcw")!.querySelector<HTMLElement>(".cb")!;
const clipboard = () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  return writeText;
};

const lines = (n: number) =>
  Array.from({ length: n }, (_, i) => `${String(i + 1).padStart(3, "0")}  ✓ e2e/case-${String(i + 1).padStart(2, "0")}.spec.ts ${40 + ((i + 1) * 7) % 90}ms`).join("\n");
const hits = (n: number) => Array.from({ length: n }, (_, i) => `docs/n${i + 1}.md:${i + 1}:mentions AGENTS.md`).join("\n");

const GIT = "git status --short";
const RG = 'rg -n "next" auth/redirect.ts auth/session.ts';
const NPM = "npm test -- --reporter=dot";
const E2E = "npm run test:e2e";
const commands = () => [
  bash(GIT, 100, " M auth/redirect.ts\n M auth/redirect.test.ts\n?? auth/next.ts"),
  bash(RG, 200, "auth/redirect.ts:14:  const next"),
  bash(NPM, 3900, "47 passed"),
];
const reads = () => ["auth/a.ts", "auth/b.ts", "auth/c.ts", "auth/d.ts"].map((file_path) => call("Read", { file_path }, 100));
const edits = (ms: number) => [
  call("Edit", { file_path: "auth/redirect.ts", old_string: 'return "/home"', new_string: 'const next = req.query.next\nreturn inside(next) ? next : "/"' }, ms),
  call("Edit", { file_path: "auth/redirect.test.ts", old_string: "expect(a)\nexpect(b)", new_string: "expect(c)\nexpect(d)" }, ms),
];
const agents = () => call("Grep", { pattern: "AGENTS.md" }, 300, { result: hits(18) });

/** The thread's one run was interrupted. */
const cancelRun = () =>
  useThreadLogs.setState((state) => ({
    logs: { ...state.logs, t1: { ...emptyLog, runs: { r: { startedAt: at(0), endedAt: at(9000), outcome: "cancelled" } } } },
  }));

beforeEach(() => {
  forgetOpenState();
  useThreadLogs.setState({ logs: {} });
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("the tool-call frames", () => {
  it("tc-collapsed: every group is one collapsed row: kind icon, plain summary, duration and a chevron", () => {
    render(<Trail items={[...commands(), ...reads(), ...edits(50), agents()]} />);
    expect(names()).toEqual([
      "Ran 3 commands 4.2s",
      "Read 4 files 0.4s",
      "Edited 2 files · +4 −3 0.1s",
      "Searched for “AGENTS.md” · 18 results 0.3s",
    ]);
    for (const row of visible()) {
      expect(row).toHaveAttribute("aria-expanded", "false");
      expect(row.querySelector(".tic svg")).not.toBeNull();
      expect(row.querySelector(".tcv svg")).not.toBeNull();
      expect(row).not.toHaveClass("s-fail");
    }
    expect(visible()[2]!.querySelector(".tln")).toHaveTextContent("· +4 −3");
    expect(visible()[0]!.querySelector(".du")).toHaveTextContent(/^4\.2s$/);
  });

  it("tc-rows: every kind of call is one row with its own words: command, read, edit, create, search, list, fetch, MCP, subagent, plan, image", () => {
    const plan: PlanItem = {
      kind: "plan",
      key: "plan:rows",
      seq: 1,
      ts: at(0),
      runId: null,
      steps: [
        { text: "Read the auth code", status: "completed" },
        { text: "Change the redirect to use next", status: "completed" },
        { text: "Update the two tests", status: "in_progress" },
        { text: "Run the full suite", status: "pending" },
        { text: "Open a pull request", status: "pending" },
      ],
    };
    const created = Array.from({ length: 24 }, (_, i) => `line ${i + 1}`).join("\n");
    const folder = Array.from({ length: 12 }, (_, i) => `entry${i + 1}.ts`).join("\n");
    const url = "https://cheatsheetseries.owasp.org/cheatsheets/Unvalidated_Redirects_and_Forwards_Cheat_Sheet.html";
    render(
      <Trail
        items={[
          ...commands(),
          call("Read", { file_path: "auth/redirect.ts", offset: 12, limit: 18 }, 100, { result: "    12→a" }),
          call("Edit", { file_path: "auth/redirect.ts", old_string: 'return "/home"', new_string: "const next = 1\nreturn next" }, 100),
          call("Write", { file_path: "auth/next.ts", content: created }, 100, { result: "File created successfully at: auth/next.ts" }),
          agents(),
          call("LS", { path: "auth/" }, 100, { result: folder }),
          call("WebFetch", { url }, 1100, { result: "page" }),
          call("mcp__orbyn-memory__find", { query: "login redirect", scope: "project", limit: 5 }, 400, { result: "2 entries" }),
          call("Task", { subagent_type: "Explore", description: "Find every place that reads the next parameter" }, 41_000, { result: "4 files" }),
          call("image_view", { file_path: "e2e/screens/login-error.png" }, 100),
        ]}
      >
        <PlanRow item={plan} live={false} />
      </Trail>,
    );
    const trail = document.querySelector<HTMLElement>("section.steps.tc")!;
    expect(names(visible().filter((row) => trail.contains(row)))).toEqual([
      "Ran 3 commands 4.2s",
      "Read auth/redirect.ts · lines 12–29 0.1s",
      "Edited auth/redirect.ts +2 −1 0.1s",
      "Created auth/next.ts +24 0.1s",
      "Searched for “AGENTS.md” · 18 results 0.3s",
      "Listed auth/ · 12 entries 0.1s",
      "Fetched cheatsheetseries.owasp.org 1.1s",
      "orbyn-memory find · “login redirect” 0.4s",
      "Subagent Explore 41s",
      "Viewed login-error.png 0.1s",
    ]);
    const planRow = screen.getByRole("region", { name: "Plan" }).querySelector("button.tcr")!;
    expect(planRow.querySelector(".tla")).toHaveTextContent("Updated plan");
    expect(planRow.querySelector(".tln")).toHaveTextContent("· 2 of 5 done");
    expect(visible()).toHaveLength(11);
    for (const row of visible()) expect(row.querySelector(".tcv svg")).not.toBeNull();
  });

  it("tc-group-open: an opened group lists its calls as single rows under it, the chevron turns down, and the next group moves down", async () => {
    render(<Trail items={[...commands(), ...reads(), ...edits(50), agents()]} />);
    await userEvent.click(visible()[0]!);
    expect(visible()[0]).toHaveAttribute("aria-expanded", "true");
    expect(names()).toEqual([
      "Ran 3 commands 4.2s",
      "git status --short 0.1s",
      'rg -n "next" auth/redirect.ts auth/session.ts 0.2s',
      "npm test -- --reporter=dot 3.9s",
      "Read 4 files 0.4s",
      "Edited 2 files · +4 −3 0.1s",
      "Searched for “AGENTS.md” · 18 results 0.3s",
    ]);
    const children = visible().slice(1, 4);
    for (const child of children) {
      expect(child.closest(".tk")).not.toBeNull();
      expect(child).toHaveAttribute("aria-expanded", "false");
      expect(child.querySelector(".tcv svg")).not.toBeNull();
    }
    expect(visible()[4]).toHaveAttribute("aria-expanded", "false");
  });

  it("tc-command-open: an opened command is one block: the command with Copy command, its output, a footer with exit code, duration and folder, and Raw result", async () => {
    useWorkspace.setState({ threads: { t1: { cwd: "~/orbyn-engineering" } as unknown as Thread } });
    render(<Trail items={commands()} />);
    await userEvent.click(visible()[0]!);
    const child = screen.getByRole("button", { name: "git status --short 0.1s" });
    await userEvent.click(child);
    expect(child).toHaveAttribute("aria-expanded", "true");
    const block = blockOf(child);
    expect(block.querySelector(".cm .pr")).toHaveTextContent("$");
    expect(block.querySelector(".cm .cx")).toHaveTextContent(GIT);
    expect(within(block).getByRole("button", { name: "Copy command" })).toBeInTheDocument();
    expect(block.querySelector(".co")).toHaveTextContent("M auth/redirect.ts M auth/redirect.test.ts ?? auth/next.ts");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("exit 0 · 0.1s · ~/orbyn-engineering");
    expect(within(block).getByRole("button", { name: "Raw result" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: `${RG} 0.2s` })).toHaveAttribute("aria-expanded", "false");
  });

  it("tc-output-capped: long output stops at 12 lines with Show all N lines and a Fades after note, and the copy button says Copied", async () => {
    const writeText = clipboard();
    render(<Trail items={[bash(E2E, 18_600, lines(24))]} />);
    await userEvent.click(visible()[0]!);
    const block = blockOf(visible()[0]!);
    expect(block.querySelector(".co")).toHaveClass("cap");
    expect(block.querySelector(".co")).toHaveTextContent("001 ✓ e2e/case-01.spec.ts");
    const more = within(block).getByRole("button", { name: /^Show all 24 lines/ });
    expect(more.querySelector(".mt")).toHaveTextContent("Fades after 12 lines");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("exit 0 · 19s");
    await userEvent.click(within(block).getByRole("button", { name: "Copy command" }));
    expect(writeText).toHaveBeenCalledWith(E2E);
    expect(await screen.findByText("Copied")).toBeInTheDocument();
  });

  it("tc-output-all: after Show all the output keeps its block and scrolls inside it, with Show less and the scrolls-here note, and the rows below stay put", async () => {
    render(<Trail items={[bash(E2E, 18_600, lines(24)), call("Read", { file_path: "auth/a.ts" }, 400)]} />);
    await userEvent.click(visible()[0]!);
    const block = blockOf(visible()[0]!);
    await userEvent.click(within(block).getByRole("button", { name: /^Show all 24 lines/ }));
    expect(block.querySelector(".co")).not.toHaveClass("cap");
    expect(block.querySelector(".co")).toHaveClass("scr");
    expect(block.querySelector(".co")).toHaveAttribute("tabindex", "0");
    const less = within(block).getByRole("button", { name: /^Show less/ });
    expect(less.querySelector(".mt")).toHaveTextContent("24 lines · scrolls here");
    expect(within(block).getByRole("button", { name: /^Open full log/ }).querySelector(".mt")).toHaveTextContent(/^24 lines$/);
    expect(names()).toEqual([`${E2E} 19s`, "Read auth/a.ts 0.4s"]);
    expect(visible()[1]).toHaveAttribute("aria-expanded", "false");
  });

  it("tc-running: a running command has a spinner, the duration so far, streaming output with its last line, and Running in the footer", async () => {
    freeze(14_000);
    const streaming = `${lines(7)}\n008  … e2e/case-08.spec.ts`;
    render(<Trail items={[pending("Bash", { command: E2E }, { output: streaming })]} live />);
    const row = visible()[0]!;
    expect(row).toHaveClass("s-run");
    expect(row.querySelector(".tic .spin")).not.toBeNull();
    expect(row).toHaveAccessibleName(`${E2E} 14s, running`);
    expect(row.querySelector(".du")).toHaveTextContent(/^14s$/);
    await act(async () => row.click());
    const block = blockOf(row);
    expect(block.querySelector(".co")).toHaveClass("tail");
    expect(block.querySelector(".co")).toHaveTextContent("008 … e2e/case-08.spec.ts");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("Running · 14s");
    expect(block.querySelector(".cf .spin")).not.toBeNull();
  });

  it("tc-running-group: a collapsed running group shows a spinner and the current command instead of a count, and open lists the finished call and the running one", async () => {
    freeze(5_900);
    render(<Trail items={[bash(GIT, 100, "x"), pending("Bash", { command: NPM })]} live />);
    const group = visible()[0]!;
    expect(group).toHaveClass("s-run");
    expect(group.querySelector(".tic .spin")).not.toBeNull();
    expect(group.querySelector(".tla")).toHaveTextContent(/^Running$/);
    expect(group.querySelector(".tlb")).toHaveTextContent(NPM);
    expect(group.querySelector(".tln")).toBeNull();
    expect(group).toHaveAccessibleName(`Running ${NPM} 6.0s`);
    await userEvent.click(group);
    expect(group.querySelector(".tla")).toHaveTextContent(/^Running 2 commands$/);
    expect(group.querySelector(".tlb")).toBeNull();
    expect(names()).toEqual(["Running 2 commands 6.0s", "git status --short 0.1s", `${NPM} 5.9s, running`]);
    expect(visible()[2]).toHaveClass("s-run");
    expect(visible()[2]!.querySelector(".tic .spin")).not.toBeNull();
  });

  it("tc-failed: only the failed call is red (icon, row, exit code), its block keeps the output with the error lines coloured and exit 1 in the footer", async () => {
    const result = [
      "> orbyn-engineering@0.4.1 test",
      "> vitest run --reporter=dot",
      "",
      " ✓ auth/redirect.test.ts (6)",
      " ✓ auth/session.test.ts (11)",
      " ✗ e2e/login.spec.ts › returns to the page after sign-in",
      '\u001b[31m   AssertionError: expected "/home" to equal "/settings"',
      "    at e2e/login.spec.ts:31:24\u001b[0m",
      " ✓ e2e/signup.spec.ts (4)",
      "",
      " Tests  1 failed | 47 passed (48)",
      "  Time  3.91s",
    ].join("\n");
    render(<Trail items={[bash(GIT, 100, "x"), bash(RG, 200, "y"), bash(NPM, 3900, result, { exitCode: 1, outcome: "failure" })]} />);
    const group = visible()[0]!;
    expect(group).toHaveAccessibleName("Ran 3 commands · 1 failed 4.2s, failed");
    expect(group).not.toHaveClass("s-fail");
    await userEvent.click(group);
    const failed = screen.getByRole("button", { name: `${NPM} Failed · exit code 1` });
    expect(failed).toHaveClass("s-fail");
    expect(failed.querySelector("[aria-label='Tool call failed']")).not.toBeNull();
    expect(failed.querySelector(".du .fail")).toHaveTextContent(/^Failed$/);
    expect(screen.getByRole("button", { name: "git status --short 0.1s" })).not.toHaveClass("s-fail");
    await userEvent.click(failed);
    const block = blockOf(failed);
    expect(block.querySelector(".cm .cx")).toHaveTextContent(NPM);
    expect(block.querySelector(".co")).toHaveTextContent("✓ auth/redirect.test.ts (6)");
    expect(block.querySelector(".co")).toHaveTextContent("Tests 1 failed | 47 passed (48)");
    const red = [...block.querySelectorAll(".co span")].find((span) => span.textContent?.includes('AssertionError: expected "/home" to equal "/settings"'));
    expect(red).toBeDefined();
    expect(block.querySelector(".cf .tfm .er")).toHaveTextContent(/^exit 1$/);
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("exit 1 · 3.9s");
  });

  it("tc-cancelled: a stopped command keeps what it printed, its row is muted with a minus mark (not red), and the footer says Stopped", async () => {
    cancelRun();
    const output = `${lines(5)}\n006  … e2e/case-06.spec.ts\n^C`;
    render(<Trail items={[pending("Bash", { command: E2E }, { output })]} />);
    const row = visible()[0]!;
    expect(row).toHaveClass("s-stop");
    expect(row).not.toHaveClass("s-fail");
    expect(row.querySelector(".tic .lucide-minus")).not.toBeNull();
    expect(row).toHaveAccessibleName(`${E2E} Outcome unknown · run interrupted`);
    await userEvent.click(row);
    const block = blockOf(row);
    expect(block.querySelector(".co")).toHaveTextContent("006 … e2e/case-06.spec.ts ^C");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent(/^Stopped$/);
  });

  it("tc-long-hover: a very long command stays one row, and hover or focus shows its full text in a tip that leaves with the pointer", async () => {
    const long =
      'npx playwright test e2e/login.spec.ts e2e/signup.spec.ts e2e/oauth-callback.spec.ts --project=chromium --project=webkit --reporter=list,html --retries=2 --workers=4 --grep "redirect|next param|callback" --output=.orbyn/output/playwright';
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(900);
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(300);
    render(<Trail items={[bash(GIT, 100, "x"), bash(RG, 200, "y"), bash(long, 61_700, "z")]} />);
    expect(visible()[0]).toHaveAccessibleName("Ran 3 commands 1m 02s");
    await userEvent.click(visible()[0]!);
    const row = screen.getByRole("button", { name: `${long} 1m 02s` });
    expect(document.querySelector(".tctip")).toBeNull();
    fireEvent.mouseEnter(row);
    expect(document.querySelector(".tctip")).toHaveTextContent(long);
    fireEvent.mouseLeave(row);
    expect(document.querySelector(".tctip")).toBeNull();
    act(() => row.focus());
    expect(document.querySelector(".tctip")).toHaveTextContent(long);
    act(() => row.blur());
    expect(document.querySelector(".tctip")).toBeNull();
  });

  it("tc-long-open: an opened very long command shows the whole command in its block with the copy button, then its output and the footer", async () => {
    const long =
      'npx playwright test e2e/login.spec.ts e2e/signup.spec.ts e2e/oauth-callback.spec.ts --project=chromium --project=webkit --reporter=list,html --retries=2 --workers=4 --grep "redirect|next param|callback" --output=.orbyn/output/playwright';
    const result = "Running 12 tests using 4 workers\n  ✓  1 login.spec.ts:8 returns to the page (1.2s)\n  ✓  2 login.spec.ts:19 rejects other hosts (0.9s)\n  ✓  3 signup.spec.ts:6 keeps the invite code (1.4s)\n\n  12 passed (1.0m)";
    render(<Trail items={[bash(long, 62_000, result)]} />);
    await userEvent.click(visible()[0]!);
    expect(visible()[0]).toHaveAccessibleName(`${long} 1m 02s`);
    const block = blockOf(visible()[0]!);
    expect(block.querySelector(".cm .cx")!.textContent).toBe(long);
    expect(within(block).getByRole("button", { name: "Copy command" })).toBeInTheDocument();
    expect(block.querySelector(".co")).toHaveTextContent("12 passed (1.0m)");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("exit 0 · 1m 02s");
  });

  it("tc-long-lines: Wrap lines starts on, and turning it off makes the block scroll sideways with the Scrolls sideways note", async () => {
    vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("co") ? 900 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(300);
    const table = "file  size  sha256\ndist/assets/login-7c1b2e4f9a0d.js  48213  3f1c9a77d0b24e6a8b52c9d1e0f47a3b9c2d8e51f6a04b7c3d9e8f2a1b6c5d40";
    render(<Trail items={[bash("shasum -a 256 dist/assets/*.js", 300, table)]} />);
    await userEvent.click(visible()[0]!);
    const block = blockOf(visible()[0]!);
    const wrap = await within(block).findByRole("button", { name: /^Wrap lines/ });
    expect(wrap).toHaveAttribute("aria-pressed", "true");
    expect(wrap.querySelector(".mt")).toHaveTextContent("On");
    expect(block.querySelector(".co")).not.toHaveClass("nowrap");
    await userEvent.click(wrap);
    expect(wrap).toHaveAttribute("aria-pressed", "false");
    expect(wrap.querySelector(".mt")).toHaveTextContent("Scrolls sideways");
    expect(block.querySelector(".co")).toHaveClass("nowrap");
    expect(block.querySelector(".co")).toHaveAttribute("tabindex", "0");
    await userEvent.click(wrap);
    expect(block.querySelector(".co")).not.toHaveAttribute("tabindex");
  });

  it("tc-group-counts: several searches, MCP calls and fetches read as one counted row each, and the fetch group opens to its single rows", async () => {
    render(
      <Trail
        items={[
          call("Grep", { pattern: "redirect" }, 300, { result: hits(2) }),
          call("Grep", { pattern: "next" }, 300, { result: hits(2) }),
          call("Grep", { pattern: "returnTo" }, 300, { result: hits(2) }),
          call("mcp__orbyn-memory__find", { query: "login redirect" }, 500, { result: "2 entries" }),
          call("mcp__orbyn-memory__find", { query: "session" }, 600, { result: "1 entry" }),
          call("WebFetch", { url: "https://example.com/docs/redirects" }, 1200, { result: "a" }),
          call("WebFetch", { url: "https://example.com/docs/sessions" }, 1100, { result: "b" }),
          ...["auth/a.ts", "auth/b.ts", "auth/c.ts"].map((file_path) => call("Read", { file_path }, 100)),
        ]}
      />,
    );
    expect(names()).toEqual(["Searched the code 3 times 0.9s", "2 MCP calls 1.1s", "Fetched 2 pages 2.3s", "Read 3 files 0.3s"]);
    await userEvent.click(visible()[2]!);
    expect(names()).toEqual([
      "Searched the code 3 times 0.9s",
      "2 MCP calls 1.1s",
      "Fetched 2 pages 2.3s",
      "Fetched example.com 1.2s",
      "Fetched example.com 1.1s",
      "Read 3 files 0.3s",
    ]);
  });

  it("tc-read: a read shows its path, its range and numbered lines, and Open file jumps to the same lines", async () => {
    const revealFile = vi.fn();
    useUi.setState({ revealFile });
    const result = [
      "    12→// where people land after sign-in",
      "    13→",
      "    14→export function after(req) {",
      '    15→  return "/home"',
      "    16→}",
      "    17→",
      "    18→export function before(req) {",
    ].join("\n");
    render(
      <Trail
        items={[
          call("Read", { file_path: "auth/redirect.ts", offset: 12, limit: 7 }, 100, { result }),
          call("Read", { file_path: "auth/session.ts", offset: 1, limit: 60 }, 100),
          call("Read", { file_path: "auth/redirect.test.ts" }, 100),
          call("Read", { file_path: "e2e/login.spec.ts" }, 100),
        ]}
      />,
    );
    expect(names()).toEqual(["Read 4 files 0.4s"]);
    await userEvent.click(visible()[0]!);
    expect(names()).toEqual([
      "Read 4 files 0.4s",
      "Read auth/redirect.ts · lines 12–18 0.1s",
      "Read auth/session.ts · lines 1–60 0.1s",
      "Read auth/redirect.test.ts 0.1s",
      "Read e2e/login.spec.ts 0.1s",
    ]);
    await userEvent.click(visible()[1]!);
    const block = blockOf(visible()[1]!);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("auth/redirect.ts");
    expect(block.querySelector(".cm .ex")).toHaveTextContent("lines 12–18");
    const numbered = [...block.querySelectorAll(".sl")];
    expect(numbered.map((line) => line.querySelector("i")?.textContent)).toEqual(["12", "13", "14", "15", "16", "17", "18"]);
    expect(numbered[2]).toHaveTextContent("export function after(req) {");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("7 lines · 0.1s");
    await userEvent.click(within(block).getByRole("button", { name: "Open file" }));
    expect(revealFile).toHaveBeenCalledWith("auth/redirect.ts", 12, { threadId: "t1", cwd: "" });
  });

  it("tc-edit: an edit shows its changed lines as a small diff, +2 −1 on the row and the footer, and Open in Diff selects the file", async () => {
    const revealDiff = vi.fn();
    useUi.setState({ revealDiff });
    render(<Trail items={edits(100)} />);
    expect(names()).toEqual(["Edited 2 files · +4 −3 0.2s"]);
    await userEvent.click(visible()[0]!);
    expect(names()).toEqual(["Edited 2 files · +4 −3 0.2s", "Edited auth/redirect.ts +2 −1 0.1s", "Edited auth/redirect.test.ts +2 −2 0.1s"]);
    await userEvent.click(visible()[1]!);
    const block = blockOf(visible()[1]!);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("auth/redirect.ts");
    expect([...block.querySelectorAll(".hunk .del")].map((line) => line.textContent)).toEqual(['−return "/home"']);
    expect([...block.querySelectorAll(".hunk .add")].map((line) => line.textContent)).toEqual(["+const next = req.query.next", '+return inside(next) ? next : "/"']);
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("+2 −1 · 0.1s");
    await userEvent.click(within(block).getByRole("button", { name: "Open in Diff" }));
    expect(revealDiff).toHaveBeenCalledWith("auth/redirect.ts", { threadId: "t1", cwd: "" });
    expect(within(block).getByRole("button", { name: "Raw result" })).toBeInTheDocument();
  });

  it("tc-create: a new file shows its first lines and its total, stops with Show all N lines like command output, and Open file opens it", async () => {
    const revealFile = vi.fn();
    useUi.setState({ revealFile });
    const content = ["export function inside(next) {", "  if (!next) return false", ...Array.from({ length: 22 }, (_, i) => `// line ${i + 3}`)].join("\n");
    render(<Trail items={[call("Write", { file_path: "auth/next.ts", content }, 100, { result: "File created successfully at: auth/next.ts" })]} />);
    expect(visible()[0]).toHaveAccessibleName("Created auth/next.ts +24 0.1s");
    await userEvent.click(visible()[0]!);
    const block = blockOf(visible()[0]!);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("auth/next.ts");
    expect(block.querySelector(".sl i")).toHaveTextContent("1");
    expect(block.querySelector(".sl")).toHaveTextContent("export function inside(next) {");
    expect(block.querySelectorAll(".sl")).toHaveLength(24);
    expect(block.querySelector(".co")).toHaveClass("cap");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("New file · 24 lines · 0.1s");
    await userEvent.click(within(block).getByRole("button", { name: /^Show all 24 lines/ }));
    expect(block.querySelector(".co")).not.toHaveClass("cap");
    expect(within(block).getByRole("button", { name: /^Show less/ })).toBeInTheDocument();
    await userEvent.click(within(block).getByRole("button", { name: "Open file" }));
    expect(revealFile).toHaveBeenCalledWith("auth/next.ts", null, { threadId: "t1", cwd: "" });
  });

  it("tc-search: a search names its query and result count, lists path:line and text, stops at seven with Show all 18 results, and keeps the duration", async () => {
    const first = [
      "AGENTS.md:1:# Orbyn Engineering library instructions",
      "CLAUDE.md:3:@AGENTS.md",
      "docs/agents/roles.md:14:Read AGENTS.md before you edit",
      "docs/agents/coordination.md:6:Follow AGENTS.md and the harness",
      "skills/orbyn-setup/SKILL.md:21:Inspect AGENTS.md in place",
      "skills/orbyn-workflow/SKILL.md:9:Read the project’s AGENTS.md",
      "CONTRIBUTING.md:40:Do not copy AGENTS.md into targets",
    ];
    const rest = Array.from({ length: 11 }, (_, i) => `docs/extra${i + 1}.md:${i + 1}:AGENTS.md again`);
    render(<Trail items={[call("Grep", { pattern: "AGENTS.md" }, 300, { result: [...first, ...rest].join("\n") })]} />);
    expect(visible()[0]).toHaveAccessibleName("Searched for “AGENTS.md” · 18 results 0.3s");
    await userEvent.click(visible()[0]!);
    const block = blockOf(visible()[0]!);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("AGENTS.md");
    expect(block.querySelector(".cm .ex")).toHaveTextContent("18 results");
    const list = [...block.querySelectorAll(".rs .r1")];
    expect(list).toHaveLength(18);
    expect(list.slice(0, 7).map((row) => [...row.children].map((cell) => cell.textContent))).toEqual([
      ["AGENTS.md:1", "# Orbyn Engineering library instructions"],
      ["CLAUDE.md:3", "@AGENTS.md"],
      ["docs/agents/roles.md:14", "Read AGENTS.md before you edit"],
      ["docs/agents/coordination.md:6", "Follow AGENTS.md and the harness"],
      ["skills/orbyn-setup/SKILL.md:21", "Inspect AGENTS.md in place"],
      ["skills/orbyn-workflow/SKILL.md:9", "Read the project’s AGENTS.md"],
      ["CONTRIBUTING.md:40", "Do not copy AGENTS.md into targets"],
    ]);
    expect(block.querySelector(".rs")).toHaveClass("cap7");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent(/^0\.3s$/);
    await userEvent.click(within(block).getByRole("button", { name: /^Show all 18 results/ }));
    expect(block.querySelector(".rs")).not.toHaveClass("cap7");
    expect(within(block).getByRole("button", { name: /^Show less/ })).toBeInTheDocument();
  });

  it("tc-list: a listing names the folder and its entry count, lists names with folder and file icons, stops at six with Show all 12 entries, and Open in Files opens it", async () => {
    const revealFile = vi.fn();
    useUi.setState({ revealFile });
    const entries = ["providers/", "redirect.ts", "redirect.test.ts", "session.ts", "session.test.ts", "next.ts", "types.ts", "index.ts", "guard.ts", "cookies.ts", "state.ts", "README.md"];
    render(<Trail items={[call("LS", { path: "auth/" }, 100, { result: entries.join("\n") })]} />);
    expect(visible()[0]).toHaveAccessibleName("Listed auth/ · 12 entries 0.1s");
    await userEvent.click(visible()[0]!);
    const block = blockOf(visible()[0]!);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("auth/");
    const list = [...block.querySelectorAll(".rs .r1")];
    expect(list.map((row) => row.textContent)).toEqual(entries);
    expect(list[0]!.querySelector("svg.lucide-folder")).not.toBeNull();
    expect(list[1]!.querySelector("svg.lucide-folder")).toBeNull();
    expect(block.querySelector(".rs")).toHaveClass("cap6");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent("12 entries · 0.1s");
    await userEvent.click(within(block).getByRole("button", { name: /^Show all 12 entries/ }));
    expect(block.querySelector(".rs")).not.toHaveClass("cap6");
    await userEvent.click(within(block).getByRole("button", { name: "Open in Files" }));
    expect(revealFile).toHaveBeenCalledWith("auth/", null, { threadId: "t1", cwd: "" });
  });

  it("tc-mcp: an MCP call names the server then the tool, lists its arguments as key and value pairs, shows the result, and keeps Raw result", async () => {
    const result = "2 entries\nRedirects must stay on the app’s own host\nUse next only when it starts with one slash";
    render(<Trail items={[call("mcp__orbyn-memory__find", { query: "login redirect", scope: "project", limit: 5 }, 400, { result })]} />);
    const row = visible()[0]!;
    expect(row).toHaveAccessibleName("orbyn-memory find · “login redirect” 0.4s");
    expect(row.querySelector(".tla")).toHaveTextContent("orbyn-memory");
    expect(row.querySelector(".tlb")).toHaveTextContent("find");
    expect(row.querySelector(".tln")).toHaveTextContent("· “login redirect”");
    await userEvent.click(row);
    const block = blockOf(row);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("orbyn-memory · find");
    expect([...block.querySelector(".kvs")!.children].map((cell) => cell.textContent)).toEqual(["query", "login redirect", "scope", "project", "limit", "5"]);
    expect(block.querySelector(".co.sans")).toHaveTextContent("2 entries Redirects must stay on the app’s own host Use next only when it starts with one slash");
    expect(block.querySelector(".cf .tfm")).toHaveTextContent(/^0\.4s$/);
    expect(within(block).getByRole("button", { name: "Raw result" })).toBeInTheDocument();
  });

  it("tc-fetch: a fetch leads with the host: the row reads Fetched and the host, the block has the host, one URL line, the returned text, then the time, Open in Browser, Copy link and Raw result", async () => {
    const writeText = clipboard();
    const url = "https://cheatsheetseries.owasp.org/cheatsheets/Unvalidated_Redirects_and_Forwards_Cheat_Sheet.html";
    const result = "Redirects and forwards are common. If the destination comes from user input, check it against an allowlist, or refuse anything that points off-site…";
    render(<Trail items={[call("WebFetch", { url }, 1100, { result })]} />);
    const row = visible()[0]!;
    expect(row).toHaveAccessibleName("Fetched cheatsheetseries.owasp.org 1.1s");
    expect(row.querySelector(".tla")).toHaveTextContent("Fetched");
    expect(row.querySelector(".tlb")).toHaveTextContent("cheatsheetseries.owasp.org");
    expect(row.querySelector(".du")).toHaveTextContent(/^1\.1s$/);
    await userEvent.click(row);
    const block = blockOf(row);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("cheatsheetseries.owasp.org");
    expect(block.querySelector(".cm svg")).not.toBeNull();
    expect([...block.querySelector(".kvs")!.children].map((cell) => cell.textContent)).toEqual(["URL", url]);
    expect(block.querySelector(".co.sans")).toHaveTextContent(result);
    expect(block.querySelector(".cf .tfm")).toHaveTextContent(/^1\.1s$/);
    expect(within(block).getByRole("button", { name: "Open in Browser" })).toBeInTheDocument();
    await userEvent.click(within(block).getByRole("button", { name: "Copy link" }));
    expect(writeText).toHaveBeenCalledWith(url);
    expect(within(block).getByRole("button", { name: "Raw result" })).toBeInTheDocument();
  });

  it("tc-phone-list: groups read as full-width rows (Ran 3 commands, Read 4 files, Edited 2 files, Searched), and an opened group lists its commands in place", async () => {
    render(<Trail items={[...commands(), ...reads(), ...edits(50), agents()]} />);
    expect(names()).toEqual([
      "Ran 3 commands 4.2s",
      "Read 4 files 0.4s",
      "Edited 2 files · +4 −3 0.1s",
      "Searched for “AGENTS.md” · 18 results 0.3s",
    ]);
    await userEvent.click(visible()[0]!);
    expect(names()).toEqual([
      "Ran 3 commands 4.2s",
      `${GIT} 0.1s`,
      `${RG} 0.2s`,
      `${NPM} 3.9s`,
      "Read 4 files 0.4s",
      "Edited 2 files · +4 −3 0.1s",
      "Searched for “AGENTS.md” · 18 results 0.3s",
    ]);
    expect(visible()[0]).toHaveAttribute("aria-expanded", "true");
  });

  it("tc-subagent: a subagent is one row with its name and duration, its block shows the task and the result, and a running one has a spinner", async () => {
    freeze(6_000);
    render(
      <Trail
        items={[
          call("Task", { subagent_type: "Explore", description: "Find every place that reads the next parameter" }, 41_000, { result: "4 files, 2 need changes" }),
          pending("Task", { subagent_type: "Test runner" }),
        ]}
        live
      />,
    );
    expect(names()).toEqual(["Subagent Explore 41s", "Subagent Test runner 6.0s, running"]);
    expect(visible()[1]).toHaveClass("s-run");
    expect(visible()[1]!.querySelector(".tic .spin")).not.toBeNull();
    await act(async () => visible()[0]!.click());
    const block = blockOf(visible()[0]!);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("Explore");
    expect([...block.querySelector(".kvs")!.children].map((cell) => cell.textContent)).toEqual([
      "Task",
      "Find every place that reads the next parameter",
      "Result",
      "4 files, 2 need changes",
    ]);
    expect(block.querySelector(".cf .tfm")).toHaveTextContent(/^41s$/);
    expect(within(block).getByRole("button", { name: "Raw result" })).toBeInTheDocument();
  });

  it("tc-subagent: classifies native harness subagent tool names and shows model, effort, tool count, and nested activity", async () => {
    const explored = call(
      "spawn_agent",
      { agent: "Explore", description: "Audit SSE mux", model: "Haiku 4.5" },
      41_000,
      { callId: "sub-call-1", result: "4 files, 2 need changes" },
    );
    const kiro = call("invoke_subagent", { agent_name: "Reviewer", task: "Check tests" }, 2_000, { callId: "sub-call-2" });
    const acp = call("delegate_task", { name: "Scout" }, 1_000, { callId: "sub-call-3" });
    const copilot = call("runSubagent", { name: "Verifier" }, 1_000, { callId: "sub-call-4" });
    useThreadLogs.setState({
      logs: {
        t1: {
          ...emptyLog,
          subagents: [
            {
              id: "sub-call-1",
              parentToolCallId: "sub-call-1",
              tool: "Grep",
              status: "completed",
              agentPath: "Explore",
              model: "Haiku 4.5",
              effort: "high",
              toolCount: 9,
              recentTools: ["Read", "Grep"],
              recentText: "Checked stream_mux.rs",
              transcriptPath: "/tmp/subagents/explore.jsonl",
            },
          ],
        },
      },
    });
    render(<Trail items={[explored, kiro, acp, copilot]} />);
    expect(names()).toEqual([
      "Subagent Explore 41s",
      "Subagent Reviewer 2.0s",
      "Subagent Scout 1.0s",
      "Subagent Verifier 1.0s",
    ]);
    await act(async () => visible()[0]!.click());
    const block = blockOf(visible()[0]!);
    expect(block.querySelector(".cm .cx")).toHaveTextContent("Explore · Haiku 4.5 · high");
    expect([...block.querySelector(".kvs")!.children].map((cell) => cell.textContent)).toEqual([
      "Task",
      "Audit SSE mux",
      "Result",
      "4 files, 2 need changes",
      "Used",
      "9 tool calls · 41s",
      "Tools",
      "Read, Grep",
      "Activity",
      "Checked stream_mux.rs",
      "Transcript",
      "/tmp/subagents/explore.jsonl",
    ]);
  });

  it("tc-plan: a plan update is a row that starts closed, and opens to its steps: finished ones muted, the current one with a spinner, the rest waiting, and the step count", async () => {
    const plan: PlanItem = {
      kind: "plan",
      key: "plan:1",
      seq: 1,
      ts: at(0),
      runId: null,
      steps: [
        { text: "Read the auth code", status: "completed" },
        { text: "Change the redirect to use next", status: "completed" },
        { text: "Update the two tests", status: "in_progress" },
        { text: "Run the full suite", status: "pending" },
        { text: "Open a pull request", status: "pending" },
      ],
    };
    render(
      <Scope>
        <PlanRow item={plan} live />
      </Scope>,
    );
    const row = rows()[0]!;
    expect(row.querySelector(".tla")).toHaveTextContent("Updated plan");
    expect(row.querySelector(".tln")).toHaveTextContent("· 2 of 5 done");
    expect(row).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(row);
    expect(row).toHaveAttribute("aria-expanded", "true");
    const block = screen.getByRole("region", { name: "Plan" }).querySelector<HTMLElement>(".cb")!;
    expect(block.querySelector(".cm .cx")).toHaveTextContent("Plan");
    const steps = [...block.querySelectorAll(".td li")];
    expect(steps).toHaveLength(5);
    expect(steps.map((step) => step.querySelector("span:not(.bx):not(.sr-only)")?.textContent)).toEqual([
      "Read the auth code",
      "Change the redirect to use next",
      "Update the two tests",
      "Run the full suite",
      "Open a pull request",
    ]);
    expect(steps.map((step) => step.classList.contains("tdone"))).toEqual([true, true, false, false, false]);
    expect(steps.map((step) => step.classList.contains("tnow"))).toEqual([false, false, true, false, false]);
    expect(steps[2]!.querySelector(".spin")).not.toBeNull();
    expect(steps[0]!.querySelector(".spin")).toBeNull();
    expect(block.querySelector(".cf")).toHaveTextContent("5 steps");
  });
});
