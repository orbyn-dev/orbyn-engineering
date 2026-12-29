// @vitest-environment node
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const read = (path: string) => readFileSync(join(process.cwd(), "src", path), "utf8");

describe("Crew mobile chrome and >= 44px touch targets (UX-052)", () => {
  it("collapses the mobile Crew header to a single row and hides the secondary project chip below 420px", () => {
    const crewHome = read("features/crew/home/crewHome.css");
    const projectCrew = read("features/crew/home/styles/projectCrew.css");
    expect(crewHome).toMatch(/@media \(max-width: 640px\)\s*\{[\s\S]*?\.ch-root\.project-crew \.ch-header\s*\{[^}]*flex-wrap:\s*nowrap;[^}]*min-height:\s*52px;/s);
    expect(crewHome).toMatch(/@media \(max-width: 640px\)\s*\{[\s\S]*?\.ch-root\.project-crew \.ch-tabs\s*\{\s*display:\s*none;/s);
    expect(crewHome).toMatch(/@media \(max-width: 420px\)\s*\{[\s\S]*?\.ch-root\.project-crew \.ch-project-wrap\s*\{\s*display:\s*none;/s);
    expect(projectCrew).toMatch(/\.ch-missing-project-picker\s*\{[^}]*display:\s*none;/s);
    expect(projectCrew).toMatch(/@media \(max-width: 420px\)\s*\{[\s\S]*?\.ch-root\.project-crew \.ch-missing-project-picker\s*\{\s*display:\s*flex;/s);
    expect(crewHome).toMatch(/@media \(max-width: 640px\), \(pointer: coarse\)\s*\{[\s\S]*?\.ch-header-actions \.native-btn[\s\S]*?min-height:\s*var\(--hit\);/s);
  });

  it("raises native-btn-sm/md, NeedsYou filter chips, and disclosure triggers to >= 44px (--hit) on mobile/coarse and aligns disclosure chevrons", () => {
    const nativeCss = read("ui/native/native.css");
    expect(nativeCss).toMatch(/@media \(max-width: 640px\), \(pointer: coarse\)\s*\{[\s\S]*?\.native-btn-sm,\s*\.native-btn-md,\s*\.native-btn-lg\s*\{[^}]*min-height:\s*var\(--hit\);/s);

    const needsCss = read("features/crew/needsyou/needsyou.css");
    expect(needsCss).toMatch(/\.ny-preview > summary\s*\{[^}]*align-items:\s*flex-start;/s);
    expect(needsCss).toMatch(/\.ny-preview-chevron\s*\{[^}]*margin-top:\s*3px;/s);
    expect(needsCss).toMatch(/@media \(max-width: 640px\), \(pointer: coarse\)\s*\{[\s\S]*?\.ny-fil[\s\S]*?min-height:\s*var\(--hit\);/s);
    expect(needsCss).toMatch(/@media \(max-width: 640px\), \(pointer: coarse\)\s*\{[\s\S]*?\.ny-preview > summary\s*\{[^}]*min-height:\s*var\(--hit\);/s);
    expect(needsCss).toMatch(/@media \(max-width: 360px\)\s*\{[\s\S]*?\.ny-card \.ny-ca\s*\{[^}]*flex-direction:\s*column;/s);
  });
});
