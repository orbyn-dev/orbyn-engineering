// @vitest-environment node
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import process from "node:process";
import { setTimeout } from "node:timers";
import { URL, fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { createProcessTree, removeTempDirectory } from "./runner-process.mjs";
const HERE = fileURLToPath(new URL(".", import.meta.url));
const VARIANTS = resolve(HERE, "variants.mjs"), RUNNER = resolve(HERE, "runner.mjs");
const SLOTS = ["base", "a", "b", "combined"];
const dirs = [];
const node = (script, args) => spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
afterEach(() => { for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true }); });
const tempDir = () => { const dir = mkdtempSync(join(tmpdir(), "orbyn-counterexample-variants-")); dirs.push(dir); return dir; };
function git(root, ...args) {
  const run = spawnSync("git", ["-C", root, ...args], { encoding: "utf8" });
  if (run.status !== 0) throw new Error(`git ${args.join(" ")} failed: ${run.stderr}`);
  return run.stdout.trim();
}
function makeSlot(base, slot, builder = `${slot}-builder`) {
  const root = join(base, `checkout-${slot}`), ui = join(base, `ui-${slot}`), binary = join(base, `orbynd-${slot}`);
  mkdirSync(root, { recursive: true }); mkdirSync(ui, { recursive: true });
  git(root, "init", "-q"); writeFileSync(join(root, "variant.txt"), `${slot}\n`); git(root, "add", "variant.txt");
  git(root, "-c", "user.name=Test", "-c", "user.email=test@example.test", "commit", "-q", "-m", `variant ${slot}`);
  writeFileSync(join(ui, "index.html"), `<title>${slot}</title>\n`); writeFileSync(binary, `binary ${slot}\n`);
  const stamped = node(VARIANTS, ["stamp", "--root", root, "--ui", ui, ...(builder === null ? [] : ["--builder", builder])]);
  if (stamped.status !== 0) throw new Error(`stamp failed: ${stamped.stderr}`);
  return { root, ui, binary, stamp: JSON.parse(readFileSync(join(ui, ".counterexample-build.json"), "utf8")) };
}
const mapArgs = (base, slots) => ["map", "--out", join(base, "variants.json"), ...SLOTS.flatMap((slot) => [`--${slot}-root`, slots[slot].root, `--${slot}-ui`, slots[slot].ui, `--${slot}-orbynd`, slots[slot].binary])];
describe("counterexamples variant build stamps", () => {
  it("retains the builder in stamps, maps and runner capabilities", () => {
    const base = tempDir();
    const slots = Object.fromEntries(SLOTS.map((slot) => [slot, makeSlot(base, slot, slot === "base" ? null : `${slot}-builder`)]));
    for (const slot of SLOTS) {
      const { stamp } = slots[slot];
      expect(stamp.builder).toBe(slot === "base" ? "variants.mjs" : `${slot}-builder`);
      expect(stamp.treeDigest).toMatch(/^[0-9a-f]{64}$/);
      expect([stamp.commit, stamp.tree]).toEqual([git(slots[slot].root, "rev-parse", "HEAD"), git(slots[slot].root, "rev-parse", "HEAD^{tree}")]);
    }
    const mapPath = join(base, "variants.json"), mapped = node(VARIANTS, mapArgs(base, slots));
    expect(mapped.status, mapped.stderr).toBe(0);
    const map = JSON.parse(readFileSync(mapPath, "utf8"));
    expect(SLOTS.map((slot) => [map[slot].root, map[slot].commit])).toEqual(SLOTS.map((slot) => [resolve(slots[slot].root), slots[slot].stamp.commit]));
    const caps = () => JSON.parse(node(RUNNER, ["--variants", mapPath, "--capabilities"]).stdout);
    expect(caps().supportsVariants).toBe(true);
    const stampPath = join(slots.base.ui, ".counterexample-build.json");
    for (const bad of [{ treeDigest: slots.base.stamp.treeDigest, tree: slots.base.stamp.tree, commit: slots.base.stamp.commit }, { ...slots.base.stamp, builder: "bad\nlabel" }]) {
      writeFileSync(stampPath, JSON.stringify(bad));
      const refused = node(VARIANTS, mapArgs(base, slots));
      expect(refused.status).not.toBe(0); expect(refused.stderr).toContain("builder"); expect(caps().supportsVariants).toBe(false);
    }
    expect(node(VARIANTS, ["stamp", "--root", slots.base.root, "--ui", slots.base.ui, "--builder", "  npm run build  "]).status).toBe(0);
    expect(JSON.parse(readFileSync(stampPath, "utf8")).builder).toBe("npm run build");
  });
});
async function waitForGone(pid) {
  for (let attempt = 0; attempt < 500; attempt += 1) {
    try { process.kill(pid, 0); } catch { return true; }
    await new Promise((resolveWait) => setTimeout(resolveWait, 10));
  }
  return false;
}
describe("counterexamples runner process hygiene", () => {
  it("kills detached Playwright and Chromium process groups, even after the leader exits", async () => {
    for (const leaderDiesFirst of [false, true]) {
      if (leaderDiesFirst && process.platform === "win32") continue;
      const script = 'const { spawn } = require("node:child_process"); const nested = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore", detached: true }); process.stdout.write(String(nested.pid)); setInterval(() => {}, 1000);';
      const leader = spawn(process.execPath, ["-e", script], { detached: process.platform !== "win32", stdio: ["ignore", "pipe", "ignore"], windowsHide: true });
      const tree = createProcessTree(leader.pid); let nestedPid = 0;
      try {
        const [chunk] = await once(leader.stdout, "data");
        nestedPid = Number(String(chunk).trim());
        expect(nestedPid).toBeGreaterThan(0); expect(() => process.kill(nestedPid, 0)).not.toThrow();
        const closed = once(leader, "close");
        if (leaderDiesFirst) { tree.track(); process.kill(leader.pid, "SIGKILL"); } else tree.signal("SIGKILL");
        await closed; tree.signal("SIGKILL"); expect(await waitForGone(nestedPid)).toBe(true);
      } finally {
        tree.signal("SIGKILL"); tree.stop();
        try { process.kill(nestedPid, "SIGKILL"); } catch { /* already gone */ }
        leader.stdout.destroy();
      }
    }
  });
  it("retries wrapper temp-folder removal", async () => {
    const dir = tempDir(), nested = join(dir, "run-1", "nested");
    mkdirSync(nested, { recursive: true }); writeFileSync(join(nested, "response.json"), "{}");
    let calls = 0;
    const remove = (path) => { calls += 1; if (calls < 3) throw new Error("locked"); rmSync(path, { recursive: true, force: true }); };
    expect(await removeTempDirectory(dir, { attempts: 3, delayMs: 0, remove })).toBe(true);
    expect([calls, existsSync(dir)]).toEqual([3, false]);
    expect(await removeTempDirectory(null)).toBe(true);
    expect(await removeTempDirectory(join(dir, "never"), { attempts: 2, delayMs: 0, remove: () => { throw new Error("locked"); } })).toBe(false);
  });
});
