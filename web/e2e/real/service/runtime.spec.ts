import { expect, test } from "@playwright/test";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { ServiceRuntime } from "./runtime";

function child(exitCode = 0) {
  return spawn(process.execPath, ["-e", `
    process.stdin.resume();
    process.stdin.on("end", () => { process.exitCode = ${exitCode}; });
    console.log(JSON.stringify({ url: "http://127.0.0.1", token: "fixture" }));
  `], { env: {}, stdio: ["pipe", "pipe", "inherit"] });
}

test("a failed shutdown cannot be mistaken for a clean restart", async () => {
  const dir = test.info().outputPath("profile");
  mkdirSync(dir);
  const runtime = new ServiceRuntime(dir);
  const first = child(1);
  try {
    await runtime.ready(first, "first", true);
    await expect(runtime.restart(first, () => { throw new Error("unexpected replacement"); }))
      .rejects.toThrow("Service did not exit cleanly");
    expect(existsSync(dir)).toBe(false);
  } finally {
    await runtime.stop();
  }
});

test("a stop during replacement startup prevents a successful restart", async () => {
  const dir = test.info().outputPath("profile");
  mkdirSync(dir);
  const runtime = new ServiceRuntime(dir);
  const first = child();
  try {
    await runtime.ready(first, "first", true);
    let stopping: Promise<void> | undefined;
    const restarting = runtime.restart(first, () => {
      const replacement = child();
      // Interrupt between the ready line and the final running check.
      replacement.stdout.once("data", () => { stopping = runtime.stop(); });
      return replacement;
    });
    await expect(restarting).rejects.toThrow();
    expect(stopping).toBeDefined();
    await stopping;
    expect(existsSync(dir)).toBe(false);
  } finally {
    await runtime.stop();
  }
});
