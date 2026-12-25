import type { Page, Route } from "@playwright/test";
import { startProject } from "../../real/service";
import { attachMutationBoundaries, installFrameObserver, resetFrameObserver, stopFrameObserver } from "../../real/counterexamples/observer";
import {
  CHIEF_INHERIT_FIXTURE_DIGEST,
  INBOX_DRAFT_FIXTURE_DIGEST,
  REVIEWS_CALIBRATION_FIXTURE_DIGEST,
  REVIEWS_FIXTURE_DIGEST,
  serveReviewsFixture,
} from "../../real/counterexamples/fixtures";
import { runIssuesSchedule, runP6Schedule } from "./runner-surfaces";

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
  tree: string;
  treeDigest: string;
  clean: boolean;
  workspace: string;
  binaryDigest: string;
  uiDigest: string;
  buildStamp?: { builder: string; treeDigest: string; tree: string; commit: string };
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
  mutationBoundary?: boolean;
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
/** Code-owned calibration fixture: the hand-authored broken Reviews page, not a production app. */
const REVIEWS_CALIBRATION_FIXTURE = "reviewsSwitchIdentityFixture";
const CALIBRATION_TRANSIENT_MS = 500;
const CALIBRATION_SETTLE_MS = 700;

export function fixtureDigestFor(fixture: string): string {
  if (fixture === REVIEWS_FIXTURE) return REVIEWS_FIXTURE_DIGEST;
  if (fixture === REVIEWS_CALIBRATION_FIXTURE) return REVIEWS_CALIBRATION_FIXTURE_DIGEST;
  if (fixture === "issuesSwitchIdentity") return ISSUES_FIXTURE_DIGEST;
  if (fixture === "inboxDraftPreservation") return INBOX_DRAFT_FIXTURE_DIGEST;
  if (fixture === "chiefModelInheritance") return CHIEF_INHERIT_FIXTURE_DIGEST;
  return "";
}

export function failure(payload: RunnerPayload, error: string, durationMs = 0): RunnerResponse {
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

export interface PreparedItem {
  key: string;
  label: string;
  title: string;
  number: string;
  body: string;
}

export interface PreparedSchedule {
  deadline: number;
  remaining: (cap?: number) => number;
  items: PreparedItem[];
  byKey: Map<string, PreparedItem>;
  selectedKeys: string[];
  target: PreparedItem;
  keyMap: Record<string, string>;
  holds: Map<string, number>;
  arrivals: Map<string, number>;
}

export function prepareSchedule(
  payload: RunnerPayload,
  startedAt: number,
  bodyFor: (number: string) => string,
): { ok: true; schedule: PreparedSchedule } | { ok: false; response: RunnerResponse } {
  const { request } = payload;
  if (request.items.length < 2 || request.items.length > 4) {
    return { ok: false, response: failure(payload, "The fixture needs two to four synthetic items.") };
  }
  if (request.schedule.steps[0]?.kind !== "open") {
    return { ok: false, response: failure(payload, "The schedule must open the surface first.") };
  }
  const timeoutMs = Number.isFinite(request.timeoutMs) && request.timeoutMs > 0 ? request.timeoutMs : 20_000;
  const deadline = startedAt + timeoutMs - 900;
  const remaining = (cap = 15_000) => Math.max(400, Math.min(cap, deadline - Date.now()));
  const items: PreparedItem[] = request.items.map((item, index) => {
    const number = String(41 + index);
    return { ...item, number, body: bodyFor(number) };
  });
  const byKey = new Map(items.map((item) => [item.key, item]));
  const selectedKeys = request.schedule.steps
    .filter((step) => step.kind === "select")
    .map((step) => step.item ?? "")
    .filter((key) => byKey.has(key));
  const targetKey = [...selectedKeys].reverse()[0];
  const target = targetKey ? byKey.get(targetKey) : undefined;
  if (!target) return { ok: false, response: failure(payload, "The schedule selects no known item.") };
  const keyMap: Record<string, string> = {};
  for (const item of items) {
    for (const raw of [item.number, "#" + item.number, item.label, item.title]) {
      if (raw) keyMap[raw] = item.key;
    }
  }
  const holds = new Map(request.schedule.replies.map((reply) => [reply.item, Math.max(0, reply.holdMs)]));
  const arrivals = new Map<string, number>();
  return { ok: true, schedule: { deadline, remaining, items, byKey, selectedKeys, target, keyMap, holds, arrivals } };
}

export async function installControlledReplies(
  page: Page,
  schedule: PreparedSchedule,
  matchUrl: (url: URL) => boolean,
  numberFromUrl: (url: URL) => string,
): Promise<() => Promise<void>> {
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
  await page.route(matchUrl, async (route: Route) => {
    const number = numberFromUrl(new URL(route.request().url()));
    const item = schedule.items.find((one) => one.number === number);
    if (!item) {
      await route.continue().catch(() => undefined);
      return;
    }
    pending += 1;
    schedule.arrivals.set(item.key, (schedule.arrivals.get(item.key) ?? 0) + 1);
    try {
      const hold = schedule.holds.get(item.key) ?? 0;
      if (hold > 0) await new Promise((done) => setTimeout(done, hold));
      await route.continue();
    } catch {
      // The page aborted a stale read when the selection moved on; that is the fence working.
    } finally {
      settle();
    }
  });
  return async () => {
    while (pending > 0 && Date.now() < schedule.deadline) {
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, 80);
        waiters.push(() => {
          clearTimeout(timer);
          resolve();
        });
      });
    }
  };
}

export async function driveScheduleSteps(
  payload: RunnerPayload,
  startedAt: number,
  byKey: Map<string, PreparedItem>,
  handlers: {
    select: (item: PreparedItem) => Promise<void>;
    waitFor: (item: PreparedItem) => Promise<void>;
  },
): Promise<RunnerResponse | null> {
  for (const step of payload.request.schedule.steps) {
    if (step.kind === "open") continue;
    const item = step.item ? byKey.get(step.item) : undefined;
    if (!item) return failure(payload, `The schedule names unknown item '${step.item ?? ""}'.`, Date.now() - startedAt);
    if (step.kind === "select") await handlers.select(item);
    else if (step.kind === "waitFor") await handlers.waitFor(item);
  }
  return null;
}

/**
 * Runs one schedule against the real Reviews page and returns the observed frames. The caller
 * judges them; this function only drives the allowlisted steps, controls reply holds and samples.
 */
export async function runBrowserSchedule(page: Page, payload: RunnerPayload): Promise<RunnerResponse> {
  // A variant request must name a variant build and a fixture that can be observed per variant.
  // The calibration page is a single static hand-authored page; it can never attest four trees.
  if (payload.request.variant) {
    if (
      payload.request.fixture === REVIEWS_CALIBRATION_FIXTURE ||
      payload.request.fixture === "inboxDraftPreservation" ||
      payload.request.fixture === "chiefModelInheritance"
    ) {
      return failure(payload, "This runner cannot observe variants for a static hand-authored fixture.");
    }
    if (!payload.variantTarget) {
      return failure(payload, "The runner was not given a variant build for this observation.");
    }
  }
  if (payload.request.fixture === REVIEWS_CALIBRATION_FIXTURE) {
    return runCalibrationSchedule(page, payload);
  }
  const startedAt = Date.now();
  const { request, runner } = payload;
  const fixtureDigest = fixtureDigestFor(request.fixture);
  if (request.fixture === "issuesSwitchIdentity") {
    return runIssuesSchedule(page, payload);
  }
  if (request.fixture === "inboxDraftPreservation") {
    return runP6Schedule(page, payload, "inbox");
  }
  if (request.fixture === "chiefModelInheritance") {
    return runP6Schedule(page, payload, "chief");
  }
  if (request.fixture !== REVIEWS_FIXTURE) {
    return failure(payload, "This runner observes only the allowlisted fixtures.");
  }
  if (!fixtureDigest) return failure(payload, "The fixture digest is unknown to this runner.");
  const prepared = prepareSchedule(payload, startedAt, (number) => `Synthetic review body PR-${number}.`);
  if (!prepared.ok) return prepared.response;
  const { schedule } = prepared;
  const { remaining, items, byKey, selectedKeys, target, keyMap, arrivals } = schedule;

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
    const idle = await installControlledReplies(
      page,
      schedule,
      (url) => items.some((item) => url.pathname.endsWith("/pulls/" + item.number)),
      (url) => url.pathname.slice(url.pathname.lastIndexOf("/") + 1),
    );
    await resetFrameObserver(page);

    const stepError = await driveScheduleSteps(payload, startedAt, byKey, {
      select: async (item) => {
        await list.getByRole("option", { name: new RegExp(escapeRegExp(item.title)) }).first().click({ timeout: remaining(8_000) });
      },
      waitFor: async (item) => {
        await summary.filter({ hasText: item.body }).first().waitFor({ state: "visible", timeout: remaining(8_000) }).catch(() => undefined);
        await page.waitForTimeout(100);
      },
    });
    if (stepError) return stepError;

    // Let every reply that arrived land and the page settle, then sample the final state.
    await idle();
    await page.waitForTimeout(500);
    await idle();
    await page.waitForTimeout(150);
    const observed = await stopFrameObserver(page);
    const samples = attachMutationBoundaries(observed.samples, observed.meta.mutationBoundaries) as RunnerSample[];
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

/**
 * Runs one schedule against the hand-authored broken Reviews calibration page and returns the
 * observed frames. This is a code-owned calibration fixture, not the production app: the page
 * always shows #41 (`old`) and #42 (`new`), and selecting a row shows its heading while the
 * previous body and enabled actions remain for 500 ms before settling on the correct final state.
 * The caller judges the frames; the runner only drives the allowlisted steps and samples.
 */
async function runCalibrationSchedule(page: Page, payload: RunnerPayload): Promise<RunnerResponse> {
  const startedAt = Date.now();
  const { request, runner } = payload;
  const fixtureDigest = fixtureDigestFor(request.fixture);
  if (!fixtureDigest) return failure(payload, "The fixture digest is unknown to this runner.");
  if (request.items.length !== 2) {
    return failure(payload, "The calibration fixture shows exactly two synthetic items (#41 and #42).");
  }
  if (request.schedule.steps[0]?.kind !== "open") {
    return failure(payload, "The schedule must open the surface first.");
  }
  const timeoutMs = Number.isFinite(request.timeoutMs) && request.timeoutMs > 0 ? request.timeoutMs : 20_000;
  const deadline = startedAt + timeoutMs - 900;
  const remaining = (cap = 10_000) => Math.max(400, Math.min(cap, deadline - Date.now()));

  // The fixture's rows are #41 and #42; scenario items map by index (0 -> #41, 1 -> #42).
  const items = request.items.map((item, index) => ({ key: item.key, number: String(41 + index) }));
  const byKey = new Map(items.map((item) => [item.key, item]));
  const keyMap: Record<string, string> = {};
  for (const [index, item] of request.items.entries()) {
    const number = String(41 + index);
    for (const raw of [number, "#" + number, item.label, item.title]) keyMap[raw] = item.key;
  }

  try {
    await page.addInitScript(installFrameObserver, {
      keyMap,
      scenario: `reviews.switch-identity-fixture.v1 / ${request.schedule.label}`,
    });
    await page.goto(await serveReviewsFixture(page, { mode: "broken", transientMs: CALIBRATION_TRANSIENT_MS }));
    await page.locator("[data-fx-option='41']").waitFor({ state: "visible", timeout: remaining() });
    await resetFrameObserver(page);

    for (const step of request.schedule.steps) {
      if (step.kind === "open") continue;
      const item = step.item ? byKey.get(step.item) : undefined;
      if (!item) return failure(payload, `The schedule names unknown item '${step.item ?? ""}'.`, Date.now() - startedAt);
      if (step.kind === "select") {
        // The hand-authored page has no network replies; selecting a row starts its transient.
        await page.locator(`[data-fx-option='${item.number}']`).click({ timeout: remaining(8_000) });
      } else if (step.kind === "waitFor") {
        // Wait until the fixture reports the item selected and finalised (its body/actions follow).
        await page
          .waitForFunction(
            (number) => {
              const fixture = window.__fixture;
              if (!fixture) return false;
              const state = fixture.state();
              return state.selected === number && state.finalised;
            },
            item.number,
            { timeout: remaining(8_000) },
          )
          .catch(() => undefined);
      }
    }

    // Let the 500 ms transient finish and the page settle, so a completed frame is sampled too.
    await page.waitForTimeout(Math.max(0, Math.min(CALIBRATION_SETTLE_MS, deadline - Date.now())));
    const observed = await stopFrameObserver(page);
    const samples = attachMutationBoundaries(observed.samples, observed.meta.mutationBoundaries) as RunnerSample[];
    return {
      ok: true,
      runner,
      fixture: request.fixture,
      fixtureDigest,
      completed: samples.some((sample) => sample.completed),
      samples,
      durationMs: Date.now() - startedAt,
    };
  } finally {
    await page.unrouteAll({ behavior: "ignoreErrors" }).catch(() => undefined);
  }
}
