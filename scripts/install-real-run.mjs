// A real run of scripts/install.sh with the real `orbyn` and `orbynd` binaries. On macOS nothing is faked.
// On Linux the installer only knows macOS, so a `uname` shim answers Darwin; the archive, the checksum,
// the launcher, the channels and the service are real. Nothing but a throwaway HOME is written.
// Usage: node scripts/install-real-run.mjs <dir with built orbyn and orbynd>
import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { arch, platform, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { packCli } from "./pack-cli.mjs";

const scripts = dirname(fileURLToPath(import.meta.url));
const binaries = resolve(process.argv[2] ?? "");
const onMac = platform() === "darwin";
const target = onMac && arch() === "arm64" ? "aarch64-apple-darwin" : "x86_64-apple-darwin";
// Only a real Mac proves the architecture: on Linux the Linux binaries carry a Darwin label by design.
const wanted = target.startsWith("aarch64") ? "arm64" : "x86_64";
if (onMac) {
  for (const program of ["orbyn", "orbynd"]) {
    const file = join(binaries, program);
    let have;
    try {
      have = execFileSync("lipo", ["-archs", file], { encoding: "utf8" }).trim().split(/\s+/);
    } catch (error) {
      console.error(`${file}: not a Mac executable (${error.message.split("\n")[0]})`);
      process.exit(2);
    }
    if (!have.includes(wanted)) {
      console.error(`${file} is ${have.join(" ")}, but this Mac packs ${target}; build it for ${wanted}.`);
      process.exit(2);
    }
  }
}
const root = mkdtempSync(join(tmpdir(), "orbyn-real-install-"));
const requests = [];
let data;

try {
  const build = join(root, "build");
  mkdirSync(join(build, "ui"), { recursive: true });
  writeFileSync(join(build, "ui", "index.html"), "<!doctype html><title>orbyn-real-run</title>");
  mkdirSync(join(build, "library"), { recursive: true });
  writeFileSync(join(build, "library", "REVISION"), "real-run\n");
  const archive = await packCli({ target, binaries, build, out: join(root, "release") });
  const server = createServer((request, response) => {
    requests.push(request.url);
    const file = join(dirname(archive), basename(request.url));
    try {
      response.writeHead(200).end(readFileSync(file));
    } catch {
      response.writeHead(404).end();
    }
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const base = `http://127.0.0.1:${server.address().port}`;

  const shim = join(root, "shim");
  mkdirSync(shim);
  if (!onMac) {
    writeFileSync(join(shim, "uname"), `#!/bin/sh\ncase "$1" in -s) echo Darwin ;; -m) echo x86_64 ;; *) echo Darwin ;; esac\n`);
    chmodSync(join(shim, "uname"), 0o755);
  }
  console.log(`platform: ${onMac ? "real macOS, no uname shim" : "uname shim"}; target ${target}`);

  // Asynchronous on purpose: a blocking spawn would stop this process from answering the installer's download.
  const run = (command, args, env, cwd = root) =>
    new Promise((done) =>
      execFile(command, args, { env, cwd, encoding: "utf8" }, (error, stdout, stderr) =>
        done({ status: error ? (error.code ?? 1) : 0, stdout, stderr }),
      ),
    );

  const install = async (extra) => {
    const home = mkdtempSync(join(root, "home-"));
    requests.length = 0;
    const env = {
      ...process.env,
      HOME: home,
      PATH: `${shim}:${process.env.PATH}`,
      ORBYN_INSTALL_BASE: base,
      ORBYN_INSTALL_DIR: join(home, "bin"),
      ORBYN_HOME: join(home, "share"),
    };
    delete env.ORBYN_VERSION;
    delete env.ORBYN_CHANNEL;
    Object.assign(env, extra);
    const result = await run("sh", [join(scripts, "install.sh")], env, home);
    assert.equal(result.status, 0, result.stderr);
    return { home, env, out: result.stdout, asked: [...requests] };
  };

  const channels = [
    ["stable", {}, "/latest/download/"],
    ["nightly", { ORBYN_CHANNEL: "nightly" }, "/download/nightly/"],
    ["exact version", { ORBYN_VERSION: "v9.8.7", ORBYN_HOME: "Pat's $5 tools" }, "/download/v9.8.7/"],
  ];
  for (const [name, extra, folder] of channels) {
    const { home, asked } = await install(extra);
    assert.ok(asked.length === 2 && asked.every((p) => p.startsWith(folder)), `${name}: ${asked}`);
    if (extra.ORBYN_HOME) assert.ok(statSync(join(home, extra.ORBYN_HOME, "cli", "orbyn")).isFile());
    // Run outside the install directory so a relative ORBYN_HOME cannot depend on the caller's cwd.
    const launched = await run(join(home, "bin", "orbyn"), ["--version"], process.env);
    assert.equal(launched.status, 0, launched.stderr);
    const version = launched.stdout.trim();
    assert.match(version, /^orbyn /);
    console.log(`${name}: asked ${asked[0]}; launcher prints "${version}"`);
  }

  // The service, started through the installed launcher from the stable install.
  const { home, env } = await install({});
  data = join(home, "data");
  const orbyn = (...args) => run(join(home, "bin", "orbyn"), ["--data-dir", data, ...args], env);
  const started = await orbyn("start", "--no-open");
  console.log(`start: exit ${started.status}`);
  assert.equal(started.status, 0, started.stdout + started.stderr);
  const state = JSON.parse(readFileSync(join(data, "service.json"), "utf8"));
  const status = await orbyn("status");
  console.log(`status: ${status.stdout.trim().split("\n")[0]}`);
  assert.match(status.stdout, /Running at/);
  const page = await fetch(state.url);
  const html = await page.text();
  console.log(`GET ui: ${page.status} ${html.includes("orbyn-real-run") ? "the installed ui folder" : "other page"}`);
  assert.ok(html.includes("orbyn-real-run"), "the service did not serve the installed ui folder");
  console.log("REAL RUN OK");
  server.close();
} finally {
  // The detached service outlives a failed start, so find it by the pid it wrote in the throwaway data folder.
  let service;
  try {
    service = JSON.parse(readFileSync(join(data, "service.json"), "utf8")).pid;
  } catch {
    // No service.json: the service never started.
  }
  if (Number.isInteger(service) && service > 1) {
    try {
      process.kill(service);
      for (let waited = 0; waited < 50; waited++) {
        process.kill(service, 0);
        await new Promise((done) => setTimeout(done, 100));
      }
    } catch {
      // Gone: kill or the liveness probe threw.
    }
  }
  rmSync(root, { recursive: true, force: true });
}
