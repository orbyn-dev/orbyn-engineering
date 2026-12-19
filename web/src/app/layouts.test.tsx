import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../test-support";
import { useUi } from "../product/state/ui";
import { navigate } from "../product/state/route";
import "./routeScreens.test-support";
import { App } from "./App";
import { useSidebarDrawer } from "../product/shell/sidebarDrawer";

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, terminalOpen: false });
  useSidebarDrawer.setState({ open: false });
  window.location.hash = "#/threads/t-done";
});

const panel = () => screen.queryByRole("complementary", { name: "Thread context" });
const sidebar = () => screen.queryByRole("navigation", { name: "Workspace" });
const thread = () => document.querySelector(".thread-main") as HTMLElement | null;
// The first render of the whole app can take longer than the default wait on a busy machine.
const showPanel = () => screen.findByRole("button", { name: "Show side panel" }, { timeout: 8000 });

/**
 * The mock's saved-shortcuts sample is short, and the shell uses its rules instead of the fallbacks;
 * the service saves the sidebar key by default, so serve it for the keys these tests press.
 */
function withSidebarShortcut() {
  const real = globalThis.fetch;
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    const response = await real(input, init);
    if (String(input) !== "/api/keybindings") return response;
    const view = (await response.json()) as { rules: unknown[] };
    return new Response(
      JSON.stringify({ ...view, rules: [...view.rules, { key: "mod+b", command: "sidebar.toggle", when: null, remove: false }] }),
      { status: 200, headers: { "Content-Type": "application/json" } },
    );
  });
}

describe("layouts by window width", () => {
  it("uses a reversible Focus view without persisting a collapsed sidebar", async () => {
    const user = userEvent.setup();
    useUi.setState({ sidebarCollapsed: false });
    setViewportWidth(1160);
    render(<App />);
    await user.click(await showPanel());
    const tab = useUi.getState().panelTab;
    expect(panel()).toBeVisible();
    expect(screen.queryByRole("button", { name: "Focus view" })).toBeNull();
    expect(sidebar()).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Search chats" }));
    await user.click(await screen.findByRole("button", { name: /^Focus view/ }));
    expect(sidebar()).toBeNull();
    expect(screen.getByRole("button", { name: "Exit Focus" })).toBeVisible();
    await waitFor(() => expect(panel()).toBeNull());
    expect(useUi.getState().sidebarCollapsed).toBe(false);
    expect(useUi.getState().panelOpen).toBe(true);
    await user.keyboard("{Control>}k{/Control}");
    await user.click(await screen.findByRole("button", { name: /^Exit Focus view/ }));
    expect(sidebar()).toBeVisible();
    expect(panel()).toBeVisible();
    expect(useUi.getState().panelTab).toBe(tab);
    expect(screen.getByRole("textbox", { name: /^Message/ })).toHaveFocus();
    await user.keyboard("{Control>}k{/Control}");
    await user.click(await screen.findByRole("button", { name: /^Focus view/ }));
    expect(sidebar()).toBeNull();
    await user.click(screen.getByRole("button", { name: "Exit Focus" }));
    expect(sidebar()).toBeVisible();
    expect(panel()).toBeVisible();
    expect(screen.getByRole("textbox", { name: /^Message/ })).toHaveFocus();
  });

  it("keeps Search reachable from the title bar on a narrow window", async () => {
    setViewportWidth(375);
    const user = userEvent.setup();
    render(<App />);
    const search = await screen.findByRole("button", { name: "Search chats" }, { timeout: 8000 });
    expect(search).toBeVisible();
    await user.click(search);
    expect(await screen.findByRole("dialog", { name: "Search chats" })).toBeVisible();
  });

  it("docks the sidebar, the thread and the panel from 1160 px", async () => {
    setViewportWidth(1160);
    const user = userEvent.setup();
    render(<App />);
    await user.click(await showPanel());
    expect(sidebar()).toBeInTheDocument();
    expect(panel()).toHaveAttribute("data-mode", "docked");
    expect(thread()).not.toHaveAttribute("hidden");
  });

  it("layout-medium, layout-medium-panel: keeps the sidebar docked from 900 to 1159 px and floats the panel over the thread", async () => {
    setViewportWidth(1159);
    const user = userEvent.setup();
    render(<App />);
    const button = await showPanel();
    expect(button).toHaveAttribute("aria-pressed", "false");
    await user.click(button);
    expect(sidebar()).toBeInTheDocument();
    expect(panel()).toHaveAttribute("data-mode", "overlay");
    // Non-modal: the thread stays where it was, mounted and not hidden.
    expect(thread()).not.toHaveAttribute("hidden");
    expect(button).toHaveAttribute("aria-pressed", "true");
  });

  it("layout-medium-panel: closes the overlay with Escape and returns focus to the header button, or with the button itself", async () => {
    setViewportWidth(1000);
    const user = userEvent.setup();
    render(<App />);
    const button = await showPanel();
    await user.click(button);
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    await user.click(screen.getByRole("menuitem", { name: "Tools" }));
    expect(panel()).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(useUi.getState().panelOpen).toBe(false));
    expect(button).toHaveFocus();
    await user.click(button);
    expect(useUi.getState().panelOpen).toBe(true);
    await user.click(button);
    expect(useUi.getState().panelOpen).toBe(false);
  });

  it("layout-medium-settings: keeps the conversation rail out of Settings and hides its own sidebar with the shared shortcut", async () => {
    setViewportWidth(960);
    window.location.hash = "#/settings/general";
    withSidebarShortcut();
    const user = userEvent.setup();
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Settings" }, { timeout: 8000 });
    expect(sidebar()).not.toBeInTheDocument();
    const shell = container.querySelector(".shell");
    const page = container.querySelector(".settings-page");
    expect(shell).toHaveAttribute("data-nav", "shown");
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toBeVisible();
    await user.keyboard("{Control>}b{/Control}");
    await waitFor(() => expect(useUi.getState().sidebarCollapsed).toBe(true));
    expect(sidebar()).not.toBeInTheDocument();
    expect(shell).not.toHaveAttribute("data-drawer");
    expect(shell).toHaveAttribute("data-nav", "hidden");
    expect(page).toHaveAttribute("data-sidebar-collapsed", "true");
    expect(screen.getByRole("button", { name: "Show sidebar" })).toBeVisible();
  });

  it("layout-small, layout-small-sidebar: folds the sidebar into a drawer from 600 to 899 px, opened from the title bar over a scrim", async () => {
    setViewportWidth(899);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await showPanel();
    expect(sidebar()).not.toBeInTheDocument();
    const toggle = screen.getByRole("button", { name: "Show sidebar" });
    await user.click(toggle);
    expect(sidebar()).toBeInTheDocument();
    expect(container.querySelector(".drawer-scrim")).not.toBeNull();
    expect(container.querySelector(".shell")).toHaveAttribute("data-drawer", "open");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
    expect(toggle).toHaveFocus();
  });

  it("layout-minimum: at 720 px the thread keeps its title, Show side panel and Thread menu, the message box, with the sidebar folded away", async () => {
    setViewportWidth(720);
    render(<App />);
    await showPanel();
    expect(sidebar()).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Show sidebar" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Explain how the event log resumes" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Thread menu" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Details" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Terminal" })).toBeNull();
    expect(screen.getByRole("textbox", { name: "Message Explain how the event log resumes" })).toHaveAttribute("placeholder", "Ask anything. @ files, $ skills, / commands");
    expect(screen.getByRole("button", { name: "Attach files" })).toBeVisible();
    expect(panel()).not.toBeInTheDocument();
  });

  it("layout-small-sidebar: closes the drawer on the scrim and on choosing a thread", async () => {
    setViewportWidth(720);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await showPanel();
    await user.click(screen.getByRole("button", { name: "Show sidebar" }));
    await user.click(container.querySelector(".drawer-scrim")!);
    expect(sidebar()).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show sidebar" }));
    const row = await within(sidebar()!).findByText("Upgrade tokio and fix the fallout");
    await user.click(row);
    await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
    expect(window.location.hash).not.toBe("#/threads/t-done");
  });

  it("layout-small-panel: opens the drawer or the panel, never both", async () => {
    setViewportWidth(800);
    const user = userEvent.setup();
    render(<App />);
    await user.click(await showPanel());
    expect(panel()).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show sidebar" }));
    expect(sidebar()).toBeInTheDocument();
    expect(useUi.getState().panelOpen).toBe(false);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
    await user.click(screen.getByRole("button", { name: "Show side panel" }));
    expect(useUi.getState().panelOpen).toBe(true);
    await user.click(screen.getByRole("button", { name: "Show side panel" }));
    act(() => useSidebarDrawer.getState().setOpen(true));
    await user.click(screen.getByRole("button", { name: "Show side panel" }));
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useSidebarDrawer.getState().open).toBe(false);
  });

  it("layout-phone: is the phone layout under 600 px: the panel is a sheet that replaces the thread", async () => {
    setViewportWidth(599);
    useUi.setState({ layoutKey: "t-done", panelOpen: false, panelTab: "activity" });
    render(<App />);
    // A phone-width window does not take the remembered choice; the person opens the sheet.
    await waitFor(() => expect(thread()).not.toBeNull(), { timeout: 8000 });
    act(() => useUi.getState().togglePanel("activity"));
    await screen.findByRole("button", { name: "Back to thread" }, { timeout: 8000 });
    expect(panel()).toHaveAttribute("data-mode", "sheet");
    expect(thread()).toHaveAttribute("hidden");
    expect(screen.queryByRole("button", { name: "Show side panel" })).not.toBeInTheDocument();
  });
});

describe("the phone's panel button", () => {
  const openSheet = async () => {
    setViewportWidth(390);
    useUi.setState({ layoutKey: "t-done", panelOpen: false });
    const user = userEvent.setup();
    render(<App />);
    const button = await showPanel();
    await user.click(button);
    await screen.findByRole("button", { name: "Back to thread" }, { timeout: 8000 });
    return user;
  };

  it("phone-panel-button: the Layout group draws Show side panel and Thread menu (max 3 right controls with Git), never pressed", async () => {
    setViewportWidth(390);
    useUi.setState({ layoutKey: "t-done", panelOpen: false });
    render(<App />);
    const button = await showPanel();
    const names = within(button.closest('[role="group"][aria-label="Layout"]') as HTMLElement)
      .getAllByRole("button")
      .map((one) => one.getAttribute("aria-label") ?? one.textContent);
    expect(names).toEqual(["Show side panel", "Thread menu"]);
    const topbar = button.closest(".topbar") as HTMLElement;
    const rightControls = [...topbar.querySelectorAll<HTMLElement>(":scope > .git-trigger, :scope > .layout-toggles button")];
    expect(rightControls.length).toBeLessThanOrEqual(3);
    expect(button).toHaveAttribute("data-panel-toggle");
    expect(button).not.toHaveAttribute("aria-pressed");
    expect(panel()).not.toBeInTheDocument();
  });

  it("keeps .layout-toggles to Show side panel and Thread menu even on linked and multi-repo threads, placing chips in .crumbs", async () => {
    const real = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
      if (String(input) === "/api/threads/t-done/family") {
        const res = await real("/api/threads/t-done");
        const root = (await res.json()) as { id: string; title: string; lifecycle?: Record<string, unknown> };
        const fork = { ...root, id: "t-fork", title: "Forked thread", lifecycle: { ...root.lifecycle, parent_thread_id: "t-done", relation: "fork" } };
        return new Response(JSON.stringify({ thread_id: "t-done", root_thread_id: "t-done", threads: [root, fork] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return real(input, init);
    });
    setViewportWidth(1280);
    useUi.setState({ layoutKey: "t-done", panelOpen: false });
    const linked = render(<App />);
    const toggle = await showPanel();
    const topbar = toggle.closest(".topbar") as HTMLElement;
    const linkedChip = await within(topbar).findByRole("button", { name: "Linked threads" }, { timeout: 8000 });
    expect(topbar.querySelector(".crumbs")).toContainElement(linkedChip);
    const toggles = topbar.querySelector<HTMLElement>(".layout-toggles")!;
    expect(within(toggles).getAllByRole("button").map((one) => one.getAttribute("aria-label") ?? one.textContent)).toEqual([
      "Show side panel",
      "Thread menu",
    ]);
    linked.unmount();

    setViewportWidth(390);
    window.location.hash = "#/threads/t-multi-repo";
    useUi.setState({ layoutKey: "t-multi-repo", panelOpen: false });
    render(<App />);
    const phoneToggle = await showPanel();
    const phoneTopbar = phoneToggle.closest(".topbar") as HTMLElement;
    const reposChip = await within(phoneTopbar).findByRole("button", { name: /^Repos / }, { timeout: 8000 });
    expect(phoneTopbar.querySelector(".crumbs")).toContainElement(reposChip);
    const phoneToggles = phoneTopbar.querySelector<HTMLElement>(".layout-toggles")!;
    expect(within(phoneToggles).getAllByRole("button").map((one) => one.getAttribute("aria-label") ?? one.textContent)).toEqual([
      "Show side panel",
      "Thread menu",
    ]);
  });

  it("keeps the topbar single-row and the hero composer in-flow without position: absolute overlap", () => {
    const threadCss = readFileSync(join(process.cwd(), "src/features/thread/styles/thread-core.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const threadAttachmentsCss = readFileSync(join(process.cwd(), "src/features/thread/styles/thread-attachments.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const composerCss = readFileSync(join(process.cwd(), "src/styles/composer.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

    expect(threadCss).toMatch(/\.thread-main > \.topbar\s*\{[^}]*flex-wrap:\s*nowrap;/s);
    const mobileBlock = /@media \(max-width: 599px\)\s*\{([\s\S]*?)\n\}/.exec(threadAttachmentsCss)?.[1] ?? "";
    expect(mobileBlock).toMatch(/\.thread-main > \.topbar\s*\{[^}]*flex-wrap:\s*nowrap;/s);
    expect(mobileBlock).not.toMatch(/flex-wrap:\s*wrap/);

    const heroLane = /\.thread-stage\[data-hero\] \.composer-lane\s*\{([^}]*)\}/.exec(composerCss)?.[1] ?? "";
    expect(heroLane).toMatch(/position:\s*static;/);
    expect(heroLane).not.toMatch(/position:\s*absolute/);
    const heroRule = /\.hero\s*\{([^}]*)\}/.exec(composerCss)?.[1] ?? "";
    expect(heroRule).toMatch(/position:\s*static;/);
    expect(heroRule).not.toMatch(/position:\s*absolute/);
  });

  it("ellipsizes the topbar project label and hides it under 420 px so 390 px keeps room for title and branch", () => {
    const threadCss = readFileSync(join(process.cwd(), "src/features/thread/styles/thread-core.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const threadPanelsCss = readFileSync(join(process.cwd(), "src/styles/thread-panels.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

    const projectRule = /\.topbar-project\s*\{([^}]*)\}/.exec(threadCss)?.[1] ?? "";
    expect(projectRule).toMatch(/flex:\s*0\s+1\s+auto;/);
    expect(projectRule).toMatch(/min-width:\s*0;/);
    expect(projectRule).toMatch(/overflow:\s*hidden;/);
    expect(projectRule).toMatch(/text-overflow:\s*ellipsis;/);
    expect(projectRule).toMatch(/white-space:\s*nowrap;/);

    const narrowBlock = /@media \(max-width: 420px\)\s*\{([\s\S]*?)\n\}/.exec(threadPanelsCss)?.[1] ?? "";
    expect(narrowBlock).toMatch(/\.thread-main > \.topbar \.topbar-project\s*\{[^}]*display:\s*none;/s);
  });

  it("keeps mobile sidebar sheet Close target 44px, sidebar 100% height, and right-end clearance scoped to [data-bar=\"float\"]", () => {
    const shellCss = [
      "src/styles/shell.css",
      "src/features/workspace/sidebar/styles/sidebar-layout.css",
      "src/features/workspace/sidebar/styles/sidebar-groups.css",
      "src/app/shell/styles/shell-chrome.css",
    ].map((file) => readFileSync(join(process.cwd(), file), "utf8")).join("\n").replace(/\/\*[\s\S]*?\*\//g, "");
    const threadCss = readFileSync(join(process.cwd(), "src/features/thread/styles/thread-core.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

    const sheetHead = /\.sidebar-sheet-head\s*\{([^}]*)\}/.exec(shellCss)?.[1] ?? "";
    expect(sheetHead).toMatch(/min-height:\s*44px;/);
    expect(sheetHead).not.toMatch(/(?<![-\w])height:\s*36px;/);

    const shellMobile = /@media \(max-width: 599px\)\s*\{([\s\S]*?)\n\}/.exec(shellCss)?.[1] ?? "";
    expect(shellMobile).toMatch(/\.sidebar\s*\{[^}]*height:\s*100%;/s);
    expect(shellMobile).toMatch(/\.titlebar-end\s*\{[^}]*position:\s*static;/s);

    expect(shellCss).toMatch(/\.shell:has\(> \.titlebar\[data-bar="float"\]\)\s*:is\(\.topbar,\s*\.settings-head,\s*\.skills-heading\)/);
    expect(shellCss).not.toMatch(/\.shell\s*:is\(\.topbar,\s*\.settings-head,\s*\.skills-heading\)/);
    expect(threadCss).toMatch(/\.shell:has\(> \.titlebar\[data-bar="float"\] \.titlebar-end:not\(:empty\)\) \.thread-main > \.topbar/);
    expect(threadCss).not.toMatch(/\.shell:has\(> \.titlebar \.titlebar-end:not\(:empty\)\) \.thread-main > \.topbar/);
  });

  it("resets thread topbar right clearance when a docked right panel or IDE pane is open and keeps panelStrip compact with selected tab room", () => {
    const threadCss = readFileSync(join(process.cwd(), "src/features/thread/styles/thread-core.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const stripCss = readFileSync(join(process.cwd(), "src/styles/panelStrip.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const dockedReset = /:root:not\(\[data-workspace="reading"\]\)\s*\.shell:has\(> \.titlebar\[data-bar="float"\] \.titlebar-end:not\(:empty\)\)\s*\.thread-layout:has\(> \.context\[data-mode="docked"\]:not\(\[data-closing\]\)\)\s*> \.thread-main > \.topbar\s*\{([^}]*)\}/.exec(threadCss)?.[1] ?? "";
    expect(dockedReset).toMatch(/padding-right:\s*12px;/);

    const ideReset = /\.shell:has\(> \.titlebar\[data-bar="float"\] \.titlebar-end:not\(:empty\)\)\s*\.ide-stage\[data-ide-active="true"\]\s*\.ide-thread-pane\s*\.thread-main > \.topbar\s*\{([^}]*)\}/.exec(threadCss)?.[1] ?? "";
    expect(ideReset).toMatch(/padding-left:\s*12px;/);
    expect(ideReset).toMatch(/padding-right:\s*12px;/);

    const ctxStrip = /\.ctx-strip\s*\{([^}]*)\}/.exec(stripCss)?.[1] ?? "";
    expect(ctxStrip).toMatch(/gap:\s*2px;/);
    expect(ctxStrip).toMatch(/padding:\s*0 6px;/);

    const ctxTabs = /\.ctx-tabs\s*\{([^}]*)\}/.exec(stripCss)?.[1] ?? "";
    expect(ctxTabs).toMatch(/gap:\s*2px;/);

    const ctxTab = /\.ctx-tab\s*\{([^}]*)\}/.exec(stripCss)?.[1] ?? "";
    expect(ctxTab).toMatch(/gap:\s*3px;/);
    expect(ctxTab).toMatch(/flex:\s*0 1 148px;/);
    expect(ctxTab).toMatch(/min-width:\s*90px;/);
    expect(ctxTab).toMatch(/max-width:\s*176px;/);
    expect(ctxTab).toMatch(/padding:\s*0 4px 0 7px;/);

    const ctxSelected = /\.ctx-tab\[data-selected\]\s*\{([^}]*)\}/.exec(stripCss)?.[1] ?? "";
    expect(ctxSelected).toContain("border-color:");
    expect(ctxSelected).not.toMatch(/(?:flex(?:-basis)?|(?:min-|max-)?width):/);

    expect(/\.ctx-tab-btn\s*\{([^}]*)\}/.exec(stripCss)?.[1] ?? "").toMatch(/gap:\s*4px;/);
    const ctxClose = /\.ctx-tab-close\s*\{([^}]*)\}/.exec(stripCss)?.[1] ?? "";
    expect(ctxClose).toMatch(/width:\s*20px;/);
    expect(ctxClose).toMatch(/height:\s*20px;/);

    expect(stripCss).toMatch(/\.context\[data-mode="docked"\]:not\(\[data-maximized\]\)\s*\{\s*margin-top: var\(--titlebar-h\);/);
    const stripClearance = /> \.ctx-strip\s*\{([^}]*)\}/.exec(stripCss)?.[1] ?? "";
    expect(stripClearance).toMatch(/padding-right:\s*max\(6px,\s*calc\(var\(--bar-end-w,\s*0px\) \+ 14px \+ 6px\)\);/);
  });

  it("wraps composer bar/context and ellipsizes repos chip & forked mobile thread topbar cleanly", () => {
    const composerCss = readFileSync(join(process.cwd(), "src/styles/composer.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const reposCss = readFileSync(join(process.cwd(), "src/features/repos/repos.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const threadCss = [
      "src/features/thread/styles/thread-core.css",
      "src/features/thread/styles/thread-attachments.css",
    ].map((file) => readFileSync(join(process.cwd(), file), "utf8")).join("\n").replace(/\/\*[\s\S]*?\*\//g, "");

    const composerBar = /\.composer-bar\s*\{([^}]*)\}/.exec(composerCss)?.[1] ?? "";
    expect(composerBar).toMatch(/min-height:\s*44px;/);
    expect(/(?:^|\n)\.composer-context\s*\{([^}]*)\}/.exec(composerCss)?.[1] ?? "").toMatch(/flex-wrap:\s*wrap;/);
    expect(/\.composer-context dl\s*\{([^}]*)\}/.exec(composerCss)?.[1] ?? "").toMatch(/flex-wrap:\s*wrap;/);

    const reposChip = /\.repos-chip\s*\{([^}]*)\}/.exec(reposCss)?.[1] ?? "";
    expect(reposChip).toMatch(/max-width:\s*min\(140px,\s*100%\);/);
    expect(reposChip).toMatch(/text-overflow:\s*ellipsis;/);
    expect(reposChip).toMatch(/overflow:\s*hidden;/);

    const threadMobile = [...threadCss.matchAll(/@media \(max-width: 599px\)\s*\{([\s\S]*?)\n\}/g)].map((m) => m[1] ?? "").join("\n");
    expect(threadMobile).toMatch(/\.thread-main > \.topbar:has\(\.fam-line,\s*\.fam-chip,\s*\.pr-chip,\s*\.iss-chip,\s*\.repos-chip\)\s*\{[^}]*height:\s*auto;[^}]*flex-wrap:\s*wrap;/s);
    expect(threadMobile).toMatch(/\.thread-main > \.topbar:has\(\.fam-line,\s*\.fam-chip,\s*\.pr-chip,\s*\.iss-chip,\s*\.repos-chip\) \.crumbs\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(threadMobile).toMatch(/\.thread-main > \.topbar:has\(\.fam-line,\s*\.fam-chip,\s*\.pr-chip,\s*\.iss-chip,\s*\.repos-chip\) \.crumbs \.page-sub\s*\{[^}]*flex:\s*1\s+0\s+100%;[^}]*flex-wrap:\s*wrap;/s);
    expect(threadMobile).toMatch(/\.thread-main > \.topbar \.fam-line\s*\{[^}]*max-width:\s*100%;/s);
    const chipNorm = /\.thread-main > \.topbar \.crumbs :is\(\.fam-chip,\s*\.pr-chip,\s*\.repos-chip,\s*\.iss-chip-btn\)\s*\{([^}]*)\}/.exec(threadCss)?.[1] ?? "";
    expect(chipNorm).toMatch(/min-height:\s*24px;/);
    expect(chipNorm).toMatch(/height:\s*24px;/);
    expect(chipNorm).toMatch(/margin:\s*0;/);
    expect(chipNorm).toMatch(/padding:\s*0 7px;/);
    expect(chipNorm).toMatch(/border-radius:\s*var\(--radius-sm\);/);
    expect(chipNorm).toMatch(/font-size:\s*var\(--text-caption\);/);
  });

  it("gives CommandPalette a backdrop scrim, visible search focus ring, and ellipsized input", () => {
    const paletteCss = readFileSync(join(process.cwd(), "src/features/workspace/palette/styles/palette.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

    expect(paletteCss).toMatch(/\.palette::backdrop\s*\{[^}]*background:\s*var\(--color-backdrop\);/s);
    expect(paletteCss).toMatch(/\.palette-search:has\(input:focus-visible\)\s*\{[^}]*border-color:\s*var\(--color-focus\);/s);
    expect(paletteCss).toMatch(/\.palette-search input\s*\{[^}]*min-width:\s*0;[^}]*text-overflow:\s*ellipsis;/s);
  });

  it("phone-panel-sheet: tapping it opens the sheet over the thread with the drawer header and no Maximise", async () => {
    await openSheet();
    expect(panel()).toHaveAttribute("data-mode", "sheet");
    expect(thread()).toHaveAttribute("hidden");
    expect(screen.getByRole("button", { name: "Close side panel" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Maximise panel" })).not.toBeInTheDocument();
  });

  it("phone-panel-sheet: Back to thread returns to the thread and focuses the header button", async () => {
    const user = await openSheet();
    await user.click(screen.getByRole("button", { name: "Back to thread" }));
    await waitFor(() => expect(panel()).not.toBeInTheDocument());
    expect(thread()).not.toHaveAttribute("hidden");
    expect(screen.getByRole("button", { name: "Show side panel" })).toHaveFocus();
    expect(screen.getByRole("button", { name: "Show side panel" })).not.toHaveAttribute("aria-pressed");
  });

  it("phone-panel-sheet: Close side panel returns to the thread and focuses the header button", async () => {
    const user = await openSheet();
    await user.click(screen.getByRole("button", { name: "Close side panel" }));
    await waitFor(() => expect(panel()).not.toBeInTheDocument());
    expect(thread()).not.toHaveAttribute("hidden");
    expect(screen.getByRole("button", { name: "Show side panel" })).toHaveFocus();
  });
});

describe("the phone's sidebar", () => {
  const sheetClose = () => screen.queryByRole("button", { name: "Close" });

  it("opens the sidebar sheet from a thread, where the sidebar is not the page", async () => {
    setViewportWidth(375);
    const user = userEvent.setup();
    const { container } = render(<App />);
    // The page is the thread, so the button says what it will do; it used to say Hide sidebar and do nothing.
    const toggle = await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(sidebar()).not.toBeInTheDocument();
    await user.click(toggle);
    // A full-screen sheet in the page's place: the places in the sidebar are reachable from the thread.
    expect(sidebar()).toBeInTheDocument();
    expect(within(sidebar()!).getByRole("button", { name: "Work" })).toBeInTheDocument();
    expect(container.querySelector(".sidebar-sheet")).not.toBeNull();
    expect(container.querySelector(".shell")).toHaveAttribute("data-drawer", "open");
    expect(container.querySelector("main")).toHaveAttribute("hidden");
    // Focus lands in the sheet, on the link back to the page.
    expect(sheetClose()).toHaveFocus();
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveAttribute("aria-expanded", "true");
    const workspace = within(sidebar()!).getByRole("button", { name: "Work" });
    if (workspace.getAttribute("aria-expanded") !== "true") await user.click(workspace);
    expect(within(sidebar()!).getByRole("link", { name: /^Reviews/ })).toBeInTheDocument();
  });

  it("closes the sheet on Escape and on a chosen destination, leaving no focus or scroll behind", async () => {
    setViewportWidth(375);
    const user = userEvent.setup();
    const { container } = render(<App />);
    const toggle = await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
    await user.click(toggle);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
    // Focus comes back to the button that stays on screen, not to the sheet that left.
    expect(toggle).toHaveFocus();
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    // Nothing is left inert or scrolled-locked behind the closed sheet: the page is back and scrolls.
    expect(container.querySelector("main")).not.toHaveAttribute("hidden");
    expect(document.body.style.overflow).toBe("");
    expect(document.documentElement.style.overflow).toBe("");
    // A destination in the sheet is a choice: it closes the sheet and changes the page.
    await user.click(screen.getByRole("button", { name: "Show sidebar" }));
    await user.click(within(sidebar()!).getByRole("button", { name: "Work" }));
    await user.click(within(sidebar()!).getByRole("link", { name: /^Reviews/ }));
    await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
    expect(container.querySelector(".shell")).not.toHaveAttribute("data-drawer");
    await waitFor(() => expect(window.location.hash).toBe("#/pulls"));
  });

  it("closes the sheet with its own Close link", async () => {
    setViewportWidth(375);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await user.click(await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 }));
    await user.click(sheetClose()!);
    expect(sidebar()).not.toBeInTheDocument();
    expect(container.querySelector("main")).not.toHaveAttribute("hidden");
    expect(screen.getByRole("button", { name: "Show sidebar" })).toHaveFocus();
  });

  it("shows the composer at home and opens navigation on demand", async () => {
    setViewportWidth(375);
    const user = userEvent.setup();
    render(<App />);
    act(() => navigate({ name: "home" }));
    const toggle = await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
    expect(sidebar()).not.toBeInTheDocument();
    await user.click(toggle);
    expect(sidebar()).toBeInTheDocument();
    await user.click(sheetClose()!);
    expect(toggle).toHaveFocus();
  });

  it("opens and closes the sheet with the sidebar shortcut", async () => {
    setViewportWidth(375);
    withSidebarShortcut();
    const user = userEvent.setup();
    const { container } = render(<App />);
    await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 });
    await user.keyboard("{Control>}b{/Control}");
    // The key does what the title bar button does: the sheet takes the page's place.
    expect(sidebar()).toBeInTheDocument();
    expect(container.querySelector(".sidebar-sheet")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveAttribute("aria-expanded", "true");
    await user.keyboard("{Control>}b{/Control}");
    await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
    expect(container.querySelector(".sidebar-sheet")).toBeNull();
    expect(screen.getByRole("button", { name: "Show sidebar" })).toHaveAttribute("aria-expanded", "false");
  });

  it("keeps the shortcut on the docked sidebar on a desktop window, where no sheet exists", async () => {
    setViewportWidth(1200);
    withSidebarShortcut();
    const user = userEvent.setup();
    const { container } = render(<App />);
    await screen.findByRole("button", { name: "Hide sidebar" }, { timeout: 8000 });
    expect(sidebar()).toBeInTheDocument();
    expect(useUi.getState().sidebarCollapsed).toBe(false);
    await user.keyboard("{Control>}b{/Control}");
    // The window folds its docked sidebar; nothing opens over the page, because a desktop window has no sheet.
    await waitFor(() => expect(useUi.getState().sidebarCollapsed).toBe(true));
    expect(container.querySelector(".sidebar-sheet")).toBeNull();
    expect(useSidebarDrawer.getState().open).toBe(false);
    expect(container.querySelector(".shell")).not.toHaveAttribute("data-drawer");
  });

  it("lands focus on the new page's heading when a button in the sheet navigates", async () => {
    setViewportWidth(375);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await user.click(await screen.findByRole("button", { name: "Show sidebar" }, { timeout: 8000 }));
    // The open thread's own row menu is a button, not a link: settling it leaves for the next thread.
    const row = (await within(sidebar()!).findByText("Explain how the event log resumes")).closest("a") as HTMLElement;
    fireEvent.contextMenu(row);
    await user.click(await screen.findByRole("menuitem", { name: "Settle thread" }));
    await waitFor(() => expect(sidebar()).not.toBeInTheDocument());
    await waitFor(() => expect(window.location.hash).not.toBe("#/threads/t-done"));
    // Focus follows the new page to its own title, and not to a node the sheet took with it.
    await waitFor(() => {
      const title = container.querySelector("main [data-page-title]");
      expect(title).not.toBeNull();
      expect(title).toHaveFocus();
    });
    expect(screen.getByRole("button", { name: "Show sidebar" })).not.toHaveFocus();
    expect(document.body).not.toHaveFocus();
  });
});
