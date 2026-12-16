// @vitest-environment node
import { describe, expect, it } from "vitest";
import { analyze, compare, stripComments } from "./arch-check.mjs";

const lines = (n) => `${"x\n".repeat(n)}`;
const base = () =>
  new Map([
    ["features/a/index.ts", `export * from "./A";\n`],
    ["features/a/A.tsx", `import { b } from "../b";\nexport const a = b;\n`],
    ["features/b/index.ts", `export const b = 1;\n`],
    ["ui/Button.tsx", `export const Button = 1;\n`],
    ["lib/util.ts", `import { Button } from "../ui/Button";\nexport const u = Button;\n`],
  ]);
const empty = { direction: [], tier: [], deep: [], cycle: [], featureCycle: [], lines: {}, css: {} };
const bare = (r) => ({ ...r, unresolved: undefined });

describe("arch-check", () => {
  it("passes clean code and index imports between features", () => {
    const r = analyze(base());
    expect(bare(r)).toEqual({ ...empty, unresolved: undefined });
    expect(compare(r, empty).fresh).toEqual([]);
  });

  it("flags shared code importing a feature", () => {
    const s = base().set("ui/Bad.tsx", `import { a } from "../features/a/A";\n`);
    expect(analyze(s).direction).toEqual(["ui/Bad.tsx -> features/a/A.tsx"]);
  });

  it("flags a feature importing app, and api importing ui or lib", () => {
    const s = base()
      .set("app/shortcuts.ts", "export const k = 1;\n")
      .set("features/a/K.tsx", `import { k } from "../../app/shortcuts";\n`)
      .set("api/client.ts", `import { u } from "../lib/util";\n`);
    const r = analyze(s);
    expect(r.direction).toEqual(["api/client.ts -> lib/util.ts", "features/a/K.tsx -> app/shortcuts.ts"]);
  });

  it("flags generic code importing product, but lets product and features import generic code", () => {
    const s = base()
      .set("product/state/route.ts", "export const route = 1;\n")
      .set("lib/Bad.ts", `import { route } from "../product/state/route";\n`)
      .set("ui/Bad.tsx", `import { route } from "../product/state/route";\n`)
      .set("api/Bad.ts", `import { route } from "../product/state/route";\n`)
      .set("product/Ok.ts", `import { Button } from "../ui/Button";\nimport { u } from "../lib/util";\nimport { route } from "./state/route";\nexport const ok = [Button, u, route];\n`)
      .set("features/a/P.tsx", `import { route } from "../../product/state/route";\nimport { u } from "../../lib/util";\nexport const p = [route, u];\n`);
    const r = analyze(s);
    expect(r.tier).toEqual(["api/Bad.ts -> product/state/route.ts", "lib/Bad.ts -> product/state/route.ts", "ui/Bad.tsx -> product/state/route.ts"]);
    expect(r.direction).toEqual([]);
    expect(compare(r, empty).fresh).toHaveLength(3);
    expect(compare(r, r).fresh).toEqual([]);
    expect(compare(empty, r).stale).toHaveLength(3);
  });

  it("flags product importing a feature or app", () => {
    const s = base()
      .set("app/shortcuts.ts", "export const k = 1;\n")
      .set("product/A.ts", `import { a } from "../features/a";\nimport { k } from "../app/shortcuts";\nexport const x = [a, k];\n`)
      .set("features/a/index.ts", "export const a = 1;\n");
    const r = analyze(s);
    expect(r.direction).toEqual(["product/A.ts -> app/shortcuts.ts", "product/A.ts -> features/a/index.ts"]);
    expect(compare(r, empty).fresh).toHaveLength(2);
    expect(compare(r, r).fresh).toEqual([]);
  });

  it("ignores paths in comments and warns on unresolved specifiers", () => {
    const s = base().set("ui/C.tsx", `// import x from "../features/a/A";\n/* import y from "../features/b" */\nimport "./missing";\nimport "./c.css";\nconst u = "http://x";\n`);
    const r = analyze(s);
    expect(r.direction).toEqual([]);
    expect(r.unresolved).toEqual(["ui/C.tsx: ./missing"]);
    expect(stripComments(`a // b\nc`)).toBe("a \nc");
  });

  it("fails a baselined item that no longer exists, and only notes a shrink", () => {
    const old = { ...empty, direction: ["x -> y"], lines: { "lib/long.ts": 700 } };
    const r = compare(analyze(base().set("lib/long.ts", lines(650))), old);
    expect(r.stale).toEqual(["direction: x -> y"]);
    expect(r.shrunk).toHaveLength(1);
    expect(r.fresh).toEqual([]);
    expect(compare(analyze(base()), old).stale).toHaveLength(2);
  });

  it("flags a deep import into another feature but not its index", () => {
    const s = base().set("features/a/C.tsx", `import { x } from "../b/Inner";\n`).set("features/b/Inner.ts", "export const x = 1;\n");
    expect(analyze(s).deep).toEqual(["features/a/C.tsx -> features/b/Inner.ts"]);
  });

  it("always fails a deep import or a cycle, with no baseline to hide it", () => {
    const s = base()
      .set("features/a/C.tsx", `import { x } from "../b/Inner";\n`)
      .set("features/b/Inner.ts", "export const x = 1;\n")
      .set("lib/p.ts", `import "./q";\n`)
      .set("lib/q.ts", `import "./p";\n`);
    const found = analyze(s);
    expect(compare(found, found).fresh).toEqual([
      "deep: features/a/C.tsx -> features/b/Inner.ts",
      "cycle: lib/p.ts -> lib/q.ts",
      "cycle: lib/q.ts -> lib/p.ts",
    ]);
    expect(compare(found, found).stale).toEqual([]);
  });

  it("flags a cycle between features even when each goes through a front door", () => {
    const s = base()
      .set("features/a/index.ts", `export { A } from "./A";\n`)
      .set("features/a/A.tsx", `import { B } from "../b";\nexport const A = B;\n`)
      .set("features/b/index.ts", `export { B } from "./B";\n`)
      .set("features/b/B.tsx", `import { C } from "../c";\nexport const B = C;\n`)
      .set("features/c/index.ts", `export { C } from "./C";\n`)
      .set("features/c/C.tsx", `import { A } from "../a";\nexport const C = A;\n`);
    expect(analyze(s).featureCycle).toEqual(["a -> b", "b -> c", "c -> a"]);
    const ordered = base()
      .set("features/a/A.tsx", `import { B } from "../b";\nexport const A = B;\n`)
      .set("features/b/index.ts", `export const B = 1;\n`);
    expect(analyze(ordered).featureCycle).toEqual([]);
  });

  it("flags edges inside a new import cycle", () => {
    const s = base().set("lib/p.ts", `import "./q";\n`).set("lib/q.ts", `import "./p";\n`);
    expect(analyze(s).cycle).toEqual(["lib/p.ts -> lib/q.ts", "lib/q.ts -> lib/p.ts"]);
  });

  it("fails a new violation and passes a baselined one", () => {
    const s = base().set("ui/Bad.tsx", `import { a } from "../features/a/A";\n`);
    const found = analyze(s);
    expect(compare(found, empty).fresh).toEqual(["direction: ui/Bad.tsx -> features/a/A.tsx"]);
    expect(compare(found, found).fresh).toEqual([]);
    expect(compare(empty, found).stale).toHaveLength(1);
  });

  it("ratchets long files and ignores tests, generated code and short files", () => {
    const s = base()
      .set("lib/long.ts", lines(601))
      .set("lib/ok.ts", lines(600))
      .set("lib/long.test.ts", lines(900))
      .set("generated/big.ts", lines(9000))
      .set("styles/a.css", lines(1501));
    const found = analyze(s);
    expect(found.lines).toEqual({ "lib/long.ts": 601 });
    expect(found.css).toEqual({ "styles/a.css": 1501 });
    expect(compare(found, empty).fresh).toHaveLength(2);
    expect(compare(found, found).fresh).toEqual([]);
    const grown = analyze(s.set("lib/long.ts", lines(650)));
    expect(compare(grown, found).fresh[0]).toContain("grew from 601 to 650");
  });

  it("checks engine-host/src/ line counts, .mjs cycles, and clean imports without web layer rules", () => {
    const clean = new Map([
      ["engine-host/src/main.mjs", `import { run } from "./host.mjs";\nimport { a } from "./families/a.mjs";\nexport const m = [run, a];\n`],
      ["engine-host/src/host.mjs", `import { f } from "./frame";\nexport const run = f;\n`],
      ["engine-host/src/frame.mjs", `export const f = 1;\n`],
      ["engine-host/src/families/a.mjs", `import { b } from "./sub";\nexport const a = b;\n`],
      ["engine-host/src/families/sub/index.mjs", `export const b = 2;\n`],
      ["engine-host/src/families/big.mjs", lines(601)],
      ["engine-host/src/families/big.test.mjs", lines(900)],
      // Path segments like ui/features/product inside engine-host/src must not trigger web rules.
      ["engine-host/src/ui/x.mjs", `import { f } from "../features/a/deep.mjs";\nexport const x = f;\n`],
      ["engine-host/src/features/a/deep.mjs", `export const f = 1;\n`],
    ]);
    const r = analyze(clean);
    expect(r.direction).toEqual([]);
    expect(r.tier).toEqual([]);
    expect(r.deep).toEqual([]);
    expect(r.featureCycle).toEqual([]);
    expect(r.cycle).toEqual([]);
    expect(r.unresolved).toEqual([]);
    expect(r.lines).toEqual({ "engine-host/src/families/big.mjs": 601 });
    expect(compare(r, empty).fresh).toEqual([
      "lines: engine-host/src/families/big.mjs has 601 lines, over the 600 limit",
    ]);
    expect(compare(r, r).fresh).toEqual([]);

    const grown = analyze(new Map(clean).set("engine-host/src/families/big.mjs", lines(620)));
    expect(compare(grown, r).fresh[0]).toContain("grew from 601 to 620");

    const cycled = new Map(clean)
      .set("engine-host/src/p.mjs", `import "./q.mjs";\n`)
      .set("engine-host/src/q.mjs", `import "./p.mjs";\n`);
    expect(analyze(cycled).cycle).toEqual([
      "engine-host/src/p.mjs -> engine-host/src/q.mjs",
      "engine-host/src/q.mjs -> engine-host/src/p.mjs",
    ]);
  });
});
