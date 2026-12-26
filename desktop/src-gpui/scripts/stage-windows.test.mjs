import assert from "node:assert/strict";
import {
  existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { stageWindows } from "./stage-windows.mjs";

function write(path, content) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, content);
}

// Synthetic headers only. Fixtures never execute a binary.
function header(arch = 0x8664) {
  const bytes = Buffer.alloc(70);
  bytes.write("MZ");
  bytes.writeUInt32LE(64, 60);
  bytes.write("PE", 64);
  bytes.writeUInt16LE(arch, 68);
  return bytes;
}

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "gpui stage "));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const options = {
    rscode: join(root, "RSCode-win32-x64"),
    orbynd: join(root, "orbynd.exe"),
    ui: join(root, "dist"),
    library: join(root, "library"),
    vscodeNotices: join(root, "ThirdPartyNotices.txt"),
    ghosttyNotices: join(root, "NOTICES.txt"),
    output: join(root, "Orbyn IDE"),
  };
  const app = join(options.rscode, "resources", "app");
  write(join(app, "product.json"), JSON.stringify({
    commit: "967a4884cf59e0a18d7802316b37229eee20ddc1", applicationName: "rscode", version: "1.150.0",
  }));
  write(join(app, "package.json"), JSON.stringify({ version: "1.150.0" }));
  write(join(app, "LICENSE.txt"), "RSCode license");
  write(join(app, "NOTICE.txt"), "RSCode notice");
  write(join(app, "ThirdPartyNotices.txt"), "VS Code\nOther dependencies\nGhostty");
  write(join(app, "out-exthost", "bootstrap-exthost.js"), "host");
  write(join(options.rscode, "rscode.exe"), header());
  write(join(options.rscode, "bun.exe"), header());
  write(options.orbynd, header());
  write(options.vscodeNotices, "VS Code");
  write(options.ghosttyNotices, "Ghostty");
  write(join(options.ui, "index.html"), "ui");
  for (const file of ["library.tar", "LICENSE", "REVISION"]) write(join(options.library, file), file);
  return options;
}

test("stages an isolated package, keeping combined and separate notices", t => {
  const options = fixture(t);
  write(join(options.rscode, "unrelated"), "excluded");
  stageWindows(options);
  const output = options.output;
  assert.deepEqual(readdirSync(output).sort(), ["bun.exe", "resources", "rscode.exe"]);
  const read = name => readFileSync(join(output, "resources", name), "utf8");
  assert.equal(read("app/ThirdPartyNotices.txt"), "VS Code\nOther dependencies\nGhostty");
  assert.equal(read("app/LICENSE.txt"), "RSCode license");
  assert.equal(read("app/NOTICE.txt"), "RSCode notice");
  assert.equal(read("ThirdPartyNotices.txt"), "VS Code");
  assert.equal(read("ghostty_vt/NOTICES.txt"), "Ghostty");
  assert.match(read("NOTICE.txt"), /Orbyn/);
  assert.equal(read("ui/index.html"), "ui");
  assert.equal(read("library/REVISION"), "REVISION");
  assert.equal(read("app/out-exthost/bootstrap-exthost.js"), "host");
  assert.equal(read("bin/orbynd.exe").slice(0, 2), "MZ");
  for (const theme of ["light", "dark", "dim"]) JSON.parse(read("orbyn-themes/orbyn-" + theme + ".json"));
  assert.throws(() => stageWindows(options), /already exists/);
  assert.equal(read("ui/index.html"), "ui");
});

for (const [name, change, error] of [
  ["wrong product", o => write(join(o.rscode, "resources/app/product.json"), "{}"), /Expected orbyn-dev/],
  ["overridden VS Code version", o => write(join(o.rscode, "resources/app/package.json"),
    JSON.stringify({ version: "1.149.0" })), /Expected orbyn-dev/],
  ["missing RSCode license", o => rmSync(join(o.rscode, "resources/app/LICENSE.txt")), /ENOENT/],
  ["missing RSCode notice", o => rmSync(join(o.rscode, "resources/app/NOTICE.txt")), /ENOENT/],
  ["empty RSCode license", o => write(join(o.rscode, "resources/app/LICENSE.txt"), ""), /non-empty/],
  ["blank RSCode notice", o => write(join(o.rscode, "resources/app/NOTICE.txt"), " "), /Blank NOTICE/],
  ["missing notice", o => write(o.ghosttyNotices, "different"), /Missing packaged notice/],
  ["blank notice", o => write(o.vscodeNotices, " "), /Missing packaged notice/],
  ["mixed architectures", o => write(o.orbynd, header(0xaa64)), /Mixed Windows/],
  ["invalid PE", o => write(o.orbynd, "bad"), /PE header/],
  ["empty UI entry", o => write(join(o.ui, "index.html"), ""), /non-empty/],
  ["partial library", o => write(join(o.library, "LICENSE"), ""), /non-empty/],
  ["recursive output", o => { o.output = join(o.ui, "stage"); }, /outside input/],
  ["linked folder", o => symlinkSync(o.library, join(o.ui, "link"), "junction"), /Unsupported link/],
]) {
  test("rejects " + name + " without leaving a partial stage", t => {
    const options = fixture(t);
    change(options);
    assert.throws(() => stageWindows(options), error);
    assert.equal(existsSync(options.output), false);
    assert.equal(readdirSync(dirname(options.output)).some(n => n.startsWith(".orbyn-stage-")), false);
  });
}
