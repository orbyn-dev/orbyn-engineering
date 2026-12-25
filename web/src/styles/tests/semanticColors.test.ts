// @vitest-environment node
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const read = (relPath: string) => readFileSync(join(process.cwd(), "src", relPath), "utf8");
const stripComments = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, "");

describe("semantic color policy (Decision D1 · #4853)", () => {
  it("UX-125: idle voice button uses neutral ink with zero --composer-bot-accent tint and no blue/green drift in voice CSS", () => {
    const voiceCss = stripComments(read("features/voice/ui/voiceDuplex.css"));
    const liveVoiceCss = stripComments(read("features/voice/ui/liveVoiceHeader.css"));
    const composerTsx = read("features/thread/composer/ComposerBar.tsx");
    const draftViewTsx = read("features/onboarding/DraftView/index.tsx");
    expect(voiceCss).not.toContain("--composer-bot-accent");
    expect(composerTsx).not.toContain("--composer-bot-accent");
    expect(draftViewTsx).not.toContain("--composer-bot-accent");
    expect(voiceCss).not.toMatch(/--color-(?:blue|green)/);
    expect(liveVoiceCss).not.toMatch(/--color-(?:blue|green)/);
  });

  it("UX-035: SessionPanel has zero blue/green status pills, dots, or links", () => {
    const sessionCss = stripComments(read("features/thread/crew/session/sessionPanel.css"));
    expect(sessionCss).not.toMatch(/--color-(?:blue|green)/);
    expect(sessionCss).toContain("--color-warn");
    expect(sessionCss).toContain("--color-danger");
  });

  it("UX-102: Crew nextgen, home, goal, and Review Certificate align to Ink, Amber, and Red", () => {
    const files = [
      "features/crew/nextgen/nextgen.css",
      "features/crew/home/crewHome.css",
      "features/crew/home/crewGoal.css",
      "product/sem/semCertificate.css",
    ];
    for (const file of files) {
      const css = stripComments(read(file));
      expect(css, file).not.toMatch(/--color-(?:blue|green)/);
      expect(css, file).not.toMatch(/--sem-(?:add|mod|ren|del)/);
    }
  });

  it("UX-111: StatusPill done/working are monochrome ink while ToggleSwitch keeps native OS blue track", () => {
    const nativeCss = stripComments(read("ui/native/native.css"));
    const pillSection = nativeCss.slice(
      nativeCss.indexOf(".native-status-pill"),
      nativeCss.indexOf(".native-usage-meter"),
    );
    expect(pillSection).not.toMatch(/--color-(?:blue|green)/);
    expect(pillSection).toContain("--color-warnSoft");
    expect(pillSection).toContain("--color-dangerSoft");
    expect(nativeCss).toMatch(/\.native-toggle-track\[data-checked="true"\][^{]*\{[^}]*--color-blueSolid/);

    const settingsFiles = [
      "features/settings/ScheduledTasks.css",
      "features/settings/providers/workspace/providerWorkspace.css",
      "features/settings/styles/design-sections.css",
      "features/settings/harness/orbynHarness.css",
      "features/settings/harness/harnessForm.css",
      "features/settings/connections/connections.css",
      "features/settings/engineHost/engineHost.css",
    ];
    for (const file of settingsFiles) {
      expect(stripComments(read(file)), file).not.toMatch(/--color-(?:blue|green)/);
    }
  });

  it("UX-120: Pulls rail uses Ink/Amber/Red with at most one semantic signal and UsageLimits uses Amber at >=90% and Red at >=100%", () => {
    const pullsCss = stripComments(read("features/pulls/pullsWorkspace.css"));
    expect(pullsCss).not.toMatch(/--color-(?:blue|green)/);
    expect(pullsCss).toContain(".pulls-rail-check[data-tone=\"pending\"]");
    expect(pullsCss).toContain("--color-amberSolid");
    expect(pullsCss).toContain("--color-redSolid");

    const usageCss = stripComments(read("features/usage/usage.css"));
    const paceCss = stripComments(read("features/usage/support/usageLimitsPace.css"));
    expect(usageCss).not.toMatch(/--color-(?:blue|green)/);
    expect(usageCss).toMatch(/data-limit-tone="warn"[^\n]*--color-amberSolid/);
    expect(usageCss).toMatch(/data-limit-tone="danger"[^\n]*--color-danger/);
    expect(paceCss).toMatch(/data-limit-tone="warn"[\s\S]*--color-amberSolid/);
    expect(paceCss).toMatch(/data-limit-tone="danger"[\s\S]*--color-danger/);
  });
});
