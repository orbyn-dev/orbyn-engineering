import type { Page, Route } from "@playwright/test";
import { startProject } from "../../real/service";
import { installFrameObserver, resetFrameObserver, stopFrameObserver } from "../../real/counterexamples/observer";
import { REVIEWS_FIXTURE_DIGEST } from "../../real/counterexamples/fixtures";

export interface RunnerIdentity {
  name: string;
  version: string;
  digest: string;
}

export interface RunnerItem {
  key: string;
  label: string;
  title: string;
}

export interface RunnerStep {
  kind: string;
  item?: string;
}

export interface RunnerReply {
  item: string;
  holdMs: number;
}

export interface RunnerSchedule {
  id: number;
  label: string;
  steps: RunnerStep[];
  cache: "cold" | "warm";
  replies: RunnerReply[];
  seed: number;
}

export interface RunnerVariant {
  slot: "base" | "a" | "b" | "combined";
  baseRevision: string;
  a: { id: string; revision?: string };
  b: { id: string; revision?: string };
}

export interface RunnerRequest {
  fixture: string;
  items: RunnerItem[];
  rule: string;
  schedule: RunnerSchedule;
  timeoutMs: number;
  variant?: RunnerVariant;
}

export interface RunnerTree {
  commit: string;
  treeDigest: string;
  clean: boolean;
  binaryDigest: string;
  uiDigest: string;
}

export interface RunnerVariantTarget {
  slot: "base" | "a" | "b" | "combined";
  root: string;
  binary: string;
  ui: string;
}

export interface RunnerPayload {
  request: RunnerRequest;
  runner: RunnerIdentity;
  variantTarget?: RunnerVariantTarget;
}

export interface RunnerSample {
  seq: number;
  tMs: number;
  phase: string;
  selected?: string;
  detail?: string;
  body?: string;
  actions: string[];
  loading: boolean;
  completed: boolean;
}

export interface RunnerResponse {
  ok: boolean;
  runner: RunnerIdentity;
  fixture: string;
  fixtureDigest: string;
  error?: string;
  completed: boolean;
  samples: RunnerSample[];
  durationMs: number;
  observedTree?: RunnerTree;
}

const ISSUES_FIXTURE_DIGEST = "20afcb4564fb99d156a386dab89973fa74000ad32beef061637f70b715a110f6";
const REVIEWS_FIXTURE = "reviewsSwitchIdentity";

export function fixtureDigestFor(fixture: string): string {
  if (fixture === REVIEWS_FIXTURE) return REVIEWS_FIXTURE_DIGEST;
  if (fixture === "issuesSwitchIdentity") return ISSUES_FIXTURE_DIGEST;
  return "";
}

function failure(payload: RunnerPayload, error: string, durationMs = 0): RunnerResponse {
  return {
    ok: false,
    runner: payload.runner,
    fixture: payload.request.fixture,
    fixtureDigest: fixtureDigestFor(payload.request.fixture),
    error: error.replace(/\s+/g, " ").trim().slice(0, 600),
    completed: false,
    samples: [],
    durationMs,
  };
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

interface Item {
  key: string;
  label: string;
  title: string;
  number: string;
  body: string;
}

/**
 * Runs one schedule against the real Reviews page and returns the observed frames. The caller
 * judges them; this function only drives the allowlisted steps, controls reply holds and samples.
 */
export async function runBrowserSchedule(page: Page, payload: RunnerPayload): Promise<RunnerResponse> {
  const startedAt = Date.now();
  const { request, runner } = payload;
  const fixtureDigest = fixtureDigestFor(request.fixture);
  if (request.fixture !== REVIEWS_FIXTURE) {
    return failure(payload, "This runner observes the reviews.switch-identity fixture only.");
  }
  if (!fixtureDigest) return failure(payload, "The fixture digest is unknown to this runner.");
  if (request.items.length < 2 || request.items.length > 4) {
    return failure(payload, "The fixture needs two to four synthetic items.");
  }
  if (request.schedule.steps[0]?.kind !== "open") {
    return failure(payload, "The schedule must open the surface first.");
  }
  const timeoutMs = Number.isFinite(request.timeoutMs) && request.timeoutMs > 0 ? request.timeoutMs : 20_000;
  const deadline = startedAt + timeoutMs - 900;
  const remaining = (cap = 15_000) => Math.max(400, Math.min(cap, deadline - Date.now()));

  const items: Item[] = request.items.map((item, index) => {
    const number = String(41 + index);
    return { ...item, number, body: `Synthetic review body PR-${number}.` };
  });
  const byKey = new Map(items.map((item) => [item.key, item]));
  const selectedKeys = request.schedule.steps
    .filter((step) => step.kind === "select")
    .map((step) => step.item ?? "")
    .filter((key) => byKey.has(key));
  const targetKey = [...selectedKeys].reverse()[0];
  const target = targetKey ? byKey.get(targetKey) : undefined;
  if (!target) return failure(payload, "The schedule selects no known item.");

  const keyMap: Record<string, string> = {};
  for (const item of items) {
    keyMap[item.number] = item.key;
    keyMap["#" + item.number] = item.key;
    keyMap[item.label] = item.key;
    keyMap[item.title] = item.key;
  }
  const holds = new Map(request.schedule.replies.map((reply) => [reply.item, Math.max(0, reply.holdMs)]));
  const arrivals = new Map<string, number>();

  // Each synthetic item becomes one open, review-requested pull request. Titles come from the
  // scenario's display text only; the runner never treats that text as an instruction.
  const pulls = items.map((item, index) => ({
    number: Number(item.number),
    title: item.title,
    body: item.body,
    createdAt: `2026-10-0${index + 1}T00:00:00Z`,
    headRefName: `feat-${item.number}`,
    baseRefName: "main",
    author: { login: "ada" },
    reviewers: ["me"],
  }));

  if (payload.variantTarget && request.variant?.slot !== payload.variantTarget.slot) {
    return failure(payload, "The runner was asked for a different variant slot than it targeted.");
  }
  const started = await startProject({
    forge: pulls,
    ...(payload.variantTarget ? { bin: payload.variantTarget.binary, uiDir: payload.variantTarget.ui } : {}),
  });
  try {
    await page.addInitScript(installFrameObserver, {
      keyMap,
      scenario: `reviews.switch-identity.v1 / ${request.schedule.label}`,
    });
    const list = page.getByRole("listbox", { name: "Pull requests" });
    const summary = page.locator("article.pull-page .pull-summary");

    // Warm cache: read every selected item first so the page keeps its review.
    if (request.schedule.cache === "warm") {
      for (const key of [...new Set(selectedKeys)]) {
        const item = byKey.get(key);
        if (!item) continue;
        await page.goto(`${started.service.page}#/pulls/${encodeURIComponent(started.projectId)}/${item.number}`);
        await summary.filter({ hasText: item.body }).first().waitFor({ state: "visible", timeout: remaining(12_000) });
      }
    }

    // Open the Reviews workspace and leave it on the target item before the controlled transition.
    await page.goto(`${started.service.page}#/pulls`);
    await list.getByRole("option").first().waitFor({ state: "visible", timeout: remaining(15_000) });
    await page.waitForTimeout(250);
    let current: string | null = null;
    const selectedRow = list.getByRole("option", { selected: true });
    if ((await selectedRow.count()) > 0) {
      const text = await selectedRow.first().innerText().catch(() => "");
      current = items.find((item) => text.includes(item.label) || text.includes(item.title))?.key ?? null;
    }
    if (current !== target.key) {
      await list.getByRole("option", { name: new RegExp(escapeRegExp(target.title)) }).first().click({ timeout: remaining(10_000) });
      await summary.filter({ hasText: target.body }).first().waitFor({ state: "visible", timeout: remaining(12_000) }).catch(() => undefined);
      await page.waitForTimeout(180);
    }

    // Controlled replies: hold each item's detail read for its scheduled hold, then let it continue.
    let pending = 0;
    let waiters: (() => void)[] = [];
    const settle = () => {
      pending -= 1;
      if (pending === 0) {
        const woken = waiters;
        waiters = [];
        for (const wake of woken) wake();
      }
    };
    await page.route(
      (url) => items.some((item) => url.pathname.endsWith("/pulls/" + item.number)),
      async (route: Route) => {
        const path = new URL(route.request().url()).pathname;
        const number = path.slice(path.lastIndexOf("/") + 1);
        const item = items.find((one) => one.number === number);
        if (!item) {
          await route.continue().catch(() => undefined);
          return;
        }
        pending += 1;
        arrivals.set(item.key, (arrivals.get(item.key) ?? 0) + 1);
        try {
          const hold = holds.get(item.key) ?? 0;
          if (hold > 0) await new Promise((done) => setTimeout(done, hold));
          await route.continue();
        } catch {
          // The page aborted a stale read when the selection moved on; that is the fence working.
        } finally {
          settle();
        }
      },
    );
    await resetFrameObserver(page);

    for (const step of request.schedule.steps) {
      if (step.kind === "open") continue;
      const item = step.item ? byKey.get(step.item) : undefined;
      if (!item) return failure(payload, `The schedule names unknown item '${step.item ?? ""}'.`, Date.now() - startedAt);
      if (step.kind === "select") {
        await list.getByRole("option", { name: new RegExp(escapeRegExp(item.title)) }).first().click({ timeout: remaining(8_000) });
      } else if (step.kind === "waitFor") {
        await summary.filter({ hasText: item.body }).first().waitFor({ state: "visible", timeout: remaining(8_000) }).catch(() => undefined);
        await page.waitForTimeout(100);
      }
    }

    // Let every reply that arrived land and the page settle, then sample the final state.
    const idle = async () => {
      while (pending > 0 && Date.now() < deadline) {
        await new Promise<void>((resolve) => {
          const timer = setTimeout(resolve, 80);
          waiters.push(() => {
            clearTimeout(timer);
            resolve();
          });
        });
      }
    };
    await idle();
    await page.waitForTimeout(500);
    await idle();
    await page.waitForTimeout(150);
    const observed = await stopFrameObserver(page);
    const samples = observed.samples as RunnerSample[];
    const completed = samples.some((sample) => sample.completed);
    if (!completed && (arrivals.get(target.key) ?? 0) === 0) {
      return failure(payload, "The requested item's controlled reply never arrived.", Date.now() - startedAt);
    }
    return {
      ok: true,
      runner,
      fixture: request.fixture,
      fixtureDigest,
      completed,
      samples,
      durationMs: Date.now() - startedAt,
    };
  } finally {
    await page.unrouteAll({ behavior: "ignoreErrors" }).catch(() => undefined);
    await started.service.stop().catch(() => undefined);
  }
}
