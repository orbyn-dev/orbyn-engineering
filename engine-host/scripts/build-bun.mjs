// Opt-in standalone Bun executable build for orbyn-engine-host (default remains Node v22 SEA in build-sea.mjs).
// Signing and notarization are a separate step; on macOS this script applies an ad-hoc signature matching build-sea.mjs.
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const EXTERNAL_SDKS = ["@anthropic-ai/claude-agent-sdk", "@cursor/sdk"];

/**
 * Builds the `bun build` argument list for a standalone `orbyn-engine-host` executable.
 * `--compile-autoload-package-json` is required so external disk SDKs loaded via `sdkLocation.mjs`
 * (e.g. `@cursor/sdk` importing `@bufbuild/protobuf`) resolve transitive packages from `sdk/node_modules`.
 */
export function bunBuildArgs({
  entry,
  outfile,
  bytecode = true,
  minify = true,
  target,
}) {
  const args = ["build", "--compile"];
  if (minify) args.push("--minify");
  if (bytecode) args.push("--bytecode");
  args.push(
    "--compile-autoload-package-json",
    "--no-compile-autoload-dotenv",
    "--no-compile-autoload-bunfig",
  );
  for (const pkg of EXTERNAL_SDKS) {
    args.push("--external", pkg);
  }
  if (target) {
    args.push("--target", target);
  }
  args.push(entry, "--outfile", outfile);
  return args;
}

export function resolveBunBin(env = process.env) {
  return env.ORBYN_BUN_BIN?.trim() || "bun";
}

export function isWindowsTarget(platform, target) {
  return target ? target.startsWith("bun-windows-") : platform === "win32";
}

export function shouldSignDarwin(platform, target) {
  return platform === "darwin" && (!target || target.startsWith("bun-darwin-"));
}

export function defaultOutfile(outDir, platform, target) {
  return join(outDir, isWindowsTarget(platform, target) ? "orbyn-engine-host.exe" : "orbyn-engine-host");
}

export function parseCli(argv) {
  let bytecode = true;
  let minify = true;
  let target;
  let outfile;
  const takeValue = (flag, index) => {
    const value = argv[index + 1];
    if (!value || value.startsWith("-")) {
      throw new Error(`Missing value for ${flag}`);
    }
    return value;
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--no-bytecode") bytecode = false;
    else if (arg === "--no-minify") minify = false;
    else if (arg === "--target") {
      target = takeValue(arg, i);
      i += 1;
    } else if (arg === "--outfile") {
      outfile = takeValue(arg, i);
      i += 1;
    } else {
      throw new Error(`Unknown option: ${arg}`);
    }
  }
  return { bytecode, minify, target, outfile };
}

function main() {
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  const out = join(root, "dist");

  const opts = parseCli(process.argv.slice(2));
  const bunBin = resolveBunBin(process.env);
  const bin = opts.outfile ? resolve(opts.outfile) : defaultOutfile(out, process.platform, opts.target);
  mkdirSync(dirname(bin), { recursive: true });

  const args = bunBuildArgs({
    entry: join(root, "src/main.mjs"),
    outfile: bin,
    bytecode: opts.bytecode,
    minify: opts.minify,
    target: opts.target,
  });

  try {
    execFileSync(bunBin, args, { cwd: root, stdio: "inherit" });
  } catch (error) {
    if (error && error.code === "ENOENT") {
      process.stderr.write(
        `build:bun requires Bun (tried "${bunBin}"). Install Bun or set ORBYN_BUN_BIN, or use the default "npm run build:sea".\n`,
      );
      process.exit(1);
    }
    throw error;
  }

  chmodSync(bin, 0o755);
  if (shouldSignDarwin(process.platform, opts.target)) {
    execFileSync("codesign", ["--force", "--sign", "-", bin], { stdio: "inherit" });
  }
  console.log(`built ${bin} (bun standalone)`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
