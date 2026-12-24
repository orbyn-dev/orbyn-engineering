import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { useWorkspace } from "../../../product/state/workspace";
import { BrowserView } from "../browser/BrowserPanel";
import { DiffPanel } from "../diff/DiffPanel";
import { TerminalDrawerBody } from "../terminal/TerminalDrawerBody";

class FakeSocket {
  onmessage: ((event: { data: string }) => void) | null = null;
  close() {}
}

const previewTab = (id: string, title: string, url: string): PreviewTab => ({
  id,
  thread_id: "t-approval",
  url,
  title,
  control: "none",
  recording: false,
  viewers: 0,
  width: 1280,
  height: 800,
  can_go_back: false,
  can_go_forward: false,
  zoom: 1,
  appearance: "system",
  mobile: false,
  private: false,
  profile: null,
  opened_by: "person",
  crashed: false,
  load: "idle",
});

describe("PR 3A right panel de-cluttering and worktree diff honesty", () => {
  beforeEach(() => {
    installMockFetch();
    vi.stubGlobal("WebSocket", FakeSocket);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("drops redundant Terminal title and collapse chevron inside PanelHost while preserving all terminal actions", async () => {
    const user = userEvent.setup();
    render(<TerminalDrawerBody threadId="t-approval" embedded inPanelHost onClose={() => undefined} />);

    const bar = await screen.findByRole("toolbar", { name: "Terminal actions" });
    expect(bar).toHaveAttribute("data-panel-host", "true");
    expect(bar.querySelector(".term-head-label")).toBeNull();
    expect(screen.queryByRole("button", { name: "Collapse terminal" })).toBeNull();

    expect(screen.getByRole("button", { name: "New terminal" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Open engine console" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Toggle command bar" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Terminal menu" }));
    const menu = await screen.findByRole("menu", { name: "Terminal tab" });
    expect(within(menu).getByRole("menuitem", { name: "Clear output" })).toBeInTheDocument();
    expect(within(menu).getByRole("menuitem", { name: "Collapse terminal" })).toBeInTheDocument();
  });

  it("preserves New terminal DOM identity and restores focus when closing the last extra tab inside PanelHost", async () => {
    const user = userEvent.setup();
    const mock = installMockFetch();
    mock.terminals.seed("t-approval", [
      {
        id: "t2",
        thread_id: "t-approval",
        group: "g-t2",
        title: "build",
        script: null,
        direction: null,
        alive: false,
        exit_code: 0,
        clients: 1,
        created_at: new Date(Date.now() - 60_000).toISOString(),
      },
    ]);

    render(<TerminalDrawerBody threadId="t-approval" embedded inPanelHost onClose={() => undefined} />);
    await screen.findByRole("tab", { name: "build" });
    const newTermBefore = screen.getByRole("button", { name: "New terminal" });

    await user.click(screen.getByRole("button", { name: "Close build" }));
    await waitFor(() => expect(screen.queryByRole("tab", { name: "build" })).not.toBeInTheDocument());

    const bar = screen.getByRole("toolbar", { name: "Terminal actions" });
    expect(bar).toHaveAttribute("data-panel-host", "true");
    expect(bar).toHaveAttribute("data-single", "true");
    const newTermAfter = screen.getByRole("button", { name: "New terminal" });
    expect(newTermAfter).toBe(newTermBefore);
    expect(newTermAfter).toHaveFocus();
  });

  it("omits empty Browser tab strip inside PanelHost until multiple tabs or a draft tab exist, allowing exit from private/draft mode", async () => {
    const user = userEvent.setup();
    const empty = render(<BrowserView threadId="t-approval" inPanelHost />);
    expect(await screen.findByRole("combobox", { name: "Search or enter URL" })).toBeVisible();
    expect(screen.queryByRole("tablist", { name: "Browser tabs" })).toBeNull();
    // Entering 0-tab private draft reveals .browser-tabs so the user can flip back to normal New tab.
    await user.click(screen.getByRole("button", { name: "New private tab" }));
    const emptyDraftTabs = await screen.findByRole("tablist", { name: "Browser tabs" });
    expect(within(emptyDraftTabs).getByRole("button", { name: "New tab" })).toBeVisible();
    expect(within(emptyDraftTabs).getByRole("button", { name: "New private tab" })).toBeVisible();
    await user.click(within(emptyDraftTabs).getByRole("button", { name: "New tab" }));
    expect(screen.getByRole("tablist", { name: "Browser tabs" })).toBeVisible();
    empty.unmount();

    // With 1 existing tab, .browser-tabs starts hidden; clicking New private tab reveals it so user can return to the open tab.
    vi.stubGlobal("fetch", (path: string) => {
      const body = path.endsWith("/previews")
        ? [previewTab("a", "App", "http://localhost:3000")]
        : {};
      return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }));
    });
    const single = render(<BrowserView threadId="t-approval" inPanelHost />);
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Search or enter URL" })).toHaveValue("http://localhost:3000"));
    expect(screen.queryByRole("tablist", { name: "Browser tabs" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "New private tab" }));
    const draftTabs = await screen.findByRole("tablist", { name: "Browser tabs" });
    const appTab = within(draftTabs).getByRole("tab", { name: "App" });
    expect(appTab).toBeVisible();
    expect(within(draftTabs).getByRole("button", { name: "New tab" })).toBeVisible();
    await user.click(appTab);
    await waitFor(() => expect(screen.queryByRole("tablist", { name: "Browser tabs" })).toBeNull());
    single.unmount();

    vi.stubGlobal("fetch", (path: string) => {
      const body = path.endsWith("/previews")
        ? [previewTab("a", "App", "http://localhost:3000"), previewTab("b", "Docs", "http://localhost:3001")]
        : {};
      return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }));
    });
    render(<BrowserView threadId="t-approval" inPanelHost />);
    const tablist = await screen.findByRole("tablist", { name: "Browser tabs" });
    expect(within(tablist).getAllByRole("tab")).toHaveLength(2);
  });

  it("merges Line/Semantic toggle into ChangesHeader and shows honest worktree branch pair main -> approval-timeout", async () => {
    const mock = installMockFetch();
    const approvalThread = (await (await fetch("/api/threads/t-approval")).json()) as Record<string, unknown>;
    useWorkspace.setState({
      threads: { "t-approval": approvalThread as never },
    });

    const { container } = render(<DiffPanel threadId="t-approval" />);
    const pair = await screen.findByRole("button", { name: "Compare main to approval-timeout" });
    expect(pair).toHaveTextContent("main");
    expect(pair).toHaveTextContent("approval-timeout");

    // Line/Semantic toggle is merged inside .ch2 rather than taking a separate .sem-bar row in line mode.
    expect(container.querySelector(".sem-bar")).toBeNull();
    const header = container.querySelector(".ch2") as HTMLElement;
    expect(within(header).getByRole("group", { name: "Diff view mode" })).toBeVisible();
    expect(within(header).getByRole("button", { name: "Line" })).toHaveAttribute("aria-pressed", "true");
    expect(within(header).getByRole("button", { name: "Semantic" })).toHaveAttribute("aria-pressed", "false");
    await waitFor(() => expect(mock.handle("GET", "/api/threads/t-approval/branches").body).toEqual([
      { name: "approval-timeout", current: true, remote: false },
      { name: "main", current: false, remote: false },
    ]));
  });
});
