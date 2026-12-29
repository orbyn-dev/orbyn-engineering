import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { useSnapshot } from "../snapshot";
import { SettingsPage } from "../settings/SettingsPage";
import { GeneralSection } from "../settings/sections/GeneralSection";
import { PluginsPage } from "./PluginsPage";
import { resetPluginsStore, usePluginsStore } from "./state/pluginsStore";

describe("PluginsPage Hub", () => {
  let mock: ReturnType<typeof installMockFetch>;

  beforeEach(() => {
    resetPluginsStore();
    mock = installMockFetch();
    window.location.hash = "#/plugins";
  });

  afterEach(() => {
    resetPluginsStore();
    vi.restoreAllMocks();
  });

  it("lists Built-in, Beta, and Installed plugins while excluding Core Pillars", async () => {
    render(<PluginsPage />);

    const builtin = await screen.findByRole("region", { name: "Built-in" });
    for (const name of [
      "Streaming Voice",
      "Point and Chat",
      "Browser & Page Checks",
      "Semantic Code (sem)",
      "Code Mode (PTC)",
      "Devices & Simulators",
    ]) {
      expect(within(builtin).getByRole("heading", { name })).toBeVisible();
    }

    const beta = screen.getByRole("region", { name: "Beta" });
    expect(within(beta).getByRole("heading", { name: "Beta" })).toBeVisible();
    expect(within(beta).getByRole("heading", { name: "Computer Use" })).toBeVisible();
    // Retired Labs placeholder is hidden from the Plugins Hub (still reachable directly by URL).
    expect(within(beta).queryByRole("heading", { name: "Labs" })).toBeNull();
    expect(within(beta).getAllByText("Beta")).toHaveLength(1);
    expect(within(beta).getByRole("switch", { name: "Enable Computer Use" })).not.toBeChecked();

    const installed = screen.getByRole("region", { name: "Installed & External" });
    expect(within(installed).getByRole("link", { name: /MCP Servers/ })).toHaveAttribute(
      "href",
      "#/plugins/mcp",
    );
    expect(within(installed).getByRole("link", { name: /Connectors/ })).toHaveAttribute(
      "href",
      "#/plugins/connectors",
    );
    expect(within(installed).getByRole("link", { name: /Provider Plugins/ })).toHaveAttribute(
      "href",
      "#/plugins/provider_plugins",
    );
    for (const name of ["GitHub", "Linear", "OpenBot AG-UI", "orbyn-skills", "vercel-plugin"]) {
      expect(within(installed).getByRole("heading", { name })).toBeVisible();
    }

    for (const corePillar of [
      "Crew",
      "Source Control",
      "Worktrees",
      "Memory",
      "Skills",
      "Scheduled Tasks",
      "Providers",
    ]) {
      expect(screen.queryByRole("heading", { name: corePillar })).toBeNull();
    }
  });

  it("filters plugins by group tabs, keyboard navigation, and search query", async () => {
    const user = userEvent.setup();
    render(<PluginsPage />);
    await screen.findByRole("region", { name: "Built-in" });

    const allTab = screen.getByRole("tab", { name: /All/ });
    allTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: /Built-in/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("region", { name: "Beta" })).toBeNull();

    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: /Installed/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("region", { name: "Installed & External" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Built-in" })).toBeNull();

    await user.click(screen.getByRole("tab", { name: /Beta/ }));
    expect(screen.queryByRole("region", { name: "Built-in" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Installed & External" })).toBeNull();
    expect(screen.getByRole("region", { name: "Beta" })).toBeVisible();

    await user.click(allTab);
    const search = screen.getByRole("searchbox", { name: "Filter plugins" });
    await user.type(search, "voice");
    expect(screen.getByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Beta" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Installed & External" })).toBeNull();

    await user.clear(search);
    await user.type(search, "zzz-no-match");
    expect(screen.getByText("No matching plugins")).toBeVisible();
  });

  it("keeps Computer Use and Streaming Voice strictly decoupled when toggling", async () => {
    const user = userEvent.setup();
    render(<PluginsPage />);

    const voiceSwitch = await screen.findByRole("switch", { name: "Enable Streaming Voice" });
    const computerSwitch = screen.getByRole("switch", { name: "Enable Computer Use" });
    expect(voiceSwitch).not.toBeChecked();
    expect(computerSwitch).not.toBeChecked();

    await user.click(computerSwitch);
    await waitFor(() => expect(computerSwitch).toBeChecked());
    expect(voiceSwitch).not.toBeChecked();

    await user.click(computerSwitch);
    await waitFor(() => expect(computerSwitch).not.toBeChecked());
    expect(voiceSwitch).not.toBeChecked();

    await user.click(voiceSwitch);
    await waitFor(() => expect(voiceSwitch).toBeChecked());
    expect(computerSwitch).not.toBeChecked();

    await user.click(voiceSwitch);
    await waitFor(() => expect(voiceSwitch).not.toBeChecked());
    expect(computerSwitch).not.toBeChecked();
  });

  it("shows wired voice mode, TTS, active window controls, and shortcut validation", async () => {
    const user = userEvent.setup();
    const view = render(<PluginsPage plugin="streaming_voice" />);
    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    expect(await screen.findByText("sherpa-onnx-streaming-zipformer-en")).toBeInTheDocument();
    expect(screen.getAllByText("Unavailable").length).toBeGreaterThan(0);
    expect(screen.getByText(/Works globally on desktop/i)).toBeVisible();
    expect(screen.getByRole("button", { name: "Voice mode" })).toBeVisible();
    expect(screen.getByRole("switch", { name: "Spoken replies" })).toBeVisible();
    expect(screen.getByRole("switch", { name: "Include active window by default" })).toBeVisible();
    expect(await screen.findByText(/does not report a local speech synthesizer/i)).toBeVisible();
    expect(
      screen.getByText(/password managers, (Keychain, Passwords|Credential Manager|system keyrings)/i),
    ).toBeVisible();
    const shortcut = screen.getByLabelText("Global & in-app shortcut");
    await user.clear(shortcut);
    await user.type(shortcut, "Space");
    await user.click(screen.getByRole("button", { name: "Save shortcut" }));
    expect(await screen.findByText(/must include a modifier/i)).toBeVisible();
    view.unmount();

    render(<PluginsPage plugin="computer_use" />);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    expect(screen.getByRole("radio", { name: "Guide only (Annotate)" })).toBeVisible();
    expect(
      screen.getByText(/Guide only annotates, Controlled dispatches consented actions/i),
    ).toBeVisible();
    const safetySection = screen.getByRole("region", { name: "Safety and interrupts" });
    expect(within(safetySection).getByRole("switch", { name: "Auto-pause on pointer movement" })).toBeChecked();
    expect(within(safetySection).getByRole("switch", { name: "Double-Esc panic abort" })).toBeChecked();
    expect(within(safetySection).queryByRole("link", { name: /Permissions & Safety/i })).toBeNull();
    expect(within(safetySection).queryByText("Unavailable")).toBeNull();
  });

  it("shows load error with Retry and hides empty state when overview fails", async () => {
    const user = userEvent.setup();
    mock.fail("/api/plugins", 1, 500, "internal", "Plugins service temporarily down.");

    render(<PluginsPage />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-plugins-error", "overview");
    expect(alert).toHaveTextContent("Plugins service temporarily down.");
    expect(screen.queryByText("No matching plugins")).toBeNull();

    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("region", { name: "Built-in" })).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows the service message with Retry on a plugin detail page when the overview fails", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/plugins/snap_shot";
    mock.fail("/api/plugins", 1, 500, "plugins_unavailable", "Couldn't load plugins. The plugin service did not answer.");

    render(<PluginsPage plugin="snap_shot" />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-plugins-error", "detail");
    expect(alert).toHaveTextContent("Couldn't load plugins. The plugin service did not answer.");
    expect(screen.getByRole("heading", { name: "Point and Chat" })).toBeVisible();
    expect(screen.getByRole("switch", { name: "Enable Point and Chat" })).toBeDisabled();
    expect(screen.queryByText("Plugin not found")).toBeNull();

    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByRole("heading", { name: "Point and Chat" })).toBeVisible();
  });

  it("UX-526: moves focus to heading on retry recovery across hub and detail pages, keeps Retry on repeat failure, and respects deliberate moves", async () => {
    const user = userEvent.setup();
    mock.fail("/api/plugins", 2, 503, "plugins_unavailable", "Plugins service temporarily down.");
    const view = render(<PluginsPage />);
    within(await screen.findByRole("alert")).getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(within(screen.getByRole("alert")).getByRole("button", { name: "Retry" })).toHaveFocus());
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("region", { name: "Built-in" })).toBeVisible();
    expect(screen.getByRole("heading", { level: 1, name: "Plugins" })).toHaveFocus();
    expect(screen.getByText("Plugins reloaded.")).toHaveAttribute("role", "status");
    view.unmount();

    for (const [id, title] of [
      ["snap_shot", "Point and Chat"],
      ["streaming_voice", "Streaming Voice"],
      ["computer_use", "Computer Use"],
    ] as const) {
      resetPluginsStore();
      window.location.hash = `#/plugins/${id}`;
      mock.fail("/api/plugins", 1, 503, "plugins_unavailable", "Plugins service temporarily down.");
      const detail = render(<PluginsPage plugin={id} />);
      const banner = await waitFor(() => document.querySelector<HTMLElement>('[data-plugins-error="detail"]') ?? (() => { throw new Error("missing"); })());
      within(banner).getByRole("button", { name: "Retry" }).focus();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(document.querySelector('[data-plugins-error="detail"]')).toBeNull());
      expect(screen.getByRole("heading", { level: 1, name: title })).toHaveFocus();
      detail.unmount();
    }

    resetPluginsStore();
    mock.fail("/api/plugins", 1, 503, "plugins_unavailable", "Plugins service temporarily down.");
    render(<div><button type="button">Outside target</button><PluginsPage /></div>);
    within(await screen.findByRole("alert")).getByRole("button", { name: "Retry" }).focus();
    const origFetch = globalThis.fetch;
    let release!: () => void;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).includes("/api/plugins")) await new Promise<void>((resolve) => { release = resolve; });
      return origFetch(input, init);
    }));
    await user.keyboard("{Enter}");
    await waitFor(() => expect(release).toBeDefined());
    const outside = screen.getByRole("button", { name: "Outside target" });
    outside.focus();
    release();
    expect(await screen.findByRole("region", { name: "Built-in" })).toBeVisible();
    expect(outside).toHaveFocus();
    vi.unstubAllGlobals();
  });

  it("opens Manage sources dialog and shows PageBar-aligned not-found state for unknown IDs", async () => {
    const user = userEvent.setup();
    const view = render(<PluginsPage />);
    await screen.findByRole("region", { name: "Built-in" });

    await user.click(screen.getByRole("button", { name: /Manage sources/i }));
    const dialog = await screen.findByRole("dialog", { name: "Plugin sources" });
    expect(within(dialog).getByRole("link", { name: "Open MCP Servers" })).toHaveAttribute(
      "href",
      "#/plugins/mcp",
    );
    expect(within(dialog).getByRole("link", { name: "Open Connectors" })).toHaveAttribute(
      "href",
      "#/plugins/connectors",
    );
    expect(within(dialog).getByRole("link", { name: "Open Provider Plugins" })).toHaveAttribute(
      "href",
      "#/plugins/provider_plugins",
    );
    expect(within(dialog).getByRole("link", { name: "Provider Settings" })).toHaveAttribute(
      "href",
      "#/settings/providers",
    );
    await user.click(within(dialog).getByRole("button", { name: "Done" }));

    view.unmount();
    render(<PluginsPage plugin="unknown_plugin_xyz" />);
    const notFound = await screen.findByRole("heading", { level: 1, name: "Plugin not found" });
    expect(notFound).toBeVisible();
    expect(notFound).toHaveAttribute("data-page-title");
    expect(notFound).toHaveAttribute("tabindex", "-1");
    expect(notFound.closest("header.plugins-detail-head")).not.toBeNull();
    expect(screen.getByRole("navigation", { name: "Breadcrumb" })).toHaveTextContent(/Plugins.*Not found/);
    await waitFor(() => expect(usePluginsStore.getState().loading).toBe(false));
    expect(screen.getByRole("link", { name: "Back to Plugins" })).toHaveAttribute(
      "href",
      "#/plugins",
    );
  });

  it("exposes synced Enable toggles on Semantic Code, Code Mode, and Devices detail pages", async () => {
    const user = userEvent.setup();
    const cases = [
      ["sem", "Enable Semantic Code (sem)", true],
      ["code_mode", "Enable Code Mode (PTC)", false],
      ["devices", "Enable Devices & Simulators", true],
    ] as const;

    for (const [id, switchName, initial] of cases) {
      const view = render(<PluginsPage plugin={id} />);
      const toggle = await screen.findByRole("switch", { name: switchName });
      await waitFor(() => expect(toggle).not.toBeDisabled());
      if (initial) expect(toggle).toBeChecked();
      else expect(toggle).not.toBeChecked();
      await user.click(toggle);
      await waitFor(() => {
        if (initial) expect(toggle).not.toBeChecked();
        else expect(toggle).toBeChecked();
      });
      view.unmount();
    }
  });

  it("keeps Point and Chat out of Settings General and scopes Settings search away from duplicate workspace Open links", async () => {
    const user = userEvent.setup();
    const general = render(<GeneralSection />);
    expect(await screen.findByRole("heading", { level: 2, name: "App & power" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Configure in Plugins" })).toBeNull();
    expect(screen.queryByText("Point and Chat")).toBeNull();
    general.unmount();

    const { container } = render(<SettingsPage section="general" onClose={() => undefined} />);
    await user.type(screen.getByRole("combobox", { name: "Search settings" }), "plugins");
    expect(container.querySelector('.settings-search-menu a[aria-label="Plugins"]')).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent(/⌘K|Ctrl\+K/);
  });

  it("uses human-readable plugin display names on the page landmark for built-in, legacy, MCP, loading, and unknown routes", async () => {
    const cases = [
      ["streaming_voice", "Plugin: Streaming Voice"],
      ["computer_use", "Plugin: Computer Use"],
      ["labs", "Plugin: Labs"],
      ["mcp", "Plugin: MCP Servers"],
      ["mcp:github", "Plugin: GitHub"],
      ["totally_unknown_plugin", "Plugin not found"],
    ] as const;

    for (const [id, expectedLabel] of cases) {
      resetPluginsStore();
      const view = render(<PluginsPage plugin={id} />);
      // Before overview finishes loading, raw IDs must never leak into the region label.
      const initialSection = view.container.querySelector("section.plugins-page");
      expect(initialSection?.getAttribute("aria-label")).not.toContain(id);
      await waitFor(() => {
        expect(screen.getByRole("region", { name: expectedLabel })).toBeInTheDocument();
      });
      expect(view.container.querySelector("section.plugins-page")?.getAttribute("aria-label")).toBe(expectedLabel);
      view.unmount();
    }
  });

  it("UX-147 & UX-443: associates unavailable/saving reasons on Point and Chat and gives every card link a distinct name", async () => {
    const prevSnap = useSnapshot.getState();
    try {
      act(() => { useSnapshot.setState({ status: "hidden", state: null }); });
      render(<PluginsPage />);
      const builtin = await screen.findByRole("region", { name: "Built-in" });

      // UX-443: every card link exposes "<Action> <Plugin name>" while keeping concise visible text.
      const pointCard = within(builtin).getByRole("article", { name: "Point and Chat" });
      const pointLink = within(pointCard).getByRole("link", { name: "Configure Point and Chat" });
      expect(pointLink).toHaveTextContent("Configure");
      expect(pointLink).toHaveAttribute("href", "#/plugins/snap_shot");
      expect(within(builtin).getByRole("link", { name: "Configure Streaming Voice" })).toHaveTextContent("Configure");
      const installed = screen.getByRole("region", { name: "Installed & External" });
      const githubCard = within(installed).getByRole("article", { name: "GitHub" });
      expect(within(githubCard).getByRole("link", { name: /^(Configure|Open) GitHub$/ })).toBeVisible();

      // UX-147 state 1: unavailable (hidden/unsupported) -> disabled Off + associated reason via aria-describedby.
      const sw = within(pointCard).getByRole("switch", { name: "Enable Point and Chat" });
      expect(sw).toBeDisabled();
      expect(sw).not.toBeChecked();
      expect(sw).toHaveAccessibleDescription("Desktop app required");
      expect(pointCard.querySelector('[data-plugin-switch-state="unavailable"]')).toHaveTextContent("Desktop app required");

      // UX-147 state 2: supported & Off -> enabled unchecked without unavailable note.
      const overview = usePluginsStore.getState().overview!;
      const setSnapEnabled = (enabled: boolean, saving = false) => {
        act(() => {
          useSnapshot.setState({ status: "ready", state: { supported: true } as typeof prevSnap.state });
          usePluginsStore.setState({
            overview: {
              ...overview,
              plugins: overview.plugins.map((p) => (p.id === "snap_shot" ? { ...p, enabled } : p)),
            },
            savingIds: saving ? { snap_shot: true } : {},
          });
        });
      };
      setSnapEnabled(false, false);
      expect(sw).toBeEnabled();
      expect(sw).not.toBeChecked();
      expect(sw).not.toHaveAttribute("aria-describedby");
      expect(pointCard.querySelector("[data-plugin-switch-state]")).toBeNull();

      // UX-147 state 3: saving -> disabled with distinct Saving… status linked via aria-describedby.
      setSnapEnabled(false, true);
      expect(sw).toBeDisabled();
      expect(sw).toHaveAccessibleDescription("Saving…");
      expect(pointCard.querySelector('[data-plugin-switch-state="saving"]')).toHaveTextContent("Saving…");

      // UX-147 state 4: supported & On -> enabled checked without status note.
      setSnapEnabled(true, false);
      expect(sw).toBeEnabled();
      expect(sw).toBeChecked();
      expect(sw).not.toHaveAttribute("aria-describedby");
      expect(pointCard.querySelector("[data-plugin-switch-state]")).toBeNull();
    } finally {
      act(() => { useSnapshot.setState({ status: prevSnap.status, state: prevSnap.state }); });
    }
  });
});
