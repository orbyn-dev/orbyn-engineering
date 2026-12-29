import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { canonicalSettingsSection, parseRoute } from "../../../product/state/route";
import { defaultPrefs, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { useComputerControlStore } from "../../computer";
import { BotFace, resolveConfiguredBotAvatar, useCrewProfiles } from "../../crew";
import { fromWireGlobalSettings, fromWireProjectProfile, toWireGlobalSettings, toWireProjectProfile } from "../../crew/home/crewProfileCodec";
import { buildDefaultProjectProfile, DEFAULT_CREW_GLOBAL } from "../../crew/home/crewProfileModel";
import { sanitizeGlobal } from "../../crew/home/crewProfileSanitize";
import { PerBotEditorModal } from "../../crew/settings/PerBotEditorModal";
import { createSnapshotMock } from "../../../../mock/snapshot";
import { installSnapshotTransport } from "../../snapshot/shell";
import { resetSnapshotRuntimeForTests, useSnapshot } from "../../snapshot/runtime";
import { macState, recordingTarget } from "../../snapshot/snapshotFixture.test-support";
import { PointAndChatTip } from "../../onboarding/pointAndChat/PointAndChatTip";
import { PluginsPage, resetPluginsStore } from "../../plugins";
import { UsagePage } from "../../usage/UsagePage";
import { useLiveVoiceCallStore } from "../../voice";
import { SettingsPage } from "../SettingsPage";
import { searchSettings } from "../settingsSearch";

beforeEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  localStorage.clear(); useLiveVoiceCallStore.getState().reset();
  resetPluginsStore();
  useComputerControlStore.getState().reset();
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
  useLiveVoiceCallStore.getState().reset();
  resetSnapshotRuntimeForTests();
  installSnapshotTransport(null);
  resetPluginsStore();
  useComputerControlStore.getState().reset();
  vi.restoreAllMocks();
});

describe("Phase 3B (#4638) Settings consolidation & legacy redirects", () => {
  it("renders the split top-level Settings tabs and preserves legacy aliases", async () => {
    render(<SettingsPage section="general" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getAllByRole("heading").map((heading) => heading.textContent)).toEqual([
      "Preferences", "Workspace", "Access & system",
    ]);
    expect(within(nav).getAllByRole("link").map((link) => link.textContent)).toEqual([
      "General", "Keybindings", "Crew & Bots", "Providers & Models", "Projects", "Permissions & Safety", "Vault", "System",
    ]);
    for (const [hash, expected] of [
      ["#/settings/appearance", { name: "settings", section: "general" }], ["#/settings/chat", { name: "settings", section: "general" }],
      ["#/settings/harness", { name: "settings", section: "providers" }],
      ["#/settings/git", { name: "settings", section: "providers", tab: "git-prs" }], ["#/settings/source-control?tab=worktrees", { name: "settings", section: "providers", tab: "worktrees" }],
      ["#/settings/diffs/constructor", { name: "settings", section: "providers", tab: "git-prs", row: "constructor" }],
      ["#/settings/privacy", { name: "settings", section: "secrets" }], ["#/settings/vault", { name: "settings", section: "secrets" }],
      ["#/settings/permissions", { name: "settings", section: "safety" }],
      ["#/settings/budgets", { name: "usage" }], ["#/settings/usage", { name: "usage" }], ["#/settings/usage-budgets", { name: "usage" }],
      ["#/settings/keybindings", { name: "settings", section: "keybindings" }], ["#/settings/shortcuts", { name: "settings", section: "keybindings" }],
      ["#/settings/projects", { name: "settings", section: "projects" }],
      ["#/settings/account", { name: "settings", section: "maintenance" }], ["#/settings/system", { name: "settings", section: "maintenance" }],
    ] as const) expect(parseRoute(hash)).toEqual(expected);
    expect(canonicalSettingsSection("constructor" as never)).toBe("constructor");
  });

  it("omits dead General controls, removes fake MCP modal, and only inspects supported MCP providers", async () => {
    const gen = render(<SettingsPage section="general" onClose={() => undefined} />); await screen.findByRole("heading", { level: 2, name: "Notifications" });
    expect(screen.queryByRole("button", { name: "Language" })).toBeNull(); expect(screen.queryByRole("switch", { name: "Launch at login" })).toBeNull(); expect(searchSettings("Launch at login", true)).toEqual([]); gen.unmount();
    const prov = render(<SettingsPage section="providers" onClose={() => undefined} />); await screen.findByRole("button", { name: "Git, pull requests & accounts" }); expect(screen.queryByRole("button", { name: "Add MCP Server" })).toBeNull(); expect(screen.queryByRole("link", { name: "Inspect MCP & tools" })).toBeNull(); prov.unmount();
    useWorkspace.setState({ engines: { data: [{ id: "claude", name: "Claude Code", installed: true }, { id: "codex", name: "Codex", installed: true }, { id: "opencode", name: "OpenCode", installed: true }, { id: "antigravity", name: "Antigravity", installed: true }] as never, error: null, loading: false } });
    render(<PluginsPage plugin="mcp" />);
    for (const l of ["Claude Code", "Codex"]) expect(await screen.findByText(`${l} tools & MCP inspection`)).toBeVisible();
    for (const l of ["OpenCode", "Antigravity"]) expect(screen.queryByText(`${l} tools & MCP inspection`)).toBeNull();
  });

  it("buffers Per-Bot Editor on Cancel/nav, preserves untouched Chief voice, persists global+project Shades, and migrates legacy baby_boss", async () => {
    const user = userEvent.setup(), onUpdateRole = vi.fn(), onEffortChange = vi.fn(), onClose = vi.fn();
    const role = { id: "chief", role: "chief" as const, name: "Chief of Staff", provider: "codex", model: "gpt-5", effort: "Medium" as const, enabled: true, faceStyle: "mochi" as const, responsibility: "", isolatedWorktree: false };
    const open = () => render(<PerBotEditorModal role={role} providerChoices={["codex", "claude"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={onUpdateRole} onEffortChange={onEffortChange} onClose={onClose} />);
    const c = open(), m = await screen.findByRole("dialog", { name: /Per-Bot Editor · Chief of Staff/ });
    expect(within(m).queryByRole("textbox", { name: /System instructions/ })).toBeNull(); expect(within(m).queryByRole("button", { name: /Permissions for/ })).toBeNull();
    await user.click(within(m).getByRole("button", { name: "Shades (Wayfarer sunglasses) for Chief of Staff" })); await user.click(within(m).getByRole("button", { name: "Create a routine" }));
    expect(onClose).toHaveBeenCalledTimes(1); expect(onUpdateRole).not.toHaveBeenCalled(); c.unmount();
    // Shades-only edit does not overwrite untouched Chief live voice preferences.
    useLiveVoiceCallStore.setState({ voiceId: "ember", speed: 1.25, language: "ja" });
    const sh = open(), shd = await screen.findByRole("dialog", { name: /Per-Bot Editor · Chief of Staff/ });
    await user.click(within(shd).getByRole("button", { name: "Shades (Wayfarer sunglasses) for Chief of Staff" })); await user.click(within(shd).getByRole("button", { name: "Save bot" }));
    expect(onUpdateRole).toHaveBeenCalledWith("chief", expect.objectContaining({ sunglasses: true })); expect(useLiveVoiceCallStore.getState()).toMatchObject({ voiceId: "ember", speed: 1.25, language: "ja" }); sh.unmount();
    // Explicit Chief voice edit syncs live into useLiveVoiceCallStore.
    const s = open(), d = await screen.findByRole("dialog", { name: /Per-Bot Editor · Chief of Staff/ });
    await user.click(within(d).getByRole("button", { name: "Voice for Chief of Staff" })); await user.click(screen.getByRole("option", { name: /Cove/ }));
    await user.click(within(d).getByRole("button", { name: "Voice language for Chief of Staff" })); await user.click(screen.getByRole("option", { name: "Vietnamese" }));
    await user.click(within(d).getByRole("button", { name: "Save bot" }));
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ voiceId: "cove", language: "vi" }); s.unmount();
    // Global & project-scoped wire round-trips preserve bot_sunglasses without side-effects in pure codecs.
    const dec = fromWireGlobalSettings(toWireGlobalSettings({ ...DEFAULT_CREW_GLOBAL, roles: DEFAULT_CREW_GLOBAL.roles.map((r) => (r.id === "chief" ? { ...r, sunglasses: true } : r)) }), DEFAULT_CREW_GLOBAL);
    expect(dec.roles.find((r) => r.id === "chief")?.sunglasses).toBe(true); expect(resolveConfiguredBotAvatar(dec, undefined, "chief_of_staff")).toMatchObject({ faceStyle: "mochi", sunglasses: true });
    const baseProj = buildDefaultProjectProfile("p-shades", DEFAULT_CREW_GLOBAL, "ready");
    const projWithShades = { ...baseProj, useGlobalDefaults: false, roles: baseProj.roles.map((r) => (r.id === "build" ? { ...r, sunglasses: true } : r)) };
    const projWire = toWireProjectProfile(projWithShades, DEFAULT_CREW_GLOBAL);
    expect(projWire.bot_sunglasses).toEqual({ build: true });
    const projDecoded = fromWireProjectProfile(projWire, DEFAULT_CREW_GLOBAL, undefined, false);
    expect(projDecoded.useGlobalDefaults).toBe(false); expect(projDecoded.roles.find((r) => r.id === "build")?.sunglasses).toBe(true);
    // Store mutation syncs Shades live to BotFace and preserves earlier canonical role when adding a second bot.
    useCrewProfiles.getState().setGlobal({ ...DEFAULT_CREW_GLOBAL, roles: DEFAULT_CREW_GLOBAL.roles.map((r) => (r.id === "chief" ? { ...r, sunglasses: true } : r)) });
    const f1 = render(<BotFace role="chief_of_staff" />); expect(f1.container.querySelector('.bf-eyes.bb-shades[data-eye-style="shades"]')).not.toBeNull(); f1.unmount();
    const leg = sanitizeGlobal({ defaultFaceStyle: "baby_boss", roles: DEFAULT_CREW_GLOBAL.roles.map((r) => ({ ...r, faceStyle: "baby_boss" })) }, DEFAULT_CREW_GLOBAL, () => "default");
    expect(leg.defaultFaceStyle).toBe("mochi"); expect(resolveConfiguredBotAvatar(leg, undefined, "chief_of_staff")).toMatchObject({ faceStyle: "mochi", sunglasses: false });
    useCrewProfiles.getState().setGlobal(leg);
    const f2 = render(<BotFace role="chief_of_staff" />); expect(f2.container.querySelector('.bf-eyes[data-eye-style="open"]')).not.toBeNull(); f2.unmount();
    // UX-511: Builder modal picker disables reviewer_only Kiro, leaves draft on Codex, and Cancel retains saved assignment.
    useWorkspace.setState({ engines: { data: [{ id: "codex", name: "Codex", installed: true }, { id: "kiro", name: "Kiro", installed: true, crew_role: "reviewer_only", crew_role_reason: "Not yet confined for writing work" }] as never, error: null, loading: false } });
    const builderUpdate = vi.fn();
    const builderRole = { id: "build", role: "build" as const, name: "Builder", provider: "Codex", model: "default", effort: "Medium" as const, enabled: true, faceStyle: "mochi" as const, responsibility: "", isolatedWorktree: true };
    const bm = render(<PerBotEditorModal role={builderRole} providerChoices={["Codex", "Kiro"]} byEngine={{}} liveModelsFor={() => undefined} onUpdateRole={builderUpdate} onClose={onClose} />);
    const bd = await screen.findByRole("dialog", { name: /Per-Bot Editor · Builder/ });
    await user.click(within(bd).getByRole("button", { name: /Editor model for Builder:/ }));
    const mp = screen.getByRole("dialog", { name: "Editor model for Builder" });
    const kiroOpt = within(within(mp).getByRole("group", { name: "Kiro" })).getByRole("option", { name: "Provider default" });
    expect(kiroOpt).toHaveAttribute("aria-disabled", "true");
    await user.click(kiroOpt);
    await user.keyboard("{Escape}");
    expect(within(bd).getByRole("button", { name: /Editor model for Builder: Provider default Codex/ })).toBeVisible();
    await user.click(within(bd).getByRole("button", { name: "Cancel" }));
    expect(builderUpdate).not.toHaveBeenCalled();
    bm.unmount();
  });

  it("updates Dollar Spend Caps inline on Usage, Protected apps, Shortcuts + Scope switcher, and Point & Chat tip", async () => {
    const user = userEvent.setup();
    const usageView = render(<UsagePage />);
    expect(await screen.findByRole("progressbar", { name: /Spend budget usage/ })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Edit budget" }));
    await user.type(screen.getByRole("spinbutton", { name: "Daily cap ($)" }), "15"); await user.tab();
    expect(useUi.getState().spendCaps.dailyCapUsd).toBe(15);
    const monthly = screen.getByRole("spinbutton", { name: "Monthly cap ($)" });
    await user.clear(monthly); await user.type(monthly, "120"); await user.tab();
    expect(useUi.getState().spendCaps.monthlyCapUsd).toBe(120);
    await user.click(screen.getByRole("radio", { name: "90%" }));
    expect(useUi.getState().spendCaps.alertAtPercent).toBe(90);
    expect(screen.queryByRole("link", { name: "Budgets" })).toBeNull();
    useUi.getState().setPrefs({ spendCaps: { ...useUi.getState().spendCaps, monthlyCapUsd: 1 } });
    await waitFor(() => expect(monthly).toHaveValue(1)); usageView.unmount();

    const safety = render(<SettingsPage section="safety" onClose={() => undefined} />);
    expect(await screen.findByText("Stall & crash-loop protection")).toBeVisible();
    expect(screen.queryByRole("heading", { level: 2, name: "Desktop permissions" })).toBeNull(); expect(screen.getByText("Default 20 wakes / project")).toBeVisible();
    expect(screen.queryByText(/Finite/i)).toBeNull();
    await user.type(screen.getByRole("textbox", { name: "Add protected app" }), "1Password");
    await user.click(screen.getByRole("button", { name: "Add app" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual(["1Password"]);
    await user.click(screen.getByRole("button", { name: "Remove protected app 1Password" }));
    expect(useUi.getState().snapshotExcludedApps).toEqual([]);
    safety.unmount();

    // Checkout-scoped Permissions & Safety surfaces Crew load errors with Retry and preserves unconfigured status.
    window.location.hash = "#/settings/safety?project=mock%3Ap-app&checkout=p-app";
    const errSpy = vi.spyOn(useCrewProfiles.getState(), "hydrateGlobal").mockRejectedValueOnce(new Error("Crew offline"));
    const safetyErr = render(<SettingsPage section="safety" onClose={() => undefined} />);
    expect(await screen.findByText("Load failed")).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
    errSpy.mockRestore(); safetyErr.unmount();
    useCrewProfiles.setState((st) => ({ ...st, projects: { ...st.projects, "p-app": buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "unconfigured") } }));
    const hG = vi.spyOn(useCrewProfiles.getState(), "hydrateGlobal").mockResolvedValue(undefined);
    const hP = vi.spyOn(useCrewProfiles.getState(), "hydrateProject").mockResolvedValue(useCrewProfiles.getState().projects["p-app"]!);
    const saveSpy = vi.spyOn(useCrewProfiles.getState(), "saveProjectProfile").mockImplementation(() => undefined);
    const safetyProj = render(<SettingsPage section="safety" onClose={() => undefined} />);
    const wakeInput = await screen.findByRole("spinbutton", { name: "Chief wake ceiling" });
    await waitFor(() => expect(wakeInput).toBeEnabled());
    await user.clear(wakeInput); await user.type(wakeInput, "35");
    expect(saveSpy).toHaveBeenCalledWith("p-app", expect.objectContaining({ status: "unconfigured", chiefWakeCeiling: 35, useGlobalDefaults: false }));
    hG.mockRestore(); hP.mockRestore(); saveSpy.mockRestore(); safetyProj.unmount();
    window.location.hash = "";

    {
      const p = render(<PluginsPage plugin="labs" />);
      expect(await screen.findByRole("heading", { name: "Labs" })).toBeVisible();
      expect(screen.queryByRole("switch", { name: "Enable Labs" })).toBeNull();
      p.unmount();
    }
    for (const [id, h] of [["sem", "Semantic Code (sem)"], ["code_mode", "Code Mode (PTC)"], ["devices", "Devices & Simulators"]] as const) {
      const p = render(<PluginsPage plugin={id} />);
      expect(await screen.findByRole("heading", { name: h })).toBeVisible();
      expect(screen.getByRole("switch", { name: `Enable ${h}` })).toBeVisible();
      p.unmount();
    }

    const kb = render(<SettingsPage section="keybindings" onClose={() => undefined} />);
    const shortcutsEl = kb.container.querySelector("#maintenance-shortcuts") as HTMLElement;
    expect(shortcutsEl).not.toBeNull();
    expect(await within(shortcutsEl).findByLabelText("Filter keybindings")).toBeVisible();
    kb.unmount();

    window.location.hash = "#/settings/projects?project=mock%3Ap-app&checkout=p-app";
    const proj = render(<SettingsPage section="projects" onClose={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Back to All projects" }));
    expect(window.location.hash).toBe("#/settings/projects");
    proj.unmount();

    const sys = render(<SettingsPage section="maintenance" onClose={() => undefined} />);
    await waitFor(() => expect(sys.container.querySelector(".set-card.set-version-card")).not.toBeNull());
    sys.unmount();

    // Hidden in browser-only / unsupported mode (no snapshot runtime).
    const hiddenBrowser = render(<PointAndChatTip />);
    expect(screen.queryByRole("region", { name: "Point and Chat tip" })).toBeNull();
    hiddenBrowser.unmount();

    // Visible on desktop when Point & Chat is supported, enabled, and a composer target is registered.
    const snapMock = createSnapshotMock({
      manual: true,
      state: macState({ supported: true, enabled: true, permissions: { screen_recording: true, accessibility: true }, needs_setup: null }),
    });
    installSnapshotTransport(snapMock);
    await useSnapshot.getState().start();
    // Still hidden when no target chat composer is mounted.
    const hiddenNoTarget = render(<PointAndChatTip />);
    expect(screen.queryByRole("region", { name: "Point and Chat tip" })).toBeNull();
    hiddenNoTarget.unmount();

    const { target } = recordingTarget("draft", "new-thread composer");
    useSnapshot.getState().registerTarget(target);
    render(<PointAndChatTip />);
    const region = screen.getByRole("region", { name: "Point and Chat tip" });
    expect(region).toHaveTextContent(/Select anything, anywhere.*Point and Chat.*⌥ Space/);
    await user.click(within(region).getByRole("button", { name: "Try Point and Chat" }));
    await waitFor(() => expect(snapMock.calls.some((call) => call.command === "snapshot_capture")).toBe(true));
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
