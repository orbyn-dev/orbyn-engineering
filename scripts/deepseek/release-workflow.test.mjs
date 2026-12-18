import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { readPin } from "./lib.mjs";

// The release workflow is maintainer-only and cannot run in pull request CI, so this
// guard keeps its DeepSeek wiring tied to the pin and keeps the heavy build out of CI.
const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const read = (...parts) => readFileSync(join(root, ...parts), "utf8").replaceAll("\r\n", "\n");
const release = read(".github", "workflows", "release.yml");
const ci = read(".github", "workflows", "ci.yml");
const { active } = readPin(join(root, "scripts", "deepseek-pin.json"));

test("the release workflow builds and stages the bundled runtime for every matrix target", () => {
  assert.ok(release.includes("node-version: " + active.toolchain.node.build), "release.yml builds the runtime with the pinned Node");
  assert.ok(release.includes("npm install -g pnpm@" + active.toolchain.pnpm.build), "release.yml builds the runtime with the pinned pnpm");
  assert.equal((release.match(/name: Build the bundled DeepSeek runtime/g) ?? []).length, 2, "one build step in each package job");
  assert.equal((release.match(/name: Stage the bundled DeepSeek runtime/g) ?? []).length, 2, "one stage step in each package job");
  assert.ok(release.includes('--out "deepseek-runtime-build/${{ matrix.target }}"'), "each target stages its own runtime outside build/");
  assert.ok(release.includes("--label local-verified"), "the release checks run on the built runtime");
  assert.equal((release.match(/ORBYN_REQUIRE_DEEPSEEK: "1"/g) ?? []).length, 6, "staging, CLI packing and evidence all require the runtime");
  for (const target of ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]) {
    assert.ok(release.includes("- target: " + target), "release matrix keeps " + target);
  }
  for (const runner of ["macos-15", "macos-15-intel", "windows-2022", "windows-11-arm"]) {
    assert.ok(release.includes("runner: " + runner), "release matrix runs the runtime build on a matching runner: " + runner);
  }
});

test("release evidence carries the runtime SBOM and its provenance", () => {
  assert.ok(
    release.includes("https://raw.githubusercontent.com/nodejs/node/v" + active.toolchain.node.build + "/LICENSE"),
    "the Node license comes from the pinned Node tag",
  );
  assert.ok(release.includes("xargs -0 node scripts/release-evidence.mjs release-evidence < assets"), "release evidence runs after staging");
  assert.ok(release.includes('cp "deepseek-runtime-build/deepseek-release-checks-${{ matrix.target }}.json" release-evidence/'), "the release checks report ships beside the SBOM");
  assert.ok(release.includes('cp "deepseek-runtime-build/${{ matrix.target }}.tar.gz.sha256" "release-evidence/deepseek-runtime-${{ matrix.target }}.sha256"'), "the runtime archive digest ships beside the SBOM");
});

test("routine pull request CI checks the DeepSeek scripts without building the runtime", () => {
  assert.ok(ci.includes("scripts/deepseek/pin.test.mjs scripts/deepseek/smoke.test.mjs scripts/deepseek/sbom.test.mjs scripts/deepseek/release-workflow.test.mjs scripts/deepseek/archive.test.mjs scripts/deepseek/consumer/lock.test.mjs"));
  assert.ok(!ci.includes("build-runtime.mjs"), "pull request CI must not build the DeepSeek runtime");
  assert.ok(!ci.includes("release-checks.mjs"), "pull request CI must not run the real-runtime release checks");
});

test("the runtime build writes a deterministic archive instead of tar -czf", () => {
  const build = readFileSync(join(root, "scripts", "deepseek", "build-runtime.mjs"), "utf8");
  assert.ok(build.includes('from "./archive.mjs"'), "build-runtime uses the deterministic archive writer");
  assert.ok(build.includes("stripPnpmMetadata"), "build-runtime drops pnpm bookkeeping before staging");
  assert.ok(build.includes("--frozen-lockfile") && build.includes("readConsumerLock"), "build-runtime installs from the committed consumer lock and fails fast on a pin mismatch");
  assert.ok(!build.includes('"-czf"'), "the release archive no longer uses tar -czf");
});

test("the release workflow keeps the bundled runtime outside build/ so prepare-bundle does not delete it", () => {
  // prepare-bundle.mjs removes build/ before reading DEEPSEEK_RUNTIME_DIR; release outputs
  // must live outside build/ so staging and the release-evidence copies can find them.
  assert.ok(!release.includes("build/deepseek-runtime/"), "runtime outputs stay outside build/");
  assert.ok(!release.includes("DEEPSEEK_NODE_LICENSE: build/"), "the Node license stays outside build/");
  assert.ok(!release.includes('cp "build/deepseek-'), "the release checks report and archive digest stay outside build/");
  assert.ok(!release.includes('> "build/deepseek-'), "the release checks JSON is written outside build/");
  assert.equal(
    release.split("DEEPSEEK_RUNTIME_DIR: ${{ github.workspace }}/deepseek-runtime-build/").length - 1,
    2,
    "both package jobs stage from the outside-build runtime directory",
  );
  assert.ok(release.includes("mkdir -p deepseek-runtime-build"), "the outside-build runtime directory is created before writing");
});

test("the release workflow pins app binaries and packaging metadata for two same-head runs", () => {
  const nsis = JSON.parse(read("desktop", "src-tauri", "tauri.conf.json"));
  const hookRel = nsis.bundle.windows.nsis.installerHooks;
  assert.equal(typeof hookRel, "string", "NSIS uses the deterministic hook");
  // Tauri resolves installerHooks relative to the directory holding tauri.conf.json
  // (reported as "failed to resolve bundle > windows > nsis > installerHooks <path>").
  // A path that only exists relative to another working directory breaks NSIS bundling.
  const hookPath = join(root, "desktop", "src-tauri", hookRel);
  assert.ok(existsSync(hookPath), "installerHooks must resolve under desktop/src-tauri/: " + hookRel);
  assert.ok(readFileSync(hookPath, "utf8").includes("SetDateSave off"), "NSIS does not embed input mtimes");
  assert.ok(
    readFileSync(hookPath, "utf8").includes("SOURCE_DATE_EPOCH is only used when building NSIS itself"),
    "the hook documents that NSIS does not read SOURCE_DATE_EPOCH when compiling installers",
  );
  assert.ok(release.includes("NSIS does not read"), "the workflow does not claim SOURCE_DATE_EPOCH pins NSIS installers");
  assert.equal(
    (release.match(/ORBYN_SOURCE_REVISION: \$\{\{ github\.sha \}\}/g) ?? []).length,
    2,
    "both package jobs embed github.sha",
  );
  assert.equal(
    (release.match(/SOURCE_DATE_EPOCH: "315532800"/g) ?? []).length,
    2,
    "both package jobs fix the build epoch",
  );
  assert.ok(
    release.includes('RUSTFLAGS: "-C link-arg=/Brepro -C target-feature=+crt-static"'),
    "Windows links with deterministic PE timestamps and PDB GUIDs and keeps its static C runtime",
  );
  assert.ok(
    read("scripts", "prepare-bundle.mjs").includes('inherited.includes("+crt-static")'),
    "prepare-bundle does not repeat the static C runtime flag from the release job",
  );
  assert.ok(!release.includes("link-arg=-Wl,-no_uuid"), "macOS binaries keep LC_UUID; dyld aborts arm64 binaries without it");
  assert.ok(
    release.includes("dyld aborts arm64 binaries without it"),
    "the workflow documents why -no_uuid is not used",
  );
  assert.ok(release.includes("node scripts/release/pin-mtimes.mjs"), "the updater archive pins app mtimes");
  assert.ok(release.includes("gzip -n"), "the updater archive has no gzip timestamp");
  const dmg = read("scripts", "pack-macos-dmg.sh");
  assert.ok(dmg.includes("pin-mtimes.mjs"), "the DMG pins staged mtimes");
  assert.ok(dmg.includes("-fs HFS+"), "the DMG uses the same filesystem");
  const cli = read("scripts", "pack-cli.mjs");
  assert.ok(cli.includes("writeRuntimeArchive"), "the CLI archive uses the deterministic writer");
  assert.ok(!cli.includes('"-czf"'), "the CLI archive no longer uses tar -czf");
});
