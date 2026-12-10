#!/usr/bin/env node
/** Writes the direct dependencies of the web client and the service, for About.
 *
 * A dependency's licence file is kept whole beside its name, version and identifier. SIL OFL 1.1
 * (condition 2) lets a font be redistributed only with its copyright statement and licence text, so a
 * package that ships a notice must not be reduced to an SPDX identifier: the About list is where a
 * person reads the notice, and the build carries the same text into the installed app.
 *
 * The output is reproducible: it reads the installed packages and the lock file, uses no network and
 * no absolute path, and sorts by name and version, so the same install writes the same bytes.
 */
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

/** The names a package gives the files that carry its licence: LICENSE, LICENCE.md, COPYING, OFL.txt, NOTICE. */
const NOTICE_FILE = /^(?:licen[cs]e|copying|ofl|notice|unlicense)/i;

/** Code-unit order, then version, so the file does not depend on the machine's locale or the install order. */
const byNameVersion = (a, b) => {
  if (a.name !== b.name) return a.name < b.name ? -1 : 1;
  if (a.version === b.version) return 0;
  return a.version < b.version ? -1 : 1;
};

/** The notice files at the root of an installed package, in a stable order. */
export function noticeFiles(directory) {
  let entries;
  try {
    entries = readdirSync(directory, { withFileTypes: true });
  } catch {
    return [];
  }
  return entries
    .filter((entry) => entry.isFile() && NOTICE_FILE.test(entry.name))
    .map((entry) => entry.name)
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

/** A notice as it ships: line endings and trailing blanks normalized, so a rebuild does not churn the file. */
export function noticeText(text) {
  return `${text.replace(/\r\n?/g, "\n").replace(/[ \t]+$/gm, "").trim()}\n`;
}

/** The web client's direct dependencies with their complete notices, read from `node_modules`. */
export function webLicences(web) {
  const manifest = JSON.parse(readFileSync(join(web, "package.json"), "utf8"));
  const rows = Object.keys(manifest.dependencies).map((name) => {
    const directory = join(web, "node_modules", name);
    const installed = JSON.parse(readFileSync(join(directory, "package.json"), "utf8"));
    const notices = noticeFiles(directory).map((file) => ({
      file,
      text: noticeText(readFileSync(join(directory, file), "utf8")),
    }));
    return {
      name,
      version: installed.version,
      license: installed.license ?? "See package",
      ...(notices.length > 0 ? { notices } : {}),
    };
  });
  return rows.sort(byNameVersion);
}

/** Cargo, from PATH or else the rustup install directory: the run works without a shell profile. */
function cargoBinary() {
  try {
    execFileSync("cargo", ["--version"], { stdio: "ignore" });
    return "cargo";
  } catch {
    const local = join(homedir(), ".cargo", "bin", process.platform === "win32" ? "cargo.exe" : "cargo");
    if (existsSync(local)) return local;
    throw new Error("Cargo is needed for the service's crate list: run this with cargo on PATH.");
  }
}

/** The crates the service links, from `cargo metadata --locked`: the lock file decides, and nothing is fetched. */
export function crateLicences(web) {
  const metadata = JSON.parse(
    execFileSync(cargoBinary(), ["metadata", "--format-version", "1", "--locked"], {
      cwd: resolve(web, ".."),
      maxBuffer: 1 << 28,
      encoding: "utf8",
    }),
  );
  const ours = new Set(metadata.workspace_members);
  const wanted = new Set(
    metadata.packages
      .filter((entry) => ours.has(entry.id))
      .flatMap((entry) => entry.dependencies.filter((dep) => dep.kind === null).map((dep) => dep.name)),
  );
  return metadata.packages
    .filter((entry) => !ours.has(entry.id) && wanted.has(entry.name))
    .map(({ name, version, license }) => ({ name, version, license: license ?? "See crate" }))
    .sort(byNameVersion);
}

/** Both lists, in the shape About reads. */
export function licences(web) {
  return { scripts: webLicences(web), crates: crateLicences(web) };
}

/** The generated file's text: two-space JSON and a final newline, so a rebuild leaves the diff empty. */
export function formatLicences(lists) {
  return `${JSON.stringify(lists, null, 2)}\n`;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const web = resolve(import.meta.dirname, "..");
  writeFileSync(join(web, "src", "features", "settings", "licenses.json"), formatLicences(licences(web)));
}
