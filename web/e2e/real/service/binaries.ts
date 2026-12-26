import { dirname, resolve } from "node:path";

/** Cargo names both Windows binaries with .exe, which existsSync requires even before spawning. */
export function serviceBinaries(web: string, override?: string, platform = process.platform) {
  const suffix = platform === "win32" ? ".exe" : "";
  const bin = override ?? resolve(web, `../target/debug/orbynd${suffix}`);
  return { bin, fake: resolve(dirname(bin), `orbyn-fake-engine${suffix}`) };
}
