import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { classify, findScanner, scannerArgs } from "./installer-scan.mjs";

const script = fileURLToPath(new URL("./installer-scan.mjs", import.meta.url));

function fixture() {
  const directory = mkdtempSync(join(tmpdir(), "installer-scan-"));
  return {
    directory,
    out: join(directory, "out"),
    installer(name = "orbyn setup.dmg", contents = "installer bytes") {
      const file = join(directory, name);
      writeFileSync(file, contents);
      return file;
    },
    cleanup() {
      rmSync(directory, { recursive: true, force: true });
    },
  };
}

function withoutPath(env) {
  for (const key of Object.keys(env)) if (/^path$/i.test(key)) delete env[key];
  return env;
}

function run(args, options = {}) {
  return spawnSync(process.execPath, [script, ...args], { encoding: "utf8", ...options });
}

test("findScanner prefers the named scanner, then syft on PATH, then nothing", () => {
  const which = (program) => (program === "syft" ? "/usr/local/bin/syft" : null);
  assert.equal(findScanner({}, which), "/usr/local/bin/syft");
  assert.equal(findScanner({ ORBYN_SBOM_SCANNER: "chosen-scanner" }, () => null), "chosen-scanner");
  assert.equal(findScanner({ ORBYN_SBOM_SCANNER: "" }, which), "/usr/local/bin/syft");
  assert.equal(findScanner({}, () => null), null);
});

test("scannerArgs is syft's argv array, for syft and anything else chosen", () => {
  const expected = ["scan", "file:/tmp/orbyn.dmg", "-o", "cyclonedx-json"];
  assert.deepEqual(scannerArgs("syft", "/tmp/orbyn.dmg"), expected);
  assert.deepEqual(scannerArgs("another-scanner", "/tmp/orbyn.dmg"), expected);
});

test("classify skips without a scanner and never calls an empty scan clean", () => {
  assert.deepEqual(classify({ scanner: null, result: null }), {
    status: "skipped",
    reason:
      "No scanner is installed (set ORBYN_SBOM_SCANNER or install syft); this installer's contents were not scanned.",
    components: 0,
  });

  const failed = classify({ scanner: "syft", result: { status: 1, stdout: "", stderr: "/secret/stderr" } });
  assert.deepEqual(failed, {
    status: "incomplete",
    reason: "The scanner failed; this installer's contents were not scanned.",
    components: 0,
  });
  const didNotRun = classify({ scanner: "syft", result: { error: new Error("ENOENT /secret/path") } });
  assert.equal(didNotRun.status, "incomplete");
  assert.doesNotMatch(didNotRun.reason, /secret|ENOENT/);

  for (const stdout of ["", "not json", "null", '{"components":[]}', '{"bomFormat":"CycloneDX"}']) {
    assert.deepEqual(classify({ scanner: "syft", result: { status: 0, stdout } }), {
      status: "incomplete",
      reason: "The scan listed nothing.",
      components: 0,
    });
  }

  const scanned = classify({
    scanner: "syft",
    result: { status: 0, stdout: JSON.stringify({ components: [{ name: "a" }, { name: "b" }] }) },
  });
  assert.deepEqual(scanned, { status: "scanned", reason: "The scan listed 2 components.", components: 2 });
});

test("no installers and a missing installer exit 1", () => {
  const f = fixture();
  try {
    const empty = run([f.out]);
    assert.equal(empty.status, 1);
    assert.match(empty.stderr, /Usage/);

    const missing = run([f.out, join(f.directory, "absent.dmg")]);
    assert.equal(missing.status, 1);
    assert.match(missing.stderr, /Missing installer: absent\.dmg/);
    assert.equal(existsSync(join(f.out, "installer-scan.json")), false);
  } finally {
    f.cleanup();
  }
});

test("without a scanner the report is skipped and the summary says INCOMPLETE", () => {
  const f = fixture();
  try {
    const contents = "installer bytes";
    const installer = f.installer("orbyn setup.dmg", contents);
    const emptyPath = join(f.directory, "empty-path");
    mkdirSync(emptyPath);
    const env = withoutPath({ ...process.env, ORBYN_SBOM_SCANNER: "" });
    env.PATH = emptyPath;

    const result = run([f.out, installer], { env });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim().split("\n").length, 1);
    assert.match(result.stdout, /INCOMPLETE/);

    const report = JSON.parse(readFileSync(join(f.out, "installer-scan.json"), "utf8"));
    assert.deepEqual(report, [
      {
        file: "orbyn setup.dmg",
        sha256: createHash("sha256").update(contents).digest("hex"),
        status: "skipped",
        reason:
          "No scanner is installed (set ORBYN_SBOM_SCANNER or install syft); this installer's contents were not scanned.",
        components: 0,
      },
    ]);
    assert.equal(existsSync(join(f.out, "orbyn setup.dmg.cdx.json")), false);
  } finally {
    f.cleanup();
  }
});

test("a scanner's components become scanned evidence, with the BOM kept beside the report", () => {
  const f = fixture();
  try {
    const installer = f.installer();
    writeFileSync(
      join(f.directory, "scan"),
      'process.stdout.write(JSON.stringify({ bomFormat: "CycloneDX", components: [{ name: "a" }, { name: "b" }] }));',
    );
    const result = run([f.out, installer], {
      cwd: f.directory,
      env: { ...process.env, ORBYN_SBOM_SCANNER: process.execPath },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim().split("\n").length, 1);
    assert.doesNotMatch(result.stdout, /INCOMPLETE/);

    const reportText = readFileSync(join(f.out, "installer-scan.json"), "utf8");
    assert.doesNotMatch(reportText, /CycloneDX|"name": "a"/);
    assert.deepEqual(JSON.parse(reportText), [
      {
        file: basename(installer),
        sha256: createHash("sha256").update("installer bytes").digest("hex"),
        status: "scanned",
        reason: "The scan listed 2 components.",
        components: 2,
      },
    ]);
    assert.equal(
      JSON.parse(readFileSync(join(f.out, `${basename(installer)}.cdx.json`), "utf8")).components.length,
      2,
    );
  } finally {
    f.cleanup();
  }
});

test("a failed scanner is incomplete, hides its stderr, and the command still exits 0", () => {
  const f = fixture();
  try {
    const installer = f.installer("orbyn setup.exe");
    writeFileSync(join(f.directory, "scan"), 'process.stderr.write("scanner secret /private/path\\n"); process.exit(7);');
    const result = run([f.out, installer], {
      cwd: f.directory,
      env: { ...process.env, ORBYN_SBOM_SCANNER: process.execPath },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout, /INCOMPLETE/);
    assert.doesNotMatch(result.stdout, /secret|private\/path/);
    assert.doesNotMatch(result.stderr, /secret|private\/path/);

    const report = JSON.parse(readFileSync(join(f.out, "installer-scan.json"), "utf8"));
    assert.equal(report[0].status, "incomplete");
    assert.equal(report[0].reason, "The scanner failed; this installer's contents were not scanned.");
    assert.equal(report[0].components, 0);
    assert.equal(existsSync(join(f.out, "orbyn setup.exe.cdx.json")), false);
  } finally {
    f.cleanup();
  }
});
