import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { PREFS_KEY } from "../../../product/state/ui/defaults";
import { savedPrefs } from "../../../product/state/ui/savedPrefs";
import { crewPreviewRoute } from "../previews";
import { flowApi } from "../flow/live/api";
import BotFacesPreview from "./preview/preview";
import {
  BOT_FACE_STYLE_IDS,
  BotFace,
  BotStatusPill,
  DEFAULT_BOT_FACE_STYLE,
  DEFAULT_BOT_STATUS_LABEL,
  ROLE_META,
  readCrewFlowCrewsSafe,
  useBotSessionFocus,
  type BotFaceStyle,
  type BotRole,
  type BotSize,
  type BotState,
} from "./index";

const ROLES: readonly Exclude<BotRole, "custom">[] = [
  "chief_of_staff",
  "builder",
  "designer",
  "reviewer",
  "qa",
  "researcher",
];
const STATES: readonly BotState[] = ["idle", "thinking", "working", "compacting", "waiting", "failed"];
const SIZES: readonly BotSize[] = [16, 24, 28, 32, 40, 48, 56, 64];

const cssText = readFileSync(join(process.cwd(), "src/features/crew/bot-faces/botFaces.css"), "utf8");
const reactionsCssText = readFileSync(join(process.cwd(), "src/features/crew/bot-faces/botFacesReactions.css"), "utf8");
const babyCssText = readFileSync(join(process.cwd(), "src/features/crew/bot-faces/styles/babyFounder.css"), "utf8");

beforeEach(() => {
  localStorage.clear();
  window.location.hash = "";
  useUi.setState({ botAnimations: true, botAnimMode: "subtle", botFaceStyle: "mochi" });
  useBotSessionFocus.getState().clear();
  useConnection.setState({ crewPreview: false });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("BotFace", () => {
  it.each(ROLES)("renders %s role with expressive open eyes by default (no opaque shades)", (role) => {
    const { container } = render(<BotFace role={role} label={ROLE_META[role].label} />);
    const root = screen.getByRole("img", { name: ROLE_META[role].label });
    expect(root).toHaveAttribute("data-role", role);
    expect(root).toHaveAttribute("data-face-style", DEFAULT_BOT_FACE_STYLE);
    expect(root).toHaveAttribute("data-state", "idle");
    expect(root).toHaveAttribute("data-size", "40");
    expect(root).toHaveAttribute("data-halo", "true");
    expect(root).toHaveAttribute("data-animated", "true");
    expect(root).toHaveAttribute("data-anim-mode", "subtle");
    const svg = container.querySelector("svg");
    expect(svg).toHaveAttribute("viewBox", "0 0 64 64");
    expect(svg).toHaveAttribute("width", "40");
    expect(svg).toHaveAttribute("height", "40");
    expect(container.querySelector(".bf-halo")).not.toBeNull();
    expect(container.querySelector('.bf-eyes[data-eye-style="open"]')).not.toBeNull();
    expect(container.querySelector(".bb-shades")).toBeNull();
  });

  it.each(BOT_FACE_STYLE_IDS)("renders Baby-Founder style %s cleanly", (style: BotFaceStyle) => {
    const { container } = render(<BotFace role="chief_of_staff" faceStyle={style} label={`Style ${style}`} />);
    const root = screen.getByRole("img", { name: `Style ${style}` });
    expect(root).toHaveAttribute("data-face-style", style);
    expect(container.querySelector(".bb-head")).not.toBeNull();
    if (style === "baby_boss") {
      expect(container.querySelector('.bf-eyes.bb-shades[data-eye-style="shades"]')).not.toBeNull();
    } else {
      expect(container.querySelector('.bf-eyes[data-eye-style="open"]')).not.toBeNull();
      expect(container.querySelector(".bb-shades")).toBeNull();
    }
    if (style === "pixel") {
      expect(container.querySelector(".bb-head")).toHaveAttribute("shape-rendering", "crispEdges");
    }
    if (style === "peek_a_boo") {
      expect(container.querySelector('[data-low-shades="true"]')).not.toBeNull();
      expect(container.querySelectorAll(".bb-eye")).toHaveLength(2);
    }
    if (style === "mochi") {
      expect(container.querySelector(".bb-sprout")).toHaveAttribute("stroke", "var(--bb-mochi-stroke)");
    }
  });

  it("follows useUi.botFaceStyle default and honors explicit faceStyle overrides", () => {
    useUi.setState({ botFaceStyle: "baby_boss" });
    const { container, rerender } = render(<BotFace role="builder" />);
    const root = container.querySelector(".bf-root");
    expect(root).toHaveAttribute("data-face-style", "baby_boss");

    rerender(<BotFace role="builder" faceStyle="ahoge" />);
    expect(root).toHaveAttribute("data-face-style", "ahoge");

    act(() => {
      useUi.setState({ botFaceStyle: "doodle" });
    });
    rerender(<BotFace role="builder" />);
    expect(root).toHaveAttribute("data-face-style", "doodle");
  });

  it("hides decorative BotFace from assistive tech when no label is given", () => {
    const { container } = render(<BotFace role="builder" />);
    const root = container.querySelector(".bf-root");
    expect(root).toHaveAttribute("aria-hidden", "true");
    expect(root).not.toHaveAttribute("role");
  });

  it("reflects role glints (reviewer blue, qa emerald) and custom color glint without tinting face skin", () => {
    const { container, rerender } = render(<BotFace role="reviewer" label="Reviewer" />);
    const reviewerGlint = container.querySelector(".bb-glint");
    expect(reviewerGlint?.getAttribute("fill")).toBe("#93c5fd");

    rerender(<BotFace role="qa" label="QA" />);
    const qaGlint = container.querySelector(".bb-glint");
    expect(qaGlint?.getAttribute("fill")).toBe("#4ade80");

    rerender(<BotFace role="custom" color="#e11d48" label="Custom" />);
    const customGlint = container.querySelector(".bb-glint");
    expect(customGlint?.getAttribute("fill")).toBe("#e11d48");
    const headPath = container.querySelector(".bb-head > path");
    expect(headPath?.getAttribute("fill")).not.toBe("#e11d48");
  });

  it.each(SIZES)("renders size %i and defaults halo to size >= 24", (size) => {
    const { container, rerender } = render(<BotFace role="qa" size={size} />);
    const root = container.querySelector(".bf-root");
    expect(root).toHaveAttribute("data-size", String(size));
    expect(root).toHaveAttribute("data-halo", size >= 24 ? "true" : "false");
    const svg = container.querySelector("svg");
    expect(svg).toHaveAttribute("width", String(size));
    expect(svg).toHaveAttribute("height", String(size));
    if (size === 16) {
      expect(container.querySelector(".bf-halo")).toBeNull();
    } else {
      expect(container.querySelector(".bf-halo")).not.toBeNull();
    }

    rerender(<BotFace role="qa" size={size} halo={size === 16} />);
    expect(root).toHaveAttribute("data-halo", size === 16 ? "true" : "false");
  });

  it.each(STATES)("renders state %s cleanly with expressive eyes and no X X dead eyes", (state) => {
    const { container } = render(<BotFace role="chief_of_staff" state={state} />);
    expect(container.querySelector(".bf-root")).toHaveAttribute("data-state", state);
    const eyes = container.querySelector('.bf-eyes[data-eye-style="open"]');
    expect(eyes).not.toBeNull();
    expect(container.querySelectorAll('[data-lens-mark="error"]')).toHaveLength(0);
    expect(container.querySelector('[data-shades-failed="true"]')).toBeNull();
    if (state === "failed") {
      expect(eyes).toHaveAttribute("data-eye-expression", "concerned");
      expect(container.querySelector('[data-failed-dot="true"]')).not.toBeNull();
    } else {
      expect(eyes!.querySelectorAll(".bb-glint")).toHaveLength(2);
    }
  });

  it("renders happy ^ ^ smiling eye arches and .bf-smile on verified/success reaction in idle", () => {
    const { container } = render(
      <BotFace role="builder" state="idle" reaction={{ id: "done-1", kind: "success" }} />,
    );
    const root = container.querySelector(".bf-root");
    expect(root).toHaveAttribute("data-reaction", "verified");
    expect(container.querySelector(".bf-smile")).toBeInTheDocument();
    const happyGroup = container.querySelector('.bb-eyes-happy[data-eye-mark="happy"]');
    expect(happyGroup).not.toBeNull();
    expect(happyGroup!.querySelectorAll("path")).toHaveLength(2);
  });

  it("keeps same-role identities distinct and only carries a live tool into working motion", () => {
    const { container, rerender } = render(<BotFace role="builder" state="working" phaseSeed="a" activity="edit" />);
    const face = container.querySelector(".bf-root");
    const eyes = () => container.querySelector(".bf-eyes")?.innerHTML;
    const first = eyes();
    expect(face).toHaveAttribute("data-activity", "edit");
    rerender(<BotFace role="builder" state="working" phaseSeed="b" activity="read" />);
    expect(eyes()).not.toEqual(first);
    rerender(<BotFace role="builder" state="working" phaseSeed="a" activity="run" />);
    expect(eyes()).toEqual(first);
    rerender(<BotFace role="builder" state="waiting" phaseSeed="a" activity="edit" />);
    expect(face).not.toHaveAttribute("data-activity");
  });

  it("pauses live motion in a background window and resumes without a new reaction", () => {
    const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    try {
      const { container } = render(<BotFace role="builder" state="working" animated />);
      const face = container.querySelector(".bf-root");
      expect(face).toHaveAttribute("data-background");
      visibility.mockReturnValue("visible");
      document.dispatchEvent(new Event("visibilitychange"));
      expect(face).not.toHaveAttribute("data-background");
      expect(face).not.toHaveAttribute("data-reaction");
    } finally {
      visibility.mockRestore();
    }
  });

  it("does not react to hydration, repeats, or interruption, and still reacts on 24px compact faces", () => {
    const { container, rerender } = render(<BotFace role="builder" state="waiting" />);
    const face = container.querySelector(".bf-root");
    expect(face).not.toHaveAttribute("data-reaction");
    const success = { id: "fresh-task", kind: "success" } as const;
    rerender(<BotFace role="builder" state="idle" reaction={success} />);
    expect(face).toHaveAttribute("data-reaction", "verified");
    expect(container.querySelector(".bf-smile")).toBeInTheDocument();
    rerender(<BotFace role="builder" state="failed" reaction={success} />);
    expect(face).not.toHaveAttribute("data-reaction");
    expect(container.querySelector(".bf-smile")).toBeNull();
    rerender(<BotFace role="builder" state="idle" reaction={success} />);
    expect(face).not.toHaveAttribute("data-reaction");
    rerender(<BotFace role="builder" state="waiting" size={24} reaction={{ id: "another", kind: "look-up" }} />);
    expect(face).toHaveAttribute("data-compact", "true");
    expect(face).toHaveAttribute("data-reaction", "waiting");
  });

  it("renders the custom role without role metadata and honours its face style", () => {
    const { container, rerender } = render(<BotFace role="custom" label="Default custom" />);
    const root = screen.getByRole("img", { name: "Default custom" });
    expect(root).toHaveAttribute("data-role", "custom");
    expect(root).toHaveAttribute("data-state", "idle");
    expect(root).toHaveAttribute("data-face-style", "mochi");
    expect(root).toHaveAttribute("data-halo", "true");
    rerender(<BotFace role="custom" faceStyle="pixel" label="Pixel custom" />);
    expect(root).toHaveAttribute("data-face-style", "pixel");
    expect(container.querySelectorAll(".bb-head")).toHaveLength(1);
  });

  it("shows the attentive waiting mouth instead of the resting mouth", () => {
    // W7's wider eyes are superseded by the Baby-Founder faces; waiting now reads through the
    // attentive "o" mouth, while idle keeps the role's resting mouth.
    const { container, rerender } = render(<BotFace role="builder" state="idle" />);
    expect(container.querySelectorAll('ellipse[fill="var(--bb-mouth)"]')).toHaveLength(0);
    rerender(<BotFace role="builder" state="waiting" />);
    expect(container.querySelectorAll('ellipse[fill="var(--bb-mouth)"]')).toHaveLength(1);
    expect(container.querySelectorAll('ellipse[fill="var(--bb-tongue-soft)"]')).toHaveLength(1);
  });

  it("uses the static alternative under reduced motion with no animation", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    try {
      const { container } = render(<BotFace role="reviewer" state="waiting" reaction={{ id: "request", kind: "look-up" }} />);
      const face = container.querySelector(".bf-root");
      expect(face).not.toHaveAttribute("data-reaction");
      // Legacy look-up is canonical waiting; the static alternative keeps the event visible without motion.
      expect(face).toHaveAttribute("data-reaction-static", "waiting");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("keeps compact faces (size <= 24) animated with data-compact and respects animated=false", () => {
    useUi.setState({ botAnimations: true, botAnimMode: "expressive" });
    for (const size of [16, 20, 24] as const) {
      const { container, unmount } = render(<BotFace role="builder" state="working" size={size as BotSize} />);
      const face = container.querySelector(".bf-root");
      expect(face).toHaveAttribute("data-compact", "true");
      expect(face).toHaveAttribute("data-animated", "true");
      expect(face).toHaveAttribute("data-anim-mode", "expressive");
      unmount();
    }
    const { container: still } = render(<BotFace role="builder" state="working" size={16} animated={false} />);
    expect(still.querySelector(".bf-root")).toHaveAttribute("data-animated", "false");
    expect(still.querySelector(".bf-root")).toHaveAttribute("data-anim-mode", "off");

    const { container } = render(<BotFace role="builder" state="working" size={28} animated />);
    const full = container.querySelector(".bf-root");
    expect(full).not.toHaveAttribute("data-compact");
    expect(full).toHaveAttribute("data-animated", "true");
  });

  it("switches subtle, expressive and off motion and gives each seed its own phase", () => {
    const { container, rerender } = render(
      <BotFace role="builder" state="working" phaseSeed="alpha" />,
    );
    const root = container.querySelector(".bf-root");
    expect(root).toHaveAttribute("data-anim-mode", "subtle");
    const firstStyle = root?.getAttribute("style");

    act(() => {
      useUi.setState({ botAnimMode: "expressive" });
    });
    rerender(<BotFace role="builder" state="working" phaseSeed="alpha" />);
    expect(root).toHaveAttribute("data-anim-mode", "expressive");

    rerender(<BotFace role="builder" state="working" phaseSeed="alpha" animMode="subtle" />);
    expect(root).toHaveAttribute("data-anim-mode", "subtle");

    rerender(<BotFace role="builder" state="working" animated={false} />);
    expect(root).toHaveAttribute("data-anim-mode", "off");
    expect(root).toHaveAttribute("data-animated", "false");

    rerender(<BotFace role="builder" state="working" phaseSeed="beta" />);
    expect(root).toHaveAttribute("data-anim-mode", "expressive");
    expect(root?.getAttribute("style")).not.toBe(firstStyle);
  });

  it("follows useUi.botAnimations and honors explicit animated overrides", () => {
    useUi.setState({ botAnimations: false });
    const { container, rerender } = render(<BotFace role="researcher" state="working" />);
    expect(container.querySelector(".bf-root")).toHaveAttribute("data-animated", "false");

    rerender(<BotFace role="researcher" state="working" animated />);
    expect(container.querySelector(".bf-root")).toHaveAttribute("data-animated", "true");

    act(() => {
      useUi.setState({ botAnimations: true });
    });
    rerender(<BotFace role="researcher" state="working" animated={false} />);
    expect(container.querySelector(".bf-root")).toHaveAttribute("data-animated", "false");
  });

  it("respects Settings -> Crew global botAnimations off toggle on BotFace and BotStatusPill", async () => {
    const { DEFAULT_CREW_GLOBAL, useCrewProfiles } = await import("../home/crewProfileStore");
    useUi.setState({ botAnimations: true });
    useCrewProfiles.setState({ global: structuredClone(DEFAULT_CREW_GLOBAL) });
    act(() => {
      useCrewProfiles.getState().setGlobal({ botAnimations: "off" });
    });
    const { container } = render(
      <>
        <BotFace role="builder" state="working" />
        <BotStatusPill state="working" />
      </>,
    );
    expect(container.querySelector(".bf-root")).toHaveAttribute("data-animated", "false");
    expect(container.querySelector(".bf-pill")).toHaveAttribute("data-animated", "false");
    act(() => {
      useCrewProfiles.getState().setGlobal({ botAnimations: "subtle" });
    });
  });
});

describe("BotStatusPill", () => {
  it.each(STATES)("renders default label and indicator for %s", (state) => {
    const { container } = render(<BotStatusPill state={state} role="builder" />);
    const pill = container.querySelector(".bf-pill");
    expect(pill).toHaveAttribute("data-state", state);
    expect(pill).toHaveAttribute("data-role", "builder");
    expect(pill).toHaveAttribute("data-compact", "false");
    expect(pill).toHaveAttribute("data-muted", "false");
    expect(pill?.textContent).toBe(DEFAULT_BOT_STATUS_LABEL[state]);

    if (state === "compacting") {
      expect(container.querySelector(".bf-pill-spin")).not.toBeNull();
      expect(container.querySelector(".bf-pill-dot")).toBeNull();
    } else {
      expect(container.querySelector(".bf-pill-dot")).not.toBeNull();
      expect(container.querySelector(".bf-pill-spin")).toBeNull();
    }
  });

  it("supports compact, muted, custom label, and animated overrides", () => {
    useUi.setState({ botAnimations: false });
    const { container, rerender } = render(
      <BotStatusPill state="working" role="designer" label="Styling" compact muted />,
    );
    const pill = container.querySelector(".bf-pill");
    expect(pill).toHaveAttribute("data-compact", "true");
    expect(pill).toHaveAttribute("data-muted", "true");
    expect(pill).toHaveAttribute("data-animated", "false");
    expect(pill).toHaveAttribute("data-anim-mode", "off");
    expect(pill?.textContent).toBe("Styling");

    act(() => {
      useUi.setState({ botAnimations: true });
    });
    rerender(<BotStatusPill state="compacting" animated={false} />);
    expect(container.querySelector(".bf-pill")).toHaveAttribute("data-animated", "false");
    expect(container.querySelector(".bf-pill")).toHaveAttribute("data-anim-mode", "off");

    rerender(<BotStatusPill state="compacting" animMode="expressive" />);
    expect(container.querySelector(".bf-pill")).toHaveAttribute("data-anim-mode", "expressive");
  });
});

describe("botFaces.css animation and token rules", () => {
  it("defines only GPU-composited transform and opacity inside @keyframes", () => {
    const keyframeBlocks = [...cssText.matchAll(/@keyframes\s+([a-z0-9-]+)\s*\{([\s\S]*?\})\s*\}/gi)];
    const expected = [
      "type", "look", "halo-think", "bob", "halo-work", "dot-pulse", "compact", "spin",
      "scan", "tilt", "sheen", "crown", "visor", "accent", "eye-focus", "halo-compact",
      "halo-wait", "think-dot",
    ];
    expect(keyframeBlocks.map((match) => match[1]).sort()).toEqual(expected.map((name) => `bf-${name}`).sort());
    for (const [, name, body = ""] of keyframeBlocks) {
      const properties = [...body.matchAll(/([a-z-]+)\s*:/gi)].map((m) => m[1]!.toLowerCase());
      expect(properties.length, name).toBeGreaterThan(0);
      for (const prop of properties) {
        expect(["transform", "opacity"], `${name} uses ${prop}`).toContain(prop);
      }
    }

    // W7's one-shot reactions live in botFacesReactions.css and are GPU-composited too.
    const reactionBlocks = [...reactionsCssText.matchAll(/@keyframes\s+([a-z0-9-]+)\s*\{([\s\S]*?)\}\s*\}/gi)];
    expect(reactionBlocks.length).toBeGreaterThan(0);
    for (const [, name, body = ""] of reactionBlocks) {
      const properties = [...body.matchAll(/([a-z-]+)\s*:/gi)].map((m) => m[1]!.toLowerCase());
      expect(properties.length, name).toBeGreaterThan(0);
      for (const prop of properties) {
        expect(["transform", "opacity"], `${name} uses ${prop}`).toContain(prop);
      }
    }
  });

  it("halts animations under [data-animated='false'], prefers-reduced-motion: reduce, and keeps failed static", () => {
    const faintToken = ["--color", "faint"].join("-");
    expect(cssText).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*animation:\s*none\s*!important/);
    expect(cssText).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*transition:\s*none\s*!important/);
    expect(cssText).toContain('[data-animated="false"]');
    expect(cssText).toContain('[data-anim-mode="off"]');
    expect(cssText).toContain('[data-anim-mode="expressive"]');
    expect(cssText).toContain(".bf-shell");
    expect(cssText).toContain(".bf-sheen");
    expect(cssText).toContain(".bf-eye-l");
    expect(cssText).not.toMatch(/\[data-state="failed"\][^}]*animation:\s*bf-/);
    expect(cssText).not.toMatch(/#[0-9a-f]{3,8}\b/i);
    expect(cssText).not.toContain(faintToken);
    expect(cssText).not.toContain(".bfp-");
    expect(cssText).not.toContain("--bf-eye");
  });
});

describe("babyFounder.css animation and theme rules", () => {
  it("defines only GPU-composited transform and opacity inside @keyframes", () => {
    const keyframeBlocks = [...babyCssText.matchAll(/@keyframes\s+([a-z0-9-]+)\s*\{([\s\S]*?\})\s*\}/gi)];
    const expected = [
      "bb-eye-blink",
      "bb-eye-glance-right",
      "bb-squish-idle",
      "bb-sprout-wiggle",
      "bb-think-tilt",
      "bb-hop",
      "bb-glint-sweep",
      "bb-wave",
      "bb-celebrate",
      "bb-compact",
    ];
    expect(keyframeBlocks.map((match) => match[1]).sort()).toEqual(expected.sort());
    for (const [, name, body = ""] of keyframeBlocks) {
      const properties = [...body.matchAll(/([a-z-]+)\s*:/gi)].map((m) => m[1]!.toLowerCase());
      expect(properties.length, name).toBeGreaterThan(0);
      for (const prop of properties) {
        expect(["transform", "opacity"], `${name} uses ${prop}`).toContain(prop);
      }
    }
  });

  it("defines Light/Dark/Dim palettes, overflow visible, verified celebration, blink, and halts motion on off/failed/reduced-motion", () => {
    expect(babyCssText).toContain(":root {");
    expect(babyCssText).toContain(':root[data-theme="dark"]');
    expect(babyCssText).toContain(':root[data-theme="dark"][data-preset="dim"]');
    expect(babyCssText).toContain("overflow: visible;");
    expect(babyCssText).toContain('[data-reaction="verified"]');
    expect(babyCssText).not.toContain('[data-reaction="success"]');
    expect(babyCssText).toContain("bb-eye-blink");
    expect(babyCssText).toContain("bb-eye-glance-right");
    expect(babyCssText).toContain('[data-animated="false"]');
    expect(babyCssText).toContain('[data-anim-mode="off"]');
    expect(babyCssText).toContain('[data-anim-mode="expressive"]');
    expect(babyCssText).toContain('[data-state="failed"]');
    expect(babyCssText).toContain('[data-compact="true"]');
    expect(babyCssText).toContain("[data-offscreen]");
    expect(babyCssText).toContain("[data-background]");
    expect(babyCssText).toContain(".main-view[hidden]");
    // Must not kill compact (16px/24px) animations with animation: none !important.
    expect(babyCssText).not.toMatch(/\[data-compact="true"\][^}]*animation:\s*none\s*!important/);
    expect(babyCssText).not.toMatch(/\[data-size="16"\][^}]*animation:\s*none\s*!important/);
    expect(babyCssText).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*animation:\s*none\s*!important/);
    const faintToken = ["--color", "faint"].join("-");
    expect(babyCssText).not.toContain(faintToken);
  });
});

describe("useBotSessionFocus and UI botFaceStyle/botAnimations prefs", () => {
  it("focuses and clears a bot session", () => {
    expect(useBotSessionFocus.getState().focused).toBeNull();
    useBotSessionFocus.getState().focus({
      id: "bot-1",
      role: "builder",
      label: "Builder",
      threadId: "thread-1",
      state: "working",
    });
    expect(useBotSessionFocus.getState().focused?.id).toBe("bot-1");
    useBotSessionFocus.getState().clear();
    expect(useBotSessionFocus.getState().focused).toBeNull();
  });

  it("preserves focused session on same-thread hashchange and clears when navigating away", () => {
    window.location.hash = "#/threads/thread-1";
    useBotSessionFocus.getState().focus({
      id: "bot-1",
      role: "builder",
      label: "Builder",
      threadId: "thread-1",
      state: "working",
    });

    window.dispatchEvent(new HashChangeEvent("hashchange"));
    expect(useBotSessionFocus.getState().focused?.id).toBe("bot-1");

    window.location.hash = "#/threads/thread-2";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    expect(useBotSessionFocus.getState().focused).toBeNull();
  });

  it("persists botAnimations and validates botFaceStyle in savedPrefs and useUi", async () => {
    localStorage.setItem(PREFS_KEY, JSON.stringify({ botFaceStyle: "bogus" }));
    expect(savedPrefs().botFaceStyle).toBe("mochi");

    useUi.getState().setPrefs({ botAnimations: false, botFaceStyle: "peek_a_boo" });
    const stored = JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}") as {
      botAnimations?: unknown;
      botFaceStyle?: unknown;
    };
    expect(stored.botAnimations).toBe(false);
    expect(stored.botFaceStyle).toBe("peek_a_boo");

    vi.resetModules();
    const freshUi = (await import("../../../product/state/ui")).useUi;
    expect(freshUi.getState().botAnimations).toBe(false);
    expect(freshUi.getState().botFaceStyle).toBe("peek_a_boo");
  });
});

describe("readCrewFlowCrewsSafe", () => {
  it("does not request crews when crewPreview is false", async () => {
    const spy = vi.spyOn(flowApi, "crews");
    useConnection.setState({ crewPreview: false });
    await expect(readCrewFlowCrewsSafe()).resolves.toEqual([]);
    expect(spy).not.toHaveBeenCalled();
  });

  it("returns crews when crewPreview is true and catches errors cleanly", async () => {
    const rows = [{ id: "c1", label: "Crew 1", tasks: 2, finished: 1, updated_at: "2026-12-08T00:00:00Z" }];
    const spy = vi.spyOn(flowApi, "crews").mockResolvedValueOnce(rows);
    useConnection.setState({ crewPreview: true });
    await expect(readCrewFlowCrewsSafe()).resolves.toEqual(rows);
    expect(spy).toHaveBeenCalledTimes(1);

    spy.mockRejectedValueOnce(new Error("404"));
    await expect(readCrewFlowCrewsSafe()).resolves.toEqual([]);
  });
});

describe("BotFacesPreview and preview route", () => {
  it("replays the preview’s sample events only on demand", () => {
    const { container } = render(<BotFacesPreview />);
    expect(container.querySelector("[data-reaction]")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Replay reactions" }));
    for (const kind of ["assigned", "reading", "building", "waiting", "handoff", "verified", "failure"]) {
      expect(container.querySelector(`[data-reaction="${kind}"]`)).toBeInTheDocument();
    }
    // Legacy names map onto canonical kinds; they are never drawn as data-reaction values.
    for (const kind of ["look-up", "focus", "success", "send", "receive"]) {
      expect(container.querySelector(`[data-reaction="${kind}"]`)).toBeNull();
    }
    fireEvent.click(screen.getByRole("radio", { name: "Off" }));
    expect(container.querySelector("[data-reaction]")).toBeNull();
  });

  it("resolves dev preview routes for bot-faces and renders the animation controls", () => {
    expect(crewPreviewRoute("#/preview/crew/bot-faces")).toBe("bot-faces");
    expect(crewPreviewRoute("#/preview/crew/crew-bot-faces")).toBe("crew-bot-faces");

    const { container } = render(<BotFacesPreview />);
    expect(container.querySelector("#crew-bot-faces")).not.toBeNull();
    expect(screen.getByRole("radiogroup", { name: "Bot face animations" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Subtle" })).toBeChecked();

    fireEvent.click(screen.getByRole("radio", { name: "Off" }));
    expect(useUi.getState().botAnimations).toBe(false);
    expect(screen.getByRole("radio", { name: "Off" })).toBeChecked();

    fireEvent.click(screen.getByRole("radio", { name: "Expressive" }));
    expect(useUi.getState().botAnimations).toBe(true);
    expect(useUi.getState().botAnimMode).toBe("expressive");
    expect(screen.getByRole("radio", { name: "Expressive" })).toBeChecked();
  });
});
