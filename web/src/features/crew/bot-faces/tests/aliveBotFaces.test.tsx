import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { defaults } from "../../../../product/state/ui/defaults";
import { savedPrefs } from "../../../../product/state/ui/savedPrefs";
import { DEFAULT_CREW_GLOBAL } from "../../home/crewProfileModel";
import { BotFace, resetBotReactionHistory, type BotSize } from "../index";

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
});
