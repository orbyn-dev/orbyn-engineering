import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Project } from "../../api/types";
import { BotFace } from "../../features/crew/bot-faces/BotFace";
import { DraftView } from "../../features/onboarding/DraftView";
import { keyedFiles } from "../../features/onboarding/DraftView/draftHelpers";
import { PluginsHubView } from "../../features/plugins/pages/PluginsHubView";
import { resetPluginsStore } from "../../features/plugins/state/pluginsStore";
import { AppearanceSection } from "../../features/settings/pages/Appearance";
import { VaultSection } from "../../features/settings/secrets/VaultSection";
import { searchSettings } from "../../features/settings/settingsSearch";
import { useDictationStore } from "../../features/voice";
import { SidebarCrewLink } from "../../features/workspace/sidebar/contributions/sidebarWorkContributions";
import { useConnection } from "../../product/state/connection";
import { DRAFT_KEY, useDraftStore } from "../../product/state/draftStore";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";

let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => {
  mock = installMockFetch();
  delete document.documentElement.dataset.reduceMotion;
  useUi.setState({ drafts: {}, panelAnimationMs: 300, botAnimations: true, botAnimMode: "subtle" });
  useDraftStore.setState({ files: [], snapShots: [], launch: null, missingAttachments: false });
  useDictationStore.getState().reset();
  resetPluginsStore();
});
afterEach(() => { vi.restoreAllMocks(); delete document.documentElement.dataset.reduceMotion; useConnection.setState({ crewPreview: false }); });

describe("W6-B UI/UX polish regressions (#4664)", () => {
  it("VaultSection exposes focusable id='secrets-vault' and settingsSearch registers maintenance-shortcuts", () => {
    render(<VaultSection />);
    expect(document.getElementById("secrets-vault")).toHaveAttribute("tabindex", "-1");
    expect(searchSettings("keyboard shortcuts", false).map((s) => s.id)).toContain("maintenance-shortcuts");
  });

  it("SidebarCrewLink avoids double-highlighting parent Crew while Team or Activity is active, and marks setup cleanly", () => {
    useConnection.setState({ crewPreview: true });
    const { rerender } = render(<SidebarCrewLink route={{ name: "crew", tab: "team" }} />);
    expect(screen.getByRole("link", { name: "Crew" })).not.toHaveAttribute("data-active");
    expect(screen.getByRole("link", { name: "Crew" })).not.toHaveAttribute("aria-current");
    expect(screen.getByRole("link", { name: "Team" })).toHaveAttribute("aria-current", "page");
    rerender(<SidebarCrewLink route={{ name: "crew", tab: "activity" }} />);
    expect(screen.getByRole("link", { name: "Crew" })).not.toHaveAttribute("data-active");
    expect(screen.getByRole("link", { name: "Crew" })).not.toHaveAttribute("aria-current");
    expect(screen.getByRole("link", { name: "Activity" })).toHaveAttribute("aria-current", "page");
    rerender(<SidebarCrewLink route={{ name: "crew", tab: "setup" }} />);
    expect(screen.getByRole("link", { name: "Crew" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Team" })).not.toHaveAttribute("aria-current");
  });

  it("DraftView avoids full_access flash, inserts dictation at cursor, restores checkout focus, and stabilizes file keys", async () => {
    const user = userEvent.setup();
    mock.handle("PUT", "/api/preferences", { values: { default_permission_mode: "supervised" } });
    let releasePrefs: (() => void) | null = null;
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/api/settings/preferences/query") && String(init?.body ?? "").includes("default_permission_mode")) {
        return new Promise<Response>((resolve) => { releasePrefs = () => { void baseFetch(input, init).then(resolve); }; });
      }
      return baseFetch(input, init);
    });
    const codex = { id: "codex", name: "Codex", installed: true, auth: "logged_in", capabilities: { managed: true, permission_modes: ["supervised", "full_access"] } } as unknown as EngineStatus;
    useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "App", trusted: true, is_git: true, path: "/app" } as Project], loading: false, error: null }, engines: { data: [codex], loading: false, error: null }, threads: {} });
    useUi.getState().setDraft(DRAFT_KEY, "Hello world");
    render(<DraftView projectId="p-app" />);
    await waitFor(() => expect(releasePrefs).not.toBeNull());
    expect(screen.getByRole("button", { name: "Permissions: Supervised" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    await act(async () => { releasePrefs!(); await Promise.resolve(); });
    await waitFor(() => expect(screen.getByRole("button", { name: "Send" })).toBeEnabled());
    const box = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    box.focus(); box.setSelectionRange(5, 5);
    act(() => { useDictationStore.getState().startDictation(DRAFT_KEY, "toggle"); useDictationStore.getState().setInterimText("kind"); });
    await user.click(screen.getByRole("button", { name: "Insert dictation" }));
    expect(box).toHaveValue("Hello kind world");
    const checkoutBtn = screen.getByRole("button", { name: "Current checkout" });
    await user.click(checkoutBtn); expect(screen.getByRole("menu", { name: "checkout" })).toBeVisible();
    await user.keyboard("{Escape}"); expect(checkoutBtn).toHaveFocus();
    const dup = new File(["x"], "a.txt", { lastModified: 100 });
    expect(keyedFiles([dup, dup]).map((e) => e.key)).toEqual(["a.txt:1:100", "a.txt:1:100#1"]);
  });

  it("PluginsHubView shows loading status; Appearance Enter commits FontRow and Reduce motion stops BotFace", async () => {
    const user = userEvent.setup();
    render(<><PluginsHubView /><AppearanceSection /><BotFace role="chief_of_staff" state="thinking" label="Chief" /></>);
    expect(screen.getByRole("status")).toHaveTextContent("Loading plugins…");
    await user.click(screen.getByRole("button", { name: /^Fonts & code size/ }));
    await user.type(screen.getByRole("textbox", { name: "Interface font" }), "Inter{Enter}");
    expect(useUi.getState().typography.uiFont).toBe("Inter");
    const face = screen.getByRole("img", { name: "Chief" });
    expect(face).toHaveAttribute("data-animated", "true");
    await user.click(screen.getByRole("switch", { name: "Reduce motion" }));
    expect(document.documentElement.dataset.reduceMotion).toBe("true"); expect(face).toHaveAttribute("data-animated", "false");
    await user.click(screen.getByRole("switch", { name: "Reduce motion" }));
    expect(document.documentElement.dataset.reduceMotion).toBeUndefined(); expect(face).toHaveAttribute("data-animated", "true");
  });
});
