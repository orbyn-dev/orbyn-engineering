import { expect } from "vitest";

/**
 * A structural accessibility audit of one rendered screen, for jsdom: what a keyboard or a screen reader meets that does not
 * need layout. It returns the problems as plain sentences so a spec can assert the list is empty and a failure says what and where.
 */
const INTERACTIVE = "button, a[href], input:not([type='hidden']), select, textarea, [role='switch'], [role='tab'], [role='menuitem'], [role='checkbox'], [role='radio'], [role='combobox']";

const describeEl = (el: Element): string => `${el.tagName.toLowerCase()}${el.getAttribute("role") ? `[role=${el.getAttribute("role")}]` : ""}.${String(el.getAttribute("class") ?? "").split(" ")[0]} "${(el.textContent ?? "").trim().slice(0, 30)}"`;

const hidden = (el: Element): boolean => el.closest("[hidden], [aria-hidden='true']") !== null;

export function auditA11y(root: HTMLElement): string[] {
  const problems: string[] = [];
  for (const el of Array.from(root.querySelectorAll<HTMLElement>(INTERACTIVE))) {
    if (hidden(el)) continue;
    try {
      expect(el).toHaveAccessibleName();
    } catch {
      problems.push(`no accessible name: ${describeEl(el)}`);
    }
  }
  for (const el of Array.from(root.querySelectorAll<HTMLElement>("[tabindex]"))) {
    if (Number(el.getAttribute("tabindex")) > 0) problems.push(`positive tabindex: ${describeEl(el)}`);
  }
  const ids = new Map<string, number>();
  for (const el of Array.from(root.querySelectorAll("[id]"))) ids.set(el.id, (ids.get(el.id) ?? 0) + 1);
  for (const [id, count] of ids) if (count > 1) problems.push(`duplicate id "${id}" x${count}`);
  for (const attr of ["aria-labelledby", "aria-describedby", "aria-controls"]) {
    for (const el of Array.from(root.querySelectorAll(`[${attr}]`))) {
      for (const ref of String(el.getAttribute(attr)).split(/\s+/).filter(Boolean)) {
        if (!root.ownerDocument.getElementById(ref)) problems.push(`${attr}="${ref}" points at nothing: ${describeEl(el)}`);
      }
    }
  }
  for (const img of Array.from(root.querySelectorAll("img"))) {
    if (!img.hasAttribute("alt") && !hidden(img) && img.getAttribute("role") !== "presentation") problems.push(`img without alt: ${describeEl(img)}`);
  }
  let last = 0;
  for (const heading of Array.from(root.querySelectorAll("h1, h2, h3, h4, h5, h6, [role='heading']"))) {
    if (hidden(heading)) continue;
    const level = heading.hasAttribute("aria-level") ? Number(heading.getAttribute("aria-level")) : Number(/^h(\d)$/i.exec(heading.tagName)?.[1] ?? 0);
    if (last > 0 && level > last + 1) problems.push(`heading level jumps from ${last} to ${level}: ${describeEl(heading)}`);
    last = level;
  }
  for (const item of Array.from(root.querySelectorAll("[role='listitem']"))) {
    if (!item.closest("[role='list'], ul, ol")) problems.push(`listitem outside a list: ${describeEl(item)}`);
  }
  return problems;
}
