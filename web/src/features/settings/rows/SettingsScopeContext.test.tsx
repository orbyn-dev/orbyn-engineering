import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { navigate, useRoute } from "../../../product/state/route";
import { installMockFetch } from "../../../test-support";
import { viewportBounds } from "../../../ui/usePopover";
import { SCOPE_LINE_SECTIONS, SettingsScopeProvider, useSettingsScope } from "./SettingsScopeContext";
import { ScopeSentence } from "./ScopeSentence";

const originalInnerWidth = window.innerWidth;
const originalInnerHeight = window.innerHeight;
const originalOffsetWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
const originalOffsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
const originalScrollIntoView = Object.getOwnPropertyDescriptor(Element.prototype, "scrollIntoView");

function setViewport(width: number, height: number, zoom = "") {
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
  document.documentElement.style.setProperty("zoom", zoom);
}

afterEach(() => {
  vi.restoreAllMocks();
  if (originalScrollIntoView) Object.defineProperty(Element.prototype, "scrollIntoView", originalScrollIntoView);
  else delete (Element.prototype as { scrollIntoView?: unknown }).scrollIntoView;
  setViewport(originalInnerWidth, originalInnerHeight, "");
  if (originalOffsetWidth) Object.defineProperty(HTMLElement.prototype, "offsetWidth", originalOffsetWidth);
  else delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth;
  if (originalOffsetHeight) Object.defineProperty(HTMLElement.prototype, "offsetHeight", originalOffsetHeight);
  else delete (HTMLElement.prototype as { offsetHeight?: number }).offsetHeight;
});

/** The service's three projects, and the worktree of the app that "settings-checkouts" adds to the first of them. */
const APP_GROUP = "repo:orbyn-engineering-app";
let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
});

/** Adds projects until the service lists this many, as a person adds folders. */
function addProjects(total: number) {
  const have = (mock.handle("POST", "/api/settings/project-scopes", {}).body as { groups: unknown[] }).groups.length;
  for (let index = have; index < total; index += 1) mock.handle("POST", "/api/projects/add", { path: `/Users/dev/code/extra-${index}` });
}

function Probe() {
  const context = useSettingsScope();
  return <><ScopeSentence /><output data-testid="query">{JSON.stringify(context?.query)}</output>
    <button onClick={() => navigate({ name: "settings", section: "appearance" })}>Appearance</button>
    <button onClick={() => navigate({ name: "settings", section: "source-control", tab: "worktrees" })}>Worktrees</button>
    <button onClick={() => context?.select({ kind: "checkout", group_key: APP_GROUP, project_id: "p-app-fix" })}>Open physical checkout</button>
    <button>After scope</button></>;
}
function Harness() {
  const route = useRoute();
  return <SettingsScopeProvider section={route.name === "settings" ? route.section ?? "general" : "general"}><Probe /></SettingsScopeProvider>;
}
function HarnessWithSection() {
  const route = useRoute();
  const section = route.name === "settings" ? route.section ?? "general" : "general";
  return <SettingsScopeProvider section={section}><Probe /></SettingsScopeProvider>;
}
function GlobalProbe() {
  const context = useSettingsScope();
  return <>
    <output data-testid="global-active">{String(context?.active)}</output>
    <output data-testid="global-query">{JSON.stringify(context?.query)}</output>
    <output data-testid="global-kind">{context?.catalog?.selection.kind ?? ""}</output>
  </>;
}

it("s-x-scope: selects a logical project and physical checkout, retaining IDs across device pages", async () => {
  mock.reset("settings-checkouts"); window.location.hash = "#/settings/source-control?tab=worktrees";
  const user = userEvent.setup(); render(<Harness />);
  expect(screen.queryByRole("button", { name: "Device scope" })).toBeNull();
  await user.click(await screen.findByRole("button", { name: "Project scope: All projects" }));
  await user.click(screen.getByRole("menuitemradio", { name: "orbyn-engineering-app" }));
  await user.click(screen.getByRole("button", { name: "Open physical checkout" }));
  await waitFor(() => expect(screen.getByTestId("query")).toHaveTextContent('"project_id":"p-app-fix"'));
  expect(window.location.hash).toContain("checkout=p-app-fix");
  await user.click(screen.getByRole("button", { name: "Appearance" }));
  await waitFor(() => expect(screen.getByTestId("query")).toHaveTextContent("{}"));
  expect(screen.queryByText("Applying settings for")).not.toBeInTheDocument();
  expect(window.location.hash).toContain("checkout=p-app-fix");
  await user.click(screen.getByRole("button", { name: "Worktrees" }));
  await waitFor(() => expect(screen.getByTestId("query")).toHaveTextContent('"project_id":"p-app-fix"'));
});

it("keeps stale scope unavailable and lets the user explicitly recover", async () => {
  window.location.hash = "#/settings/source-control?tab=worktrees&project=removed";
  const user = userEvent.setup(); render(<Harness />);
  await user.click(await screen.findByRole("button", { name: "Project scope: Unavailable project" }));
  expect(screen.getByText(/This selection is no longer available/)).toBeVisible();
  expect(screen.getByTestId("query")).toHaveTextContent('"group_key":"removed"');
  await user.click(screen.getByRole("menuitemradio", { name: "All projects" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: All projects" })).toBeEnabled());
  expect(window.location.hash).not.toContain("project=");
});

it("uses the ordinary menu for exactly six projects", async () => {
  addProjects(6);
  window.location.hash = "#/settings/source-control";
  const user = userEvent.setup(); render(<Harness />);
  await user.click(await screen.findByRole("button", { name: "Project scope: All projects" }));
  expect(screen.getAllByRole("menuitemradio")).toHaveLength(7);
  expect(screen.queryByRole("combobox", { name: "Search projects" })).not.toBeInTheDocument();
});

it("uses a searchable picker only above six projects and Tab advances without a focus reset", async () => {
  addProjects(7);
  window.location.hash = "#/settings/source-control";
  const user = userEvent.setup(); render(<Harness />);
  await user.click(await screen.findByRole("button", { name: "Project scope: All projects" }));
  const search = screen.getByRole("combobox", { name: "Search projects" });
  await user.type(search, "extra-6");
  expect(within(screen.getByRole("listbox", { name: "Projects" })).getAllByRole("option")).toHaveLength(1);
  await user.keyboard("{Enter}");
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: extra-6" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Project scope: extra-6" }));
  await user.tab();
  await waitFor(() => expect(screen.queryByRole("combobox", { name: "Search projects" })).not.toBeInTheDocument());
  expect(screen.getByRole("button", { name: "Project scope: extra-6" })).not.toHaveFocus();
});

it("keeps a failed catalog blocked and exposes retry", async () => {
  mock.fail("/api/settings/project-scopes", 1, 503, "unavailable", "The service is unavailable.");
  window.location.hash = "#/settings/source-control?project=mock:p-app";
  const user = userEvent.setup(); render(<Harness />);
  expect(await screen.findByRole("alert")).toHaveTextContent("The service is unavailable.");
  expect(screen.getByRole("button", { name: "Project scope: Unavailable project" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: orbyn-engineering-app" })).toBeEnabled());
});

it("does not expose a former catalog while a new selection is loading", async () => {
  window.location.hash = "#/settings/source-control?project=mock:p-app";
  const user = userEvent.setup(); render(<Harness />);
  await screen.findByRole("button", { name: "Project scope: orbyn-engineering-app" });
  // The network holds the next catalog back until the test lets it through.
  let release = () => {};
  const held = new Promise<void>((resolve) => { release = resolve; });
  const through = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (String(input) === "/api/settings/project-scopes") await held;
    return through(input, init);
  });
  await user.click(screen.getByRole("button", { name: "Project scope: orbyn-engineering-app" }));
  await user.click(screen.getByRole("menuitemradio", { name: "All projects" }));
  expect(await screen.findByRole("button", { name: "Project scope: Loading projects…" })).toBeDisabled();
  release();
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: All projects" })).toBeEnabled());
});

it("keeps an unsupported machine unavailable until an explicit local selection", async () => {
  window.location.hash = "#/settings/source-control/branch-prefix?tab=worktrees&machine=missing&project=mock:p-app";
  const user = userEvent.setup(); render(<Harness />);
  await user.click(await screen.findByRole("button", { name: "Project scope: Choose a local project" }));
  expect(screen.getByText(/The linked device is unavailable/)).toBeVisible();
  expect(screen.getByTestId("query")).toHaveTextContent("unavailable:machine:missing");
  expect(window.location.hash).toContain("machine=missing");
  await user.click(screen.getByRole("menuitemradio", { name: "orbyn-engineering-app" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: orbyn-engineering-app" })).toBeEnabled());
  expect(window.location.hash).not.toContain("machine=");
  expect(window.location.hash).toContain("#/settings/providers/branch-prefix?tab=worktrees&project=");
});

it("names a physical checkout without marking its whole logical group selected", async () => {
  mock.reset("settings-checkouts"); window.location.hash = `#/settings/source-control?project=${APP_GROUP}&checkout=p-app-fix`;
  const user = userEvent.setup(); render(<Harness />);
  const picker = await screen.findByRole("button", { name: "Project scope: orbyn-engineering-app (fix-login)" });
  await user.click(picker);
  expect(screen.getByRole("menuitemradio", { name: "orbyn-engineering-app" })).toHaveAttribute("aria-checked", "false");
  expect(screen.getByRole("menuitemradio", { name: "All projects" })).toHaveAttribute("aria-checked", "false");
  expect(screen.getByTestId("query")).toHaveTextContent('"project_id":"p-app-fix"');
  await user.click(screen.getByRole("menuitemradio", { name: "orbyn-engineering-app" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: orbyn-engineering-app" })).toBeEnabled());
  expect(screen.getByTestId("query")).toHaveTextContent('"kind":"project_group"');
  expect(window.location.hash).not.toContain("checkout=");
});

it("does not label a missing physical checkout as its logical group", async () => {
  mock.reset("settings-checkouts"); window.location.hash = `#/settings/source-control?project=${APP_GROUP}&checkout=removed`;
  render(<Harness />);
  expect(await screen.findByRole("button", { name: "Project scope: Unavailable project" })).toBeEnabled();
  expect(screen.getByTestId("query")).toHaveTextContent('"project_id":"removed"');
  expect(window.location.hash).toContain("checkout=removed");
});

it("shows the scope line on all project-scoped sections so overrides stay switchable", async () => {
  expect([...SCOPE_LINE_SECTIONS]).toEqual(["providers"]);

  const user = userEvent.setup();
  window.location.hash = "#/settings/providers?project=mock%3Ap-app&checkout=p-app";
  render(<HarnessWithSection />);
  expect(await screen.findByRole("button", { name: "Project scope: orbyn-engineering-app" })).toBeEnabled();
  expect(screen.getByText("Applying settings for")).toBeVisible();
  expect(screen.getByTestId("query")).toHaveTextContent('"project_id":"p-app"');

  await user.click(screen.getByRole("button", { name: "Project scope: orbyn-engineering-app" }));
  await user.click(screen.getByRole("menuitemradio", { name: "All projects" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: All projects" })).toBeEnabled());
  expect(screen.getByTestId("query")).toHaveTextContent("{}");
  expect(window.location.hash).toBe("#/settings/providers");
});

it("global-only sections ignore sticky project selection and treat effective scope as all_projects", async () => {
  for (const section of ["maintenance", "crew"] as const) {
    window.location.hash = `#/settings/${section}?project=mock%3Ap-app&checkout=p-app`;
    const { unmount } = render(
      <SettingsScopeProvider section={section}>
        <GlobalProbe />
      </SettingsScopeProvider>,
    );
    await waitFor(() => expect(screen.getByTestId("global-kind")).toHaveTextContent("all_projects"));
    expect(screen.getByTestId("global-active")).toHaveTextContent("false");
    expect(screen.getByTestId("global-query")).toHaveTextContent("{}");
    unmount();
  }
});

it("does not fetch /api/settings/project-scopes on device-only pages while project-scoped pages still fetch normally", async () => {
  const projectScopesCalls = () => vi.mocked(fetch).mock.calls
    .filter(([url]) => String(url) === "/api/settings/project-scopes");

  for (const section of ["general", "appearance", "maintenance"] as const) {
    vi.mocked(fetch).mockClear();
    window.location.hash = `#/settings/${section}`;
    const { unmount } = render(
      <SettingsScopeProvider section={section}>
        <GlobalProbe />
      </SettingsScopeProvider>,
    );
    expect(screen.getByTestId("global-active")).toHaveTextContent("false");
    expect(screen.getByTestId("global-kind")).toHaveTextContent("all_projects");
    expect(projectScopesCalls()).toHaveLength(0);
    unmount();
  }

  for (const section of ["chat", "projects"] as const) {
    vi.mocked(fetch).mockClear();
    window.location.hash = `#/settings/${section}`;
    const { unmount } = render(
      <SettingsScopeProvider section={section}>
        <GlobalProbe />
      </SettingsScopeProvider>,
    );
    await waitFor(() => expect(projectScopesCalls().length).toBeGreaterThanOrEqual(1));
    await waitFor(() => expect(screen.getByTestId("global-kind")).toHaveTextContent("all_projects"));
    expect(screen.getByTestId("global-active")).toHaveTextContent("true");
    unmount();
  }
});

it("fetches /api/settings/project-scopes only after transitioning a mounted provider from general to chat and stops again on return", async () => {
  const projectScopesCalls = () => vi.mocked(fetch).mock.calls
    .filter(([url]) => String(url) === "/api/settings/project-scopes");

  vi.mocked(fetch).mockClear();
  window.location.hash = "#/settings/general";
  const { rerender } = render(
    <SettingsScopeProvider section="general">
      <GlobalProbe />
    </SettingsScopeProvider>,
  );
  expect(screen.getByTestId("global-active")).toHaveTextContent("false");
  expect(screen.getByTestId("global-kind")).toHaveTextContent("all_projects");
  expect(projectScopesCalls()).toHaveLength(0);

  window.location.hash = "#/settings/chat";
  rerender(
    <SettingsScopeProvider section="chat">
      <GlobalProbe />
    </SettingsScopeProvider>,
  );
  await waitFor(() => expect(projectScopesCalls()).toHaveLength(1));
  await waitFor(() => expect(screen.getByTestId("global-kind")).toHaveTextContent("all_projects"));
  expect(screen.getByTestId("global-active")).toHaveTextContent("true");

  vi.mocked(fetch).mockClear();
  window.location.hash = "#/settings/general";
  rerender(
    <SettingsScopeProvider section="general">
      <GlobalProbe />
    </SettingsScopeProvider>,
  );
  expect(screen.getByTestId("global-active")).toHaveTextContent("false");
  expect(screen.getByTestId("global-kind")).toHaveTextContent("all_projects");
  expect(projectScopesCalls()).toHaveLength(0);
});

it("UX-621: aligns trigger aria-haspopup with menu vs searchable dialog across catalog sizes", async () => {
  addProjects(6);
  window.location.hash = "#/settings/source-control";
  const user = userEvent.setup();
  render(<Harness />);
  const trigger = await screen.findByRole("button", { name: "Project scope: All projects" });
  expect(trigger).toHaveAttribute("aria-haspopup", "menu");
  expect(trigger).toHaveAttribute("aria-expanded", "false");

  await user.click(trigger);
  expect(trigger).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("menu", { name: "Project scope" })).toBeInTheDocument();
  await user.keyboard("{Escape}");
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(trigger).toHaveFocus();

  // Adding a 7th project flips the catalog live from a menu to a searchable dialog.
  mock.handle("POST", "/api/projects/add", { path: "/Users/dev/code/extra-6" });
  await user.click(screen.getByRole("button", { name: "Appearance" }));
  await user.click(screen.getByRole("button", { name: "Worktrees" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Project scope: All projects" })).toHaveAttribute("aria-haspopup", "dialog"));
  const dialogTrigger = screen.getByRole("button", { name: "Project scope: All projects" });
  await user.click(dialogTrigger);
  const dialog = screen.getByRole("dialog", { name: "Project scope" });
  const search = within(dialog).getByRole("combobox", { name: "Search projects" });
  expect(search).toHaveAttribute("aria-controls", within(dialog).getByRole("listbox", { name: "Projects" }).id);
  await user.keyboard("{Escape}");
  expect(dialogTrigger).toHaveAttribute("aria-expanded", "false");
  expect(dialogTrigger).toHaveFocus();
});

it("UX-619: scrolls the active option into view on arrows and filtering without outer scroll jumps or hijacking search caret", async () => {
  addProjects(16);
  mock.handle("POST", "/api/projects/add", { path: "/Users/dev/alpha/shared-repo" });
  mock.handle("POST", "/api/projects/add", { path: "/Users/dev/beta/shared-repo" });
  const scrollSpy = vi.fn();
  Element.prototype.scrollIntoView = scrollSpy;
  window.location.hash = "#/settings/source-control";
  const user = userEvent.setup();
  render(<div className="settings-scroll"><Harness /></div>);
  const scroller = document.querySelector<HTMLElement>(".settings-scroll")!;
  scroller.scrollTop = 140;

  const trigger = await screen.findByRole("button", { name: "Project scope: All projects" });
  await user.click(trigger);
  const dialog = screen.getByRole("dialog", { name: "Project scope" });
  const search = within(dialog).getByRole("combobox", { name: "Search projects" });
  const listbox = within(dialog).getByRole("listbox", { name: "Projects" });
  expect(dialog.style.overflowY).toBe("hidden");
  expect(listbox.style.overflowY).toBe("auto");
  expect(search).toHaveFocus();
  expect(scrollSpy).toHaveBeenLastCalledWith({ block: "nearest" });

  // ArrowUp wraps to the 18th project, keeps focus in search, and scrolls without jumping .settings-scroll.
  scrollSpy.mockClear();
  await user.keyboard("{ArrowUp}");
  const options = within(listbox).getAllByRole("option");
  expect(options).toHaveLength(19);
  expect(search).toHaveFocus();
  expect(search.getAttribute("aria-activedescendant")).toBe(options[18]?.id);
  expect(scrollSpy).toHaveBeenCalledTimes(1);
  expect(scrollSpy.mock.instances[0]).toBe(options[18]);
  expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });
  expect(scroller.scrollTop).toBe(140);

  // ArrowDown wraps back from the last item to All projects and scrolls it into view.
  scrollSpy.mockClear();
  await user.keyboard("{ArrowDown}");
  const afterWrap = within(listbox).getAllByRole("option");
  expect(search.getAttribute("aria-activedescendant")).toBe(afterWrap[0]?.id);
  expect(scrollSpy).toHaveBeenCalledTimes(1);
  expect(scrollSpy.mock.instances[0]).toBe(afterWrap[0]);

  // Pointer hover moves highlight without triggering scrollIntoView.
  scrollSpy.mockClear();
  fireEvent.pointerMove(options[5]!);
  expect(scrollSpy).not.toHaveBeenCalled();
  expect(search.getAttribute("aria-activedescendant")).toBe(options[5]?.id);

  // Filtering scrolls first match into view; Home/End stay unbound so combobox caret moves normally.
  scrollSpy.mockClear();
  await user.type(search, "shared-repo");
  const dupes = within(listbox).getAllByRole("option");
  expect(dupes).toHaveLength(2);
  expect(scrollSpy.mock.instances.at(-1)).toBe(dupes[0]);
  await user.keyboard("{ArrowDown}");
  expect(search).toHaveAttribute("aria-activedescendant", dupes[1]?.id);
  const keyDefaultPrevented: Record<string, boolean> = {};
  const trackKey = (event: KeyboardEvent) => { keyDefaultPrevented[event.key] = event.defaultPrevented; };
  search.addEventListener("keydown", trackKey);
  await user.keyboard("{Home}{End}");
  search.removeEventListener("keydown", trackKey);
  expect(keyDefaultPrevented).toEqual({ Home: false, End: false });
  expect(search).toHaveAttribute("aria-activedescendant", dupes[1]?.id);

  // Zero matches clears activedescendant safely; clearing restores all.
  await user.clear(search);
  await user.type(search, "no-such-fixture");
  expect(within(listbox).queryAllByRole("option")).toHaveLength(0);
  expect(within(listbox).getByRole("status")).toHaveTextContent("No matches found.");
  expect(search).not.toHaveAttribute("aria-activedescendant");
  await user.keyboard("{ArrowDown}{ArrowUp}{Enter}");
  expect(screen.getByRole("dialog", { name: "Project scope" })).toBeInTheDocument();

  scrollSpy.mockClear();
  await user.clear(search);
  expect(within(listbox).getAllByRole("option")).toHaveLength(19);
  expect(scrollSpy.mock.instances[0]).toBe(within(listbox).getAllByRole("option")[0]);

  await user.keyboard("{Escape}");
  expect(trigger).toHaveFocus();
  expect(screen.getByTestId("query")).toHaveTextContent("{}");
});

it("UX-619: adjusts list.scrollTop under zoom 1.25 and supports Home/End in 6-group menu without jumping .settings-scroll", async () => {
  addProjects(6);
  setViewport(1024, 768, "1.25");
  const scrollSpy = vi.fn();
  Element.prototype.scrollIntoView = scrollSpy;
  const rectSpy = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const scale = viewportBounds().scale;
    const role = this.getAttribute("role");
    if (role === "listbox" || role === "menu") {
      return new DOMRect(40 * scale, 100 * scale, 280 * scale, 200 * scale);
    }
    if (role === "option" || role === "menuitemradio") {
      const container = this.closest<HTMLElement>("[role='listbox'], [role='menu']");
      const items = Array.from(container?.querySelectorAll<HTMLElement>(`[role='${role}']`) ?? []);
      const idx = Math.max(0, items.indexOf(this as HTMLElement));
      const top = (100 + idx * 36 - (container?.scrollTop ?? 0)) * scale;
      return new DOMRect(40 * scale, top, 280 * scale, 36 * scale);
    }
    return new DOMRect(0, 0, 0, 0);
  });

  try {
    window.location.hash = "#/settings/source-control";
    const user = userEvent.setup();
    const { unmount } = render(<div className="settings-scroll"><Harness /></div>);
    const scroller = document.querySelector<HTMLElement>(".settings-scroll")!;
    scroller.scrollTop = 140;

    await user.click(await screen.findByRole("button", { name: "Project scope: All projects" }));
    const menu = screen.getByRole("menu", { name: "Project scope" });
    const items = within(menu).getAllByRole("menuitemradio");
    expect(items).toHaveLength(7);
    await user.keyboard("{End}");
    expect(items[6]).toHaveFocus();
    expect(menu.scrollTop).toBe(56);
    await user.keyboard("{Home}");
    expect(items[0]).toHaveFocus();
    expect(menu.scrollTop).toBe(0);
    expect(scrollSpy).not.toHaveBeenCalled();
    expect(scroller.scrollTop).toBe(140);
    unmount();

    addProjects(18);
    render(<div className="settings-scroll"><Harness /></div>);
    const scroller2 = document.querySelector<HTMLElement>(".settings-scroll")!;
    scroller2.scrollTop = 140;
    await user.click(await screen.findByRole("button", { name: "Project scope: All projects" }));
    const listbox = screen.getByRole("listbox", { name: "Projects" });
    await user.keyboard("{ArrowUp}");
    expect(listbox.scrollTop).toBe(488);
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}");
    listbox.scrollTop = 100;
    await user.keyboard("{ArrowUp}");
    expect(listbox.scrollTop).toBe(32);
    expect(scrollSpy).not.toHaveBeenCalled();
    expect(scroller2.scrollTop).toBe(140);
  } finally {
    rectSpy.mockRestore();
  }
});

it.each([
  { groups: 6, width: 320, size: 14, anchorTop: 140 },
  { groups: 6, width: 320, size: 20, anchorTop: 140 },
  { groups: 7, width: 390, size: 14, anchorTop: 140 },
  { groups: 18, width: 390, size: 20, anchorTop: 140 },
  { groups: 18, width: 320, size: 16, anchorTop: 140 },
  { groups: 18, width: 320, size: 20, anchorTop: 140 },
  { groups: 18, width: 1400, size: 20, anchorTop: 140 },
  { groups: 18, width: 390, size: 20, anchorTop: 460 },
])("UX-620/621: constrains width, height, placeAbove, and aria-controls for $groups groups at $width px, UI $size, anchorTop $anchorTop", async ({ groups, width, size, anchorTop }) => {
  addProjects(groups - 1);
  mock.handle("POST", "/api/projects/add", {
    path: "/Users/dev/unbroken-very-long-segment-alpha-beta-gamma-delta/extra-long-project",
  });
  const scale = size / 16;
  setViewport(width, 640, scale === 1 ? "" : String(scale));
  const naturalHeight = groups > 6 ? 560 : 280;

  Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
    configurable: true,
    get() {
      const el = this as HTMLElement;
      if (!el.classList.contains("popup-menu")) return 0;
      const w = Number.parseFloat(el.style.width);
      const minW = Number.parseFloat(el.style.minWidth);
      const maxW = Number.parseFloat(el.style.maxWidth);
      const base = Number.isFinite(w) ? w : 320;
      const lower = Number.isFinite(minW) ? Math.max(base, minW) : base;
      return Number.isFinite(maxW) ? Math.min(lower, maxW) : lower;
    },
  });
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
    configurable: true,
    get() {
      const el = this as HTMLElement;
      if (!el.classList.contains("popup-menu")) return 0;
      if (el.style.maxHeight === "none") return naturalHeight;
      const cssCap = Math.max(0, viewportBounds().height - 16);
      const maxH = el.style.maxHeight ? Number.parseFloat(el.style.maxHeight) : cssCap;
      return Number.isFinite(maxH) ? Math.min(naturalHeight, maxH) : naturalHeight;
    },
  });
  const rectSpy = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const activeScale = viewportBounds().scale;
    if (this instanceof HTMLElement && this.classList.contains("popup-menu")) {
      const left = Number.parseFloat(this.style.left || "0") * activeScale;
      const top = Number.parseFloat(this.style.top || "0") * activeScale;
      return new DOMRect(left, top, this.offsetWidth * activeScale, this.offsetHeight * activeScale);
    }
    if (this instanceof HTMLElement && this.tagName === "BUTTON" && this.getAttribute("aria-label")?.startsWith("Project scope:")) {
      return new DOMRect(120 * activeScale, anchorTop * activeScale, 160 * activeScale, 28 * activeScale);
    }
    return new DOMRect(0, 0, 0, 0);
  });

  try {
    window.location.hash = "#/settings/source-control";
    const user = userEvent.setup();
    render(<Harness />);
    const trigger = await screen.findByRole("button", { name: "Project scope: All projects" });
    expect(trigger).not.toHaveAttribute("aria-controls");
    await user.click(trigger);

    const popup = document.querySelector<HTMLElement>(".popup-menu")!;
    expect(popup.id).not.toBe("");
    expect(trigger).toHaveAttribute("aria-controls", popup.id);
    const bounds = viewportBounds();
    const expectedWidth = Math.min(320, Math.floor(bounds.width - 16));
    const spaceBelow = Math.floor(bounds.height - (anchorTop + 28 + 4) - 8);
    const spaceAbove = Math.floor(anchorTop - 4 - 8);
    const placeAbove = naturalHeight > spaceBelow && spaceAbove > spaceBelow;
    const expectedMaxHeight = Math.min(400, Math.floor(bounds.height - 16), placeAbove ? spaceAbove : spaceBelow);
    expect(popup.style.width).toBe(`${expectedWidth}px`);
    expect(popup.style.maxHeight).toBe(`${expectedMaxHeight}px`);
    expect(popup.style.transformOrigin).toBe(`${placeAbove ? "bottom" : "top"} left`);
    if (groups > 6) {
      const search = within(popup).getByRole("combobox", { name: "Search projects" });
      expect(search.style.width).toBe("100%");
      expect(Number.parseFloat(search.style.minWidth)).toBe(0);
    }

    const rect = popup.getBoundingClientRect();
    const margin = 8 * scale;
    expect(rect.left).toBeGreaterThanOrEqual(margin - 0.01);
    expect(rect.right).toBeLessThanOrEqual(width - margin + 0.01);
    expect(rect.top).toBeGreaterThanOrEqual(margin - 0.01);
    expect(rect.bottom).toBeLessThanOrEqual(640 - margin + 0.01);
    if (placeAbove) expect(rect.bottom).toBeLessThanOrEqual((anchorTop - 4) * scale + 0.01);
    expect(Number.parseFloat(popup.style.maxWidth)).toBeLessThanOrEqual(Math.floor(width / scale - 16));

    // Resizing to a narrower viewport re-clamps width and position while open.
    setViewport(280, 420, scale === 1 ? "" : String(scale));
    fireEvent(window, new Event("resize"));
    const resized = popup.getBoundingClientRect();
    expect(resized.right).toBeLessThanOrEqual(280 - margin + 0.01);
    expect(resized.bottom).toBeLessThanOrEqual(420 - margin + 0.01);
  } finally {
    rectSpy.mockRestore();
  }
});
