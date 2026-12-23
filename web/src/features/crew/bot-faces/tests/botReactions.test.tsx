import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { BotFace, type BotState } from "../index";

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
  vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);
  useUi.setState({ botAnimations: true, botAnimMode: "subtle" });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Playful bot reactions", () => {
  const canonical = [
    ["assigned", "working", undefined, 320],
    ["reading", "working", undefined, 600],
    ["building", "working", undefined, 480],
    ["waiting", "waiting", undefined, 350],
    ["handoff", "idle", "sender", 420],
    ["handoff", "idle", "recipient", 420],
    ["verified", "idle", undefined, 700],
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

  it("plays compact micro-reactions on 16px and 24px faces and keeps static pose under Off", () => {
    for (const size of [16, 24] as const) {
      const view = render(<BotFace role="builder" size={size} state="working" reaction={{ id: `small-${size}`, kind: "assigned" }} />);
      const face = view.container.querySelector(".bf-root")!;
      expect(face).toHaveAttribute("data-compact", "true");
      expect(face).toHaveAttribute("data-animated", "true");
      expect(face).toHaveAttribute("data-reaction", "assigned");
      view.unmount();
    }
    useUi.setState({ botAnimations: false, botAnimMode: "off" });
    const offView = render(<BotFace role="builder" size={16} state="idle" reaction={{ id: "small-off-verified", kind: "verified" }} />);
    const offFace = offView.container.querySelector(".bf-root")!;
    expect(offFace).not.toHaveAttribute("data-reaction");
    expect(offFace).toHaveAttribute("data-reaction-static", "verified");
    offView.unmount();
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
