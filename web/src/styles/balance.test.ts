// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

const srcDir = join(process.cwd(), "src");

function stylesheets(folder: string): string[] {
  return readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) return stylesheets(path);
    return entry.isFile() && entry.name.endsWith(".css") ? [relative(srcDir, path).replaceAll("\\", "/")] : [];
  });
}

describe("stylesheets", () => {
  // One missing brace nests every later rule under it, and CSS reports nothing.
  it.each(stylesheets(srcDir))("%s closes every block", (name) => {
    const text = readFileSync(join(srcDir, name), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    let depth = 0;
    for (const char of text) {
      if (char === "{") depth += 1;
      if (char === "}") depth -= 1;
      expect(depth).toBeGreaterThanOrEqual(0);
    }
    expect(depth).toBe(0);
  });
});
