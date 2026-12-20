import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const WEB = resolve(import.meta.dirname, "..");
const INPUTS = [
  "src", "public", "index.html", "vite.config.ts", "tsconfig.json", "package.json", "package-lock.json",
  "scripts/third-party-notices.mjs", ".env", ".env.local", ".env.production", ".env.production.local",
];

// Archive extraction can move timestamps backwards. Include names as well as bytes so
// renames, removals and replacing dist from another checkout invalidate the cache.
function fingerprint(root: string, paths: string[]): string {
  const hash = createHash("sha256");
  function visit(name: string) {
    const path = join(root, name);
    if (!existsSync(path)) return;
    if (statSync(path).isDirectory()) {
      for (const child of readdirSync(path).sort()) visit(join(name, child));
      return;
    }
    const bytes = readFileSync(path);
    hash.update(JSON.stringify([name, bytes.length])).update(bytes);
  }
  paths.forEach(visit);
  return hash.digest("hex");
}

export function ensureBuiltUi(root: string, build: () => void): void {
  const stamp = join(root, "node_modules/.cache/orbyn-e2e-ui");
  const source = JSON.stringify([process.env.NODE_ENV, process.env.VITE_USER_NODE_ENV, process.version, fingerprint(root, INPUTS)]);
  const snapshot = () => source + ":" + fingerprint(root, ["dist"]);
  if (existsSync(join(root, "dist/index.html")) && existsSync(stamp) && readFileSync(stamp, "utf8") === snapshot()) return;
  build();
  mkdirSync(dirname(stamp), { recursive: true });
  writeFileSync(stamp, snapshot());
}

/** Real service tests serve the production UI. Dev-server runs opt out. */
export default function globalSetup(): void {
  if (process.env.ORBYN_E2E_BUILT_UI === "0") return;
  ensureBuiltUi(WEB, () => {
    const started = Date.now();
    for (const args of [[join(WEB, "node_modules/vite/bin/vite.js"), "build"], [join(WEB, "scripts/third-party-notices.mjs")]]) {
      const result = spawnSync(process.execPath, args, { cwd: WEB, stdio: ["ignore", "inherit", "inherit"] });
      if (result.status !== 0) throw new Error(`Building the production UI for the real specs failed: node ${args.join(" ")}`);
    }
    console.log(`Built the production UI for the real specs in ${((Date.now() - started) / 1000).toFixed(1)} s`);
  });
}
