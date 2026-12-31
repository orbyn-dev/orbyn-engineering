import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { holdFetch, wire } from "../../../../wire.test-support";
import { registerTerminal } from "../terminalControls";
import { TerminalInput } from "./TerminalInput";

// An idle thread of the mock service, which answers the runs and the cancel the editor sends.
const THREAD = "t-done";
const KEY = `${THREAD}:main`;
let mock: MockApi;
const prompts = () => wire().filter((call) => call.method === "POST" && call.path === `/api/threads/${THREAD}/runs`);
const cancels = () => wire().filter((call) => call.method === "POST" && /^\/api\/runs\/[^/]+\/cancel$/.test(call.path));
const write = vi.fn();
const clear = vi.fn();
let stop = () => undefined as void;

const setup = () => {
  useWorkspace.setState({
    threads: { [THREAD]: { id: THREAD, project_id: "p-app", engine: "claude", model: "Sonnet", active_run: null } },
    engines: { data: [{ id: "claude", name: "Claude", installed: true, auth: "logged_in" }] },
  } as never);
  render(<TerminalInput threadId={THREAD} keyOf={KEY} />);
  return { field: screen.getByLabelText("Terminal input") as HTMLTextAreaElement, user: userEvent.setup() };
};

const chip = () => document.querySelector(".term-input-chip");
const modeButton = (name: string) => within(screen.getByRole("group", { name: "Where Enter sends the line" })).getByRole("button", { name });
const clearHint = () => (/mac/i.test(navigator.platform) ? "⌘K Clear" : "Ctrl+K Clear");
const hintRuns = () => `↵ Run · ${clearHint()}`;
const hintSends = () => `↵ Send · ${clearHint()}`;

beforeEach(() => {
  write.mockReset();
  clear.mockReset();
  // A long step keeps the run the editor starts alive, so Undo has a run to stop.
  mock = installMockFetch({ stepMs: 60_000 });
  useUi.setState({ toasts: [] });
  useConnection.setState({ offline: false, serviceDown: false });
  stop = registerTerminal(KEY, { write, clear, interrupt: vi.fn(), output: () => "", find: vi.fn(), onResults: () => () => undefined });
});
afterEach(() => {
  stop();
  vi.unstubAllGlobals();
});

describe("plain English in the terminal input", () => {
  it("english-shell: Shell mode says the line runs in the shell as typed, and Ctrl+/ flips the switch", async () => {
    const { field, user } = setup();
    // The empty line: the placeholder, the History button, the decision line and the key hints.
    expect(field).toHaveAttribute("placeholder", "Type a command, or ask a question");
    expect(screen.getByRole("button", { name: /History/ })).toBeTruthy();
    expect(screen.getByText("Runs in the shell only — not sent to an engine.")).toBeTruthy();
    expect(screen.getByText(hintRuns())).toBeTruthy();
    expect(["Suggest", "Shell", "Engine"].map((name) => modeButton(name).getAttribute("aria-pressed"))).toEqual(["true", "false", "false"]);
    // Ctrl+/ moves the switch on: Suggest, then Shell.
    fireEvent.keyDown(field, { key: "/", ctrlKey: true });
    expect(["Suggest", "Shell", "Engine"].map((name) => modeButton(name).getAttribute("aria-pressed"))).toEqual(["false", "true", "false"]);
    // A sentence in Shell mode is not offered to the engine: the note says so and Enter runs it as typed.
    await user.type(field, "why is it slow?");
    expect(screen.getByText("Runs in the shell only — not sent to Claude.")).toBeTruthy();
    expect(chip()).toBeNull();
    expect(document.querySelector(".term-input-prompt")).toHaveTextContent("$");
    await user.keyboard("{Enter}");
    expect(write).toHaveBeenCalledExactlyOnceWith("why is it slow?\r");
    expect(prompts()).toHaveLength(0);
  });

  it("english-engine: Engine mode sends the sentence to the thread's engine as a prompt and runs nothing in the shell", async () => {
    const { field, user } = setup();
    await user.click(modeButton("Engine"));
    expect(modeButton("Engine")).toHaveAttribute("aria-pressed", "true");
    await user.type(field, "why does the npm test fail on the redirect test?");
    expect(chip()).toHaveTextContent("Prompt to Claude");
    expect(screen.getByText("Sending as a prompt to Claude (Sonnet). No command runs in the shell.")).toBeTruthy();
    expect(screen.getByText(hintSends())).toBeTruthy();
    // The sentence is set with a sparkle in place of the prompt character.
    expect(document.querySelector(".term-input-edit")).toHaveAttribute("data-engine", "true");
    expect(document.querySelector(".term-input-prompt svg")).not.toBeNull();
    expect(document.querySelector(".term-input-prompt")).not.toHaveTextContent("$");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(prompts()).toHaveLength(1));
    expect(prompts()[0]?.body).toEqual({ prompt: "why does the npm test fail on the redirect test?", purpose: "terminal_proposal" });
    expect(write).not.toHaveBeenCalled();
    expect(field.value).toBe("");
  });

  it("english-detected: Suggest reads a question as it is typed, says so under the line, and Enter confirms and sends it", async () => {
    const { field, user } = setup();
    await user.type(field, "why does the login test fail?");
    // The line stays as typed; the note under it says where Enter goes and how to keep it in the shell.
    expect(field.value).toBe("why does the login test fail?");
    expect(screen.getByText("Reads like a question. Enter sends it as a prompt to Claude (Sonnet); Esc keeps it in the shell.")).toBeTruthy();
    expect(chip()).toHaveTextContent("Prompt to Claude");
    expect(screen.getByText(hintSends())).toBeTruthy();
    expect(prompts()).toHaveLength(0);
    await user.keyboard("{Enter}");
    await waitFor(() => expect(prompts()).toHaveLength(1));
    expect(prompts()[0]?.body).toEqual({ prompt: "why does the login test fail?", purpose: "terminal_proposal" });
    expect(write).not.toHaveBeenCalled();
    expect(await screen.findByText("Sent to Claude as a prompt. Undo stops the run that started.")).toBeTruthy();
  });

  it("english-undo: Cmd+Z takes the sent sentence back like Undo, stops the run and puts the text in the line", async () => {
    const { field, user } = setup();
    await user.type(field, "list the files that changed since main?{Enter}");
    await waitFor(() => expect(prompts()).toHaveLength(1));
    // The bar sits with the line, names where the sentence went and offers Undo.
    expect(await screen.findByText("Sent to Claude as a prompt. Undo stops the run that started.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
    expect(field.value).toBe("");
    const runId = mock.threads.find((thread) => thread.id === THREAD)?.active_run?.id;
    fireEvent.keyDown(field, { key: "z", metaKey: true });
    await waitFor(() => expect(cancels().map((call) => call.path)).toEqual([`/api/runs/${runId}/cancel`]));
    await waitFor(() => expect(field.value).toBe("list the files that changed since main?"));
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("x-chat-suggest: offers one-click routing on the plain English suggestion chip vs Keep in shell, never auto-sending a shell command", async () => {
    const { field, user } = setup();
    await user.type(field, "git status");
    expect(chip()).toBeNull();
    expect(screen.queryByRole("button", { name: "Keep in shell" })).toBeNull();

    await user.clear(field);
    await user.type(field, "why does the login test fail?");
    const suggestChip = screen.getByRole("button", { name: "Prompt to Claude" });
    expect(suggestChip).toHaveClass("term-input-chip");
    expect(screen.getByRole("button", { name: "Keep in shell" })).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Keep in shell" }));
    expect(chip()).toBeNull();
    expect(prompts()).toHaveLength(0);

    await user.clear(field);
    await user.type(field, "explain why login redirects home?");
    await user.click(screen.getByRole("button", { name: "Prompt to Claude" }));
    await waitFor(() => expect(prompts()).toHaveLength(1));
    expect(prompts()[0]?.body).toEqual({ prompt: "explain why login redirects home?", purpose: "terminal_proposal" });
    expect(write).not.toHaveBeenCalled();
  });

  it("clears the terminal with Cmd+K on macOS and Ctrl+K elsewhere", () => {
    const platform = vi.spyOn(navigator, "platform", "get");
    platform.mockReturnValue("MacIntel");
    const first = setup();
    expect(screen.getByText("↵ Run · ⌘K Clear")).toBeTruthy();
    fireEvent.keyDown(first.field, { key: "k", metaKey: true });
    expect(clear).toHaveBeenCalledTimes(1);
    cleanup();

    platform.mockReturnValue("Win32");
    const second = setup();
    expect(screen.getByText("↵ Run · Ctrl+K Clear")).toBeTruthy();
    fireEvent.keyDown(second.field, { key: "k", ctrlKey: true });
    expect(clear).toHaveBeenCalledTimes(2);
    platform.mockRestore();
  });
});

describe("UX-681: forward Tab reaches recovery actions and exits editing without losing draft", () => {
  const DRAFT = "Why is the sample blue?";

  const mountWithAfter = (over: { auth?: "logged_in" | "logged_out"; signIn?: string | null; offline?: boolean } = {}) => {
    useConnection.setState({ offline: over.offline ?? false, serviceDown: false });
    useWorkspace.setState({
      threads: {
        [THREAD]: { id: THREAD, project_id: "p-app", engine: "claude", model: "Sonnet", active_run: null },
      },
      engines: { data: [{ id: "claude", name: "Claude", installed: true, auth: over.auth ?? "logged_in", sign_in_command: over.signIn === undefined ? "claude login" : over.signIn }] },
    } as never);
    render(
      <>
        <TerminalInput threadId={THREAD} keyOf={KEY} />
        <button type="button">After editor</button>
      </>,
    );
    const field = screen.getByLabelText("Terminal input") as HTMLTextAreaElement;
    return {
      field,
      root: field.closest(".term-input")!,
      after: screen.getByRole("button", { name: "After editor" }),
      user: userEvent.setup(),
    };
  };

  it("moves forward with Tab to Keep in shell on a suggested prompt and preserves the draft", async () => {
    const { field, root, after, user } = mountWithAfter();
    await user.type(field, DRAFT);
    expect(root).toHaveAttribute("data-target", "engine");
    expect(screen.queryByRole("listbox", { name: "Completions" })).toBeNull();

    await user.tab();

    const keep = screen.getByRole("button", { name: "Keep in shell" });
    expect(keep).toHaveFocus();
    expect(field.value).toBe(DRAFT);
    expect(screen.queryByText(/No suggestions/)).toBeNull();
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();

    // Reverse Tab returns to the editor and activating Keep in shell preserves the draft.
    await user.tab({ shift: true });
    expect(field).toHaveFocus();
    await user.tab();
    await user.keyboard("{Enter}");
    expect(root).toHaveAttribute("data-target", "shell");
    expect(field).toHaveFocus();
    expect(field.value).toBe(DRAFT);

    // After Keep in shell, place caret at end of draft: first Tab checks completion once, second Tab dismisses no-match and exits forward.
    field.setSelectionRange(DRAFT.length, DRAFT.length);
    fireEvent.select(field);
    await user.tab();
    expect(screen.getByText("No suggestions for “blue?”.")).toBeVisible();
    expect(field).toHaveFocus();
    await user.tab();
    expect(screen.queryByText(/No suggestions/)).toBeNull();
    expect(after).toHaveFocus();
    expect(field.value).toBe(DRAFT);
    expect(prompts()).toHaveLength(0);
  });

  it("moves forward with Tab to Try again when offline, including after Escape dismissal, while preserving the draft", async () => {
    const { field, root, user } = mountWithAfter({ offline: true });
    await user.type(field, DRAFT);
    expect(root).toHaveAttribute("data-target", "blocked");

    await user.tab();

    const tryAgain = screen.getByRole("button", { name: "Try again" });
    expect(tryAgain).toHaveFocus();
    expect(field.value).toBe(DRAFT);
    expect(screen.queryByText(/No suggestions/)).toBeNull();

    await user.tab({ shift: true });
    expect(field).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(field).toHaveFocus();
    await user.tab();
    expect(tryAgain).toHaveFocus();
    expect(field.value).toBe(DRAFT);

    await user.tab();
    expect(screen.getByRole("button", { name: "Run in the shell instead" })).toHaveFocus();
    expect(field.value).toBe(DRAFT);
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
  });

  it.each([
    { label: "link", signIn: null, role: "link" as const },
    { label: "button", signIn: "claude login", role: "button" as const },
  ])("moves forward with Tab to the Sign in $label when signed out, including after Escape dismissal", async ({ signIn, role }) => {
    const { field, root, user } = mountWithAfter({ auth: "logged_out", signIn });
    await user.type(field, DRAFT);
    expect(root).toHaveAttribute("data-target", "blocked");

    await user.tab();

    const signInControl = screen.getByRole(role, { name: "Sign in" });
    expect(signInControl).toHaveFocus();
    expect(field.value).toBe(DRAFT);
    expect(screen.queryByText(/No suggestions/)).toBeNull();

    await user.tab({ shift: true });
    expect(field).toHaveFocus();
    await user.keyboard("{Escape}");
    await user.tab();
    expect(signInControl).toHaveFocus();
    expect(field.value).toBe(DRAFT);

    await user.tab();
    expect(screen.getByRole("button", { name: "Run in the shell instead" })).toHaveFocus();
    expect(field.value).toBe(DRAFT);
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
  });

  it("exits forward with Tab in explicit Engine mode and while a long paste is held, without opening shell completions", async () => {
    const { field, root, after, user } = mountWithAfter();
    await user.click(screen.getByRole("button", { name: "Engine" }));
    await user.type(field, "git status");
    expect(root).toHaveAttribute("data-target", "engine");
    expect(screen.queryByRole("listbox", { name: "Completions" })).toBeNull();

    await user.tab();
    expect(after).toHaveFocus();
    expect(field.value).toBe("git status");
    expect(screen.queryByText(/No suggestions/)).toBeNull();

    // Blocked Engine mode on a command-like line also skips shell completion and reaches Try again.
    act(() => useConnection.setState({ offline: true }));
    field.focus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
    expect(screen.queryByRole("listbox", { name: "Completions" })).toBeNull();
    expect(field.value).toBe("git status");

    // Held paste review with typed text in the editor does not trap Tab either.
    act(() => useConnection.setState({ offline: false }));
    await user.click(screen.getByRole("button", { name: "Suggest" }));
    await user.clear(field);
    fireEvent.paste(field, { clipboardData: { getData: () => "a\nb\nc\nd\ne" } });
    await user.type(field, "note");
    await user.tab();
    expect(after).toHaveFocus();
    expect(field.value).toBe("note");
    expect(screen.getByText(/Pasted 5 lines/)).toBeVisible();
  });

  it("preserves Tab completion in shell routing when completions are available", async () => {
    const { field, root, after, user } = mountWithAfter();
    await user.type(field, "git ch");
    expect(root).toHaveAttribute("data-target", "shell");
    expect(screen.getByRole("listbox", { name: "Completions" })).toBeVisible();

    await user.tab();
    expect(field).toHaveFocus();
    expect(field.value).toBe("git checkout ");
    expect(screen.queryByRole("listbox", { name: "Completions" })).toBeNull();
    expect(after).not.toHaveFocus();

    // Modifier chords on Tab are not swallowed as shell completion.
    await user.clear(field);
    await user.type(field, "zzq");
    fireEvent.keyDown(field, { key: "Tab", ctrlKey: true });
    fireEvent.keyDown(field, { key: "Tab", altKey: true });
    fireEvent.keyDown(field, { key: "Tab", metaKey: true });
    expect(screen.queryByText(/No suggestions/)).toBeNull();

    // Explicit Tab on a trailing space opens available subcommands and inserts the first on the next Tab.
    await user.clear(field);
    await user.type(field, "git ");
    await user.tab();
    expect(field).toHaveFocus();
    expect(screen.getByRole("listbox", { name: "Completions" })).toBeVisible();
    await user.tab();
    expect(field).toHaveFocus();
    expect(field.value).toBe("git status ");
  });
});

describe("UX-682: explicit mode changes reconcile keepInShell while preserving secret protection", () => {
  it("reconciles Keep in shell when switching to Engine by button without submitting", async () => {
    const { field, user } = setup();
    const root = field.closest(".term-input")!;
    await user.type(field, "why is the test flaky?");
    expect(root).toHaveAttribute("data-target", "engine");

    await user.click(screen.getByRole("button", { name: "Keep in shell" }));
    expect(root).toHaveAttribute("data-target", "shell");
    expect(modeButton("Suggest")).toHaveAttribute("aria-pressed", "true");

    await user.click(modeButton("Engine"));
    expect(modeButton("Engine")).toHaveAttribute("aria-pressed", "true");
    expect(root).toHaveAttribute("data-target", "engine");
    expect(chip()).toHaveTextContent("Prompt to Claude");

    // Switching back to Suggest does not retain the cleared Keep in shell override.
    await user.click(modeButton("Suggest"));
    expect(modeButton("Suggest")).toHaveAttribute("aria-pressed", "true");
    expect(root).toHaveAttribute("data-target", "engine");
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
  });

  it("reconciles Escape override when cycling to Engine via Ctrl+/ and Cmd+/", async () => {
    const { field, user } = setup();
    const root = field.closest(".term-input")!;
    await user.type(field, "why is the test flaky?");
    await user.keyboard("{Escape}");
    expect(root).toHaveAttribute("data-target", "shell");

    fireEvent.keyDown(field, { key: "/", ctrlKey: true });
    expect(modeButton("Shell")).toHaveAttribute("aria-pressed", "true");
    expect(root).toHaveAttribute("data-target", "shell");

    fireEvent.keyDown(field, { key: "/", ctrlKey: true });
    expect(modeButton("Engine")).toHaveAttribute("aria-pressed", "true");
    expect(root).toHaveAttribute("data-target", "engine");

    // Cmd+/ cycles back to Suggest without resurrecting the cleared Escape override.
    fireEvent.keyDown(field, { key: "/", metaKey: true });
    expect(modeButton("Suggest")).toHaveAttribute("aria-pressed", "true");
    expect(root).toHaveAttribute("data-target", "engine");

    // Repeat Escape -> Cmd+/ -> Cmd+/ path to Engine.
    await user.keyboard("{Escape}");
    expect(root).toHaveAttribute("data-target", "shell");
    fireEvent.keyDown(field, { key: "/", metaKey: true });
    fireEvent.keyDown(field, { key: "/", metaKey: true });
    expect(modeButton("Engine")).toHaveAttribute("aria-pressed", "true");
    expect(root).toHaveAttribute("data-target", "engine");
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
  });

  it("preserves secret protection when switching from Keep in shell to Engine", async () => {
    const { field, user } = setup();
    const root = field.closest(".term-input")!;
    await user.type(field, "why is this failing?");
    await user.click(screen.getByRole("button", { name: "Keep in shell" }));
    expect(root).toHaveAttribute("data-target", "shell");

    // Paste a 5-line secret payload while Keep in shell is active, then switch to Engine.
    fireEvent.paste(field, { clipboardData: { getData: () => "line 1\nline 2\nline 3\nline 4\nexport OPENAI_API_KEY=abc123" } });
    await user.click(modeButton("Engine"));
    expect(modeButton("Engine")).toHaveAttribute("aria-pressed", "true");
    expect(root).toHaveAttribute("data-target", "blocked");
    expect(screen.getByText(/Looks like a secret/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Run in the shell instead" })).toBeNull();
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
  });
});

describe("UX-683: Try again revalidates draft, mode, and paste review after refresh", () => {
  const installRejectingPromptSpy = (opts: { holdRefresh?: boolean } = {}) => {
    const service = fetch;
    const promptSpy = vi.fn();
    let releaseRefresh: () => void = () => undefined;
    let markEnginesReturned: () => void = () => undefined;
    const refreshGate = new Promise<void>((resolve) => { releaseRefresh = resolve; });
    const enginesReturned = new Promise<void>((resolve) => { markEnginesReturned = resolve; });
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      const path = String(url);
      if (path === `/api/threads/${THREAD}/runs` && (init?.method ?? "GET") === "POST") {
        promptSpy(url, init);
        return new Response(JSON.stringify({ message: "rejected by spy" }), { status: 500, headers: { "Content-Type": "application/json" } });
      }
      if (path === "/api/engines/refresh") {
        if (opts.holdRefresh) await refreshGate;
        useConnection.setState({ offline: false });
        return service(url, init);
      }
      if (path === "/api/engines" && (init?.method ?? "GET") === "GET") {
        const reply = await service(url, init);
        markEnginesReturned();
        return reply;
      }
      return service(url, init);
    }));
    const settleAfterRefresh = async () => {
      await act(async () => {
        await enginesReturned;
        for (let step = 0; step < 10; step += 1) await Promise.resolve();
      });
    };
    return { promptSpy, releaseRefresh, settleAfterRefresh };
  };

  it("does not dispatch five unreviewed pasted lines on Try again and opens paste review instead", async () => {
    useConnection.setState({ offline: true });
    const { promptSpy } = installRejectingPromptSpy();
    const { field, user } = setup();
    const fiveLines = [
      "why is the first line slow?",
      "why is the second line slow?",
      "why is the third line slow?",
      "why is the fourth line slow?",
      "why is the fifth line slow?",
    ].join("\n");
    fireEvent.paste(field, { clipboardData: { getData: () => fiveLines } });
    expect(screen.getByText(/Pasted 5 lines/)).toBeVisible();
    expect(screen.queryByText("Press Enter again to run all of it.")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Try again" }));

    expect(await screen.findByText("Press Enter again to run all of it.")).toBeVisible();
    expect(screen.getByText(/why is the fifth line slow\?/)).toBeVisible();
    expect(promptSpy).not.toHaveBeenCalled();
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
  });

  it("stops dispatch when switching to Shell via the Shell button during refresh", async () => {
    useConnection.setState({ offline: true });
    const { promptSpy, releaseRefresh, settleAfterRefresh } = installRejectingPromptSpy({ holdRefresh: true });
    const { field, user } = setup();
    await user.type(field, "why is it slow?");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await user.click(modeButton("Shell"));
    expect(modeButton("Shell")).toHaveAttribute("aria-pressed", "true");
    releaseRefresh();
    await settleAfterRefresh();
    expect(wire().some((call) => call.path === "/api/engines")).toBe(true);
    expect(promptSpy).not.toHaveBeenCalled();
    expect(write).not.toHaveBeenCalled();
  });

  it("stops dispatch when clicking Run in the shell instead during refresh", async () => {
    useConnection.setState({ offline: true });
    const { promptSpy, releaseRefresh, settleAfterRefresh } = installRejectingPromptSpy({ holdRefresh: true });
    const { field, user } = setup();
    await user.type(field, "why is it slow?");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await user.click(screen.getByRole("button", { name: "Run in the shell instead" }));
    expect(modeButton("Shell")).toHaveAttribute("aria-pressed", "true");
    releaseRefresh();
    await settleAfterRefresh();
    expect(wire().some((call) => call.path === "/api/engines")).toBe(true);
    expect(promptSpy).not.toHaveBeenCalled();
    expect(write).not.toHaveBeenCalled();
  });

  it("stops dispatch when editing the draft during refresh while still syncing engines", async () => {
    useConnection.setState({ offline: true });
    const { promptSpy, releaseRefresh, settleAfterRefresh } = installRejectingPromptSpy({ holdRefresh: true });
    const { field, user } = setup();
    await user.type(field, "why is it slow?");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await user.type(field, " really?");
    releaseRefresh();
    await settleAfterRefresh();
    expect(wire().some((call) => call.path === "/api/engines")).toBe(true);
    expect(promptSpy).not.toHaveBeenCalled();
    expect(field.value).toBe("why is it slow? really?");
    expect(write).not.toHaveBeenCalled();
  });

  it("dispatches an unchanged draft once when refresh makes the engine reachable", async () => {
    useConnection.setState({ offline: true });
    const { promptSpy, releaseRefresh } = installRejectingPromptSpy({ holdRefresh: true });
    const { field, user } = setup();
    await user.type(field, "why is it slow?");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    releaseRefresh();
    await waitFor(() => expect(promptSpy).toHaveBeenCalledTimes(1));
    expect(prompts()[0]?.body).toEqual({ prompt: "why is it slow?", purpose: "terminal_proposal" });
    expect(write).not.toHaveBeenCalled();
  });

  it("ignores refresh completion after unmount without dispatching", async () => {
    useConnection.setState({ offline: true });
    const held = holdFetch("POST", "/api/engines/refresh");
    const { field, user } = setup();
    await user.type(field, "why is it slow?");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    cleanup();
    useConnection.setState({ offline: false });
    held.release();
    await act(async () => {
      for (let step = 0; step < 10; step += 1) await Promise.resolve();
    });
    expect(wire().some((call) => call.path === "/api/engines")).toBe(false);
    expect(prompts()).toHaveLength(0);
    expect(write).not.toHaveBeenCalled();
  });
});
