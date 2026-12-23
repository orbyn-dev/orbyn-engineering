import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../mock/api";
import { ApiFailure, api } from "../api/client";
import { useWorkspace } from "../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../test-support";
import { useUi } from "../product/state/ui";
import { fileTabId } from "../product/state/ui/fileTab";
import "./routeScreens.test-support";
import { App } from "./App";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  useUi.setState({ projectFolders: true });
  useUi.getState().setPrefs({ welcomeDone: true });
});
afterEach(() => vi.useRealTimers());

const go = (hash: string) => {
  window.location.hash = hash;
};

const renderSettings = (page: string) => { go(`#/settings/${page}`); return render(<App />); };
describe("App against the mock API", () => {
  it("opens on the draft, with approvals shown as thread status", async () => {
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    expect(await screen.findByRole("heading", { name: /What should we build in/ })).toBeInTheDocument();
    expect((await within(nav).findAllByText("Approval")).length).toBe(2);
    expect(within(nav).queryByRole("link", { name: /Approvals/ })).toBeNull();
  });

  it("covers the whole title bar strip with the window drag layer, handled by our own code", async () => {
    const { container } = render(<App />);
    await screen.findByRole("navigation", { name: "Workspace" });
    const bar = container.querySelector(".titlebar");
    expect(bar?.querySelector(".titlebar-drag")).toBeInTheDocument();
    // Tauri's own script would count clicks across different spots as a double click and zoom the window.
    expect(bar?.querySelector("[data-tauri-drag-region]")).toBeNull();
    expect(bar).not.toHaveAttribute("data-tauri-drag-region");
  });

  it("x-panel-collapsed: heads a thread with Show side panel and Thread menu (containing Terminal, Details, Memory)", async () => {
    const user = userEvent.setup();
    useUi.setState({ panelOpen: false, panelTab: null, terminalOpen: false });
    go("#/threads/t-approval");
    render(<App />);
    const side = await screen.findByRole("button", { name: "Show side panel" });
    const menuTrigger = screen.getByRole("button", { name: "Thread menu" });
    expect(side.compareDocumentPosition(menuTrigger) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(side).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByRole("button", { name: "Terminal" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Details" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Memory" })).toBeNull();

    await user.click(menuTrigger);
    await user.click(await screen.findByRole("menuitem", { name: "Terminal" }));
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("terminal");
    expect(side).toHaveAttribute("aria-pressed", "true");
    const context = within(screen.getByRole("complementary", { name: "Thread context" }));
    expect(context.getByRole("button", { name: "Open a tab" })).toBeInTheDocument();
    expect(within(context.getByRole("tablist", { name: "Panel tabs" })).getByRole("tab", { name: "Terminal" })).toHaveAttribute("aria-selected", "true");

    await user.click(side);
    expect(useUi.getState().panelOpen).toBe(false);
    expect(side).toHaveAttribute("aria-pressed", "false");
  });

  it("creates the thread on first send from the draft", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.type(await screen.findByRole("textbox", { name: "Message" }), "start here{Enter}");
    await waitFor(() => expect(window.location.hash).toMatch(/^#\/threads\/t-/));
    expect(await screen.findByText("start here")).toBeInTheDocument();
  });

  it("picks project and engine from the draft", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Claude Sonnet" }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    expect(within(picker).getByRole("button", { name: /Aider \(terminal\) \(Unmanaged\)/ })).toBeInTheDocument();
    expect(within(picker).queryByRole("button", { name: /Cursor Agent/ })).toBeNull();
    await user.click(within(picker).getAllByRole("option", { name: /Claude Opus/ })[0]!);
    expect(await screen.findByRole("button", { name: "Claude Opus" })).toBeInTheDocument();
  });

  it("labels an unmanaged engine in the sidebar", async () => {
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    expect(await within(nav).findByText("Unmanaged")).toBeInTheDocument();
  });

  it("marks a project with no chosen icon by a colour swatch, with its collapse chevron at the left", async () => {
    const { container } = render(<App />);
    await screen.findByRole("navigation", { name: "Workspace" });
    await waitFor(() => expect(container.querySelector(".folder-toggle .project-swatch")).not.toBeNull());
    expect(container.querySelector(".folder-toggle .folder-chev")).not.toBeNull();
    // A small plus at the row's right starts a thread there; its tooltip names the project.
    const plus = container.querySelector<HTMLAnchorElement>(".folder-head > .folder-new")!;
    expect(plus.title).toMatch(/^New chat in /);
    expect(plus.textContent).toBe("");
  });

  it("keeps working sessions in place and Settled behind a count", async () => {
    const user = userEvent.setup();
    for (const thread of mock.threads.slice(10)) {
      thread.lifecycle = { ...thread.lifecycle!, settled_at: "2026-10-30T10:00:00Z" };
    }
    const running = mock.threads.find((thread) => thread.active_run)!;
    running.active_run = { ...running.active_run!, state: "running" };
    render(<App />);
    const settled = await screen.findByRole("button", { name: /^Settled/ });
    expect(settled).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("button", { name: /^Working/ })).toBeNull();
    await user.click(settled);
    expect(settled).toHaveAttribute("aria-expanded", "true");
  });

  it.each([true, false])("shows each working session once (folders %s)", async (folders) => {
    useUi.setState({ projectFolders: folders });
    const running = mock.threads.find((thread) => thread.active_run)!;
    running.active_run = { ...running.active_run!, state: "running" };
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    expect(await within(nav).findAllByText(running.title)).toHaveLength(1);
    expect(within(nav).queryByRole("button", { name: /^Working/ })).toBeNull();
  });

  it("quick jumps to threads from the sidebar trigger", async () => {
    const user = userEvent.setup();
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    await within(nav).findByText("Upgrade tokio and fix the fallout");
    await user.click(within(nav).getByRole("button", { name: /^Search chats$/ }));
    const palette = await screen.findByRole("dialog", { name: "Search chats" });
    await user.type(within(palette).getByRole("combobox"), "tokio");
    expect(await within(palette).findByText("Upgrade tokio and fix the fallout")).toBeInTheDocument();
  });

  it("renames a thread in a dialog: F2 opens it, Enter saves, Escape cancels", async () => {
    const user = userEvent.setup();
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const title = "Upgrade tokio and fix the fallout";
    const row = (await within(nav).findByText(title)).closest("a")!;
    row.focus();
    await user.keyboard("{F2}");
    const dialog = await screen.findByRole("dialog", { name: "Rename thread" });
    expect(within(dialog).getByRole("textbox", { name: "Thread title" })).toHaveValue(title);
    // The browser turns Escape into the dialog's cancel event; jsdom does not.
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Rename thread" })).toBeNull());
    expect(within(nav).getByText(title)).toBeInTheDocument();

    row.focus();
    await user.keyboard("{F2}");
    const again = await screen.findByRole("dialog", { name: "Rename thread" });
    await user.clear(within(again).getByRole("textbox", { name: "Thread title" }));
    await user.type(within(again).getByRole("textbox", { name: "Thread title" }), "Tokio upgrade{Enter}");
    expect(await within(nav).findByText("Tokio upgrade")).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "Rename thread" })).toBeNull();
  });

  describe("updates", () => {
    const idle = () => {
      for (const thread of mock.threads) thread.active_run = null;
    };
    const openDialog = async (user: ReturnType<typeof userEvent.setup>) => {
      await user.click(await screen.findByRole("button", { name: "Updates available: 1 app, 1 engine, 1 Skills library" }));
      return screen.findByRole("dialog", { name: "Update everything" });
    };

    it("shows the button only when something is available", async () => {
      mock.patchUpdates({
        engines: [],
        library: { ...mock.updates.library, behind: 0, incoming: [] },
        app: { ...mock.updates.app, latest: mock.updates.app.current },
      });
      render(<App />);
      await screen.findByRole("navigation", { name: "Workspace" });
      await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url) === "/api/updates")).toBe(true));
      await act(async () => { await Promise.resolve(); await Promise.resolve(); await Promise.resolve(); });
      expect(screen.queryByRole("button", { name: /updates? available/ })).toBeNull();
    });

    it("lists each item with its versions and kind, and disables with the reason", async () => {
      const user = userEvent.setup();
      render(<App />);
      const dialog = await openDialog(user);
      expect(within(dialog).getByText("Claude Code")).toBeInTheDocument();
      expect(within(dialog).getByText("2.1.14 → 2.1.20")).toBeInTheDocument();
      expect(within(dialog).getByText("Restarts the app")).toBeInTheDocument();
      expect(within(dialog).getByText("Skills library")).toBeInTheDocument();
      expect(within(dialog).getByText("8ede3c40 → a1b2c3d0")).toBeInTheDocument();
      expect(within(dialog).getByText("Library")).toBeInTheDocument();
      expect(within(dialog).getByText(/runs are active/)).toBeInTheDocument();
      expect(within(dialog).getByRole("button", { name: "Update everything" })).toBeDisabled();
    });

    it("expands What's new for rows with an update: app notes and the incoming library changes", async () => {
      const user = userEvent.setup();
      render(<App />);
      const dialog = await openDialog(user);
      const toggles = within(dialog).getAllByRole("button", { name: "What’s new" });
      expect(toggles).toHaveLength(2);
      await user.click(toggles[0]!);
      expect(within(dialog).getByText("Faster thread loading")).toBeInTheDocument();
      await user.click(within(dialog).getAllByRole("button", { name: "What’s new" })[1]!);
      expect(within(dialog).getByText(/\d+ new changes?/)).toBeInTheDocument();
    });

    it("marks the pill with the 16 px mark and gives only the app row a 28 px tile", async () => {
      idle();
      const user = userEvent.setup();
      render(<App />);
      const pill = await screen.findByRole("button", { name: "Updates available: 1 app, 1 engine, 1 Skills library" });
      expect(pill).toHaveTextContent("Updates3");
      expect(pill.querySelector("svg.logo")).toHaveAttribute("data-logo", "16");
      await user.click(pill);
      const dialog = await screen.findByRole("dialog", { name: "Update everything" });
      const rows = within(dialog).getAllByRole("listitem");
      expect(rows[0]?.querySelector(".logo-tile")).toHaveAttribute("data-size", "28");
      expect(rows[0]).toHaveTextContent("Orbyn Engineering");
      expect(dialog.querySelectorAll(".logo-tile")).toHaveLength(1);
    });

    it("keeps the Skills library row, saying it is up to date, when nothing newer exists", async () => {
      mock.patchUpdates({ library: { ...mock.updates.library, behind: 0, incoming: [] } });
      const user = userEvent.setup();
      render(<App />);
      await user.click(await screen.findByRole("button", { name: /Updates available/ }));
      const dialog = await screen.findByRole("dialog", { name: "Update everything" });
      expect(within(dialog).getByText("8ede3c40 · Up to date")).toBeInTheDocument();
    });

    it("runs in order, stops at the first failure and retries", async () => {
      idle();
      mock.failUpdateStep("library");
      const user = userEvent.setup();
      render(<App />);
      const dialog = await openDialog(user);
      await user.click(within(dialog).getByRole("button", { name: "Update everything" }));
      expect(await within(dialog).findByText(/exited with status 1/, {}, { timeout: 3000 })).toBeInTheDocument();
      const steps = within(dialog).getByRole("list", { name: "Update progress" }).querySelectorAll("li");
      expect([...steps].map((step) => step.getAttribute("data-state"))).toEqual(["done", "failed", "pending"]);
      await user.click(within(dialog).getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(mock.updates.app.current).toBe("0.2.0"), { timeout: 3000 });
    });

    it("keeps the update error visible when the refresh has no updates left", async () => {
      idle();
      const apply = vi.spyOn(api, "applyAllUpdates").mockImplementationOnce(async () => {
        mock.patchUpdates({
          engines: [],
          library: { ...mock.updates.library, behind: 0, incoming: [] },
          app: { ...mock.updates.app, latest: null },
        });
        throw new ApiFailure("connection_lost", "The update response was lost.", 0);
      });
      try {
        const user = userEvent.setup();
        render(<App />);
        const dialog = await openDialog(user);
        await user.click(within(dialog).getByRole("button", { name: "Update everything" }));
        await waitFor(() => expect(useWorkspace.getState().updates.data?.app.latest).toBeNull());
        expect(screen.getByRole("dialog", { name: "Update everything" })).toBeVisible();
        expect(within(dialog).getByRole("alert")).toHaveTextContent("The update response was lost.");
        await user.click(within(dialog).getByRole("button", { name: "Not now" }));
        expect(await screen.findByRole("button", { name: "Update failed" })).toBeVisible();
      } finally {
        apply.mockRestore();
      }
    });

    it("shows manual instructions and no button in server mode", async () => {
      mock.patchUpdates({
        app: {
          ...mock.updates.app,
          mode: "server",
          can_apply: false,
          blocked_reason: "Replace the orbynd binary and restart.",
        },
      });
      const user = userEvent.setup();
      render(<App />);
      await user.click(await screen.findByRole("button", { name: "Updates available: 1 engine, 1 Skills library" }));
      const dialog = await screen.findByRole("dialog", { name: "Update everything" });
      expect(within(dialog).getByText(/Replace the orbynd binary/)).toBeInTheDocument();
      expect(within(dialog).queryByRole("button", { name: "Update everything" })).toBeDisabled();
    });

    it("checks from Settings without applying anything", async () => {
      mock.patchUpdates({ app: { ...mock.updates.app, latest: null, phase: "idle", can_apply: false } });
      const user = userEvent.setup();
      renderSettings("maintenance");
      const before = mock.updates.checked_at;
      await user.click(await screen.findByRole("button", { name: "Check for updates" }));
      await waitFor(() => expect(mock.updates.checked_at).not.toBe(before));
      expect(mock.updates.engines[0]?.current).toBe("2.1.14");
      const manual = within(screen.getByRole("radiogroup", { name: "Update mode" })).getByRole("radio", { name: "Manual" });
      await waitFor(() => expect(manual).toBeEnabled());
      await user.click(manual);
      await waitFor(() => expect(manual).toBeChecked());
    });

    it("offers no app update without a channel, even if a previous version check is still present", async () => {
      mock.patchUpdates({
        engines: [],
        library: { ...mock.updates.library, behind: 0, incoming: [] },
        app: { ...mock.updates.app, unconfigured: true },
      });
      renderSettings("maintenance");
      expect(await screen.findByText("This build has no update channel.")).toBeVisible();
      expect(screen.queryByRole("button", { name: /^Updates available/ })).toBeNull();
    });

    it("reads App update when only an app update exists that this build cannot apply", async () => {
      idle();
      mock.patchUpdates({
        engines: [],
        library: { ...mock.updates.library, behind: 0, incoming: [] },
        app: { ...mock.updates.app, can_apply: false, mode: "desktop", blocked_reason: "Runs are active." },
      });
      render(<App />);
      const pill = await screen.findByRole("button", { name: "App update" });
      expect(pill).toHaveTextContent("App update");
    });

    it("reads App update in server mode when the manual release is the only update", async () => {
      idle();
      mock.patchUpdates({
        engines: [],
        library: { ...mock.updates.library, behind: 0, incoming: [] },
        app: { ...mock.updates.app, can_apply: false, mode: "server", blocked_reason: null },
      });
      render(<App />);
      expect(await screen.findByRole("button", { name: "App update" })).toHaveTextContent("App update");
    });

    it("labels the library and engine notices when the app has no channel", async () => {
      idle();
      mock.patchUpdates({
        app: { ...mock.updates.app, unconfigured: true, blocked_reason: "No update channel." },
      });
      const user = userEvent.setup();
      render(<App />);
      const pill = await screen.findByRole("button", { name: "Updates available: 1 engine, 1 Skills library" });
      expect(pill).toHaveTextContent("Updates2");

      await user.click(pill);
      const dialog = await screen.findByRole("dialog", { name: "Update everything" });
      expect(within(dialog).getByText("Skills library")).toBeVisible();
      expect(within(dialog).getByText("Claude Code")).toBeVisible();
      expect(within(dialog).queryByText("Orbyn Engineering")).toBeNull();
      expect(within(dialog).queryByText("No update channel.")).toBeNull();
      expect(within(dialog).getByRole("button", { name: "Update everything" })).toBeEnabled();
    });

    it("says when updates aren't set up for this build", async () => {
      mock.patchUpdates({ app: { ...mock.updates.app, latest: null, unconfigured: true } });
      renderSettings("maintenance");
      expect(await screen.findByText("This build has no update channel.")).toBeInTheDocument();
    });

    it("update-current: lists the app, the CLI and the Skills library up to date, each with its kind, and only the update rows get What’s new", async () => {
      idle();
      mock.patchUpdates({ library: { ...mock.updates.library, behind: 0, incoming: [] } });
      const user = userEvent.setup();
      render(<App />);
      const pill = await screen.findByRole("button", { name: /Updates available/ });
      expect(pill).toHaveTextContent("Updates2");
      await user.click(pill);
      const dialog = await screen.findByRole("dialog", { name: "Update everything" });
      expect(within(dialog).getByRole("heading", { name: "Update everything" })).toBeVisible();
      expect(within(dialog).getByText("Save Code files before the app restarts. Unsaved edits pause installation.")).toBeVisible();
      const [app, cli, library] = within(dialog).getAllByRole("listitem");
      expect(app).toHaveTextContent("Orbyn Engineering0.1.0 → 0.2.0What’s newRestarts the app");
      expect(cli).toHaveTextContent("Claude Code2.1.14 → 2.1.20CLI");
      expect(library).toHaveTextContent("Skills library8ede3c40 · Up to dateLibrary");
      expect(within(app!).getByRole("button", { name: "What’s new" })).toHaveAttribute("aria-expanded", "false");
      expect(within(cli!).queryByRole("button", { name: "What’s new" })).toBeNull();
      expect(within(library!).queryByRole("button", { name: "What’s new" })).toBeNull();
      expect(within(dialog).getByRole("button", { name: "Not now" })).toBeVisible();
      expect(within(dialog).getByRole("button", { name: "Update everything" })).toBeEnabled();
    });

    it("update-notes: opening What’s new on the app row shows its release notes inline and leaves the other rows collapsed", async () => {
      idle();
      const user = userEvent.setup();
      render(<App />);
      const dialog = await openDialog(user);
      const [app, cli, library] = within(dialog).getAllByRole("listitem");
      await user.click(within(app!).getByRole("button", { name: "What’s new" }));
      expect(within(app!).getByRole("button", { name: "What’s new" })).toHaveAttribute("aria-expanded", "true");
      expect(within(app!).getByText("Faster thread loading")).toBeVisible();
      expect(within(app!).getByText("Fixes terminal resize on Windows")).toBeVisible();
      expect(within(library!).getByRole("button", { name: "What’s new" })).toHaveAttribute("aria-expanded", "false");
      expect(within(library!).queryByText("2 new changes")).toBeNull();
      expect(within(cli!).queryByRole("button", { name: "What’s new" })).toBeNull();
    });

    it("update-notes-library: opening What’s new on the Skills library row lists the count, then each change with its short id", async () => {
      idle();
      const user = userEvent.setup();
      render(<App />);
      const dialog = await openDialog(user);
      const [app, , library] = within(dialog).getAllByRole("listitem");
      await user.click(within(library!).getByRole("button", { name: "What’s new" }));
      expect(library).toHaveTextContent("Skills library8ede3c40 → a1b2c3d0What’s newLibrary");
      expect(within(library!).getByText("2 new changes")).toBeVisible();
      const changes = within(library!).getAllByRole("listitem");
      expect(changes.map((change) => change.textContent)).toEqual([
        "a1b2c3d Add statechart review guidance",
        "d4e5f6a Tighten worktree cleanup rules",
      ]);
      expect(within(app!).getByRole("button", { name: "What’s new" })).toHaveAttribute("aria-expanded", "false");
    });
  });

  it("walks a new person from empty state to a thread", async () => {
    mock.reset("empty");
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Open a project" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open folder" }));
    const palette = await screen.findByRole("dialog", { name: "Command palette" });
    const field = await within(palette).findByLabelText("Folder path");
    // Typed straight after the starting ~/, an absolute path replaces it.
    await user.type(field, "/Users/dev/code/payments-service{Enter}");

    expect(await screen.findByRole("heading", { name: /^Trust .+\?$/ })).toBeInTheDocument();
    expect(screen.getByText(/Trust folders you know/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Trust folder" }));

    expect(await screen.findByRole("heading", { name: /What should we build in/ })).toBeInTheDocument();
    await user.type(await screen.findByRole("textbox", { name: "Message" }), "go{Enter}");
    await waitFor(() => expect(window.location.hash).toMatch(/^#\/threads\//));
  });

  const openAddProject = async (user: ReturnType<typeof userEvent.setup>) => {
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    await user.click(await within(nav).findByRole("button", { name: "Add project" }));
    return screen.findByRole("dialog", { name: "Command palette" });
  };

  it("clones from a URL and keeps the URL on failure", async () => {
    mock.fail("/api/clones", 1, 502, "clone_failed", "The remote refused.");
    const user = userEvent.setup();
    render(<App />);
    const palette = await openAddProject(user);
    await user.click(within(palette).getByRole("button", { name: /Clone a repository/ }));
    const dialog = await screen.findByRole("dialog", { name: "Clone a repository" });
    const field = within(dialog).getByLabelText("Git URL or owner/name");
    await user.type(field, "https://example.com/team/repo.git{Enter}");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("The remote refused.");
    expect(field).toHaveValue("https://example.com/team/repo.git");
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { name: /^Trust .+\?$/ }, { timeout: 3000 })).toBeInTheDocument();
  });

  it("creates a new project", async () => {
    const user = userEvent.setup();
    render(<App />);
    const palette = await openAddProject(user);
    await user.click(within(palette).getByRole("button", { name: /New project/ }));
    const dialog = await screen.findByRole("dialog", { name: "New project" });
    await user.type(within(dialog).getByLabelText("Name"), "fresh-idea{Enter}");
    expect(await screen.findByRole("heading", { name: /What should we build in/ })).toBeInTheDocument();
  });

  it("adds a local folder where it is, then asks for trust", async () => {
    const user = userEvent.setup();
    render(<App />);
    const palette = await openAddProject(user);
    const field = await within(palette).findByLabelText("Folder path");
    await user.clear(field);
    await user.type(field, "/Users/dev/code/site/{Enter}");
    expect(await screen.findByRole("heading", { name: /^Trust .+\?$/ })).toBeInTheDocument();
  });

  it("offers project actions on first run without opening setup or scanning history", async () => {
    mock.reset("first-run");
    useUi.getState().setPrefs({ welcomeDone: false });
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Open a project" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open folder" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Clone repository" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Connect provider" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
    expect(useUi.getState().welcomeStep).toBeNull();
    expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/history/sessions"))).toBe(false);
  });

  it("opens history import only when requested from first run", async () => {
    mock.reset("first-run");
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Import history" }));
    expect(await screen.findByRole("heading", { name: "Bring in your agent history" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Open a project" })).toBeNull();
    act(() => useUi.getState().setWelcomeStep(null));
  });

  it("opens the add-project flow from New project on the Welcome page", async () => {
    mock.reset("empty");
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "New project" }));
    const dialog = await screen.findByRole("dialog", { name: "New project" });
    await user.type(within(dialog).getByLabelText("Name"), "fresh-idea{Enter}");
    expect(await screen.findByRole("heading", { name: /What should we build in/ })).toBeInTheDocument();
  });

  it("leaves the home as the draft flow when there are projects, and reaches Welcome from the palette", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByRole("heading", { name: /What should we build in/ })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Projects" })).toBeNull();
    await user.keyboard("{Control>}k{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Search chats" });
    await user.click(within(palette).getByRole("button", { name: "Welcome" }));
    expect(await screen.findByRole("region", { name: "Projects" })).toBeInTheDocument();
    expect(window.location.hash).toBe("#/welcome");
  });

  it("opens straight on the draft flow, with nothing to set up", async () => {
    mock.reset("first-run");
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Open a project" })).toBeInTheDocument();
    expect(screen.getByRole("navigation", { name: "Workspace" })).toBeInTheDocument();
    expect(screen.queryByText(/set up/i)).toBeNull();
    expect(screen.queryByRole("link", { name: "Skill library settings" })).toBeNull();
  });

  it("says so quietly when skills are unavailable, and Settings can try again", async () => {
    mock.reset("no-skills");
    mock.failSetup();
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Open a project" })).toBeInTheDocument();
    await user.click(await screen.findByRole("link", { name: "Skill library settings" })); await user.click(await screen.findByRole("button", { name: "Skills library" }));
    await user.click(await screen.findByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/couldn't be reached/);
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Try again" })).toBeNull(), { timeout: 3000 });
    expect(screen.queryByRole("link", { name: "Skill library settings" })).toBeNull();
  });

  const renderSkills = () => { window.location.hash = "#/skills"; render(<App />); };
  it("adopts another library from Skills", async () => {
    const user = userEvent.setup();
    renderSkills(); await user.click(await screen.findByRole("button", { name: "Skills library" }));
    await screen.findByRole("button", { name: "Review update" });
    const advanced = await screen.findAllByText("Advanced");
    await user.click(advanced.at(-1)!);
    await user.click(await screen.findByRole("button", { name: "Use this folder" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Use this folder" })).toBeEnabled(), { timeout: 3000 });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("reviews incoming commits before updating the library", async () => {
    for (const thread of mock.threads) thread.active_run = null;
    const user = userEvent.setup();
    renderSkills(); await user.click(await screen.findByRole("button", { name: "Skills library" }));
    await user.click(await screen.findByRole("button", { name: "Review update" }));
    const dialog = await screen.findByRole("dialog", { name: "Update the library?" });
    expect(within(dialog).getByText("Add statechart review guidance")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Update" }));
    expect(await screen.findByText("The library is up to date.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Review update" })).toBeDisabled();
  });

  it("disables library updates while runs are active", async () => {
    renderSkills(); await userEvent.setup().click(await screen.findByRole("button", { name: "Skills library" }));
    expect(await screen.findByText(/runs are active/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Review update" })).toBeDisabled();
  });

  it("disables library changes with the reason", async () => {
    mock.patchWorkspace({ library: { ...mock.workspace.library!, dirty: true, dirty_files: ["skills/a.md"] } });
    renderSkills(); await userEvent.setup().click(await screen.findByRole("button", { name: "Skills library" }));
    expect(await screen.findByText(/local changes/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Review update" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Roll back" })).toBeDisabled();
  });

  it("keeps a failed unregister visible and retries without offering file deletion", async () => {
    const user = userEvent.setup();
    renderSettings("projects?project=mock%3Ap-site");
    await user.click(await screen.findByRole("button", { name: "Remove…" }));
    const dialog = await screen.findByRole("dialog", { name: /Remove.*marketing-site/ });
    expect(within(dialog).getByText("Orbyn stops tracking this project. Files on disk are not touched.")).toBeInTheDocument();
    expect(within(dialog).queryByRole("checkbox")).toBeNull();
    const confirm = within(dialog).getByRole("button", { name: "Remove project" });
    mock.fail("/api/projects/p-site", 1, 409, "thread_busy", "One of this project's threads is running.");
    await user.click(confirm);
    expect(await within(dialog).findByText(/threads is running/)).toBeInTheDocument();
    for (const thread of mock.threads) if (thread.project_id === "p-site") thread.active_run = null;
    await user.click(confirm);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: /Remove.*marketing-site/ })).toBeNull());
    expect(await screen.findByText("Choose a project to manage its name, icon, checkouts and actions.")).toBeInTheDocument();
  });

  it("shows the selected branch in the thread row's details", async () => {
    go("#/threads/t-approval");
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = await within(nav).findByRole("link", { name: /Add approval timeout/ });
    expect(row).toHaveAccessibleDescription(/approval-timeout/);
  });

  it("offers sign-in when the service asks for it, then opens", async () => {
    mock.reset("remote");
    const user = userEvent.setup();
    render(<App />);
    await user.type(await screen.findByLabelText("Access key"), "wrong");
    await user.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("isn't valid");
    await user.clear(screen.getByLabelText("Access key"));
    await user.type(screen.getByLabelText("Access key"), "orbyn-demo-key");
    await user.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("navigation", { name: "Workspace" })).toBeInTheDocument();
  });

  it("offers retry when the service can't be reached", async () => {
    mock.reset("offline");
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("Can't reach Orbyn")).toBeInTheDocument();
    mock.reset("default");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("navigation", { name: "Workspace" })).toBeInTheDocument();
  });

  it("renders a thread's log, tool calls and pending approval", async () => {
    go("#/threads/t-approval");
    render(<App />);
    expect(await screen.findByText(/the engine hangs/)).toBeInTheDocument();
    expect(await screen.findByText(/Searched for “expire_open”/)).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Plan" })).toBeInTheDocument();
    expect(await screen.findByRole("article", { name: "Run the core test suite" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop" })).toBeVisible();
  });

  it("streams a run to completion", async () => {
    const user = userEvent.setup();
    go("#/threads/t-empty");
    const view = render(<App />);
    try {
      const input = await screen.findByLabelText(/^Message/);
      await user.type(input, "go");
      vi.useFakeTimers();
      fireEvent.keyDown(input, { key: "Enter", code: "Enter" });
      // The mock emits one word per timer. Advance the script explicitly so
      // jsdom rendering speed cannot turn a working stream into a timeout.
      await act(async () => { await vi.advanceTimersByTimeAsync(20); });
      expect(screen.getByText("scripted reply")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Stop" })).toBeVisible();
      await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
      expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
      expect(screen.getByText("go")).toBeInTheDocument();
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  });

  it("cancels a run and expires its approvals", async () => {
    const user = userEvent.setup();
    go("#/threads/t-site-approval");
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Stop" }));
    // The stopped turn folds; its rows mount when the fold is opened.
    await user.click(await screen.findByRole("button", { name: /^You stopped/ }));
    await waitFor(() => expect(screen.getByText("Stopped")).toBeInTheDocument());
    expect(await screen.findByText("Expired")).toBeInTheDocument();
    await waitFor(() => expect(document.querySelector(".thread-state")).toHaveTextContent("Cancelled"));
  });

  it("sends a refused run to trust and comes back to the thread", async () => {
    const user = userEvent.setup();
    const { threads } = mock;
    expect(threads.length).toBeGreaterThan(0);
    const created = mock.handle("POST", "/api/threads", {
      project_id: "p-new",
      engine: "claude",
      title: "Untrusted",
    }).body as { id: string };
    go(`#/threads/${created.id}`);
    render(<App />);
    await user.type(await screen.findByLabelText(/^Message/), "go{Enter}");
    expect(await screen.findByRole("heading", { name: /^Trust .+\?$/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Trust folder" }));
    await waitFor(() => expect(window.location.hash).toBe(`#/threads/${created.id}`));
    expect(await screen.findByLabelText(/^Message/)).toHaveValue("go");
  });

  it("recovers an Engines failure with retry", async () => {
    mock.fail("/api/engines", 1);
    const user = userEvent.setup();
    renderSettings("providers");
    const failure = await screen.findByText("Couldn't load providers");
    const notice = failure.closest<HTMLElement>('[role="alert"]');
    if (!notice) throw new Error("Expected an actionable provider error");
    await user.click(within(notice).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "Claude Code" })).toBeInTheDocument();
  });

  it("confirms an engine update and refuses during an active run", async () => {
    const user = userEvent.setup();
    renderSettings("providers");
    await user.click(await screen.findByRole("button", { name: "Claude Code" }));
    await user.click(await screen.findByRole("button", { name: "Update to 2.1.20" }));
    const dialog = await screen.findByRole("dialog", { name: "Update Claude Code?" });
    expect(within(dialog).getByText("npm install -g @anthropic-ai/claude-code")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Update" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("active run");
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeEnabled();
  });

  it("keeps native sign-in separate from the explicit Codex API key choice", async () => {
    const user = userEvent.setup();
    renderSettings("providers");
    await user.click(await screen.findByRole("button", { name: "Codex" }));
    await screen.findByRole("heading", { name: "Codex" });
    await user.click(await screen.findByRole("tab", { name: "Connections" }));
    expect(screen.getByRole("button", { name: "Copy sign-in command" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sign in with ChatGPT" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use device code" })).toBeInTheDocument();
    expect(screen.getByText("API key sign-in")).toBeInTheDocument();
    const apiKey = screen.getByLabelText("OpenAI API key");
    expect(apiKey).toHaveValue("");
    expect(apiKey).toHaveAttribute("type", "password");
    expect(screen.getByText(/The key is not kept in this form/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save API key" })).toBeDisabled();
  });

  it("keeps Settings open and returns focus when Escape leaves a provider sub-view", async () => {
    const user = userEvent.setup();
    renderSettings("providers");
    const add = await screen.findByRole("button", { name: "Add provider" });
    add.focus();
    await user.keyboard("{Enter}");
    const search = await screen.findByLabelText("Search providers");
    await waitFor(() => expect(search).toHaveFocus());
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Add provider" })).toHaveFocus());
    expect(window.location.hash).toBe("#/settings/providers");
    const codex = await screen.findByRole("button", { name: "Codex" });
    codex.focus();
    await user.keyboard("{Enter}");
    const heading = await screen.findByRole("heading", { name: "Codex" });
    await waitFor(() => expect(heading).toHaveFocus());
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Codex" })).toHaveFocus());
    expect(window.location.hash).toBe("#/settings/providers");
  });

  it("keeps Codex terminal login separate from optional API key sign-in", async () => {
    const user = userEvent.setup();
    renderSettings("providers");
    await user.click(await screen.findByRole("button", { name: "Codex" }));
    await user.click(await screen.findByRole("tab", { name: "Connections" }));
    const copy = screen.getByRole("button", { name: "Copy sign-in command" });
    expect(copy).toBeEnabled();
    const login = copy.closest(".pw-row-actions");
    expect(login).toHaveTextContent("codex login");
    expect(login?.querySelector('input[type="password"]')).toBeNull();
    expect(login?.textContent).not.toMatch(/api key|paste your token/i);
    const key = screen.getByLabelText("OpenAI API key");
    expect(Array.from(document.querySelectorAll('input[type="password"]'))).toEqual([key]);
    expect(key).toHaveValue("");
    expect(key).not.toBeRequired();
    expect(key).toHaveAttribute("autocomplete", "off");
    expect(screen.getByRole("button", { name: "Save API key" })).toBeDisabled();
    expect(document.body.textContent).not.toMatch(/paste your token/i);
  });

  it("shows the thread activity surface with real data only", async () => {
    go("#/threads/t-approval");
    window.matchMedia = ((query: string) => ({
      media: query, matches: query.includes("min-width"),
      addEventListener: () => undefined, removeEventListener: () => undefined,
    })) as unknown as typeof window.matchMedia;
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Thread menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Details" }));
    const context = await screen.findByRole("complementary", { name: "Thread context" });
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
    expect(within(context).getByRole("tab", { name: "Activity" })).toHaveAttribute("aria-selected", "true");
    expect(await within(context).findByRole("button", { name: "Details", pressed: true })).toBeVisible();
    await user.click(within(context).getByRole("button", { name: "Events" }));
    expect(await within(context).findByRole("button", { name: "Activity scope" })).toBeInTheDocument();
    expect(within(context).getByText("Latest run · Awaiting approval")).toBeInTheDocument();
    expect(within(context).queryByText("Commit")).toBeNull();
    expect(within(document.querySelector<HTMLElement>(".topbar")!).getByText("approval-timeout")).toBeInTheDocument();
  });

  it("opens the command palette and goes to a result", async () => {
    const user = userEvent.setup();
    render(<App />);
    await screen.findAllByText("Upgrade tokio and fix the fallout");
    await user.keyboard("{Control>}k{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Search chats" });
    await user.type(within(palette).getByRole("combobox"), "tokio{Enter}");
    await waitFor(() => expect(window.location.hash).toBe("#/threads/t-failed"));
    expect(screen.queryByRole("dialog", { name: "Search chats" })).toBeNull();
  });

  it("opens the file picker while saved keybindings are still loading", async () => {
    const user = userEvent.setup();
    const fetch = globalThis.fetch;
    let releaseKeybindings = () => {};
    const keybindingsReady = new Promise<void>((resolve) => { releaseKeybindings = resolve; });
    vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
      if (input === "/api/keybindings") await keybindingsReady;
      return fetch(input, init);
    });
    try {
      go("#/threads/t-done");
      render(<App />);
      await screen.findByRole("textbox", { name: /^Message/ });
      await user.keyboard("{Control>}p{/Control}");
      const palette = await screen.findByRole("dialog", { name: "Command palette" });
      expect(within(palette).getByRole("combobox", { name: "Search" })).toHaveAttribute("placeholder", "Go to file");
    } finally {
      await act(async () => { releaseKeybindings(); });
    }
  });

  it("palette-go-to-file: Ctrl+P opens the palette as Go to file, its rows are the checkout's files from the search, and picking one opens it in a panel tab", async () => {
    const user = userEvent.setup();
    const search = vi.spyOn(api, "searchFiles").mockResolvedValue([
      { path: "src/auth/redirect.ts", line: 0, text: "" },
      { path: "src/auth/session.ts", line: 0, text: "" },
    ]);
    go("#/threads/t-done");
    render(<App />);
    await screen.findByRole("textbox", { name: /^Message/ });
    await user.keyboard("{Control>}p{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Command palette" });
    const field = within(palette).getByRole("combobox", { name: "Search" });
    expect(field).toHaveAttribute("placeholder", "Go to file");
    await user.type(field, "auth");
    // The rows are the paths the file search answered for this thread, not the palette's own actions or threads.
    expect(await within(palette).findByText("src/auth/redirect.ts")).toBeInTheDocument();
    expect(within(palette).getByText("src/auth/session.ts")).toBeInTheDocument();
    expect(search).toHaveBeenCalledWith("t-done", "auth", false, expect.anything(), undefined);
    await user.click(within(palette).getByText("src/auth/session.ts"));
    expect(screen.queryByRole("dialog", { name: "Command palette" })).toBeNull();
    const ui = useUi.getState();
    expect(ui.panelOpen).toBe(true);
    expect(ui.panelTab).toBe(fileTabId({ kind: "thread", path: "src/auth/session.ts" }));
    search.mockRestore();
  });

  /** Ctrl+P on a thread, then `redir` typed, with the checkout's search answering `answer`. */
  async function goToFile(answer: () => ReturnType<typeof api.searchFiles>) {
    const user = userEvent.setup();
    const search = vi.spyOn(api, "searchFiles").mockImplementation(answer);
    go("#/threads/t-done");
    render(<App />);
    await screen.findByRole("textbox", { name: /^Message/ });
    await user.keyboard("{Control>}p{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Command palette" });
    await user.type(within(palette).getByRole("combobox", { name: "Search" }), "redir");
    return { user, palette, search };
  }

  it("palette-go-to-file: each row is a file icon and the path, under the Go to file heading, and nothing else", async () => {
    const { palette, search } = await goToFile(async () => [
      { path: "auth/redirect.ts", line: 0, text: "" },
      { path: "auth/redirect.test.ts", line: 0, text: "" },
      { path: "web/pages/redirectNotice.tsx", line: 0, text: "" },
    ]);
    await within(palette).findByText("auth/redirect.ts");
    expect(palette.querySelector(".palette-group")).toHaveTextContent("Go to file");
    const rows = [...palette.querySelectorAll<HTMLButtonElement>("#palette-list button")];
    expect(rows.map((row) => row.textContent)).toEqual(["auth/redirect.ts", "auth/redirect.test.ts", "web/pages/redirectNotice.tsx"]);
    for (const row of rows) {
      expect(row.querySelector("svg")).not.toBeNull();
      expect(row.querySelectorAll("span")).toHaveLength(1);
    }
    search.mockRestore();
  });

  it("palette-go-to-file: Enter opens the highlighted file in a panel tab and closes the palette", async () => {
    const { user, palette, search } = await goToFile(async () => [
      { path: "auth/redirect.ts", line: 0, text: "" },
      { path: "auth/redirect.test.ts", line: 0, text: "" },
    ]);
    await within(palette).findByText("auth/redirect.ts");
    await user.keyboard("{ArrowDown}{Enter}");
    expect(screen.queryByRole("dialog", { name: "Command palette" })).toBeNull();
    const ui = useUi.getState();
    expect(ui.panelOpen).toBe(true);
    expect(ui.panelTab).toBe(fileTabId({ kind: "thread", path: "auth/redirect.test.ts" }));
    search.mockRestore();
  });

  it("palette-go-to-file: a search that finds nothing says No results", async () => {
    const { palette, search } = await goToFile(async () => []);
    expect(await within(palette).findByText("No results")).toBeInTheDocument();
    expect(palette.querySelectorAll("#palette-list button")).toHaveLength(0);
    search.mockRestore();
  });

  it("palette-go-to-file: a repository that is not trusted gets a note instead of an empty list", async () => {
    const { palette, search } = await goToFile(async () => {
      throw new ApiFailure("repo_untrusted", "Trust this repository to search its files.", 409);
    });
    const note = await within(palette).findByRole("status");
    expect(note).toHaveTextContent("Trust this repository to search its files.");
    expect(within(palette).queryByText("No results")).toBeNull();
    expect(palette.querySelectorAll("#palette-list button")).toHaveLength(0);
    search.mockRestore();
  });

  it("settles a thread from its menu", async () => {
    const user = userEvent.setup();
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = (await within(nav).findByText("Explain how the event log resumes")).closest("a");
    fireEvent.contextMenu(row as HTMLElement);
    await user.click(await screen.findByRole("menuitem", { name: "Settle thread" }));
    await waitFor(() => expect(mock.threads.find((t) => t.id === "t-done")?.lifecycle?.settled_at).not.toBeNull());
  });

  it("opens the row's context menu on a long touch press, and not on a short tap or a drag", async () => {
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = (await within(nav).findByText("Explain how the event log resumes")).closest("a") as HTMLElement;
    const touch = (type: string, over: Record<string, number> = {}) =>
      fireEvent(row, Object.assign(new MouseEvent(type, { bubbles: true, cancelable: true, clientX: 40, clientY: 60, ...over }), { pointerType: "touch" }));
    vi.useFakeTimers();
    // A short tap opens nothing.
    touch("pointerdown");
    touch("pointerup");
    await act(async () => { await vi.advanceTimersByTimeAsync(650); });
    expect(screen.queryByRole("menu")).toBeNull();
    // (A press that moves is covered by longPress.test.ts, with fake timers.)
    // A long press holds still and opens the menu with the same actions as the strip.
    touch("pointerdown");
    await act(async () => { await vi.advanceTimersByTimeAsync(650); });
    expect(screen.getByRole("menu")).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Settle thread" })).toBeInTheDocument();
    expect(screen.getByRole("menuitem", { name: "Snooze" })).toBeInTheDocument();
    touch("pointerup");
  });

  it("shows a hover card for a row after the delay", async () => {
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = (await within(nav).findByText("Explain how the event log resumes")).closest("a") as HTMLElement;
    fireEvent.pointerEnter(row, { pointerType: "mouse" });
    expect(screen.queryByRole("tooltip")).toBeNull();
    const card = await screen.findByRole("tooltip");
    expect(card).toHaveTextContent("Claude Code, claude-opus-5-5");
    fireEvent.pointerLeave(row);
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
  });

  it("closes the hover card on a right-click and does not bring it back over the menu", async () => {
    render(<App />);
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    const row = (await within(nav).findByText("Explain how the event log resumes")).closest("a") as HTMLElement;
    fireEvent.pointerEnter(row, { pointerType: "mouse" });
    await screen.findByRole("tooltip");
    fireEvent.contextMenu(row);
    expect(screen.queryByRole("tooltip")).toBeNull();
    expect(await screen.findByRole("menu")).toBeInTheDocument();
    // The right-click focuses the row afterwards; that must not start the card again.
    vi.useFakeTimers();
    row.focus();
    await act(async () => { await vi.advanceTimersByTimeAsync(700); });
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it.each([1100, 1700, 2400])("does not open the panel by itself when a thread opens at %i px", async (width) => {
    setViewportWidth(width);
    useUi.setState({ panelOpen: false });
    go("#/threads/t-done");
    render(<App />);
    await screen.findByRole("button", { name: "Show side panel" });
    expect(screen.queryByRole("tablist", { name: "Panel tabs" })).toBeNull();
    expect(useUi.getState().panelOpen).toBe(false);
  });

  it("shows the chat, not the panel, on a phone-width window when the panel was opened on a wide one", async () => {
    setViewportWidth(1700);
    useUi.setState({ panelOpen: true });
    setViewportWidth(420);
    go("#/threads/t-done");
    const { container } = render(<App />);
    await waitFor(() => expect(container.querySelector(".thread-main")).not.toBeNull());
    await waitFor(() => expect(useUi.getState().desktopPanelOpen).toBe(true));
    expect(container.querySelector(".thread-main")).not.toHaveAttribute("hidden");
    expect(useUi.getState().panelOpen).toBe(false);
  });

  it("keeps the panel open from one thread to the next once it was opened, at any width", async () => {
    setViewportWidth(1700);
    useUi.setState({
      panelOpen: true,
      layouts: { "t-done": { panelTab: "diff", panelTabOrder: ["diff", "browser", "activity", "tools"], panelTabsClosed: ["tools"], terminalOpen: false, panelMaximized: false, panelWidth: null, sideChat: null } },
    });
    go("#/threads/t-done");
    render(<App />);
    const row = await screen.findByRole("tablist", { name: "Panel tabs" });
    expect(within(row).getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("button", { name: "Open a tab" })).toBeInTheDocument();
  });

  it("opens an empty thread as a draft, with the project in the heading", async () => {
    go("#/threads/t-empty");
    render(<App />);
    expect(await screen.findByRole("heading", { name: "What should we build in marketing-site?" })).toBeInTheDocument();
    expect(screen.getByText("Current checkout")).toBeInTheDocument();
  });

  it("sets the panel animation duration from Appearance", async () => {
    renderSettings("appearance"); await userEvent.setup().click(await screen.findByRole("button", { name: "More appearance" }));
    const slider = await screen.findByRole("spinbutton", { name: /Panel animations/ });
    expect(slider).toHaveValue(300);
    fireEvent.change(slider, { target: { value: "240" } });
    expect(localStorage.getItem("orbyn.prefs.v1")).toContain('"panelAnimationMs":240');
  });

  it("switches and remembers the theme", async () => {
    const user = userEvent.setup();
    renderSettings("appearance");
    const theme = await screen.findByRole("radiogroup", { name: "Theme" });
    expect(within(theme).getByRole("radio", { name: "Dark" })).toBeChecked();
    await user.click(within(theme).getByRole("radio", { name: "Light" }));
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(localStorage.getItem("orbyn.prefs.v1")).toContain('"theme":"light"');
    await user.click(within(theme).getByRole("radio", { name: "Dim" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.dataset.preset).toBe("dim");
    expect(within(theme).getByRole("radio", { name: "Dim" })).toBeChecked();
    await user.click(within(theme).getByRole("radio", { name: "Dark" }));
    expect(document.documentElement.dataset.preset).toBeUndefined();
  });

  it("keeps the page behind settings mounted but hidden", async () => {
    const { container } = renderSettings("appearance");
    await screen.findByRole("region", { name: "Settings" });
    const behind = container.querySelector(".main-view");
    expect(behind).not.toBeNull();
    expect(behind).toHaveAttribute("hidden");
    // Not inert: the theme editor's element picker shows this page again and cannot point at inert content.
    expect(behind).not.toHaveAttribute("inert");
    expect(behind?.childElementCount).toBeGreaterThan(0);
  });

  it("toggles data-inspecting while keeping the covered thread mounted in .main-view", async () => {
    const user = userEvent.setup();
    go("#/threads/t-done");
    const { container } = render(<App />);
    await screen.findByRole("button", { name: "Show side panel" });

    const nav = screen.getByRole("navigation", { name: "Workspace" });
    await user.click(nav.querySelector<HTMLAnchorElement>('a[href="#/settings"]')!);
    const settingsRegion = await screen.findByRole("region", { name: "Settings" });
    await user.click(within(settingsRegion).getByRole("link", { name: "Appearance" })); await user.click(await screen.findByRole("button", { name: "More appearance" }));
    await user.click(await screen.findByRole("button", { name: "Edit…" }));
    await user.click(await screen.findByRole("button", { name: "Inspect" }));

    expect(document.documentElement.dataset.inspecting).toBe("true");
    const behind = container.querySelector(".main-view");
    expect(behind).not.toBeNull();
    expect(behind).toHaveAttribute("hidden");
    expect(behind).not.toHaveAttribute("inert");
    expect(within(behind as HTMLElement).getByRole("button", { name: "Show side panel", hidden: true })).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(document.documentElement.dataset.inspecting).toBeUndefined();
    expect(await screen.findByText("Nothing picked. The colours are as they were.")).toBeInTheDocument();
  });

  it("says an address names no screen instead of drawing another page", async () => {
    go("#/nonsense/deeper");
    render(<App />);
    expect(await screen.findByText("Page not found")).toBeInTheDocument();
    // The address is kept, so the page can say what was asked for.
    expect(window.location.hash).toBe("#/nonsense/deeper");
    // The negative: the generic fallback (the draft home) is not drawn in its place.
    expect(screen.queryByRole("heading", { name: /What should we build in/ })).toBeNull();
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    expect(screen.getByRole("link", { name: "Back to workspace" })).toBeInTheDocument();
  });

  it("closes Settings back to the page it covered, adding no history entry", async () => {
    const user = userEvent.setup();
    go("#/threads/t-done");
    render(<App />);
    await screen.findByRole("button", { name: "Show side panel" });
    const length = window.history.length;
    const nav = screen.getByRole("navigation", { name: "Workspace" });
    await user.click(nav.querySelector<HTMLAnchorElement>('a[href="#/settings"]')!);
    expect(await screen.findByRole("region", { name: "Settings" })).toBeInTheDocument();
    // Opening Settings is a new place, so it has its own entry — and it is Settings' own entry, marked,
    // not one the browser pushed behind the router's back.
    expect(window.history.length).toBe(length + 1);
    expect(window.history.state).toMatchObject({ orbynSettings: true });

    expect(screen.queryByRole("button", { name: "Close settings" })).toBeNull();
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(window.location.hash).toBe("#/threads/t-done"));
    expect(screen.queryByRole("region", { name: "Settings" })).toBeNull();
    // Closing added nothing: one entry for the visit and no second one to back out of.
    expect(window.history.length).toBe(length + 1);
    expect(window.history.length).not.toBe(length + 2);
    expect(window.history.state).not.toMatchObject({ orbynSettings: true });
  });

  it("says a thread id no thread has is not there, in the known thread route", async () => {
    go("#/threads/does-not-exist");
    render(<App />);
    expect(await screen.findByText("Thread not found")).toBeInTheDocument();
    // The negative: the draft is not drawn under it, and the thread page is the one showing.
    expect(screen.queryByRole("heading", { name: /What should we build in/ })).toBeNull();
    expect(screen.getByRole("link", { name: "Back to workspace" })).toBeInTheDocument();
  });

  it("still renders a known route as itself", async () => {
    go("#/threads/t-done");
    render(<App />);
    expect(await screen.findByRole("button", { name: "Show side panel" })).toBeInTheDocument();
    // The negative: a route with a real subject draws neither not-found state.
    expect(screen.queryByText("Thread not found")).toBeNull();
    expect(screen.queryByText("Page not found")).toBeNull();
  });
});
