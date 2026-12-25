// @vitest-environment node
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { analyzeBootClosure, runCli } from "./boot-closure-report.mjs";

const dirs = [];
function makeDist(files) {
  const dir = mkdtempSync(join(tmpdir(), "boot-closure-"));
  dirs.push(dir);
  for (const [rel, body] of Object.entries(files)) {
    const full = join(dir, rel);
    mkdirSync(join(full, ".."), { recursive: true });
    writeFileSync(full, body);
  }
  return dir;
}
afterEach(() => { while (dirs.length > 0) rmSync(dirs.pop(), { recursive: true, force: true }); });

describe("boot-closure-report", () => {
  it("computes exact raw/gz/br totals with identity fallback and comment/URL filtering", () => {
    const dir = makeDist({
      "index.html": `<!-- <script src="/assets/ignored.js"></script> --><link rel="stylesheet" href="./assets/app.css"><link rel="modulepreload" href="/assets/vendor.js"><link rel="modulepreload" href="./assets/vendor.js"><link rel="modulepreload" href="/assets/tiny.js"><script type="module" src="/assets/entry.js"></script><script src="https://cdn.example.com/a.js"></script><script src="//cdn.example.com/b.js"></script>`,
      "assets/entry.js": "a".repeat(6000), "assets/entry.js.gz": "g".repeat(900), "assets/entry.js.br": "b".repeat(700),
      "assets/vendor.js": "v".repeat(5200), "assets/tiny.js": "t".repeat(120), "assets/lazy.js": "l".repeat(6000),
      "assets/app.css": "c".repeat(2048), "assets/app.css.gz": "z".repeat(400), "assets/app.css.br": "r".repeat(300),
      "assets/font.woff2": "w2", "assets/legacy.woff": "w1",
    });
    const report = analyzeBootClosure(dir);
    expect(report).toMatchObject({ preloadCount: 2, totalAssetCount: 7, tinyJsChunkCount: 1, legacyWoffCount: 1 });
    expect(report.js).toMatchObject({ rawBytes: 11320, gzBytes: 6220, brBytes: 6020 });
    expect(report.css).toMatchObject({ rawBytes: 2048, gzBytes: 400, brBytes: 300 });
  });

  it("enforces budgets and rejects invalid CLI flags", () => {
    const dir = makeDist({ "index.html": `<script type="module" src="/assets/entry.js"></script><link rel="stylesheet" href="/assets/app.css">`, "assets/entry.js": "x".repeat(2048), "assets/app.css": "y".repeat(1024) });
    expect(runCli([dir, "--json"])).toBe(0);
    expect(runCli([dir, "--max-js-raw-kb=2", "--max-css-raw-kb", "1"])).toBe(0);
    expect(runCli([dir, "--max-js-raw-kb", String(2047 / 1024)])).toBe(1);
    expect(runCli([dir, "--max-css-raw-kb", String(1023 / 1024)])).toBe(1);
    for (const bad of ["--bogus", "--max-js-raw-kb", "--max-js-raw-kb=abc", "--max-js-raw-kb= ", "--max-css-raw-kb=-1"]) expect(runCli([dir, bad])).toBe(1);
  });
});
