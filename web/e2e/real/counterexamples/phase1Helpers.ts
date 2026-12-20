import { expect, type Page, type Route, type TestInfo } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { installFrameObserver, type CounterexampleSample, type FrameObserverResult } from "./observer";
import { type IdentityVerdict } from "./identityRule";
import { KEY_MAP, REVIEWS_FIXTURE_DIGEST, REVIEWS_FIXTURE_ID, REVIEWS_FIXTURE_NAME, REVIEWS_FIXTURE_VERSION, fixtureDigest, type ReviewItem } from "./fixtures";

export const VIEWPORT = { width: 1500, height: 1000 };
export const EVIDENCE_DIR = resolve(process.cwd(), "test-results/phase1");
export const REVIEWS_FIXTURE = { id: REVIEWS_FIXTURE_ID, digest: REVIEWS_FIXTURE_DIGEST, digestMatchesContract: fixtureDigest(REVIEWS_FIXTURE_NAME, REVIEWS_FIXTURE_VERSION) === REVIEWS_FIXTURE_DIGEST };

export interface FinalStateResult {
  passed: boolean;
  elapsedMs: number;
  error: string | null;
}

export interface LoadingSummary {
  total: number;
  blank: number;
  labeledPrevious: number;
  matchingSelected: number;
  coherent: boolean;
  phases: Record<string, number>;
}

export interface EvidenceBundle {
  scenario: string;
  fixture: { id: string; digest: string; digestMatchesContract: boolean };
  control: Record<string, unknown>;
  conventionalFinalState: FinalStateResult;
  frameAware: IdentityVerdict;
  loading: LoadingSummary | null;
  observer: FrameObserverResult;
}

export async function installObserver(page: Page, scenario: string): Promise<void> {
  await page.setViewportSize(VIEWPORT);
  await page.addInitScript(installFrameObserver, { keyMap: { ...KEY_MAP }, scenario });
}

export async function saveEvidence(testInfo: TestInfo, name: string, bundle: EvidenceBundle): Promise<void> {
  mkdirSync(EVIDENCE_DIR, { recursive: true });
  const path = join(EVIDENCE_DIR, name + ".json");
  writeFileSync(path, JSON.stringify(bundle, null, 2) + "\n");
  await testInfo.attach(name + ".json", { path, contentType: "application/json" });
  const samplesPath = join(EVIDENCE_DIR, name + ".samples.json");
  writeFileSync(samplesPath, JSON.stringify(bundle.observer.samples, null, 2) + "\n");
  await testInfo.attach(name + ".samples.json", { path: samplesPath, contentType: "application/json" });
}

export async function screenshot(page: Page, testInfo: TestInfo, name: string): Promise<void> {
  mkdirSync(EVIDENCE_DIR, { recursive: true });
  const path = join(EVIDENCE_DIR, name + ".png");
  await page.screenshot({ path });
  await testInfo.attach(name + ".png", { path, contentType: "image/png" });
}

export async function within<T>(promise: Promise<T>, ms: number, label: string): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_resolve, reject) => {
        timer = setTimeout(() => reject(new Error(label + " timed out after " + ms + " ms")), ms);
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

/**
 * Conventional final-state coverage: web-first assertions that retry until the settled DOM
 * matches the requested item. This is what an ordinary review test asserts; it waits through a
 * transient mismatch and therefore passes on the deliberately broken fixture.
 */
export async function finalStateCheck(page: Page, item: ReviewItem, timeout = 15_000): Promise<FinalStateResult> {
  const startedAt = Date.now();
  const article = page.locator("article.pull-page");
  const selectedRow = page.getByRole("listbox", { name: "Pull requests" }).getByRole("option", { selected: true });
  try {
    await expect(selectedRow).toContainText(item.label, { timeout });
    await expect(article.locator(".pull-sub-meta").first()).toContainText(item.label, { timeout });
    await expect(article.locator(".pull-summary").first()).toContainText(item.body, { timeout });
    await expect(article.locator('a[href$="/pull/' + item.number + '"]').first()).toBeVisible({ timeout });
    return { passed: true, elapsedMs: Date.now() - startedAt, error: null };
  } catch (error) {
    const message = error instanceof Error ? (error.message.split("\n")[0] ?? error.message) : String(error);
    return { passed: false, elapsedMs: Date.now() - startedAt, error: message };
  }
}

export function summariseLoading(samples: readonly CounterexampleSample[]): LoadingSummary {
  const phases: Record<string, number> = {};
  for (const sample of samples) phases[sample.phase] = (phases[sample.phase] ?? 0) + 1;
  const loading = samples.filter((sample) => sample.loading);
  const blank = loading.filter((sample) => sample.detail === undefined).length;
  const labeledPrevious = loading.filter((sample) => sample.detail !== undefined && sample.selected !== undefined && sample.detail !== sample.selected).length;
  const matchingSelected = loading.filter((sample) => sample.detail !== undefined && sample.detail === sample.selected).length;
  const coherent = loading.every((sample) => (sample.body === undefined || sample.body === sample.detail) && sample.actions.every((target) => target === sample.detail));
  return { total: loading.length, blank, labeledPrevious, matchingSelected, coherent, phases };
}

export function expectSettledSample(sample: CounterexampleSample | undefined, item: ReviewItem): void {
  expect(sample, "the observer recorded a final frame").toBeDefined();
  const last = sample as CounterexampleSample;
  expect(last.selected).toBe(item.key);
  expect(last.detail).toBe(item.key);
  expect(last.body).toBe(item.key);
  expect(last.actions).toEqual([item.key]);
  expect(last.loading).toBe(false);
  expect(last.completed).toBe(true);
  expect(last.phase).toBe("settled");
}

export function expectFramesMatch(observed: FrameObserverResult, verdict: IdentityVerdict): void {
  expect(observed.samples.length).toBeGreaterThan(0);
  expect(verdict.sampleCount).toBe(observed.samples.length);
  expect(verdict.violations).toEqual(observed.violations);
}

/** The identity rule allows blank loading frames. A warm rail should paint the
 * selected row, heading and body continuously, including while revalidating. */
export function expectWarmSwitch(observed: FrameObserverResult, start: string, other: string) {
  expect(observed.meta.truncated).toBe(false);
  const frames = observed.samples.filter((sample) => !sample.mutationBoundary);
  const gap = frames.find(({ selected, detail, body }) => !selected || selected !== detail || selected !== body);
  expect(gap, "warm detail went blank or changed owner during a paint").toBeUndefined();
  const sequence = frames.map((sample) => sample.selected).filter((id, i, all) => id !== all[i - 1]);
  expect(sequence).toEqual([start, other, start]);
}

export function painted(page: Page) {
  return page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
}

export interface HeldReplies {
  arrivals: string[];
  releases: string[];
  arrived(id: string): Promise<void>;
  release(id: string): void;
  settled(id: string): Promise<void>;
}

/**
 * Holds the browser's detail GETs for the given item numbers until each is released, then lets
 * them continue to the real service. This controls reply ordering without inventing any reply.
 */
export async function holdDetailReplies(page: Page, ids: readonly string[], surface: "reviews" | "issues" = "reviews"): Promise<HeldReplies> {
  const itemId = (url: URL) => surface === "issues"
    ? (url.pathname === "/api/issues/item" ? url.searchParams.get("key") : null)
    : url.pathname.match(/\/pulls\/(\d+)$/)?.[1];
  interface Gate {
    wait: Promise<void>;
    release: () => void;
    arrived: Promise<void>;
    markArrived: () => void;
    settled: Promise<void>;
    settle: () => void;
  }
  const gates = new Map<string, Gate>();
  const arrivals: string[] = [];
  const releases: string[] = [];
  for (const id of ids) {
    let release!: () => void;
    let markArrived!: () => void;
    let settle!: () => void;
    const wait = new Promise<void>((done) => { release = done; });
    const arrived = new Promise<void>((done) => { markArrived = done; });
    const settled = new Promise<void>((done) => { settle = done; });
    gates.set(id, { wait, release, arrived, markArrived, settled, settle });
  }
  await page.route(
    (url) => gates.has(itemId(url) ?? ""),
    async (route: Route) => {
      const id = itemId(new URL(route.request().url())) ?? "";
      const gate = gates.get(id);
      if (!gate) {
        await route.continue();
        return;
      }
      if (!arrivals.includes(id)) arrivals.push(id);
      gate.markArrived();
      await gate.wait;
      try {
        await route.continue();
      } catch {
        // The page aborted the stale read when the selection moved on; that is the fence working.
      }
      // Continuing a request is not evidence the response has reached the page.
      const response = await route.request().response();
      if (response) await response.finished();
      gate.settle();
    },
  );
  const gateOf = (id: string): Gate => {
    const gate = gates.get(id);
    if (!gate) throw new Error("No held reply for " + id);
    return gate;
  };
  return {
    arrivals,
    releases,
    arrived: async (id) => { await within(gateOf(id).arrived, 15_000, "reply " + id + " to arrive"); },
    release: (id) => {
      const gate = gateOf(id);
      if (!releases.includes(id)) releases.push(id);
      gate.release();
    },
    settled: async (id) => { await within(gateOf(id).settled, 15_000, "reply " + id + " to settle"); },
  };
}
