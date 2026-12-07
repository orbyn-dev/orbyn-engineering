import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const stripped = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, "");
const walk = (dir: string): string[] =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));
const rules = walk(join(process.cwd(), "src"))
  .filter((file) => file.endsWith(".css"))
  .flatMap((file) => [...stripped(readFileSync(file, "utf8")).matchAll(/([^{}]+)\{([^}]*)\}/g)].map((match) => ({ file, selector: (match[1] ?? "").trim().replace(/\s+/g, " "), body: match[2] ?? "" })));

describe("the toast layer", () => {
  it("lays clone jobs out inside the toast stack, never as a fixed layer of their own", () => {
    const groups = rules.filter(({ selector }) => selector === ".clone-jobs");
    expect(groups).toHaveLength(1);
    // A fixed offset of its own is what put the clone toast over the sidebar's Engines chip.
    const body = groups[0]!.body;
    expect(body, groups[0]!.file).not.toMatch(/position:\s*(fixed|absolute|sticky)/);
    expect(body, groups[0]!.file).not.toMatch(/(^|[;{\s])(left|right|top|bottom|inset|z-index)\s*:/);
  });

  it("anchors the one stack in the bottom-right corner dock clear of the sidebar footer", () => {
    const stack = rules.find(({ selector }) => selector === ".toasts");
    expect(stack?.body).toMatch(/position:\s*fixed/);
    expect(stack?.body).toMatch(/right:\s*16px/);
    expect(stack?.body).toMatch(/left:\s*auto/);
    expect(stack?.body).toMatch(/bottom:\s*calc\(16px \+ env\(safe-area-inset-bottom,\s*0px\)\)/);
    expect(stack?.body).toMatch(/pointer-events:\s*none/);
    const toast = rules.find(({ selector }) => selector === ".toast");
    expect(toast?.body).toMatch(/pointer-events:\s*auto/);
    // No left-side composer-lift override floats toasts mid-screen or over the sidebar footer's Engines chip.
    const leftOverride = rules.find(({ selector }) => selector.includes(".shell[data-page=") && selector.includes(".toasts"));
    expect(leftOverride).toBeUndefined();
  });
});
