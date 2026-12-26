// @vitest-environment node
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const read = (path: string) =>
  readFileSync(join(process.cwd(), "src", path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

function rule(css: string, selector: string): string {
  const parts: string[] = [];
  for (const [, selectors = "", body = ""] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (
      selectors
        .split(",")
        .map((part) => part.replace(/\s+/g, " ").trim())
        .includes(selector)
    ) {
      parts.push(body);
    }
  }
  return parts.join(" ");
}

describe("fluid full-width workspace layouts (UX-045, UX-059, UX-062, UX-065)", () => {
  it("UX-045: keeps Crew Team, Activity, Inbox, and NextGen destinations flush-left and full-width", () => {
    const projectCrew = read("features/crew/home/styles/projectCrew.css");
    const nextgen = read("features/crew/nextgen/nextgen.css");

    expect(projectCrew).not.toMatch(/max-width:\s*1040px/);
    expect(projectCrew).not.toMatch(/align-self:\s*center/);
    expect(rule(projectCrew, ".project-crew .ch-header")).toMatch(/padding:\s*8px 32px;/);
    const crewBody = rule(projectCrew, ".project-crew .ch-body");
    expect(crewBody).toMatch(/width:\s*100%;/);
    expect(crewBody).toMatch(/max-width:\s*none;/);
    expect(crewBody).toMatch(/padding:\s*24px 32px 48px;/);

    const dest = rule(nextgen, ".cng-dest");
    expect(dest).toMatch(/width:\s*100%;/);
    expect(dest).toMatch(/max-width:\s*none;/);
    expect(dest).not.toMatch(/880px|margin:\s*0 auto/);
  });

  it("UX-059: centers all Settings sections on one responsive canvas and keeps Effort untruncated", () => {
    const settingsPage = read("features/settings/styles/settings-page.css");
    const settingsExtras = read("features/settings/styles/settings-extras.css");
    const providerWs = read("features/settings/providers/workspace/providerWorkspace.css");
    const crewSettings = read("features/crew/settings/crewSettings.css");

    expect(settingsPage).not.toContain("--settings-column");
    expect(providerWs).not.toContain("--settings-column");

    expect(rule(settingsPage, ".settings-main")).toMatch(/--settings-width:\s*984px;/);
    const head = rule(settingsPage, ".settings-head");
    expect(head).toMatch(/width:\s*100%;/);
    expect(head).toMatch(/max-width:\s*var\(--settings-width\);/);
    expect(head).toMatch(/margin-inline:\s*auto;/);
    expect(head).toMatch(/padding:\s*8px 32px 6px;/);
    expect(settingsPage).toMatch(/\.shell:has\(>\s*\.titlebar\[data-nav="shown"\]\[data-bar="float"\]\)\s+\.settings-page\s+\.settings-head\s*\{[^}]*padding-right:\s*max\(32px,\s*calc\(var\(--bar-end-w,\s*0px\)\s*\+\s*14px\s*\+\s*12px\)\);/s);
    expect(settingsExtras).toMatch(/\.shell:has\(>\s*\.titlebar\[data-nav="shown"\]\[data-bar="float"\]\)\s+\.settings-page\s+\.settings-head\s*\{[^}]*padding-right:\s*max\(20px,\s*calc\(var\(--bar-end-w,\s*0px\)\s*\+\s*14px\s*\+\s*12px\)\);/s);

    expect(settingsPage).not.toMatch(/--bar-lead/);
    expect(settingsPage).toMatch(/\.shell:has\(>\s*\.titlebar\[data-nav="hidden"\]\[data-bar="float"\]\)\s+\.settings-main\s*\{\s*padding-top:\s*var\(--titlebar-h\);/);

    const scroll = rule(settingsPage, ".settings-scroll");
    expect(scroll).not.toMatch(/padding-inline-start/);

    const body = rule(settingsPage, ".settings-body");
    expect(body).toMatch(/width:\s*100%;/);
    expect(body).toMatch(/max-width:\s*var\(--settings-width\);/);
    expect(body).toMatch(/margin-inline:\s*auto;/);
    expect(body).toMatch(/padding:\s*6px 32px 76px;/);

    const templateRow = rule(crewSettings, ".crew-template-row");
    expect(templateRow).toMatch(/minmax\(148px,\s*0\.9fr\)/);
    const removableRow = rule(crewSettings, '.crew-template-table[data-has-removable="true"] .crew-template-row');
    expect(removableRow).toMatch(/min-width:\s*676px;/);
  });

  it("UX-062: removes narrow centered caps and floating top voids across Tools & Apps pages", () => {
    const memory = read("features/memory/memory.css");
    const shell = read("styles/shell.css");
    const inspect = read("features/tools/inspect/inspect.css");
    const chrome = read("app/shell/styles/shell-chrome.css");
    const gate = read("features/panels/gate/gate.css");
    const plugins = read("features/plugins/ui/plugins.css");
    const usage = read("features/usage/usage.css");
    const security = read("features/tools/security/securityReview.css");

    expect(rule(memory, ".mem-main")).toMatch(/padding:\s*16px 32px 32px;/);
    expect(rule(memory, ".mem-main > *")).toMatch(/max-width:\s*none;/);
    expect(memory).toMatch(/\.shell:has\(>\s*\.titlebar\[data-nav="shown"\]\[data-bar="float"\]\)\s+\.mem-main\s*>\s*\.mem-head/);
    expect(memory).toMatch(/\.shell:not\(\[data-ide-integrated="true"\]\):has\(>\s*\.titlebar\[data-nav="shown"\]\[data-bar="float"\]\)\s+\.mem-main:has\(>\s*\.mem-banner\)/);
    expect(memory).not.toMatch(/max-width:\s*760px/);

    const archive = rule(shell, ".archive-history");
    expect(archive).toMatch(/width:\s*100%;/);
    expect(archive).toMatch(/max-width:\s*none;/);
    expect(archive).toMatch(/padding:\s*16px 32px 32px;/);
    expect(archive).not.toMatch(/840px|margin-inline:\s*auto/);

    const inspectSheet = rule(inspect, ".inspect-sheet");
    expect(inspectSheet).toMatch(/max-width:\s*none;/);
    expect(inspectSheet).toMatch(/padding:\s*16px 32px 32px;/);
    expect(inspect).toMatch(/\.shell:has\(>\s*\.titlebar\[data-nav="shown"\]\[data-bar="float"\]\)\s+\.inspect-sheet\s*>\s*\.inspect-header/);
    expect(inspect).not.toMatch(/max-width:\s*720px/);

    const page = rule(chrome, ".page");
    expect(page).toMatch(/max-width:\s*none;/);
    expect(page).toMatch(/padding:\s*16px 32px 32px;/);
    expect(chrome).toMatch(/\.shell:not\(\[data-ide-integrated="true"\]\):has\(>\s*\.titlebar\[data-bar="float"\]\)\s+\.page:not\(\.page-centered\):not\(\.page-narrow\):not\(\.gate-hist-page\)\s*\{\s*padding-top:\s*calc\(var\(--titlebar-h\)\s*\+\s*12px\);/);

    const gatePage = rule(gate, ".gate-hist-page");
    expect(gatePage).toMatch(/max-width:\s*none;/);
    expect(gatePage).toMatch(/padding:\s*16px 32px 32px;/);
    expect(gate).toMatch(/\.shell:has\(>\s*\.titlebar\[data-nav="shown"\]\[data-bar="float"\]\)\s+\.gate-hist-page\s*>\s*\.gate-hist-head/);

    expect(rule(plugins, ".plugins-header")).toMatch(/padding:\s*16px 32px 10px;/);
    expect(rule(plugins, ".plugins-stack")).toMatch(/max-width:\s*none;/);
    expect(rule(plugins, ".plugins-detail-title-row")).toMatch(/max-width:\s*none;/);
    expect(plugins).not.toMatch(/max-width:\s*920px/);

    const limits = rule(usage, ".usage-body.limits");
    expect(limits).toMatch(/width:\s*100%;/);
    expect(limits).toMatch(/max-width:\s*none;/);
    expect(limits).not.toMatch(/824px/);

    expect(rule(security, ".psr-page")).toMatch(/padding:\s*16px 32px 32px;/);
    expect(security).toMatch(/\.shell:not\(\[data-ide-integrated="true"\]\):has\(>\s*\.titlebar\[data-bar="float"\]\)\s+\.psr-page\s*\{\s*padding-top:\s*calc\(var\(--titlebar-h\)\s*\+\s*12px\);/);
    expect(security).not.toMatch(/\.psr-card-head\s*\{[^}]*padding-right/);
    const psrLayout = rule(security, ".psr-layout");
    expect(psrLayout).toMatch(/max-width:\s*none;/);
    expect(psrLayout).not.toMatch(/1200px|margin:\s*0 auto/);
  });

  it("UX-065: expands Skills full-width and wraps category chips on desktop so overflowPx stays 0", () => {
    const skills = read("features/skills/skills.css");
    const container = rule(skills, ".skills-heading");
    expect(container).toMatch(/max-width:\s*none;/);
    expect(container).toMatch(/margin-inline:\s*0;/);
    expect(skills).not.toMatch(/max-width:\s*824px/);
    expect(skills).toMatch(/@media \(min-width:\s*641px\)\s*\{[\s\S]*?\.skills-filters\s*\{[^}]*flex-wrap:\s*wrap;[\s\S]*?\.skills-chip-rail\s*\{[^}]*flex-wrap:\s*wrap;[^}]*overflow-x:\s*visible;/);
  });
});
