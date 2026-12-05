import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

const WEB = resolve(import.meta.dirname, "..");
const BUILT = join(WEB, "dist/index.html");
/** What the production bundle is made from: a change to any of these makes `dist` stale. */
const INPUTS = ["src", "public", "index.html", "vite.config.ts", "tsconfig.json", "package-lock.json", "scripts/third-party-notices.mjs"];

function newest(path: string): number {
  if (!existsSync(path)) return 0;
  const stat = statSync(path);
  if (!stat.isDirectory()) return stat.mtimeMs;
  return readdirSync(path).reduce((latest, name) => Math.max(latest, newest(join(path, name))), stat.mtimeMs);
}

/**
 * With ORBYN_E2E_BUILT_UI=1, builds the production UI once per `playwright test` run (so once per CI shard) for the real
 * specs in `e2e/real`: the service they start serves it instead of a cold Vite dev server that transforms thousands of modules
 * on the first page load. Without the variable the dev server stays the default and nothing is built. A build already newer than every input is reused, so a second run on the same checkout skips this.
 * This is `vite build` plus the notices file, not `npm run build`: the type check and the asserts are the web job's.
 */
export default function globalSetup(): void {
  if (process.env.ORBYN_E2E_BUILT_UI !== "1") return;
  if (existsSync(BUILT) && statSync(BUILT).mtimeMs >= Math.max(...INPUTS.map((input) => newest(join(WEB, input))))) return;
  const started = Date.now();
  for (const args of [[join(WEB, "node_modules/vite/bin/vite.js"), "build"], [join(WEB, "scripts/third-party-notices.mjs")]]) {
    const result = spawnSync(process.execPath, args, { cwd: WEB, stdio: ["ignore", "inherit", "inherit"] });
    if (result.status !== 0) throw new Error(`Building the production UI for the real specs failed: node ${args.join(" ")}`);
  }
  console.log(`Built the production UI for the real specs in ${((Date.now() - started) / 1000).toFixed(1)} s`);
}
