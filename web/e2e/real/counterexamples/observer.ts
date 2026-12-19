/**
 * Frame-level identity observer for Orbyn Counterexamples Phase 1 (Reviews).
 *
 * `installFrameObserver` is injected with `page.addInitScript(installFrameObserver, config)`,
 * so it runs at document start before the app's scripts. It is fully self-contained: nothing
 * outside the function body is captured at runtime, because Playwright serialises the function
 * into the page.
 *
 * Contract `orbyn.counterexamples.frame-observer.v1`:
 * - `samples` match `orbyn-contracts::crew::counterexamples::CounterexampleSample` exactly
 *   (camelCase, closed): { seq, tMs, phase, selected?, detail?, body?, actions[], loading, completed }.
 * - `selected` / `detail` / `body` are the scenario's synthetic item keys (for example `old` / `new`),
 *   mapped from the DOM through `config.keyMap`; an absent field means the frame shows no such item.
 * - `tMs` is integer milliseconds since the observer was installed or last reset; `seq` starts at 0.
 * - `phase` is the semantic state of the frame: `idle` | `loading` | `settling` | `switching` | `settled`.
 * - Samples are taken at every animation-frame boundary, at every DOM-mutation batch, and once more
 *   when the observer stops. `meta.mutationBoundaries` lists the seqs taken at a DOM-mutation
 *   boundary; every other seq is a frame boundary (rAF or settle).
 *
 * The identity rule is judged from `samples` by `identityRule.ts`; `violations` here is the same
 * reference judgement computed as the frames are recorded.
 */
import type { Page } from "@playwright/test";

export const FRAME_OBSERVER_CONTRACT = "orbyn.counterexamples.frame-observer.v1" as const;
export const IDENTITY_RULE = "identity" as const;

/** Where the sample was taken. `raf` and `settle` are frame boundaries; `mutation` is a DOM boundary. */
export type SamplingBoundary = "raf" | "mutation" | "settle";

/** The identity mismatches a frame can show. `notCompleted` is a run outcome, not a frame mismatch. */
export type IdentityViolationKind = "bodyMismatch" | "actionMismatch" | "detailMismatch";

/** Exactly the wire shape of `CounterexampleSample` (camelCase; optional fields omitted when absent). */
export interface CounterexampleSample {
  seq: number;
  tMs: number;
  phase: string;
  selected?: string;
  detail?: string;
  body?: string;
  actions: string[];
  loading: boolean;
  completed: boolean;
  /** Present when the sample was taken at a DOM-mutation boundary. */
  mutationBoundary?: boolean;
}

/** One violating frame: the primary kind first, plus every kind seen on that frame. */
export interface FrameViolation {
  seq: number;
  tMs: number;
  phase: string;
  kind: IdentityViolationKind;
  kinds: IdentityViolationKind[];
  message: string;
}

export interface ObserverMark {
  tMs: number;
  name: string;
}

export interface FrameObserverMeta {
  /** Path and hash only, never the query string (the real service's page token lives there). */
  url: string;
  userAgent: string;
  viewport: { width: number; height: number };
  devicePixelRatio: number;
  keyMap: Record<string, string>;
  scenario: string | null;
  sampleCount: number;
  violationCount: number;
  truncated: boolean;
  mutationBoundaries: number[];
  durationMs: number;
}

export interface FrameObserverResult {
  contract: typeof FRAME_OBSERVER_CONTRACT;
  rule: typeof IDENTITY_RULE;
  samples: CounterexampleSample[];
  violations: FrameViolation[];
  marks: ObserverMark[];
  meta: FrameObserverMeta;
}

export interface FrameObserverApi {
  readonly contract: typeof FRAME_OBSERVER_CONTRACT;
  readonly rule: typeof IDENTITY_RULE;
  /** Start sampling if stopped (installing starts it automatically). */
  start(): void;
  /** Clear samples, violations, marks and the clock; sampling continues from this point. */
  reset(): void;
  /** Record a named moment on the observer's clock, for evidence timelines. */
  mark(name: string): void;
  /** Take an explicit frame-boundary sample now. */
  sample(): CounterexampleSample;
  /** Flush a final frame-boundary sample, stop sampling and return the result. */
  stop(): FrameObserverResult;
  /** Read the result so far without stopping sampling. */
  result(): FrameObserverResult;
}

export type ObserverSurface = "reviews" | "issues" | "inbox" | "chief";

export interface ObserverConfig {
  /** Maps a raw identifier read from the DOM (e.g. "41", "#41", "First review") to an item key. */
  keyMap?: Record<string, string>;
  /** Optional evidence label echoed in `meta.scenario`. */
  scenario?: string;
  /** Which allowlisted product surface to read; defaults to the Reviews page. */
  surface?: ObserverSurface;
}

declare global {
  interface Window {
    __orbynFrameObserver?: FrameObserverApi;
  }
}

export function installFrameObserver(config?: ObserverConfig): void {
  if (window.__orbynFrameObserver) return;
  const CONTRACT = "orbyn.counterexamples.frame-observer.v1" as const;
  const MAX_SAMPLES = 20_000;
  const keyMap: Record<string, string> = config && config.keyMap ? config.keyMap : {};
  const rawSurface = config && config.surface ? config.surface : "reviews";
  const surface: ObserverSurface = rawSurface === "issues" || rawSurface === "inbox" || rawSurface === "chief" ? rawSurface : "reviews";
  let samples: CounterexampleSample[] = [];
  let violations: FrameViolation[] = [];
  let marks: ObserverMark[] = [];
  let mutationBoundaries: number[] = [];
  let seq = 0;
  let truncated = false;
  let originMs = performance.now();
  let stoppedAtMs: number | null = null;
  let sampling = false;
  let rafId: number | null = null;
  let mutationObserver: MutationObserver | null = null;

  const elapsed = (): number => Math.max(0, Math.round(performance.now() - originMs));

  const isVisible = (el: Element | null): boolean => {
    if (el === null || !el.isConnected) return false;
    if (el.getClientRects().length === 0) return false;
    const style = getComputedStyle(el);
    return style.visibility !== "hidden" && style.display !== "none";
  };

  const resolveKey = (raw: string): string => {
    const trimmed = raw.trim();
    const bare = trimmed.replace(/^#/, "");
    for (const candidate of [trimmed, "#" + bare, bare]) {
      const mapped = keyMap[candidate];
      if (typeof mapped === "string" && mapped !== "") return mapped;
    }
    return bare;
  };

  const firstGroup = (text: string, pattern: RegExp): string | null => {
    const match = pattern.exec(text);
    return match && match[1] ? match[1] : null;
  };
  const hashtagId = (text: string): string | null => firstGroup(text, /#\s*(\d{1,9})\b/);
  const markerId = (text: string): string | null => firstGroup(text, /\b(?:PR|ISSUE)-(\d{1,9})\b/);

  /** Maps visible text to an item key: an exact keyMap entry, a `PR-N` marker, or a `#N` label. */
  const keyFromText = (text: string): string | null => {
    const trimmed = text.trim();
    if (trimmed === "") return null;
    if (Object.prototype.hasOwnProperty.call(keyMap, trimmed)) return resolveKey(trimmed);
    const marker = markerId(trimmed);
    if (marker !== null) return resolveKey(marker);
    const tag = hashtagId(trimmed);
    if (tag !== null) return resolveKey(tag);
    return null;
  };

  const readSelected = (): string | null => {
    const lists = Array.from(document.querySelectorAll("[role=\"listbox\"][aria-label=\"Pull requests\"]")).filter(isVisible);
    for (const list of lists) {
      const options = Array.from(list.querySelectorAll("[role=\"option\"]")).filter(isVisible);
      const chosen = options.find((option) => option.getAttribute("aria-selected") === "true" || option.getAttribute("aria-current") === "true");
      if (!chosen) continue;
      const explicit = chosen.getAttribute("data-pr-id");
      if (explicit !== null && explicit.trim() !== "") return resolveKey(explicit);
      const number = chosen.querySelector(".pulls-rail-num");
      if (number && isVisible(number)) {
        const fromNumber = keyFromText(number.textContent ?? "");
        if (fromNumber !== null) return fromNumber;
      }
      const fromLabel = keyFromText(chosen.getAttribute("aria-label") ?? "");
      if (fromLabel !== null) return fromLabel;
      const fromText = keyFromText(chosen.textContent ?? "");
      if (fromText !== null) return fromText;
    }
    return null;
  };

  const readDetailRoot = (): Element | null => {
    const articles = Array.from(document.querySelectorAll("article.pull-page")).filter(isVisible);
    return articles.length > 0 ? articles[articles.length - 1] ?? null : null;
  };

  /** A skeleton has no visible item heading; its `.pull-sub-meta` does not make it a named detail. */
  const skeletonPresent = (root: Element | null): boolean => {
    if (root === null) return false;
    return root.querySelector(".pull-title-skel, .pull-page-skel, [aria-label=\"Loading pull request\"]") !== null;
  };

  const readDetail = (root: Element | null): string | null => {
    if (root === null || skeletonPresent(root)) return null;
    const explicit = root.getAttribute("data-pr-id");
    if (explicit !== null && explicit.trim() !== "") return resolveKey(explicit);
    const meta = root.querySelector(".pull-sub-meta");
    if (meta && isVisible(meta)) {
      const fromMeta = keyFromText(meta.textContent ?? "");
      if (fromMeta !== null) return fromMeta;
    }
    const title = root.querySelector("[data-page-title]");
    if (title && isVisible(title)) {
      const fromTitle = keyFromText(title.textContent ?? "");
      if (fromTitle !== null) return fromTitle;
    }
    const label = root.getAttribute("aria-label") ?? "";
    const fromLabel = keyFromText(label);
    if (fromLabel !== null) return fromLabel;
    const pullNumber = firstGroup(label, /Pull request\s*#?\s*(\d{1,9})/);
    return pullNumber === null ? null : resolveKey(pullNumber);
  };

  const readBody = (root: Element | null): string | null => {
    if (root === null) return null;
    const summaries = Array.from(root.querySelectorAll(".pull-summary")).filter(isVisible);
    for (const summary of summaries) {
      const owner = summary.getAttribute("data-pr-owner") ?? summary.getAttribute("data-pr-id");
      if (owner !== null && owner.trim() !== "") return resolveKey(owner);
      const fromText = keyFromText(summary.textContent ?? "");
      if (fromText !== null) return fromText;
    }
    return null;
  };

  const readActions = (root: Element | null, detail: string | null): string[] => {
    if (root === null) return [];
    const targets = new Set<string>();
    const controls = Array.from(root.querySelectorAll("a[href], button, [role=\"button\"]"));
    for (const control of controls) {
      if (!isVisible(control)) continue;
      const role = control.getAttribute("role");
      if (role === "tab" || role === "option" || role === "menuitem" || role === "menuitemradio" || role === "menuitemcheckbox") continue;
      if (control.hasAttribute("disabled") || control.getAttribute("aria-disabled") === "true") continue;
      const href = control.getAttribute("href");
      if (href !== null && href.startsWith("#/")) continue;
      let target: string | null = null;
      const explicitHost = control.closest("[data-pr-target]");
      if (explicitHost !== null && root.contains(explicitHost)) {
        const explicit = explicitHost.getAttribute("data-pr-target");
        if (explicit !== null && explicit.trim() !== "") target = resolveKey(explicit);
      }
      if (target === null && href !== null) {
        const pull = firstGroup(href, /\/pull(?:s|request)?\/(\d{1,9})(?:[/?#]|$)/);
        if (pull !== null) target = resolveKey(pull);
        const issue = surface === "issues" ? firstGroup(href, /\/issues\/(\d{1,9})(?:[/?#]|$)/) : null;
        if (issue !== null) target = resolveKey(issue);
      }
      if (target === null) {
        const owner = control.closest("[data-pr-owner]");
        if (owner !== null && root.contains(owner)) {
          const value = owner.getAttribute("data-pr-owner");
          if (value !== null && value.trim() !== "") target = resolveKey(value);
        }
      }
      if (target === null) target = detail;
      if (target !== null) targets.add(target);
    }
    return [...targets].sort();
  };

  const readIssueSelected = (): string | null => {
    const rows = Array.from(document.querySelectorAll("ul.iss-rows > li")).filter(isVisible);
    const chosen = rows.find((row) => row.getAttribute("data-selected") === "true" || row.querySelector(".iss-open[aria-current='true']") !== null);
    if (!chosen) return null;
    const fromTitle = keyFromText(chosen.querySelector(".iss-open")?.textContent ?? "");
    if (fromTitle !== null) return fromTitle;
    const sub = chosen.querySelector(".iss-sub");
    if (sub !== null && isVisible(sub)) {
      const fromSub = keyFromText(sub.textContent ?? "");
      if (fromSub !== null) return fromSub;
    }
    return keyFromText(chosen.textContent ?? "");
  };
  const readIssueDetailRoot = (): Element | null => {
    const regions = Array.from(document.querySelectorAll(".iss-workspace-detail, .iss-detail")).filter(isVisible);
    return regions.find((region) => region.classList.contains("iss-workspace-detail")) ?? regions[regions.length - 1] ?? null;
  };
  const issueSkeletonPresent = (root: Element | null): boolean => root !== null && root.querySelector(".iss-detail-skel") !== null;
  const readIssueDetail = (root: Element | null): string | null => {
    if (root === null || issueSkeletonPresent(root)) return null;
    const title = root.querySelector("h1[data-page-title]");
    if (title !== null && isVisible(title)) {
      const fromTitle = keyFromText(title.textContent ?? "");
      if (fromTitle !== null) return fromTitle;
    }
    const sub = root.querySelector(".iss-sub-meta");
    if (sub !== null && isVisible(sub)) {
      const fromMeta = keyFromText(sub.textContent ?? "");
      if (fromMeta !== null) return fromMeta;
    }
    return null;
  };
  const readIssueBody = (root: Element | null): string | null => {
    if (root === null) return null;
    for (const body of Array.from(root.querySelectorAll(".iss-body")).filter(isVisible)) {
      const fromText = keyFromText(body.textContent ?? ""); if (fromText !== null) return fromText;
    }
    return null;
  };
  const readIssueLoading = (root: Element | null): boolean => {
    if (issueSkeletonPresent(root)) return true;
    for (const status of Array.from(root?.querySelectorAll("[role='status']") ?? [])) {
      if (isVisible(status) && /^(Checking for updates|Loading\b)/i.test((status.textContent ?? "").trim())) return true;
    }
    for (const empty of Array.from(document.querySelectorAll(".iss-rail-empty, .iss-skel"))) {
      if (!isVisible(empty)) continue;
      if (empty.classList.contains("iss-skel") || /^Loading\b/i.test((empty.textContent ?? "").trim())) return true;
    }
    return false;
  };

  // Preservation / inheritance fixtures: a closed data-attribute surface shared by the two
  // hand-authored P6 pages. Keys resolve through data-ce-key (a raw fixture id) or the keyMap.
  const ceKey = (element: Element): string | null => {
    const explicit = element.getAttribute("data-ce-key");
    if (explicit !== null && explicit.trim() !== "") return resolveKey(explicit);
    return keyFromText(element.textContent ?? "");
  };
  const readCeSelected = (): string | null => {
    const chosen = Array.from(document.querySelectorAll("[data-ce-option][aria-selected='true']")).filter(isVisible);
    return chosen.length > 0 ? ceKey(chosen[0] as Element) : null;
  };
  const readCeField = (selector: string): string | null => {
    const found = Array.from(document.querySelectorAll(selector)).filter(isVisible);
    return found.length > 0 ? ceKey(found[0] as Element) : null;
  };
  const readCeActions = (detail: string | null): string[] => {
    const surfaceRoot = Array.from(document.querySelectorAll("[data-ce-surface]")).filter(isVisible)[0] ?? null;
    if (surfaceRoot === null) return [];
    const targets = new Set<string>();
    for (const control of Array.from(surfaceRoot.querySelectorAll("button, [role='button'], a[href]"))) {
      if (!isVisible(control)) continue;
      if (control.hasAttribute("disabled") || control.getAttribute("aria-disabled") === "true") continue;
      if (control.getAttribute("data-ce-action") === "none") continue;
      const explicit = control.getAttribute("data-ce-target");
      let target = explicit !== null && explicit.trim() !== "" ? resolveKey(explicit) : null;
      if (target === null) {
        const key = keyFromText(control.textContent ?? "");
        if (key !== null && keyMap[control.textContent?.trim() ?? ""] !== undefined) target = key;
      }
      if (target === null) target = detail;
      if (target !== null) targets.add(target);
    }
    return [...targets].sort();
  };
  const readCeLoading = (): boolean => {
    if (Array.from(document.querySelectorAll("[data-ce-loading]")).some(isVisible)) return true;
    return Array.from(document.querySelectorAll("[role='status']")).some(
      (status) => isVisible(status) && /^(Checking for updates|Loading\b)/i.test((status.textContent ?? "").trim()),
    );
  };

  const readLoading = (root: Element | null): boolean => {
    if (root !== null) {
      if (skeletonPresent(root)) return true;
      for (const status of Array.from(root.querySelectorAll("[role=\"status\"]"))) {
        if (isVisible(status) && /^(Checking for updates|Loading\b)/i.test((status.textContent ?? "").trim())) return true;
      }
    }
    for (const empty of Array.from(document.querySelectorAll(".pulls-rail-empty"))) {
      if (isVisible(empty) && /^Loading\b/i.test((empty.textContent ?? "").trim())) return true;
    }
    return false;
  };

  const phaseOf = (sample: Omit<CounterexampleSample, "seq" | "tMs" | "phase">): string => {
    if (sample.completed) return "settled";
    if (sample.loading) return sample.body !== undefined || sample.actions.length > 0 ? "settling" : "loading";
    if (sample.selected !== undefined || sample.detail !== undefined || sample.body !== undefined || sample.actions.length > 0) return "switching";
    return "idle";
  };

  const quote = (value: string | undefined): string => (value === undefined ? "none" : value);

  /** The identity rule: visible detail heading vs visible body vs enabled action targets. */
  const classify = (sample: CounterexampleSample): { kind: IdentityViolationKind; kinds: IdentityViolationKind[]; message: string } | null => {
    const actions = sample.actions;
    const detail = sample.detail;
    const body = sample.body;
    const reasons: string[] = [];
    const kinds: IdentityViolationKind[] = [];
    if (body !== undefined && (detail === undefined || body !== detail)) {
      kinds.push("bodyMismatch");
      reasons.push(detail === undefined
        ? "body " + quote(body) + " is visible while the detail names no item"
        : "body " + quote(body) + " does not match detail " + quote(detail));
    }
    const strayActions = detail === undefined ? actions : actions.filter((target) => target !== detail);
    // Enabled actions while another row is selected are an action mismatch even during loading.
    const wrongOwnerActions = actions.length > 0 && sample.selected !== undefined && detail !== undefined && sample.selected !== detail;
    if (strayActions.length > 0 || wrongOwnerActions) {
      kinds.push("actionMismatch");
      reasons.push(detail === undefined
        ? "enabled action targets [" + strayActions.join(", ") + "] while the detail names no item"
        : wrongOwnerActions
          ? "enabled actions for " + quote(detail) + " while " + quote(sample.selected) + " is selected"
          : "enabled action targets [" + strayActions.join(", ") + "] do not match detail " + quote(detail));
    }
    if (!sample.loading && sample.selected !== undefined && detail !== undefined && sample.selected !== detail) {
      kinds.push("detailMismatch");
      reasons.push("selected row " + quote(sample.selected) + " while the detail names " + quote(detail));
    }
    if (kinds.length === 0) return null;
    const message = reasons.join("; ") + " (selected=" + quote(sample.selected) + ", detail=" + quote(detail) + ", body=" + quote(body) + ", actions=[" + actions.join(", ") + "], loading=" + sample.loading + ")";
    return { kind: kinds[0] ?? "bodyMismatch", kinds, message };
  };

  type Boundary = "raf" | "mutation" | "settle";
  const record = (boundary: Boundary): CounterexampleSample => {
    const root = surface === "issues" ? readIssueDetailRoot() : readDetailRoot();
    const selected = surface === "issues" ? readIssueSelected() : surface === "reviews" ? readSelected() : readCeSelected();
    const detail = surface === "issues" ? readIssueDetail(root) : surface === "reviews" ? readDetail(root) : readCeField("[data-ce-detail]");
    const body = surface === "issues" ? readIssueBody(root) : surface === "reviews" ? readBody(root) : readCeField("[data-ce-body]");
    const actions = surface === "issues" || surface === "reviews" ? readActions(root, detail) : readCeActions(detail);
    const loading = surface === "issues" ? readIssueLoading(root) : surface === "reviews" ? readLoading(root) : readCeLoading();
    const completed = !loading && selected !== null && detail === selected && body === selected && actions.every((target) => target === selected);
    const core: Omit<CounterexampleSample, "seq" | "tMs" | "phase"> = {
      ...(selected !== null ? { selected } : {}),
      ...(detail !== null ? { detail } : {}),
      ...(body !== null ? { body } : {}),
      actions,
      loading,
      completed,
      ...(boundary === "mutation" ? { mutationBoundary: true } : {}),
    };
    const sample: CounterexampleSample = { seq, tMs: elapsed(), phase: phaseOf(core), ...core };
    seq += 1;
    if (samples.length >= MAX_SAMPLES) {
      truncated = true;
      return sample;
    }
    samples.push(sample);
    if (boundary === "mutation") mutationBoundaries.push(sample.seq);
    const hit = classify(sample);
    if (hit !== null) {
      violations.push({ seq: sample.seq, tMs: sample.tMs, phase: sample.phase, kind: hit.kind, kinds: hit.kinds, message: hit.message });
    }
    return sample;
  };

  const tick = (): void => {
    if (!sampling) return;
    record("raf");
    rafId = requestAnimationFrame(tick);
  };

  const begin = (): void => {
    if (sampling) return;
    sampling = true;
    if (mutationObserver === null) {
      mutationObserver = new MutationObserver(() => {
        if (sampling) record("mutation");
      });
      mutationObserver.observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
    }
    rafId = requestAnimationFrame(tick);
  };

  const halt = (): void => {
    sampling = false;
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    if (mutationObserver !== null) {
      mutationObserver.disconnect();
      mutationObserver = null;
    }
  };

  const result = (): FrameObserverResult => ({
    contract: CONTRACT,
    rule: "identity",
    samples: samples.slice(),
    violations: violations.slice(),
    marks: marks.slice(),
    meta: {
      url: location.pathname + location.hash,
      userAgent: navigator.userAgent,
      viewport: { width: window.innerWidth, height: window.innerHeight },
      devicePixelRatio: window.devicePixelRatio || 1,
      keyMap: { ...keyMap },
      scenario: config && typeof config.scenario === "string" ? config.scenario : null,
      sampleCount: samples.length,
      violationCount: violations.length,
      truncated,
      mutationBoundaries: mutationBoundaries.slice(),
      durationMs: Math.max(0, Math.round((stoppedAtMs ?? performance.now()) - originMs)),
    },
  });

  const api: FrameObserverApi = {
    contract: CONTRACT,
    rule: "identity",
    start(): void {
      begin();
    },
    reset(): void {
      samples = [];
      violations = [];
      marks = [];
      mutationBoundaries = [];
      seq = 0;
      truncated = false;
      originMs = performance.now();
      stoppedAtMs = null;
      begin();
    },
    mark(name: string): void {
      marks.push({ tMs: elapsed(), name });
    },
    sample(): CounterexampleSample {
      return record("settle");
    },
    stop(): FrameObserverResult {
      if (sampling) record("settle");
      halt();
      if (stoppedAtMs === null) stoppedAtMs = performance.now();
      return result();
    },
    result,
  };
  window.__orbynFrameObserver = api;
  begin();
}

/** Copies each sampled frame with `mutationBoundary` set from the observer's recorded seqs. */
export function attachMutationBoundaries<T extends { seq: number; mutationBoundary?: boolean }>(samples: readonly T[], boundaries: readonly number[]): T[] {
  const set = new Set(boundaries);
  return samples.map((sample) => ({ ...sample, mutationBoundary: sample.mutationBoundary === true || set.has(sample.seq) }));
}

async function requireObserver(page: Page): Promise<void> {
  const present = await page.evaluate(() => Boolean(window.__orbynFrameObserver));
  if (!present) throw new Error("The frame observer was not installed on this page; pass installFrameObserver to page.addInitScript.");
}

/** Clear samples/violations/marks and restart the observer's clock; sampling continues. */
export async function resetFrameObserver(page: Page): Promise<void> {
  await requireObserver(page);
  await page.evaluate(() => {
    const observer = window.__orbynFrameObserver;
    if (!observer) throw new Error("The frame observer is missing.");
    observer.reset();
  });
}

export async function markFrameObserver(page: Page, name: string): Promise<void> {
  await requireObserver(page);
  await page.evaluate((markName) => {
    const observer = window.__orbynFrameObserver;
    if (!observer) throw new Error("The frame observer is missing.");
    observer.mark(markName);
  }, name);
}

/** Read the result so far without stopping sampling. */
export async function snapshotFrameObserver(page: Page): Promise<FrameObserverResult> {
  await requireObserver(page);
  return page.evaluate(() => {
    const observer = window.__orbynFrameObserver;
    if (!observer) throw new Error("The frame observer is missing.");
    return observer.result();
  });
}

/** Flush a final frame-boundary sample, stop sampling and return the full result. */
export async function stopFrameObserver(page: Page): Promise<FrameObserverResult> {
  await requireObserver(page);
  return page.evaluate(() => {
    const observer = window.__orbynFrameObserver;
    if (!observer) throw new Error("The frame observer is missing.");
    return observer.stop();
  });
}
