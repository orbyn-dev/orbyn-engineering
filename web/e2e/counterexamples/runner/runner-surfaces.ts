import type { Page, Route } from "@playwright/test";
import { startProject } from "../../real/service";
import { attachMutationBoundaries, installFrameObserver, resetFrameObserver, stopFrameObserver, type ObserverConfig } from "../../real/counterexamples/observer";
import { serveP6Fixture, INBOX_DRAFT_FIXTURE_DIGEST, CHIEF_INHERIT_FIXTURE_DIGEST } from "../../real/counterexamples/fixtures";
import type { RunnerPayload, RunnerResponse, RunnerSample } from "./runner-entry";

const ISSUES_FIXTURE = "issuesSwitchIdentity";
const ISSUES_FIXTURE_DIGEST = "20afcb4564fb99d156a386dab89973fa74000ad32beef061637f70b715a110f6";
const INBOX_FIXTURE = "inboxDraftPreservation";
const CHIEF_FIXTURE = "chiefModelInheritance";

const frame = (page: Page) => page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));

function failure(payload: RunnerPayload, error: string, durationMs = 0): RunnerResponse {
  return {
    ok: false,
    runner: payload.runner,
    fixture: payload.request.fixture,
    fixtureDigest: ISSUES_FIXTURE_DIGEST,
    error: error.replace(/\s+/g, " ").trim().slice(0, 600),
    completed: false,
    samples: [],
    durationMs,
  };
}

/**
 * Runs one schedule against the real Issues page and returns the observed frames. The caller
 * judges them; this function only starts the disposable service with synthetic issues, drives
 * the allowlisted steps, controls detail holds and samples the frames.
 */
export async function runIssuesSchedule(page: Page, payload: RunnerPayload): Promise<RunnerResponse> {
  if (payload.request.variant && !payload.variantTarget) {
    return failure(payload, "The runner was not given a variant build for this observation.");
  }
  if (payload.variantTarget && payload.request.variant?.slot !== payload.variantTarget.slot) {
    return failure(payload, "The runner was asked for a different variant slot than it targeted.");
  }
  const startedAt = Date.now();
  const { request, runner } = payload;
  if (request.fixture !== ISSUES_FIXTURE) {
    return failure(payload, "This runner observes the issues.switch-identity fixture only here.");
  }
  if (request.items.length < 2 || request.items.length > 4) {
    return failure(payload, "The fixture needs two to four synthetic items.");
  }
  if (request.schedule.steps[0]?.kind !== "open") {
    return failure(payload, "The schedule must open the surface first.");
  }
  const timeoutMs = Number.isFinite(request.timeoutMs) && request.timeoutMs > 0 ? request.timeoutMs : 20_000;
  const deadline = startedAt + timeoutMs - 900;
  const remaining = (cap = 15_000) => Math.max(400, Math.min(cap, deadline - Date.now()));
  const items = request.items.map((item, index) => {
    const number = String(41 + index);
    return { ...item, number, body: `Synthetic issue body ISSUE-${number}.` };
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
    for (const raw of [item.number, "#" + item.number, item.label, item.title]) {
      if (raw) keyMap[raw] = item.key;
    }
  }
  const holds = new Map(request.schedule.replies.map((reply) => [reply.item, Math.max(0, reply.holdMs)]));
  const arrivals = new Map<string, number>();
  const issues = items.map((item, index) => ({
    number: Number(item.number),
    title: item.title,
    body: item.body,
    url: `https://github.com/o/r/issues/${item.number}`,
    state: "OPEN",
    stateReason: "",
    createdAt: `2026-10-0${index + 1}T00:00:00Z`,
    updatedAt: `2026-10-0${index + 1}T01:00:00Z`,
    closedAt: "",
    author: { login: "ada" },
    assignees: [],
    labels: [],
    comments: [],
  }));
  const started = await startProject({
    forge: [],
    issues: true,
    forgeIssues: issues,
    ...(payload.variantTarget ? { bin: payload.variantTarget.binary, uiDir: payload.variantTarget.ui } : {}),
  });
  try {
    await started.service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
    const observerConfig: ObserverConfig = {
      keyMap,
      scenario: `issues.switch-identity.v1 / ${request.schedule.label}`,
      surface: "issues",
    };
    await page.addInitScript(installFrameObserver, observerConfig);
    const detailTitle = page.locator(".iss-workspace-detail h1[data-page-title]");
    const rowButton = (item: { title: string }) => page.locator(".iss-rows .iss-open").filter({ hasText: item.title }).first();
    // Warm cache: read every selected issue first so the page keeps its issue.
    if (request.schedule.cache === "warm") {
      for (const key of [...new Set(selectedKeys)]) {
        const item = byKey.get(key);
        if (!item) continue;
        await page.goto(`${started.service.page}#/issues/github/o%2Fr/${item.number}`);
        await detailTitle.filter({ hasText: item.title }).waitFor({ state: "visible", timeout: remaining(12_000) });
      }
    }
    await page.goto(`${started.service.page}#/issues`);
    await page.locator(".iss-rows .iss-open").first().waitFor({ state: "visible", timeout: remaining(15_000) });
    await frame(page);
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
      (url) => url.pathname === "/api/issues/item",
      async (route: Route) => {
        const url = new URL(route.request().url());
        const key = url.searchParams.get("key") ?? "";
        const item = items.find((one) => one.number === key);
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
        await rowButton(item).click({ timeout: remaining(8_000) });
      } else if (step.kind === "waitFor") {
        await page
          .locator(".iss-workspace-detail .iss-body")
          .filter({ hasText: `ISSUE-${item.number}` })
          .first()
          .waitFor({ state: "visible", timeout: remaining(8_000) })
          .catch(() => undefined);
        await frame(page);
      }
    }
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
    await page
      .locator(".iss-workspace-detail .iss-body")
      .filter({ hasText: `ISSUE-${target.number}` })
      .first()
      .waitFor({ state: "visible", timeout: remaining(8_000) })
      .catch(() => undefined);
    await idle();
    await frame(page);
    const observed = await stopFrameObserver(page);
    const samples = attachMutationBoundaries(observed.samples, observed.meta.mutationBoundaries) as RunnerSample[];
    const completed = samples.some((sample) => sample.completed);
    if (!completed && (arrivals.get(target.key) ?? 0) === 0) {
      return failure(payload, "The requested issue's controlled reply never arrived.", Date.now() - startedAt);
    }
    return {
      ok: true,
      runner,
      fixture: request.fixture,
      fixtureDigest: ISSUES_FIXTURE_DIGEST,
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
 * Runs one schedule against a code-owned hand-authored P6 fixture page (Inbox draft or Chief
 * inheritance). The page always holds two fixed synthetic items mapped by index; the observer
 * maps the fixture's raw tokens to the scenario keys. No service, forge or network reply starts.
 */
async function runP6Schedule(
  page: Page,
  payload: RunnerPayload,
  kind: "inbox" | "chief",
): Promise<RunnerResponse> {
  const startedAt = Date.now();
  const { request, runner } = payload;
  const fixture = kind === "inbox" ? INBOX_FIXTURE : CHIEF_FIXTURE;
  const digest = kind === "inbox" ? INBOX_DRAFT_FIXTURE_DIGEST : CHIEF_INHERIT_FIXTURE_DIGEST;
  const fail = (error: string, durationMs = 0): RunnerResponse => ({
    ok: false,
    runner,
    fixture: request.fixture,
    fixtureDigest: digest,
    error: error.replace(/\s+/g, " ").trim().slice(0, 600),
    completed: false,
    samples: [],
    durationMs,
  });
  if (request.fixture !== fixture) return fail("This runner observes another fixture here.");
  if (request.items.length !== 2) return fail("The hand-authored fixture shows exactly two synthetic items.");
  if (request.schedule.steps[0]?.kind !== "open") return fail("The schedule must open the surface first.");
  const timeoutMs = Number.isFinite(request.timeoutMs) && request.timeoutMs > 0 ? request.timeoutMs : 20_000;
  const deadline = startedAt + timeoutMs - 900;
  const remaining = (cap = 10_000) => Math.max(400, Math.min(cap, deadline - Date.now()));
  const keys = request.items.map((item) => item.key);
  const numbers = ["41", "42"];
  const tokens: Record<string, string[]> =
    kind === "inbox"
      ? {
          "41": ["41", "#41", "First draft", "DRAFT-41"],
          "42": ["42", "#42", "Second draft", "DRAFT-42"],
        }
      : {
          "41": ["41", "#41", "Sonnet 4.6", "Medium"],
          "42": ["42", "#42", "Opus 4.6", "High"],
        };
  const keyMap: Record<string, string> = {};
  numbers.forEach((number, index) => {
    const key = keys[index];
    if (!key) return;
    for (const token of tokens[number] ?? []) keyMap[token] = key;
  });
  try {
    const observerConfig: ObserverConfig = {
      keyMap,
      scenario: `${fixture}.v1 / ${request.schedule.label}`,
      surface: kind,
    };
    await page.addInitScript(installFrameObserver, observerConfig);
    await page.goto(await serveP6Fixture(page, kind, { mode: "ok" }));
    const optionSelector = kind === "inbox" ? "#inbox [data-ce-option]" : ".choices [data-ce-option]";
    await page.locator(optionSelector).first().waitFor({ state: "visible", timeout: remaining() });
    await resetFrameObserver(page);
    for (const step of request.schedule.steps) {
      if (step.kind === "open") continue;
      const index = step.item ? keys.indexOf(step.item) : -1;
      if (index < 0) return fail(`The schedule names unknown item '${step.item ?? ""}'.`, Date.now() - startedAt);
      const number = numbers[index] ?? "41";
      if (step.kind === "select") {
        await page.locator(`${optionSelector.replace(" [data-ce-option]", "")} [data-ce-option='${number}']`).first().click({ timeout: remaining(8_000) });
      } else if (step.kind === "waitFor") {
        await page
          .waitForFunction<boolean, { wanted: string; kind: string }>(
            (args) => {
              const fixtureState = (window as unknown as { __fixture?: { state(): { selected: string | null; finalised: boolean; draftVisible?: boolean } } }).__fixture;
              if (!fixtureState) return false;
              const state = fixtureState.state();
              if (state.selected !== args.wanted || !state.finalised) return false;
              return args.kind === "chief" || state.draftVisible !== false;
            },
            { wanted: number, kind },
            { timeout: remaining(8_000) },
          )
          .catch(() => undefined);
        await frame(page);
      }
    }
    await frame(page);
    const observed = await stopFrameObserver(page);
    const samples = attachMutationBoundaries(observed.samples, observed.meta.mutationBoundaries) as RunnerSample[];
    return {
      ok: true,
      runner,
      fixture: request.fixture,
      fixtureDigest: digest,
      completed: samples.some((sample) => sample.completed),
      samples,
      durationMs: Date.now() - startedAt,
    };
  } catch (error) {
    return fail(`The browser runner failed: ${String((error as Error)?.message ?? error)}`, Date.now() - startedAt);
  }
}

export async function runInboxDraftSchedule(page: Page, payload: RunnerPayload): Promise<RunnerResponse> {
  return runP6Schedule(page, payload, "inbox");
}

export async function runChiefInheritanceSchedule(page: Page, payload: RunnerPayload): Promise<RunnerResponse> {
  return runP6Schedule(page, payload, "chief");
}
