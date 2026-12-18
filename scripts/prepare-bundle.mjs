// Builds the UI and the release service, then stages them for the Tauri bundle,
// along with a snapshot of the skills library so first launch needs no network.
import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, writeSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { hostPlan } from "./host-plan.mjs";
import { engineHostChoice, hostNodeProblem } from "./node-host-check.mjs";
import { stageVoiceModels } from "./voice/stage-voice-models.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const windows = process.platform === "win32";
const run = (command, args, cwd, env = process.env) =>
  execFileSync(command, args, { cwd, stdio: "inherit", shell: windows, env });

const host = /host: (\S+)/.exec(
  execFileSync("rustc", ["-vV"], { encoding: "utf8" }),
)[1];
const target = process.env.ORBYN_TARGET ?? host;
// Pull request checks build a faster profile (see `[profile.ci-release]` in Cargo.toml); anything else is `release`.
const profile = process.env.ORBYN_CARGO_PROFILE || "release";

const suffix = target.includes("windows") ? ".exe" : "";
// The engine host (Node single executable) and its SDKs ship for macOS arm64 and Windows x64, as
// `scripts/host-plan.mjs` decides. Every other target stages an empty placeholder and an empty sdk folder,
// because Tauri needs each `externalBin` file and resource path to exist; the app treats an empty file as
// "no host" and the service keeps the Rust drivers. Intel Macs stay on the Rust drivers (the executable
// crashes there), and a Windows arm64 host would need an arm64 Node.
const plan = hostPlan({ target, platform: process.platform, arch: process.arch });
const hostFile = join(root, "desktop/src-tauri/binaries", `orbyn-engine-host-${target}${suffix}`);
const dev = process.argv.includes("--dev");
const optOut = process.env.ORBYN_NO_ENGINE_HOST === "1";
const noEngineHost = dev && optOut;
const choice = engineHostChoice({ dev, optOut });
if (choice.note) {
  if (noEngineHost) console.log(choice.note);
  else writeSync(2, `${choice.note}\n`);
}

// The one-file host copies the Node that runs this build, so say no here, before the web and cargo builds,
// when that Node cannot make it.
if (plan.ship && !choice.skip) {
  const problem = hostNodeProblem({
    version: process.versions.node,
    executableBytes: readFileSync(process.execPath),
  });
  if (problem) {
    writeSync(2, `${problem}\n`);
    process.exit(1);
  }
}

run("npm", ["run", "build"], join(root, "web"));
// A static C runtime, so the installer needs no redistributable. The release job already
// carries +crt-static in RUSTFLAGS (it replaces the desktop crate's .cargo/config.toml), so
// do not repeat the feature there; local builds without RUSTFLAGS still get it here.
const inherited = process.env.RUSTFLAGS ?? "";
const flags =
  target.includes("windows-msvc") && !inherited.includes("+crt-static")
    ? { RUSTFLAGS: `${inherited} -C target-feature=+crt-static`.trim() }
    : {};
run(
  "cargo",
  ["build", ...(profile === "release" ? ["--release"] : ["--profile", profile]), "-p", "orbynd", "--bin", "orbynd", "--bin", "orbyn", "--target", target],
  root,
  { ...process.env, ...flags },
);

const build = join(root, "build");
rmSync(build, { recursive: true, force: true });
mkdirSync(join(root, "desktop/src-tauri/binaries"), { recursive: true });
cpSync(join(root, "web/dist"), join(build, "ui"), { recursive: true });

// `git archive` reads objects, so links stay links on any host, and no checkout of the
// library is left to go stale. The license ships inside the archive and beside it.
const library = join(build, "library");
const [libraryUrl, revision] = readFileSync(join(root, "scripts/library.lock"), "utf8")
  .trim()
  .split(/\s+/);
const fetched = mkdtempSync(join(tmpdir(), "orbyn-library-"));
const git = (...args) => execFileSync("git", args, { cwd: fetched });
git("init", "--quiet", "--bare");
git("fetch", "--quiet", "--depth", "1", libraryUrl, revision);
mkdirSync(library, { recursive: true });
git("archive", "--format=tar", `--output=${join(library, "library.tar")}`, revision);
writeFileSync(join(library, "LICENSE"), git("show", `${revision}:LICENSE`));
writeFileSync(join(library, "REVISION"), `${revision}\n`);
rmSync(fetched, { recursive: true, force: true });

for (const program of ["orbynd", "orbyn"]) {
  cpSync(
    join(root, "target", target, profile, `${program}${suffix}`),
    join(root, "desktop/src-tauri/binaries", `${program}-${target}${suffix}`),
  );
}

if (plan.ship && !choice.skip) {
  const hostDir = join(root, "engine-host");
  run("npm", ["ci"], hostDir);
  run("npm", ["run", "build:sea"], hostDir);
  cpSync(join(hostDir, "dist", `orbyn-engine-host${suffix}`), hostFile);
  chmodSync(hostFile, 0o755);
  // The Claude and Cursor SDKs: a production node_modules the host loads from a `sdk` folder beside its executable:
  // Contents/Resources/sdk beside Contents/MacOS on macOS, beside the app exe on Windows (engine-host/src/sdkLocation.mjs).
  // Their native files cannot live inside the single executable.
  run("npm", ["run", "prepare:sdks", "--", "--platform", plan.sdk.platform, "--arch", plan.sdk.arch], hostDir);
  cpSync(join(hostDir, "dist/sdk"), join(build, "sdk"), { recursive: true });
} else {
  writeFileSync(hostFile, "");
  // Tauri needs every resource path to exist. Where there is no host there are no SDKs: an empty folder keeps the bundle shape.
  mkdirSync(join(build, "sdk"), { recursive: true });
  writeFileSync(join(build, "sdk", "README.txt"), "No engine host in this build, so no engine SDKs.\n");
}

// The bundled DeepSeek Harness runtime, built by scripts/deepseek/build-runtime.mjs for this
// target (or pointed at by DEEPSEEK_RUNTIME_DIR). Release packaging sets
// ORBYN_REQUIRE_DEEPSEEK=1 so a package never ships without it; a dev build without one
// stages a note instead, and the service offers no external fallback.
const deepseekSource = process.env.DEEPSEEK_RUNTIME_DIR ?? join(root, "build", "deepseek-runtime", target);
const deepseekOut = join(build, "deepseek");
if (existsSync(join(deepseekSource, "runtime.json"))) {
  cpSync(deepseekSource, deepseekOut, { recursive: true });
} else if (process.env.ORBYN_REQUIRE_DEEPSEEK === "1") {
  throw new Error(
    `No bundled DeepSeek runtime at ${deepseekSource}. Build it with: node scripts/deepseek/build-runtime.mjs --source-repo <clone at the pin> --out ${deepseekSource} (see UPSTREAM.md).`,
  );
} else {
  mkdirSync(deepseekOut, { recursive: true });
  writeFileSync(
    join(deepseekOut, "README.txt"),
    "No bundled DeepSeek runtime was staged for this build. DeepSeek is unavailable in this build; release packages must include it (ORBYN_REQUIRE_DEEPSEEK=1).\n",
  );
}

// Voice models: copy verified offline weights when staged locally or via $ORBYN_VOICE_MODELS_DIR;
// otherwise stage a README placeholder so Tauri's `../../build/models` resource always resolves in CI/dev.
stageVoiceModels({ root, buildDir: build });
