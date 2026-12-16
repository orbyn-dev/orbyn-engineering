import assert from "node:assert/strict";
import test from "node:test";
import {
  bunBuildArgs,
  defaultOutfile,
  parseCli,
  resolveBunBin,
  shouldSignDarwin,
} from "../../scripts/build-bun.mjs";

test("bunBuildArgs enables compile, minify, bytecode, package.json autoload, and keeps disk SDKs external", () => {
  const args = bunBuildArgs({
    entry: "/repo/engine-host/src/main.mjs",
    outfile: "/repo/engine-host/dist/orbyn-engine-host",
  });
  assert.deepEqual(args.slice(0, 7), [
    "build",
    "--compile",
    "--minify",
    "--bytecode",
    "--compile-autoload-package-json",
    "--no-compile-autoload-dotenv",
    "--no-compile-autoload-bunfig",
  ]);
  const expectedExternalSdks = ["@anthropic-ai/claude-agent-sdk", "@cursor/sdk"];
  const actualExternalSdks = [];
  for (let i = 0; i < args.length - 1; i += 1) {
    if (args[i] === "--external") actualExternalSdks.push(args[i + 1]);
  }
  assert.deepEqual(actualExternalSdks, expectedExternalSdks);
  assert.deepEqual(args.slice(-3), [
    "/repo/engine-host/src/main.mjs",
    "--outfile",
    "/repo/engine-host/dist/orbyn-engine-host",
  ]);
});

test("bunBuildArgs respects --no-bytecode, --no-minify, and --target", () => {
  const args = bunBuildArgs({
    entry: "src/main.mjs",
    outfile: "dist/host.exe",
    bytecode: false,
    minify: false,
    target: "bun-windows-x64",
  });
  assert.equal(args.includes("--bytecode"), false);
  assert.equal(args.includes("--minify"), false);
  const targetIdx = args.indexOf("--target");
  assert.ok(targetIdx > 0 && args[targetIdx + 1] === "bun-windows-x64");
});

test("resolveBunBin prefers ORBYN_BUN_BIN and falls back to bun", () => {
  assert.equal(resolveBunBin({}), "bun");
  assert.equal(resolveBunBin({ ORBYN_BUN_BIN: "  /custom/bun  " }), "/custom/bun");
});

test("parseCli parses valid options and rejects missing or unknown flags", () => {
  assert.deepEqual(parseCli([]), {
    bytecode: true,
    minify: true,
    target: undefined,
    outfile: undefined,
  });
  assert.deepEqual(
    parseCli(["--no-bytecode", "--no-minify", "--target", "bun-windows-x64", "--outfile", "out/host.exe"]),
    {
      bytecode: false,
      minify: false,
      target: "bun-windows-x64",
      outfile: "out/host.exe",
    },
  );
  assert.throws(() => parseCli(["--target"]), /Missing value for --target/);
  assert.throws(() => parseCli(["--target", "--no-minify"]), /Missing value for --target/);
  assert.throws(() => parseCli(["--outfile"]), /Missing value for --outfile/);
  assert.throws(() => parseCli(["--bogus"]), /Unknown option: --bogus/);
});

test("defaultOutfile and shouldSignDarwin respect cross-compilation targets", () => {
  assert.ok(defaultOutfile("/dist", "darwin", undefined).endsWith("orbyn-engine-host"));
  assert.ok(defaultOutfile("/dist", "win32", undefined).endsWith("orbyn-engine-host.exe"));
  assert.ok(defaultOutfile("/dist", "darwin", "bun-windows-x64").endsWith("orbyn-engine-host.exe"));
  assert.ok(defaultOutfile("/dist", "win32", "bun-darwin-arm64").endsWith("orbyn-engine-host"));

  assert.equal(shouldSignDarwin("darwin", undefined), true);
  assert.equal(shouldSignDarwin("darwin", "bun-darwin-arm64"), true);
  assert.equal(shouldSignDarwin("darwin", "bun-windows-x64"), false);
  assert.equal(shouldSignDarwin("darwin", "bun-linux-x64"), false);
  assert.equal(shouldSignDarwin("linux", "bun-darwin-arm64"), false);
});
