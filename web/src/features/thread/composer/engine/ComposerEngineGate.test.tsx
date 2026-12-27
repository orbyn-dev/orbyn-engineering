import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { ApiFailure, NETWORK_ERROR } from "../../../../api/client";
import type { EngineModels, Run, Thread } from "../../../../api/types";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { setViewportWidth } from "../../../../test-support";
import { setCursorThreadApi } from "../../../cursorthread";
import { createCursorThreadMock } from "../../../../../mock/cursorThread";
import { makeTestEngine, makeTestThread } from "../../tests/threadFixtures";
import { Composer } from "../Composer";
import { installComposerTransport, type ComposerTransport } from "../support/composerTransport";

const cursor = makeTestEngine({
  id: "cursor",
  name: "Cursor",
  capabilities: { managed: true, permission_modes: ["no_approvals"], approvals: false, skill_delivery: [] },
});
const kiro = makeTestEngine({
  id: "kiro",
  name: "Kiro",
  capabilities: { managed: false, permission_modes: ["no_approvals"], approvals: false, skill_delivery: [] },
});
const thread: Thread = makeTestThread({
  id: "t1",
  project_id: "p",
  title: "Thread",
  engine: "cursor",
  model: "auto",
  cwd: "/r",
  created_at: "",
  updated_at: "",
  lifecycle: { permission_mode: "auto" },
});
const catalog: EngineModels = {
  favorites: [],
  engine: "cursor", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "auto", label: "Auto", description: null, is_default: true, custom: false, options: [] }],
  options: [], agents: [], output_styles: [],
};
const kiroCatalog: EngineModels = { ...catalog, engine: "kiro" };

const refusal = (code: string, message = "No.") => new ApiFailure(code, message, 409);
const field = () => screen.getByRole("textbox");
let transport: ComposerTransport;

beforeEach(() => {
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useUi.setState({ drafts: { t1: "Run the tests." } });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false }, engines: { data: [cursor], error: null, loading: false } });
  useModelStore.setState({ byEngine: { cursor: catalog }, loading: {}, errors: {} });
  transport = installComposerTransport({
    threads: { t1: thread },
    run: { id: "r1" } as Run,
    models: { cursor: catalog, kiro: kiroCatalog },
  });
});

afterEach(() => {
  setCursorThreadApi(null);
});

const setup = () => render(<Composer thread={thread} engine={cursor} showContext />);

describe("the first-run notice", () => {
  it("draws the notice on engine_notice_required, dims Send and keeps the message", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Before the first Cursor run" });
    expect(card).toHaveTextContent("Cursor does not ask before acting. Its own sandbox applies.");
    expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1);
  });

  it("Continue is one write, even when pressed twice, then the message goes out and the card is gone", async () => {
    transport.failOnce("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
    const mock = createCursorThreadMock({ delayMs: 20 });
    setCursorThreadApi(mock);
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const go = await screen.findByRole("button", { name: "Continue" });
    fireEvent.click(go);
    fireEvent.click(go);
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(2));
    expect(mock.writes.acknowledge).toEqual([{ project_id: "p", engine: "cursor" }]);
    expect(screen.queryByRole("group", { name: "Before the first Cursor run" })).toBeNull();
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")[1]?.body).toEqual({ prompt: "Run the tests." });
  });

  it("keeps the card and the message when the write fails, and says so", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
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
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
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
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused", "<img src=x onerror=alert(1)> Not here.");
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Cursor can’t start in Supervised mode" });
    expect(card).toHaveTextContent("Cursor does not ask before acting, so it can’t run where approvals are required.");
    expect(card).toHaveTextContent("Applies to this thread only.");
    expect(card.querySelector("img")).toBeNull();
    expect(screen.getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    expect(screen.getByRole("menuitem", { name: "Permissions: Supervised" })).toBeDisabled();
  });

  it("names Auto edits the way the frame does", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused", "");
    refuseFirst("auto_edits");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("group", { name: "Cursor can’t start in Auto edits mode" })).toBeVisible();
  });

  it("Run this thread without approvals is one write for one turn, even pressed twice, and never touches the saved mode", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused", "x");
    const mock = createCursorThreadMock({ delayMs: 20 });
    setCursorThreadApi(mock);
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const go = await screen.findByRole("button", { name: "Run this thread without approvals" });
    fireEvent.click(go);
    fireEvent.click(go);
    await waitFor(() => expect(field()).toHaveValue(""));
    expect(mock.writes.override).toEqual(["t1"]);
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1);
    expect(transport.requestsFor("PATCH", "/api/threads/t1")).toHaveLength(0);
    expect(screen.queryByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeNull();
  });

  it("keeps the card and the message when the one-turn write fails, and says so", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused", "x");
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
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused", "x");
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
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused", "x");
    const mock = createCursorThreadMock();
    let requireNoticeOnce = true;
    setCursorThreadApi({
      ...mock,
      sendWithoutApprovals: async (id, body) => {
        if (requireNoticeOnce) {
          requireNoticeOnce = false;
          throw refusal("engine_notice_required");
        }
        return mock.sendWithoutApprovals(id, body);
      },
    });
    render(<Composer thread={supervisedThread} engine={cursor} showContext />);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));
    expect(await screen.findByRole("group", { name: "Before the first Cursor run" })).toBeVisible();
    expect(screen.queryByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeVisible();
    expect(mock.writes.acknowledge).toEqual([{ project_id: "p", engine: "cursor" }]);
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(2);
    expect(field()).toHaveValue("Run the tests.");
  });

  it("another 409 or any other failure keeps the composer's own error line", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "thread_busy", "busy");
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("A run started first.");
    expect(screen.queryByRole("group", { name: /can’t start/ })).toBeNull();
  });
});

describe("the one mode", () => {
  it("reads No approvals (Cursor), cannot be opened, and says why", async () => {
    setup();
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    const pick = screen.getByRole("menuitem", { name: "Permissions: No approvals (Cursor)" });
    expect(pick).toBeDisabled();
    expect(pick).toHaveAttribute("title", "Cursor does not ask before acting, so this thread has one mode.");
    await userEvent.click(pick);
    expect(screen.queryByRole("menu", { name: "Composer options" })).toBeNull();
  });
});

const kiroThread = (mode = "auto") => ({ ...thread, engine: "kiro", lifecycle: { permission_mode: mode } }) as unknown as Thread;
const setupKiro = (mode = "auto") => {
  useWorkspace.setState({ engines: { data: [kiro], error: null, loading: false } });
  useModelStore.setState({ byEngine: { kiro: kiroCatalog }, loading: {}, errors: {} });
  return render(<Composer thread={kiroThread(mode)} engine={kiro} showContext />);
};
const contextRow = () => document.querySelector(".composer-context");
const readCss = (rel: string) => readFileSync(join(process.cwd(), rel), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

function expectUnmanagedComposerChrome() {
  expect(contextRow()).toHaveTextContent("Unmanaged");
  expect(contextRow()).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
  fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
  const modelButton = screen.getByRole("menuitem", { name: /^Model/ });
  expect(modelButton).toHaveTextContent("Auto");
  expect(within(modelButton).getByText("Unmanaged")).toBeVisible();
  expect(screen.queryByRole("button", { name: /^Profile:/ })).toBeNull();
  expect(screen.queryByRole("menuitem", { name: /^Permissions:/ })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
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

function failingKiroApi(error: ApiFailure) {
  let attempts = 0;
  setCursorThreadApi({
    notice: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
    acknowledge: async () => ({ engine: "kiro", project_id: "p", acknowledged: true, acknowledged_at: "2026-01-01T00:00:00Z" }),
    sendWithoutApprovals: async () => {
      attempts += 1;
      throw error;
    },
  });
  return () => attempts;
}

describe("another engine Orbyn cannot gate", () => {
  it("says the one mode in the composer context row and its hover reason", () => {
    setupKiro();
    expect(contextRow()).toHaveTextContent("Unmanaged");
    expect(contextRow()).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
    const label = contextRow()?.querySelector(".unmanaged-label");
    expect(label).toHaveAttribute("title", "Orbyn cannot ask before Kiro acts.");
    expect(screen.queryByRole("menuitem", { name: /^Permissions:/, hidden: true })).toBeNull();
  });
});

describe("an engine that falls back instead", () => {
  it("shows no dimmed rows and no notice", async () => {
    const claude = makeTestEngine({
      id: "claude",
      name: "Claude Code",
      capabilities: { managed: true, permission_modes: ["supervised", "auto"], skill_delivery: [] },
    });
    useWorkspace.setState({ engines: { data: [claude], error: null, loading: false } });
    render(
      <Composer
        thread={makeTestThread({ ...thread, engine: "claude", model: null, lifecycle: { permission_mode: "supervised" } })}
        engine={claude}
        showContext
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Permissions: Supervised" }));
    expect(screen.queryByRole("menuitemradio", { name: "Auto-accept edits" })).toBeNull();
    await act(async () => undefined);
    expect(document.querySelector(".access-refused")).toBeNull();
    expect(contextRow()).not.toHaveTextContent(/Orbyn cannot ask|does not ask before acting/);
  });
});

describe("unmanaged-thread frames", () => {
  it("unmanaged-thread-first-run: draws the notice with Continue and Choose another engine, dims Send, keeps the draft, and acknowledges on Continue", async () => {
    transport.failOnce("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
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
    await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(2));
    expect(mock.writes.acknowledge).toEqual([{ project_id: "p", engine: "kiro" }]);
    expect(screen.queryByRole("group", { name: "Before the first Kiro run" })).toBeNull();
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")[1]?.body).toEqual({ prompt: "Run the tests." });
  });

  it("unmanaged-thread-first-run-narrow: keeps the notice card and unmanaged context row layout in a 640 px window", async () => {
    setViewportWidth(640);
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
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
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
    const mock = createCursorThreadMock({ acknowledged: true, engines: ["kiro"] });
    setCursorThreadApi(mock);
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(card.querySelector("strong")).toHaveTextContent("Kiro can’t start in Supervised mode");
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts. It can’t run where approvals are required.");
    expect(card).toHaveTextContent("Applies to this thread only.");
    expect(card).not.toHaveTextContent(/sandbox/i);
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();

    await userEvent.click(within(card).getByRole("button", { name: "Run this thread without approvals" }));
    await waitFor(() => expect(field()).toHaveValue(""));
    expect(mock.writes.override).toEqual(["t1"]);
    expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1);
    expect(transport.requestsFor("PATCH", "/api/threads/t1")).toHaveLength(0);
    expect(screen.queryByRole("group", { name: "Kiro can’t start in Supervised mode" })).toBeNull();
  });

  it("unmanaged-thread-mode-refused-narrow: keeps the Supervised refusal card layout in a 640 px window", async () => {
    setViewportWidth(640);
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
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
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
    const mock = createCursorThreadMock({ acknowledged: true, engines: ["kiro"] });
    setCursorThreadApi(mock);
    setupKiro("auto_edits");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const card = await screen.findByRole("group", { name: "Kiro can’t start in Auto edits mode" });
    expect(card.querySelector("strong")).toHaveTextContent("Kiro can’t start in Auto edits mode");
    expect(card).toHaveTextContent("Orbyn cannot ask before Kiro acts. It can’t run where approvals are required.");
    expect(card).toHaveTextContent("Applies to this thread only.");
    expect(card).not.toHaveTextContent("Auto-accept edits");
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(within(card).getByRole("button", { name: "Choose another engine" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();

    await userEvent.click(within(card).getByRole("button", { name: "Run this thread without approvals" }));
    await waitFor(() => expect(field()).toHaveValue(""));
    expect(mock.writes.override).toEqual(["t1"]);
    expect(transport.requestsFor("PATCH", "/api/threads/t1")).toHaveLength(0);
  });

  it("unmanaged-thread-mode-refused-auto-edits-narrow: keeps the Auto edits refusal card layout in a 640 px window", async () => {
    setViewportWidth(640);
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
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

  it.each([
    [
      "unmanaged-thread-run-without-approvals-failed",
      new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0),
      "Couldn't start the run. Can't reach the Orbyn service. Your message is kept.",
    ],
    [
      "unmanaged-thread-run-without-approvals-service-error",
      new ApiFailure("engine_disabled", "kiro is turned off.", 409),
      "Couldn't start the run. kiro is turned off. Your message is kept.",
    ],
  ])("%s: shows the alert above the card, keeps the card and draft, and lets the person press again", async (_frame, error, expectedText) => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
    const attempts = failingKiroApi(error);
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveClass("field-error", "composer-error");
    expect(alert).toHaveTextContent(expectedText);
    const card = screen.getByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expect(transport.requestsFor("PATCH", "/api/threads/t1")).toHaveLength(0);

    const retryButton = within(card).getByRole("button", { name: "Run this thread without approvals" });
    expect(retryButton).toBeEnabled();
    await userEvent.click(retryButton);
    await waitFor(() => expect(attempts()).toBe(2));
  });

  it.each([
    [
      "unmanaged-thread-run-without-approvals-failed-narrow",
      new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0),
      "Couldn't start the run. Can't reach the Orbyn service. Your message is kept.",
    ],
    [
      "unmanaged-thread-run-without-approvals-service-error-narrow",
      new ApiFailure("engine_disabled", "kiro is turned off.", 409),
      "Couldn't start the run. kiro is turned off. Your message is kept.",
    ],
  ])("%s: keeps the error line above the refusal card in a 640 px window", async (_frame, error, expectedText) => {
    setViewportWidth(640);
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
    failingKiroApi(error);
    setupKiro("supervised");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    await userEvent.click(await screen.findByRole("button", { name: "Run this thread without approvals" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveClass("field-error", "composer-error");
    expect(alert).toHaveTextContent(expectedText);
    const card = screen.getByRole("group", { name: "Kiro can’t start in Supervised mode" });
    expect(alert.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Run this thread without approvals" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(field()).toHaveValue("Run the tests.");
    expectUnmanagedComposerChrome();
    expectNarrowNoticeCss();
  });

  it("disconnects the model-picker MutationObserver when unmounted before the picker closes", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
    const disconnect = vi.spyOn(MutationObserver.prototype, "disconnect");
    const user = userEvent.setup();
    const view = setup();
    await user.click(screen.getByRole("button", { name: "Send" }));
    await user.click(await screen.findByRole("button", { name: "Choose another engine" }));
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
    const before = disconnect.mock.calls.length;
    view.unmount();
    expect(disconnect.mock.calls.length).toBeGreaterThan(before);
    disconnect.mockRestore();
  });

  it("focuses the first-run notice primary action on open, restores opener focus on continue, and never steals external focus", async () => {
    transport.failOnce("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
    setCursorThreadApi(createCursorThreadMock());
    const user = userEvent.setup();
    setup();

    field().focus();
    await user.click(screen.getByRole("button", { name: "Send" }));
    const continueButton = await screen.findByRole("button", { name: "Continue" });
    expect(document.activeElement).toBe(continueButton);

    // Continuing closes the notice and restores focus to the composer textbox rather than document.body.
    await user.click(continueButton);
    await waitFor(() => expect(screen.queryByRole("group", { name: "Before the first Cursor run" })).toBeNull());
    expect(document.activeElement).toBe(field());
  });

  it("focuses the refusal card primary action on open and does not steal external focus if the engine changes while focus is elsewhere", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
    const user = userEvent.setup();
    const { rerender } = render(
      <>
        <button type="button">Outside control</button>
        <Composer thread={supervisedThread} engine={cursor} showContext />
      </>,
    );

    await user.click(screen.getByRole("button", { name: "Send" }));
    const runWithoutButton = await screen.findByRole("button", { name: "Run this thread without approvals" });
    expect(document.activeElement).toBe(runWithoutButton);

    // Move focus deliberately outside the composer before closing via engine switch.
    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    expect(document.activeElement).toBe(outside);

    rerender(
      <>
        <button type="button">Outside control</button>
        <Composer thread={{ ...supervisedThread, engine: "kiro" }} engine={kiro} showContext />
      </>,
    );
    await waitFor(() => expect(screen.queryByRole("group", { name: "Cursor can’t start in Supervised mode" })).toBeNull());
    expect(document.activeElement).toBe(outside);
  });

  it("does not steal focus when NoticeCard or ModeRefusedCard mounts while an external control is focused", async () => {
    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_notice_required");
    const { unmount } = render(<><button type="button">Outside</button><Composer thread={thread} engine={cursor} showContext /></>);
    const outside = screen.getByRole("button", { name: "Outside" });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    outside.focus();
    await screen.findByRole("group", { name: "Before the first Cursor run" });
    expect(document.activeElement).toBe(outside);
    unmount();

    transport.fail("POST", "/api/threads/t1/runs", 409, "engine_mode_refused");
    render(<><button type="button">Outside 2</button><Composer thread={supervisedThread} engine={cursor} showContext /></>);
    const outside2 = screen.getByRole("button", { name: "Outside 2" });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    outside2.focus();
    await screen.findByRole("group", { name: "Cursor can’t start in Supervised mode" });
    expect(document.activeElement).toBe(outside2);
  });
});
