import { runPageHtml, runPageMarkdown, type Include, type RunPageModel } from "./runExport";

/** The sections a person can turn on or off. The result is always in; the diff lives in Changes and is not on this page,
 * so the panel names it as Planned and offers no switch. */
export type Choice = keyof Include;
export const CHOICES: Choice[] = ["plan", "route", "checks", "findings", "prompt"];

/** What is on when the panel opens: the prompt can hold private context and stays off until the person turns it on. */
export const DEFAULT_CHOICES: Include = { plan: true, route: true, checks: true, findings: true, prompt: false };

const NONE: Include = { plan: false, route: false, checks: false, findings: false, prompt: false };
const bytes = (text: string): number => new TextEncoder().encode(text).length;

/** `1 KB`, `3 KB`: a size rounded up, so a section is never shown as empty. */
export const kb = (size: number): string => `${Math.max(1, Math.ceil(size / 1024))} KB`;

/** Values the page hid from the text: key-shaped words and machine paths. Counted on the saved file, which holds all of them. */
const hiddenIn = (html: string): number => (html.match(/\[(?:path )?hidden\]/g) ?? []).length;

export interface Sizes {
  result: number;
  plan: number;
  route: number;
  checks: number;
  findings: number;
  prompt: number;
  hidden: number;
}

/** The size of each section, as the difference it makes to the saved file, and how many values were hidden in what is chosen. */
export function sizesOf(model: RunPageModel, chosen: Include): Sizes {
  const withOnly = (part: Choice): number => bytes(runPageHtml(model, { ...NONE, [part]: true })) - bytes(runPageHtml(model, NONE));
  return {
    result: bytes(runPageHtml(model, NONE)),
    plan: withOnly("plan"),
    route: withOnly("route"),
    checks: withOnly("checks"),
    findings: withOnly("findings"),
    prompt: withOnly("prompt"),
    hidden: hiddenIn(runPageHtml(model, chosen)),
  };
}

export const commentOf = (model: RunPageModel, pull: number | null, saved: boolean, chosen: Include): string => runPageMarkdown(model, pull, saved, chosen);
