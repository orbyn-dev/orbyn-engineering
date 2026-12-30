import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { wire } from "../../../../wire.test-support";
import { registerTerminal } from "../terminalControls";
import { historyOf, recordCommand } from "./history";
import { TerminalInput } from "./TerminalInput";

// An idle thread of the mock service, which answers the runs, the queue and the cancel the editor sends.
const THREAD = "t-done";
const KEY = `${THREAD}:main`;
const prompts = () => wire().filter((call) => call.method === "POST" && call.path === `/api/threads/${THREAD}/runs`);
const queued = () => wire().filter((call) => call.method === "POST" && call.path === `/api/threads/${THREAD}/queue`);
const write = vi.fn();
let stop = () => undefined as void;

const setup = (over: { auth?: "logged_in" | "logged_out"; active?: boolean } = {}) => {
  useWorkspace.setState({
    threads: { [THREAD]: { id: THREAD, project_id: "p-app", engine: "claude", model: "Sonnet", active_run: over.active ? { id: "r0" } : null } },
    engines: { data: [{ id: "claude", name: "Claude", installed: true, auth: over.auth ?? "logged_in" }] },
  } as never);
  render(<TerminalInput threadId={THREAD} keyOf={KEY} />);
  return { field: screen.getByLabelText("Terminal input") as HTMLTextAreaElement, user: userEvent.setup() };
};

beforeEach(() => {
  write.mockReset();
  installMockFetch({ stepMs: 60_000 });
  useUi.setState({ toasts: [] });
  useConnection.setState({ offline: false, serviceDown: false });
  stop = registerTerminal(KEY, { write, clear: vi.fn(), interrupt: vi.fn(), output: () => "", find: vi.fn(), onResults: () => () => undefined });
});
afterEach(() => {
  stop();
  vi.unstubAllGlobals();
});

describe("terminal input", () => {
  it("runs a command in the shell with one write and sends nothing to the engine", async () => {
    const { field, user } = setup();
    await user.type(field, "git status{Enter}");
    expect(write).toHaveBeenCalledExactlyOnceWith("git status\r");
    expect(prompts()).toHaveLength(0);
    expect(field.value).toBe("");
  });
  it("sends once however many times Enter is pressed", async () => {
    const { field } = setup();
    fireEvent.change(field, { target: { value: "how do I undo a commit?" } });
    await act(async () => {
      fireEvent.keyDown(field, { key: "Enter" });
      fireEvent.keyDown(field, { key: "Enter" });
    });
    expect(prompts()).toHaveLength(1);
  });
  it("queues behind a running turn", async () => {
    const { field, user } = setup({ active: true });
    await user.type(field, "why is it slow?{Enter}");
    await waitFor(() => expect(queued()).toHaveLength(1));
    expect(queued()[0]?.body).toEqual({ prompt: "why is it slow?", attachment_ids: [] });
    expect(prompts()).toHaveLength(0);
  });
  it("keeps an unclear line in the shell", async () => {
    const { field, user } = setup();
    await user.type(field, "make sure the tests pass{Enter}");
    expect(write).toHaveBeenCalledWith("make sure the tests pass\r");
    expect(prompts()).toHaveLength(0);
  });
  it("english-detected: Esc keeps a suggested prompt in the shell", async () => {
    const { field, user } = setup();
    await user.type(field, "why is it slow?{Escape}");
    expect(screen.getByText(/not sent to Claude/)).toBeTruthy();
    await user.keyboard("{Enter}");
    expect(write).toHaveBeenCalledWith("why is it slow?\r");
    expect(prompts()).toHaveLength(0);
  });
  it("never sends a secret to the engine, even in Engine mode", async () => {
    const { field, user } = setup();
    await user.click(screen.getByRole("button", { name: "Engine" }));
    await user.type(field, "check export OPENAI_API_KEY=abc123 please{Enter}");
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
    expect(screen.getByText(/Looks like a secret/)).toBeTruthy();
  });
  it("asks twice before sending something that looks like a command to the engine", async () => {
    const { field, user } = setup();
    await user.click(screen.getByRole("button", { name: "Engine" }));
    await user.type(field, "ls -la | grep x{Enter}");
    expect(prompts()).toHaveLength(0);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(prompts()).toHaveLength(1));
    expect(prompts()[0]?.body).toEqual({ prompt: "ls -la | grep x", purpose: "terminal_proposal" });
    expect(write).not.toHaveBeenCalled();
  });
  it("english-signedout: does not run a question in the shell when the engine is signed out, and says so", async () => {
    const { field, user } = setup({ auth: "logged_out" });
    await user.type(field, "why is it slow?{Enter}");
    expect(write).not.toHaveBeenCalled();
    expect(prompts()).toHaveLength(0);
    expect(screen.getByText(/not signed in/)).toBeTruthy();
    expect(screen.getByText("Claude is not signed in, so this was not sent. It is not run in the shell either.")).toBeTruthy();
    expect(document.querySelector(".term-input-chip")).toHaveTextContent("Not sent");
    expect(screen.getByRole("link", { name: "Sign in" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Run in the shell instead" })).toBeTruthy();
  });
  it("english-offline: does not run a question in the shell when offline", async () => {
    useConnection.setState({ offline: true });
    const { field, user } = setup();
    await user.type(field, "why is it slow?{Enter}");
    expect(write).not.toHaveBeenCalled();
    expect(screen.getByText(/can't be reached/)).toBeTruthy();
    expect(screen.getByText("Claude can't be reached, so this was not sent. It is not run in the shell either.")).toBeTruthy();
    expect(document.querySelector(".term-input-chip")).toHaveTextContent("Not sent");
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Run in the shell instead" })).toBeTruthy();
  });
  it("input-paste: holds a long paste aside and runs it only on a second Enter", async () => {
    const { field, user } = setup();
    fireEvent.paste(field, { clipboardData: { getData: () => "a\nb\nc\nd\ne\nf" } });
    expect(screen.getByText(/Pasted 6 lines/)).toBeTruthy();
    expect(screen.getByText("Pasted 6 lines, 11 characters")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Remove the pasted text" })).toBeTruthy();
    await user.type(field, "{Enter}");
    expect(write).not.toHaveBeenCalled();
    expect(screen.getByText("Press Enter again to run all of it.")).toBeTruthy();
    await user.keyboard("{Enter}");
    expect(write).toHaveBeenCalledWith("a\rb\rc\rd\re\rf\r");
  });
  it("input-paste: removes the held paste with its cross, and lets a short paste go straight into the line", async () => {
    const { field, user } = setup();
    fireEvent.paste(field, { clipboardData: { getData: () => "a\nb\nc\nd\ne\nf" } });
    await user.click(screen.getByRole("button", { name: "Remove the pasted text" }));
    expect(screen.queryByText(/Pasted 6 lines/)).toBeNull();
    await user.type(field, "{Enter}");
    expect(write).not.toHaveBeenCalled();
    await user.click(field);
    await user.paste("one\ntwo");
    expect(screen.queryByText(/Pasted/)).toBeNull();
    expect(field.value).toBe("one\ntwo");
  });
  it("input-single: draws one editor with the Suggest, Shell and Engine switch, the destination chip, History and the key hints, and the right arrow accepts the grey suggestion", async () => {
    recordCommand(KEY, "git push origin fix/login");
    const { field, user } = setup();
    const modes = screen.getByRole("group", { name: "Where Enter sends the line" });
    expect(within(modes).getAllByRole("button").map((button) => button.textContent)).toEqual(["Suggest", "Shell", "Engine"]);
    expect(within(modes).getByRole("button", { name: "Suggest" })).toHaveAttribute("aria-pressed", "true");
    expect(field).toHaveAttribute("placeholder", "Type a command, or ask a question");
    expect(screen.getByRole("button", { name: /History/ })).toBeVisible();
    expect(screen.getByText(/↵ Run · (?:⌘K|Ctrl\+K) Clear/)).toBeVisible();
    await user.type(field, "git push");
    expect(document.querySelector(".term-input-chip")).toBeNull();
    // The rest of the earlier command follows the cursor in grey, and the right arrow takes it.
    expect(document.querySelector(".term-input-ghost")).toHaveTextContent("origin fix/login");
    await user.keyboard("{ArrowRight}");
    expect(field.value).toBe("git push origin fix/login");
    await user.keyboard("{Enter}");
    expect(write).toHaveBeenCalledExactlyOnceWith("git push origin fix/login\r");
  });
  it("input-multiline: grows the editor with each line, ignores Shift+Enter as a run and sends all the lines to the shell on Enter", () => {
    const { field } = setup();
    fireEvent.click(screen.getByRole("button", { name: "Shell" }));
    fireEvent.change(field, { target: { value: 'git commit -m "Fix next redirect\nso //evil.com goes to /\nCloses #214"' } });
    expect(field).toHaveAttribute("rows", "3");
    fireEvent.keyDown(field, { key: "Enter", shiftKey: true });
    expect(write).not.toHaveBeenCalled();
    fireEvent.keyDown(field, { key: "Enter" });
    expect(write).toHaveBeenCalledExactlyOnceWith('git commit -m "Fix next redirect\rso //evil.com goes to /\rCloses #214"\r');
    expect(field.value).toBe("");
  });
  it("shows history as text, masked, and puts the real command in the line", async () => {
    recordCommand(KEY, "echo <img src=x onerror=alert(1)>");
    const { user, field } = setup();
    await user.click(screen.getByRole("button", { name: /History/ }));
    const row = await screen.findByText("echo <img src=x onerror=alert(1)>");
    expect(row.closest("li")?.querySelector("img")).toBeNull();
    await user.keyboard("{Enter}");
    expect(field.value).toBe("echo <img src=x onerror=alert(1)>");
  });
  it("input-completions-none: Tab on a word nothing matches says so in one row, and Enter still runs the line as typed", async () => {
    const { field, user } = setup();
    await user.type(field, "zzq");
    expect(screen.queryByText(/No suggestions/)).toBeNull();
    await user.keyboard("{Tab}");
    expect(screen.getByText("No suggestions for “zzq”.")).toBeTruthy();
    expect(screen.getByText("↵ still runs the line as typed.")).toBeTruthy();
    expect(field.value).toBe("zzq");
    await user.keyboard("{Enter}");
    expect(write).toHaveBeenCalledExactlyOnceWith("zzq\r");
    expect(screen.queryByText(/No suggestions/)).toBeNull();
  });
  it("input-completions-none: the row goes with Escape and with the next key", async () => {
    const { field, user } = setup();
    await user.type(field, "qqx");
    await user.keyboard("{Tab}");
    expect(screen.getByText(/No suggestions for/)).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(screen.queryByText(/No suggestions/)).toBeNull();
    await user.keyboard("x{Tab}");
    expect(screen.getByText("No suggestions for “qqxx”.")).toBeTruthy();
    await user.keyboard("y");
    expect(screen.queryByText(/No suggestions/)).toBeNull();
  });
  it("input-completions-none: a second Tab after Escape brings the row back", async () => {
    const { field, user } = setup();
    await user.type(field, "wwv");
    await user.keyboard("{Tab}");
    expect(screen.getByText("No suggestions for “wwv”.")).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(screen.queryByText(/No suggestions/)).toBeNull();
    await user.keyboard("{Tab}");
    expect(screen.getByText("No suggestions for “wwv”.")).toBeTruthy();
    expect(field.value).toBe("wwv");
  });
  it("english-narrow: detects a sentence in Suggest mode, routes to the engine, lets Esc keep it in the shell, and declares wrap CSS at 640 px", async () => {
    const priorWidth = window.innerWidth;
    setViewportWidth(640);
    try {
      const { field, user } = setup();
      await user.type(field, "why does the redirect test fail?");
      const modes = screen.getByRole("group", { name: "Where Enter sends the line" });
      expect(within(modes).getAllByRole("button").map((button) => button.textContent)).toEqual(["Suggest", "Shell", "Engine"]);
      expect(document.querySelector(".term-input-chip")).toHaveTextContent("Prompt to Claude");
      expect(screen.getByText(/Reads like a question\. Enter sends it as a prompt to Claude \(Sonnet\); Esc keeps it in the shell\./)).toBeTruthy();
      await user.keyboard("{Escape}");
      expect(document.querySelector(".term-input-chip")).toBeNull();
      expect(screen.getByText(/not sent to Claude/)).toBeTruthy();
      await user.keyboard("{Enter}");
      expect(write).toHaveBeenCalledExactlyOnceWith("why does the redirect test fail?\r");
      expect(prompts()).toHaveLength(0);

      const css = readFileSync(join(process.cwd(), "src/styles/terminalInput.css"), "utf8");
      expect(css).toMatch(/\.term-input-head,\s*\.term-input-undo,\s*\.term-input-note\s*\{[^}]*flex-wrap:\s*wrap;/s);
      expect(css).toMatch(/\.term-input-paint,\s*\.term-input-stack textarea\s*\{[^}]*white-space:\s*pre-wrap;[^}]*overflow-wrap:\s*anywhere;/s);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
    }
  });
  it("input-narrow: opens the full-width completions listbox for a command and declares wrap and popup width rules in CSS at 640 px", async () => {
    const priorWidth = window.innerWidth;
    setViewportWidth(640);
    try {
      const { field, user } = setup();
      await user.type(field, "git ch");
      const list = screen.getByRole("listbox", { name: "Completions" });
      const options = within(list).getAllByRole("option");
      expect(options).toHaveLength(1);
      expect(options[0]).toHaveTextContent("checkout");
      expect(options[0]).toHaveTextContent("Switch branch or restore files");
      expect(screen.getByText(/↵ Run · (?:⌘K|Ctrl\+K) Clear/)).toBeVisible();

      const css = readFileSync(join(process.cwd(), "src/styles/terminalInput.css"), "utf8");
      expect(css).toMatch(/\.term-input-pop\s*\{[^}]*left:\s*0;[^}]*right:\s*0;/s);
      expect(css).toMatch(/\.term-input-paint,\s*\.term-input-stack textarea\s*\{[^}]*white-space:\s*pre-wrap;[^}]*overflow-wrap:\s*anywhere;/s);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
    }
  });
  it("lets Tab advance focus past an empty terminal input instead of trapping keyboard navigation", async () => {
    useWorkspace.setState({
      threads: { [THREAD]: { id: THREAD, project_id: "p-app", engine: "claude", model: "Sonnet", active_run: null } },
      engines: { data: [{ id: "claude", name: "Claude", installed: true, auth: "logged_in" }] },
    } as never);
    const user = userEvent.setup();
    render(
      <>
        <TerminalInput threadId={THREAD} keyOf={KEY} />
        <button type="button">After terminal input</button>
      </>,
    );
    const field = screen.getByLabelText("Terminal input") as HTMLTextAreaElement;
    const after = screen.getByRole("button", { name: "After terminal input" });

    field.focus();
    expect(document.activeElement).toBe(field);
    await user.tab();
    expect(document.activeElement).toBe(after);
    expect(screen.queryByText(/No suggestions/)).toBeNull();
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(field);
  });
  it("picks a clicked history item and restores focus to the terminal input on click or scope-button Escape", async () => {
    recordCommand(KEY, "git diff --stat");
    const { field, user } = setup();

    await user.click(screen.getByRole("button", { name: /History/ }));
    await user.click(screen.getByText("git diff --stat"));
    expect(field.value).toBe("git diff --stat");
    expect(screen.queryByRole("dialog", { name: "Search history" })).toBeNull();
    expect(document.activeElement).toBe(field);

    await user.click(screen.getByRole("button", { name: /History/ }));
    const scopeButton = screen.getByRole("button", { name: "This shell, widen to this project" });
    scopeButton.focus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Search history" })).toBeNull();
    expect(document.activeElement).toBe(field);
  });
});

describe("UX-622: Terminal Search history Shift+Tab preserves draft and focuses scope", () => {
  const SHELL_THREAD = "t-hist-shell";
  const PROJ_THREAD = "t-hist-proj";
  const PROJ_SIBLING = "t-hist-proj-sibling";
  const SHELL_KEY = `${SHELL_THREAD}:main`;
  const PROJ_KEY = `${PROJ_THREAD}:main`;
  const PROJ_SIBLING_KEY = `${PROJ_SIBLING}:main`;

  const seedHistory = () => {
    const base = Date.now();
    if (historyOf(SHELL_KEY).length === 0) {
      recordCommand(SHELL_KEY, "echo shell-last", base - 30_000);
      recordCommand(SHELL_KEY, "echo shell-mid", base - 20_000);
      recordCommand(SHELL_KEY, "echo shell-first", base - 10_000);
    }
    if (historyOf(PROJ_KEY).length === 0) {
      recordCommand(PROJ_KEY, "echo proj-mid", base - 20_000);
    }
    if (historyOf(PROJ_SIBLING_KEY).length === 0) {
      recordCommand(PROJ_SIBLING_KEY, "echo proj-last", base - 30_000);
      recordCommand(PROJ_SIBLING_KEY, "echo proj-first", base - 10_000);
    }
  };

  const mountHistory = (scope: "shell" | "project") => {
    seedHistory();
    const shellWrite = vi.fn();
    const threadId = scope === "shell" ? SHELL_THREAD : PROJ_THREAD;
    const keyOf = scope === "shell" ? SHELL_KEY : PROJ_KEY;
    useWorkspace.setState({
      threads: {
        [SHELL_THREAD]: { id: SHELL_THREAD, project_id: "p-hist-shell", engine: "claude", model: "Sonnet", active_run: null },
        [PROJ_THREAD]: { id: PROJ_THREAD, project_id: "p-hist-proj", engine: "claude", model: "Sonnet", active_run: null },
        [PROJ_SIBLING]: { id: PROJ_SIBLING, project_id: "p-hist-proj", engine: "claude", model: "Sonnet", active_run: null },
      },
      engines: { data: [{ id: "claude", name: "Claude", installed: true, auth: "logged_in" }] },
    } as never);
    const cleanup = registerTerminal(keyOf, { write: shellWrite, clear: vi.fn(), interrupt: vi.fn(), output: () => "", find: vi.fn(), onResults: () => () => undefined });
    render(<TerminalInput threadId={threadId} keyOf={keyOf} />);
    return {
      field: screen.getByLabelText("Terminal input") as HTMLTextAreaElement,
      user: userEvent.setup(),
      shellWrite,
      cleanup,
    };
  };

  const noEngineCalls = () => wire().filter((call) => call.method === "POST" && /\/(runs|queue)$/.test(call.path));

  const cases = (["shell", "project"] as const).flatMap((scope) =>
    (["", "echo draft-in-progress"] as const).flatMap((draft) =>
      ([
        { label: "first", downs: 0, query: "", picked: `echo ${scope === "shell" ? "shell" : "proj"}-first` },
        { label: "middle", downs: 1, query: "", picked: `echo ${scope === "shell" ? "shell" : "proj"}-mid` },
        { label: "last", downs: 2, query: "", picked: `echo ${scope === "shell" ? "shell" : "proj"}-last` },
        { label: "no match", downs: 0, query: "no_match_000", picked: null },
      ] as const).map((row) => ({ scope, draft, ...row })),
    ),
  );

  it.each(cases)(
    "keeps search open, focuses scope button, preserves draft on Shift+Tab, and restores focus on Escape ($scope, draft=$draft, $label)",
    async ({ scope, draft, downs, query }) => {
      const { field, user, shellWrite, cleanup } = mountHistory(scope);
      try {
        field.focus();
        if (draft !== "") await user.type(field, draft);
        fireEvent.keyDown(field, { key: "r", ctrlKey: true, shiftKey: scope === "project" });
        const search = await screen.findByRole("textbox", { name: "Search history" });
        expect(search).toHaveFocus();
        if (query) await user.type(search, query);
        for (let i = 0; i < downs; i += 1) await user.keyboard("{ArrowDown}");

        await user.tab({ shift: true });

        const scopeButtonName = scope === "shell" ? "This shell, widen to this project" : "This project, narrow to this shell";
        expect(screen.getByRole("dialog", { name: "Search history" })).toBeInTheDocument();
        expect(screen.getByRole("button", { name: scopeButtonName })).toHaveFocus();
        expect(field.value).toBe(draft);
        expect(shellWrite).not.toHaveBeenCalled();
        expect(noEngineCalls()).toHaveLength(0);

        await user.keyboard("{Escape}");

        expect(screen.queryByRole("dialog", { name: "Search history" })).toBeNull();
        expect(field).toHaveFocus();
        expect(field.value).toBe(draft);
        expect(shellWrite).not.toHaveBeenCalled();
        expect(noEngineCalls()).toHaveLength(0);
      } finally {
        cleanup();
      }
    },
  );

  it.each(cases.filter((entry) => entry.picked !== null))(
    "forward Tab still picks the highlighted row without writing to the shell ($scope, draft=$draft, $label)",
    async ({ scope, draft, downs, picked }) => {
      const { field, user, shellWrite, cleanup } = mountHistory(scope);
      try {
        field.focus();
        if (draft !== "") await user.type(field, draft);
        fireEvent.keyDown(field, { key: "r", ctrlKey: true, shiftKey: scope === "project" });
        await screen.findByRole("textbox", { name: "Search history" });
        for (let i = 0; i < downs; i += 1) await user.keyboard("{ArrowDown}");

        await user.tab();

        expect(screen.queryByRole("dialog", { name: "Search history" })).toBeNull();
        expect(field).toHaveFocus();
        expect(field.value).toBe(picked);
        expect(shellWrite).not.toHaveBeenCalled();
        expect(noEngineCalls()).toHaveLength(0);
      } finally {
        cleanup();
      }
    },
  );
});
