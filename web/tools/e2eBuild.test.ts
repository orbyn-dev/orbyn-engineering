// @vitest-environment node
import { mkdirSync, mkdtempSync, rmSync, unlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, vi } from "vitest";
import { ensureBuiltUi } from "../e2e/global-setup";

test("production browser checks reuse only matching sources and output", ({ onTestFinished }) => {
  onTestFinished(() => { vi.unstubAllEnvs(); });
  vi.stubEnv("NODE_ENV", "production");
  const root = mkdtempSync(join(tmpdir(), "orbyn-e2e-build-"));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "src"));
  mkdirSync(join(root, "dist"));
  const file = join(root, "src/app.ts");
  const bundle = join(root, "dist/app.js");
  writeFileSync(file, "first");
  writeFileSync(join(root, "dist/index.html"), "pre-existing");
  const build = vi.fn(() => writeFileSync(bundle, "built"));
  ensureBuiltUi(root, build);
  ensureBuiltUi(root, build);
  expect(build).toHaveBeenCalledTimes(1);

  writeFileSync(file, "other");
  utimesSync(file, 1, 1);
  expect(() => ensureBuiltUi(root, () => { throw new Error("build failed"); })).toThrow("build failed");
  ensureBuiltUi(root, build);
  expect(build).toHaveBeenCalledTimes(2);
  unlinkSync(file);
  ensureBuiltUi(root, build);
  expect(build).toHaveBeenCalledTimes(3);
  writeFileSync(bundle, "foreign");
  ensureBuiltUi(root, build);
  expect(build).toHaveBeenCalledTimes(4);
  vi.stubEnv("NODE_ENV", "development");
  ensureBuiltUi(root, build);
  expect(build).toHaveBeenCalledTimes(5);
});
