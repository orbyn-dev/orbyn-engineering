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
  it("is 56 px tall on Windows so a crew face and its ring fit, and 44 px everywhere else", () => {
    const heights = rules.filter(({ body }) => /--topbar-h:\s*\d+px/.test(body));
    expect(heights.find(({ selector }) => selector === WINDOWS)?.body).toMatch(/--topbar-h:\s*56px/);
    for (const rule of heights.filter(({ selector }) => !selector.includes("data-window-frame"))) {
      expect(rule.body, `${rule.file}: ${rule.selector}`).toMatch(/--topbar-h:\s*44px/);
    }
  });

  it("separates the crew strip from the header actions with a divider on Windows only", () => {
    const dividers = rules.filter(({ selector, body }) => selector.includes(".crew-strip") && /border-(right|inline-end):/.test(body));
    expect(dividers.length).toBeGreaterThan(0);
    for (const rule of dividers) expect(rule.selector, rule.file).toContain(`${WINDOWS} .thread-main > .topbar .crew-strip`);
  });

  it("gives the bar its own row only on wide windows, and hides the centred name where the bar shares the page header's row", () => {
    const ownRow = rules.filter(({ selector, body }) => selector.startsWith(WINDOWS) && /padding-top:\s*var\(--titlebar-h\)/.test(body));
    expect(ownRow.length).toBeGreaterThan(0);
    for (const rule of ownRow) expect(rule.selector).toContain(':is([data-layout="wide"], [data-layout="xwide"])');
    const brand = rules.find(({ selector }) => selector.startsWith(WINDOWS) && selector.endsWith(".titlebar-brand") && selector.includes(":not("));
    expect(brand?.body).toMatch(/display:\s*none/);
  });

  it("draws a project with no threads larger on Windows", () => {
    const sized = (part: string) => rules.find(({ selector }) => selector.startsWith(WINDOWS) && selector.endsWith(part))?.body ?? "";
    expect(sized(".empty-project h1")).toMatch(/font-size:\s*22px/);
    expect(sized(".empty-project p")).toMatch(/font-size:\s*15px/);
    expect(sized(".empty-project-mark svg")).toMatch(/width:\s*56px/);
  });

  it("colors the wide bar like what is under it: the sidebar's over the sidebar, the page's over the page", () => {
    const bar = (nav: string) => rules.find(({ selector }) => selector === `${WINDOWS} .shell${nav}:is([data-layout="wide"], [data-layout="xwide"]) > .titlebar`)?.body ?? "";
    expect(bar("[data-nav]")).toMatch(/background:\s*var\(--color-background\)/);
    expect(bar('[data-nav="shown"]')).toMatch(/var\(--color-sidebar\) 0 var\(--sidebar-w\)/);
    expect(bar('[data-nav="shown"]')).toMatch(/var\(--color-background\) calc\(var\(--sidebar-w\) \+ 1px\)/);
  });
});
