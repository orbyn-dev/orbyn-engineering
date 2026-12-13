import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { Thread } from "../../api/types";
import type { MockApi } from "../../../mock/api";
import { createReposMock } from "../../../mock/repos";
import { setReposApi } from "../repos";
import { useWorkspace } from "../../product/state/workspace";
import { useConnection } from "../../product/state/connection";
import { RIGHT_TAB_IDS, cleanTabs, fileTabId, useUi, type BuiltinTab, type RightTab } from "../../product/state/ui";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { useCrewPanelFocus } from "../crew";
import { WithFilePanel } from "./FilePanel";
import { PanelHost, type PanelMode } from "./PanelHost";
import { useEditorSessions, type EditorSession } from "./editor/editorSessions";

/** The engine is part of every real thread: the Tools tab names the engine it lists tools for. */
const thread = { id: "thread-1", engine: "claude" } as Thread;
/** A file opened from the left bar: the sixth tab, named by its file. */
const FILE = fileTabId({ kind: "thread", path: "notes.md" });
const stripTabs = () => {
  const list = screen.queryByRole("tablist", { name: "Panel tabs" });
  return list ? within(list).getAllByRole("tab") : [];
};
const names = () => stripTabs().map((tab) => tab.getAttribute("aria-label"));
/** Closes the open tab from the line under the strip. */
async function closeOpenTab(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", { name: "Tab menu" }));
  await user.click(screen.getByRole("menuitem", { name: /^Close tab/ }));
}
let mock: MockApi;

const ALL_CLOSED: BuiltinTab[] = [...RIGHT_TAB_IDS];
const DEFAULT_CLOSED: BuiltinTab[] = ["memory", "details", "terminal", "review", "tools", "linked", "devices", "library", "gate"];

beforeEach(() => {
  // The panel host draws the real panels; the service is the only fake.
  mock = installMockFetch();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({
    rules: [
      { key: "mod+d", command: "diff.toggle", when: "!terminalFocus" },
      { key: "mod+shift+j", command: "preview.toggle", when: "" },
    ],
    issues: [],
  } as never);
  useConnection.setState({ offline: false, serviceDown: false });
  useCrewPanelFocus.getState().clear();
  useUi.setState({
    panelOpen: true,
    panelTab: null,
    terminalOpen: false,
    palette: null,
    panelTabOrder: [...RIGHT_TAB_IDS, FILE],
    panelTabsClosed: DEFAULT_CLOSED,
  });
});

function panel(props: { mode?: PanelMode; onReturn?: () => void; onToggleMaximize?: () => void; maximized?: boolean } = {}) {
  return render(
    <PanelHost
      thread={thread}
      content={{
        side: <div>Side chat content</div>,
        linked: <div>Linked threads content</div>,
        details: <div>Details content</div>,
        memory: <div>Memory content</div>,
      }}
      mode={props.mode ?? "docked"}
      closing={false}
      moves={false}
      maximized={props.maximized ?? false}
      onToggleMaximize={props.onToggleMaximize ?? (() => {})}
      onReturn={props.onReturn ?? (() => {})}
    />,
  );
}

describe("surface tabs", () => {
  it("passes the full repository folder to file actions even when its display label is shortened", async () => {
    const user = userEvent.setup();
    const written: string[] = [];
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (text: string) => { written.push(text); } }, configurable: true });
    const fullName = `repo-${"x".repeat(59)}`;
    setReposApi(createReposMock({ threads: { "thread-1": [{ repo_id: "long-repo", name: fullName, branch: "main", added: 0, deleted: 0, trusted: true }] } }));
    useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "p", cwd: "/w" } as never } });
    const file = fileTabId({ kind: "thread", path: "notes.txt", repoId: "long-repo" });
    useUi.setState({ panelTab: file, panelTabOrder: [file] });
    try {
      panel();
      // The real tab menu builds its absolute path from the repository's own folder name, never from the shortened label.
      await user.click(await screen.findByRole("button", { name: "Tab menu" }));
      const copy = await screen.findByRole("menuitem", { name: "Copy path" });
      await waitFor(() => expect(copy).toBeEnabled());
      await user.click(copy);
      expect(written).toContain(`/w/${fullName}/notes.txt`);
    } finally {
      setReposApi(null);
      Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
      useWorkspace.setState({ threads: {} });
    }
  });

  it("opens the file picker from the launcher and shows its configured shortcut", async () => {
    const user = userEvent.setup();
    vi.mocked(api.keybindings).mockResolvedValue({ rules: [{ key: "ctrl+shift+o", command: "filePicker.toggle", when: "!terminalFocus" }], issues: [] } as never);
    useUi.setState({ palette: null });
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    const item = await screen.findByRole("menuitem", { name: /Open file…/ });
    await waitFor(() => expect(item).toHaveTextContent("Ctrl+Shift+O"));
    await user.click(item);
    expect(useUi.getState().palette).toBe("files");
  });

  it("shows labelled browser-style tabs with inline close buttons, and omits the sub-header title bar for built-in tabs", () => {
    panel();
    expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "notes.md"]);
    for (const label of ["Changes", "Browser", "Activity", "Side chat", "notes.md"]) {
      expect(screen.getByRole("tab", { name: label })).toHaveTextContent(label);
      expect(screen.getByRole("button", { name: `Close ${label}` })).toBeInTheDocument();
    }
    expect(document.querySelector(".ctx-title")).toBeNull();
    expect(screen.getByRole("button", { name: "Tab menu" }).closest(".ctx-end")).not.toBeNull();
  });

  it("shows the compact title bar only for file tabs, and puts native tooltips on tabs and controls", async () => {
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("tab", { name: "Browser" }));
    expect(document.querySelector(".ctx-title")).toBeNull();
    expect(screen.getByRole("tab", { name: "notes.md" })).toHaveAttribute("title", "notes.md");
    expect(screen.getByRole("button", { name: "Open a tab" })).toHaveAttribute("title", "Open a tab");
    await user.click(screen.getByRole("tab", { name: "notes.md" }));
    expect(document.querySelector(".ctx-title b")).toHaveTextContent("notes.md");
  });

  it("slots the Tools tab in once it is open, with its label and tooltip", () => {
    useUi.setState({ panelTabsClosed: ["memory", "details", "terminal", "review", "linked", "devices", "library", "gate"] });
    panel();
    expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "Tools", "notes.md"]);
    expect(screen.getByRole("tab", { name: "Tools" })).toHaveTextContent("Tools");
    expect(screen.getByRole("tab", { name: "Tools" })).toHaveAttribute("title", "Tools");
  });

  it("shows the first surface until another is chosen, and keeps the chosen one when its tab is pressed again", async () => {
    const user = userEvent.setup();
    panel();
    // The real DiffPanel draws its scope and, over the empty diff, its working-tree empty state.
    expect(await screen.findByRole("button", { name: "Scope: Working tree" })).toBeInTheDocument();
    expect(await screen.findByText("No changes in Working tree.")).toBeInTheDocument();
    expect(screen.queryByLabelText("Open a surface")).not.toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "notes.md" }));
    // The real FileTab: this thread has no folder the fake service could resolve it against, so it draws its own loading state.
    expect(screen.getByText("Loading file")).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "notes.md" }));
    expect(screen.getByText("Loading file")).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Side chat" }));
    expect(screen.getByText("Side chat content")).toBeInTheDocument();
    expect(useUi.getState().panelTab).toBe("side");
  });

  it("opens the Linked threads tab beside the Side chat one, and the side chat stays", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTabsClosed: ["memory", "details", "terminal", "review", "tools", "devices", "library", "gate"] });
    panel();
    await user.click(screen.getByRole("tab", { name: "Linked threads" }));
    expect(screen.getByText("Linked threads content")).toBeInTheDocument();
    expect(useUi.getState().panelTab).toBe("linked");
    await user.click(screen.getByRole("tab", { name: "Side chat" }));
    expect(screen.getByText("Side chat content")).toBeInTheDocument();
  });

  it("x-panel-maximised: keeps the layout controls: maximise and close", async () => {
    const user = userEvent.setup();
    const onReturn = vi.fn();
    const onToggleMaximize = vi.fn();
    panel({ onReturn, onToggleMaximize });
    await user.click(screen.getByRole("button", { name: "Maximise panel" }));
    expect(onToggleMaximize).toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Terminal" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Close side panel" }));
    expect(onReturn).toHaveBeenCalled();
  });

  it("x-phone-panel: is a full-screen sheet on the phone: Back to thread and Close, with nothing to maximise", () => {
    panel({ mode: "sheet" });
    expect(screen.getByRole("button", { name: "Back to thread" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Close side panel" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Maximise panel" })).not.toBeInTheDocument();
    expect(screen.getAllByRole("tab")).toHaveLength(5);
  });

  it("keeps the tab row, with Maximise and Close at its right end, when it floats over the thread", () => {
    panel({ mode: "overlay" });
    expect(screen.queryByRole("button", { name: "Back to thread" })).not.toBeInTheDocument();
    const row = screen.getByRole("tablist").closest("header")!;
    const buttons = [...row.querySelectorAll("button:not([role=tab])")].map((button) => button.getAttribute("aria-label"));
    expect(buttons.slice(-2)).toEqual(["Maximise panel", "Close side panel"]);
  });

  it("keeps the tab strip with Maximise and Close at the right in reading layout, with Back to thread only on phone sheet", async () => {
    const user = userEvent.setup();
    const onReturn = vi.fn();
    useUi.setState({ workspaceLayout: "reading" });
    try {
      const first = panel({ onReturn });
      expect(screen.queryByRole("button", { name: "Back to thread" })).not.toBeInTheDocument();
      const row = screen.getByRole("tablist").closest("header")!;
      const buttons = [...row.querySelectorAll("button:not([role=tab])")].map((button) => button.getAttribute("aria-label"));
      expect(buttons.slice(-3)).toEqual(["Tab menu", "Maximise panel", "Close side panel"]);
      first.unmount();

      panel({ mode: "sheet", onReturn });
      await user.click(screen.getByRole("button", { name: "Back to thread" }));
      expect(onReturn).toHaveBeenCalled();
    } finally {
      useUi.setState({ workspaceLayout: "console" });
    }
  });

  it("is one tablist: one Tab stop, arrow keys, Home and End, and a panel for the chosen tab only", async () => {
    const user = userEvent.setup();
    panel();
    const tabs = () => screen.getAllByRole("tab");
    expect(tabs().filter((tab) => tab.tabIndex === 0)).toHaveLength(1);
    await user.click(screen.getByRole("tab", { name: "notes.md" }));
    expect(tabs().filter((tab) => tab.tabIndex === 0)).toEqual([screen.getByRole("tab", { name: "notes.md" })]);
    expect(tabs().filter((tab) => tab.hasAttribute("aria-controls"))).toHaveLength(1);
    expect(screen.getByRole("tabpanel")).toHaveTextContent("Loading file");
    screen.getByRole("tab", { name: "notes.md" }).focus();
    await user.keyboard("{ArrowLeft}");
    expect(useUi.getState().panelTab).toBe("side");
    await user.keyboard("{Home}{ArrowLeft}");
    expect(useUi.getState().panelTab).toBe(FILE);
    await user.keyboard("{ArrowRight}");
    expect(useUi.getState().panelTab).toBe("diff");
    await user.keyboard("{End}");
    expect(useUi.getState().panelTab).toBe(FILE);
    await user.keyboard("{Home}");
    expect(useUi.getState().panelTab).toBe("diff");
  });

  it("opens Review from the plus and shows its empty state", async () => {
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await user.click(screen.getByRole("menuitem", { name: "Review" }));
    expect(useUi.getState().panelTab).toBe("review");
    expect(await screen.findByText("No comments yet")).toBeInTheDocument();
  });

  it("omits Crew views from the launcher while Crew Preview is off", async () => {
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    expect(screen.queryByRole("menuitem", { name: "Crew views" })).not.toBeInTheDocument();
    expect(screen.queryByText("Planned")).not.toBeInTheDocument();
    expect(useUi.getState().panelTab).toBeNull();
  });

  it("draws the Crew tab after Side chat only while Crew Preview is on, and falls back when it is off", async () => {
    useUi.setState({
      panelTabOrder: [...RIGHT_TAB_IDS, FILE],
      panelTabsClosed: DEFAULT_CLOSED,
      panelTab: "crew",
    });
    const first = panel();
    expect(screen.queryByRole("tab", { name: "Crew" })).toBeNull();
    // The saved choice falls back like a saved Library tab when the surface is not offered.
    expect(screen.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
    first.unmount();

    mock.reset("crew");
    panel();
    expect(await screen.findByRole("tab", { name: "Crew" })).toBeInTheDocument();
    const labels = within(screen.getByRole("tablist", { name: "Panel tabs" })).getAllByRole("tab").map((tab) => tab.getAttribute("aria-label"));
    expect(labels).toEqual(["Changes", "Browser", "Activity", "Side chat", "Crew", "notes.md"]);
  });

  it("puts Crew after Side chat when a tab order saved before Crew existed loads", async () => {
    mock.reset("crew");
    const { order, closed } = cleanTabs(
      ["diff", "browser", "activity", "side", "tools", "linked", "review", "devices", "library"],
      ["tools", "linked", "review", "devices", "library"],
    );
    useUi.setState({ panelTabOrder: order, panelTabsClosed: closed.filter((id) => id !== "crew") });
    panel();
    expect(await screen.findByRole("tab", { name: "Crew" })).toBeInTheDocument();
    const labels = within(screen.getByRole("tablist", { name: "Panel tabs" })).getAllByRole("tab").map((tab) => tab.getAttribute("aria-label"));
    expect(labels).toEqual(["Changes", "Browser", "Activity", "Side chat", "Crew"]);
  });

  it("opens or focuses the one Crew tab on Background from the live Crew views submenu", async () => {
    mock.reset("crew");
    useUi.setState({
      panelTabOrder: ["diff", "browser", "activity", "side", "crew", "tools", "linked", "review", "devices", "library", "gate", FILE],
      panelTabsClosed: ["crew", "tools", "linked", "review", "devices", "library", "gate"],
      panelTab: null,
    });
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    const item = await screen.findByRole("menuitem", { name: "Crew views" });
    await waitFor(() => expect(item).not.toBeDisabled());
    expect(item).toHaveAttribute("aria-haspopup", "menu");
    expect(item.querySelector(".menu-shortcut")).toBeNull();
    await user.click(item);
    await user.click(await screen.findByRole("menuitem", { name: "Background" }));
    expect(useUi.getState().panelTab).toBe("crew");
    expect(screen.getAllByRole("tab", { name: "Crew" })).toHaveLength(1);

    await user.click(screen.getByRole("tab", { name: "Changes" }));
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await user.click(await screen.findByRole("menuitem", { name: "Crew views" }));
    await user.click(await screen.findByRole("menuitem", { name: "Background" }));
    expect(useUi.getState().panelTab).toBe("crew");
    expect(screen.getAllByRole("tab", { name: "Crew" })).toHaveLength(1);
    expect(useUi.getState().panelTabOrder.filter((id) => id === "crew")).toHaveLength(1);
  });

  it("mounts CrewPanelTab with background cards when opened via Crew views -> Background", async () => {
    mock.reset("crew-background");
    const prevProjects = useWorkspace.getState().projects;
    useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as never], error: null, loading: false } });
    useUi.setState({
      panelTabOrder: ["diff", "browser", "activity", "side", "crew", "tools", "linked", "review", "devices", "library", "gate", FILE],
      panelTabsClosed: ["crew", "tools", "linked", "review", "devices", "library", "gate"],
      panelTab: null,
    });
    const user = userEvent.setup();
    try {
      panel();
      await user.click(screen.getByRole("button", { name: "Open a tab" }));
      const item = await screen.findByRole("menuitem", { name: "Crew views" });
      await waitFor(() => expect(item).not.toBeDisabled());
      await user.click(item);
      await user.click(await screen.findByRole("menuitem", { name: "Background" }));
      expect(useUi.getState().panelTab).toBe("crew");
      expect(screen.getByRole("tab", { name: "Crew" })).toHaveAttribute("aria-selected", "true");
      const region = await screen.findByRole("region", { name: "Crew" });
      const cards = await within(region).findByRole("list", { name: "Background crews" });
      expect(within(cards).getAllByRole("listitem")).toHaveLength(4);
      expect(within(cards).getByText("Fix failing CI")).toBeVisible();
      expect(within(cards).getByText("Dependency bump")).toBeVisible();
    } finally {
      useWorkspace.setState({ projects: prevProjects });
    }
  });

  it("opens Crew views -> Merge queue from the + launcher directly onto Merge queue cards", async () => {
    mock.reset("crew-review-queue");
    useUi.setState({
      panelTabOrder: ["diff", "browser", "activity", "side", "crew", "tools", "linked", "review", "devices", "library", "gate", FILE],
      panelTabsClosed: ["crew", "tools", "linked", "review", "devices", "library", "gate"],
      panelTab: null,
    });
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    const item = await screen.findByRole("menuitem", { name: "Crew views" });
    await waitFor(() => expect(item).not.toBeDisabled());
    await user.click(item);
    await user.click(await screen.findByRole("menuitem", { name: "Merge queue" }));
    expect(useUi.getState().panelTab).toBe("crew");
    expect(screen.getByRole("tab", { name: "Crew" })).toHaveAttribute("aria-selected", "true");
    const region = await screen.findByRole("region", { name: "Crew" });
    expect(within(region).getByRole("tab", { name: "Merge queue" })).toHaveAttribute("aria-selected", "true");
    const queue = await within(region).findByRole("region", { name: "Merge queue" });
    expect(within(queue).getByText("task-keys")).toBeVisible();
    expect(within(queue).getByText("Re-checking combined")).toBeVisible();
    expect(useCrewPanelFocus.getState().view).toBeNull();
  });

  it("lists all 5 Crew views in the + launcher and opens Dashboard, Capacity, and Coverage directly while clearing focus", async () => {
    mock.reset("crew-capacity");
    const prevProjects = useWorkspace.getState().projects;
    useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as never], error: null, loading: false } });
    useUi.setState({
      panelTabOrder: ["diff", "browser", "activity", "side", "crew", "tools", "linked", "review", "devices", "library", "gate", FILE],
      panelTabsClosed: ["crew", "tools", "linked", "review", "devices", "library", "gate"],
      panelTab: null,
    });
    const user = userEvent.setup();
    try {
      panel();
      await user.click(screen.getByRole("button", { name: "Open a tab" }));
      const item = await screen.findByRole("menuitem", { name: "Crew views" });
      await waitFor(() => expect(item).not.toBeDisabled());
      await user.click(item);
      for (const label of ["Background", "Merge queue", "Dashboard", "Capacity", "Coverage"]) {
        expect(await screen.findByRole("menuitem", { name: label })).toBeVisible();
      }

      await user.click(screen.getByRole("menuitem", { name: "Dashboard" }));
      expect(useUi.getState().panelTab).toBe("crew");
      expect(useCrewPanelFocus.getState().view).toBeNull();
      const region = await screen.findByRole("region", { name: "Crew" });
      expect(within(region).getByRole("tab", { name: "Dashboard" })).toHaveAttribute("aria-selected", "true");
      expect(await within(region).findByRole("region", { name: "Crew dashboard" })).toBeVisible();

      await user.click(screen.getByRole("button", { name: "Open a tab" }));
      await user.click(await screen.findByRole("menuitem", { name: "Crew views" }));
      await user.click(await screen.findByRole("menuitem", { name: "Capacity" }));
      expect(useCrewPanelFocus.getState().view).toBeNull();
      expect(within(region).getByRole("tab", { name: "Capacity" })).toHaveAttribute("aria-selected", "true");
      expect(await within(region).findByRole("region", { name: "Review capacity" })).toBeVisible();

      await user.click(screen.getByRole("button", { name: "Open a tab" }));
      await user.click(await screen.findByRole("menuitem", { name: "Crew views" }));
      await user.click(await screen.findByRole("menuitem", { name: "Coverage" }));
      expect(useCrewPanelFocus.getState().view).toBeNull();
      expect(within(region).getByRole("tab", { name: "Coverage" })).toHaveAttribute("aria-selected", "true");
      expect(await within(region).findByRole("region", { name: "Review coverage" })).toBeVisible();
    } finally {
      useWorkspace.setState({ projects: prevProjects });
    }
  });

  it("draws the entries shell 1a left out, in the launcher, with the Files tab the explorer replaced gone", async () => {
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    const labels = screen.getAllByRole("menuitem").map((item) => item.getAttribute("data-label"));
    expect(labels.filter((label) => label === "Review" || label === "Crew views" || label === "Open file…")).toEqual([
      "Open file…",
      "Review",
    ]);
    expect(labels).not.toContain("Files");
  });

  it("panel-launcher-menu: always draws the plus; lists primary items before secondary items, and Reset tab order only once reordered", async () => {
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    expect(screen.getByRole("menuitem", { name: "Changes" })).toHaveAttribute("aria-current", "true");
    expect(screen.getByRole("menuitem", { name: "Browser" })).toHaveAccessibleDescription("Open");
    // Primary tabs + Open file… appear first, followed by secondary tabs (with Devices disabled on 404, and Crew views omitted while Crew Preview is off).
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "ChangesCtrl+D",
      "Open file…Ctrl+P",
      "Memory",
      "Details",
      "TerminalCtrl+J",
      "BrowserOpenCtrl+Shift+J",
      "Review",
      "ActivityOpen",
      "Side chatOpen",
      "Tools",
      "Linked threads",
      "Devices BetaDevices are not available on this service.",
    ]);
    await user.click(screen.getByRole("menuitem", { name: "Tools" }));
    expect(useUi.getState().panelTab).toBe("tools");
    expect(useUi.getState().panelTabsClosed).toEqual(["memory", "details", "terminal", "review", "linked", "devices", "library", "gate"]);
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    expect(screen.queryByRole("menuitem", { name: "Reset tab order" })).not.toBeInTheDocument();
  });

  it("shows an open tab when it is chosen again from the plus, and opens no second one", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTab: FILE });
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await user.click(screen.getByRole("menuitem", { name: /^Browser/ }));
    expect(useUi.getState().panelTab).toBe("browser");
    expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "notes.md"]);
  });

  it("moves focus to the neighbouring tab after Close tab, and announces it", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTab: FILE });
    panel();
    await closeOpenTab(user);
    expect(screen.getByRole("tab", { name: "Side chat" })).toHaveFocus();
    expect(screen.getByRole("status")).toHaveTextContent("Tab closed");
  });

  it("closes with Backspace as well as Delete and keeps focus in the row", async () => {
    const user = userEvent.setup();
    panel();
    screen.getByRole("tab", { name: "Side chat" }).focus();
    await user.keyboard("{Backspace}");
    expect(useUi.getState().panelTabsClosed).toEqual([...DEFAULT_CLOSED, "side"]);
    expect(screen.getByRole("tab", { name: "notes.md" })).toHaveFocus();
  });

  it("closes an open file from its menu and opens the next; a closed file is gone, not listed in the plus", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTab: FILE });
    panel();
    await closeOpenTab(user);
    expect(screen.queryByRole("tab", { name: "notes.md" })).not.toBeInTheDocument();
    expect(useUi.getState().panelTab).toBe("crew");
    expect(useUi.getState().panelTabOrder).not.toContain(FILE);
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    expect(screen.queryByRole("menuitem", { name: "notes.md" })).not.toBeInTheDocument();
    expect(useUi.getState().panelTabsClosed).toEqual(DEFAULT_CLOSED);
  });

  it("greys out Changes in the launcher for a folder outside Git", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ projects: { data: [{ id: "p", is_git: false } as never], error: null, loading: false } });
    vi.spyOn(api, "jjStatus").mockResolvedValue(null);
    render(<PanelHost thread={{ id: "thread-1", project_id: "p" } as Thread} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => undefined} onReturn={() => undefined} />);
    await waitFor(() => expect(api.jjStatus).toHaveBeenCalled());
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await waitFor(() => expect(screen.getByRole("menuitem", { name: /^Changes/ })).toBeDisabled());
    expect(screen.getByRole("menuitem", { name: /^Browser/ })).toBeEnabled();
  });

  it("keeps Changes for a Jujutsu checkout, which is no Git repository but has changes", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ projects: { data: [{ id: "p", is_git: false } as never], error: null, loading: false } });
    // A complete change: the real DiffPanel draws its bookmarks, description and conflict beside the diff.
    vi.spyOn(api, "jjStatus").mockResolvedValue({ change_id: "kxq", commit_id: "z1", bookmarks: [], description: "worked", conflict: false, changed_files: 1, additions: 2, deletions: 0 } as never);
    render(<PanelHost thread={{ id: "thread-1", project_id: "p" } as Thread} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => undefined} onReturn={() => undefined} />);
    await waitFor(() => expect(api.jjStatus).toHaveBeenCalled());
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    expect(screen.getByRole("menuitem", { name: /^Changes/ })).toBeEnabled();
  });

  it("panel-tabs-single: with one tab left, the tab menu offers Close tab and Maximise panel, × closes the panel without forgetting it, and closing the last tab shows PanelEmpty", async () => {
    const user = userEvent.setup();
    const onReturn = vi.fn();
    const onToggleMaximize = vi.fn();
    useUi.setState({ panelTabsClosed: ALL_CLOSED.filter((id) => id !== "diff"), panelTabOrder: [...RIGHT_TAB_IDS] });
    panel({ onReturn, onToggleMaximize });
    expect(names()).toEqual(["Changes"]);
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Close tabAlt+W", "Maximise panel"]);
    await user.click(screen.getByRole("menuitem", { name: "Maximise panel" }));
    expect(onToggleMaximize).toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Close side panel" }));
    expect(onReturn).toHaveBeenCalled();
    expect(useUi.getState().panelTabsClosed).toEqual(ALL_CLOSED.filter((id) => id !== "diff"));

    await user.click(screen.getByRole("button", { name: "Close Changes" }));
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "No tabs open" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Memory" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Terminal" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Memory" }));
    expect(useUi.getState().panelTab).toBe("memory");
    expect(names()).toEqual(["Memory"]);
  });

  it("closes the last tab via Delete to reveal PanelEmpty", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTabsClosed: ALL_CLOSED.filter((id) => id !== "diff"), panelTabOrder: [...RIGHT_TAB_IDS], panelTab: "diff" });
    panel();
    screen.getByRole("tab", { name: "Changes" }).focus();
    await user.keyboard("{Delete}");
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "No tabs open" })).toBeInTheDocument();
  });

  it("panel-tab-menu: closes the other tabs, or all of them, from the tab menu, and Close all returns to the empty panel", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTab: "browser" });
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Close tabAlt+W", "Close other tabs", "Close all tabs", "Maximise panel"]);
    await user.click(screen.getByRole("menuitem", { name: "Close other tabs" }));
    expect(names()).toEqual(["Browser"]);
    expect(screen.getByRole("status")).toHaveTextContent("Other tabs closed");
    await waitFor(() => expect(screen.getByRole("tab", { name: "Browser" })).toHaveFocus());
    expect(useUi.getState().panelTab).toBe("browser");
    useUi.getState().reopenPanelTab("side");
    await screen.findByRole("tab", { name: "Side chat" });
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close all tabs" }));
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "No tabs open" })).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("All tabs closed. Nothing is open.");
    expect(screen.getByRole("button", { name: "Open a tab" })).toHaveFocus();
    expect(useUi.getState().panelOpen).toBe(true);
  });

  it("panel-empty: has no tab menu and offers Changes, Memory, and Terminal when nothing is open", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTabsClosed: ALL_CLOSED, panelTabOrder: [...RIGHT_TAB_IDS] });
    panel();
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Tab menu" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open a tab" })).toBeInTheDocument();
    expect(screen.queryByText(/Add a tab with \+/)).toBeNull();
    const choices = screen.getByRole("heading", { name: "No tabs open" }).parentElement!;
    expect([...choices.querySelectorAll("button")].map((button) => button.textContent)).toEqual(["Changes", "Memory", "Terminal"]);
    await user.click(screen.getByRole("button", { name: "Memory" }));
    expect(useUi.getState().panelTab).toBe("memory");
    expect(names()).toEqual(["Memory"]);
  });

  it("opens and switches Memory, Details, and Terminal tabs via + Open a tab", async () => {
    const user = userEvent.setup();
    const stripTab = (name: string) => within(screen.getByRole("tablist", { name: "Panel tabs" })).getByRole("tab", { name });
    panel();
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await user.click(screen.getByRole("menuitem", { name: "Memory" }));
    expect(useUi.getState().panelTab).toBe("memory");
    expect(screen.getByText("Memory content")).toBeInTheDocument();
    expect(stripTab("Memory")).toHaveAttribute("aria-selected", "true");

    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await user.click(screen.getByRole("menuitem", { name: "Details" }));
    expect(useUi.getState().panelTab).toBe("details");
    expect(screen.getByText("Details content")).toBeInTheDocument();
    expect(stripTab("Details")).toHaveAttribute("aria-selected", "true");

    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await user.click(screen.getByRole("menuitem", { name: /^Terminal/ }));
    expect(useUi.getState().panelTab).toBe("terminal");
    expect(stripTab("Terminal")).toHaveAttribute("aria-selected", "true");
    expect(names()).toEqual(["Changes", "Memory", "Details", "Terminal", "Browser", "Activity", "Side chat", "notes.md"]);
  });

  it("closes a tab on middle-click (auxclick button 1) and ignores other auxclick buttons", () => {
    panel();
    const browserTab = screen.getByRole("tab", { name: "Browser" }).closest(".ctx-tab")!;
    fireEvent(browserTab, new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 2 }));
    expect(screen.getByRole("tab", { name: "Browser" })).toBeInTheDocument();
    fireEvent(browserTab, new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }));
    expect(screen.queryByRole("tab", { name: "Browser" })).not.toBeInTheDocument();
    expect(useUi.getState().panelTabsClosed).toContain("browser");
  });

  it("leaves the panel open when Home or an arrow lands on the tab that is already open", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTab: "diff" });
    panel();
    screen.getByRole("tab", { name: "Changes" }).focus();
    await user.keyboard("{Home}");
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("diff");
  });

  it("leaves the panel open when an arrow key is pressed on the only tab", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelTabsClosed: ALL_CLOSED.filter((id) => id !== "diff"), panelTabOrder: [...RIGHT_TAB_IDS], panelTab: "diff" });
    panel();
    screen.getByRole("tab", { name: "Changes" }).focus();
    await user.keyboard("{ArrowRight}{ArrowLeft}{End}{Home}");
    expect(useUi.getState().panelOpen).toBe(true);
    expect(screen.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
  });

  it("moves the focused tab with Alt+Shift+Arrow and closes it with Delete", async () => {
    const user = userEvent.setup();
    panel();
    screen.getByRole("tab", { name: "Browser" }).focus();
    await user.keyboard("{Alt>}{Shift>}{ArrowRight}{/Shift}{/Alt}");
    expect(names()).toEqual(["Changes", "Activity", "Browser", "Side chat", "notes.md"]);
    expect(useUi.getState().panelTab).toBeNull();
    screen.getByRole("tab", { name: "Browser" }).focus();
    await user.keyboard("{Delete}");
    expect(screen.queryByRole("tab", { name: "Browser" })).not.toBeInTheDocument();
    expect(useUi.getState().panelTabsClosed).toEqual([...DEFAULT_CLOSED, "browser"]);
  });

  it("opens a closed surface when something reveals it", () => {
    useUi.setState({ panelTabsClosed: ["browser"] });
    useUi.getState().showInBrowser("https://example.com");
    expect(useUi.getState().panelTabsClosed).toEqual([]);
    expect(useUi.getState().panelTab).toBe("browser");
  });
});

describe("reordering by drag", () => {
  /** Lays the tabs out on the 92px pitch inside `.ctx-tabs`, so the pointer has somewhere to land. */
  function layout() {
    return vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("ctx-tabs")) {
        return { left: 0, right: 640, width: 640, top: 0, bottom: 30, height: 30, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
      }
      const at = this.dataset.tab ? [...(this.parentElement?.querySelectorAll("[data-tab]") ?? [])].indexOf(this) : 0;
      return { left: at * 92, right: at * 92 + 90, width: 90, top: 0, bottom: 30, height: 30, x: at * 92, y: 0, toJSON: () => ({}) } as DOMRect;
    });
  }
  const press = (name: string, x: number) => fireEvent.pointerDown(screen.getByRole("tab", { name }), { button: 0, pointerId: 1, clientX: x, clientY: 16 });
  const move = (x: number, y = 16) => fireEvent.pointerMove(window, { pointerId: 1, clientX: x, clientY: y });
  const release = (x: number) => fireEvent.pointerUp(window, { pointerId: 1, clientX: x, clientY: 16 });

  it("panel-tabs-drag: lifts the dragged tab, shows a line where it lands and slides the others aside, then reorders on release", async () => {
    const user = userEvent.setup();
    const rects = layout();
    try {
      panel();
      press("Side chat", 16 + 3 * 92);
      move(16 + 3 * 92 - 40);
      expect(screen.getByRole("tab", { name: "Side chat" }).closest(".ctx-tab")).toHaveAttribute("data-dragging");
      move(10);
      expect(document.querySelector(".ctx-ins")).not.toBeNull();
      expect(screen.getByRole("tab", { name: "Changes" }).closest(".ctx-tab")).toHaveAttribute("data-shifted");
      expect(screen.getByRole("tab", { name: "notes.md" }).closest(".ctx-tab")).not.toHaveAttribute("data-shifted");
      release(10);
      expect(names()).toEqual(["Side chat", "Changes", "Browser", "Activity", "notes.md"]);
      expect(document.querySelector(".ctx-ins")).toBeNull();
      // The panel's own live region: the DiffPanel's loading state has a status role too, so the region is named by
      // the one attribute only it carries.
      expect(document.querySelector('[role="status"][aria-live="polite"]')).toHaveTextContent("Tab moved");
      await user.click(screen.getByRole("button", { name: "Open a tab" }));
      await user.click(screen.getByRole("menuitem", { name: "Reset tab order" }));
      expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "notes.md"]);
    } finally {
      rects.mockRestore();
    }
  });

  it("puts the tab back with Escape and does not open it when a drag ends on its own slot", () => {
    const rects = layout();
    try {
      useUi.setState({ panelTab: "diff" });
      panel();
      press("Activity", 16 + 2 * 92);
      move(20);
      fireEvent.keyDown(document.body, { key: "Escape" });
      release(20);
      expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "notes.md"]);
      expect(document.querySelector(".ctx-ins")).toBeNull();
      press("Activity", 16 + 2 * 92);
      move(16 + 2 * 92 + 6);
      release(16 + 2 * 92 + 6);
      expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "notes.md"]);
      expect(useUi.getState().panelTab).toBe("diff");
    } finally {
      rects.mockRestore();
    }
  });
});

describe("a drag that cannot finish", () => {
  const rects = () =>
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("ctx-tabs")) {
        return { left: 0, right: 640, width: 640, top: 0, bottom: 30, height: 30, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
      }
      const at = this.dataset.tab ? [...(this.parentElement?.querySelectorAll("[data-tab]") ?? [])].indexOf(this) : 0;
      return { left: at * 92, right: at * 92 + 90, width: 90, top: 0, bottom: 30, height: 30, x: at * 92, y: 0, toJSON: () => ({}) } as DOMRect;
    });
  const press = (name: string, x: number) => fireEvent.pointerDown(screen.getByRole("tab", { name }), { button: 0, pointerId: 1, clientX: x, clientY: 16 });
  const move = (x: number) => fireEvent.pointerMove(window, { pointerId: 1, clientX: x, clientY: 16 });
  const dragging = () => document.querySelector("[data-dragging]");

  it("puts the tab back when the window loses focus or the pointer capture is lost, and the next move drags nothing", () => {
    const spy = rects();
    try {
      panel();
      press("Activity", 16 + 2 * 92);
      move(20);
      expect(dragging()).not.toBeNull();
      fireEvent.blur(window);
      expect(dragging()).toBeNull();
      move(30);
      expect(dragging()).toBeNull();
      press("Activity", 16 + 2 * 92);
      move(20);
      fireEvent(window, Object.assign(new Event("lostpointercapture", { bubbles: true }), { pointerId: 1 }));
      expect(dragging()).toBeNull();
      expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "notes.md"]);
    } finally {
      spy.mockRestore();
    }
  });

  it("cancels the drag when a tab opens or closes while it is held", () => {
    const spy = rects();
    try {
      panel();
      press("Activity", 16 + 2 * 92);
      move(20);
      expect(dragging()).not.toBeNull();
      act(() => useUi.getState().reopenPanelTab("tools"));
      expect(dragging()).toBeNull();
      expect(document.querySelector(".ctx-ins")).toBeNull();
      fireEvent.pointerUp(window, { pointerId: 1, clientX: 20, clientY: 16 });
      expect(names()).toEqual(["Changes", "Browser", "Activity", "Side chat", "Tools", "notes.md"]);
    } finally {
      spy.mockRestore();
    }
  });
});

describe("connection states in the panel", () => {
  afterEach(() => useConnection.setState({ offline: false, serviceDown: false }));

  it("x-panel-offline: puts no mark on a slot when offline, and says so over the content of a tab that needs the network", () => {
    useConnection.setState({ offline: true });
    useUi.setState({ panelTab: "side" });
    panel();
    expect(document.querySelector("[data-offline]")).toBeNull();
    expect(screen.getByText("You’re offline.")).toBeInTheDocument();
  });

  it("conn-service-down: says Diff is waiting for the Orbyn service when it does not answer", () => {
    useConnection.setState({ serviceDown: true });
    useUi.setState({ panelTab: "diff" });
    panel();
    expect(screen.getByText("Waiting for the Orbyn service")).toBeInTheDocument();
    expect(screen.getByText("The diff comes back when the service does.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Scope: Working tree" })).not.toBeInTheDocument();
  });

  it("x-panel-maximised: names the maximise button Restore once the panel is maximised", () => {
    panel({ maximized: true });
    expect(screen.getByRole("button", { name: "Restore" })).toHaveAttribute("title", "Restore");
    expect(screen.queryByRole("button", { name: "Maximise panel" })).not.toBeInTheDocument();
  });

  it("conn-service-down-files, conn-service-down-activity, conn-service-down-side: tells each tab what is waiting while the service is away, and leaves the Browser usable", () => {
    useConnection.setState({ serviceDown: true });
    const lines: [RightTab, string][] = [
      [FILE, "Files open again as soon as it is back."],
      ["activity", "Activity shows again as soon as it is back."],
      ["side", "Your side chats open again as soon as it is back. Nothing is lost."],
    ];
    for (const [tab, line] of lines) {
      useUi.setState({ panelTab: tab });
      const { unmount } = panel();
      expect(screen.getByText("Waiting for the Orbyn service")).toBeInTheDocument();
      expect(screen.getByText(line)).toBeInTheDocument();
      unmount();
    }
    useUi.setState({ panelTab: "browser" });
    panel();
    // The real BrowserPanel is still drawn: its tab strip and start view, not the waiting line.
    expect(screen.getByRole("tablist", { name: "Browser tabs" })).toBeInTheDocument();
    expect(screen.getByText("No preview yet")).toBeInTheDocument();
    expect(screen.queryByText("Waiting for the Orbyn service")).not.toBeInTheDocument();
  });

  it("x-panel-offline: leaves the offline note to the Browser, and no slot carries a mark", () => {
    useConnection.setState({ offline: true });
    useUi.setState({ panelTab: "browser" });
    panel();
    expect(document.querySelector("[data-offline]")).toBeNull();
    // The Browser draws its own offline note; the panel draws none for it.
    expect(screen.getByText("You’re offline")).toBeInTheDocument();
    expect(document.querySelector(".conn-panel-banner")).toBeNull();
    expect(screen.queryByText("You’re offline.")).not.toBeInTheDocument();
  });
});

describe("tabs that do not fit", () => {
  /** A strip of this width: the end buttons take 58px and strip padding takes 16px, so 460px leaves 386px for 3 × 92px tabs, "..." and "+". */
  function narrow(width: number) {
    const offset = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("ctx-end") ? 58 : 0;
    });
    const client = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("ctx-strip") ? width : 0;
    });
    return () => {
      offset.mockRestore();
      client.mockRestore();
    };
  }
  const ids = () => stripTabs().map((tab) => tab.closest<HTMLElement>("[data-tab]")?.dataset.tab);
  let restore = () => {};
  afterEach(() => restore());

  it("panel-workflow-more: carries an unsaved edit through overflow and keeps the close guard", async () => {
    const user = userEvent.setup();
    restore = narrow(320);
    const session: EditorSession = {
      key: "k-thread-1", threadId: "thread-1", cwd: "", path: "notes.md", tabs: [FILE], text: "edited", saved: "was", line: null, eol: "LF", mixed: false, revision: "r", saving: false, trouble: null,
    };
    useEditorSessions.setState({ sessions: { [session.key]: session } });
    try {
      panel();
      const more = screen.getByRole("button", { name: "More tabs" });
      expect(more).toHaveAccessibleDescription("4 hidden, attention needed");
      await user.click(more);
      const file = screen.getByRole("menuitem", { name: "notes.md, unsaved changes" });
      expect(file).toHaveTextContent("Unsaved");
      await user.click(file);
      const tab = screen.getByRole("tab", { name: "notes.md, unsaved changes" });
      await waitFor(() => expect(tab).toHaveFocus());
      await user.keyboard("{Delete}");
      expect(screen.getByRole("dialog", { name: "Save changes to notes.md?" })).toBeVisible();
      await user.click(screen.getByRole("button", { name: "Cancel" }));
      expect(tab).toHaveAttribute("aria-selected", "true");
    } finally {
      useEditorSessions.setState({ sessions: {} });
    }
  });

  it("distinguishes two open files with the same basename by folder", () => {
    const files = ["src/app/ui/index.ts", "src/app/api/index.ts"].map((path) => fileTabId({ kind: "thread", path }));
    useUi.setState({ panelTabOrder: ["diff", ...files] });
    panel();
    expect(screen.getByRole("tab", { name: "ui · index.ts" })).toHaveAttribute("title", "src/app/ui/index.ts");
    expect(screen.getByRole("tab", { name: "api · index.ts" })).toHaveAttribute("title", "src/app/api/index.ts");
  });

  it("retains the shortest distinguishing folders and paths when both files are in More tabs", async () => {
    restore = narrow(320);
    const files = ["src/app/ui/index.ts", "tests/app/ui/index.ts"].map((path) => fileTabId({ kind: "thread", path }));
    useUi.setState({ panelTabOrder: ["diff", ...files] });
    panel();
    await userEvent.setup().click(screen.getByRole("button", { name: "More tabs" }));
    expect(screen.getByRole("menuitem", { name: "src/app/ui · index.ts" })).toHaveAttribute("title", "src/app/ui/index.ts");
    expect(screen.getByRole("menuitem", { name: "tests/app/ui · index.ts" })).toHaveAttribute("title", "tests/app/ui/index.ts");
  });

  it("panel-tabs-overflow: folds the last tabs into a ... menu that names them, and keeps the open tab visible", async () => {
    const user = userEvent.setup();
    restore = narrow(460);
    useUi.setState({ panelTab: "side" });
    panel();
    expect(ids()).toEqual(["diff", "browser", "side"]);
    await user.click(screen.getByRole("button", { name: "More tabs" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Activity", "notes.md"]);
  });

  it("x-panel-tabs-more: keeps the open Side chat visible, and the More tabs menu lists only the hidden tabs by name, with no heading and no Reset tab order", async () => {
    const user = userEvent.setup();
    restore = narrow(460);
    useUi.setState({ panelTab: "side" });
    panel();
    const strip = screen.getByRole("tablist", { name: "Panel tabs" });
    expect(within(strip).getAllByRole("tab").map((tab) => tab.getAttribute("aria-label"))).toEqual(["Changes", "Browser", "Side chat"]);
    expect(screen.getByRole("tab", { name: "Side chat" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("button", { name: "Open a tab" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "More tabs" }));
    const menu = screen.getByRole("menu", { name: "More tabs" });
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Activity", "notes.md"]);
    expect(within(menu).queryByText("Hidden tabs")).not.toBeInTheDocument();
    expect(within(menu).queryByRole("menuitem", { name: /Gate|Reset tab order/ })).not.toBeInTheDocument();
  });

  it("puts a tab chosen from the menu in the last visible slot, and leaves the other slots where they were", async () => {
    const user = userEvent.setup();
    restore = narrow(460);
    panel();
    expect(ids()).toEqual(["diff", "browser", "activity"]);
    await user.click(screen.getByRole("button", { name: "More tabs" }));
    await user.click(screen.getByRole("menuitem", { name: "Side chat" }));
    expect(useUi.getState().panelTab).toBe("side");
    expect(ids()).toEqual(["diff", "browser", "side"]);
    // Activating a visible tab afterwards moves nothing.
    await user.click(screen.getByRole("tab", { name: "Changes" }));
    expect(ids()).toEqual(["diff", "browser", "side"]);
    await user.click(screen.getByRole("button", { name: "More tabs" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Activity", "notes.md"]);
  });

  it("opens and promotes overflowed Memory and Terminal tabs from the More tabs menu", async () => {
    const user = userEvent.setup();
    restore = narrow(380);
    useUi.setState({ panelTabsClosed: ["details", "review", "tools", "linked", "devices", "library", "gate"] });
    panel();
    expect(ids()).toEqual(["diff", "memory"]);
    await user.click(screen.getByRole("button", { name: "More tabs" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Terminal", "Browser", "Activity", "Side chat", "notes.md"]);
    await user.click(screen.getByRole("menuitem", { name: "Terminal" }));
    expect(useUi.getState().panelTab).toBe("terminal");
    expect(ids()).toEqual(["diff", "terminal"]);
  });

  it("closes the menu with Escape and returns focus to the ... button", async () => {
    const user = userEvent.setup();
    restore = narrow(460);
    panel();
    await user.click(screen.getByRole("button", { name: "More tabs" }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "More tabs" })).toHaveFocus();
  });

  it("keeps the open tab visible when it is the last slot and a tab was picked from the menu earlier", async () => {
    const user = userEvent.setup();
    restore = narrow(460);
    panel();
    await user.click(screen.getByRole("button", { name: "More tabs" }));
    await user.click(screen.getByRole("menuitem", { name: "Side chat" }));
    expect(ids()).toEqual(["diff", "browser", "side"]);
    act(() => useUi.getState().togglePanel("activity"));
    expect(ids()).toEqual(["diff", "browser", "activity"]);
  });

  it("focuses the tab that opens in the last slot when the next tab is folded away", async () => {
    const user = userEvent.setup();
    restore = narrow(380);
    useUi.setState({ panelTab: "browser" });
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: /^Close tab/ }));
    await waitFor(() => expect(screen.getByRole("tab", { selected: true })).toHaveFocus());
    expect(screen.getByRole("tab", { selected: true })).toHaveAttribute("aria-label", "Activity");
    // The real ActivityPanel over a thread with no log yet: it draws its own empty state instead of looping on the store.
    expect(screen.getByText("No activity yet")).toBeInTheDocument();
  });

  it("panel-tabs-narrow: folds at 380px under 92px labelled slot math and fits six tabs at 750px", () => {
    restore = narrow(380);
    useUi.setState({ panelTabsClosed: ["memory", "details", "terminal", "review", "linked", "devices", "library", "gate"] });
    const first = panel();
    expect(ids()).toEqual(["diff", "browser"]);
    expect(screen.getByRole("button", { name: "More tabs" })).toBeInTheDocument();
    first.unmount();

    restore();
    restore = narrow(750);
    panel();
    expect(ids()).toEqual(["diff", "browser", "activity", "side", "tools", FILE]);
    expect(screen.queryByRole("button", { name: "More tabs" })).not.toBeInTheDocument();
  });

  it("walks the arrow keys over the visible tabs only", async () => {
    const user = userEvent.setup();
    restore = narrow(460);
    panel();
    screen.getByRole("tab", { name: "Changes" }).focus();
    await user.keyboard("{End}");
    expect(useUi.getState().panelTab).toBe("activity");
    await user.keyboard("{ArrowRight}");
    expect(useUi.getState().panelTab).toBe("diff");
  });

  it("draws no ... button when everything fits", () => {
    restore = narrow(650);
    panel();
    expect(ids()).toHaveLength(5);
    expect(screen.queryByRole("button", { name: "More tabs" })).not.toBeInTheDocument();
  });

  it("uses ChevronDown inside More tabs rather than duplicating Tab menu's ellipsis", () => {
    restore = narrow(460);
    panel();
    const moreBtn = screen.getByRole("button", { name: "More tabs" });
    const tabMenuBtn = screen.getByRole("button", { name: "Tab menu" });
    expect(moreBtn.querySelector("svg.lucide-chevron-down")).not.toBeNull();
    expect(moreBtn.querySelector("svg.lucide-ellipsis")).toBeNull();
    expect(tabMenuBtn.querySelector("svg.lucide-ellipsis")).not.toBeNull();
  });

  it("refits using computed columnGap and re-runs refit when .titlebar-end mutates or resizes", async () => {
    const end = document.createElement("span");
    end.className = "titlebar-end";
    document.body.appendChild(end);
    const resizeCallbacks: ResizeObserverCallback[] = [];
    const OriginalResizeObserver = globalThis.ResizeObserver;
    class MockResizeObserver {
      observed: Element[] = [];
      constructor(cb: ResizeObserverCallback) {
        resizeCallbacks.push(cb);
      }
      observe = (target: Element) => {
        this.observed.push(target);
      };
      disconnect = vi.fn();
      unobserve = vi.fn();
    }
    globalThis.ResizeObserver = MockResizeObserver as unknown as typeof ResizeObserver;
    restore = narrow(378);
    const origGetComputedStyle = window.getComputedStyle;
    let currentGap = "2px";
    const styleSpy = vi.spyOn(window, "getComputedStyle").mockImplementation((elt, pseudoElt) => {
      const base = origGetComputedStyle(elt, pseudoElt);
      if (elt instanceof HTMLElement && elt.classList.contains("ctx-strip")) {
        return new Proxy(base, {
          get(target, prop) {
            if (prop === "columnGap") return currentGap;
            const value = Reflect.get(target, prop);
            return typeof value === "function" ? value.bind(target) : value;
          },
        });
      }
      return base;
    });
    try {
      useUi.setState({
        panelTabOrder: ["diff", "browser", "activity"],
        panelTabsClosed: [],
        panelTab: "diff",
      });
      panel();
      // At 378px (room 304px) with 2px gap: 3 * 92 + 28 = 304px -> all 3 tabs fit.
      expect(ids()).toEqual(["diff", "browser", "activity"]);
      expect(screen.queryByRole("button", { name: "More tabs" })).not.toBeInTheDocument();

      // Widening gap to 8px and mutating .titlebar-end triggers refit via MutationObserver -> 3 * 98 + 34 = 328px > 304px -> folds.
      currentGap = "8px";
      const pill = document.createElement("span");
      pill.textContent = "1 waiting";
      act(() => {
        end.appendChild(pill);
      });
      await waitFor(() => expect(ids()).toEqual(["diff", "browser"]));
      expect(screen.getByRole("button", { name: "More tabs" })).toBeInTheDocument();

      // Restoring gap to 2px and firing ResizeObserver refits back to 3 visible tabs.
      currentGap = "2px";
      act(() => {
        for (const cb of resizeCallbacks) cb([], {} as ResizeObserver);
      });
      await waitFor(() => expect(ids()).toEqual(["diff", "browser", "activity"]));
    } finally {
      styleSpy.mockRestore();
      globalThis.ResizeObserver = OriginalResizeObserver;
      end.remove();
    }
  });
});

describe("data-flush panel parity", () => {
  it("sets data-flush on full-bleed self-padded panels and omits it on padded panels", async () => {
    useUi.setState({ panelTabOrder: [...RIGHT_TAB_IDS, FILE], panelTabsClosed: [] });
    for (const tab of ["memory", "terminal", "side", "browser", "diff", FILE] as RightTab[]) {
      useUi.setState({ panelTab: tab });
      const view = panel();
      expect(screen.getByRole("tabpanel")).toHaveAttribute("data-flush", "true");
      view.unmount();
    }
    mock.reset("crew");
    useUi.setState({ panelTab: "crew" });
    const crewView = panel();
    expect(await screen.findByRole("tabpanel")).toHaveAttribute("data-flush", "true");
    crewView.unmount();

    for (const tab of ["details", "activity", "tools", "review", "linked"] as RightTab[]) {
      useUi.setState({ panelTab: tab });
      const view = panel();
      expect(screen.getByRole("tabpanel")).not.toHaveAttribute("data-flush");
      view.unmount();
    }
  });
});

describe("unsaved files and the tab menu", () => {
  const unsaved = (threadId: string): EditorSession => ({
    key: `k-${threadId}`, threadId, cwd: "", path: "notes.md", tabs: [FILE], text: "edited", saved: "was", line: null, eol: "LF", mixed: false, revision: "r", saving: false, trouble: null,
  });
  beforeEach(() => useEditorSessions.setState({ sessions: {}, locked: {} }));

  it("x-files-edit: marks the tab of this thread's unsaved file and asks before Close all tabs, file by file", async () => {
    const user = userEvent.setup();
    useEditorSessions.setState({ sessions: { [`k-thread-1`]: unsaved("thread-1") } });
    panel();
    expect(screen.getByRole("tab", { name: "notes.md, unsaved changes" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close all tabs" }));
    expect(screen.getByRole("dialog", { name: "Save changes to notes.md?" })).toBeInTheDocument();
    // Cancel keeps everything open.
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(names()).toContain("notes.md, unsaved changes");
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close all tabs" }));
    await user.click(screen.getByRole("button", { name: "Don’t save" }));
    expect(screen.queryByRole("tab")).toBeNull();
    expect(useEditorSessions.getState().sessions).toEqual({});
  });

  it("keeps every unsaved edit when Cancel comes partway through Close all tabs", async () => {
    const user = userEvent.setup();
    const SECOND = fileTabId({ kind: "thread", path: "other.md" });
    useUi.setState({ panelTabOrder: ["diff", "browser", "activity", "side", "tools", "linked", "review", "devices", "library", "gate", FILE, SECOND] });
    useEditorSessions.setState({
      sessions: {
        "k-thread-1": unsaved("thread-1"),
        "k-two": { ...unsaved("thread-1"), key: "k-two", path: "other.md", tabs: [SECOND] },
      },
    });
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close all tabs" }));
    // The first file: give it up. The second: Cancel.
    await user.click(screen.getByRole("button", { name: "Don’t save" }));
    expect(screen.getByRole("dialog", { name: "Save changes to other.md?" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(Object.keys(useEditorSessions.getState().sessions).sort()).toEqual(["k-thread-1", "k-two"]);
    expect(names()).toContain("notes.md, unsaved changes");
  });

  it("rechecks a discard decision if the buffer changes while another tab is awaiting confirmation", async () => {
    const user = userEvent.setup();
    const second = fileTabId({ kind: "thread", path: "other.md" });
    useUi.setState({ panelTabOrder: [...RIGHT_TAB_IDS, FILE, second] });
    useEditorSessions.setState({ sessions: {
      "k-thread-1": unsaved("thread-1"),
      "k-two": { ...unsaved("thread-1"), key: "k-two", path: "other.md", tabs: [second] },
    } });
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close all tabs" }));
    await user.click(screen.getByRole("button", { name: "Don’t save" }));
    expect(screen.getByRole("dialog", { name: "Save changes to other.md?" })).toBeVisible();
    act(() => useEditorSessions.getState().patch("k-thread-1", { text: "newer" }));
    expect(screen.getByRole("dialog", { name: "Save changes to notes.md?" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(useEditorSessions.getState().sessions["k-thread-1"]?.text).toBe("newer");
    expect(names()).toContain("notes.md, unsaved changes");
  });

  it("keeps a saving tab open without scheduling a later discard", async () => {
    const user = userEvent.setup();
    useEditorSessions.setState({ sessions: { "k-thread-1": { ...unsaved("thread-1"), saving: true } } });
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close all tabs" }));
    expect(screen.getByText(/A file is saving/)).toBeInTheDocument();
    expect(names()).toContain("notes.md, unsaved changes");
    act(() => useEditorSessions.getState().patch("k-thread-1", { saving: false }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("asks before Close other tabs too", async () => {
    const user = userEvent.setup();
    useEditorSessions.setState({ sessions: { [`k-thread-1`]: unsaved("thread-1") } });
    panel();
    await user.click(screen.getByRole("tab", { name: "Browser" }));
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close other tabs" }));
    expect(screen.getByRole("dialog", { name: "Save changes to notes.md?" })).toBeInTheDocument();
  });

  it("ignores another thread's unsaved file of the same name", async () => {
    const user = userEvent.setup();
    useEditorSessions.setState({ sessions: { [`k-thread-2`]: unsaved("thread-2") } });
    panel();
    expect(screen.queryByRole("tab", { name: "notes.md, unsaved changes" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await user.click(screen.getByRole("menuitem", { name: "Close all tabs" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("keeps the tab's own menu after a file's items", async () => {
    const user = userEvent.setup();
    panel();
    await user.click(screen.getByRole("tab", { name: "notes.md" }));
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    const items = screen.getAllByRole("menuitem").map((item) => item.textContent);
    expect(items).toEqual(expect.arrayContaining(["Copy path", "Copy relative path", "Close tabAlt+W", "Close other tabs", "Close all tabs", "Maximise panel"]));
  });

  it("copies the open tab's absolute path with the repository folder the thread names", async () => {
    const user = userEvent.setup();
    const written: string[] = [];
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (text: string) => { written.push(text); } }, configurable: true });
    setReposApi(createReposMock({ threads: { "thread-1": [{ repo_id: "planner", name: "orbyn-planner", branch: "orbyn/1058", added: 0, deleted: 0, trusted: true }] } }));
    useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", cwd: "/w" } as never } });
    const FOREIGN = fileTabId({ kind: "thread", path: "notes.txt", repoId: "planner" });
    useUi.setState({ panelTab: FOREIGN, panelTabOrder: ["diff", "browser", "activity", "side", "tools", "linked", "review", "devices", "library", "gate", FOREIGN] });
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    const copy = await screen.findByRole("menuitem", { name: "Copy path" });
    // The menu builds the path once the thread's repositories have been read and name this repository.
    await waitFor(() => expect(copy).toBeEnabled());
    await user.click(copy);
    expect(written).toContain("/w/orbyn-planner/notes.txt");
    setReposApi(null);
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    useWorkspace.setState({ threads: {} });
  });

  it("copies a primary-repository tab's absolute path with that repository's folder and names it on the tab", async () => {
    const user = userEvent.setup();
    const written: string[] = [];
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (text: string) => { written.push(text); } }, configurable: true });
    setReposApi(createReposMock({ threads: { "thread-1": [{ repo_id: "p", name: "orbyn-engineering", branch: "orbyn/1058", added: 0, deleted: 0, trusted: true }] } }));
    useWorkspace.setState({ threads: { "thread-1": { id: "thread-1", project_id: "p", cwd: "/w" } as never } });
    const PRIMARY = fileTabId({ kind: "thread", path: "main.ts", repoId: "p", primary: true });
    useUi.setState({ panelTab: PRIMARY, panelTabOrder: ["diff", "browser", "activity", "side", "tools", "linked", "review", "devices", "library", "gate", PRIMARY] });
    panel();
    // The primary repository's tab names it, so two files of the same name in two repositories are told apart.
    expect(await screen.findByRole("tab", { name: "main.ts (orbyn-engineering)" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    const copy = await screen.findByRole("menuitem", { name: "Copy path" });
    // The menu builds the path once the thread's repositories have been read and name this repository.
    await waitFor(() => expect(copy).toBeEnabled());
    await user.click(copy);
    expect(written).toContain("/w/orbyn-engineering/main.ts");
    setReposApi(null);
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    useWorkspace.setState({ threads: {} });
  });
});

describe("the Close tab shortcut in the tab menu", () => {
  afterEach(() => vi.restoreAllMocks());
  /** The one Close tab item: the tab menu's own, or the file menu's when a file is the only tab. */
  const closeItem = () => screen.getByRole("menuitem", { name: /^Close tab/ });
  const shown = () => closeItem().querySelector(".menu-shortcut");

  it("writes the key a browser answers to on Windows and on a Mac, since the browser keeps Ctrl+W and ⌘W", async () => {
    const user = userEvent.setup();
    const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    expect(shown()).toHaveTextContent("Alt+W");
    await user.keyboard("{Escape}");
    platform.mockReturnValue("");
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X)");
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    expect(shown()).toHaveTextContent("⌥W");
  });

  it("writes the key the person rebound it to", async () => {
    const user = userEvent.setup();
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    vi.mocked(api.keybindings).mockResolvedValue({ rules: [{ key: "ctrl+shift+x", command: "rightPanel.close", when: "!terminalFocus", remove: false }], issues: [] } as never);
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await waitFor(() => expect(shown()).toHaveTextContent("Ctrl+Shift+X"));
  });

  it("writes no key once the person removed it", async () => {
    const user = userEvent.setup();
    vi.mocked(api.keybindings).mockResolvedValue({ rules: [{ key: "mod+w", command: "rightPanel.close", when: "!terminalFocus", remove: true }], issues: [] } as never);
    panel();
    await waitFor(() => expect(api.keybindings).toHaveBeenCalled());
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    await waitFor(() => expect(shown()).toBeNull());
  });

  it("shows it on the file menu's own Close tab when a file is the only tab", async () => {
    const user = userEvent.setup();
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    useUi.setState({ panelTabOrder: [FILE], panelTab: FILE });
    panel();
    await user.click(screen.getByRole("button", { name: "Tab menu" }));
    expect(shown()).toHaveTextContent("Alt+W");
  });
});

describe("WithFilePanel unified PanelTabBar", () => {
  it("renders open file tabs via PanelTabBar with inline close buttons and panel close, without an Open a tab button", async () => {
    const user = userEvent.setup();
    const SECOND = fileTabId({ kind: "thread", path: "other.md" });
    useUi.setState({ panelOpen: true, panelTab: FILE, panelTabOrder: [...RIGHT_TAB_IDS, FILE, SECOND] });
    render(
      <WithFilePanel>
        <div>Home content</div>
      </WithFilePanel>,
    );

    const aside = screen.getByRole("complementary", { name: "Files" });
    expect(aside.querySelector(".ctx-strip")).not.toBeNull();
    const activeTab = within(aside).getByRole("tab", { name: "notes.md" });
    const tabpanel = within(aside).getByRole("tabpanel");
    expect(activeTab).toHaveAttribute("aria-selected", "true");
    expect(activeTab.id).toBeTruthy();
    expect(tabpanel.id).toBeTruthy();
    expect(activeTab).toHaveAttribute("aria-controls", tabpanel.id);
    expect(tabpanel).toHaveAttribute("aria-labelledby", activeTab.id);
    expect(tabpanel).toHaveAttribute("data-flush", "true");
    expect(within(aside).getByRole("tab", { name: "other.md" })).toHaveTextContent("other.md");
    expect(within(aside).getByRole("button", { name: "Close notes.md" })).toBeInTheDocument();
    expect(within(aside).queryByRole("button", { name: "Open a tab" })).toBeNull();

    await user.click(within(aside).getByRole("tab", { name: "other.md" }));
    expect(useUi.getState().panelTab).toBe(SECOND);

    await user.click(within(aside).getByRole("button", { name: "Close other.md" }));
    expect(useUi.getState().panelTabOrder).not.toContain(SECOND);

    await user.click(within(aside).getByRole("button", { name: "Close side panel" }));
    expect(useUi.getState().panelOpen).toBe(false);
  });

  it("renders .drawer-head with Back to thread and single Close side panel in phone sheet mode", async () => {
    const user = userEvent.setup();
    setViewportWidth(480);
    useUi.setState({ panelOpen: true, panelTab: FILE, panelTabOrder: [...RIGHT_TAB_IDS, FILE] });
    render(
      <WithFilePanel>
        <div>Home content</div>
      </WithFilePanel>,
    );

    const aside = screen.getByRole("complementary", { name: "Files" });
    expect(aside).toHaveAttribute("data-mode", "sheet");
    expect(aside.querySelector(".drawer-head")).not.toBeNull();
    expect(within(aside).getAllByRole("button", { name: "Close side panel" })).toHaveLength(1);

    await user.click(within(aside).getByRole("button", { name: "Back to thread" }));
    expect(useUi.getState().panelOpen).toBe(false);
  });
});
