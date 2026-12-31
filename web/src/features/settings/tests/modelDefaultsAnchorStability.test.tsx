import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRoute } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { SettingsPage } from "../SettingsPage";

const CSS_FILES = [
  "src/features/settings/styles/settings-page.css",
  "src/features/settings/styles/design-layout.css",
  "src/features/settings/styles/design-controls.css",
  "src/features/settings/styles/design-sections.css",
  "src/features/settings/styles/design-pages.css",
  "src/features/settings/providers/workspace/providerAreas.css",
  "src/features/settings/harness/orbynHarness.css",
] as const;

interface CssRuleEntry {
  selector: string;
  specificity: [number, number, number];
  order: number;
  declarations: Record<string, string>;
}

const stripComments = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");

/** Expand logical inline/block shorthands so cascade checks measure horizontal and vertical box deltas. */
function parseDeclarations(body: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const raw of body.split(";")) {
    const colon = raw.indexOf(":");
    if (colon <= 0) continue;
    const prop = raw.slice(0, colon).trim().toLowerCase();
    const val = raw.slice(colon + 1).trim();
    if (prop === "margin-inline") {
      out["margin-left"] = val;
      out["margin-right"] = val;
    } else if (prop === "padding-inline") {
      out["padding-left"] = val;
      out["padding-right"] = val;
    } else if (prop === "padding-block") {
      out["padding-top"] = val;
      out["padding-bottom"] = val;
    } else if (prop === "margin-block") {
      out["margin-top"] = val;
      out["margin-bottom"] = val;
    } else if (prop === "padding" || prop === "margin") {
      const parts = val.split(/\s+/);
      const [top, right = top, bottom = top, left = right] = parts;
      out[`${prop}-top`] = top!;
      out[`${prop}-right`] = right!;
      out[`${prop}-bottom`] = bottom!;
      out[`${prop}-left`] = left!;
    } else {
      out[prop] = val;
    }
  }
  return out;
}

function specificityOf(selector: string): [number, number, number] {
  const cleaned = selector.replace(/::?[a-zA-Z-]+(\([^)]*\))?/g, (m) => (m.startsWith("::") ? " E" : " .c"));
  const ids = (cleaned.match(/#[a-zA-Z0-9_-]+/g) ?? []).length;
  const attrsAndClasses = (cleaned.match(/(\.[a-zA-Z0-9_-]+|\[[^\]]+\])/g) ?? []).length;
  const tags = (cleaned.replace(/#[a-zA-Z0-9_-]+|\.[a-zA-Z0-9_-]+|\[[^\]]+\]/g, " ").match(/\b[a-zA-Z][a-zA-Z0-9-]*\b/g) ?? []).length;
  return [ids, attrsAndClasses, tags];
}

function matchesAtRule(header: string, width: number): boolean {
  if (header.startsWith("@keyframes")) return false;
  const maxWidth = /\(max-width:\s*(\d+(?:\.\d+)?)px\)/.exec(header);
  if (maxWidth) return width <= Number(maxWidth[1]);
  const minWidth = /\(min-width:\s*(\d+(?:\.\d+)?)px\)/.exec(header);
  if (minWidth) return width >= Number(minWidth[1]);
  return false;
}

function collectRulesFromCss(css: string, width: number, state: { order: number }, out: CssRuleEntry[]) {
  let i = 0;
  while (i < css.length) {
    const open = css.indexOf("{", i);
    if (open === -1) break;
    const header = css.slice(i, open).trim();
    let depth = 1;
    let cursor = open + 1;
    while (cursor < css.length && depth > 0) {
      if (css[cursor] === "{") depth += 1;
      else if (css[cursor] === "}") depth -= 1;
      cursor += 1;
    }
    const body = css.slice(open + 1, cursor - 1);
    i = cursor;
    if (!header) continue;
    if (header.startsWith("@")) {
      if (matchesAtRule(header, width)) collectRulesFromCss(body, width, state, out);
      continue;
    }
    const declarations = parseDeclarations(body);
    for (const part of header.split(",")) {
      const selector = part.trim();
      if (!selector) continue;
      out.push({ selector, specificity: specificityOf(selector), order: state.order++, declarations });
    }
  }
}

function loadSettingsRules(width: number): CssRuleEntry[] {
  const out: CssRuleEntry[] = [];
  const state = { order: 0 };
  for (const rel of CSS_FILES) {
    collectRulesFromCss(stripComments(readFileSync(join(process.cwd(), rel), "utf8")), width, state, out);
  }
  return out;
}

function resolveCascade(element: HTMLElement, rules: readonly CssRuleEntry[]): Record<string, string> {
  const matched = rules.filter((entry) => {
    try {
      return element.matches(entry.selector);
    } catch {
      return false;
    }
  });
  matched.sort((a, b) =>
    (a.specificity[0] - b.specificity[0])
    || (a.specificity[1] - b.specificity[1])
    || (a.specificity[2] - b.specificity[2])
    || (a.order - b.order));
  const computed: Record<string, string> = {};
  for (const entry of matched) Object.assign(computed, entry.declarations);
  return computed;
}

const pxValue = (value: string | undefined) => Number.parseFloat(value ?? "0") || 0;

function RoutedSettings() {
  const route = useRoute();
  return (
    <SettingsPage
      section={route.name === "settings" ? route.section : "providers"}
      row={route.name === "settings" ? route.row : undefined}
      onClose={() => undefined}
    />
  );
}

function stubPageWidth(width: number) {
  class StubResizeObserver {
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(target: Element) {
      if (target.classList.contains("settings-page")) {
        this.cb([{ target, contentRect: { width } } as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
    }
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", StubResizeObserver);
}

beforeEach(async () => {
  installMockFetch();
  await useWorkspace.getState().refreshEngines();
  vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
  window.location.hash = "#/settings/providers/default-model";
});

afterEach(() => {
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-input");
  document.documentElement.style.removeProperty("zoom");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("UX-718: Model defaults anchor reveal and trigger stability", () => {
  it.each([
    { label: "pointer-first 390px light UI16", order: "pointer", width: 390, theme: "light", zoom: "" },
    { label: "keyboard-first 390px dark UI18", order: "keyboard", width: 390, theme: "dark", zoom: "1.125" },
    { label: "keyboard-first 899px dim UI20", order: "keyboard", width: 899, theme: "dim", zoom: "1.25" },
    { label: "pointer-first 1360px light UI14", order: "pointer", width: 1360, theme: "light", zoom: "0.875" },
  ] as const)("keeps zero inline/block box shift and preserves focus & value ($label)", async ({ order, width, theme, zoom }) => {
    stubPageWidth(width);
    document.documentElement.setAttribute("data-theme", theme);
    if (zoom) document.documentElement.style.setProperty("zoom", zoom);

    const rules = loadSettingsRules(width);
    const user = userEvent.setup();
    render(<RoutedSettings />);

    const row = await waitFor(() => {
      const candidate = document.getElementById("projects-default-model");
      expect(candidate).not.toBeNull();
      expect(candidate).toHaveAttribute("data-anchored", "true");
      return candidate!;
    });

    expect(row).toHaveFocus();
    const trigger = row.querySelector<HTMLButtonElement>("[data-model-trigger]");
    expect(trigger).not.toBeNull();
    const initialValue = trigger!.textContent?.trim();
    expect(initialValue).toBeTruthy();

    const anchoredBox = resolveCascade(row, rules);
    expect(anchoredBox["box-shadow"]).toContain("2px var(--color-blueSolid)");
    expect(anchoredBox["background"]).toBe("var(--color-selected)");
    expect(anchoredBox["outline"]).toBe("none");

    const anchoredLeftOffset = pxValue(anchoredBox["margin-left"]) + pxValue(anchoredBox["padding-left"]);
    const anchoredRightOffset = pxValue(anchoredBox["margin-right"]) + pxValue(anchoredBox["padding-right"]);

    if (order === "pointer") {
      await user.click(trigger!);
    } else {
      trigger!.focus();
      await user.keyboard("{Enter}");
    }

    await waitFor(() => expect(row).not.toHaveAttribute("data-anchored"));
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();

    const clearedBox = resolveCascade(row, rules);
    const clearedLeftOffset = pxValue(clearedBox["margin-left"]) + pxValue(clearedBox["padding-left"]);
    const clearedRightOffset = pxValue(clearedBox["margin-right"]) + pxValue(clearedBox["padding-right"]);

    expect(clearedLeftOffset - anchoredLeftOffset).toBe(0);
    expect(clearedRightOffset - anchoredRightOffset).toBe(0);
    expect(pxValue(clearedBox["padding-top"])).toBe(pxValue(anchoredBox["padding-top"]));
    expect(pxValue(clearedBox["padding-bottom"])).toBe(pxValue(anchoredBox["padding-bottom"]));
    expect(pxValue(clearedBox["margin-top"])).toBe(pxValue(anchoredBox["margin-top"]));
    expect(pxValue(clearedBox["margin-bottom"])).toBe(pxValue(anchoredBox["margin-bottom"]));

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull());
    expect(trigger).toHaveFocus();
    expect(trigger!.textContent?.trim()).toBe(initialValue);

    await user.keyboard("{Enter}");
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull());
    expect(trigger).toHaveFocus();
    expect(trigger!.textContent?.trim()).toBe(initialValue);
  });

  it("keeps Harness status card padding stable across wide and narrow widths when #harness-status anchor clears", async () => {
    window.location.hash = "#/settings/providers/harness-default-model";
    const user = userEvent.setup();
    render(<RoutedSettings />);

    const card = await waitFor(() => {
      const candidate = document.getElementById("harness-status");
      expect(candidate).not.toBeNull();
      expect(candidate).toHaveAttribute("data-anchored", "true");
      return candidate!;
    });

    for (const [width, expectedPadX] of [[1360, 18], [390, 14]] as const) {
      const rules = loadSettingsRules(width);
      card.setAttribute("data-anchored", "true");
      const anchoredBox = resolveCascade(card, rules);
      expect(anchoredBox["box-shadow"]).toContain("2px var(--color-blueSolid)");
      expect(pxValue(anchoredBox["margin-left"])).toBe(0);
      expect(pxValue(anchoredBox["padding-left"])).toBe(expectedPadX);

      card.removeAttribute("data-anchored");
      const clearedBox = resolveCascade(card, rules);
      expect(pxValue(clearedBox["margin-left"]) - pxValue(anchoredBox["margin-left"])).toBe(0);
      expect(pxValue(clearedBox["padding-left"]) - pxValue(anchoredBox["padding-left"])).toBe(0);
      expect(pxValue(clearedBox["padding-right"]) - pxValue(anchoredBox["padding-right"])).toBe(0);
    }

    card.setAttribute("data-anchored", "true");
    await user.keyboard("{Tab}");
    await waitFor(() => expect(card).not.toHaveAttribute("data-anchored"));
  });
});
