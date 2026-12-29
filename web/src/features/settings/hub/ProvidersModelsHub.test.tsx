import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { engines as mockEngines } from "../../../../mock/fixtures";
import { useRoute } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { SettingsPage } from "../SettingsPage";
import { SourceControlSection } from "../sections/SourceControlSection";

function RoutedSettings() {
  const route = useRoute();
  return (
    <SettingsPage
      section={route.name === "settings" ? route.section : "providers"}
      row={route.name === "settings" ? route.row : undefined}
      onClose={() => undefined}
    />
  );
}

beforeEach(() => {
  installMockFetch();
  useWorkspace.setState({
    engines: { data: mockEngines, error: null, loading: false },
  });
  window.location.hash = "#/settings/providers";
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ProvidersModelsHub cleanup, sub-view isolation, and retired Git routes", () => {
  it("renders a single canonical Model defaults section with unique DOM anchor IDs and hides sibling hub cards in sub-views", async () => {
    const user = userEvent.setup();
    render(<RoutedSettings />);

    await screen.findByRole("table", { name: "Providers" });
    expect(document.querySelectorAll("#projects-default-model")).toHaveLength(1);
    expect(document.querySelectorAll("#projects-effort-and-options")).toHaveLength(1);
    expect(document.querySelectorAll("#projects-fallback-model")).toHaveLength(1);
    // Redundant cross-link stub rows removed from Providers & Models.
    expect(screen.queryByRole("link", { name: "Inspect MCP & tools" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Open Tools & Apps" })).toBeNull();
    expect(screen.getByRole("button", { name: "Git, pull requests & accounts" })).toHaveAttribute("aria-expanded", "false");

    // Opening + Add provider hides sibling hub cards and syncs URL hash.
    await user.click(screen.getByRole("button", { name: "Add provider" }));
    expect(await screen.findByRole("heading", { name: "Add provider" })).toBeVisible();
    expect(window.location.hash).toBe("#/settings/providers?view=add-provider");
    expect(screen.queryByRole("button", { name: "Git, pull requests & accounts" })).toBeNull();

    // Clicking Providers & Models in the Settings sidebar returns cleanly to the Provider Index.
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    await user.click(within(nav).getByRole("link", { name: "Providers & Models" }));
    expect(await screen.findByRole("table", { name: "Providers" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Git, pull requests & accounts" })).toBeVisible();

    // Opening a Provider Detail hides sibling hub cards and syncs URL hash; sidebar click returns to index.
    await user.click(screen.getByRole("button", { name: "Open Claude Code" }));
    expect(await screen.findByRole("button", { name: "All providers" })).toBeVisible();
    expect(window.location.hash).toBe("#/settings/providers?provider=claude");
    expect(screen.queryByRole("button", { name: "Git, pull requests & accounts" })).toBeNull();

    await user.click(within(nav).getByRole("link", { name: "Providers & Models" }));
    expect(await screen.findByRole("table", { name: "Providers" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Git, pull requests & accounts" })).toBeVisible();
  });

  it.each([
    ["#/settings/source-control", "Git & PRs"],
    ["#/settings/diffs", "Git & PRs"],
    ["#/settings/git", "Git & PRs"],
    ["#/settings/worktrees", "Worktrees"],
    ["#/settings/source-control?tab=forges", "Forges & Accounts"],
  ])("opens Git, pull requests & accounts expanded on %s with tab %s selected", async (hash, tabLabel) => {
    window.location.hash = hash;
    render(<RoutedSettings />);

    const disclosure = await screen.findByRole("button", { name: "Git, pull requests & accounts" });
    expect(disclosure).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("tab", { name: tabLabel })).toHaveAttribute("aria-selected", "true");
  });

  it("expands Git, pull requests & accounts when navigating from #/settings/providers to #/settings/worktrees", async () => {
    render(<RoutedSettings />);
    const disclosure = await screen.findByRole("button", { name: "Git, pull requests & accounts" });
    expect(disclosure).toHaveAttribute("aria-expanded", "false");

    act(() => {
      window.location.hash = "#/settings/worktrees";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });

    await waitFor(() => expect(screen.getByRole("button", { name: "Git, pull requests & accounts" })).toHaveAttribute("aria-expanded", "true"));
    expect(screen.getByRole("tab", { name: "Worktrees" })).toHaveAttribute("aria-selected", "true");
  });

  it("redirects direct #/settings/providers?provider=orbyn-harness navigation to #/settings/providers/harness-providers", async () => {
    window.location.hash = "#/settings/providers?provider=orbyn-harness";
    render(<RoutedSettings />);

    await waitFor(() => expect(window.location.hash).toBe("#/settings/providers/harness-providers"));
    expect(screen.queryByText(/orbyn-harness isn’t set up on this computer/i)).toBeNull();
  });

  it("does not leave SourceControlSection stuck on Worktrees after leaving and returning to #/settings/source-control", async () => {
    window.location.hash = "#/settings/worktrees";
    render(<SourceControlSection />);
    await waitFor(() => expect(screen.getByRole("tab", { name: "Worktrees" })).toHaveAttribute("aria-selected", "true"));

    act(() => {
      window.location.hash = "#/settings/general";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });

    act(() => {
      window.location.hash = "#/settings/source-control";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    await waitFor(() => expect(screen.getByRole("tab", { name: "Git & PRs" })).toHaveAttribute("aria-selected", "true"));
  });

  it("adds a Providers jump anchor to #providers-index-head and tightens Model defaults card spacing (UX-155)", async () => {
    const user = userEvent.setup();
    render(<RoutedSettings />);
    await screen.findByRole("table", { name: "Providers" });

    const jumps = screen.getByRole("navigation", { name: "On this page" });
    const providersJump = within(jumps).getByRole("link", { name: "Providers" });
    expect(providersJump).toHaveAttribute("href", "#/settings/providers/index-head");

    await user.click(providersJump);
    const head = document.getElementById("providers-index-head");
    expect(head).not.toBeNull();
    await waitFor(() => expect(head).toHaveFocus());
    expect(Element.prototype.scrollIntoView).toHaveBeenCalled();
    expect(screen.queryByText(/This setting is unavailable/i)).toBeNull();

    const css = readFileSync(join(process.cwd(), "src/features/settings/providers/workspace/providerAreas.css"), "utf8");
    expect(css).toMatch(/\.pw-defaults-card\s*\{\s*margin:\s*0 0 14px;\s*padding:\s*10px 14px;/);
  });

  it("scrolls and focuses #providers-git-prs on direct Git/PRs routes without stealing focus on in-group tab switches or row deep links (UX-186)", async () => {
    const user = userEvent.setup();
    const scrollSpy = vi.mocked(Element.prototype.scrollIntoView);
    window.location.hash = "#/settings/source-control";
    const { unmount } = render(<RoutedSettings />);

    await screen.findByRole("button", { name: "Git, pull requests & accounts" });
    const gitGroup = document.getElementById("providers-git-prs") as HTMLElement;
    expect(gitGroup).not.toBeNull();
    await waitFor(() => expect(gitGroup).toHaveFocus());
    expect(scrollSpy).toHaveBeenCalled();
    const callsAfterLand = scrollSpy.mock.calls.length;

    // Switching tabs inside #providers-git-prs keeps focus on the clicked tab and does not re-scroll.
    const worktreesTab = screen.getByRole("tab", { name: "Worktrees" });
    await user.click(worktreesTab);
    expect(worktreesTab).toHaveAttribute("aria-selected", "true");
    expect(worktreesTab).toHaveFocus();
    expect(scrollSpy.mock.calls.length).toBe(callsAfterLand);
    unmount();

    // Deep-linking to a specific row lets the row own focus/scroll rather than #providers-git-prs.
    scrollSpy.mockClear();
    window.location.hash = "#/settings/providers/writing-style";
    render(<RoutedSettings />);
    const row = await waitFor(() => {
      const el = document.getElementById("source-control-writing-style");
      expect(el).not.toBeNull();
      return el!;
    });
    await waitFor(() => expect(row).toHaveFocus());
  });
});
