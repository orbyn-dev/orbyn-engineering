import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { defaults } from "../../../../product/state/ui/defaults";
import { savedPrefs } from "../../../../product/state/ui/savedPrefs";
import { DEFAULT_CREW_GLOBAL } from "../../home/crewProfileModel";
import { BotFace, BotStatusPill, resetBotReactionHistory, useBotStateReaction, type BotSize, type BotState } from "../index";

beforeEach(() => {
  localStorage.clear();
  resetBotReactionHistory();
  useUi.setState({ botAnimations: true, botAnimMode: defaults.botAnimMode, botFaceStyle: "mochi" });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Alive Crew BotFaces (#4636)", () => {
  it("defaults botAnimMode to expressive across UI defaults, savedPrefs, and Crew global defaults", () => {
    expect(defaults.botAnimMode).toBe("expressive");
    expect(savedPrefs().botAnimMode).toBe("expressive");
    expect(DEFAULT_CREW_GLOBAL.botAnimations).toBe("expressive");
  });

  it("keeps 16px and 24px compact faces alive with micro-animation hooks and expressive mode", () => {
    for (const size of [16, 24] as const satisfies readonly BotSize[]) {
      const { container, unmount } = render(
        <BotFace role="builder" state="working" size={size} phaseSeed={`compact-${size}`} />,
      );
      const root = container.querySelector(".bf-root");
      expect(root).toHaveAttribute("data-compact", "true");
      expect(root).toHaveAttribute("data-animated", "true");
      expect(root).toHaveAttribute("data-anim-mode", "expressive");
      expect(root?.getAttribute("style")).toContain("--bf-phase:");
      unmount();
    }
  });

  it("renders expressive open eyes by default without opaque shades and keeps sunglasses optional", () => {
    const { container, rerender } = render(<BotFace role="chief_of_staff" state="idle" />);
    expect(container.querySelector('.bf-eyes[data-eye-style="open"]')).not.toBeNull();
    expect(container.querySelectorAll(".bb-eye")).toHaveLength(2);
    expect(container.querySelector(".bb-shades")).toBeNull();

    rerender(<BotFace role="chief_of_staff" state="idle" sunglasses />);
    expect(container.querySelector('.bf-eyes.bb-shades[data-eye-style="shades"]')).not.toBeNull();

    rerender(<BotFace role="chief_of_staff" faceStyle="baby_boss" state="idle" />);
    expect(container.querySelector('.bf-eyes.bb-shades[data-eye-style="shades"]')).not.toBeNull();

    rerender(<BotFace role="chief_of_staff" faceStyle="baby_boss" sunglasses={false} state="idle" />);
    expect(container.querySelector('.bf-eyes[data-eye-style="open"]')).not.toBeNull();
  });

  it("renders thinking ••• morph, attentive waiting eyes, concerned failed + red dot, and verified ^ ^ arches", () => {
    vi.useFakeTimers();
    try {
      const { container, rerender } = render(<BotFace role="researcher" state="thinking" size={28} />);
      expect(container.querySelector('[data-thinking-dots="true"]')).not.toBeNull();
      expect(container.querySelectorAll(".bf-think-dots i")).toHaveLength(3);

      rerender(<BotFace role="researcher" state="waiting" size={28} />);
      expect(container.querySelector('[data-thinking-dots="true"]')).toBeNull();
      expect(container.querySelector(".bf-eyes")).toHaveAttribute("data-eye-expression", "attentive");

      rerender(<BotFace role="researcher" state="failed" size={28} />);
      expect(container.querySelector(".bf-eyes")).toHaveAttribute("data-eye-expression", "concerned");
      expect(container.querySelector('[data-eye-mark="concerned"]')).not.toBeNull();
      expect(container.querySelector('[data-failed-dot="true"]')).not.toBeNull();
      expect(container.querySelector('[data-lens-mark="error"]')).toBeNull();

      rerender(
        <BotFace
          role="researcher"
          state="idle"
          size={28}
          reaction={{ id: "verified-arch-1", kind: "verified" }}
        />,
      );
      const root = container.querySelector(".bf-root")!;
      expect(root).toHaveAttribute("data-reaction", "verified");
      expect(container.querySelector('.bb-eyes-happy[data-eye-mark="happy"]')).not.toBeNull();
      expect(container.querySelector(".bf-smile")).not.toBeNull();

      act(() => vi.advanceTimersByTime(700));
      expect(root).not.toHaveAttribute("data-reaction");
    } finally {
      vi.useRealTimers();
    }
  });

  it("disables animations cleanly under prefers-reduced-motion: reduce and keeps static verified pose", () => {
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    const { container } = render(
      <BotFace
        role="qa"
        size={16}
        state="idle"
        reaction={{ id: "reduced-verified-16", kind: "verified" }}
      />,
    );
    const root = container.querySelector(".bf-root");
    expect(root).not.toHaveAttribute("data-reaction");
    expect(root).toHaveAttribute("data-reaction-static", "verified");
    expect(container.querySelector('.bb-eyes-happy[data-eye-mark="happy"]')).not.toBeNull();
  });

  it("useBotStateReaction never fires verified on config-load thinking->idle or failed/cancelled runs", () => {
    function Harness({
      seedId,
      state,
      lastRunState,
      activeRunId,
    }: {
      seedId: string;
      state: BotState;
      lastRunState?: string | null;
      activeRunId?: string | null;
    }) {
      const reaction = useBotStateReaction(seedId, state, { lastRunState, activeRunId });
      return <BotFace role="chief_of_staff" size={28} state={state} reaction={reaction} />;
    }

    // Draft config finishes loading (thinking -> idle with no completed run): must NOT celebrate.
    const loadView = render(<Harness seedId="draft:p1" state="thinking" lastRunState={null} />);
    loadView.rerender(<Harness seedId="draft:p1" state="idle" lastRunState={null} />);
    expect(loadView.container.querySelector(".bf-root")).not.toHaveAttribute("data-reaction");
    loadView.unmount();

    // Cancelled / failed / interrupted runs returning to idle: must NOT celebrate.
    for (const outcome of ["cancelled", "failed", "interrupted", null] as const) {
      const view = render(<Harness seedId={`run-${outcome}`} state="working" activeRunId="r1" />);
      view.rerender(<Harness seedId={`run-${outcome}`} state="idle" lastRunState={outcome} activeRunId={null} />);
      expect(view.container.querySelector(".bf-root")).not.toHaveAttribute("data-reaction");
      view.unmount();
    }

    // Explicit completed run transitioning working -> idle: DOES celebrate verified.
    const okView = render(<Harness seedId="run-ok" state="working" activeRunId="r-ok" />);
    okView.rerender(<Harness seedId="run-ok" state="idle" lastRunState="completed" activeRunId={null} />);
    expect(okView.container.querySelector(".bf-root")).toHaveAttribute("data-reaction", "verified");
    okView.unmount();
  });

  it("keeps single motion ownership across botFaces, botFacesReactions, and babyFounder stylesheets", () => {
    const dir = join(process.cwd(), "src/features/crew/bot-faces");
    const facesCss = readFileSync(join(dir, "botFaces.css"), "utf8");
    const reactionsCss = readFileSync(join(dir, "botFacesReactions.css"), "utf8");
    const babyCss = readFileSync(join(dir, "styles/babyFounder.css"), "utf8");

    expect(facesCss).toContain('.bf-root:not([data-face-style])[data-animated="true"][data-state="working"][data-activity="run"] .bf-head');
    expect(facesCss).toContain('.bf-root:not([data-face-style])[data-animated="true"][data-state="compacting"] .bf-head');
    expect(facesCss).toContain('.bf-root:not([data-face-style])[data-anim-mode="expressive"][data-state="thinking"] .bf-shell');
    expect(facesCss).toContain('.bf-eyes:not(.bb-shades)');
    expect(facesCss).toContain(':where(:not([data-face-style="peek_a_boo"]))');
    expect(facesCss).toContain('.bf-eyes:where(:not(.bb-shades))');
    expect(reactionsCss).toContain('.bf-root:not([data-face-style])[data-reaction="verified"] .bf-head');
    expect(babyCss).toContain('.bf-root[data-face-style][data-animated="true"][data-state="working"]:not([data-reaction]) .bb-head');
    expect(babyCss).toContain(".bb-eyes,\n.bb-eye {\n  transform-box: fill-box;\n  transform-origin: center;\n}");
  });

  it("sets data-animated='false' on BotFace and BotStatusPill when animMode='off'", () => {
    useUi.setState({ botAnimations: true, botAnimMode: "subtle" });
    const face = render(<BotFace role="builder" state="working" animMode="off" />);
    const root = face.container.querySelector(".bf-root");
    expect(root).toHaveAttribute("data-animated", "false");
    expect(root).toHaveAttribute("data-anim-mode", "off");
    face.unmount();

    const pill = render(<BotStatusPill state="working" animMode="off" />);
    const pillRoot = pill.container.querySelector(".bf-pill");
    expect(pillRoot).toHaveAttribute("data-animated", "false");
    expect(pillRoot).toHaveAttribute("data-anim-mode", "off");
  });
});
