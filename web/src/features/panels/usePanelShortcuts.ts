import { useRef } from "react";
import { useCommand } from "../../product/shell/shortcuts";

/** A keyboard activation can beat the panel entrance. Finish just its positioning
 * transition before anchoring the popup, so a moving trigger cannot dismiss it. */
export function panelMenuRect(button: HTMLButtonElement) {
  const panel = button.closest(".context[data-moves]:not([data-closing])");
  for (const motion of panel?.getAnimations?.() ?? []) {
    if ("transitionProperty" in motion && (motion.transitionProperty === "translate" || motion.transitionProperty === "margin-right")) {
      motion.finish();
    }
  }
  return button.getBoundingClientRect();
}

/** Returns the plus button's ref. The keyboard routes to what the strip's buttons do: the plus button's list, and the maximise toggle (absent in the phone's sheet). */
export function usePanelShortcuts(
  openList: (at: { x: number; y: number }) => void,
  toggleMaximize: (() => void) | null,
  active = true,
) {
  const plus = useRef<HTMLButtonElement>(null);
  useCommand("rightPanel.new", () => {
    if (!plus.current) return false;
    const rect = panelMenuRect(plus.current);
    openList({ x: rect.right - 200, y: rect.bottom + 4 });
  }, () => active);
  useCommand("rightPanel.maximize", () => toggleMaximize?.(), () => toggleMaximize !== null);
  return plus;
}
