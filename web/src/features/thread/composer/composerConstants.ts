import type { StashedPrompt } from "../../../product/state/ui";
import type { ComposerChip } from "../../../product/composer/composerContext";
import type { Suggestion } from "./input/MentionMenu";

/** Past this a keystroke would lag behind the styling, so the text stays plain. */
export const STYLED_CHARS = 20_000;

export const NO_STASHES: StashedPrompt[] = [];
export const NO_CHIPS: ComposerChip[] = [];
export const effortButton = () => document.querySelector<HTMLElement>("[data-effort-trigger]");
export const LOCAL_COMMANDS: Suggestion[] = [
  { value: "usage-limits", detail: "Show usage limits" },
  { value: "fork", detail: "Fork this thread from the latest turn" },
];
/** Below this secondary Crew action buttons fold into the overflow menu first. */
export const CREW_FOLD_BAR = 670;
/** Below this Model, Effort, and Access fold into the overflow menu. */
export const NARROW_BAR = 480;
export const WIDE = 1000;
export const MENU_LIFT = 150;
export const COMPOSER_MAX_PX = 260;
export const MAX_HEIGHT_RATIO = 0.42;
export const MENU_ROWS = 6;

/** Sizes a composer textarea to fit its content up to max(260px, 42% of viewport height), resetting when empty. */
export function sizeComposerField(element: HTMLTextAreaElement, hasText: boolean) {
  if (hasText) {
    if (element.style.height) element.style.height = "auto";
    const cap = Math.max(COMPOSER_MAX_PX, Math.round(window.innerHeight * MAX_HEIGHT_RATIO));
    const next = `${Math.min(element.scrollHeight + 2, cap)}px`;
    if (element.style.height !== next) element.style.height = next;
  } else if (element.style.height) {
    element.style.height = "";
  }
}

/** Preserve the service identifier for selection. Give the model the visible leading space. */
export function toolbarModel(label: string): string {
  if (/^default$/i.test(label)) return "Default model";
  const qualified = /^([^/ ]+)\/(.+)$/.exec(label);
  return qualified ? `${qualified[2]} · ${qualified[1]}` : label;
}

export const toolbarEffort = (level: string) => /^default$/i.test(level) ? "Default effort" : level;
