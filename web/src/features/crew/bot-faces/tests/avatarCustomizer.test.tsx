import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { BotResultRow } from "../../../thread/crew/BotResultRow";
import { ThreadDelegationCard } from "../../../thread/crew/ThreadDelegationCard";
import { BotMentionText } from "../../../thread/crew/studio/BotMentionText";
import { LiveBotActivityLine } from "../../../thread/crew/studio/LiveBotActivityLine";
import { ComposerActionContributions } from "../../../thread/composer/contributions/composerActionContributions";
import { fromWireProjectProfile, toWireBot, toWireProjectProfile } from "../../home/crewProfileCodec";
import { sanitizeGlobal } from "../../home/crewProfileSanitize";
import {
  CREW_PROFILES_STORAGE_KEY,
  DEFAULT_CREW_GLOBAL,
  DEFAULT_CREW_MODEL,
  buildDefaultProjectProfile,
  resolveConfiguredBotAvatar,
  useCrewProfiles,
  useCrewProfileWrites,
} from "../../home/crewProfileStore";
import { CrewSettingsPage } from "../../settings/CrewSettingsPage";
import {
  BOT_COLOR_PALETTE,
  BOT_SILHOUETTES,
  BOT_SILHOUETTE_IDS,
  BotAvatarPicker,
  BotFace,
  contrastRatio,
  normalizeBotSilhouette,
  pickAccessibleEyeInk,
  relativeLuminance,
  resetBotReactionHistory,
  resolveBotColor,
  type BotSilhouetteId,
} from "../index";

function independentContrast(bgHex: string, fgHex: string): number {
  const lum = (hex: string) => {
    const clean = hex.replace("#", "");
    const c = [0, 2, 4].map((o) => {
      const s = Number.parseInt(clean.slice(o, o + 2), 16) / 255;
      return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * c[0]! + 0.7152 * c[1]! + 0.0722 * c[2]!;
  };
  const [l1, l2] = [lum(bgHex), lum(fgHex)];
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  localStorage.clear();
  window.localStorage.removeItem(CREW_PROFILES_STORAGE_KEY);
  resetBotReactionHistory();
  useCrewProfileWrites.setState(new Map(), true);
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useUi.setState({ botAnimations: true, botAnimMode: "expressive", botFaceStyle: "mochi" });
  useCrewProfiles.setState({
    global: { ...DEFAULT_CREW_GLOBAL, roles: DEFAULT_CREW_GLOBAL.roles.map((r) => ({ ...r })) },
    projects: {},
  });
  useWorkspace.setState({
    projects: {
      data: [{ id: "p-1", name: "orbyn-app", path: "/workspace/orbyn-app", trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false }],
      error: null,
      loading: false,
    },
    engines: { data: [], error: null, loading: false },
    threads: {},
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("WCAG 2.1 AA 10-color bot-identity palette (#4637)", () => {
  it("verifies all 10 swatches match orbyn-designs#1135 hexes and pass >= 4.5:1 relative-luminance contrast", () => {
    expect(BOT_COLOR_PALETTE.map((s) => s.id)).toEqual([
      "amber", "cobalt", "emerald", "violet", "rose", "teal", "indigo", "terracotta", "slate", "ochre",
    ]);
    for (const swatch of BOT_COLOR_PALETTE) {
      const ratio = independentContrast(swatch.bg, swatch.ink);
      expect(ratio, `${swatch.id} (${swatch.bg} vs ${swatch.ink})`).toBeGreaterThanOrEqual(4.5);
      expect(contrastRatio(swatch.bg, swatch.ink)).toBeCloseTo(ratio, 4);
      expect(relativeLuminance(swatch.bg)).toBeGreaterThanOrEqual(0);
      expect(relativeLuminance(swatch.bg)).toBeLessThanOrEqual(1);
      expect(pickAccessibleEyeInk(swatch.bg)).toBe(swatch.ink);
    }
    const ochre = BOT_COLOR_PALETTE.find((s) => s.id === "ochre")!;
    expect(ochre).toMatchObject({ bg: "#CA8A04", ink: "#18181B" });
    expect(independentContrast(ochre.bg, ochre.ink)).toBeGreaterThanOrEqual(6.0);
  });

  it("maps palette keys, legacy aliases, and custom hexes to accessible foreground ink", () => {
    expect(resolveBotColor("blue", "builder")).toMatchObject({ id: "cobalt", bg: "#2563EB", ink: "#FFFFFF" });
    expect(resolveBotColor("pink", "designer")).toMatchObject({ id: "rose", bg: "#E11D48", ink: "#FFFFFF" });
    expect(resolveBotColor("ochre", "chief_of_staff")).toMatchObject({ id: "ochre", bg: "#CA8A04", ink: "#18181B" });
    expect(resolveBotColor("#FDE047", "custom")).toMatchObject({ id: null, bg: "#FDE047", ink: "#18181B" });
    expect(resolveBotColor("#1E3A8A", "custom")).toMatchObject({ id: null, bg: "#1E3A8A", ink: "#FFFFFF" });
  });
});

describe("14 organic silhouettes rendering, expressions, and reduced motion", () => {
  it("defines 14 distinct silhouette paths and normalizes legacy circle/diamond shapes", () => {
    expect(BOT_SILHOUETTE_IDS).toEqual([
      "pill", "blob", "pebble", "squircle", "cloud", "shield", "hex",
      "gem", "sprout", "drop", "arch", "clover", "star", "block",
    ]);
    expect(new Set(BOT_SILHOUETTES.map((s) => s.path)).size).toBe(14);
    expect(normalizeBotSilhouette("diamond")).toBe("gem");
    expect(normalizeBotSilhouette("circle")).toBe("cloud");
  });

  it.each(BOT_SILHOUETTE_IDS)("renders %s silhouette with open eyes and auto-selected AA ink", (shape: BotSilhouetteId) => {
    const { container, rerender } = render(
      <BotFace role="builder" shape={shape} color="cobalt" state="idle" size={40} label={`Bot ${shape}`} />,
    );
    const root = screen.getByRole("img", { name: `Bot ${shape}` });
    expect(root).toHaveAttribute("data-shape", shape);
    expect(root).toHaveAttribute("data-palette-color", "cobalt");
    expect(container.querySelector(`.bf-silhouette-head[data-silhouette="${shape}"]`)).not.toBeNull();
    expect(container.querySelector(".bf-silhouette-body")).toHaveAttribute("fill", "#2563EB");
    expect(container.querySelector(".bf-silhouette-body")).toHaveAttribute(
      "stroke",
      "color-mix(in srgb, var(--color-text) 16%, transparent)",
    );
    const eyeRects = container.querySelectorAll('.bf-eyes[data-eye-style="open"] .bb-eye rect');
    expect(eyeRects).toHaveLength(2);
    expect(eyeRects[0]).toHaveAttribute("fill", "#FFFFFF");

    rerender(<BotFace role="builder" shape={shape} color="ochre" state="idle" size={40} label={`Bot ${shape}`} />);
    expect(container.querySelector(".bf-silhouette-body")).toHaveAttribute("fill", "#CA8A04");
    expect(container.querySelector(".bb-eye rect")).toHaveAttribute("fill", "#18181B");
  });

  it("renders thinking •••, verified ^ ^ smile, failed subtle dot, optional sunglasses, and respects reduced motion", () => {
    const { container, rerender } = render(<BotFace role="researcher" shape="cloud" color="violet" state="thinking" size={32} />);
    expect(container.querySelectorAll('[data-silhouette-thinking="true"] .bf-sil-dot')).toHaveLength(3);

    rerender(<BotFace role="reviewer" shape="shield" color="emerald" state="idle" size={32} reaction={{ id: "sil-verified-1", kind: "verified" }} />);
    expect(container.querySelector('.bb-eyes-happy[data-eye-mark="happy"]')).not.toBeNull();
    expect(container.querySelector(".bf-smile")).not.toBeNull();

    rerender(<BotFace role="builder" shape="block" color="rose" state="failed" size={32} />);
    expect(container.querySelectorAll('.bf-eyes[data-eye-style="open"] .bb-eye rect')).toHaveLength(2);
    const concernedPaths = [...container.querySelectorAll('[data-eye-mark="concerned"] path')];
    expect(concernedPaths).toHaveLength(2);
    for (const p of concernedPaths) {
      // Single-segment calm slanted brow, never a crossed X path with two M commands.
      expect((p.getAttribute("d") ?? "").match(/M/g)).toHaveLength(1);
    }
    expect(container.querySelector('[data-failed-dot="true"]')).not.toBeNull();

    rerender(<BotFace role="chief_of_staff" shape="gem" color="amber" state="failed" sunglasses size={32} />);
    expect(container.querySelector('.bf-eyes.bb-shades[data-eye-style="shades"]')).not.toBeNull();
    expect(container.querySelector('[data-eye-mark="concerned"]')).not.toBeNull();

    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    rerender(<BotFace role="qa" shape="hex" color="teal" state="idle" size={32} reaction={{ id: "sil-reduced-1", kind: "verified" }} />);
    expect(container.querySelector(".bf-root")).not.toHaveAttribute("data-reaction");
    expect(container.querySelector(".bf-root")).toHaveAttribute("data-reaction-static", "verified");

    const silCss = readFileSync(join(process.cwd(), "src/features/crew/bot-faces/styles/silhouettes.css"), "utf8");
    expect(silCss).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*animation:\s*none\s*!important/);
    expect(silCss).toContain('[data-animated="false"]');
    expect(silCss).toContain('[data-state="failed"]');
  });
});

describe("BotAvatarPicker persistence and cross-surface propagation", () => {
  it("selects silhouettes, AA colors, and toggles optional Wayfarer sunglasses in BotAvatarPicker", async () => {
    const user = userEvent.setup();
    const changes: Array<{ face_shape: string; face_color: string; faceStyle?: string }> = [];
    const { container } = render(
      <BotAvatarPicker role="builder" botName="Builder" shape="block" color="cobalt" faceStyle="mochi" onChange={(n) => changes.push(n)} />,
    );
    const shapeGroup = screen.getByRole("radiogroup", { name: "Avatar silhouette for Builder" });
    const colorGroup = screen.getByRole("radiogroup", { name: "Avatar color for Builder" });
    expect(within(shapeGroup).getAllByRole("radio")).toHaveLength(14);
    expect(within(colorGroup).getAllByRole("radio")).toHaveLength(10);

    await user.click(within(shapeGroup).getByRole("radio", { name: "Sprout" }));
    expect(changes.at(-1)).toEqual({ face_shape: "sprout", face_color: "cobalt", faceStyle: "mochi" });
    await user.click(within(colorGroup).getByRole("radio", { name: "Terracotta" }));
    expect(changes.at(-1)).toEqual({ face_shape: "block", face_color: "terracotta", faceStyle: "mochi" });

    const shadesBtn = screen.getByRole("button", { name: "Shades (Wayfarer sunglasses) for Builder" });
    expect(shadesBtn).toHaveTextContent("Shades");
    await user.click(shadesBtn);
    expect(shadesBtn).toHaveAttribute("aria-pressed", "true");
    expect(container.querySelector('.bf-avatar-preview-stage [data-eye-style="shades"]')).not.toBeNull();

    // User-facing avatar picker hides raw developer contrast telemetry (e.g., "5.17:1 AA").
    const previewSub = container.querySelector(".bf-avatar-preview-sub");
    expect(previewSub).toHaveTextContent("Block · Cobalt");
    expect(previewSub?.textContent ?? "").not.toMatch(/AA|:1/);
    for (const dot of within(colorGroup).getAllByRole("radio")) {
      expect(dot.getAttribute("title") ?? "").not.toMatch(/AA|:1|#/);
    }
  });

  it("persists per-bot face_shape + face_color from CrewSettingsPage through wire round-trip and local sanitizer", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    await user.click(screen.getByRole("button", { name: /Change face style for Builder/ }));
    const dialog = screen.getByRole("dialog", { name: "Face style for Builder" });
    await user.click(within(dialog).getByRole("radio", { name: "Sprout" }));
    await user.click(within(dialog).getByRole("radio", { name: "Terracotta" }));

    await waitFor(() => {
      expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "build")?.savedFace).toEqual({
        face_shape: "sprout",
        face_color: "terracotta",
      });
    });

    expect(toWireBot(useCrewProfiles.getState().global.roles.find((r) => r.id === "build")!)).toMatchObject({
      face_shape: "sprout", face_color: "terracotta", face_style: "mochi",
    });

    const proj = buildDefaultProjectProfile("p-1", DEFAULT_CREW_GLOBAL, "ready");
    proj.useGlobalDefaults = false;
    proj.roles = proj.roles.map((r) => (r.id === "build" ? { ...r, savedFace: { face_shape: "clover", face_color: "ochre" } } : r));
    const decoded = fromWireProjectProfile(toWireProjectProfile(proj, DEFAULT_CREW_GLOBAL), DEFAULT_CREW_GLOBAL);
    expect(decoded.useGlobalDefaults).toBe(false);
    expect(decoded.roles.find((r) => r.id === "build")?.savedFace).toEqual({ face_shape: "clover", face_color: "ochre" });

    const sanitized = sanitizeGlobal(
      { roles: [{ id: "build", role: "build", name: "Builder", provider: "Codex", model: "default", savedFace: { face_shape: "sprout", face_color: "terracotta" } }] },
      DEFAULT_CREW_GLOBAL,
      () => DEFAULT_CREW_MODEL,
    );
    expect(sanitized.roles[0]?.savedFace).toEqual({ face_shape: "sprout", face_color: "terracotta" });

    await user.click(screen.getByRole("button", { name: "+ Add custom role" }));
    await user.click(screen.getByRole("button", { name: "Customize avatar for new role" }));
    const newDialog = screen.getByRole("dialog", { name: "Face style for New role" });
    await user.click(within(newDialog).getByRole("radio", { name: "Star" }));
    await user.click(within(newDialog).getByRole("radio", { name: "Indigo" }));
    await user.click(screen.getByRole("button", { name: "Add role" }));
    expect(useCrewProfiles.getState().global.roles.at(-1)?.savedFace).toEqual({ face_shape: "star", face_color: "indigo" });
  });

  it("propagates configured face_shape and face_color to Dispatch Cards, @Bot mentions, LiveBotActivityLine, and Composer", () => {
    useCrewProfiles.getState().updateGlobalRole("build", { savedFace: { face_shape: "sprout", face_color: "terracotta" } });
    useCrewProfiles.getState().updateGlobalRole("chief", { savedFace: { face_shape: "clover", face_color: "teal" } });

    const { container: dispatch } = render(
      <BotResultRow item={{ kind: "bot_result", key: "res-1", seq: 1, ts: "2026-12-24T00:00:00Z", runId: null, botId: "build", botName: "Builder", role: "builder", taskId: "task-1", status: "Done", summary: "Done with @Builder", error: null, fallbackMessageId: null, worktree: null, workerThreadId: null }} />,
    );
    expect(dispatch.querySelector('article[data-studio-dispatch="true"]')?.getAttribute("style")).toContain("--studio-role-accent: #C2410C");
    expect(dispatch.querySelector(".crew-rwho .bf-root")).toHaveAttribute("data-shape", "sprout");
    expect(dispatch.querySelector(".crew-rwho .bf-root")).toHaveAttribute("data-palette-color", "terracotta");

    const { container: mention } = render(<BotMentionText text="Handing off to @Builder" />);
    expect(mention.querySelector(".studio-bot-mention .bf-root")).toHaveAttribute("data-shape", "sprout");
    expect(mention.querySelector(".studio-bot-mention")?.getAttribute("style")).toContain("--studio-mention-accent: #C2410C");

    const liveBot: DelegatedBotSummary = {
      thread_id: "t-live", bot_id: "build", bot_name: "Builder", role: "builder", face_shape: "sprout", face_color: "terracotta",
      face_style: "mochi", state: "executing", status_label: "Building", queue_depth: 0,
      active_tool_calls: [{ id: "tc-1", kind: "edit", label: "Edit palette.ts", running: true }],
    };
    const { container: live } = render(<LiveBotActivityLine bots={[liveBot]} />);
    expect(live.querySelector(".studio-live-line")?.getAttribute("style")).toContain("--studio-live-dot-color: #C2410C");
    expect(live.querySelector(".studio-live-face .bf-root")).toHaveAttribute("data-shape", "sprout");

    const { container: nonCrewComposer } = render(
      <ComposerActionContributions props={{ threadId: "t-1", projectId: "p-1", busy: false, serviceDown: false, snapshotButton: null, crewModeToggle: null, crewActions: null }} />,
    );
    expect(nonCrewComposer.querySelector(".composer-plus-chief")).toBeNull();

    const { container: composer } = render(
      <ComposerActionContributions props={{ threadId: "t-1", projectId: "p-1", busy: false, serviceDown: false, snapshotButton: null, crewModeToggle: <button type="button">Team</button>, crewActions: null }} />,
    );
    expect(composer.querySelector(".composer-plus-chief")?.getAttribute("style")).toContain("--composer-bot-accent: #0F766E");
    expect(composer.querySelector(".composer-chief .bf-root")).toHaveAttribute("data-shape", "clover");
  });

  it("preserves saved legacy faceStyle (baby_boss / pixel) when wire bot.face_style is omitted and applies consistent precedence", () => {
    useCrewProfiles.getState().updateGlobalRole("build", {
      faceStyle: "baby_boss",
      savedFace: { face_shape: "sprout", face_color: "terracotta" },
    });
    const omittedStyleBot: DelegatedBotSummary = {
      thread_id: "t-omit", bot_id: "build", bot_name: "Builder", role: "builder",
      face_shape: "clover", face_color: "indigo", face_style: undefined,
      state: "executing", status_label: "Building", queue_depth: 0,
    };

    const { container: del } = render(<ThreadDelegationCard bots={[omittedStyleBot]} onSelectBot={() => undefined} />);
    expect(del.querySelector('.bf-root[data-role="builder"]')).toHaveAttribute("data-face-style", "baby_boss");

    const { container: live } = render(<LiveBotActivityLine bots={[omittedStyleBot]} />);
    expect(live.querySelector('.studio-live-face .bf-root')).toHaveAttribute("data-face-style", "baby_boss");

    // Consistent precedence: explicit wire override wins across all 3 fields; omitted falls back to saved entry.
    const { global } = useCrewProfiles.getState();
    expect(resolveConfiguredBotAvatar(global, undefined, "builder", "build", {
      face_shape: "clover", face_color: "indigo", face_style: "pixel",
    })).toMatchObject({ faceStyle: "pixel", shape: "clover", color: "indigo", silhouetteShape: undefined });

    expect(resolveConfiguredBotAvatar(global, undefined, "builder", "build", {
      face_style: undefined,
    })).toMatchObject({ faceStyle: "baby_boss", shape: "sprout", color: "terracotta", silhouetteShape: undefined });
  });
});
