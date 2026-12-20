// Nested Playwright/Chromium process-tree and wrapper temp-folder helpers for the browser runner.
import { spawnSync } from "node:child_process";
import { rmSync } from "node:fs";
import process from "node:process";
import { clearInterval, setInterval, setTimeout } from "node:timers";
function processRows() {
  const run = spawnSync("ps", ["-axo", "pid=,ppid=,pgid="], { encoding: "utf8" });
  if (run.status !== 0) return [];
  return run.stdout.split("\n").map((line) => line.trim().split(/\s+/).map(Number)).filter(([pid, ppid, pgid]) => pid > 0 && ppid >= 0 && pgid > 0).map(([pid, ppid, pgid]) => ({ pid, ppid, pgid }));
}
/** Tracks a process tree, including descendants detached into their own process groups. */
export function createProcessTree(rootPid) {
  const state = { pids: new Set(rootPid > 0 ? [rootPid] : []), groups: new Set(), ownGroup: null };
  const track = () => {
    if (process.platform === "win32") return;
    const rows = processRows(); if (!rows.length) return;
    const byPid = new Map(rows.map((row) => [row.pid, row])), children = new Map();
    for (const row of rows) children.set(row.ppid, [...(children.get(row.ppid) ?? []), row]);
    if (state.ownGroup === null) state.ownGroup = byPid.get(process.pid)?.pgid ?? -1;
    const queue = [...state.pids], visited = new Set();
    while (queue.length) {
      const pid = queue.pop(); if (visited.has(pid)) continue; visited.add(pid);
      const row = byPid.get(pid); if (row && row.pgid !== state.ownGroup) state.groups.add(row.pgid);
      for (const child of children.get(pid) ?? []) {
        if (child.pid === process.pid) continue;
        state.pids.add(child.pid); if (child.pgid !== state.ownGroup) state.groups.add(child.pgid); queue.push(child.pid);
      }
    }
  };
  const signalOnce = (signal) => {
    if (process.platform === "win32") {
      for (const pid of state.pids) spawnSync("taskkill", ["/PID", String(pid), "/T", "/F"], { stdio: "ignore" });
      return;
    }
    for (const group of state.groups) { try { process.kill(-group, signal); } catch { /* group gone */ } }
    for (const pid of state.pids) { if (pid === process.pid) continue; try { process.kill(pid, signal); } catch { /* process gone */ } }
  };
  track();
  // Keep tracking while the leader lives: once Playwright exits, Chromium is reparented.
  const timer = process.platform === "win32" ? null : setInterval(track, 200);
  timer?.unref?.();
  return { track, signal(signal) { for (let pass = 0; pass < 2; pass += 1) { track(); signalOnce(signal); } }, stop() { if (timer) clearInterval(timer); } };
}
/** Retries removal of the wrapper temp folder; false means every attempt failed. */
export async function removeTempDirectory(dir, { attempts = 5, delayMs = 50, remove = (path) => rmSync(path, { recursive: true, force: true }) } = {}) {
  if (!dir) return true;
  for (let attempt = 0; attempt < attempts; attempt += 1) {
    try { remove(dir); return true; } catch {
      if (attempt + 1 < attempts && delayMs > 0) await new Promise((resolveWait) => setTimeout(resolveWait, delayMs));
    }
  }
  return false;
}
