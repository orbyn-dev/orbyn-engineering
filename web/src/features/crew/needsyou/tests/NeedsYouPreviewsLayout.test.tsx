import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { installMockFetch } from "../../../../test-support";
import { UNAVAILABLE_REASON } from "../../autopilot/review/Parts";
import { Frame } from "../../shared/Frame";
import type { NeedsYouFrameId } from "../names";
import { NEEDSYOU_SCREENS } from "../screens";

const frameCss = readFileSync(join(process.cwd(), "src/features/crew/shared/frame.css"), "utf8");
const designCss = readFileSync(join(process.cwd(), "src/features/crew/shared/design.css"), "utf8");
const needsyouCss = readFileSync(join(process.cwd(), "src/features/crew/needsyou/needsyou.css"), "utf8");

interface CssRule { selector: string; body: string; media: string | null; index: number }

function splitTopLevel(input: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < input.length; i++) {
    if (input[i] === "(") depth++;
    else if (input[i] === ")" && depth > 0) depth--;
    else if (input[i] === "," && depth === 0) {
      parts.push(input.slice(start, i).trim());
      start = i + 1;
    }
  }
  parts.push(input.slice(start).trim());
  return parts;
}

function parseRules(raw: string): CssRule[] {
  const css = raw.replace(/\/\*[\s\S]*?\*\//g, "");
  const rules: CssRule[] = [];
  const walk = (chunk: string, offset: number, media: string | null) => {
    let i = 0;
    while (i < chunk.length) {
      const open = chunk.indexOf("{", i);
      if (open < 0) break;
      const header = chunk.slice(i, open).trim();
      let depth = 1;
      let j = open + 1;
      while (j < chunk.length && depth > 0) {
        if (chunk[j] === "{") depth++;
        else if (chunk[j] === "}") depth--;
        j++;
      }
      const inner = chunk.slice(open + 1, j - 1);
      if (header.startsWith("@media")) {
        walk(inner, offset + open + 1, header.slice(6).replace(/\s+/g, " ").trim());
      } else {
        for (const selector of splitTopLevel(header)) {
          rules.push({ selector, body: inner, media, index: offset + i });
        }
      }
      i = j;
    }
  };
  walk(css, 0, null);
  return rules;
}

const findRules = (rules: CssRule[], selector: string, media?: string | null) =>
  rules.filter((rule) => rule.selector === selector && (media === undefined || rule.media === media));

const FULL_PAGE_IDS = [
  "needsyou-inbox",
  "needsyou-inbox-off",
  "needsyou-approval",
  "needsyou-empty",
  "needsyou-many",
  "needsyou-demoted",
  "needsyou-stop",
  "needsyou-background",
  "needsyou-daily-budget-stop",
  "needsyou-daily-budget-stop-no-reset",
  "needsyou-source-error",
  "needsyou-live",
] as const satisfies readonly NeedsYouFrameId[];

const NARROW_PANEL_IDS = [
  "needsyou-narrow-panel",
  "needsyou-daily-budget-stop-narrow",
] as const satisfies readonly NeedsYouFrameId[];

describe("Needs You preview narrow layout (UX-747, UX-750)", () => {
  const frameRules = parseRules(frameCss);
  const designRules = parseRules(designCss);
  const needsyouRules = parseRules(needsyouCss);

  beforeEach(() => {
    installMockFetch();
  });

  it("clamps Frame panel width with min(320px, 100%) while preserving default and numeric widths", () => {
    const { container, rerender } = render(<Frame panel><div>panel body</div></Frame>);
    const panelFrame = container.querySelector(".cx-frame.cx-panel") as HTMLElement;
    expect(panelFrame.style.width).toBe("min(320px, 100%)");

    rerender(<Frame><div>default body</div></Frame>);
    const defaultFrame = container.querySelector(".cx-frame") as HTMLElement;
    expect(defaultFrame).not.toHaveClass("cx-panel");
    expect(defaultFrame.style.width).toBe("");

    rerender(<Frame width={640}><div>narrow window</div></Frame>);
    expect((container.querySelector(".cx-frame") as HTMLElement).style.width).toBe("min(640px, 100%)");
  });

  it.each(FULL_PAGE_IDS)("UX-747: %s renders selected Inbox, Report, and disabled Stop crew", (id) => {
    const Screen = NEEDSYOU_SCREENS[id];
    const { container } = render(<Screen />);

    const stopCrew = screen.getByRole("button", { name: "Stop crew" });
    expect(stopCrew).toBeDisabled();
    expect(stopCrew).toHaveAttribute("aria-description", UNAVAILABLE_REASON);

    const tabs = container.querySelector(".cx-cwtabs") as HTMLElement;
    const selected = tabs.querySelector('.cx-segx .cx-on[aria-current="true"]') as HTMLElement;
    expect(selected.textContent).toMatch(/^Inbox(?:\s*·\s*\d+)?$/);
    expect(within(tabs).getByText("Report")).toBeInTheDocument();
  });

  it("UX-747: wraps .cx-ph, .cx-cwtabs, .cx-segx, and orders @media (max-width:480px) after base .cx-cwpg>.cx-ph .cx-sub", () => {
    const ph = findRules(designRules, ".cx-ph", null).map((r) => r.body).join(";");
    expect(ph).toMatch(/flex-wrap:\s*wrap/);
    expect(ph).toMatch(/min-width:\s*0/);

    const phActs = findRules(designRules, ".cx-ph .cx-acts", null).map((r) => r.body).join(";");
    expect(phActs).toMatch(/flex-wrap:\s*wrap/);
    expect(phActs).toMatch(/max-width:\s*100%/);

    const cwtabs = findRules(designRules, ".cx-cwtabs", null).map((r) => r.body).join(";");
    expect(cwtabs).toMatch(/flex-wrap:\s*wrap/);
    expect(cwtabs).toMatch(/min-width:\s*0/);

    const cwtabsSeg = findRules(designRules, ".cx-cwtabs .cx-segx", null).map((r) => r.body).join(";");
    expect(cwtabsSeg).toMatch(/flex:\s*0 1 auto/);
    expect(cwtabsSeg).toMatch(/flex-wrap:\s*wrap/);
    expect(cwtabsSeg).toMatch(/max-width:\s*100%/);
    expect(cwtabsSeg).toMatch(/min-width:\s*0/);

    const baseSub = findRules(designRules, ".cx-cwpg>.cx-ph .cx-sub", null).at(-1)!;
    const narrowSub = findRules(designRules, ".cx-cwpg>.cx-ph .cx-sub", "(max-width:480px)").at(-1)!;
    expect(narrowSub.index).toBeGreaterThan(baseSub.index);
    expect(narrowSub.body).toMatch(/flex:\s*1 1 100%/);
    expect(narrowSub.body).toMatch(/white-space:\s*normal/);
    expect(narrowSub.body).toMatch(/overflow-wrap:\s*anywhere/);

    const narrowPh = findRules(designRules, ".cx-ph", "(max-width:480px)").map((r) => r.body).join(";");
    expect(narrowPh).toMatch(/padding:\s*16px 12px 6px/);

    const narrowEnd = findRules(designRules, ".cx-cwtabs .cx-end", "(max-width:480px)").map((r) => r.body).join(";");
    expect(narrowEnd).toMatch(/flex:\s*1 1 100%/);
    expect(narrowEnd).toMatch(/white-space:\s*normal/);
    expect(narrowEnd).toMatch(/overflow-wrap:\s*anywhere/);
    expect(narrowEnd).toMatch(/text-align:\s*left/);
  });

  it.each(NARROW_PANEL_IDS)("UX-750: %s clamps panel width to min(320px, 100%) and keeps cards and controls inert", (id) => {
    const Screen = NEEDSYOU_SCREENS[id];
    const { container } = render(<Screen />);

    const panel = container.querySelector(".cx-frame.cx-panel") as HTMLElement;
    expect(panel.style.width).toBe("min(320px, 100%)");
    expect(within(panel).getByText("Crew")).toBeInTheDocument();
    expect(within(panel).getByText("Preview")).toBeInTheDocument();
    expect(within(panel).getByRole("button", { name: "Open in Crew" })).toBeDisabled();
    expect(panel.querySelectorAll(".ny-cards .ny-card").length).toBeGreaterThan(0);

    if (id === "needsyou-daily-budget-stop-narrow") {
      expect(panel.querySelectorAll(".ny-card .ny-status-pill").length).toBeGreaterThan(0);
      expect(within(panel).getByText(/daily budget: 3 of its 2 turns today/i)).toBeInTheDocument();
      expect(within(panel).getByText(/resets at 2026-11-08T00:00:00\+01:00/i)).toBeInTheDocument();
    }
  });

  it("UX-750: wraps panel stage, header, and card copy without regressing var(--hit) or needsyou-budget", () => {
    const stage = findRules(frameRules, ".cx-stage", null).map((r) => r.body).join(";");
    expect(stage).toMatch(/width:\s*100%/);
    expect(stage).toMatch(/max-width:\s*100%/);
    expect(stage).toMatch(/min-width:\s*0/);

    const panel = findRules(frameRules, ".cx-frame.cx-panel", null).map((r) => r.body).join(";");
    expect(panel).toMatch(/width:\s*min\(320px,\s*100%\)/);
    expect(panel).toMatch(/max-width:\s*320px/);
    expect(panel).toMatch(/min-width:\s*0/);

    const ptabs = findRules(designRules, ".cx-ptabs.cx-btabs.cx-ico", null).map((r) => r.body).join(";");
    expect(ptabs).toMatch(/flex-wrap:\s*wrap/);
    expect(ptabs).toMatch(/min-width:\s*0/);

    const phd2 = findRules(designRules, ".cx-phd2", null).map((r) => r.body).join(";");
    expect(phd2).toMatch(/flex-wrap:\s*wrap/);
    expect(phd2).toMatch(/height:\s*auto/);
    expect(phd2).toMatch(/min-height:\s*36px/);

    const phaAction = findRules(designRules, ".cx-phd2 .cx-pha :is(.cx-ghost,.btn)", null).map((r) => r.body).join(";");
    expect(phaAction).toMatch(/white-space:\s*normal/);
    expect(phaAction).toMatch(/height:\s*auto/);
    expect(phaAction).not.toMatch(/min-height:/);
    expect(findRules(designRules, ".cx-phd2 .cx-pha :is(button,.cx-ghost,.btn)", null)).toHaveLength(0);

    const pseg = findRules(designRules, ".cx-cwpseg .cx-segx", null).map((r) => r.body).join(";");
    expect(pseg).toMatch(/flex-wrap:\s*wrap/);
    expect(pseg).toMatch(/max-width:\s*100%/);

    const pill = findRules(needsyouRules, ".ny-card-head .ny-status-pill", null).map((r) => r.body).join(";");
    expect(pill).toMatch(/white-space:\s*normal/);
    expect(pill).toMatch(/overflow-wrap:\s*anywhere/);

    const cardTitle = findRules(needsyouRules, ".ny-card .ny-t", null).map((r) => r.body).join(";");
    expect(cardTitle).toMatch(/max-width:\s*100%/);
    expect(cardTitle).toMatch(/overflow-wrap:\s*anywhere/);

    const cardLine = findRules(needsyouRules, ".ny-card .ny-ln", null).map((r) => r.body).join(";");
    expect(cardLine).toMatch(/max-width:\s*100%/);
    expect(cardLine).toMatch(/overflow-wrap:\s*anywhere/);

    const cardBtn = findRules(needsyouRules, ".ny-card .ny-ca > :is(button, a)", null).map((r) => r.body).join(";");
    expect(cardBtn).toMatch(/white-space:\s*normal/);
    expect(cardBtn).toMatch(/overflow-wrap:\s*anywhere/);
    expect(cardBtn).not.toMatch(/min-height:/);

    const mobileBtn = findRules(needsyouRules, ".ny-ca .btn", "(max-width: 640px), (pointer: coarse)").map((r) => r.body).join(";");
    expect(mobileBtn).toMatch(/min-height:\s*var\(--hit\)/);

    const Budget = NEEDSYOU_SCREENS["needsyou-budget"];
    const { container } = render(<Budget />);
    const budgetFrame = container.querySelector(".cx-frame") as HTMLElement;
    expect(budgetFrame).not.toHaveClass("cx-panel");
    expect(budgetFrame.style.width).toBe("");
    expect(within(budgetFrame).getByRole("table", { name: "How the inbox is ranked" })).toBeInTheDocument();
  });
});
