import type { Page } from "@playwright/test";

/** Snapshot the panel now, or retain each actual transition as a click changes the panel.
 * Waiting until Playwright returns from the click can miss the shorter opacity transition. */
export async function contextMotion(page: Page, button?: string) {
  const capture = await page.evaluateHandle((watch) => {
    const animations = new Set<CSSTransition>();
    const collect = () => {
      for (const animation of document.getAnimations()) {
        if (animation instanceof CSSTransition && (animation.effect as KeyframeEffect).target?.matches(".context")) {
          animations.add(animation);
        }
      }
    };
    const observer = new MutationObserver(collect);
    if (watch) {
      observer.observe(document.body, { subtree: true, childList: true, attributeFilter: ["data-closing", "data-moves"] });
    } else collect();
    return { animations, observer };
  }, button !== undefined);
  try {
    if (button) await page.getByRole("button", { name: button }).click();
    return await capture.evaluate(({ animations }) => [...animations]
      .map((a) => ({ property: a.transitionProperty, duration: a.effect?.getComputedTiming().duration, easing: a.effect?.getComputedTiming().easing }))
      .sort((a, b) => a.property.localeCompare(b.property)));
  } finally {
    await capture.evaluate(({ observer }) => observer.disconnect());
    await capture.dispose();
  }
}
