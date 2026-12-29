// Opt-in staging only. Do not start the IDE or construct a launcher here.
import {
  closeSync, copyFileSync, lstatSync, mkdirSync, mkdtempSync, openSync,
  readFileSync, readdirSync, readSync, realpathSync, renameSync, rmSync,
} from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const host = fileURLToPath(new URL("../", import.meta.url));
const fork = "967a4884cf59e0a18d7802316b37229eee20ddc1";

function file(path) {
  const stat = lstatSync(path);
  if (!stat.isFile() || !stat.size) throw new Error("Expected a non-empty file: " + path);
  return path;
}

function machine(path) {
  const fd = openSync(file(path), "r");
  try {
    const header = Buffer.alloc(64);
    const pe = Buffer.alloc(6);
    if (readSync(fd, header, 0, 64, 0) !== 64 || header.toString("latin1", 0, 2) !== "MZ" ||
        readSync(fd, pe, 0, 6, header.readUInt32LE(60)) !== 6 || pe.readUInt32LE() !== 0x4550 ||
        ![0x8664, 0xaa64].includes(pe.readUInt16LE(4))) {
      throw new Error("Expected Windows x64 or ARM64 PE header: " + path);
    }
    return pe.readUInt16LE(4);
  } finally {
    closeSync(fd);
  }
}

function copyTree(from, to) {
  if (!lstatSync(from).isDirectory()) throw new Error("Expected a directory: " + from);
  mkdirSync(to);
  for (const entry of readdirSync(from, { withFileTypes: true })) {
    const source = join(from, entry.name);
    const target = join(to, entry.name);
    if (entry.isDirectory()) copyTree(source, target);
    else if (entry.isFile()) copyFileSync(source, target);
    else throw new Error("Unsupported link or special file: " + source);
  }
}

function requireNew(path) {
  if (lstatSync(path, { throwIfNoEntry: false })) throw new Error("Output already exists: " + path);
}

export function stageWindows({ rscode, orbynd, ui, library, vscodeNotices, ghosttyNotices, output }) {
  const destination = resolve(output);
  requireNew(destination);
  const parent = realpathSync(dirname(destination));
  for (const input of [rscode, ui, library, join(host, "themes")]) {
    const rel = relative(realpathSync(input), parent);
    if (!isAbsolute(rel) && rel !== ".." && !rel.startsWith(".." + sep)) {
      throw new Error("Output must be outside input trees: " + input);
    }
  }
  const app = join(rscode, "resources", "app");
  const product = JSON.parse(readFileSync(file(join(app, "product.json")), "utf8"));
  const manifest = JSON.parse(readFileSync(file(join(app, "package.json")), "utf8"));
  if (product.commit !== fork || product.applicationName !== "rscode" ||
      product.version !== "1.150.0" || manifest.version !== "1.150.0") {
    throw new Error("Expected orbyn-dev/rscode " + fork + " with VS Code 1.150.0");
  }
  for (const name of ["LICENSE.txt", "NOTICE.txt"]) {
    if (!readFileSync(file(join(app, name)), "utf8").trim()) throw new Error("Blank " + name);
  }
  const arch = machine(join(rscode, "rscode.exe"));
  if (machine(join(rscode, "bun.exe")) !== arch || machine(orbynd) !== arch) {
    throw new Error("Mixed Windows architectures");
  }
  file(join(app, "out-exthost", "bootstrap-exthost.js"));
  file(join(ui, "index.html"));
  const notices = readFileSync(file(join(app, "ThirdPartyNotices.txt")), "utf8");
  for (const source of [vscodeNotices, ghosttyNotices]) {
    const notice = readFileSync(file(source), "utf8").trim();
    if (!notice || !notices.includes(notice)) throw new Error("Missing packaged notice: " + source);
  }

  const stage = mkdtempSync(join(parent, ".orbyn-stage-"));
  try {
    for (const name of ["rscode.exe", "bun.exe"]) copyFileSync(join(rscode, name), join(stage, name));
    const resources = join(stage, "resources");
    mkdirSync(resources);
    copyTree(app, join(resources, "app"));
    copyTree(ui, join(resources, "ui"));
    copyTree(join(host, "themes"), join(resources, "orbyn-themes"));
    mkdirSync(join(resources, "bin"));
    copyFileSync(orbynd, join(resources, "bin", "orbynd.exe"));
    mkdirSync(join(resources, "library"));
    for (const name of ["library.tar", "LICENSE", "REVISION"]) {
      copyFileSync(file(join(library, name)), join(resources, "library", name));
    }
    copyFileSync(file(join(host, "NOTICE.txt")), join(resources, "NOTICE.txt"));
    copyFileSync(vscodeNotices, join(resources, "ThirdPartyNotices.txt"));
    mkdirSync(join(resources, "ghostty_vt"));
    copyFileSync(ghosttyNotices, join(resources, "ghostty_vt", "NOTICES.txt"));
    requireNew(destination);
    renameSync(stage, destination);
  } catch (error) {
    rmSync(stage, { recursive: true, force: true });
    throw error;
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const names = ["rscode", "orbynd", "ui", "library", "vscodeNotices", "ghosttyNotices", "output"];
  const { values } = parseArgs({ options: Object.fromEntries(names.map(name => [name, { type: "string" }])) });
  for (const name of names) {
    if (!values[name]?.trim()) throw new Error("Missing --" + name);
  }
  stageWindows(values);
}
