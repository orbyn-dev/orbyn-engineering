import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

describe("dialog body footer scroll clearance", () => {
  it("keeps focused budget fields and inline errors clear of the dialog footer via scroll-padding-bottom", () => {
    const css = readFileSync(join(process.cwd(), "src/product/ui/styles/fields-dialogs.css"), "utf8");
    expect(css).toMatch(/\.dialog-body:has\(~\s*\.dialog-foot\)\s*\{[^}]*scroll-padding-bottom:\s*\d+px;/s);
  });

  it("clamps .dialog width, max-width, and max-height against --ui-scale while keeping header/footer pinned and body scrollable", () => {
    const css = readFileSync(join(process.cwd(), "src/product/ui/styles/fields-dialogs.css"), "utf8");
    const dialogRule = /\.dialog\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(dialogRule).toContain("width: min(440px, calc((100vw - 32px) / var(--ui-scale, 1)));");
    expect(dialogRule).toContain("max-width: calc((100vw - 32px) / var(--ui-scale, 1));");
    expect(dialogRule).toContain("max-height: calc((100dvh - 32px) / var(--ui-scale, 1));");
    expect(css).toMatch(/\.dialog-head\s*\{[^}]*flex:\s*none;/s);
    expect(css).toMatch(/\.dialog-body\s*\{[^}]*flex:\s*1 1 auto;[^}]*min-height:\s*0;[^}]*overflow:\s*auto;/s);
    expect(css).toMatch(/\.dialog-foot\s*\{[^}]*flex:\s*none;/s);
  });
});
