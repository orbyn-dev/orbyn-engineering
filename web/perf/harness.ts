import { type Page } from "@playwright/test";
import { readdirSync, readFileSync } from "node:fs";

/** Timing, memory and page-side journey helpers for the Kernel perf matrix. Linux-only memory probes return null elsewhere. */

export const now = () => performance.now();
export const round = (value: number) => +value.toFixed(2);
export type Stats = { n: number; p50: number; p95: number; mean: number; min: number; max: number };
export const sorted = (xs: number[]) => [...xs].sort((a, b) => a - b);
export const median = (xs: number[]) => {
  const s = sorted(xs); const n = s.length;
  return n === 0 ? 0 : n % 2 === 1 ? s[(n - 1) / 2]! : (s[n / 2 - 1]! + s[n / 2]!) / 2;
};
export const pct = (xs: number[], p: number) => { const s = sorted(xs); return s.length === 0 ? 0 : s[Math.min(s.length - 1, Math.ceil(s.length * p) - 1)]!; };
export const stats = (xs: number[]): Stats => ({ n: xs.length, p50: round(median(xs)), p95: round(pct(xs, 0.95)), mean: round(xs.reduce((a, b) => a + b, 0) / Math.max(1, xs.length)), min: round(Math.min(...xs)), max: round(Math.max(...xs)) });

export type Target = {
  /** Every selector must match a visible, active element. */
  selectors?: string[];
  /** Match text within the first selector, or the body if there is no selector. */
  anyText?: string[];
  /** The selector must be absent instead of present. */
  hiddenSelector?: string;
  /** The hash must include this fragment (e.g. the target thread id). */
  urlIncludes?: string;
  /** The hash must equal this value (e.g. "#/" for home). */
  hashEquals?: string;
  /** Default true: start at pointerdown. False starts when injected (for history back). */
  pointer?: boolean;
};

export type Journey = { page_ms: number; wall_ms: number };

/**
 * Measures a user gesture to a visible (or hidden) sentinel on the page itself, with Node wall time only
 * as a secondary number. Injects a rAF poll before the action, so Playwright polling/round-trip is excluded
 * from `page_ms`.
 */
export async function journey(page: Page, action: () => Promise<void>, target: Target, timeout = 30_000): Promise<Journey> {
  const pointer = target.pointer ?? true;
  await page.evaluate(({ target, pointer }) => {
    const w = window as unknown as { __journey?: { start: number; end: number; done: boolean } };
    w.__journey = { start: 0, end: 0, done: false };
    const markStart = () => { if (!w.__journey!.start) w.__journey!.start = performance.now(); };
    if (!pointer) markStart();
    else document.addEventListener("pointerdown", markStart, { capture: true, once: true });
    const matches = () => {
      if (target.hiddenSelector) return document.querySelector(target.hiddenSelector) === null;
      if (target.hashEquals !== undefined && window.location.hash !== target.hashEquals) return false;
      if (target.urlIncludes && !window.location.hash.includes(target.urlIncludes)) return false;
      const selectors = target.selectors ?? [];
      const roots = selectors.map((selector) =>
        Array.from(document.querySelectorAll<HTMLElement>(selector)).find(
          (element) => !element.closest("[inert]") && element.checkVisibility({ visibilityProperty: true }),
        ),
      );
      if (roots.some((root) => !root)) return false;
      if (target.anyText?.length) {
        const content = (roots[0] ?? document.body).innerText;
        if (!target.anyText.some((text) => content.includes(text))) return false;
      }
      return selectors.length > 0 || Boolean(target.anyText?.length) || target.urlIncludes !== undefined || target.hashEquals !== undefined;
    };
    const started = performance.now();
    const check = () => {
      if (!w.__journey!.start) { requestAnimationFrame(check); return; }
      if (matches()) {
        requestAnimationFrame(() => { w.__journey!.end = performance.now(); w.__journey!.done = true; });
        return;
      }
      if (performance.now() - started > 30_000) return;
      requestAnimationFrame(check);
    };
    requestAnimationFrame(check);
  }, { target, pointer });
  const wallStart = now();
  await action();
  await page.waitForFunction(() => (window as unknown as { __journey?: { done: boolean } }).__journey?.done === true, null, { timeout });
  const wall_ms = now() - wallStart;
  const page_ms = await page.evaluate(() => {
    const j = (window as unknown as { __journey: { start: number; end: number } }).__journey;
    return Math.max(0, j.end - j.start);
  });
  return { page_ms: round(page_ms), wall_ms: round(wall_ms) };
}

/** Resolves after a fixed quiet window measured by animation frames (no test `waitForTimeout`). */
export async function quietFrames(page: Page, ms: number) {
  await page.evaluate((duration) => new Promise<void>((resolve) => {
    const started = performance.now();
    const step = () => { if (performance.now() - started >= duration) resolve(); else requestAnimationFrame(step); };
    requestAnimationFrame(step);
  }), ms);
}

export async function twoFrames(page: Page) {
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
}

/** Clears resource timings before one measured action, then reads requests matching a URL fragment. */
export async function clearResources(page: Page) {
  await page.evaluate(() => performance.clearResourceTimings());
}

export async function readResources(page: Page, fragment: string) {
  // Match the exact pathname (e.g. /session-plan, not /session-plan/history).
  return page.evaluate((needle) => performance.getEntriesByType("resource")
    .filter((entry) => { try { return new URL(entry.name).pathname.endsWith(needle); } catch { return entry.name.includes(needle); } })
    .map((entry) => ({ name: entry.name.split("?")[0]!, duration_ms: +entry.duration.toFixed(2), transfer_size: (entry as PerformanceResourceTiming).transferSize ?? 0 })), fragment);
}

function procEntries() {
  try { return readdirSync("/proc").filter((name) => /^\d+$/.test(name)); } catch { return []; }
}

function procText(pid: string, file: string): string | null {
  try { return readFileSync(`/proc/${pid}/${file}`, "utf8"); } catch { return null; }
}

function rssMbFromStatus(status: string | null): number | null {
  const match = status?.match(/VmRSS:\s+(\d+)\s+kB/);
  return match ? +(Number(match[1]) / 1024).toFixed(1) : null;
}

/** Daemon process RSS (Linux /proc), matched by the service's data directory in its command line. */
export function daemonRssMb(dataDir: string): number | null {
  for (const pid of procEntries()) {
    const command = procText(pid, "cmdline");
    if (!command?.includes(dataDir)) continue;
    const rss = rssMbFromStatus(procText(pid, "status"));
    if (rss !== null) return rss;
  }
  return null;
}

/** All headless Chromium helper processes on this host: RSS from status, PSS from smaps_rollup. */
export function browserTreeMemory(): { rss_mb: number; pss_mb: number | null; processes: number } | null {
  let rss = 0; let pss = 0; let sawPss = false; let processes = 0;
  for (const pid of procEntries()) {
    const command = procText(pid, "cmdline");
    if (!command || !/headless[-_]shell|chrome-headless-shell/.test(command)) continue;
    const rssOne = rssMbFromStatus(procText(pid, "status"));
    if (rssOne === null) continue;
    processes += 1; rss += rssOne;
    const rollup = procText(pid, "smaps_rollup");
    const match = rollup?.match(/^Pss:\s+(\d+)\s+kB/m);
    if (match) { sawPss = true; pss += Number(match[1]) / 1024; }
  }
  return processes === 0 ? null : { rss_mb: round(rss), pss_mb: sawPss ? round(pss) : null, processes };
}

export function deltaPct(a: number | null, b: number | null): number | null {
  return a === null || b === null || a === 0 ? null : round(((b - a) / a) * 100);
}
