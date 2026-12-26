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
});
