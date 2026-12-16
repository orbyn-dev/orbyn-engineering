// Compares the active DeepSeek Harness pin with upstream releases. It only reports;
// moving the pin is a reviewed change to scripts/deepseek-pin.json. Release
// preparation runs it, and --require-production makes a candidate pin fail.
//
// Usage: node scripts/deepseek/check-upstream.mjs [--source <clone>] [--require-production] [--json]
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseVersion, readPin } from "./lib.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const DEFAULT_PIN = join(root, "scripts", "deepseek-pin.json");

function parseArgs(argv) {
  const options = { pin: DEFAULT_PIN };
  for (let index = 0; index < argv.length; index += 1) {
    const token = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(`${token} needs a value.`);
      return argv[(index += 1)];
    };
    switch (token) {
      case "--pin": options.pin = value(); break;
      case "--source": options.source = value(); break;
      case "--require-production": options.requireProduction = true; break;
      case "--json": options.json = true; break;
      default: throw new Error(`Unknown option ${token}.`);
    }
  }
  return options;
}

function git(args, cwd) {
  return execFileSync("git", args, { cwd, encoding: "utf8", timeout: 30_000 }).trim();
}

/** Reads upstream tags and branch heads from a git URL or a local clone. */
export function readUpstream({ repository, source }) {
  const where = source ? ["-C", source] : [];
  const tags = git([...where, "ls-remote", "--tags", "--heads", repository], source).split(/\r?\n/).filter(Boolean);
  return summarizeUpstream(tags);
}

/** Turns `git ls-remote` lines into the release facts the pin is compared against. */
export function summarizeUpstream(lines) {
  const tags = [];
  let master = null;
  for (const line of lines) {
    const [sha, ref] = line.trim().split(/\s+/);
    if (!sha || !ref) continue;
    if (ref === "refs/heads/master") master = sha;
    const match = /^refs\/tags\/(dsh-v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$/.exec(ref);
    if (match) {
      const version = match[1].slice("dsh-v".length);
      tags.push({ tag: match[1], version, commit: sha });
    }
  }
  tags.sort((left, right) => {
    const a = parseVersion(left.version.replace(/-.*$/, ""));
    const b = parseVersion(right.version.replace(/-.*$/, ""));
    if (!a || !b) return left.tag.localeCompare(right.tag);
    for (let index = 0; index < 3; index += 1) if (a[index] !== b[index]) return a[index] - b[index];
    const leftPre = left.version.includes("-") ? 0 : 1;
    const rightPre = right.version.includes("-") ? 0 : 1;
    return leftPre - rightPre || left.tag.localeCompare(right.tag);
  });
  return { tags, latest: tags.at(-1) ?? null, master };
}

/** Classifies the active pin against upstream facts. */
export function comparePin(pin, upstream, { name = "candidate" } = {}) {
  const latest = upstream.latest;
  const newerTag = latest && latest.version !== pin.version ? latest : null;
  const newerStable = pin.version.includes("-") && latest && !latest.version.includes("-") ? latest : null;
  return {
    pin: { name, tag: pin.tag, commit: pin.commit, version: pin.version, productionQualified: pin.productionQualified === true },
    upstream: { latestTag: latest?.tag ?? null, latestTagCommit: latest?.commit ?? null, master: upstream.master },
    status: {
      tagMatchesLatest: latest?.tag === pin.tag,
      masterAhead: Boolean(upstream.master && upstream.master !== pin.commit),
      newerStableRelease: newerStable?.tag ?? null,
      newerTag: newerTag?.tag ?? null,
      productionReady: pin.productionQualified === true && latest?.version === pin.version,
    },
  };
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const { pin } = readPin(options.pin);
  const { active, name } = readPin(options.pin);
  const upstream = readUpstream({ repository: pin.repository, source: options.source });
  const report = comparePin(active, upstream, { name });
  report.firstRun = !(upstream.master === pin.upstreamCheck?.master);
  if (options.json) console.log(JSON.stringify(report, null, 2));
  else {
    const { status } = report;
    console.log(`Active pin: ${report.pin.tag} (${report.pin.commit.slice(0, 12)}), ${report.pin.productionQualified ? "production-qualified" : "candidate — read the release notes before production use"}.`);
    console.log(`Upstream: latest tag ${report.upstream.latestTag ?? "none"} (${String(report.upstream.latestTagCommit ?? "?").slice(0, 12)}), master ${String(report.upstream.master ?? "?").slice(0, 12)}.`);
    if (status.newerStableRelease) console.log(`A stable release exists beyond the candidate: ${status.newerStableRelease}. Qualify it before production.`);
    else if (status.newerTag) console.log(`A newer tag exists: ${status.newerTag}. Review it for the next pin.`);
    else console.log("The active pin is the latest published tag.");
    if (status.masterAhead) console.log("Upstream master has moved past the pin; it is never pulled at app startup.");
  }
  if (options.requireProduction && !report.pin.productionQualified) {
    console.error("No production-qualified DeepSeek Harness pin: the active pin is a release candidate.");
    process.exitCode = 1;
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(`DeepSeek upstream check failed: ${error?.message ?? error}`);
    process.exitCode = 1;
  });
}
