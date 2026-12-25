import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { RIGHT_TAB_IDS, fileTabId, useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { useEditorSessions, type EditorSession } from "../editor/editorSessions";
import { PanelHost } from "../PanelHost";

const thread = { id: "thread-1", engine: "claude" } as Thread;
let mock: ReturnType<typeof installMockFetch>;
const host = (mode: "docked" | "sheet" = "docked", onReturn = () => {}, onMaximise = () => {}) => render(<PanelHost thread={thread} mode={mode} closing={false} moves={false} maximized={false} onToggleMaximize={onMaximise} onReturn={onReturn} />);
const selectedTab = () => screen.getByRole("tab", { selected: true });
const openTabMenu = async () => { fireEvent.contextMenu(selectedTab()); return screen.findByRole("menu", { name: "Tab menu" }); };

beforeEach(() => {
  mock = installMockFetch();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  useUi.setState({ panelOpen: true, panelTab: null, terminalOpen: false, panelTabOrder: [...RIGHT_TAB_IDS], panelTabsClosed: ["terminal", "tools", "devices"] });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

it("draws only open tabs, +, Maximise panel, and Close in the strip, and opens Maximise panel from both strip and tab menu", async () => {
  const onMaximise = vi.fn();
  useUi.setState({ panelTabsClosed: RIGHT_TAB_IDS.filter((id) => id !== "diff"), panelTab: "diff" });
  host("docked", () => {}, onMaximise);
  const row = screen.getByRole("tablist", { name: "Panel tabs" }).closest("header")!;
  const controls = [...row.querySelectorAll("button:not([role=tab]):not(.ctx-tab-close)")].map((button) => button.getAttribute("aria-label"));
  expect(controls).toEqual(["Open a tab", "Maximise panel", "Close side panel"]);
  expect(screen.queryByRole("button", { name: "Tab menu" })).not.toBeInTheDocument();
  const maxBtn = screen.getByRole("button", { name: "Maximise panel" });
  expect(maxBtn).toHaveAttribute("aria-pressed", "false");
  await userEvent.setup().click(maxBtn);
  expect(onMaximise).toHaveBeenCalledTimes(1);
  await openTabMenu();
  expect(screen.getAllByRole("menuitem").map((item) => item.getAttribute("data-label"))).toEqual(["Close tab", "Maximise panel"]);
  await userEvent.setup().click(screen.getByRole("menuitem", { name: "Maximise panel" }));
  expect(onMaximise).toHaveBeenCalledTimes(2);
});

it("keeps only Close in the phone sheet strip and returns to the next tab when the active tab closes", async () => {
  const onReturn = vi.fn();
  const user = userEvent.setup();
  useUi.setState({ panelTabsClosed: [], panelTab: "diff" });
  const docked = host("docked", onReturn);
  await user.click(screen.getByRole("button", { name: "Close Changes" }));
  expect(useUi.getState().panelTab).toBe("terminal");
  expect(screen.getByRole("tab", { name: "Terminal" })).toHaveAttribute("aria-selected", "true");
  docked.unmount();
  useUi.setState({ panelTab: null, panelTabsClosed: ["terminal", "tools", "devices"] });
  host("sheet", onReturn);
  expect(screen.queryByRole("button", { name: "Back to thread" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Tab menu" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Maximise panel" })).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Close side panel" }));
  expect(onReturn).toHaveBeenCalledTimes(1);
});

it("shows the Open a tab heading and all 8 built-in tabs in the merged order, with Crew before Devices", async () => {
  mock = installMockFetch();
  mock.reset("crew");
  useConnection.setState({ crewPreview: true });
  const user = userEvent.setup();
  host();
  await user.click(screen.getByRole("button", { name: "Open a tab" }));
  const menu = await screen.findByRole("menu", { name: "Open a tab" });
  expect(within(menu).getByText("Open a tab")).toBeInTheDocument();
  const labels = within(menu).getAllByRole("menuitem").map((item) => item.getAttribute("data-label"));
  expect(labels.slice(0, 8)).toEqual(["Changes", "Terminal", "Browser", "Review", "Activity", "Tools", "Crew", "Devices"]);
  expect(labels.slice(8)).toEqual(["Session", "Open file…"]);
});

it("keeps plusAttention false when .ctx-tabs has clientWidth > 0 and scrollWidth <= clientWidth", () => {
  const FILE = fileTabId({ kind: "thread", path: "notes.md" });
  const client = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
    if (this.classList.contains("ctx-strip")) return 320;
    if (this.classList.contains("ctx-tabs")) return 300;
    return 0;
  });
  const scroll = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) {
    return this.classList.contains("ctx-tabs") ? 280 : 0;
  });
  const session: EditorSession = {
    key: "k-thread-1", threadId: "thread-1", cwd: "", path: "notes.md", tabs: [FILE], text: "edited", saved: "was", line: null, eol: "LF", mixed: false, revision: "r", saving: false, trouble: null,
  };
  useUi.setState({ panelTabOrder: ["diff", "browser", FILE], panelTabsClosed: [], panelTab: "diff" });
  useEditorSessions.setState({ sessions: { [session.key]: session } });
  try {
    host();
    const plus = screen.getByRole("button", { name: "Open a tab" });
    expect(plus).not.toHaveAttribute("data-attention");
    expect(plus).not.toHaveAccessibleDescription("Attention needed in open tabs");
  } finally {
    useEditorSessions.setState({ sessions: {} });
    client.mockRestore();
    scroll.mockRestore();
  }
});