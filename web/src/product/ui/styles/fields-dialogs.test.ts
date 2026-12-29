import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

describe("dialog body footer scroll clearance", () => {
  it("keeps focused budget fields and inline errors clear of the dialog footer via scroll-padding-bottom", () => {
    const css = readFileSync(join(process.cwd(), "src/product/ui/styles/fields-dialogs.css"), "utf8");
    expect(css).toMatch(/\.dialog-body:has\(~\s*\.dialog-foot\)\s*\{[^}]*scroll-padding-bottom:\s*\d+px;/s);
  });
});
