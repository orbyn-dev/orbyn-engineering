import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const stripped = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, "");
const walk = (dir: string): string[] =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));
const rules = walk(join(process.cwd(), "src"))
  .filter((file) => file.endsWith(".css"))
  .flatMap((file) => [...stripped(readFileSync(file, "utf8")).matchAll(/([^{}]+)\{([^}]*)\}/g)].map((match) => ({ file, selector: (match[1] ?? "").trim().replace(/\s+/g, " "), body: match[2] ?? "" })));
const WINDOWS = ':root[data-window-frame="windows"]';

describe("the one-row Windows frame", () => {
  it("is 36 px tall on Windows, 44 px for touch, and 44 px everywhere else", () => {
    const heights = rules.filter(({ body }) => /--topbar-h:\s*\d+px/.test(body));
    expect(heights.find(({ selector }) => selector === WINDOWS)?.body).toMatch(/--topbar-h:\s*36px/);
    const touch = heights.find(({ selector, body }) => selector.startsWith("@media") && body.includes(WINDOWS));
    expect(touch?.selector).toContain("(pointer: coarse)");
    expect(touch?.body).toMatch(/--topbar-h:\s*44px/);
    for (const rule of heights.filter(({ selector }) => !selector.includes("data-window-frame"))) {
      expect(rule.body, `${rule.file}: ${rule.selector}`).toMatch(/--topbar-h:\s*44px/);
    }
  });

  it("never gives the bar a row of its own above the page, and omits the decorative titlebar brand", () => {
    expect(rules.filter(({ selector, body }) => selector.startsWith(WINDOWS) && /padding-top:\s*var\(--titlebar-h\)/.test(body))).toEqual([]);
    expect(rules.some(({ selector }) => selector.includes(".titlebar-brand"))).toBe(false);
  });

  it("draws a project with no threads larger on Windows", () => {
    const sized = (part: string) => rules.find(({ selector }) => selector.startsWith(WINDOWS) && selector.endsWith(part))?.body ?? "";
    expect(sized(".empty-project h1")).toMatch(/font-size:\s*22px/);
    expect(sized(".empty-project p")).toMatch(/font-size:\s*15px/);
    expect(sized(".empty-project-mark svg")).toMatch(/width:\s*56px/);
  });

  it("keeps narrow <=599px Windows titlebar and boot-titlebar controls right-aligned", () => {
    const narrow = rules.filter(({ selector }) => selector.includes(".titlebar[data-frame=\"windows\"]"));
    expect(narrow.some(({ selector, body }) => selector.endsWith("> .titlebar-end") && /margin-left:\s*auto/.test(body))).toBe(true);
    expect(narrow.some(({ selector, body }) => selector.endsWith(".window-controls") && /margin-left:\s*auto/.test(body))).toBe(true);
    const boot = rules.find(({ selector }) => selector === ".titlebar.boot-titlebar");
    expect(boot?.body).toMatch(/--titlebar-h:\s*44px/);
  });
});
