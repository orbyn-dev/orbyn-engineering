// @vitest-environment node
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, expect, it, vi } from "vitest";
import ProgressReporter from "./e2e-progress.mjs";

const web = resolve(import.meta.dirname, "..");
const temporary = [];
function scratch() {
  const dir = mkdtempSync(join(tmpdir(), "orbyn-shard-"));
  temporary.push(dir);
  return dir;
}

afterEach(() => {
  vi.restoreAllMocks();
  for (const dir of temporary.splice(0)) rmSync(dir, { recursive: true, force: true });
});

it("keeps interrupted attempts without titles, local paths, output or errors", () => {
  const rootDir = scratch();
  const prefix = join(rootDir, "timing", "shard-1");
  const reporter = new ProgressReporter({ prefix });
  const log = vi.spyOn(console, "log").mockImplementation(() => {});
  const test = { id: "private-id", title: "private-title", location: { file: join(rootDir, "real", "app.spec.ts"), line: 14 } };
  const result = { retry: 0, status: "timedOut", duration: 250, error: "private-error", stdout: ["private-log"] };
  reporter.onBegin({ rootDir }, { allTests: () => [test] });
  reporter.onTestBegin(test, result);
  reporter.onTestEnd(test, result);
  reporter.onTestBegin(test, { retry: 1 });
  const partial = readFileSync(prefix + ".jsonl", "utf8");
  expect(partial.trim().split("\n").map(line => JSON.parse(line))).toEqual([
    { file: "real/app.spec.ts", line: 14, ordinal: 1, retry: 0, status: "started" },
    { file: "real/app.spec.ts", line: 14, ordinal: 1, retry: 0, status: "timedOut", durationMs: 250 },
    { file: "real/app.spec.ts", line: 14, ordinal: 1, retry: 1, status: "started" },
  ]);
  reporter.onEnd({ status: "interrupted" });
  expect(existsSync(prefix + ".json")).toBe(false);
  expect(log).toHaveBeenCalledWith("E2E 1: real/app.spec.ts:14 timedOut (250 ms)");
  expect(JSON.stringify(log.mock.calls)).not.toContain("private");
});

it("refreshes the duration map only with complete, non-overlapping reports", () => {
  const root = scratch();
  for (const name of ["scripts", "e2e", "reports"]) mkdirSync(join(root, name));
  const cli = join(root, "scripts/e2e-shards.mjs");
  copyFileSync(join(web, "scripts/e2e-shards.mjs"), cli);
  const update = () => execFileSync(process.execPath, [cli, "update", join(root, "reports")], { stdio: "pipe" });
  const map = join(root, "e2e/shard-durations.json");
  const rootDir = join(root, "e2e");
  for (const file of ["a.spec.ts", "b.spec.ts"]) writeFileSync(join(rootDir, file), "");
  const report = (id, name) => {
    const test = { id, location: { file: join(rootDir, name), line: 1 } };
    const reporter = new ProgressReporter({ prefix: join(root, "reports", id) });
    reporter.onBegin({ rootDir }, { allTests: () => [test] });
    reporter.onTestEnd(test, { status: "passed", duration: 1400, retry: 0 });
    reporter.onEnd({ status: "passed" });
  };
  report("1", "a.spec.ts");
  expect(update).toThrow();
  expect(existsSync(map)).toBe(false);
  report("2", "b.spec.ts");
  update();
  expect(JSON.parse(readFileSync(map, "utf8"))).toEqual({ "e2e/a.spec.ts": 1.4, "e2e/b.spec.ts": 1.4 });
  report("3", "b.spec.ts");
  expect(update).toThrow();
});

it("assigns each selected browser spec to exactly one nonempty CI group", () => {
  const workflow = readFileSync(join(web, "../.github/workflows/ci.yml"), "utf8");
  const group = workflow.split("\n  e2e-shard:")[1].split("\n  e2e:")[0];
  const shards = JSON.parse(group.match(/shard: (\[[\d, ]+\])/)[1]);
  const files = readdirSync(join(web, "e2e"), { recursive: true })
    .filter(file => file.endsWith(".spec.ts") && !file.includes("perf-baseline"))
    .map(file => "/e2e/" + file.replaceAll("\\", "/"));
  const matches = [];
  for (const shard of shards) {
    const filters = execFileSync(process.execPath, [join(web, "scripts/e2e-shards.mjs"), shard, shards.length].map(String),
      { encoding: "utf8", stdio: "pipe" }).trim().split("\n");
    expect(filters[0]).toBeTruthy();
    for (const filter of filters) {
      const spec = new RegExp(filter);
      const found = files.filter(file => spec.test(file));
      expect(found).toHaveLength(1);
      matches.push(...found);
    }
  }
  expect(matches.sort()).toEqual(files.sort());
});
