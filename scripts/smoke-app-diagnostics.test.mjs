import assert from "node:assert/strict";
import test from "node:test";
import { assertHandoffOutcome, startupDiagnostics } from "./smoke-app-diagnostics.mjs";

test("startup diagnostics report where a cold service stopped", () => {
  const stderr = [
    "[orbyn-startup] setup-started", "[orbyn-startup] window-ready",
    "[orbyn-startup] tray-ready", "[orbyn-startup] service-spawned",
    "[orbyn-startup] readiness-timeout",
  ].join("\r\n");
  assert.equal(startupDiagnostics(stderr),
    "setup-started -> window-ready -> tray-ready -> service-spawned -> readiness-timeout");
});

test("startup diagnostics exclude tokens, paths, arbitrary stderr and unknown phases", () => {
  const stderr = [
    'http://127.0.0.1:1234/?token=private-test-token',
    '[orbyn-startup] C:/private/profile',
    '[orbyn-startup] service-spawned token=private-test-token',
    '[orbyn-startup] unknown-phase',
    'prefix [orbyn-startup] window-ready',
    '[orbyn-startup] window-ready',
    '[orbyn-startup] window-ready',
  ].join("\n");
  assert.equal(startupDiagnostics(stderr), "window-ready");
  assert.equal(startupDiagnostics("private-test-token"), "no startup milestones reported");
});

test("assertHandoffOutcome accepts clean exit 0 and rejects timeouts, non-zero exit codes, and signals", () => {
  assert.doesNotThrow(() => assertHandoffOutcome({ code: 0, signal: null }));
  assert.throws(() => assertHandoffOutcome(undefined), /did not hand over and exit/);
  assert.throws(() => assertHandoffOutcome({ code: 1, signal: null }), /exit code 1/);
  assert.throws(() => assertHandoffOutcome({ code: null, signal: "SIGSEGV" }), /signal SIGSEGV/);
});
