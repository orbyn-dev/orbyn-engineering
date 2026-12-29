import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * Target size (WCAG 2.2 AA 2.5.8): the inline controls the 640 px window sweep found outside the Settings and crew
 * stylesheets were 18 to 20 px tall. They get the same 24 px inline box the crew links have. jsdom applies no stylesheet,
 * so each rule is read from its source, the way designTargetSize.test.ts and settingsTargetSize.test.ts read theirs.
 */
const WCAG_MINIMUM_PX = 24;

const read = (path: string) => readFileSync(join(process.cwd(), "src", path), "utf8");

const tokens = read("styles/tokens.css");

/** A px token from tokens.css. */
function tokenPx(name: string): number {
  const found = new RegExp(`--${name}:\\s*(\\d+(?:\\.\\d+)?)px`).exec(tokens)?.[1];
  if (found === undefined) throw new Error(`--${name} is not a pixel token`);
  return Number(found);
}

/** The declaration bodies of every rule whose selector list names `selector` exactly, comments removed. */
function bodies(css: string, selector: string): string[] {
  return Array.from(css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g))
    .filter(([, group = ""]) => group.split(",").some((part) => part.replace(/\s+/g, " ").trim() === selector))
    .map(([, , body = ""]) => body);
}

/** The min-height a body asks for in px, a literal or through the tokens.css value behind `var(--token)`. */
function minimumPx(body: string, where: string): number {
  const value = /(?:^|;)\s*min-height:\s*([^;]+)/.exec(body)?.[1]?.trim();
  expect(value, `${where} needs min-height`).toBeDefined();
  const literal = /^(\d+(?:\.\d+)?)px$/.exec(value ?? "")?.[1];
  if (literal !== undefined) return Number(literal);
  const token = /^var\(--([\w-]+)\)$/.exec(value ?? "")?.[1];
  if (token !== undefined) return tokenPx(token);
  throw new Error(`${where}'s min-height ${String(value)} is not a size this test can read`);
}

/**
 * The inline targets the sweep found, with the file whose rule sizes each. The Tasks page draws the Settings section's
 * table outside .settings-page, so its rule takes the same hit token instead of the inline box the text links use.
 */
const INLINE_TARGETS = [
  { path: "styles/model-picker.css", selector: ".hero-link", inline: true, what: "the home heading's way out of a project" },
  { path: "styles/composer.css", selector: ".context-action", inline: true, what: "the composer's checkout, repositories and permission links" },
  { path: "features/settings/ScheduledTasks.css", selector: ".tasks-page .set-link", inline: false, what: "a task's name on the Tasks page" },
  { path: "features/usage/usage.css", selector: ".usage-table .text-action", inline: true, what: "the usage table's Set price link" },
  { path: "features/usage/usage.css", selector: ".usage-tab-link", inline: true, what: "the usage reading cross-links" },
  { path: "features/usage/usage.css", selector: ".usage-coverage-toggle", inline: true, what: "the usage coverage toggle" },
  { path: "features/plugins/ui/plugins.css", selector: ".plugin-alias-banner a", inline: true, what: "the legacy settings alias banner link" },
  { path: "styles/thread-overlays.css", selector: ".diff-count", inline: true, what: "the changed-files toggle in the transcript" },
  { path: "features/workspace/sidebar/styles/sidebar-layout.css", selector: ".row-action", inline: true, what: "the sidebar thread row Snooze and Settle hover actions" },
  { path: "styles/tools.css", selector: ".tg-toggle", inline: true, what: "the Tools panel group disclosure buttons" },
  { path: "styles/tools.css", selector: ".tg-open-skills", inline: true, what: "the Tools panel Open Skills link" },
  { path: "styles/tools.css", selector: ".tg-link", inline: true, what: "the Tools panel inline status links" },
  { path: "styles/tools.css", selector: ".tg-footlink", inline: true, what: "the Tools panel footer settings link" },
  { path: "features/panels/diff/styles/changes-actions.css", selector: ".linkish", inline: true, what: "the Changes diff inline scope link" },
  { path: "product/diff/diffPatch.css", selector: ".gut", inline: true, what: "the Changes diff line gutter button" },
] as const;

describe("the inline controls' target size", () => {
  it.each(INLINE_TARGETS)("sizes $what at or above the WCAG minimum", ({ path, selector, what }) => {
    const rules = bodies(read(path), selector).filter((body) => /(?:^|;)\s*min-height:/.test(body));
    expect(rules, `${path}: ${selector} (the ${what}) needs a min-height`).not.toHaveLength(0);
    for (const body of rules) expect(minimumPx(body, `${path}: ${selector}`)).toBeGreaterThanOrEqual(WCAG_MINIMUM_PX);
  });

  it.each(INLINE_TARGETS.filter((one) => one.inline))(
    "keeps $what inline and centres its label in the taller box",
    ({ path, selector }) => {
      const sized = bodies(read(path), selector).filter((body) => body.includes("min-height"));
      expect(sized).not.toHaveLength(0);
      const body = sized.join(";");
      expect(body, `${path}: ${selector} needs display: inline-flex`).toMatch(/(?:^|;)\s*display:\s*inline-flex/);
      expect(body, `${path}: ${selector} needs align-items: center`).toMatch(/(?:^|;)\s*align-items:\s*center/);
    },
  );

  it("sizes sidebar thread row hover actions at 24x24", () => {
    const body = bodies(read("features/workspace/sidebar/styles/sidebar-layout.css"), ".row-action").join(";");
    expect(body).toMatch(/(?:^|;)\s*width:\s*24px\b/);
    expect(body).toMatch(/(?:^|;)\s*height:\s*24px\b/);
    expect(body).toMatch(/(?:^|;)\s*min-width:\s*24px\b/);
    expect(body).toMatch(/(?:^|;)\s*min-height:\s*24px\b/);
  });
});

describe("standalone controls' 24px hit target minimum", () => {
  it("keeps the cited standalone controls at the 24px hit target minimum", () => {
    const checks: [string, RegExp][] = [
      ["ui/native/native.css", /\.native-toggle-track \{[^}]*height:\s*24px;/s],
      ["features/thread/styles/thread-core.css", /\.text-action \{[^}]*min-width:\s*24px;[^}]*min-height:\s*24px;/s],
      ["features/settings/ProviderInstances.css", /\.inst-chip-remove \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
      ["styles/thread-panels.css", /\.surface-tab \.icon-btn \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
      ["features/pulls/pulls.css", /\.pull-slot \{[^}]*height:\s*24px;/s],
      ["features/pulls/pulls.css", /\.pull-skel-circles i \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
      ["features/pulls/pulls.css", /\.pull-mine\[data-tone="act"\] \{[^}]*height:\s*24px;/s],
      ["features/pulls/pulls.css", /\.pull-av \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
      ["features/pulls/pullsToolbar.css", /\.pulls-x \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
      ["features/pulls/pullsToolbar.css", /\.pulls-clear \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
      ["styles/panelStrip.css", /\.ctx-tab-close \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
    ];
    for (const [path, pattern] of checks) expect(read(path), path).toMatch(pattern);
  });

  it("keeps button.review-path inline-block for RTL ellipsis while sizing interactive and coarse targets", () => {
    const reviewCss = read("styles/review.css");
    expect(reviewCss).toMatch(/\.review-path\s*\{[^}]*display:\s*inline-block;/s);
    expect(reviewCss).toMatch(/button\.review-path\s*\{[^}]*min-height:\s*24px;/s);
    expect(reviewCss).toMatch(/@media \(max-width:\s*640px\),\s*\(pointer:\s*coarse\)\s*\{[^}]*button\.review-path,\s*\.review-disclosure\s*\{\s*min-height:\s*44px;\s*\}/s);

    const terminalCss = read("features/ide/terminal/CodeTerminal.css");
    const terminalCoarse = terminalCss.slice(terminalCss.lastIndexOf("@media (max-width: 640px), (pointer: coarse)"));
    expect(terminalCoarse).toMatch(/\.code-pty-head\s*\{[^}]*height:\s*48px;[^}]*min-height:\s*48px;/s);
    expect(terminalCoarse).toMatch(/\.code-pty-tab\s*\{[^}]*height:\s*44px;/s);
    expect(terminalCoarse).toMatch(/\.code-pty-tab\[data-selected\]\s*\{[^}]*height:\s*45px;/s);
    expect(terminalCoarse).toMatch(/\.code-pty-tab-close\s*\{[^}]*width:\s*44px;\s*height:\s*44px;/s);

    const composerBarCss = read("features/thread/composer/composerBar.css");
    const composerCoarse = composerBarCss.slice(composerBarCss.lastIndexOf("@media (max-width: 640px), (pointer: coarse)"));
    expect(composerCoarse).toMatch(/\.composer-pill-btn\s*\{[^}]*width:\s*44px;\s*height:\s*44px;/s);
    expect(composerCoarse).toMatch(/\.composer-pill-row \.composer-model-chip,\s*\.composer-bar \.composer-control\s*\{[^}]*min-height:\s*44px;/s);
    expect(composerCoarse).toMatch(/\.composer-pill \.send-btn,\s*\.composer-bar \.send-btn\s*\{[^}]*width:\s*44px;\s*height:\s*44px;/s);
    expect(composerCoarse).toMatch(/\.composer-plus-chief \.crew-tseg-btn\s*\{[^}]*min-height:\s*44px;/s);

    const voiceCss = read("features/voice/ui/voiceDuplex.css");
    const voiceCoarse = voiceCss.slice(voiceCss.lastIndexOf("@media (max-width: 640px), (pointer: coarse)"));
    expect(voiceCoarse).toMatch(/\.dictate-mic-btn,\s*:is\(\.composer-pill,\s*\.composer-bar\) \.voice-start-btn\s*\{[^}]*width:\s*44px;\s*height:\s*44px;/s);

    const shellCss = read("styles/shell.css");
    expect(shellCss).toMatch(/\.shell\s*\{[^}]*--tbi-size:\s*28px;/s);
    expect(shellCss).toMatch(/--bar-lead:\s*calc\([^)]*var\(--tbi-size,\s*28px\)/);
    expect(shellCss).toMatch(/@media \(max-width:\s*640px\),\s*\(pointer:\s*coarse\)\s*\{[^}]*\.shell\s*\{\s*--tbi-size:\s*44px;\s*\}\s*\.tbi\s*\{\s*width:\s*44px;\s*height:\s*44px;\s*\}\s*\}/s);

    const composerCss = read("styles/composer.css");
    expect(composerCss).toMatch(/\.attachment-strip \.photo-retry\s*\{[^}]*width:\s*24px;\s*height:\s*24px;/s);
    expect(composerCss).toMatch(/\.attachment-strip li > button\s*\{[^}]*width:\s*24px;\s*height:\s*24px;/s);
    expect(composerCss).toMatch(/\.context-chips button\s*\{[^}]*min-width:\s*24px;\s*min-height:\s*24px;/s);
    expect(composerCss).toMatch(/\.composer-codebar select\s*\{[^}]*min-height:\s*24px;/s);
    const composerCssCoarse = composerCss.slice(composerCss.lastIndexOf("@media (max-width: 640px), (pointer: coarse)"));
    expect(composerCssCoarse).toMatch(/\.attachment-strip button,\s*\.attachment-strip \.photo-retry,\s*\.context-chips button,\s*\.composer-codebar select,\s*\.context-action\s*\{[^}]*min-width:\s*44px;\s*min-height:\s*44px;/s);
  });

  it("raises mobile panel strip and terminal header targets to 44px (--hit) without ::after overflow", () => {
    const strip = read("styles/panelStrip.css").replace(/\/\*[\s\S]*?\*\//g, "");
    const tabs = read("styles/panelTabs.css").replace(/\/\*[\s\S]*?\*\//g, "");
    const stripMobile = [...strip.matchAll(/@media \(max-width: 640px\), \(pointer: coarse\)\s*\{([\s\S]*?)\n\}/g)].map((m) => m[1] ?? "").join("\n");
    const tabsMobile = [...tabs.matchAll(/@media \(max-width: 640px\), \(pointer: coarse\)\s*\{([\s\S]*?)\n\}/g)].map((m) => m[1] ?? "").join("\n");

    expect(stripMobile).not.toMatch(/::after/);
    expect(tabsMobile).not.toMatch(/::after/);
    expect(stripMobile).toMatch(/\.ctx-strip\s*\{[^}]*border-bottom:\s*0;[^}]*box-shadow:\s*inset 0 -1px var\(--color-divider\);/s);
    expect(stripMobile).toMatch(/\.ctx-tab-close\s*\{[^}]*width:\s*var\(--hit\);[^}]*height:\s*var\(--hit\);[^}]*min-width:\s*var\(--hit\);[^}]*min-height:\s*var\(--hit\);/s);
    expect(stripMobile).toMatch(/\.ctx-add,\s*\.ctx-end \.icon-btn\s*\{[^}]*width:\s*var\(--hit\);[^}]*height:\s*var\(--hit\);[^}]*min-width:\s*var\(--hit\);[^}]*min-height:\s*var\(--hit\);/s);
    expect(stripMobile).toMatch(/\.ctx-add-attn\s*\{/);
    expect(stripMobile).not.toMatch(/\.ctx-more/);
    expect(stripMobile).toMatch(/\.context \.term-head\[data-panel-host="true"\]\s*\{[^}]*min-height:\s*var\(--hit\);[^}]*height:\s*auto;/s);
    expect(tabsMobile).toMatch(/\.term-head\s*\{[^}]*min-height:\s*var\(--hit\);[^}]*height:\s*auto;/s);
    expect(tabsMobile).toMatch(/\.padd\.icon-btn,\s*\.term-head \.icon-btn,\s*\.term-search \.icon-btn\s*\{[^}]*width:\s*var\(--hit\);[^}]*height:\s*var\(--hit\);[^}]*min-width:\s*var\(--hit\);[^}]*min-height:\s*var\(--hit\);/s);
    expect(tabsMobile).toMatch(/\.terminal-tab-frame:has\(\.ptab\)\s*\{\s*flex:\s*1 0 calc\(100% - var\(--hit\) - 8px\);\s*\}/);
    expect(tabsMobile).toMatch(/\.ptab:not\(\[data-selected\]\)\s*\{\s*flex:\s*0 0 var\(--hit\);\s*min-width:\s*var\(--hit\);\s*\}/);

    const workflow = read("features/panels/strip/panelWorkflow.css").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(workflow).not.toMatch(/\.ctx-more/);
  });

  it("UX-192: lets a sole open panel tab use available strip width without early truncation", () => {
    const strip = read("styles/panelStrip.css").replace(/\/\*[\s\S]*?\*\//g, "");
    const soleTab = /\.ctx-tabs\s*>\s*\.ctx-tab:only-of-type\s*\{([^}]*)\}/.exec(strip)?.[1] ?? "";
    expect(soleTab).toMatch(/flex:\s*0 1 auto;/);
    expect(soleTab).toMatch(/max-width:\s*100%;/);
    expect(soleTab).toMatch(/container-type:\s*normal;/);
  });

  it("UX-309: wraps command block actions onto a second row on narrow drawers and hides .cb-new-tab under 480px", () => {
    const cb = read("styles/commandBlocks.css").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(cb).toMatch(/@container cb \(width < 480px\)\s*\{[\s\S]*?\.cb-fold,\s*\.cb-new-tab\s*\{\s*display:\s*none;\s*\}/);
    expect(cb).toMatch(/@container cb \(width < 360px\)\s*\{[\s\S]*?\.cb-head\s*\{[^}]*flex-wrap:\s*wrap;[^}]*height:\s*auto;/);
    expect(cb).toMatch(/@media \(max-width:\s*520px\)\s*\{[\s\S]*?\.cb-head\s*\{[^}]*flex-wrap:\s*wrap;[^}]*height:\s*auto;[\s\S]*?\.cb-acts\s*\{[^}]*flex:\s*1 0 100%;/);
  });

  it("UX-473 & UX-485: wraps thread error actions below short messages and keeps SubagentBar autonomy note on one phrase", () => {
    const overlays = read("styles/thread-overlays.css").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(overlays).toMatch(/\.thread-error > span\s*\{[^}]*flex:\s*1 1 min\(16rem,\s*calc\(100% - 28px\)\);[^}]*min-width:\s*0;/);
    expect(overlays).toMatch(/\.thread-error-actions\s*\{[^}]*display:\s*inline-flex;[^}]*flex-wrap:\s*wrap;[^}]*margin-left:\s*auto;/);
    expect(overlays).toMatch(/\.subagent-bar\s*\{[^}]*flex-wrap:\s*wrap;/);
    expect(overlays).toMatch(/\.subagent-bar-note\s*\{[^}]*white-space:\s*nowrap;/);
  });
});
