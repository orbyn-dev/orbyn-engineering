import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { canonicalSettingsSection, parseRoute } from "../../../product/state/route";
import { defaultPrefs, useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { resetComputerControlStore } from "../../computer";
import { PerBotEditorModal } from "../../crew/settings/PerBotEditorModal";
import { PointAndChatTip } from "../../onboarding/pointAndChat/PointAndChatTip";
import { resetPluginsStore } from "../../plugins";
import { SettingsPage } from "../SettingsPage";
import { validateMcpDraft } from "./AddMcpServerModal";

beforeEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  resetPluginsStore();
  resetComputerControlStore();
  installMockFetch();
  window.location.hash = "";
  Element.prototype.scrollIntoView = vi.fn();
  useUi.getState().setPrefs({
    language: defaultPrefs.language, launchAtLogin: false, pointAndChatTipDismissed: false,
    spendCaps: { ...defaultPrefs.spendCaps }, customMcpServers: [], botCustomizations: {}, snapshotExcludedApps: [],
  });
});
afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  resetPluginsStore();
  resetComputerControlStore();
  vi.restoreAllMocks();
});

describe("Phase 3B (#4638) 7-Tab Settings consolidation & legacy redirects", () => {
  it("renders all 7 calm top-level Settings tabs and preserves prototype-safe legacy aliases", async () => {
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getAllByRole("link").map((link) => link.textContent)).toEqual([
      "General", "Crew & Bots", "Providers & Models", "Permissions & Safety", "Vault", "Usage & Budgets", "System & Shortcuts",
    ]);
    for (const [hash, expected] of [
      ["#/settings/appearance", { name: "settings", section: "general" }], ["#/settings/chat", { name: "settings", section: "general" }],
      ["#/settings/git", { name: "settings", section: "providers" }], ["#/settings/source-control?tab=worktrees", { name: "settings", section: "providers", tab: "worktrees" }],
      ["#/settings/diffs/constructor", { name: "settings", section: "providers", row: "constructor" }],
      ["#/settings/privacy", { name: "settings", section: "secrets" }], ["#/settings/vault", { name: "settings", section: "secrets" }],
      ["#/settings/permissions", { name: "settings", section: "safety" }], ["#/settings/usage", { name: "settings", section: "budgets" }],
      ["#/settings/keybindings", { name: "settings", section: "maintenance" }], ["#/settings/projects", { name: "settings", section: "maintenance" }],
      ["#/settings/account", { name: "settings", section: "maintenance" }], ["#/settings/system", { name: "settings", section: "maintenance" }],
    ] as const) expect(parseRoute(hash)).toEqual(expected);
    expect(canonicalSettingsSection("constructor" as never)).toBe("constructor");
  });

  it("persists Language and Launch at login controls in General", async () => {
    const user = userEvent.setup();
    render(<SettingsPage section="general" onClose={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Language" }));
    await user.click(screen.getByRole("option", { name: "日本語" }));
    expect(useUi.getState().language).toBe("ja");
    const launch = screen.getByRole("switch", { name: "Launch at login" });
    expect(launch).not.toBeChecked(); await user.click(launch);
    expect(useUi.getState().launchAtLogin).toBe(true);
  });

  it("buffers Per-Bot Editor changes on Cancel and commits atomically on Save", async () => {
    const user = userEvent.setup();
    const onUpdateRole = vi.fn();
    const onEffortChange = vi.fn();
    const onClose = vi.fn();
    const role = { id: "build", role: "build" as const, name: "Builder", provider: "codex", model: "gpt-5", effort: "Medium" as const, enabled: true, faceStyle: "mochi" as const, responsibility: "", isolatedWorktree: false };
    const cancelled = render(<PerBotEditorModal role={role} providerChoices={["codex", "claude"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={onUpdateRole} onEffortChange={onEffortChange} onClose={onClose} />);
    const modal = await screen.findByRole("dialog", { name: /Per-Bot Editor · Builder/ });
    await user.type(within(modal).getByRole("textbox", { name: /System instructions/ }), "Discard me");
    const avatarBtn = within(modal).getByRole("region", { name: "Avatar" }).querySelectorAll("button")[1];
    if (avatarBtn) await user.click(avatarBtn);
    await user.click(within(modal).getByRole("button", { name: "Editor effort for Builder" }));
    await user.click(screen.getByRole("option", { name: "High" }));
    await user.click(within(modal).getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onUpdateRole).not.toHaveBeenCalled();
    expect(onEffortChange).not.toHaveBeenCalled();
    expect(useUi.getState().botCustomizations.build).toBeUndefined();
    cancelled.unmount();

    render(<SettingsPage section="crew" onClose={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Edit Builder" }));
    const dialog = await screen.findByRole("dialog", { name: /Per-Bot Editor · Builder/ });
    await user.type(within(dialog).getByRole("textbox", { name: /System instructions/ }), "Keep diffs focused and run tests.");
    await user.click(within(dialog).getByRole("button", { name: "Voice for Builder" }));
    await user.click(screen.getByRole("option", { name: /Cove/ }));
    await user.click(within(dialog).getByRole("button", { name: "Permissions for Builder" }));
    await user.click(screen.getByRole("option", { name: "Supervised" }));
    expect(within(dialog).getByRole("button", { name: "Create a routine" })).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Save bot" }));
    expect(useUi.getState().botCustomizations.build).toMatchObject({ systemInstructions: "Keep diffs focused and run tests.", voiceName: "cove", permissionMode: "supervised" });
  });

  it("validates malformed HTTP URLs safely and saves MCP server with vault://KEY syntax", async () => {
    expect(validateMcpDraft({ name: "bad", transport: "http", command: "", url: "https://[invalid", env: [] }, [])).toMatch(/valid http:\/\/ or https:\/\//);
    const user = userEvent.setup();
    render(<SettingsPage section="providers" onClose={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Add MCP Server" }));
    const dialog = await screen.findByRole("dialog", { name: "Add MCP Server" });
    await user.click(within(dialog).getByRole("button", { name: "Validate config" }));
    expect(within(dialog).getByRole("alert")).toHaveTextContent(/Enter a server name/);
    await user.type(within(dialog).getByRole("textbox", { name: "MCP server name" }), "atlas-docs-mcp");
    await user.click(within(dialog).getByRole("radio", { name: "HTTP" }));
    fireEvent.change(within(dialog).getByRole("textbox", { name: "MCP server URL" }), { target: { value: "https://[invalid" } });
    await user.click(within(dialog).getByRole("button", { name: "Validate config" }));
    expect(within(dialog).getByRole("alert")).toHaveTextContent(/valid http:\/\/ or https:\/\//);
    await user.click(within(dialog).getByRole("radio", { name: "stdio" }));
    await user.type(within(dialog).getByRole("textbox", { name: "MCP server command" }), "npx -y @atlas/docs-mcp");
    await user.type(within(dialog).getByRole("textbox", { name: "Environment variable name 1" }), "DOCS_API_TOKEN");
    await user.type(within(dialog).getByRole("textbox", { name: "Environment variable value 1" }), "vault://DOCS_API_TOKEN");
    await user.click(within(dialog).getByRole("button", { name: "Validate config" }));
    expect(within(dialog).getByRole("status")).toHaveTextContent(/Config valid \(saved locally\)/);
    await user.click(within(dialog).getByRole("button", { name: "Add server" }));
    expect(useUi.getState().customMcpServers[0]).toMatchObject({ name: "atlas-docs-mcp", transport: "stdio", command: "npx -y @atlas/docs-mcp", env: [{ key: "DOCS_API_TOKEN", valueRef: "vault://DOCS_API_TOKEN" }] });
    expect(await screen.findByText("atlas-docs-mcp")).toBeVisible();
    expect(screen.getByText("vault:// ref")).toBeVisible();
  });

  it("updates Dollar Spend Caps, Protected apps, Shortcuts + Scope switcher, and Point & Chat tip", async () => {
    const user = userEvent.setup();
    const budgets = render(<SettingsPage section="budgets" onClose={() => undefined} />);
    expect(await screen.findByRole("progressbar", { name: /Monthly budget usage/ })).toBeVisible();
    await user.type(screen.getByRole("spinbutton", { name: "Daily cap ($)" }), "15"); await user.tab();
    expect(useUi.getState().spendCaps.dailyCapUsd).toBe(15);
    const monthly = screen.getByRole("spinbutton", { name: "Monthly cap ($)" });
    await user.clear(monthly); await user.type(monthly, "120"); await user.tab();
    expect(useUi.getState().spendCaps.monthlyCapUsd).toBe(120);
    await user.click(screen.getByRole("radio", { name: "90%" }));
    expect(useUi.getState().spendCaps.alertAtPercent).toBe(90);
    await user.click(screen.getByRole("switch", { name: "Pause Crew runs at 100%" }));
    expect(useUi.getState().spendCaps.pauseCrewAtLimit).toBe(true);
    budgets.unmount();

    const safety = render(<SettingsPage section="safety" onClose={() => undefined} />);
    expect(await screen.findByText("Stall & crash-loop protection")).toBeVisible();
    expect(screen.queryByText(/Finite/i)).toBeNull();
    await user.type(screen.getByRole("textbox", { name: "Add protected app" }), "1Password");
    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual(["1Password"]);
    await user.click(screen.getByRole("button", { name: "Remove protected app 1Password" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual([]);
    safety.unmount();

    window.location.hash = "#/settings/maintenance?project=mock%3Ap-app&checkout=p-app";
    const sys = render(<SettingsPage section="maintenance" onClose={() => undefined} />);
    for (const label of ["Dictate (in composer)", "Point & Chat", "Toggle Sidebar", "Toggle Diff", "Toggle Terminal"]) expect(await screen.findByText(label)).toBeVisible();
    await user.click(await screen.findByRole("button", { name: "Back to All projects" }));
    expect(window.location.hash).toBe("#/settings/maintenance");
    sys.unmount();

    render(<PointAndChatTip />);
    const region = screen.getByRole("region", { name: "Point and Chat tip" });
    expect(region).toHaveTextContent(/Select anything, anywhere.*Point and Chat/);
    await user.click(within(region).getByRole("button", { name: "Try Point and Chat" }));
    await waitFor(() => expect(useUi.getState().palette).toBe("root"));
    await user.click(within(region).getByRole("button", { name: "Dismiss Point and Chat tip" }));
    expect(useUi.getState().pointAndChatTipDismissed).toBe(true);
    expect(screen.queryByRole("region", { name: "Point and Chat tip" })).toBeNull();
  });

  it("exposes 1-click Grant Computer Access in Permissions & Safety on desktop and hydrates on cold mount", async () => {
    const user = userEvent.setup();
    const browserView = render(<SettingsPage section="safety" onClose={() => undefined} />);
    await screen.findByText("Computer Use & macOS permissions");
    expect(screen.queryByRole("button", { name: "Grant Computer Access" })).toBeNull();
    browserView.unmount();

    const helperPath = "/Users/dev/Library/Application Support/Orbyn/Orbyn Computer Use.app";
    const tcc = { supported: true, accessibility: false, screen_recording: false, all_granted: false, step: "accessibility", step_index: 1, total_steps: 2, helper_bundle_path: helperPath };
    const invoke = vi.fn(async (cmd: string) =>
      cmd === "open_computer_use_grant_companion" ? { ...tcc, open: true }
        : cmd === "computer_use_tcc_status" ? { ...tcc, open: false }
          : cmd === "computer_permissions_status" ? { platform: "macos", accessibility: false, screen_recording: false, microphone: true, all_granted: false, polling: false, panes: [] } : null,
    );
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke };

    render(<SettingsPage section="safety" onClose={() => undefined} />);
    const grantBtn = await screen.findByRole("button", { name: "Grant Computer Access" });
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("computer_use_tcc_status", undefined));
    expect(screen.getByRole("link", { name: "Configure" })).toBeVisible();
    await user.click(grantBtn);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_computer_use_grant_companion", { helperBundlePath: helperPath }));
    expect(await screen.findByRole("button", { name: "Companion open" })).toBeDisabled();
  });

  it("syncs Per-Bot Editor voice list with Phase 4 catalog and preserves legacy saved custom voice", async () => {
    const user = userEvent.setup();
    const role = { id: "build", role: "build" as const, name: "Builder", provider: "codex", model: "gpt-5", effort: "Medium" as const, enabled: true, faceStyle: "mochi" as const, responsibility: "", isolatedWorktree: false };
    const fresh = render(<PerBotEditorModal role={role} providerChoices={["codex"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={() => undefined} onClose={() => undefined} />);
    await user.click(within(await screen.findByRole("dialog", { name: /Per-Bot Editor · Builder/ })).getByRole("button", { name: "Voice for Builder" }));
    const optionTexts = screen.getAllByRole("option").map((opt) => opt.textContent ?? "");
    expect(optionTexts).toEqual(["Sage — Warm & calm", "Helix — Crisp & clear", "Liora — Bright & steady", "Atlas — Low & focused", "Nova — Neutral studio", "Cove — Light & fast"]);
    expect(optionTexts.join(" ")).not.toMatch(/Juniper|Ember|Vale|Breeze/);
    fresh.unmount();

    useUi.getState().setPrefs({ botCustomizations: { build: { systemInstructions: "", voiceName: "juniper", voiceSpeed: 1, voiceLanguage: "auto", permissionMode: "inherit", attachedRoutines: [] } } });
    render(<PerBotEditorModal role={role} providerChoices={["codex"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={() => undefined} onClose={() => undefined} />);
    expect(within(await screen.findByRole("dialog", { name: /Per-Bot Editor · Builder/ })).getByRole("button", { name: "Voice for Builder" })).toHaveTextContent("Juniper (custom)");
  });
});
