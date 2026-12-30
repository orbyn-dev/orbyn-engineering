import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState, type JSX } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useTccGuideFocus } from "./useTccGuideFocus";

interface PreRemovalBlurSnapshot {
  target: HTMLElement;
  isConnected: boolean;
  hasFocus: boolean;
  activeElement: Element | null;
  relatedTarget: EventTarget | null;
}

/**
 * Reproduces Chromium's DOM removal order in jsdom: when React detaches the focused
 * control inside `commitDeletionEffects`, Chromium sets `activeElement` to `body`
 * and dispatches `blur` (`relatedTarget: null`) while `target.isConnected` is still `true`,
 * immediately before detaching the node and before `useLayoutEffect` runs.
 */
function installChromiumPreRemovalBlur(observed: PreRemovalBlurSnapshot[]): void {
  const origRemoveChild = Node.prototype.removeChild;
  vi.spyOn(Node.prototype, "removeChild").mockImplementation(function <T extends Node>(
    this: Node,
    child: T,
  ): T {
    const active = document.activeElement;
    const childNode: Node = child;
    if (
      active instanceof HTMLElement &&
      active.isConnected &&
      (childNode === active || childNode.contains(active))
    ) {
      const recordBlur = (event: FocusEvent) => {
        observed.push({
          target: active,
          isConnected: active.isConnected,
          hasFocus: document.hasFocus(),
          activeElement: document.activeElement,
          relatedTarget: event.relatedTarget,
        });
      };
      active.addEventListener("blur", recordBlur, { once: true });
      active.blur();
      active.removeEventListener("blur", recordBlur);
    }
    return origRemoveChild.call(this, child) as T;
  });
}

interface HarnessProps {
  opening: boolean;
  companionOpen: boolean;
  canRetryPane?: boolean;
  onStartOpen?: () => void;
  onStartDismiss?: () => void;
}

function GuideHarness({
  opening,
  companionOpen,
  canRetryPane = false,
  onStartOpen,
  onStartDismiss,
}: HarnessProps): JSX.Element {
  const {
    grantButtonRef,
    dismissButtonRef,
    markOpenPending,
    markDismissPending,
  } = useTccGuideFocus({ opening, companionOpen });

  return (
    <div>
      <button type="button">External control</button>
      <p data-testid="non-focusable-bg">Guide instructions</p>
      <button
        ref={grantButtonRef}
        type="button"
        disabled={opening || (companionOpen && !canRetryPane)}
        onClick={() => {
          markOpenPending();
          onStartOpen?.();
        }}
      >
        {canRetryPane ? "Retry System Settings" : companionOpen ? "Companion open" : "Grant Computer Access"}
      </button>
      {companionOpen ? (
        <button
          ref={dismissButtonRef}
          type="button"
          disabled={opening}
          onClick={() => {
            markDismissPending();
            onStartDismiss?.();
          }}
        >
          <span>Dismiss guide</span>
        </button>
      ) : null}
    </div>
  );
}

describe("useTccGuideFocus (UX-576 Chromium pre-removal blur)", () => {
  beforeEach(() => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("restores focus to Retry across Chromium pre-removal blur on async Screen Recording and Accessibility failures", async () => {
    const observed: PreRemovalBlurSnapshot[] = [];
    installChromiumPreRemovalBlur(observed);
    const user = userEvent.setup();

    const { rerender } = render(
      <GuideHarness opening={false} companionOpen={false} />,
    );
    const grantBtn = screen.getByRole("button", { name: "Grant Computer Access" });
    grantBtn.focus();
    await user.click(grantBtn);

    rerender(<GuideHarness opening companionOpen={false} />);
    rerender(<GuideHarness opening={false} companionOpen />);
    const dismissBtn = screen.getByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(dismissBtn);

    // Async Screen Recording failure flips companionOpen true -> false while Dismiss guide is focused.
    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(observed).toHaveLength(1);
    expect(observed[0]).toEqual({
      target: dismissBtn,
      isConnected: true,
      hasFocus: true,
      activeElement: document.body,
      relatedTarget: null,
    });
    expect(dismissBtn.isConnected).toBe(false);
    const retryBtn = screen.getByRole("button", { name: "Retry System Settings" });
    expect(document.activeElement).toBe(retryBtn);

    // Microtask drain after commit must not disturb restored focus or subsequent reopening.
    await act(async () => {
      await Promise.resolve();
    });
    expect(document.activeElement).toBe(retryBtn);

    // Repeat with an Accessibility failure closing the guide directly.
    await user.click(retryBtn);
    rerender(<GuideHarness opening={false} companionOpen />);
    const reopenedDismiss = screen.getByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(reopenedDismiss);

    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(observed).toHaveLength(2);
    expect(observed[1]!.target).toBe(reopenedDismiss);
    expect(observed[1]!.isConnected).toBe(true);
    expect(observed[1]!.activeElement).toBe(document.body);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));
  });

  it("handles initial rejection -> Retry focused -> reopen -> second async error with Chromium pre-removal blur", async () => {
    const observed: PreRemovalBlurSnapshot[] = [];
    installChromiumPreRemovalBlur(observed);
    const user = userEvent.setup();

    function AsyncFlowHarness(): JSX.Element {
      const [opening, setOpening] = useState(false);
      const [companionOpen, setCompanionOpen] = useState(false);
      const [canRetryPane, setCanRetryPane] = useState(false);
      return (
        <>
          <GuideHarness
            opening={opening}
            companionOpen={companionOpen}
            canRetryPane={canRetryPane}
            onStartOpen={() => setOpening(true)}
          />
          <button type="button" onClick={() => { setOpening(false); setCompanionOpen(false); setCanRetryPane(true); }}>
            Reject open
          </button>
          <button type="button" onClick={() => { setOpening(false); setCompanionOpen(true); setCanRetryPane(false); }}>
            Resolve open
          </button>
          <button type="button" onClick={() => { setCompanionOpen(false); setCanRetryPane(true); }}>
            Async step2 error
          </button>
        </>
      );
    }

    render(<AsyncFlowHarness />);
    const grant = screen.getByRole("button", { name: "Grant Computer Access" });
    grant.focus();
    await user.keyboard("{Enter}");
    act(() => {
      screen.getByRole("button", { name: "Reject open" }).click();
    });
    const retry = screen.getByRole("button", { name: "Retry System Settings" });
    expect(document.activeElement).toBe(retry);

    await user.keyboard("{Enter}");
    act(() => {
      screen.getByRole("button", { name: "Resolve open" }).click();
    });
    const dismiss = screen.getByRole("button", { name: "Dismiss guide" });
    expect(document.activeElement).toBe(dismiss);

    act(() => {
      screen.getByRole("button", { name: "Async step2 error" }).click();
    });
    expect(observed).toHaveLength(1);
    expect(observed[0]!.target).toBe(dismiss);
    expect(observed[0]!.isConnected).toBe(true);
    expect(observed[0]!.activeElement).toBe(document.body);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));
  });

  it("preserves ownership across synthetic OS window blur and refocus before async error", async () => {
    const observed: PreRemovalBlurSnapshot[] = [];
    installChromiumPreRemovalBlur(observed);
    let hasWindowFocus = true;
    vi.spyOn(document, "hasFocus").mockImplementation(() => hasWindowFocus);

    const { rerender } = render(<GuideHarness opening={false} companionOpen />);
    const dismiss = screen.getByRole("button", { name: "Dismiss guide" });
    dismiss.focus();
    expect(document.activeElement).toBe(dismiss);

    // Simulate OS window losing focus (window blur + document.hasFocus() === false) and later returning.
    act(() => {
      hasWindowFocus = false;
      window.dispatchEvent(new FocusEvent("blur"));
      dismiss.dispatchEvent(new FocusEvent("blur", { relatedTarget: null }));
    });
    await act(async () => {
      await Promise.resolve();
    });
    act(() => {
      hasWindowFocus = true;
      window.dispatchEvent(new FocusEvent("focus"));
    });

    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(observed).toHaveLength(1);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));
  });

  it("does not steal focus after deliberate Shift+Tab or focusin to an external control", async () => {
    installChromiumPreRemovalBlur([]);
    const user = userEvent.setup();

    const { rerender } = render(<GuideHarness opening={false} companionOpen />);
    const dismiss = screen.getByRole("button", { name: "Dismiss guide" });
    dismiss.focus();
    expect(document.activeElement).toBe(dismiss);

    // Companion open disables Grant, so Shift+Tab moves directly to External control.
    await user.tab({ shift: true });
    const external = screen.getByRole("button", { name: "External control" });
    expect(document.activeElement).toBe(external);

    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(document.activeElement).toBe(external);

    // Even if focusin moves externally without relatedTarget on blur, ownership is cleared immediately.
    rerender(<GuideHarness opening={false} companionOpen />);
    const dismissAgain = screen.getByRole("button", { name: "Dismiss guide" });
    dismissAgain.focus();
    act(() => {
      external.focus();
    });
    expect(document.activeElement).toBe(external);
    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(document.activeElement).toBe(external);
  });

  it("preserves ownership across non-blurring outside pointerdown (e.g. right-click) while losing ownership when background click blurs", async () => {
    const observed: PreRemovalBlurSnapshot[] = [];
    installChromiumPreRemovalBlur(observed);
    const user = userEvent.setup();

    const { rerender } = render(<GuideHarness opening={false} companionOpen />);
    const bg = screen.getByTestId("non-focusable-bg");
    const dismiss = screen.getByRole("button", { name: "Dismiss guide" });
    dismiss.focus();

    // Non-blurring outside pointerdown (right-click) keeps Dismiss guide focused and preserves ownership.
    act(() => {
      bg.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 2 }));
    });
    expect(document.activeElement).toBe(dismiss);
    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(observed).toHaveLength(1);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retry System Settings" }));

    // Actual background click that blurs Dismiss guide to body must not steal focus back on closure.
    rerender(<GuideHarness opening={false} companionOpen />);
    screen.getByRole("button", { name: "Dismiss guide" }).focus();
    await user.click(screen.getByTestId("non-focusable-bg"));
    expect(document.activeElement).toBe(document.body);
    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(document.activeElement).toBe(document.body);
  });

  it("does not steal focus after programmatic .blur() while guide stays mounted", async () => {
    installChromiumPreRemovalBlur([]);
    const { rerender } = render(<GuideHarness opening={false} companionOpen />);
    const dismiss = screen.getByRole("button", { name: "Dismiss guide" });
    dismiss.focus();
    expect(document.activeElement).toBe(dismiss);

    dismiss.blur();
    expect(document.activeElement).toBe(document.body);

    await act(async () => {
      await Promise.resolve();
    });

    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(document.activeElement).toBe(document.body);

    // Even when jsdom reports document.hasFocus() === false by default and microtasks haven't drained,
    // programmatic .blur() without an OS window blur must not steal focus back.
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    rerender(<GuideHarness opening={false} companionOpen />);
    const dismissSyncBlur = screen.getByRole("button", { name: "Dismiss guide" });
    dismissSyncBlur.focus();
    dismissSyncBlur.blur();
    expect(document.activeElement).toBe(document.body);
    rerender(<GuideHarness opening={false} companionOpen={false} canRetryPane />);
    expect(document.activeElement).toBe(document.body);
  });

  it("keeps UX-623 revealFocusedControl scrolling intact when restoring Retry after Chromium pre-removal blur under zoom", () => {
    const origWidth = window.innerWidth;
    const origHeight = window.innerHeight;
    const origZoom = document.documentElement.style.getPropertyValue("zoom");
    try {
      Object.defineProperty(window, "innerWidth", { configurable: true, value: 390 });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: 844 });
      document.documentElement.style.setProperty("zoom", "1.25");
      installChromiumPreRemovalBlur([]);

      const { container, rerender } = render(
        <div className="main" style={{ overflowY: "auto" }}>
          <GuideHarness opening={false} companionOpen />
        </div>,
      );
      const scroller = container.querySelector<HTMLElement>(".main")!;
      let scrollTop = 0;
      Object.defineProperty(scroller, "clientHeight", { configurable: true, get: () => 788 / 1.25 });
      Object.defineProperty(scroller, "scrollHeight", { configurable: true, get: () => 1200 });
      Object.defineProperty(scroller, "scrollTop", {
        configurable: true,
        get: () => scrollTop,
        set: (value: number) => { scrollTop = Math.max(0, value); },
      });

      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        if (this === scroller) return new DOMRect(0, 56, 390, 788);
        if (this.tagName === "BUTTON" && this.textContent?.includes("Retry System Settings")) {
          return new DOMRect(20, (700 - scrollTop) * 1.25, 225, 55);
        }
        return new DOMRect(0, 0, 0, 0);
      });

      screen.getByRole("button", { name: "Dismiss guide" }).focus();
      rerender(
        <div className="main" style={{ overflowY: "auto" }}>
          <GuideHarness opening={false} companionOpen={false} canRetryPane />
        </div>,
      );

      const retry = screen.getByRole("button", { name: "Retry System Settings" });
      expect(document.activeElement).toBe(retry);
      expect(scrollTop).toBeGreaterThan(0);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, value: origWidth });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: origHeight });
      if (origZoom) document.documentElement.style.setProperty("zoom", origZoom);
      else document.documentElement.style.removeProperty("zoom");
    }
  });
});
