import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { PREFS_KEY } from "../../../product/state/ui/defaults";
import { crewPreviewRoute } from "../previews";
import { flowApi } from "../flow/live/api";
import BotFacesPreview from "./preview";
import {
  BotFace,
  BotStatusPill,
  DEFAULT_BOT_STATUS_LABEL,
  ROLE_META,
  readCrewFlowCrewsSafe,
  useBotSessionFocus,
  type BotRole,
  type BotShape,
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
const SHAPES: readonly BotShape[] = ["diamond", "block", "squircle", "shield", "hex", "cloud"];

const cssText = readFileSync(join(process.cwd(), "src/features/crew/bot-faces/botFaces.css"), "utf8");

type FakeIntersectionState = { callback: IntersectionObserverCallback; targets: Set<Element> };
const fakeObservers: FakeIntersectionState[] = [];
class FakeIntersectionObserver implements IntersectionObserver {
  readonly root = null;
  readonly rootMargin = "0px";
  readonly scrollMargin = "0px";
  readonly thresholds = [0];
  private readonly state: FakeIntersectionState;
  constructor(callback: IntersectionObserverCallback) {
    this.state = { callback, targets: new Set() };
    fakeObservers.push(this.state);
  }
  observe(node: Element) { this.state.targets.add(node); }
  unobserve(node: Element) { this.state.targets.delete(node); }
  disconnect() { this.state.targets.clear(); }
  takeRecords(): IntersectionObserverEntry[] { return []; }
}
function setFaceIntersecting(node: Element, isIntersecting: boolean) {
  for (const state of fakeObservers) {
    if (!state.targets.has(node)) continue;
    state.callback(
      [{ target: node, isIntersecting, intersectionRatio: isIntersecting ? 1 : 0 } as IntersectionObserverEntry],
      {} as IntersectionObserver,
    );
  }
}

beforeEach(() => {
  localStorage.clear();
  window.location.hash = "";
  vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);
  useUi.setState({ botAnimations: true, botAnimMode: "subtle" });
  useBotSessionFocus.getState().clear();
  useConnection.setState({ crewPreview: false });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("BotFace", () => {
  it.each(ROLES)("renders %s role with its SVG geometry and role metadata", (role) => {
    const { container } = render(<BotFace role={role} label={ROLE_META[role].label} />);
    const root = screen.getByRole("img", { name: ROLE_META[role].label });
    expect(root).toHaveAttribute("data-role", role);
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
    expect(container.querySelector(".bf-eyes")).not.toBeNull();
  });

  it("hides decorative BotFace from assistive tech when no label is given", () => {
    const { container } = render(<BotFace role="builder" />);
    const root = container.querySelector(".bf-root");
    expect(root).toHaveAttribute("aria-hidden", "true");
    expect(root).not.toHaveAttribute("role");
  });

  it("renders custom role with primary head, onAccent eyes, and honors shape and color overrides", () => {
    const { container, rerender } = render(<BotFace role="custom" label="Default custom" />);
    const root = screen.getByRole("img", { name: "Default custom" });
    expect(root).toHaveAttribute("data-role", "custom");
    const defaultPath = container.querySelector("svg path");
    expect(defaultPath?.getAttribute("fill")).toBe("var(--color-primary)");
    const defaultEyes = [...container.querySelectorAll(".bf-eyes rect")];
    expect(defaultEyes).toHaveLength(2);
    for (const eye of defaultEyes) {
      expect(eye.getAttribute("fill")).toBe("var(--color-onAccent)");
    }

    for (const shape of SHAPES) {
      rerender(<BotFace role="custom" shape={shape} color="#e11d48" label={`Custom ${shape}`} />);
      const coloredPaths = [...container.querySelectorAll("svg path, svg circle")].filter(
        (el) => el.getAttribute("fill") === "#e11d48",
      );
      expect(coloredPaths.length).toBeGreaterThan(0);
      const coloredEyes = [...container.querySelectorAll(".bf-eyes rect")];
      expect(coloredEyes).toHaveLength(2);
      for (const eye of coloredEyes) {
        expect(eye.getAttribute("fill")).toBe("var(--bot-eye-light)");
      }
    }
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

  it.each(STATES)("renders state %s cleanly", (state) => {
    const { container } = render(<BotFace role="chief_of_staff" state={state} />);
    const root = container.querySelector(".bf-root");
    expect(root).toHaveAttribute("data-state", state);
    const eyes = container.querySelector(".bf-eyes");
    expect(eyes).not.toBeNull();

    if (state === "failed") {
      expect(eyes!.querySelectorAll("path")).toHaveLength(2);
      expect(eyes!.querySelectorAll("rect")).toHaveLength(0);
    } else {
      expect(eyes!.querySelectorAll("rect")).toHaveLength(2);
      expect(eyes!.querySelectorAll("path")).toHaveLength(0);
    }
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

  it("does not react to hydration, repeats, interruption, or a tiny icon", () => {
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
    expect(face).not.toHaveAttribute("data-reaction");
    expect(face).not.toHaveAttribute("data-reaction-static");
  });

  it("uses the static alternative and no animation under reduced motion", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    try {
      const { container } = render(<BotFace role="reviewer" state="waiting" reaction={{ id: "request", kind: "look-up" }} />);
      const face = container.querySelector(".bf-root");
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).toHaveAttribute("data-reaction-static", "waiting");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("renders wider eyes in waiting state compared to idle", () => {
    const { container, rerender } = render(<BotFace role="builder" state="idle" />);
    const idleWidth = Number(container.querySelector(".bf-eyes rect")?.getAttribute("width"));

    rerender(<BotFace role="builder" state="waiting" />);
    const waitWidth = Number(container.querySelector(".bf-eyes rect")?.getAttribute("width"));
    expect(waitWidth).toBeGreaterThan(idleWidth);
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

describe("Playful bot reactions", () => {
  const canonical = [
    ["assigned", "working", undefined, 320],
    ["reading", "working", undefined, 600],
    ["building", "working", undefined, 480],
    ["waiting", "waiting", undefined, 350],
    ["handoff", "idle", "sender", 420],
    ["handoff", "idle", "recipient", 420],
    ["verified", "idle", undefined, 450],
    ["failure", "failed", undefined, 180],
  ] as const;

  it.each(canonical)("plays %s once for its design duration", (kind, state, side, duration) => {
    vi.useFakeTimers();
    try {
      const id = `canonical-${kind}-${side ?? "single"}`;
      const { container } = render(
        <BotFace role="builder" state={state as BotState} reaction={{ id, kind, side: side ?? undefined }} />,
      );
      const face = container.querySelector(".bf-root")!;
      expect(face).toHaveAttribute("data-reaction", kind);
      if (side) expect(face).toHaveAttribute("data-reaction-side", side);
      if (kind === "handoff") expect(face).toHaveAttribute("data-reaction-direction", "right");
      act(() => vi.advanceTimersByTime(duration - 1));
      expect(face).toHaveAttribute("data-reaction", kind);
      act(() => vi.advanceTimersByTime(1));
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).not.toHaveAttribute("data-reaction-side");
      expect(face).not.toHaveAttribute("data-reaction-direction");
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    ["look-up", "waiting", "waiting", undefined],
    ["focus", "working", "building", undefined],
    ["success", "idle", "verified", undefined],
    ["send", "idle", "handoff", "sender"],
    ["receive", "idle", "handoff", "recipient"],
  ] as const)("maps legacy %s onto the canonical %s reaction", (legacy, state, expected, side) => {
    const { container } = render(
      <BotFace role="researcher" state={state as BotState} reaction={{ id: `legacy-${legacy}`, kind: legacy }} />,
    );
    const face = container.querySelector(".bf-root")!;
    expect(face).toHaveAttribute("data-reaction", expected);
    if (side) expect(face).toHaveAttribute("data-reaction-side", side);
    if (expected === "verified") expect(container.querySelector(".bf-smile")).toBeInTheDocument();
  });

  it("shows a static alternative and no animation under reduced motion or Off", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    for (const kind of ["assigned", "reading", "building", "waiting", "handoff", "verified", "failure"] as const) {
      const state = kind === "waiting" ? "waiting" : kind === "verified" ? "idle" : kind === "failure" ? "failed" : "working";
      const view = render(<BotFace role="builder" state={state} reaction={{ id: `reduced-${kind}`, kind }} />);
      const face = view.container.querySelector(".bf-root")!;
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).toHaveAttribute("data-reaction-static", kind);
      if (kind === "verified") expect(view.container.querySelector(".bf-smile")).toBeInTheDocument();
      view.unmount();
    }
    vi.unstubAllGlobals();
    vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);
    useUi.setState({ botAnimations: false });
    for (const kind of ["assigned", "reading", "building", "waiting", "handoff", "verified", "failure"] as const) {
      const state = kind === "waiting" ? "waiting" : kind === "verified" ? "idle" : kind === "failure" ? "failed" : "working";
      const view = render(<BotFace role="builder" state={state} reaction={{ id: `off-${kind}`, kind }} />);
      const face = view.container.querySelector(".bf-root")!;
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).toHaveAttribute("data-reaction-static", kind);
      expect(face).toHaveAttribute("data-anim-mode", "off");
      view.unmount();
    }
  });

  it("keeps small icons still with no static pose", () => {
    for (const size of [16, 24] as const) {
      const view = render(<BotFace role="builder" size={size} state="working" reaction={{ id: `small-${size}`, kind: "assigned" }} />);
      const face = view.container.querySelector(".bf-root")!;
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).not.toHaveAttribute("data-reaction-static");
      view.unmount();
    }
  });

  it("keeps expressive amplitude and identity, and falls back to Off static alternatives", () => {
    useUi.setState({ botAnimMode: "expressive" });
    const { container, rerender } = render(
      <BotFace role="designer" state="working" phaseSeed="designer-1" reaction={{ id: "expressive-assigned", kind: "assigned" }} />,
    );
    const face = container.querySelector(".bf-root")!;
    expect(face).toHaveAttribute("data-anim-mode", "expressive");
    expect(face).toHaveAttribute("data-role", "designer");
    expect(face).toHaveAttribute("data-reaction", "assigned");
    expect(container.querySelector("svg")).toHaveAttribute("viewBox", "0 0 64 64");

    rerender(
      <BotFace role="designer" state="working" phaseSeed="designer-1" animated={false} reaction={{ id: "expressive-off", kind: "assigned" }} />,
    );
    expect(face).toHaveAttribute("data-anim-mode", "off");
    expect(face).not.toHaveAttribute("data-reaction");
    expect(face).toHaveAttribute("data-reaction-static", "assigned");
  });

  it("points the handoff glance down in a vertical strip and right by default", () => {
    const down = render(
      <BotFace role="builder" state="working" reaction={{ id: "handoff-down", kind: "handoff", side: "sender", direction: "down" }} />,
    );
    expect(down.container.querySelector(".bf-root")).toHaveAttribute("data-reaction-direction", "down");
    down.unmount();

    const right = render(
      <BotFace role="builder" state="working" reaction={{ id: "handoff-right", kind: "handoff", side: "sender" }} />,
    );
    expect(right.container.querySelector(".bf-root")).toHaveAttribute("data-reaction-direction", "right");
    right.unmount();

    const legacy = render(<BotFace role="builder" state="working" reaction={{ id: "handoff-legacy", kind: "send" }} />);
    expect(legacy.container.querySelector(".bf-root")).toHaveAttribute("data-reaction-direction", "right");
  });

  it("dedupes by event and attempt through remounts, reconnect and replay", () => {
    const reaction = { id: "assign-1", kind: "assigned" as const, attempt: "attempt-1" };
    const first = render(<BotFace role="builder" state="working" reaction={reaction} />);
    expect(first.container.querySelector(".bf-root")).toHaveAttribute("data-reaction", "assigned");
    first.unmount();

    const second = render(<BotFace role="builder" state="working" reaction={reaction} />);
    expect(second.container.querySelector(".bf-root")).not.toHaveAttribute("data-reaction");
    second.rerender(<BotFace role="builder" state="working" reaction={{ ...reaction }} />);
    expect(second.container.querySelector(".bf-root")).not.toHaveAttribute("data-reaction");

    second.rerender(<BotFace role="builder" state="working" reaction={{ ...reaction, attempt: "attempt-2" }} />);
    expect(second.container.querySelector(".bf-root")).toHaveAttribute("data-reaction", "assigned");
  });

  it("does not restart reading per tool event, but plays a new meaningful phase", () => {
    vi.useFakeTimers();
    try {
      const reading = { id: "task-1", kind: "reading" as const, attempt: "task-1", phase: "read" };
      const view = render(<BotFace role="researcher" state="working" reaction={reading} />);
      const face = view.container.querySelector(".bf-root")!;
      expect(face).toHaveAttribute("data-reaction", "reading");
      act(() => vi.advanceTimersByTime(600));
      expect(face).not.toHaveAttribute("data-reaction");

      view.rerender(<BotFace role="researcher" state="working" reaction={{ ...reading }} />);
      expect(face).not.toHaveAttribute("data-reaction");
      view.rerender(
        <BotFace role="researcher" state="working" reaction={{ id: "task-1", kind: "building", attempt: "task-1", phase: "edit" }} />,
      );
      expect(face).toHaveAttribute("data-reaction", "building");
    } finally {
      vi.useRealTimers();
    }
  });

  it("clears the reaction timer in a hidden pane and never replays on return", () => {
    vi.useFakeTimers();
    let visibilityState: DocumentVisibilityState = "visible";
    const spy = vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibilityState);
    try {
      const { container } = render(<BotFace role="builder" state="working" reaction={{ id: "hidden-1", kind: "assigned" }} />);
      const face = container.querySelector(".bf-root")!;
      expect(face).toHaveAttribute("data-reaction", "assigned");
      expect(vi.getTimerCount()).toBeGreaterThan(0);

      visibilityState = "hidden";
      act(() => { document.dispatchEvent(new Event("visibilitychange")); });
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).toHaveAttribute("data-background");
      expect(vi.getTimerCount()).toBe(0);

      visibilityState = "visible";
      act(() => { document.dispatchEvent(new Event("visibilitychange")); });
      expect(face).not.toHaveAttribute("data-background");
      expect(face).not.toHaveAttribute("data-reaction");
      act(() => vi.advanceTimersByTime(1000));
      expect(face).not.toHaveAttribute("data-reaction");
    } finally {
      spy.mockRestore();
      vi.useRealTimers();
    }
  });

  it("stops an active reaction when its face leaves the viewport and consumes it", () => {
    vi.useFakeTimers();
    try {
      const { container } = render(<BotFace role="builder" state="working" reaction={{ id: "offscreen-1", kind: "reading" }} />);
      const face = container.querySelector(".bf-root")!;
      expect(face).toHaveAttribute("data-reaction", "reading");
      act(() => setFaceIntersecting(face, false));
      expect(face).toHaveAttribute("data-offscreen");
      expect(face).not.toHaveAttribute("data-reaction");
      expect(vi.getTimerCount()).toBe(0);
      act(() => setFaceIntersecting(face, true));
      expect(face).not.toHaveAttribute("data-offscreen");
      expect(face).not.toHaveAttribute("data-reaction");
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not start a reaction for an offscreen face and never replays it later", () => {
    vi.useFakeTimers();
    try {
      const { container, rerender } = render(<BotFace role="builder" state="working" />);
      const face = container.querySelector(".bf-root")!;
      act(() => setFaceIntersecting(face, false));
      expect(face).toHaveAttribute("data-offscreen");
      rerender(<BotFace role="builder" state="working" reaction={{ id: "offscreen-2", kind: "building" }} />);
      expect(face).not.toHaveAttribute("data-reaction");
      expect(vi.getTimerCount()).toBe(0);
      act(() => setFaceIntersecting(face, true));
      rerender(<BotFace role="builder" state="working" reaction={{ id: "offscreen-2", kind: "building" }} />);
      expect(face).not.toHaveAttribute("data-reaction");
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps reduced-motion static alternatives free of timers or animations", () => {
    vi.useFakeTimers();
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    try {
      const { container } = render(<BotFace role="qa" state="idle" reaction={{ id: "reduced-static", kind: "verified" }} />);
      const face = container.querySelector(".bf-root")!;
      expect(face).not.toHaveAttribute("data-reaction");
      expect(face).toHaveAttribute("data-reaction-static", "verified");
      expect(container.querySelector(".bf-smile")).toBeInTheDocument();
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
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
    // Check the exact motion inventory, including the replacement for the old waiting loops.
    const expected = [
      "type", "look", "halo-think", "bob", "halo-work", "dot-pulse", "compact", "spin",
      "scan", "tilt", "sheen", "crown", "visor", "accent", "eye-focus", "halo-compact",
      "rx-assigned", "rx-assigned-eyes", "rx-reading", "rx-reading-eyes",
      "rx-building", "rx-building-eyes", "rx-waiting", "rx-waiting-eyes",
      "rx-handoff-send", "rx-handoff-send-eyes", "rx-handoff-receive", "rx-handoff-receive-eyes",
      "rx-handoff-send-down", "rx-handoff-send-down-eyes",
      "rx-verified", "rx-verified-eyes", "rx-verified-smile", "rx-failure", "rx-halo",
    ];
    expect(keyframeBlocks.map((match) => match[1]).sort()).toEqual(expected.map((name) => `bf-${name}`).sort());
    for (const [, name, body = ""] of keyframeBlocks) {
      const properties = [...body.matchAll(/([a-z-]+)\s*:/gi)].map((m) => m[1]!.toLowerCase());
      expect(properties.length, name).toBeGreaterThan(0);
      for (const prop of properties) {
        expect(["transform", "opacity"], `${name} uses ${prop}`).toContain(prop);
      }
    }
  });

  it("matches the Pass 618 reaction timings, easing and static alternatives", () => {
    const timings: Record<string, [number, string]> = {
      assigned: [320, "cubic-bezier(0.22, 1, 0.36, 1)"],
      reading: [600, "cubic-bezier(0.4, 0, 0.2, 1)"],
      building: [480, "cubic-bezier(0.4, 0, 0.2, 1)"],
      waiting: [350, "cubic-bezier(0.22, 1, 0.36, 1)"],
      handoff: [420, "cubic-bezier(0.22, 1, 0.36, 1)"],
      verified: [450, "cubic-bezier(0.22, 1, 0.36, 1)"],
      failure: [180, "ease-out"],
    };
    for (const [kind, [ms, easing]] of Object.entries(timings)) {
      expect(cssText).toContain(`[data-reaction="${kind}"]`);
      expect(cssText).toContain(`--bf-rx-duration: ${ms}ms`);
      expect(cssText).toContain(`--bf-rx-ease: ${easing}`);
    }
    for (const kind of ["assigned", "reading", "building", "waiting", "verified"]) {
      expect(cssText).toContain(`[data-reaction-static="${kind}"]`);
    }
    expect(cssText).toMatch(/@media\s*\(prefers-reduced-motion:\s*no-preference\)[\s\S]*\[data-reaction="assigned"\]/);
    expect(cssText).toMatch(/\[data-anim-mode="expressive"\]\[data-reaction\]/);
    // Pass 619: reading leans 2° subtle / 4° expressive with a 2 px shift, and handoff follows layout.
    expect(cssText).toContain("--bf-rx-lean: 2deg");
    expect(cssText).toContain("--bf-rx-shift: 2px");
    expect(cssText).toMatch(/\[data-anim-mode="expressive"\]\[data-reaction="reading"\]\s*\{\s*--bf-rx-lean:\s*4deg/);
    expect(cssText).toContain('data-reaction-direction="down"');
    expect(cssText).toContain("bf-rx-handoff-send-down");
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

describe("useBotSessionFocus and UI botAnimations pref", () => {
  it("focuses and clears a bot session", () => {
    expect(useBotSessionFocus.getState().focused).toBeNull();
    useBotSessionFocus.getState().focus({
      id: "bot-1",
      role: "builder",
      label: "Builder",
      threadId: "thread-1",
      state: "working",
    });
    expect(useBotSessionFocus.getState().focused).toEqual({
      id: "bot-1",
      role: "builder",
      label: "Builder",
      threadId: "thread-1",
      state: "working",
    });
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

    useBotSessionFocus.getState().focus({
      id: "bot-2",
      role: "qa",
      label: "QA",
      threadId: "thread-2",
      state: "idle",
    });
    window.location.hash = "#/skills";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    expect(useBotSessionFocus.getState().focused).toBeNull();
  });

  it("persists botAnimations preference in useUi", async () => {
    useUi.getState().setPrefs({ botAnimations: false });
    const stored = JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}") as { botAnimations?: unknown };
    expect(stored.botAnimations).toBe(false);

    vi.resetModules();
    const freshUi = (await import("../../../product/state/ui")).useUi;
    expect(freshUi.getState().botAnimations).toBe(false);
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
    expect(container.querySelector("[data-reaction-static]")).toBeNull();
    expect(container.querySelectorAll("[data-bot-load-face]")).toHaveLength(20);
    expect(container.querySelectorAll(".bfp-identity .bf-root")).toHaveLength(6);
    fireEvent.click(screen.getByRole("button", { name: "Replay reactions" }));
    for (const kind of ["assigned", "reading", "building", "waiting", "handoff", "verified", "failure"]) {
      expect(container.querySelector(`[data-reaction="${kind}"]`)).toBeInTheDocument();
      expect(container.querySelector(`[data-reaction-static="${kind}"]`)).toBeInTheDocument();
    }
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="sender"]')).toBeInTheDocument();
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="recipient"]')).toBeInTheDocument();
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="sender"][data-reaction-direction="right"]')).toBeInTheDocument();
    expect(container.querySelector('[data-reaction="handoff"][data-reaction-side="sender"][data-reaction-direction="down"]')).toBeInTheDocument();
    expect(container.querySelectorAll("[data-bot-load-face] [data-reaction]")).toHaveLength(20);
    expect(container.querySelectorAll(".bfp-mini [data-reaction], .bfp-mini [data-reaction-static]")).toHaveLength(0);
    fireEvent.click(screen.getByRole("radio", { name: "Off" }));
    expect(container.querySelector("[data-reaction]")).toBeNull();
    // The static cards keep their Off alternative while the replay event is held.
    expect(container.querySelector('[data-reaction-static="assigned"]')).toBeInTheDocument();
  });

  it("resolves dev preview routes for bot-faces and renders the Subtle, Expressive and Off controls", () => {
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
