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

describe("the thread header on the Windows frame (issue 3263)", () => {
  it("is 52 px tall on Windows so a crew face and its ring fit, and 44 px everywhere else", () => {
    const heights = rules.filter(({ body }) => /--topbar-h:\s*\d+px/.test(body));
    expect(heights.find(({ selector }) => selector === WINDOWS)?.body).toMatch(/--topbar-h:\s*52px/);
    for (const rule of heights.filter(({ selector }) => !selector.includes("data-window-frame"))) {
      expect(rule.body, `${rule.file}: ${rule.selector}`).toMatch(/--topbar-h:\s*44px/);
    }
  });

  it("separates the crew strip from the header actions with a divider on Windows only", () => {
    const dividers = rules.filter(({ selector, body }) => selector.includes(".crew-strip") && /border-(right|inline-end):/.test(body));
    expect(dividers.length).toBeGreaterThan(0);
    for (const rule of dividers) expect(rule.selector, rule.file).toContain(`${WINDOWS} .thread-main > .topbar .crew-strip`);
  });
});
