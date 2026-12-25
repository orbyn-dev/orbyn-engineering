import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const TINY_JS_BYTES = 5 * 1024;
const walk = (dir) => (existsSync(dir) ? readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)])) : []);
const attr = (tag, name) => { const m = tag.match(new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`, "i")); return m ? (m[1] ?? m[2] ?? "") : null; };
const normalizeRef = (raw) => {
  const base = raw.split(/[?#]/)[0].trim();
  return !base || /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(base) ? null : (base.replace(/^(?:\.\/|\/)+/, "") || null);
};

function measureFiles(distDir, relPaths) {
  const seen = new Set(), files = [];
  let rawBytes = 0, gzBytes = 0, brBytes = 0;
  for (const rawPath of relPaths) {
    const clean = normalizeRef(rawPath);
    if (!clean || seen.has(clean)) continue;
    seen.add(clean);
    const full = path.resolve(distDir, clean), size = statSync(full).size;
    rawBytes += size;
    gzBytes += existsSync(`${full}.gz`) ? statSync(`${full}.gz`).size : size;
    brBytes += existsSync(`${full}.br`) ? statSync(`${full}.br`).size : size;
    files.push({ path: clean, rawBytes: size });
  }
  return { rawBytes, gzBytes, brBytes, files };
}

export function analyzeBootClosure(distDir) {
  const root = path.resolve(distDir);
  const html = readFileSync(path.join(root, "index.html"), "utf8").replace(/<!--[\s\S]*?-->/g, "");
  const scripts = [...html.matchAll(/<script\b[^>]*>/gi)].map((m) => attr(m[0], "src")).filter(Boolean);
  const links = [...html.matchAll(/<link\b[^>]*>/gi)].map((m) => ({ rel: (attr(m[0], "rel") ?? "").toLowerCase().split(/\s+/), href: attr(m[0], "href") }));
  const preloads = links.filter((l) => l.rel.includes("modulepreload") && l.href).map((l) => l.href);
  const stylesheets = links.filter((l) => l.rel.includes("stylesheet") && l.href).map((l) => l.href);
  const assetFiles = walk(path.join(root, "assets")).filter((f) => !/\.(gz|br)$/i.test(f));
  return {
    distDir: root, preloadCount: new Set(preloads.map(normalizeRef).filter(Boolean)).size, totalAssetCount: assetFiles.length,
    tinyJsChunkCount: assetFiles.filter((f) => /\.(?:m?js)$/i.test(f) && statSync(f).size < TINY_JS_BYTES).length,
    legacyWoffCount: assetFiles.filter((f) => /\.woff$/i.test(f)).length,
    js: measureFiles(root, [...scripts, ...preloads]), css: measureFiles(root, stylesheets),
  };
}

export function runCli(argv = process.argv.slice(2)) {
  const parseKb = (flag, raw) => {
    const val = raw === undefined || raw.trim() === "" ? NaN : Number(raw);
    if (!Number.isFinite(val) || val < 0) throw new Error(`invalid numeric budget for ${flag}: ${raw ?? "<missing>"}`);
    return val;
  };
  let distDir = path.resolve(import.meta.dirname, "../../dist"), asJson = false, maxJsRawKb, maxCssRawKb;
  try {
    for (let i = 0; i < argv.length; i += 1) {
      const a = argv[i];
      if (a === "--json") asJson = true;
      else if (a === "--max-js-raw-kb" || a.startsWith("--max-js-raw-kb=")) maxJsRawKb = parseKb("--max-js-raw-kb", a.includes("=") ? a.slice(16) : argv[++i]);
      else if (a === "--max-css-raw-kb" || a.startsWith("--max-css-raw-kb=")) maxCssRawKb = parseKb("--max-css-raw-kb", a.includes("=") ? a.slice(17) : argv[++i]);
      else if (a.startsWith("-")) throw new Error(`unknown flag: ${a}`);
      else distDir = path.resolve(a);
    }
  } catch (err) { console.error(err.message); return 1; }
  const report = analyzeBootClosure(distDir), failures = [];
  if (maxJsRawKb !== undefined && report.js.rawBytes > maxJsRawKb * 1024) failures.push(`initial JS raw ${report.js.rawBytes} B exceeds --max-js-raw-kb ${maxJsRawKb}`);
  if (maxCssRawKb !== undefined && report.css.rawBytes > maxCssRawKb * 1024) failures.push(`initial CSS raw ${report.css.rawBytes} B exceeds --max-css-raw-kb ${maxCssRawKb}`);
  console.log(asJson ? JSON.stringify(report, null, 2) : `JS raw=${report.js.rawBytes}B gz=${report.js.gzBytes}B br=${report.js.brBytes}B | CSS raw=${report.css.rawBytes}B gz=${report.css.gzBytes}B br=${report.css.brBytes}B | preloads=${report.preloadCount} assets=${report.totalAssetCount} tinyJs=${report.tinyJsChunkCount} woff=${report.legacyWoffCount}`);
  for (const msg of failures) console.error(msg);
  return failures.length === 0 ? 0 : 1;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exitCode = runCli();
