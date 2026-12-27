// Packs a stand-in CLI with pack-cli.mjs, serves it from loopback as a release would,
// and runs this platform's installer against it: install.sh on macOS, install.ps1 on
// Windows. Every folder the installer writes is a throwaway one. On Linux, where CI
// does not run an installer, only the shell installer's refusal case and the static
// parity case run.
import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { machine, tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { writeRuntimeArchive } from "./release/archive.mjs";
import { packCli } from "./pack-cli.mjs";

const scripts = dirname(fileURLToPath(import.meta.url));
const windows = process.platform === "win32";
const arm = machine() === "arm64" || machine() === "aarch64";
const target = `${arm ? "aarch64" : "x86_64"}-${windows ? "pc-windows-msvc" : "apple-darwin"}`;
const skip = !["darwin", "win32"].includes(process.platform) && "the installers target macOS and Windows";

let root;
let archive;
let server;
let base;
let corrupt = false;
let serveDir;
const requests = [];

before(async () => {
  root = mkdtempSync(join(tmpdir(), "orbyn-install-test-"));
  if (skip) {
    // The refusal case below still runs here: the shell installer refuses the version before
    // its platform check, so Linux needs no archive and no server, only a dead base address.
    base = "http://127.0.0.1:9";
    return;
  }
  const binaries = join(root, "binaries");
  mkdirSync(binaries);
  for (const program of ["orbyn", "orbynd"]) {
    if (windows) {
      // A real program to launch: Node itself answers `--version`.
      cpSync(process.execPath, join(binaries, `${program}.exe`));
    } else {
      const file = join(binaries, program);
      writeFileSync(file, `#!/bin/sh\necho "${program} $*"\n`);
      chmodSync(file, 0o755);
    }
  }
  const build = join(root, "build");
  mkdirSync(join(build, "ui"), { recursive: true });
  writeFileSync(join(build, "ui", "index.html"), "<!doctype html>");
  mkdirSync(join(build, "library"), { recursive: true });
  writeFileSync(join(build, "library", "REVISION"), "test\n");
  archive = await packCli({ target, binaries, build, out: join(root, "release") });
  serveDir = dirname(archive);

  server = createServer((request, response) => {
    requests.push(request.url);
    const name = basename(request.url);
    const file = join(serveDir, name);
    if (!name.startsWith("orbyn-cli-") || !existsSync(file)) {
      response.writeHead(404).end();
      return;
    }
    const body = readFileSync(file);
    if (corrupt && name.endsWith(".tar.gz")) body[body.length - 1] ^= 0xff;
    response.writeHead(200).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  base = `http://127.0.0.1:${server.address().port}`;
});

after(() => {
  server?.close();
  if (root) rmSync(root, { recursive: true, force: true });
});

function installEnv(home, overrides = {}) {
  const settings = { ...process.env };
  if (windows) {
    // Let Windows PowerShell discover its own modules when Node runs under PowerShell 7.
    for (const key of Object.keys(settings)) {
      const name = key.toLowerCase();
      if (name === "psmodulepath" || name === "psmoduleanalysiscachepath") delete settings[key];
    }
    settings.PSModuleAnalysisCachePath = join(home, "ModuleAnalysisCache");
  }
  delete settings.ORBYN_VERSION;
  delete settings.ORBYN_CHANNEL;
  return Object.assign(settings, {
    HOME: home,
    USERPROFILE: home,
    ORBYN_INSTALL_BASE: base,
    ORBYN_INSTALL_DIR: join(home, "bin"),
    ORBYN_HOME: join(home, "share"),
    ...overrides,
  });
}

function install(env) {
  const home = mkdtempSync(join(root, "home-"));
  return runIn(home, installEnv(home, env));
}

function runIn(home, env, windowsScript = join(scripts, "install.ps1")) {
  const [command, args] = windows
    ? ["powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", windowsScript]]
    : ["sh", [join(scripts, "install.sh")]];
  return new Promise((done) =>
    execFile(command, args, { env, encoding: "utf8" }, (error, stdout, stderr) =>
      done({ status: error ? (error.code ?? 1) : 0, stdout, stderr, home, env }),
    ),
  );
}

const launcher = (home) => join(home, "bin", windows ? "orbyn.cmd" : "orbyn");

function launch(home, ...args) {
  const [command, list] = windows ? ["cmd.exe", ["/d", "/c", launcher(home), ...args]] : [launcher(home), args];
  return new Promise((done, fail) =>
    execFile(command, list, { encoding: "utf8" }, (error, stdout) => (error ? fail(error) : done(stdout.trim()))),
  );
}

test("the latest stable release installs and its launcher runs the command", { skip }, async () => {
  requests.length = 0;
  const result = await install();
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(requests, [
    `/latest/download/orbyn-cli-${target}.tar.gz`,
    `/latest/download/orbyn-cli-${target}.tar.gz.sha256`,
  ]);
  const cli = join(result.home, "share", "cli");
  for (const file of ["ui/index.html", "library/REVISION", windows ? "orbynd.exe" : "orbynd"]) {
    assert.ok(existsSync(join(cli, file)), file);
  }
  const output = await launch(result.home, "--version");
  assert.equal(output, windows ? process.version : "orbyn --version");
});

function stageBins(dir, ext = windows ? ".exe" : "") {
  mkdirSync(dir, { recursive: true });
  for (const name of ["orbyn", "orbynd"]) writeFileSync(join(dir, name + ext), "fixture", { mode: 0o755 });
}

test("CLI packaging refuses missing or empty UI before writing a release", async () => {
  const build = mkdtempSync(join(root, "partial-"));
  const [out, binaries] = [join(build, "out"), join(build, "bin")];
  stageBins(binaries);
  for (const empty of [false, true]) {
    if (empty) { mkdirSync(join(build, "ui")); writeFileSync(join(build, "ui", "index.html"), ""); }
    await assert.rejects(packCli({ target, binaries, build, out }), /index\.html/);
    assert.ok(!existsSync(out));
  }
});

test("CLI packaging refuses a symlinked UI entry before writing a release", { skip: windows && "file symlinks require elevation on Windows" }, async () => {
  const build = mkdtempSync(join(root, "symlink-"));
  const [out, binaries] = [join(build, "out"), join(build, "bin")];
  stageBins(binaries, "");
  mkdirSync(join(build, "ui"));
  writeFileSync(join(build, "ui", "target.html"), "<!doctype html>");
  symlinkSync("target.html", join(build, "ui", "index.html"));
  await assert.rejects(packCli({ target, binaries, build, out }), /index\.html/);
  assert.ok(!existsSync(out));
});

test("a checked archive with missing or empty UI preserves the working command", { skip }, async () => {
  const first = await install();
  assert.equal(first.status, 0, first.stderr);
  const stage = mkdtempSync(join(root, "partial-"));
  stageBins(stage);
  const original = serveDir;
  serveDir = mkdtempSync(join(root, "incomplete-"));
  try {
    const file = join(serveDir, basename(archive));
    for (const empty of [false, true]) {
      if (empty) { mkdirSync(join(stage, "ui")); writeFileSync(join(stage, "ui", "index.html"), ""); }
      const { sha256 } = await writeRuntimeArchive(stage, file);
      writeFileSync(file + ".sha256", sha256 + "  " + basename(file) + "\n");
      const failed = await runIn(first.home, first.env);
      assert.notEqual(failed.status, 0);
      assert.match(failed.stderr, /index\.html/);
      assert.equal(readFileSync(join(first.env.ORBYN_HOME, "cli", "ui", "index.html"), "utf8"), "<!doctype html>");
      assert.equal(await launch(first.home, "--version"), windows ? process.version : "orbyn --version");
    }
  } finally { serveDir = original; }
});

test("the Windows launcher preserves Unicode paths, arguments, exit status and code page", { skip: !windows }, async () => {
  const home = join(root, "r\u00e9sum\u00e9-\u65e5\u672c\u8a9e with spaces");
  const bin = join(home, "command bin");
  const result = await install({ ORBYN_HOME: join(home, "data"), ORBYN_INSTALL_DIR: bin });
  assert.equal(result.status, 0, result.stderr);
  const probe = join(home, "argument probe.cjs");
  const receipt = join(home, "arguments.json");
  writeFileSync(probe, `require("node:fs").writeFileSync(process.env.ORBYN_TEST_RECEIPT, JSON.stringify(process.argv.slice(2))); process.exit(37);`);
  const driver = join(root, "launch.cmd");
  const shadowCwd = join(root, "shadow cwd");
  const shadowPath = join(root, "shadow path");
  const shadowReceipt = join(root, "shadow-called");
  for (const folder of [shadowCwd, shadowPath]) {
    mkdirSync(folder);
    writeFileSync(join(folder, "chcp.cmd"), '@echo shadow>"%ORBYN_TEST_SHADOW_RECEIPT%"\r\n');
  }
  // Environment expansion supplies Unicode paths without encoding them in this driver.
  writeFileSync(driver, [
    "@echo off",
    '"%SystemRoot%\\System32\\chcp.com" %ORBYN_TEST_CODEPAGE% >nul',
    'call "%ORBYN_TEST_LAUNCHER%" "%ORBYN_TEST_PROBE%" "two words" "" "a&b" "%ORBYN_TEST_ARGUMENT%"',
    'set "result=%errorlevel%"',
    '"%SystemRoot%\\System32\\chcp.com"',
    "exit /b %result%",
    "",
  ].join("\r\n"));
  for (const [codepage, shadow] of [[437, "cwd"], [932, "cwd"], [65001, "cwd"], [437, "path"]]) {
    for (const shell of ["cmd.exe", "powershell.exe"]) {
      const args = shell === "cmd.exe"
        ? ["/d", "/c", driver]
        : ["-NoProfile", "-Command", "& $env:ORBYN_TEST_DRIVER; exit $LASTEXITCODE"];
      const actual = await new Promise((done) => execFile(shell, args, {
        encoding: "utf8",
        cwd: shadow === "cwd" ? shadowCwd : root,
        env: {
          ...process.env,
          PATH: `${shadowPath};${process.env.PATH}`,
          ORBYN_TEST_DRIVER: driver,
          ORBYN_TEST_LAUNCHER: join(bin, "orbyn.cmd"),
          ORBYN_TEST_PROBE: probe,
          ORBYN_TEST_RECEIPT: receipt,
          ORBYN_TEST_CODEPAGE: String(codepage),
          ORBYN_TEST_ARGUMENT: "r\u00e9sum\u00e9 \u65e5\u672c\u8a9e",
          ORBYN_TEST_SHADOW_RECEIPT: shadowReceipt,
        },
      }, (error, stdout, stderr) => done({ status: error?.code ?? 0, stdout, stderr })));
      assert.equal(actual.status, 37, `${shell}, code page ${codepage}: ${actual.stderr}`);
      assert.ok(!existsSync(shadowReceipt), `${shell} executed the ${shadow} chcp shadow`);
      assert.deepEqual(JSON.parse(readFileSync(receipt, "utf8")), ["two words", "", "a&b", "r\u00e9sum\u00e9 \u65e5\u672c\u8a9e"]);
      assert.match(actual.stdout, new RegExp(`\\b${codepage}\\b`), "the caller's code page changed");
    }
  }
});

test("the Windows launcher saves only the digits of the code page, in any locale", { skip: !windows }, async () => {
  const result = await install({ ORBYN_HOME: join(root, "cp-data"), ORBYN_INSTALL_DIR: join(root, "cp-bin") });
  assert.equal(result.status, 0, result.stderr);
  const line = readFileSync(join(root, "cp-bin", "orbyn.cmd"), "utf8").split(/\r?\n/).find((l) => l.startsWith("for /f"));
  assert.ok(line, "the launcher reads the code page");
  for (const [output, digits] of [["Active code page: 437", "437"], ["Aktive Codepage: 850.", "850"], ["Page de codes active : 1252", "1252"]]) {
    const driver = join(root, "codepage.cmd");
    // Replace chcp with a fixed line of output so every locale's form can be parsed here.
    writeFileSync(driver, ["@echo off", line.replace(/\('.*'\)/, `('echo ${output}')`), "echo [%_orbyn_cp%]", ""].join("\r\n"));
    const actual = await new Promise((done) => execFile("cmd.exe", ["/d", "/c", driver], { encoding: "utf8" }, (error, stdout) => done(stdout)));
    assert.equal(actual.trim(), `[${digits}]`, output);
  }
});

test("an exact version, an empty version and the nightly channel pick their own release", { skip }, async () => {
  for (const [env, folder] of [
    [{ ORBYN_VERSION: "v1.2.3" }, "/download/v1.2.3/"],
    [{ ORBYN_VERSION: "1.2.3", ORBYN_CHANNEL: "nightly" }, "/download/v1.2.3/"],
    // An empty ORBYN_VERSION is the unset default, not a version.
    [{ ORBYN_VERSION: "" }, "/latest/download/"],
    [{ ORBYN_CHANNEL: "nightly" }, "/download/nightly/"],
  ]) {
    requests.length = 0;
    const result = await install(env);
    assert.equal(result.status, 0, result.stderr);
    assert.ok(requests.every((path) => path.startsWith(folder)), `${JSON.stringify(env)}: ${requests}`);
  }
});

test("an unknown channel is refused before any download", { skip }, async () => {
  requests.length = 0;
  const result = await install({ ORBYN_CHANNEL: "beta" });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /stable or nightly/);
  assert.deepEqual(requests, []);
});

test("a checksum mismatch installs nothing and keeps the earlier install", { skip }, async () => {
  const first = await install();
  assert.equal(first.status, 0, first.stderr);
  const marker = join(first.home, "share", "cli", "kept");
  writeFileSync(marker, "");
  corrupt = true;
  try {
    const second = await runIn(first.home, first.env);
    assert.notEqual(second.status, 0);
    assert.match(second.stderr, /does not match its checksum/);
    assert.ok(existsSync(marker), "the earlier install was replaced");
  } finally {
    corrupt = false;
  }
});

test("an unreachable release says so and installs nothing", { skip }, async () => {
  const missing = await install({ ORBYN_INSTALL_BASE: "http://127.0.0.1:9" });
  assert.notEqual(missing.status, 0);
  assert.match(missing.stderr, /could not download/);
  assert.ok(!existsSync(launcher(missing.home)));
});

// An archive built by hand, served in place of the real one with a matching checksum, so the installer's own checks
// on what the archive holds are what answer. Unix only: the shell installer's tar.
const unixOnly = skip || (windows && "the shell installer and tar run on macOS");

// Fail only the replacement rename. The backup and restore use the real move command.
async function failActivation({ home, env }, phase) {
  if (windows) {
    const driver = join(home, "fail-switch.ps1");
    writeFileSync(driver, [
      '$ErrorActionPreference = "Stop"',
      'function Move-Item($LiteralPath, $Destination) {',
      '  if ($env:FAIL_PHASE -eq "package" -and $Destination -eq (Join-Path $env:ORBYN_HOME "cli") -and $LiteralPath -notlike "*.old") { throw "injected move error" }',
      '  Microsoft.PowerShell.Management\\Move-Item -LiteralPath $LiteralPath -Destination $Destination',
      '}',
      'if ($env:FAIL_PHASE -eq "launcher") {',
      '  $path = Join-Path $env:ORBYN_INSTALL_DIR "orbyn.cmd"',
      '  $lock = [IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)',
      '  try { & $env:INSTALLER_UNDER_TEST } finally { $lock.Dispose() }',
      '} else { & $env:INSTALLER_UNDER_TEST }',
    ].join("\r\n"));
    return runIn(home, { ...env, FAIL_PHASE: phase, INSTALLER_UNDER_TEST: join(scripts, "install.ps1") }, driver);
  }
  const shim = join(home, "shim");
  mkdirSync(shim);
  writeFileSync(join(shim, "mv"), [
    "#!/bin/sh",
    phase === "launcher"
      ? 'if [ "$3" = "$ORBYN_INSTALL_DIR/orbyn" ]; then echo "injected move error" >&2; exit 73; fi'
      : 'if [ "$2" = "$ORBYN_HOME/cli" ] && [ "$1" != "${1%.old}.old" ]; then echo "injected move error" >&2; exit 73; fi',
    'exec /bin/mv "$@"',
    "",
  ].join("\n"), { mode: 0o755 });
  return runIn(home, { ...env, PATH: shim + ":" + env.PATH });
}

for (const phase of ["package", "launcher"]) {
  test(`a failed CLI ${phase} switch restores the previous command and allows a retry`, { skip }, async () => {
    const first = await install();
    assert.equal(first.status, 0, first.stderr);
    const marker = join(first.env.ORBYN_HOME, "cli", "kept");
    writeFileSync(marker, "original");
    const original = readFileSync(launcher(first.home));
    const failed = await failActivation(first, phase);
    assert.notEqual(failed.status, 0);
    assert.match(failed.stderr, windows && phase === "launcher" ? /Replace/ : /injected move error/);
    assert.deepEqual(readFileSync(launcher(first.home)), original);
    assert.equal(readFileSync(marker, "utf8"), "original");
    assert.equal(await launch(first.home, "--version"), windows ? process.version : "orbyn --version");
    const retry = await runIn(first.home, first.env);
    assert.equal(retry.status, 0, retry.stderr);
    assert.ok(!existsSync(marker));
    assert.equal(await launch(first.home, "--version"), windows ? process.version : "orbyn --version");
  });
}

test("the launcher cannot live inside the package or its backup", { skip }, async () => {
  const first = await install();
  assert.equal(first.status, 0, first.stderr);
  const marker = join(first.env.ORBYN_HOME, "cli", "kept");
  writeFileSync(marker, "original");
  for (const folder of ["cli", "cli.old"]) {
    const bin = join(first.env.ORBYN_HOME, folder, "bin");
    const failed = await runIn(first.home, { ...first.env, ORBYN_INSTALL_DIR: bin });
    assert.notEqual(failed.status, 0);
    assert.match(failed.stderr, /ORBYN_INSTALL_DIR/);
    assert.equal(readFileSync(marker, "utf8"), "original");
    assert.equal(await launch(first.home, "--version"), windows ? process.version : "orbyn --version");
  }
});

test("a failed activation restores a non-directory cli file or symlink without leaving stage.old", { skip: process.platform !== "darwin" }, async () => {
  const cases = [
    {
      name: "regular file",
      setup(home, cli) {
        writeFileSync(cli, "kept-file");
      },
      verify(home, cli) {
        assert.ok(lstatSync(cli).isFile(), "regular file was restored");
        assert.equal(readFileSync(cli, "utf8"), "kept-file");
      },
    },
    {
      name: "symlink to file",
      setup(home, cli) {
        const targetFile = join(home, "target-file");
        writeFileSync(targetFile, "target-body");
        symlinkSync(targetFile, cli);
      },
      verify(home, cli) {
        const targetFile = join(home, "target-file");
        assert.ok(lstatSync(cli).isSymbolicLink(), "symlink was restored");
        assert.equal(readlinkSync(cli), targetFile);
        assert.equal(readFileSync(targetFile, "utf8"), "target-body");
      },
    },
    {
      name: "broken symlink",
      setup(home, cli) {
        symlinkSync(join(home, "missing-target"), cli);
      },
      verify(home, cli) {
        assert.ok(lstatSync(cli).isSymbolicLink(), "broken symlink was restored");
        assert.equal(readlinkSync(cli), join(home, "missing-target"));
      },
    },
  ];
  for (const { name, setup, verify } of cases) {
    const home = mkdtempSync(join(root, "nondir-"));
    const env = installEnv(home);
    const cli = join(env.ORBYN_HOME, "cli");
    mkdirSync(env.ORBYN_HOME, { recursive: true });
    setup(home, cli);
    const failed = await failActivation({ home, env }, "launcher");
    assert.notEqual(failed.status, 0, name);
    assert.match(failed.stderr, /injected move error/, name);
    verify(home, cli);
    assert.deepEqual(readdirSync(env.ORBYN_HOME), ["cli"], `${name} left behind backup or stage files`);
    assert.deepEqual(readdirSync(env.ORBYN_INSTALL_DIR), [], `${name} left behind launcher files`);
  }
});

test("a launcher reached through the old package stays usable after a refused upgrade", { skip: process.platform !== "darwin" }, async () => {
  const { home, env, status, stderr } = await install();
  assert.equal(status, 0, stderr);
  const route = join(env.ORBYN_HOME, "cli", "bin");
  symlinkSync(env.ORBYN_INSTALL_DIR, route);
  const failed = await runIn(home, { ...env, ORBYN_INSTALL_DIR: route });
  assert.notEqual(failed.status, 0);
  assert.equal(execFileSync(join(route, "orbyn"), ["--version"], { encoding: "utf8" }).trim(), "orbyn --version");
  assert.deepEqual(readdirSync(env.ORBYN_HOME), ["cli"]);
  assert.deepEqual(readdirSync(env.ORBYN_INSTALL_DIR), ["orbyn"]);
  assert.match(failed.stderr, /ORBYN_INSTALL_DIR/);
});

function serveArchive(entries) {
  const dir = mkdtempSync(join(root, "alt-"));
  const archiveName = basename(archive);
  const file = join(dir, archiveName);
  const spec = JSON.stringify({ file, entries });
  execFileSync("python3", [
    "-I",
    "-c",
    [
      "import io, json, sys, tarfile",
      "spec = json.loads(sys.argv[1])",
      "with tarfile.open(spec['file'], 'w:gz') as tar:",
      "    for entry in spec['entries']:",
      "        name, mode = entry[0], entry[1]",
      "        info = tarfile.TarInfo(name)",
      "        if len(entry) > 2:",
      "            info.type = tarfile.SYMTYPE",
      "            info.linkname = entry[2]",
      "            tar.addfile(info)",
      "        else:",
      "            data = b'#!/bin/sh\\necho x\\n'",
      "            info.size = len(data)",
      "            info.mode = mode",
      "            tar.addfile(info, io.BytesIO(data))",
    ].join("\n"),
    spec,
  ]);
  const sum = createHash("sha256").update(readFileSync(file)).digest("hex");
  writeFileSync(`${file}.sha256`, `${sum}  ${archiveName}\n`);
  return dir;
}

test("an archive without orbynd installs nothing and keeps the earlier install", { skip: unixOnly }, async () => {
  const first = await install();
  assert.equal(first.status, 0, first.stderr);
  const marker = join(first.home, "share", "cli", "kept");
  writeFileSync(marker, "");
  const real = serveDir;
  serveDir = serveArchive([["./orbyn", 0o755]]);
  try {
    const second = await runIn(first.home, first.env);
    assert.notEqual(second.status, 0);
    assert.match(second.stderr, /does not hold orbyn and orbynd/);
    assert.ok(existsSync(marker), "the earlier install was replaced by an incomplete archive");
  } finally {
    serveDir = real;
  }
});

test("an archive with a symlinked ui/index.html installs nothing and keeps the earlier install", { skip: unixOnly }, async () => {
  const first = await install();
  assert.equal(first.status, 0, first.stderr);
  const real = serveDir;
  serveDir = serveArchive([["./orbyn", 0o755], ["./orbynd", 0o755], ["./ui/target.html", 0o644], ["./ui/index.html", 0o777, "target.html"]]);
  try {
    const second = await runIn(first.home, first.env);
    assert.notEqual(second.status, 0);
    assert.match(second.stderr, /index\.html/);
    assert.equal(readFileSync(join(first.env.ORBYN_HOME, "cli", "ui", "index.html"), "utf8"), "<!doctype html>");
    assert.equal(await launch(first.home, "--version"), "orbyn --version");
  } finally { serveDir = real; }
});

test("an archive that names paths outside its folder writes nothing outside it", { skip: unixOnly }, async () => {
  const first = await install();
  const scratch = mkdtempSync(join(root, "tmp-"));
  const inner = join(scratch, "inner");
  mkdirSync(inner);
  const absolute = join(first.home, "absolute-marker");
  const real = serveDir;
  serveDir = serveArchive([
    ["./orbyn", 0o755],
    ["./orbynd", 0o755],
    ["./ui/extra.html", 0o644],
    ["../../escaped-marker", 0o644],
    [absolute, 0o644],
  ]);
  try {
    // The installer works in a folder made under TMPDIR, so `../..` from its extraction folder is TMPDIR itself.
    await runIn(first.home, { ...first.env, TMPDIR: inner });
    assert.ok(!existsSync(join(inner, "escaped-marker")), "an entry climbed out of the extraction folder");
    assert.ok(!existsSync(join(scratch, "escaped-marker")), "an entry climbed out of TMPDIR");
    assert.ok(!existsSync(absolute), "an absolute entry was written where it named");
  } finally {
    serveDir = real;
  }
});

// A version names one release folder: digits first after an optional lowercase `v`, then
// only letters, digits, dots, plus and hyphen. Shells, URLs and PowerShell paths treat the
// other characters specially, so each must be refused before the download starts.
const refusedVersions = [
  "1/../x",
  "1.2.3/../../latest",
  "1 2",
  "v1.2.3?x=y",
  "..",
  "-1",
  "1.2.3#frag",
  "$(id)",
  "1.2.3;id",
  "1.2.3|id",
  "1.2.3&&id",
  "1.2.3`id`",
  "1.2.3\n",
  "1.2.3\t",
  "https://example.invalid/v1.2.3",
  "refs/tags/v1.2.3",
  "latest",
  // PowerShell -match is case-insensitive, and TrimStart('v') would leave a capital V in the
  // folder name; the shell installer has always refused it.
  "V1.2.3",
];

test("the shell installer refuses a version that is not a plain version string before any download", { skip: windows && "Windows runs install.ps1; the case below covers it" }, async () => {
  for (const version of refusedVersions) {
    requests.length = 0;
    const result = await install({ ORBYN_VERSION: version });
    assert.notEqual(result.status, 0, `${JSON.stringify(version)} was accepted`);
    assert.match(result.stderr, /ORBYN_VERSION/, JSON.stringify(version));
    assert.deepEqual(requests, [], `${JSON.stringify(version)} reached the server`);
  }
});

// install.ps1 runs only on Windows, so this behavioural case runs in Windows CI; the static
// case below is the check the Linux build box can make. The Linux box runs the shell case.
test("the PowerShell installer refuses the same versions before any download", { skip: !windows && "install.ps1 runs on Windows only" }, async () => {
  for (const version of refusedVersions) {
    requests.length = 0;
    const result = await install({ ORBYN_VERSION: version });
    assert.notEqual(result.status, 0, `${JSON.stringify(version)} was accepted`);
    assert.match(result.stderr, /ORBYN_VERSION/, JSON.stringify(version));
    assert.deepEqual(requests, [], `${JSON.stringify(version)} reached the server`);
  }
});

test("both installers check the version before the download and use one case-sensitive shape", () => {
  const shell = readFileSync(join(scripts, "install.sh"), "utf8");
  const powershell = readFileSync(join(scripts, "install.ps1"), "utf8");
  for (const [name, text, download] of [
    ["install.sh", shell, "curl -fsSL --proto"],
    ["install.ps1", powershell, "Invoke-WebRequest -UseBasicParsing"],
  ]) {
    const check = text.indexOf("ORBYN_VERSION must look like");
    const firstDownload = text.indexOf(download);
    assert.ok(check > 0, `${name} refuses a version with a message naming ORBYN_VERSION`);
    assert.ok(firstDownload > 0, `${name} downloads its archive`);
    assert.ok(check < firstDownload, `${name} checks ORBYN_VERSION before the download`);
  }
  // The shell's `case` guards are case-sensitive and reject every character outside the
  // version set. -notmatch would accept a leading capital V (TrimStart('v') keeps it, so the
  // folder would be vV1.2.3), and `$` would accept a trailing newline. No Windows machine is
  // on the build box, so this pins the two differences the Windows case cannot show here.
  const guard = powershell.split("\n").find((line) => line.includes("if ($version -"));
  assert.ok(guard, "install.ps1 has a version guard");
  assert.ok(guard.includes("-cnotmatch"), "the PowerShell version check is case-sensitive");
  assert.ok(guard.includes("\\z')"), "the PowerShell version check is end-anchored without the newline exception");
});
