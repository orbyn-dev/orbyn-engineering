import { readFileSync, writeFileSync } from "node:fs";
import { test } from "@playwright/test";
import { fixtureDigestFor, runBrowserSchedule, type RunnerPayload, type RunnerResponse } from "./runner-entry";

// One schedule per Playwright invocation, driven by the wrapper's request file. The wrapper prints
// the response; Playwright's own output stays out of the protocol's stdout.
test("counterexamples browser schedule", async ({ page }) => {
  const payload = JSON.parse(readFileSync(process.env.COUNTEREXAMPLE_REQUEST_FILE ?? "", "utf8")) as RunnerPayload;
  let response: RunnerResponse;
  try {
    response = await runBrowserSchedule(page, payload);
  } catch (error) {
    response = {
      ok: false,
      runner: payload.runner,
      fixture: payload.request.fixture,
      fixtureDigest: fixtureDigestFor(payload.request.fixture),
      error: (error instanceof Error ? error.message : String(error)).replace(/\s+/g, " ").trim().slice(0, 600),
      completed: false,
      samples: [],
      durationMs: 0,
    };
  }
  writeFileSync(process.env.COUNTEREXAMPLE_RESPONSE_FILE ?? "", JSON.stringify(response));
});
