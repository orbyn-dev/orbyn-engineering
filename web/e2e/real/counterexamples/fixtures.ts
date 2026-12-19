/**
 * Counterexamples Phase 1 fixtures for Reviews identity.
 *
 * Two flavours share one synthetic scenario: item `old` is pull request #41 and item `new` is
 * pull request #42, with labels/titles/bodies the observer maps back to the item keys.
 *
 * - `realReviewsFixtures` seeds the real service's stand-in `gh` for the real Reviews page.
 * - `serveReviewsFixture` serves the hand-authored Reviews-style fixture (kept in `fixtures/`),
 *   which has deliberately broken and valid slow-loading modes and an empty page control.
 *
 * Fixture ids/digests match `orbyn-core::crew::counterexamples::scenario`:
 * `fixture_digest = sha256("orbyn-counterexample-fixture:v1:<fixture id>")`.
 *
 * The third closed fixture, `reviews.switch-identity-fixture.v1`, is the code-owned calibration
 * fixture: the hand-authored broken Reviews page kept in `fixtures/`, served through the browser
 * runner. It is test scaffolding, not a production app; the clean real Reviews page stays the
 * positive control.
 */
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import type { PullFixture } from "../service";

export const REVIEWS_FIXTURE_NAME = "reviews.switch-identity";
export const REVIEWS_FIXTURE_VERSION = "1";
export const REVIEWS_FIXTURE_ID = REVIEWS_FIXTURE_NAME + ".v" + REVIEWS_FIXTURE_VERSION;
export const REVIEWS_FIXTURE_DIGEST = "18374e65d693c93ddc12b80305a3aeaaa7b76b80e1fb0949a0cb9a169f201bb6";
/** Calibration fixture: the hand-authored broken Reviews page (not a production app). */
export const REVIEWS_CALIBRATION_FIXTURE_NAME = "reviews.switch-identity-fixture";
export const REVIEWS_CALIBRATION_FIXTURE_VERSION = "1";
export const REVIEWS_CALIBRATION_FIXTURE_ID = REVIEWS_CALIBRATION_FIXTURE_NAME + ".v" + REVIEWS_CALIBRATION_FIXTURE_VERSION;
export const REVIEWS_CALIBRATION_FIXTURE_DIGEST = "e09a5af287802e6207365cbae5e22db918de42a7ae9006ec3ae83d05dcae79ea";
export const ISSUES_FIXTURE_NAME = "issues.switch-identity";
export const ISSUES_FIXTURE_VERSION = "1";
export const ISSUES_FIXTURE_ID = ISSUES_FIXTURE_NAME + ".v" + ISSUES_FIXTURE_VERSION;
export const ISSUES_FIXTURE_DIGEST = "20afcb4564fb99d156a386dab89973fa74000ad32beef061637f70b715a110f6";
export const INBOX_DRAFT_FIXTURE_NAME = "inbox.draft-preservation";
export const INBOX_DRAFT_FIXTURE_DIGEST = "b29c7d656f7e27cbe055133205f203a2d69c4fb05ecc50802ca5b4444ec9695c";
export const CHIEF_INHERIT_FIXTURE_NAME = "chief.model-inheritance";
export const CHIEF_INHERIT_FIXTURE_DIGEST = "2309e72f689d350b316316f832a3a3c78198a4a19da433028f15ac8a0acc3b87";
export type P6Fixture = "inbox" | "chief";

/** Serves one hand-authored P6 fixture page on `FIXTURE_ORIGIN`. */
export interface P6FixtureOptions {
  mode?: "ok" | "broken" | "empty" | "labeled" | "blank" | "labeled-actions";
  transientMs?: number;
  hold?: boolean;
}

export async function serveP6Fixture(page: Page, fixture: P6Fixture, options: P6FixtureOptions = {}): Promise<string> {
  const file = fixture === "inbox" ? "inbox-draft.html" : "chief-inherit.html";
  const body = readFileSync(new URL("./fixtures/" + file, import.meta.url), "utf8");
  await page.route((url) => url.origin === FIXTURE_ORIGIN, async (route) => {
    await route.fulfill({ status: 200, contentType: "text/html; charset=utf-8", body });
  });
  const query = new URLSearchParams({
    mode: options.mode === "empty" || options.mode === "broken" ? options.mode : "ok",
    ms: String(options.transientMs ?? 500),
    hold: options.hold === true ? "1" : "0",
  });
  return FIXTURE_ORIGIN + "/" + fixture + "?" + query.toString();
}

/** The digest `orbyn-core` expects: sha256("orbyn-counterexample-fixture:v<version>:<name>"). */
export function fixtureDigest(fixtureName: string, version = "1"): string {
  return createHash("sha256").update("orbyn-counterexample-fixture:v" + version + ":" + fixtureName).digest("hex");
}

export interface ReviewItem {
  /** Synthetic scenario key, the value samples record. */
  key: "old" | "new";
  /** Display label the fixture draws, e.g. `#41`. */
  label: string;
  /** Numeric pull request number behind the label, e.g. `41`. */
  number: string;
  /** Title the fixture draws. */
  title: string;
  /** Review body the fixture draws; its `PR-<number>` marker names the body's owner. */
  body: string;
}

export const OLD_ITEM: ReviewItem = { key: "old", label: "#41", number: "41", title: "First review", body: "Synthetic review body PR-41." };
export const NEW_ITEM: ReviewItem = { key: "new", label: "#42", number: "42", title: "Second review", body: "Synthetic review body PR-42." };
export const REVIEW_ITEMS: readonly ReviewItem[] = [OLD_ITEM, NEW_ITEM];

/** The `ScenarioItem` subset (`key`, `label`, `title`) in item order. */
export const SCENARIO_ITEMS = REVIEW_ITEMS.map(({ key, label, title }) => ({ key, label, title }));

/** Every raw identifier the DOM may show for an item (number, `#number`, title) -> item key. */
export const KEY_MAP: Readonly<Record<string, string>> = Object.fromEntries(
  REVIEW_ITEMS.flatMap((item) => [[item.number, item.key], [item.label, item.key], [item.title, item.key]]),
);

export function reviewItem(key: ReviewItem["key"]): ReviewItem {
  const item = REVIEW_ITEMS.find((entry) => entry.key === key);
  if (!item) throw new Error("Unknown review item: " + key);
  return item;
}

const pullOf = (item: ReviewItem): PullFixture => ({
  number: Number(item.number),
  title: item.title,
  body: item.body,
  createdAt: item.key === "old" ? "2026-10-01T00:00:00Z" : "2026-10-02T00:00:00Z",
  headRefName: "feat-" + item.number,
  baseRefName: "main",
  author: { login: "ada" },
  // The viewer is asked to review both, so the loaded page offers enabled review actions.
  reviewers: ["me"],
});

/** Fixtures for `startProject({ forge: realReviewsFixtures })`: two open, review-requested PRs. */
export const realReviewsFixtures: PullFixture[] = REVIEW_ITEMS.map(pullOf);

export const FIXTURE_ORIGIN = "http://counterexample.orbyn.test";

/**
 * Modes of the hand-authored Reviews-style fixture:
 * - `broken`: header names the newly selected item while the old body and enabled actions remain
 *   (a short transient; then the final state is correct).
 * - `blank`: legitimate slow loading with a blank/skeleton panel (no detail, body or actions).
 * - `labeled`: legitimate slow loading with the previous item still clearly labelled (detail and
 *   body name the previous item, enabled actions hidden) while the new row is selected.
 * - `labeled-actions`: negative control: the previous item stays labelled while its enabled review
 *   actions remain live, so a loading frame is an action mismatch (selected row vs enabled owner).
 * - `empty`: an empty Reviews page; nothing can pass.
 */
export type FixtureMode = "broken" | "blank" | "labeled" | "labeled-actions" | "empty";

export interface FixtureOptions {
  mode: FixtureMode;
  /** Duration of the transient state when `hold` is false (default 500 ms). */
  transientMs?: number;
  /** Keep the transient state until `window.__fixture.release()` is called. */
  hold?: boolean;
}

export interface HandAuthoredFixtureState {
  selected: string;
  mode: string;
  hold: boolean;
  transientMs: number;
  transient: boolean;
  finalised: boolean;
  phase?: string;
  draftVisible?: boolean;
}

declare global {
  interface Window {
    __fixture?: {
      release(): void;
      state(): HandAuthoredFixtureState;
    };
  }
}

const fixtureHtml = (name: "reviews.html" | "issues.html" | "empty.html"): string => readFileSync(new URL("./fixtures/" + name, import.meta.url), "utf8");

/** Serves the hand-authored Issues fixture on `FIXTURE_ORIGIN` and returns the URL to open. */
export async function serveIssuesFixture(page: Page, options: FixtureOptions): Promise<string> {
  const body = options.mode === "empty" ? fixtureHtml("empty.html") : fixtureHtml("issues.html");
  await page.route((url) => url.origin === FIXTURE_ORIGIN, async (route) => {
    await route.fulfill({ status: 200, contentType: "text/html; charset=utf-8", body });
  });
  if (options.mode === "empty") return FIXTURE_ORIGIN + "/empty";
  const query = new URLSearchParams({
    mode: options.mode,
    ms: String(options.transientMs ?? 500),
    hold: options.hold === true ? "1" : "0",
  });
  return FIXTURE_ORIGIN + "/issues?" + query.toString();
}

/** Serves the hand-authored fixture on `FIXTURE_ORIGIN` and returns the URL to open. */
export async function serveReviewsFixture(page: Page, options: FixtureOptions): Promise<string> {
  const body = options.mode === "empty" ? fixtureHtml("empty.html") : fixtureHtml("reviews.html");
  await page.route((url) => url.origin === FIXTURE_ORIGIN, async (route) => {
    await route.fulfill({ status: 200, contentType: "text/html; charset=utf-8", body });
  });
  if (options.mode === "empty") return FIXTURE_ORIGIN + "/empty";
  const query = new URLSearchParams({
    mode: options.mode,
    ms: String(options.transientMs ?? 500),
    hold: options.hold === true ? "1" : "0",
  });
  return FIXTURE_ORIGIN + "/reviews?" + query.toString();
}

/** Ends a held transient state early; the fixture then shows its correct final state. */
export async function releaseHandAuthoredFixture(page: Page): Promise<void> {
  await page.evaluate(() => {
    const fixture = window.__fixture;
    if (!fixture) throw new Error("The hand-authored Reviews fixture is not ready.");
    fixture.release();
  });
}

export async function readHandAuthoredFixtureState(page: Page): Promise<HandAuthoredFixtureState> {
  return page.evaluate(() => {
    const fixture = window.__fixture;
    if (!fixture) throw new Error("The hand-authored Reviews fixture is not ready.");
    return fixture.state();
  });
}
