import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, NETWORK_ERROR, api } from "../../../api/client";
import type { EngineModels, EngineStatus, Run, Thread } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { setViewportWidth } from "../../../test-support";
import { setCursorThreadApi } from "../../cursorthread";
import { createCursorThreadMock } from "../../../../mock/cursorThread";
import { Composer } from "./Composer";

// An engine that never asks before acting, as the service words its list (a guess until the service slice merges). No test names it.
const cursor = {
  id: "cursor", name: "Cursor", installed: true,
  capabilities: { managed: true, permission_modes: ["no_approvals"], approvals: false, skill_delivery: [] },
} as unknown as EngineStatus;
const kiro = {
  id: "kiro", name: "Kiro", installed: true,
  capabilities: { managed: false, permission_modes: ["no_approvals"], approvals: false, skill_delivery: [] },
} as unknown as EngineStatus;
const thread: Thread = {
  id: "t1", project_id: "p", title: "Thread", engine: "cursor", model: "auto", cwd: "/r", worktree: null, skill_profile: null,
  scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "",
  lifecycle: { permission_mode: "auto" },
} as unknown as Thread;
const catalog: EngineModels = { engine: "cursor", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "auto", label: "Auto", description: null, is_default: true, custom: false, options: [] }], options: [], agents: [], output_styles: [] };
const kiroCatalog: EngineModels = { ...catalog, engine: "kiro" };

const refusal = (code: string, message = "No.") => new ApiFailure(code, message, 409);
const field = () => screen.getByRole("textbox");

beforeEach(() => {
  useUi.setState({ drafts: { t1: "Run the tests." } });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false }, engines: { data: [cursor], error: null, loading: false } });
  useModelStore.setState({ byEngine: { cursor: catalog }, loading: {}, errors: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockResolvedValue(catalog);
});
afterEach(() => {
  setCursorThreadApi(null);
  vi.restoreAllMocks();
});

const setup = () => render(<Composer thread={thread} engine={cursor} showContext />);

describe("the first-run notice", () => {
  it("draws the notice on engine_notice_required, dims Send and keeps the message", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_notice_required"));
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Before the first Cursor run" });
    expect(card).toHaveTextContent("Cursor does not ask before acting. Its own sandbox applies.");
    expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expect(start).toHaveBeenCalledTimes(1);
  });

  it("Continue is one write, even when pressed twice, then the message goes out and the card is gone", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValueOnce(refusal("engine_notice_required")).mockResolvedValue({ id: "r1" } as Run);
    const mock = createCursorThreadMock({ delayMs: 20 });
    setCursorThreadApi(mock);
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const go = await screen.findByRole("button", { name: "Continue" });
    fireEvent.click(go);
    fireEvent.click(go);
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    // The notice is once per project: the thread's project id goes with it.
    expect(mock.writes.acknowledge).toEqual([{ project_id: "p", engine: "cursor" }]);
    expect(screen.queryByRole("group", { name: "Before the first Cursor run" })).toBeNull();
    expect(start.mock.calls[1]?.[1]).toBe("Run the tests.");
  });

  it("keeps the card and the message when the write fails, and says so", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_notice_required"));
    setCursorThreadApi({
      notice: async () => ({ engine: "cursor", project_id: "p", acknowledged: false, acknowledged_at: null }),
      acknowledge: async () => { throw new Error("The service refused the write."); },
      sendWithoutApprovals: async () => { throw new Error("The service refused the write."); },
    });
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't save that. The service refused the write. Your message is kept.");
    expect(screen.getByRole("group", { name: "Before the first Cursor run" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
    expect(field()).toHaveValue("Run the tests.");
  });

  it("Choose another engine opens the model picker and the card steps aside, and comes back if it closes with the engine still chosen", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_notice_required"));
    const user = userEvent.setup();
    setup();
    await user.click(screen.getByRole("button", { name: "Send" }));
    await user.click(await screen.findByRole("button", { name: "Choose another engine" }));
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("group", { name: "Before the first Cursor run" })).toBeNull());
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull());
    expect(await screen.findByRole("group", { name: "Before the first Cursor run" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
  });
});

const refusedCard = () => screen.getByRole("group", { name: "Cursor can’t start in Supervised mode" });
const supervisedThread = { ...thread, lifecycle: { permission_mode: "supervised" } } as unknown as Thread;
const refuseFirst = (mode = "supervised") => {
  const saved = { ...thread, lifecycle: { permission_mode: mode } } as unknown as Thread;
  return render(<Composer thread={saved} engine={cursor} showContext />);
};

describe("a refused mode", () => {
  it("draws the card with the frame's words and both actions, dims Send, keeps the message and shows the saved mode dimmed", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused", "<img src=x onerror=alert(1)> Not here."));
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Cursor can’t start in Supervised mode" });
    expect(card).toHaveTextContent("Cursor does not ask before acting, so it can’t run where approvals are required.");
    expect(card).toHaveTextContent("Running without approvals applies to this thread only. Orbyn does not remember it.");
    expect(card.querySelector("img")).toBeNull();
    expect(screen.getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expect(screen.getByRole("button", { name: "Permissions: Supervised" })).toBeDisabled();
  });

  it("names Auto edits the way the frame does", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused", ""));
    refuseFirst("auto_edits");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("group", { name: "Cursor can’t start in Auto edits mode" })).toBeVisible();
  });

  it("Run this thread without approvals is one write for one turn, even pressed twice, and never touches the saved mode", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused", "x"));
    const patch = vi.spyOn(api, "patchThread");
    const mock = createCursorThreadMock({ delayMs: 20 });
    const send = vi.spyOn(mock, "sendWithoutApprovals");
    setCursorThreadApi(mock);
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const go = await screen.findByRole("button", { name: "Run this thread without approvals" });
    fireEvent.click(go);
    fireEvent.click(go);
    await waitFor(() => expect(field()).toHaveValue(""));
    expect(send).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalledWith("t1", { prompt: "Run the tests.", attachment_ids: [] });
    expect(mock.writes.override).toEqual(["t1"]);
    expect(start).toHaveBeenCalledTimes(1);
    expect(patch).not.toHaveBeenCalled();
    expect(screen.queryByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeNull();
  });

  it("keeps the card and the message when the one-turn write fails, and says so", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused", "x"));
    setCursorThreadApi(null);
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't start the run.");
    expect(refusedCard()).toBeVisible();
    expect(screen.getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(field()).toHaveValue("Run the tests.");
  });

  it("Choose another engine opens the picker, the card steps aside and returns if it closes with Cursor still chosen", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused", "x"));
    const user = userEvent.setup();
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await user.click(screen.getByRole("button", { name: "Send" }));
    await user.click(await screen.findByRole("button", { name: "Choose another engine" }));
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeNull());
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeVisible();
    expect(field()).toHaveValue("Run the tests.");
  });

  it("when the one-turn run also needs the notice, the notice card comes first and the refusal card returns after Continue", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused", "x"));
    const mock = createCursorThreadMock();
    vi.spyOn(mock, "sendWithoutApprovals").mockRejectedValueOnce(refusal("engine_notice_required"));
    setCursorThreadApi(mock);
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));
    expect(await screen.findByRole("group", { name: "Before the first Cursor run" })).toBeVisible();
    expect(screen.queryByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeVisible();
    expect(mock.writes.acknowledge).toEqual([{ project_id: "p", engine: "cursor" }]);
    expect(start).toHaveBeenCalledTimes(2);
    expect(field()).toHaveValue("Run the tests.");
  });

  it("another 409 or any other failure keeps the composer's own error line", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(new ApiFailure("thread_busy", "busy", 409));
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("A run started first.");
    expect(screen.queryByRole("group", { name: /can’t start/ })).toBeNull();
  });
});

describe("the one mode", () => {
  it("reads No approvals (Cursor), cannot be opened, and says why", async () => {
    setup();
    const pick = screen.getByRole("button", { name: "Permissions: No approvals (Cursor)" });
    expect(pick).toBeDisabled();
    expect(pick).toHaveAttribute("title", "Cursor does not ask before acting, so this thread has one mode.");
    await userEvent.click(pick);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

const kiroThread = (mode = "auto") => ({ ...thread, engine: "kiro", lifecycle: { permission_mode: mode } }) as unknown as Thread;
const setupKiro = (mode = "auto") => {
  useWorkspace.setState({ engines: { data: [kiro], error: null, loading: false } });
  useModelStore.setState({ byEngine: { kiro: kiroCatalog }, loading: {}, errors: {} });
  vi.spyOn(api, "models").mockResolvedValue(kiroCatalog);
  return render(<Composer thread={kiroThread(mode)} engine={kiro} showContext />);
};
const contextRow = () => document.querySelector(".composer-context");
const readCss = (rel: string) => readFileSync(join(process.cwd(), rel), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

function expectUnmanagedComposerChrome() {
  expect(contextRow()).toHaveTextContent("Unmanaged");
  expect(contextRow()).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
  const modelButton = screen.getByRole("button", { name: "Auto" });
  expect(within(modelButton).getByText("Unmanaged")).toBeVisible();
  expect(screen.queryByRole("button", { name: /^Profile:/ })).toBeNull();
  expect(screen.queryByRole("button", { name: /^Permissions:/ })).toBeNull();
}

function expectNarrowNoticeCss() {
  const noticeCss = readCss("src/features/cursorthread/cursorthread.css");
  const composerCss = readCss("src/styles/composer.css");
  const baseCss = readCss("src/styles/base.css");
  expect(noticeCss).toMatch(/\.ct-notice\s*\{[^}]*display:\s*flex/);
  expect(noticeCss).toMatch(/\.ct-notice-body\s*\{[^}]*flex:\s*1;[^}]*flex-direction:\s*column;[^}]*min-width:\s*0/);
  expect(noticeCss).toMatch(/\.ct-notice-actions\s*\{[^}]*flex-wrap:\s*wrap/);
  expect(composerCss).toMatch(/\.composer-context\s*\{[^}]*display:\s*flex;\s*justify-content:\s*space-between/);
  expect(composerCss).toMatch(/\.composer-context dl\s*\{[^}]*min-width:\s*0/);
  expect(baseCss).toMatch(/\.unmanaged-label\s*\{[^}]*flex:\s*none;[^}]*white-space:\s*nowrap/);
  expect(baseCss).toMatch(/\.unmanaged-note\s*\{[^}]*min-width:\s*0;[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis/);
}

describe("another engine Orbyn cannot gate", () => {
  it("draws the first-run notice with Orbyn's words, and no sandbox sentence", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_notice_required"));
    setupKiro();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Before the first Kiro run" });
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
    expect(card).not.toHaveTextContent(/sandbox/i);
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  });

  it("says the one mode in the composer context row and its hover reason", () => {
    setupKiro();
    expect(contextRow()).toHaveTextContent("Unmanaged");
    expect(contextRow()).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
    const label = contextRow()?.querySelector(".unmanaged-label");
    expect(label).toHaveAttribute("title", "Orbyn cannot ask before Kiro acts.");
    expect(screen.queryByRole("button", { name: /^Permissions:/ })).toBeNull();
  });

  it("draws a refused mode with Orbyn's words if the service ever sends one", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts. It can’t run where approvals are required.");
    expect(card).not.toHaveTextContent(/sandbox/i);
  });
});

describe("an engine that falls back instead", () => {
  it("shows no dimmed rows and no notice", async () => {
    const claude = { id: "claude", name: "Claude Code", installed: true, capabilities: { managed: true, permission_modes: ["supervised", "auto"], skill_delivery: [] } } as unknown as EngineStatus;
    useWorkspace.setState({ engines: { data: [claude], error: null, loading: false } });
    render(<Composer thread={{ ...thread, engine: "claude", model: null, lifecycle: { permission_mode: "supervised" } } as unknown as Thread} engine={claude} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Permissions: Supervised" }));
    expect(screen.queryByRole("menuitemradio", { name: "Auto-accept edits" })).toBeNull();
    await act(async () => undefined);
    expect(document.querySelector(".access-refused")).toBeNull();
    expect(contextRow()).not.toHaveTextContent(/Orbyn cannot ask|does not ask before acting/);
  });
});

describe("unmanaged-thread frames", () => {
  it("unmanaged-thread-first-run: draws the notice with Continue and Choose another engine, dims Send, keeps the draft, and acknowledges on Continue", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValueOnce(refusal("engine_notice_required")).mockResolvedValue({ id: "r1" } as Run);
    const mock = createCursorThreadMock({ engines: ["kiro"] });
    setCursorThreadApi(mock);
    setupKiro();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Before the first Kiro run" });
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
    expect(card).not.toHaveTextContent(/sandbox/i);
    expect(within(card).getByRole("button", { name: "Continue" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(within(card).queryByRole("button", { name: "Cancel" })).toBeNull();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();

    await userEvent.click(within(card).getByRole("button", { name: "Continue" }));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(2));
    expect(mock.writes.acknowledge).toEqual([{ project_id: "p", engine: "kiro" }]);
    expect(screen.queryByRole("group", { name: "Before the first Kiro run" })).toBeNull();
    expect(start.mock.calls[1]?.[1]).toBe("Run the tests.");
  });

  it("unmanaged-thread-first-run-narrow: keeps the notice card and unmanaged context row layout in a 640 px window", async () => {
    setViewportWidth(640);
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_notice_required"));
    setupKiro();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Before the first Kiro run" });
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
    expect(within(card).getByRole("button", { name: "Continue" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();
    expectNarrowNoticeCss();
  });

  it("unmanaged-thread-mode-refused: refuses a saved Supervised mode with Orbyn's words and sends one turn without changing the saved mode", async () => {
    const start = vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    const patch = vi.spyOn(api, "patchThread");
    const mock = createCursorThreadMock({ acknowledged: true, engines: ["kiro"] });
    const sendWithout = vi.spyOn(mock, "sendWithoutApprovals");
    setCursorThreadApi(mock);
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(card.querySelector("strong")).toHaveTextContent("Kiro can’t start in Supervised mode");
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts. It can’t run where approvals are required.");
    expect(card).toHaveTextContent("Running without approvals applies to this thread only. Orbyn does not remember it.");
    expect(card).not.toHaveTextContent(/sandbox/i);
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();

    await userEvent.click(within(card).getByRole("button", { name: "Run this thread without approvals" }));
    await waitFor(() => expect(field()).toHaveValue(""));
    expect(sendWithout).toHaveBeenCalledTimes(1);
    expect(sendWithout).toHaveBeenCalledWith("t1", { prompt: "Run the tests.", attachment_ids: [] });
    expect(start).toHaveBeenCalledTimes(1);
    expect(patch).not.toHaveBeenCalled();
    expect(screen.queryByRole("group", { name: "Kiro can’t start in Supervised mode" })).toBeNull();
  });

  it("unmanaged-thread-mode-refused-narrow: keeps the Supervised refusal card layout in a 640 px window", async () => {
    setViewportWidth(640);
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts. It can’t run where approvals are required.");
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expectUnmanagedComposerChrome();
    expectNarrowNoticeCss();
  });

  it("unmanaged-thread-mode-refused-auto-edits: names Auto edits in the refusal card for a saved auto_edits mode and sends one turn without changing it", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    const patch = vi.spyOn(api, "patchThread");
    const mock = createCursorThreadMock({ acknowledged: true, engines: ["kiro"] });
    const sendWithout = vi.spyOn(mock, "sendWithoutApprovals");
    setCursorThreadApi(mock);
    setupKiro("auto_edits");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Kiro can’t start in Auto edits mode" });
    expect(card.querySelector("strong")).toHaveTextContent("Kiro can’t start in Auto edits mode");
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts. It can’t run where approvals are required.");
    expect(card).toHaveTextContent("Running without approvals applies to this thread only. Orbyn does not remember it.");
    expect(card).not.toHaveTextContent("Auto-accept edits");
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();

    await userEvent.click(within(card).getByRole("button", { name: "Run this thread without approvals" }));
    await waitFor(() => expect(field()).toHaveValue(""));
    expect(sendWithout).toHaveBeenCalledTimes(1);
    expect(patch).not.toHaveBeenCalled();
  });

  it("unmanaged-thread-mode-refused-auto-edits-narrow: keeps the Auto edits refusal card layout in a 640 px window", async () => {
    setViewportWidth(640);
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    setupKiro("auto_edits");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Kiro can’t start in Auto edits mode" });
    expect(card.querySelector("strong")).toHaveTextContent("Kiro can’t start in Auto edits mode");
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expectUnmanagedComposerChrome();
    expectNarrowNoticeCss();
  });

  it("unmanaged-thread-run-without-approvals-failed: shows the unreachable service alert above the card, keeps the card and draft, and lets the person press again", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    const patch = vi.spyOn(api, "patchThread");
    const sendWithout = vi.fn().mockRejectedValue(new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0));
    setCursorThreadApi({
      notice: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      acknowledge: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      sendWithoutApprovals: sendWithout,
    });
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const runWithout = await screen.findByRole("button", { name: "Run this thread without approvals" });
    await userEvent.click(runWithout);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveClass("field-error", "composer-error");
    expect(alert).toHaveTextContent("Couldn't start the run. Can't reach the Orbyn service. Your message is kept.");
    const card = screen.getByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expect(patch).not.toHaveBeenCalled();

    const retryButton = within(card).getByRole("button", { name: "Run this thread without approvals" });
    expect(retryButton).toBeEnabled();
    await userEvent.click(retryButton);
    await waitFor(() => expect(sendWithout).toHaveBeenCalledTimes(2));
  });

  it("unmanaged-thread-run-without-approvals-failed-narrow: keeps the unreachable error line above the refusal card in a 640 px window", async () => {
    setViewportWidth(640);
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    setCursorThreadApi({
      notice: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      acknowledge: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      sendWithoutApprovals: async () => { throw new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0); },
    });
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveClass("field-error", "composer-error");
    expect(alert).toHaveTextContent("Couldn't start the run. Can't reach the Orbyn service. Your message is kept.");
    const card = screen.getByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();
    expectNarrowNoticeCss();
  });

  it("unmanaged-thread-run-without-approvals-service-error: shows the service's own sentence above the card and keeps the refusal card and draft", async () => {
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    const patch = vi.spyOn(api, "patchThread");
    const sendWithout = vi.fn().mockRejectedValue(new ApiFailure("engine_disabled", "kiro is turned off.", 409));
    setCursorThreadApi({
      notice: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      acknowledge: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      sendWithoutApprovals: sendWithout,
    });
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveClass("field-error", "composer-error");
    expect(alert).toHaveTextContent("Couldn't start the run. kiro is turned off. Your message is kept.");
    const card = screen.getByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expect(patch).not.toHaveBeenCalled();

    await userEvent.click(within(card).getByRole("button", { name: "Run this thread without approvals" }));
    await waitFor(() => expect(sendWithout).toHaveBeenCalledTimes(2));
  });

  it("unmanaged-thread-run-without-approvals-service-error-narrow: keeps the service error line above the refusal card in a 640 px window", async () => {
    setViewportWidth(640);
    vi.spyOn(api, "startRun").mockRejectedValue(refusal("engine_mode_refused"));
    setCursorThreadApi({
      notice: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      acknowledge: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
      sendWithoutApprovals: async () => { throw new ApiFailure("engine_disabled", "kiro is turned off.", 409); },
    });
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveClass("field-error", "composer-error");
    expect(alert).toHaveTextContent("Couldn't start the run. kiro is turned off. Your message is kept.");
    const card = screen.getByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();
    expectNarrowNoticeCss();
  });
});
