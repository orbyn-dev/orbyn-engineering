import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { buildCleanEnv, findMaintainerLeaks, parseArgs, runCleanInstallSmoke, validateSmokeResponses } from "./smoke-clean-install.mjs";

test("parseArgs, findMaintainerLeaks, and buildCleanEnv enforce isolation", () => {
  const p = parseArgs(["--bin", "/tmp/orbynd", "--bundle", "/tmp/bundle", "--ready-ms", "5000"]);
  assert.ok(p.bin.endsWith("orbynd") && p.bundle.endsWith("bundle") && p.readyMs === 5000);
  assert.throws(() => parseArgs(["--bin", "/tmp/orbynd"]), /Usage:/);
  assert.throws(() => parseArgs(["--unknown", "1"]), /Unknown or incomplete/);
  assert.deepEqual(findMaintainerLeaks(undefined), []);
  assert.deepEqual(findMaintainerLeaks({ path: "/tmp/orbyn/workspace", skills: [] }), []);
  assert.deepEqual(findMaintainerLeaks({ a: "/Users/alice", b: "orbyn-references/x", c: "output/y", d: "orbyn-engineering-wt/z" }), ["/Users/", "orbyn-references", "output/", "orbyn-engineering-wt"]);
  const env = buildCleanEnv({ homeDir: "/tmp/h", dataDir: "/tmp/d", tempDir: "/tmp/t", platform: "linux" });
  assert.deepEqual([env.HOME, env.ORBYN_DATA_DIR, env.ORBYN_OFFLINE, env.PATH, env.TEMP, env.TMP], ["/tmp/h", "/tmp/d", "1", "/usr/bin:/bin", "/tmp/t", "/tmp/t"]);
  const win = buildCleanEnv({ homeDir: "C:\\h", dataDir: "C:\\d", tempDir: "C:\\t", platform: "win32", env: { Path: "C:\\Windows\\System32", SYSTEMROOT: "C:\\Windows" } });
  assert.deepEqual([win.PATH, win.SystemRoot, win.TEMP, win.TMP], ["C:\\Windows\\System32", "C:\\Windows", "C:\\t", "C:\\t"]);
});

test("validateSmokeResponses enforces revision match, non-empty skills, and zero leaks", () => {
  const rev = "1234567890abcdef1234567890abcdef12345678";
  const base = { expectedRevision: rev, info: { version: "0.1.0" }, workspace: { configured: true, library: { snapshot: true, revision: rev, path: "/tmp/w" } }, skills: { digest: rev, skills: [{ name: "how" }] } };
  assert.deepEqual(validateSmokeResponses(base), { revision: rev, skillsCount: 1, snapshot: true, version: "0.1.0", leaksFound: 0 });
  assert.throws(() => validateSmokeResponses({ ...base, skills: { digest: rev, skills: [] } }), /at least one/);
  assert.throws(() => validateSmokeResponses({ ...base, workspace: { configured: true, library: { snapshot: true, revision: "bad" } } }), /revision mismatch/);
  assert.throws(() => validateSmokeResponses({ ...base, info: { path: "/Users/maintainer/repo" } }), /leaked maintainer paths/);
});

test("runCleanInstallSmoke probes a disposable daemon and verifies isolated env", async () => {
  const root = mkdtempSync(join(tmpdir(), "orbyn-clean-smoke-test-"));
  const [bundle, script, seenFile, rev] = [join(root, "bundle"), join(root, "mock-orbynd.cjs"), join(root, "seen.json"), "abcdef1234567890abcdef1234567890abcdef12"];
  mkdirSync(bundle);
  writeFileSync(join(bundle, "library.tar"), "synthetic");
  writeFileSync(join(bundle, "REVISION"), `${rev}\n`);
  writeFileSync(script, `const fs=require("node:fs"),http=require("node:http"),tok="tok-clean";
    fs.writeFileSync(${JSON.stringify(seenFile)},JSON.stringify({offline:process.env.ORBYN_OFFLINE,path:process.env.PATH,temp:process.env.TEMP,tmp:process.env.TMP}));
    const srv=http.createServer((q,r)=>{if(q.headers.authorization!=="Bearer "+tok){r.writeHead(401);return r.end();}r.writeHead(200,{"content-type":"application/json"});if(q.url==="/api/info")return r.end(JSON.stringify({version:"1.0.0"}));if(q.url==="/api/workspace")return r.end(JSON.stringify({configured:true,library:{snapshot:true,revision:${JSON.stringify(rev)}}}));if(q.url==="/api/skills")return r.end(JSON.stringify({digest:${JSON.stringify(rev)},skills:[{name:"how"},{name:"why"}]}));r.writeHead(404);r.end();});
    srv.listen(0,"127.0.0.1",()=>console.log(JSON.stringify({url:"http://127.0.0.1:"+srv.address().port,token:tok})));
    process.stdin.resume();process.stdin.on("end",()=>srv.close(()=>process.exit(0)));`);
  try {
    assert.deepEqual(await runCleanInstallSmoke({ bin: process.execPath, bundle, readyMs: 10_000, extraArgs: [script] }), { revision: rev, skillsCount: 2, snapshot: true, version: "1.0.0", leaksFound: 0 });
    const seen = JSON.parse(readFileSync(seenFile, "utf8"));
    assert.equal(seen.offline, "1");
    assert.equal(seen.path, process.platform === "win32" ? (process.env.PATH ?? "") : "/usr/bin:/bin");
    assert.ok(seen.temp && seen.temp === seen.tmp);
  } finally { rmSync(root, { recursive: true, force: true }); }
});
