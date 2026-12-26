// Playwright's full JSON report includes titles, errors, output and attachments.
// Persist only source coordinates, attempt numbers, statuses and durations.
import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, relative } from "node:path";

function specFile(root, test) {
  let suite = test.parent;
  while (suite && suite.type !== "file") suite = suite.parent;
  const file = relative(root, suite?.location?.file ?? test.location.file).replaceAll("\\", "/");
  if (!/^(?:[\w-]+\/)*[\w.-]+\.spec\.ts$/.test(file)) throw new Error("Unexpected E2E spec path");
  return file;
}

export default class ProgressReporter {
  #prefix;
  #cases = new Map();
  #finished = new Set();
  #totals = new Map();
  #interrupted = false;

  constructor({ prefix = process.env.ORBYN_E2E_TIMING } = {}) {
    this.#prefix = prefix;
  }

  printsToStdio() { return true; }

  onBegin(config, suite) {
    mkdirSync(dirname(this.#prefix), { recursive: true });
    writeFileSync(`${this.#prefix}.jsonl`, "");
    for (const test of suite.allTests()) {
      const file = specFile(config.rootDir, test);
      this.#cases.set(test.id, { file, line: test.location.line, ordinal: this.#cases.size + 1 });
    }
    console.log(`Running ${this.#cases.size} browser tests`);
  }

  #record(test, result, status, durationMs) {
    const source = this.#cases.get(test.id);
    const row = { ...source, retry: result.retry, status, durationMs };
    appendFileSync(`${this.#prefix}.jsonl`, JSON.stringify(row) + "\n");
    return source;
  }

  onTestBegin(test, result) {
    this.#record(test, result, "started");
  }

  onTestEnd(test, result) {
    const { file, line, ordinal } = this.#record(test, result, result.status, result.duration);
    this.#finished.add(test.id);
    this.#totals.set(file, (this.#totals.get(file) ?? 0) + result.duration);
    if (result.status === "interrupted") this.#interrupted = true;
    if (result.status !== "passed" && result.status !== "skipped") {
      console.log(`E2E ${ordinal}: ${file}:${line} ${result.status} (${result.duration} ms)`);
    }
  }

  onError() {
    console.log("Playwright reported a runner error.");
  }

  onEnd(result) {
    console.log(`E2E ${result.status}: ${this.#finished.size}/${this.#cases.size} finished`);
    if (this.#interrupted || !["passed", "failed"].includes(result.status)
      || !this.#cases.size || this.#finished.size !== this.#cases.size) return;
    writeFileSync(`${this.#prefix}.json`, JSON.stringify({ durationsMs: Object.fromEntries(this.#totals) }));
  }
}
