import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wire } from "../../../../wire.test-support";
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
    expect(screen.getByText("Runs in the shell as typed. Nothing is sent to the engine.")).toBeTruthy();
    expect(screen.getByText(hintRuns())).toBeTruthy();
    expect(["Suggest", "Shell", "Engine"].map((name) => modeButton(name).getAttribute("aria-pressed"))).toEqual(["true", "false", "false"]);
    // Ctrl+/ moves the switch on: Suggest, then Shell.
    fireEvent.keyDown(field, { key: "/", ctrlKey: true });
    expect(["Suggest", "Shell", "Engine"].map((name) => modeButton(name).getAttribute("aria-pressed"))).toEqual(["false", "true", "false"]);
    // A sentence in Shell mode is not offered to the engine: the note says so and Enter runs it as typed.
    await user.type(field, "why is it slow?");
    expect(screen.getByText("Runs in the shell as typed. Nothing is sent to Claude.")).toBeTruthy();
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
