import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { holdFetch, wire } from "../../../wire.test-support";
import type { TerminalInfo } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { setBlocksApi, type CommandBlock } from "./blocks/blocksContract";
import { TerminalDrawerBody } from "./TerminalDrawerBody";
import { registerTerminal, terminalKey } from "./terminalControls";

vi.mock("./TerminalPanel", () => ({ TerminalPanel: ({ terminalId, autoFocus }: { terminalId?: string; autoFocus?: boolean }) => <div data-autofocus={autoFocus ? "yes" : "no"}>Output of {terminalId ?? "main"}</div> }));

let mock: MockApi;
const blockReads = () => wire().filter((call) => /\/terminals\/t2\/blocks$/.test(call.path));
const opened = () => wire().filter((call) => call.method === "POST" && call.path === "/api/threads/th/terminals?browser=true").map((call) => call.body);
const terminal: TerminalInfo = { id: "t2", thread_id: "th", title: "npm test", group: "g2", direction: null, alive: false, exit_code: 0, clients: 1, script: null, created_at: new Date().toISOString() };
const block: CommandBlock = {
  id: "b1", command: "npm test", started_at: new Date(Date.now() - 5000).toISOString(), ended_at: new Date().toISOString(), exit_code: 0, cwd: null,
  output_bytes: 3, truncated: false, dropped_lines: 0, fullscreen: false,
};
const controls = () => ({ clear: vi.fn(), write: vi.fn(), interrupt: vi.fn(), output: () => "", find: vi.fn(), onResults: () => () => undefined });

beforeEach(() => {
  mock = installMockFetch();
  mock.terminals.seed("th", [terminal]);
  useComposerChips.setState({ chips: {} });
  useUi.setState({ terminalOpen: true, toasts: [] });
  useConnection.setState({ offline: false, serviceDown: false });
});
afterEach(() => {
  setBlocksApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("command blocks in the drawer", () => {
  it("leaves the terminal unchanged when the service answers an empty list", async () => {
    mock.terminals.setBlocks("th", "t2", []);
    setBlocksApi(null);
    const user = userEvent.setup();
    const { container } = render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);

    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    await waitFor(() => expect(blockReads()).not.toHaveLength(0));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(blockReads()[0]?.path).toBe("/api/threads/th/terminals/t2/blocks");
    expect(screen.getByText("Output of t2")).toBeInTheDocument();
    expect(container.querySelector(".cb-list")).toBeNull();
    expect(screen.queryByRole("group", { name: "Command blocks" })).not.toBeInTheDocument();
    expect(screen.queryByText("Run a command to see output blocks here.")).not.toBeInTheDocument();
    expect(screen.queryByText("Couldn't read this terminal's blocks.")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
    expect(useUi.getState().toasts).toEqual([]);
  });

  it("shows the first command of a terminal that answered an empty list, by reading again while idle", async () => {
    mock.terminals.setBlocks("th", "t2", [], {});
    setBlocksApi(null);
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);

    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    await waitFor(() => expect(blockReads()).toHaveLength(1));
    expect(screen.queryByRole("group", { name: "Command blocks" })).not.toBeInTheDocument();

    // The command ran after that first read.
    mock.terminals.setBlocks("th", "t2", [block], { b1: "ok\n" });
    // Real time on purpose: the idle re-read runs on the drawer's own interval, which this wait spans (the timeout is its upper bound).
    await waitFor(() => expect(blockReads().length).toBeGreaterThan(1), { timeout: 7000 });
    expect(await screen.findByRole("group", { name: "Command blocks" })).toBeInTheDocument();
  }, 12000);

  it("reads the first terminal's blocks too when the service does not list it as a tab", async () => {
    mock.terminals.seed("th", []);
    mock.terminals.setBlocks("th", "main", [block], { b1: "ok\n" });
    setBlocksApi(null);
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    expect(await screen.findByRole("group", { name: "Command npm test" })).toBeInTheDocument();
    expect(wire().filter((call) => /\/terminals\/main\/blocks$/.test(call.path)).length).toBeGreaterThan(0);
  });

  it("draws the blocks of the shown terminal, and Run again types the line into that terminal's input without a newline", async () => {
    mock.terminals.setBlocks("th", "t2", [block], { b1: "ok\n" });
    setBlocksApi(null);
    const mine = controls();
    const other = controls();
    const stop = [registerTerminal(terminalKey("th", "t2"), mine), registerTerminal(terminalKey("th", undefined), other)];
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    await user.click(await screen.findByRole("button", { name: "Run again" }));
    expect(blockReads()[0]?.path).toBe("/api/threads/th/terminals/t2/blocks");
    expect(mine.write).toHaveBeenCalledTimes(1);
    expect(mine.write).toHaveBeenCalledWith("npm test");
    expect(other.write).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.getByText("ok")).toBeInTheDocument());
    stop.forEach((off) => off());
  });

  it("offers no Run again in Watch only, where the terminal takes no input", async () => {
    mock.terminals.setBlocks("th", "t2", [block], { b1: "" });
    setBlocksApi(null);
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    await user.click(screen.getByRole("button", { name: "Watch only" }));
    await user.click(screen.getByRole("button", { name: "More" }));
    expect(screen.getByRole("menuitem", { name: "Run again in a new tab" })).toBeDisabled();
    expect(opened()).toEqual([]);
  });

  it("opens exactly one new terminal, selects and focuses it, and leaves the command in its input with no newline", async () => {
    mock.terminals.setBlocks("th", "t2", [block], { b1: "ok\n" });
    setBlocksApi(null);
    const old = controls();
    const made = controls();
    const stop = [registerTerminal(terminalKey("th", "t2"), old), registerTerminal(terminalKey("th", "t-new1"), made)];
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    await user.click(await screen.findByRole("button", { name: "Run again in a new tab" }));
    await waitFor(() => expect(opened()).toEqual([{}]));
    expect(await screen.findByRole("tab", { name: "zsh 1" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText("Output of t-new1")).toHaveAttribute("data-autofocus", "yes");
    expect(made.write).toHaveBeenCalledExactlyOnceWith("npm test");
    expect(old.write).not.toHaveBeenCalled();
    stop.forEach((off) => off());
  });

  it("leaves no wait behind when the drawer goes while the new tab is still opening", async () => {
    mock.terminals.setBlocks("th", "t2", [block], { b1: "ok\n" });
    setBlocksApi(null);
    const made = { ...controls(), writeWhenReady: vi.fn() };
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const user = userEvent.setup();
    const { unmount } = render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    const slow = holdFetch("POST", "/api/threads/th/terminals?browser=true");
    await user.click(await screen.findByRole("button", { name: "Run again in a new tab" }));
    expect(opened()).toHaveLength(1);
    unmount();
    await act(async () => {
      slow.release();
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    // A wait left by the tab that opened after the drawer went would type as soon as its controls register.
    const stop = registerTerminal(terminalKey("th", "t-new1"), made);
    expect(made.writeWhenReady).not.toHaveBeenCalled();
    expect(made.write).not.toHaveBeenCalled();
    expect(error).not.toHaveBeenCalled();
    expect(warn).not.toHaveBeenCalled();
    stop();
  });

  it("opens no tab and writes nothing for a running block or a command the line refuses", async () => {
    const running: CommandBlock = { ...block, id: "b-run", command: "npm run dev", ended_at: null, exit_code: null };
    const refused: CommandBlock = { ...block, id: "b-refused", command: "ls\nrm -rf x" };
    mock.terminals.setBlocks("th", "t2", [running, refused], {});
    setBlocksApi(null);
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    for (const command of ["npm run dev", "ls rm -rf x"]) {
      const card = screen.getByRole("group", { name: `Command ${command}` });
      await user.click(within(card).getByRole("button", { name: "More" }));
      expect(screen.getByRole("menuitem", { name: "Run again in a new tab" })).toBeDisabled();
      await user.keyboard("{Escape}");
      await waitFor(() => expect(screen.queryByRole("menuitem", { name: "Run again in a new tab" })).not.toBeInTheDocument());
    }
    expect(opened()).toEqual([]);
  });

  it("says why the tab could not open once, writes nothing and leaves the shown tab selected", async () => {
    mock.terminals.setBlocks("th", "t2", [block], { b1: "ok\n" });
    mock.fail("/api/threads/th/terminals", 1, 409, "too_many_terminals", "A thread can hold 32 terminals.", "POST");
    setBlocksApi(null);
    const mine = controls();
    const stop = registerTerminal(terminalKey("th", "t2"), mine);
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    await user.click(await screen.findByRole("button", { name: "Run again in a new tab" }));
    await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't do that. A thread can hold 32 terminals."]));
    expect(screen.getByRole("tab", { name: /npm test/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("tab", { name: "zsh 1" })).not.toBeInTheDocument();
    expect(mine.write).not.toHaveBeenCalled();
    stop();
  });

  it("opens one tab for a double click", async () => {
    mock.terminals.setBlocks("th", "t2", [block], { b1: "ok\n" });
    setBlocksApi(null);
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
    await user.click(await screen.findByRole("tab", { name: /npm test/ }));
    const slow = holdFetch("POST", "/api/threads/th/terminals?browser=true");
    await user.dblClick(screen.getByRole("button", { name: "Run again in a new tab" }));
    expect(opened()).toHaveLength(1);
    await act(async () => slow.release());
    await screen.findByRole("tab", { name: "zsh 1" });
    expect(opened()).toHaveLength(1);
  });
});
