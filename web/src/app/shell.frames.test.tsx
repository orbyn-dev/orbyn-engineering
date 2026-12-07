import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { installMockFetch, setViewportWidth } from "../test-support";
import { useSidebarDrawer } from "../product/shell/sidebarDrawer";
import { useUi } from "../product/state/ui";
import { useReadingNav } from "./readingNav";
import "./routeScreens.test-support";
import { App } from "./App";

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, terminalOpen: false, workspaceLayout: "console" });
  useSidebarDrawer.setState({ open: false });
  useReadingNav.setState({ open: false });
  window.location.hash = "#/threads/t-done";
  setViewportWidth(1400);
});

const wait = { timeout: 8000 };
const sidebar = () => screen.queryByRole("navigation", { name: "Workspace" });

it("shell-console: draws the sidebar, the thread with Show side panel and Thread menu (containing Details, Terminal and Memory), and a side panel that starts with no tabs and opens them from +", async () => {
  const user = userEvent.setup();
  render(<App />);
  const menuButton = await screen.findByRole("button", { name: "Thread menu" }, wait);
  expect(sidebar()).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Show side panel" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Details" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Terminal" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Memory" })).toBeNull();
  await user.click(menuButton);
  const threadMenu = await screen.findByRole("menu", { name: "Thread menu" });
  for (const name of ["Details", "Terminal", "Memory"]) {
    expect(within(threadMenu).getByRole("menuitem", { name })).toBeVisible();
  }
  await user.keyboard("{Escape}");
  await user.click(screen.getByRole("button", { name: "Show side panel" }));
  const panel = await screen.findByRole("complementary", { name: "Thread context" });
  expect(panel).toHaveAttribute("data-mode", "docked");
  // No tabs at the start: no tablist, and the + button is the way in.
  expect(within(panel).queryByRole("tablist")).toBeNull();
  await user.click(within(panel).getByRole("button", { name: "Open a tab" }));
  const menu = await screen.findByRole("menu", { name: "Open a tab" });
  const items = within(menu).getAllByRole("menuitem").map((item) => item.textContent ?? "");
  for (const name of ["Changes", "Open file…", "Memory", "Details", "Terminal", "Browser", "Review", "Activity", "Side chat", "Tools"]) {
    expect(items.some((item) => item.startsWith(name))).toBe(true);
  }
});

it("shell-reading: folds the sidebar away, keeps its toggle in the title bar beside back and forward, uses the unified tab strip on desktop, and keeps Back to thread on phone sheet", async () => {
  const user = userEvent.setup();
  useUi.setState({ workspaceLayout: "reading" });
  const desktopView = render(<App />);
  const toggle = await screen.findByRole("button", { name: "Show sidebar" }, wait);
  expect(sidebar()).toBeNull();
  const mountedNav = document.querySelector<HTMLElement>("nav.sidebar");
  expect(mountedNav).not.toBeNull();
  expect(mountedNav).toHaveAttribute("inert");
  expect(mountedNav).toHaveAttribute("aria-hidden", "true");
  const bar = toggle.closest("header")!;
  expect(bar).toHaveAttribute("data-nav", "hidden");
  expect(within(bar).getByRole("button", { name: "Back" })).toBeVisible();
  expect(within(bar).getByRole("button", { name: "Forward" })).toBeVisible();
  // Opening the reading slide-over exposes the mounted sidebar without shifting .shell or .titlebar data-nav, and Escape dismisses it.
  await user.click(toggle);
  expect(sidebar()).toBeInTheDocument();
  expect(mountedNav).not.toHaveAttribute("inert");
  expect(bar).toHaveAttribute("data-nav", "hidden");
  expect(bar.closest(".shell")).toHaveAttribute("data-nav", "hidden");
  expect(bar.closest(".shell")).toHaveAttribute("data-reading-nav", "open");
  await user.keyboard("{Escape}");
  await waitFor(() => expect(sidebar()).toBeNull());
  expect(mountedNav).toHaveAttribute("inert");
  expect(screen.getByRole("button", { name: "Show sidebar" })).toHaveFocus();
  // The thread header draws after the title bar, so wait for each right control rather than reading them at once.
  for (const name of ["Git", "Show side panel", "Thread menu"]) expect(await screen.findByRole("button", { name }, wait)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Show side panel" }));
  const panel = await screen.findByRole("complementary", { name: "Thread context" });
  expect(panel).toHaveAttribute("data-mode", "docked");
  expect(within(panel).queryByRole("button", { name: "Back to thread" })).toBeNull();
  const plus = within(panel).getByRole("button", { name: "Open a tab" });
  const strip = plus.closest("header.ctx-strip")!;
  const end = strip.querySelector<HTMLElement>(".ctx-end")!;
  expect([...end.querySelectorAll("button")].map((button) => button.getAttribute("aria-label") ?? button.textContent)).toEqual(["Maximise panel", "Close side panel"]);
  await user.click(within(end).getByRole("button", { name: "Close side panel" }));
  await waitFor(() => expect(useUi.getState().panelOpen).toBe(false));
  desktopView.unmount();

  setViewportWidth(500);
  render(<App />);
  await user.click(await screen.findByRole("button", { name: "Show side panel" }, wait));
  const sheet = await screen.findByRole("complementary", { name: "Thread context" });
  expect(sheet).toHaveAttribute("data-mode", "sheet");
  const back = within(sheet).getByRole("button", { name: "Back to thread" });
  await user.click(back);
  await waitFor(() => expect(useUi.getState().panelOpen).toBe(false));
});

it("shell-ledger: lists the threads by what they need under Needs you, Failed, Running and Done today, keeps the nav above them and Settings at the foot, and has no side panel", async () => {
  useUi.setState({ workspaceLayout: "ledger" });
  window.location.hash = "#/threads/t-approval";
  render(<App />);
  await screen.findByRole("button", { name: "Thread menu" }, wait);
  const side = sidebar()!;
  const heads = [...side.querySelectorAll(".ledger-head")].map((head) => head.textContent?.replace(/\d+$/, ""));
  expect(heads.slice(0, 4)).toEqual(["Needs you", "Failed", "Running", "Done today"]);
  const nav = side.querySelector(".sidebar-nav") as HTMLElement;
  const foot = side.querySelector(".sidebar-foot") as HTMLElement;
  const first = side.querySelectorAll(".ledger-head")[0]!;
  const last = side.querySelectorAll(".ledger-head")[heads.length - 1]!;
  const pulls = within(nav).getByRole("link", { name: "Pull requests" });
  const settings = within(foot).getByRole("link", { name: "Settings" });
  expect(pulls.compareDocumentPosition(first) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(last.compareDocumentPosition(settings) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(await screen.findByText(/waiting on you/, {}, wait)).toBeVisible();
  expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull();
});
