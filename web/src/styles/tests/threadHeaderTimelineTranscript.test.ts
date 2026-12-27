// @vitest-environment node
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const read = (path: string) =>
  readFileSync(join(process.cwd(), "src", path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

function rule(css: string, selector: string): string {
  const parts: string[] = [];
  for (const [, selectors = "", body = ""] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (selectors.split(",").map((p) => p.replace(/\s+/g, " ").trim()).includes(selector)) parts.push(body);
  }
  return parts.join(" ");
}

describe("Thread header, timeline, transcript, and composer UX fixes (UX-164, UX-185, UX-206, UX-450, UX-451)", () => {
  it("UX-164: exempts .queue-text.muted from the 2-line clamp and single-line clipping", () => {
    const composer = read("styles/composer.css");
    expect(composer).toMatch(/@container\s*\(max-width:\s*520px\)\s*\{[^}]*\.queue-text:not\(\.muted\)\s*\{[^}]*-webkit-line-clamp:\s*2;/s);
    const muted = rule(composer, ".queue-text.muted");
    expect(muted).toMatch(/white-space:\s*normal;/);
    expect(muted).toMatch(/overflow:\s*visible;/);
    expect(muted).toMatch(/overflow-wrap:\s*anywhere;/);
  });

  it("UX-185: allows thread .topbar, .crumbs, and trust marks to wrap without clipping", () => {
    const core = read("features/thread/styles/thread-core.css");
    expect(rule(core, ".thread-main > .topbar")).toMatch(/height:\s*auto;[\s\S]*min-height:\s*var\(--topbar-h\);[\s\S]*overflow:\s*visible;/);
    expect(rule(core, ".thread-main > .topbar .crumbs")).toMatch(/flex-wrap:\s*wrap;[\s\S]*overflow:\s*visible;/);
    expect(rule(core, ".page-sub")).toMatch(/flex-wrap:\s*wrap;[\s\S]*overflow:\s*visible;/);
    expect(rule(core, ".page-sub-item.thread-engine")).toMatch(/overflow:\s*visible;/);
    expect(rule(core, ".page-sub-item.thread-ran-on")).toMatch(/overflow:\s*visible;/);
    expect(core).toMatch(/@container\s*\(min-width:\s*600px\)\s*and\s*\(max-width:\s*720px\)\s*\{[^}]*\.thread-main\s*>\s*\.topbar\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(core).toMatch(/@media\s*\(max-width:\s*599px\)\s*\{[^}]*\.thread-main\s*>\s*\.topbar\s*\{[^}]*overflow:\s*hidden;/s);
  });

  it("UX-206: positions .transcript-engine-menu fixed with internal scrolling above the footer", () => {
    const menu = rule(read("features/thread/transcriptFile/transcriptFile.css"), ".transcript-engine-menu");
    expect(menu).toMatch(/position:\s*fixed;/);
    expect(menu).toMatch(/overflow-y:\s*auto;/);
    expect(menu).toMatch(/overscroll-behavior:\s*contain;/);
    expect(menu).not.toMatch(/position:\s*absolute;/);
  });

  it("UX-450: gives phone popup menus full viewport height, scroll padding, and scroll cue gradients", () => {
    expect(read("product/ui/styles/popovers-toasts.css")).toMatch(
      /@media\s*\(max-width:\s*640px\),\s*\(pointer:\s*coarse\)\s*\{[^}]*\.popup-menu\s*\{[^}]*max-height:\s*calc\(100dvh\s*-\s*16px\);[^}]*scroll-padding-block:\s*12px;/s,
    );
  });

  it("UX-451: lets stopped-task rows grow and wrap long descriptions cleanly", () => {
    const details = read("styles/detailsCard.css");
    const row = rule(details, ".stopped-row");
    expect(row).toMatch(/min-height:\s*26px;[\s\S]*height:\s*auto;/);
    expect(row).not.toMatch(/(?<!min-)height:\s*26px;/);
    const text = rule(details, ".stopped-text");
    expect(text).toMatch(/white-space:\s*normal;[\s\S]*overflow-wrap:\s*anywhere;/);
    expect(text).not.toMatch(/text-overflow:\s*ellipsis;/);
  });
});
