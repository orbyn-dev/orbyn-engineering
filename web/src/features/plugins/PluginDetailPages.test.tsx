import { readFileSync } from "node:fs";
import { join } from "node:path";
import { StrictMode } from "react";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clockTime } from "../../lib/format";
import { engines, engineTools } from "../../../mock/fixtures";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { resetSnapshotRuntimeForTests } from "../snapshot/runtime";
import { SnapshotRuntime } from "../snapshot";
import { installSnapshotTransport } from "../snapshot/shell";
import * as pluginsApi from "./api";
import { api } from "./api";
import { PluginsPage } from "./PluginsPage";
import { resetPluginsStore, usePluginsStore } from "./state/pluginsStore";

function clearTauriBridge() {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}

async function waitForOverviewSettled() {
  await waitFor(() => {
    expect(usePluginsStore.getState().loading).toBe(false);
    expect(usePluginsStore.getState().overview).not.toBeNull();
  });
}

describe("Plugin detail pages", () => {
  let mock: ReturnType<typeof installMockFetch>;

  beforeEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    resetSnapshotRuntimeForTests();
    installSnapshotTransport(null);
    useUi.setState(useUi.getInitialState(), true);
    useWorkspace.setState(useWorkspace.getInitialState(), true);
    mock = installMockFetch();
    mock.reset("browser-profiles");
    mock.setBrowserProfiles([
      { id: "p1", name: "Work", in_use: false },
      { id: "p2", name: "Client demo", in_use: true },
    ]);
  });

  afterEach(() => {
    clearTauriBridge();
    resetPluginsStore();
    resetSnapshotRuntimeForTests();
    installSnapshotTransport(null);
    vi.restoreAllMocks();
  });

  it("configures Streaming Voice engine, validates shortcut, and updates toggles", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: false, engine: "builtin_sherpa", model_installed: false, listening: false,
      model_name: "sherpa-onnx-streaming-zipformer-en", capabilities: ["tts_replies"],
    });
    render(<PluginsPage plugin="streaming_voice" />);

    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitForOverviewSettled();
    expect(screen.queryByText(/decoupled from Computer Use/i)).toBeNull();
    expect(await screen.findByText("sherpa-onnx-streaming-zipformer-en")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Speech engine" }));
    await user.click(screen.getByRole("option", { name: /OS-native speech recognition/ }));
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.voice.engine).toBe("os_native"),
    );

    await user.click(screen.getByRole("button", { name: "Voice mode" }));
    await user.click(screen.getByRole("option", { name: /Continuous hands-free/ }));
    await waitFor(() => expect(usePluginsStore.getState().overview?.voice.mode).toBe("continuous"));

    const shortcut = screen.getByLabelText("Global & in-app shortcut");
    await user.clear(shortcut);
    await user.click(screen.getByRole("button", { name: "Save shortcut" }));
    expect(await screen.findByText("Voice shortcut must not be empty.")).toBeVisible();

    await user.type(shortcut, "Command+Shift+V");
    await user.click(screen.getByRole("button", { name: "Save shortcut" }));
    await waitFor(() => expect(usePluginsStore.getState().overview?.voice.hotkey).toBe("Command+Shift+V"));

    await user.click(screen.getByRole("switch", { name: "Floating Voice Pill" }));
    await waitFor(() => expect(usePluginsStore.getState().overview?.voice.floating_pill).toBe(false));
    await user.click(screen.getByRole("switch", { name: "Spoken replies" }));
    await waitFor(() => expect(usePluginsStore.getState().overview?.voice.tts_replies).toBe(true));
    await user.click(screen.getByRole("switch", { name: "Include active window by default" }));
    await waitFor(() => expect(usePluginsStore.getState().overview?.voice.include_active_window_default).toBe(true));
  });

  it("handles Computer Use modes, desktop permissions, grant validation, and humanized history", async () => {
    const statusPayload = {
      platform: "macos",
      accessibility: false,
      screen_recording: true,
      microphone: true,
      all_granted: false,
      polling: false,
      panes: [],
    };
    const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
      if (command === "computer_permissions_status" || command === "computer_permissions_stop_poll") {
        return statusPayload;
      }
      if (command === "computer_permissions_start_poll") return { ...statusPayload, polling: true };
      if (command === "computer_permissions_open_pane") return { ok: true, args };
      return null;
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 1,
    };

    const historySpy = vi.spyOn(api, "listComputerHistory").mockResolvedValue([
      {
        id: "ch-1",
        timestamp: "2026-12-01T10:15:00Z",
        actor: "agent",
        app_id: "com.apple.Safari",
        action: "click",
        target: "Safari · Submit button",
        decision: "always_allow",
        thread_id: "t-done",
      },
      {
        id: "ch-2",
        timestamp: "2026-12-01T10:12:00Z",
        actor: "agent",
        app_id: "",
        action: "screenshot",
        target: "Desktop",
        decision: "allow_once",
        thread_id: "t-done",
      },
    ]);

    const user = userEvent.setup();
    render(<PluginsPage plugin="computer_use" />);

    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    await waitForOverviewSettled();
    expect(screen.getByText("Beta")).toBeVisible();

    const historySection = screen.getByRole("region", { name: "Computer History" });
    expect(await within(historySection).findByText(/Safari · Submit button/)).toBeVisible();
    expect(within(historySection).getByText("Always allow")).toBeVisible();
    expect(within(historySection).getByText("Allow once")).toBeVisible();
    const expectedTime = clockTime("2026-12-01T10:12:00Z", useUi.getState().timestampFormat);
    const timeEl = within(historySection).getByText(expectedTime);
    expect(timeEl).toHaveAttribute("title", "2026-12-01T10:12:00Z");
    expect(historySpy).toHaveBeenCalled();

    await user.click(screen.getByRole("radio", { name: "Controlled" }));
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.computer_use).toMatchObject({
        enabled: true,
        mode: "controlled",
      }),
    );

    await user.click(screen.getByRole("button", { name: "Open System Settings for Accessibility" }));
    expect(invoke).toHaveBeenCalledWith("computer_permissions_open_pane", {
      pane: "accessibility",
    });

    // Empty grant validation happens client-side without sending a request, then clears on edit.
    await user.click(screen.getByRole("button", { name: "+ Add app rule" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "App ID, Bundle / AUMID, and Display name are required.",
    );
    expect(screen.getByLabelText("App ID")).toHaveAttribute("aria-invalid", "true");

    await user.type(screen.getByLabelText("App ID"), "com.apple.Safari");
    expect(screen.queryByRole("alert")).toBeNull();
    await user.type(screen.getByLabelText("Bundle / AUMID"), "com.apple.Safari");
    await user.type(screen.getByLabelText("Display name"), "Safari");
    await user.click(screen.getByRole("button", { name: "+ Add app rule" }));

    expect(await screen.findByText("Safari")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Decision for Safari" }));
    await user.click(screen.getByRole("option", { name: "Deny" }));
    await waitFor(() =>
      expect(
        usePluginsStore.getState().grants.find((g) => g.app_id === "com.apple.Safari")?.decision,
      ).toBe("deny"),
    );

    const consentSection = screen.getByRole("region", { name: "Per-app consent" });
    await user.click(within(consentSection).getByRole("button", { name: "Revoke Safari" }));
    await waitFor(() =>
      expect(
        usePluginsStore.getState().grants.find((g) => g.app_id === "com.apple.Safari"),
      ).toBeUndefined(),
    );

    await user.type(screen.getByLabelText("App ID"), "1password");
    await user.type(screen.getByLabelText("Bundle / AUMID"), "com.agilebits.onepassword7");
    await user.type(screen.getByLabelText("Display name"), "1Password");
    await user.click(screen.getByRole("button", { name: "+ Add app rule" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(/protected password, keychain/i);
  });

  it("renders app icons, filters, humanized decisions, thread links, and quick revoke on Computer History", async () => {
    const figmaIcon =
      "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI2NCIgaGVpZ2h0PSI2NCI+PC9zdmc+";

    vi.spyOn(api, "listComputerGrants").mockResolvedValue([
      {
        app_id: "figma",
        bundle_or_aumid: "com.figma.Desktop",
        display_name: "Figma",
        icon_data_url: figmaIcon,
        decision: "always_allow",
        updated_at: "2026-12-16T10:20:00Z",
      },
    ]);

    const historySpy = vi.spyOn(api, "listComputerHistory").mockResolvedValue([
      {
        id: "ch-figma",
        timestamp: "2026-12-16T10:20:00Z",
        actor: "agent",
        app_id: "figma",
        action: "desktop.click",
        target: "Figma · Export button",
        decision: "always_allow",
        thread_id: "t-approval",
      },
      {
        id: "ch-notes",
        timestamp: "2026-12-16T10:18:00Z",
        actor: "agent",
        app_id: "com.apple.Notes",
        action: "desktop.type",
        target: "Notes · Draft",
        decision: "allow_once",
        thread_id: "t-other",
      },
      {
        id: "ch-denied",
        timestamp: "2026-12-16T10:10:00Z",
        actor: "agent",
        app_id: "com.apple.Safari",
        action: "desktop.click",
        target: "Safari · Password field",
        decision: "deny",
        thread_id: "t-approval",
      },
    ]);

    const deleteGrantSpy = vi.spyOn(api, "deleteComputerGrant").mockResolvedValue({ deleted: true });

    const user = userEvent.setup();
    render(<PluginsPage plugin="computer_use" />);

    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    await waitForOverviewSettled();

    const historySection = screen.getByRole("region", { name: "Computer History" });
    expect(await within(historySection).findByText("Figma · Export button")).toBeVisible();
    expect(within(historySection).getByText("Always allow")).toBeVisible();
    expect(within(historySection).getByText("Allow once")).toBeVisible();
    expect(within(historySection).getByText("Denied")).toBeVisible();

    const img = historySection.querySelector("img");
    expect(img).not.toBeNull();
    expect(img).toHaveAttribute("src", figmaIcon);

    const threadLinks = within(historySection).getAllByRole("link", { name: "t-approval" });
    expect(threadLinks[0]).toHaveAttribute("href", "#/threads/t-approval");

    // Filter by app (client-side) -> hides non-matching apps.
    await user.click(within(historySection).getByRole("button", { name: "Filter history by app" }));
    await user.click(screen.getByRole("option", { name: "Figma" }));
    expect(within(historySection).getByText("Figma · Export button")).toBeVisible();
    expect(within(historySection).queryByText("Notes · Draft")).toBeNull();

    // Clear filter restores all rows, reloads history, and moves focus to the filter input.
    await user.click(within(historySection).getByRole("button", { name: "Clear" }));
    expect(within(historySection).getByText("Notes · Draft")).toBeVisible();
    expect(within(historySection).getByLabelText("Filter by thread ID")).toHaveFocus();

    // Thread filter calls loadComputerDetails({ thread_id, limit: 100 }).
    await user.type(within(historySection).getByLabelText("Filter by thread ID"), "t-approval");
    await user.click(within(historySection).getByRole("button", { name: "Apply" }));
    await waitFor(() =>
      expect(historySpy).toHaveBeenCalledWith({ thread_id: "t-approval", limit: 100 }),
    );

    // One-click Revoke right from the Figma history row moves focus to the section heading when no revocable rows remain.
    const figmaRevokeBtn = within(historySection).getByRole("button", { name: "Revoke Figma" });
    await user.click(figmaRevokeBtn);
    await waitFor(() => expect(deleteGrantSpy).toHaveBeenCalledWith("figma"));
    await waitFor(() =>
      expect(within(historySection).queryByRole("button", { name: "Revoke Figma" })).toBeNull(),
    );
    expect(within(historySection).getByRole("heading", { name: "Computer History (computer.act)" })).toHaveFocus();
  });

  it("renders browser-safe fallback notice on Computer Use when desktop shell is absent", async () => {
    render(<PluginsPage plugin="computer_use" />);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    await waitForOverviewSettled();
    const permSection = screen.getByRole("region", { name: "System permissions" });
    expect(within(permSection).getByText(/Desktop app required/i)).toBeVisible();
    expect(
      within(permSection).queryByRole("button", { name: "Open System Settings for Accessibility" }),
    ).toBeNull();
  });

  it("stops unbounded GET /api/engines retries on failure and recovers on Retry", async () => {
    const user = userEvent.setup();
    mock.fail("/api/engines", 1, 500, "internal", "Engine catalog unavailable");
    const fetchSpy = vi.mocked(fetch);

    render(<PluginsPage plugin="code_mode" />);
    await waitForOverviewSettled();

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Engine catalog unavailable");
    const engineCalls = () =>
      fetchSpy.mock.calls.filter(([url]) => String(url) === "/api/engines").length;
    expect(engineCalls()).toBe(1);

    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("switch", { name: "Claude Code" })).toBeVisible();
    expect(engineCalls()).toBe(2);
  });

  it("renders consolidated Built-in and Labs detail pages", async () => {
    useWorkspace.setState({
      engines: {
        data: engines.filter((engine) => engine.id === "claude" || engine.id === "codex"),
        error: null,
        loading: false,
      },
    });

    const view = render(
      <>
        <SnapshotRuntime />
        <PluginsPage plugin="snap_shot" />
      </>,
    );
    expect(await screen.findByRole("heading", { name: "Point and Chat" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByText(/requires the Orbyn desktop app/i)).toBeVisible();
    view.unmount();

    const browser = render(<PluginsPage plugin="browser" />);
    expect(await screen.findByRole("heading", { name: "Browser & Page Checks" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByRole("table", { name: "Browser profiles" })).toBeVisible();
    browser.unmount();

    const sem = render(<PluginsPage plugin="sem" />);
    expect(await screen.findByRole("heading", { name: "Semantic Code (sem)" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByText("100% local · Offline")).toBeVisible();
    sem.unmount();

    const codeMode = render(<PluginsPage plugin="code_mode" />);
    expect(await screen.findByRole("heading", { name: "Code Mode (PTC)" })).toBeVisible();
    await waitForOverviewSettled();
    expect(screen.getByRole("heading", { name: "Engines" })).toBeVisible();
    expect(await screen.findByRole("switch", { name: "Claude Code" })).toBeVisible();
    expect(screen.queryByRole("switch", { name: "Use Code Mode" })).toBeNull();
    codeMode.unmount();

    const devices = render(<PluginsPage plugin="devices" />);
    expect(await screen.findByRole("heading", { name: "Devices & Simulators" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByRole("table", { name: "Device tools" })).toBeVisible();
    devices.unmount();

    const replaceSpy = vi.spyOn(window.history, "replaceState");
    render(<PluginsPage plugin="labs" />);
    expect(await screen.findByRole("heading", { name: "Labs" })).toBeVisible();
    await waitFor(() => expect(window.location.hash).toBe("#/settings/general"));
    expect(replaceSpy).toHaveBeenCalledWith(null, "", "#/settings/general");
    expect(screen.queryByRole("switch", { name: "Context window indicator" })).toBeNull();
    expect(screen.getByRole("link", { name: "Open General settings" })).toHaveAttribute(
      "href",
      "#/settings/general",
    );
  });

  it("renders Installed & External pages (MCP, Connectors, Provider Plugins)", async () => {
    useWorkspace.setState({
      engines: {
        data: engines.filter((engine) => engine.id === "claude"),
        error: null,
        loading: false,
      },
    });
    vi.spyOn(api, "engineTools").mockResolvedValue(engineTools("claude"));

    const mcp = render(<PluginsPage plugin="mcp" />);
    expect(await screen.findByRole("heading", { name: "MCP Servers" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByText("GitHub")).toBeVisible();
    expect(await screen.findByText("Claude Code tools & MCP inspection")).toBeVisible();
    mcp.unmount();

    const connectors = render(<PluginsPage plugin="connectors" />);
    expect(await screen.findByRole("heading", { name: "Connectors" })).toBeVisible();
    await waitForOverviewSettled();
    expect(screen.getByText("Linear")).toBeVisible();
    expect(screen.getByText("OpenBot AG-UI")).toBeVisible();
    expect(screen.getByRole("link", { name: "Settings → Providers" })).toHaveAttribute(
      "href",
      "#/settings/providers",
    );
    connectors.unmount();

    const providers = render(<PluginsPage plugin="provider_plugins" />);
    expect(await screen.findByRole("heading", { name: "Provider Plugins" })).toBeVisible();
    await waitForOverviewSettled();
    const list = screen.getByRole("region", { name: "Installed provider plugins" });
    expect(within(list).getByText("orbyn-skills")).toBeVisible();
    expect(within(list).getByText("vercel-plugin")).toBeVisible();
    expect(screen.getByRole("link", { name: "Open Skills →" })).toHaveAttribute("href", "#/skills");
    providers.unmount();
  });


  it("Streaming Voice: StrictMode first load against the default mock settles Unavailable, never Check failed", async () => {
    render(
      <StrictMode>
        <PluginsPage plugin="streaming_voice" />
      </StrictMode>,
    );
    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByText("sherpa-onnx-streaming-zipformer-en")).toBeInTheDocument();
    await waitFor(() => expect(usePluginsStore.getState().voiceStatus?.ready).toBe(false));
    expect(screen.queryByText("Check failed")).toBeNull();
    expect(screen.getByRole("alert")).toHaveTextContent("unavailable in this build");
    expect(usePluginsStore.getState().voiceStatusError).toBeNull();
  });

  it("Streaming Voice: StrictMode's superseded first check never leaves Check failed", async () => {
    type Status = Awaited<ReturnType<typeof api.voiceStatus>>;
    const ready: Status = {
      ready: true,
      engine: "builtin_sherpa",
      model_installed: true,
      model_name: "sherpa-onnx-streaming-zipformer-en",
      listening: false,
    };
    let resolveFirst!: (value: Status) => void;
    let resolveSecond!: (value: Status) => void;
    const spy = vi
      .spyOn(api, "voiceStatus")
      .mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }))
      .mockImplementationOnce(() => new Promise((resolve) => { resolveSecond = resolve; }));

    render(
      <StrictMode>
        <PluginsPage plugin="streaming_voice" />
      </StrictMode>,
    );
    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitFor(() => expect(spy).toHaveBeenCalledTimes(2));

    // StrictMode's first (superseded) check resolves first while the latest is still pending. It must not mark failure.
    resolveFirst(ready);
    await waitFor(() => expect(usePluginsStore.getState().voiceStatusError).toBeNull());
    // The latest success owns the status and clears any earlier failure.
    resolveSecond(ready);
    expect(await screen.findByText("sherpa-onnx-streaming-zipformer-en")).toBeInTheDocument();
    await waitFor(() => expect(usePluginsStore.getState().voiceStatus?.ready).toBe(true));
    expect(screen.queryByText("Check failed")).toBeNull();
    expect(screen.queryByText("Failed to load")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(usePluginsStore.getState().voiceStatusError).toBeNull();
  });

  it("Streaming Voice: a genuine readiness failure still shows Check failed, and a later success clears it", async () => {
    type Status = Awaited<ReturnType<typeof api.voiceStatus>>;
    const ready: Status = {
      ready: true,
      engine: "builtin_sherpa",
      model_installed: true,
      model_name: "sherpa-onnx-streaming-zipformer-en",
      listening: false,
    };
    const user = userEvent.setup();
    const spy = vi
      .spyOn(api, "voiceStatus")
      .mockRejectedValueOnce(new Error("voice offline"))
      .mockRejectedValueOnce(new Error("voice offline"))
      .mockResolvedValueOnce(ready);

    render(
      <StrictMode>
        <PluginsPage plugin="streaming_voice" />
      </StrictMode>,
    );
    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    expect(await screen.findByText("Check failed")).toBeVisible();
    expect(screen.getAllByText("Failed to load").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByRole("alert")).toHaveTextContent("Something went wrong.");
    expect(spy).toHaveBeenCalledTimes(2);

    await user.click(screen.getByRole("button", { name: "Retry speech recognizer" }));
    expect(await screen.findByText("sherpa-onnx-streaming-zipformer-en")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("Check failed")).toBeNull());
    expect(screen.queryByRole("alert")).toBeNull();
    expect(usePluginsStore.getState().voiceStatusError).toBeNull();
    expect(spy).toHaveBeenCalledTimes(3);
  });

  it("default mock: Browser page loads an honest empty profile list without a 404 error", async () => {
    mock.reset("default");
    render(<PluginsPage plugin="browser" />);
    expect(await screen.findByRole("heading", { name: "Browser & Page Checks" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByText("No profiles yet")).toBeVisible();
    expect(screen.getByRole("button", { name: "New profile" })).toBeVisible();
    expect(screen.queryByText(/Couldn’t read the browser profiles/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("renders a single Plugins breadcrumb back link on detail pages and meets 24px+ target sizes", async () => {
    render(<PluginsPage plugin="computer_use" />);
    expect(await screen.findByRole("heading", { name: "Computer Use" })).toBeVisible();
    const crumbs = screen.getByRole("navigation", { name: "Breadcrumb" });
    expect(within(crumbs).getByRole("link", { name: "Plugins" })).toHaveAttribute("href", "#/plugins");
    expect(screen.queryByRole("link", { name: "Back to Plugins" })).toBeNull();

    const pluginsCss = readFileSync(join(process.cwd(), "src/features/plugins/ui/plugins.css"), "utf8");
    const surfacesCss = readFileSync(join(process.cwd(), "src/features/plugins/ui/plugins-surfaces.css"), "utf8");
    expect(pluginsCss).toMatch(/\.plugins-crumbs\s+a\s*\{[^}]*min-height:\s*24px;/s);
    expect(pluginsCss).toMatch(/\.plugins-history-thread\s*\{[^}]*min-height:\s*24px;/s);
    expect(pluginsCss).toMatch(/\.plugins-search-wrap\s+\.native-search-input\s*\{[^}]*height:\s*26px;/s);
    expect(surfacesCss).toMatch(/\.plugins-page\s+:is\(\.tg-toggle,\s*\.tg-open-skills\)\s*\{[^}]*min-height:\s*var\(--hit\);/s);
  });

  it("SemPluginPage renders identical DOM with ready availability metadata and Verify works", async () => {
    const user = userEvent.setup();
    const semStatusSpy = vi.spyOn(pluginsApi, "semStatus").mockResolvedValue({
      available: true,
      version: "0.30.1",
      source: "bundled",
      local_only: true,
      pinned_version: "0.30.1",
      pinned_commit: "9f4a8b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a",
      reason: null,
    });

    const baseline = render(<PluginsPage plugin="sem" />);
    expect(await screen.findByRole("heading", { name: "Semantic Code (sem)" })).toBeVisible();
    await waitForOverviewSettled();
    expect(await screen.findByText("v0.30.1 · Bundled helper")).toBeVisible();
    const baselineHtml = screen.getByRole("region", {
      name: "Semantic Code (sem) local status",
    }).outerHTML;
    baseline.unmount();

    const currentOverview = usePluginsStore.getState().overview!;
    usePluginsStore.setState({
      overview: {
        ...currentOverview,
        plugins: currentOverview.plugins.map((entry) =>
          entry.id === "sem"
            ? {
                ...entry,
                availability: "ready",
              }
            : entry,
        ),
      },
    });
    vi.spyOn(api, "pluginsOverview").mockResolvedValue(usePluginsStore.getState().overview!);

    render(<PluginsPage plugin="sem" />);
    expect(await screen.findByRole("heading", { name: "Semantic Code (sem)" })).toBeVisible();
    expect(await screen.findByText("v0.30.1 · Bundled helper")).toBeVisible();
    const withAvailabilityHtml = screen.getByRole("region", {
      name: "Semantic Code (sem) local status",
    }).outerHTML;
    expect(withAvailabilityHtml).toBe(baselineHtml);

    const callsBeforeVerify = semStatusSpy.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Verify" }));
    await waitFor(() => expect(semStatusSpy.mock.calls.length).toBe(callsBeforeVerify + 1));
  });
});
