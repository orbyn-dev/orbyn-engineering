import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import {
  acpCanonicalPathForContainment,
  acpChangedPathsOfToolCall,
  acpCheckablePath,
  acpClientExecuteDisposition,
  acpPathIsWithinRoot,
  acpPermissionDisposition,
  makeAcpClientPolicyGrants,
} from "../../src/families/acpRegistry/clientPolicy.mjs";
import {
  createClientTerminals,
  MAX_LIVE_TERMINALS,
  MAX_RETAINED_TERMINALS,
} from "../../src/families/acpRegistry/clientTerminals.mjs";

function makeTempWorkspace() {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), "orbyn-acp-policy-"));
  const workspace = path.join(base, "ws");
  const outside = path.join(base, "outside");
  fs.mkdirSync(workspace, { recursive: true });
  fs.mkdirSync(outside, { recursive: true });
  fs.writeFileSync(path.join(outside, "secret.txt"), "top-secret", "utf8");
  fs.writeFileSync(path.join(workspace, "hello.txt"), "line1\nline2\nline3\nline4", "utf8");
  fs.symlinkSync(outside, path.join(workspace, "escape-link"));
  fs.symlinkSync(path.join(outside, "missing-target"), path.join(workspace, "broken-link"));
  return { base, workspace, outside, cleanup: () => fs.rmSync(base, { recursive: true, force: true }) };
}

test("clientPolicy: symlink escape and broken symlink fail closed", () => {
  const { workspace, outside, cleanup } = makeTempWorkspace();
  try {
    const canonicalWs = acpCanonicalPathForContainment(workspace);
    assert.ok(canonicalWs);

    // Direct child & new nested file inside workspace are contained.
    const nestedNew = acpCanonicalPathForContainment(path.join(workspace, "sub", "new.txt"));
    assert.ok(nestedNew && acpPathIsWithinRoot(nestedNew, canonicalWs));

    // Symlink pointing outside workspace resolves outside root -> NOT within root!
    const escaped = acpCanonicalPathForContainment(path.join(workspace, "escape-link", "secret.txt"));
    assert.ok(escaped);
    assert.equal(acpPathIsWithinRoot(escaped, canonicalWs), false);

    // Broken symlink inside workspace fails closed -> undefined.
    assert.equal(acpCanonicalPathForContainment(path.join(workspace, "broken-link")), undefined);
    assert.equal(acpCanonicalPathForContainment(path.join(workspace, "broken-link", "child")), undefined);

    // acpCheckablePath rejects ~, NUL, URL schemes, and backslashes on POSIX.
    assert.equal(acpCheckablePath("~/secret"), undefined);
    assert.equal(acpCheckablePath("foo\0bar"), undefined);
    assert.equal(acpCheckablePath("file:///etc/passwd"), undefined);
    if (path.sep === "/") assert.equal(acpCheckablePath("a\\b"), undefined);
    assert.equal(acpCheckablePath("src/index.mjs"), "src/index.mjs");

    // Permission disposition denies symlink escape in workspaceWrite mode.
    const policy = { runtimeMode: "auto-accept-edits", cwd: workspace, sandboxPolicy: { type: "workspaceWrite" } };
    assert.equal(
      acpPermissionDisposition(policy, {
        toolCall: { kind: "edit", locations: [{ path: "escape-link/secret.txt" }] },
      }),
      "deny",
    );
    assert.equal(
      acpPermissionDisposition(policy, {
        toolCall: { kind: "edit", locations: [{ path: "hello.txt" }] },
      }),
      "allow",
    );
    assert.equal(
      acpPermissionDisposition(
        { runtimeMode: "auto-accept-edits", cwd: workspace, sandboxPolicy: { type: "workspaceWrite", writableRoots: [outside] } },
        { toolCall: { kind: "edit", locations: [{ path: "escape-link/secret.txt" }] } },
      ),
      "allow",
    );
  } finally {
    cleanup();
  }
});

test("clientPolicy: changed paths extraction, execute disposition, and grants", () => {
  assert.deepEqual(
    acpChangedPathsOfToolCall({
      locations: [{ path: "a.txt" }],
      content: [
        { type: "content", content: { type: "text", text: "ok" } },
        {
          type: "diff",
          changes: [
            { operation: "move", oldPath: "old.txt", path: "new.txt" },
            { operation: "modify", path: "b.txt" },
          ],
        },
      ],
      rawInput: { file_path: "c.txt" },
    }),
    ["a.txt", "old.txt", "new.txt", "b.txt", "c.txt"],
  );
  assert.equal(
    acpChangedPathsOfToolCall({
      content: [{ type: "diff", changes: [{ operation: "unknown_op", path: "x.txt" }] }],
    }),
    "unknown",
  );

  assert.equal(acpClientExecuteDisposition({ runtimeMode: "approval-required", cwd: "/tmp" }), "ask");
  assert.equal(
    acpClientExecuteDisposition({ runtimeMode: "full-access", cwd: "/tmp", sandboxPolicy: { type: "readOnly" } }),
    "deny",
  );
  assert.equal(
    acpClientExecuteDisposition({ runtimeMode: "full-access", cwd: "/tmp", sandboxPolicy: { type: "dangerFullAccess" } }),
    "allow",
  );

  const grants = makeAcpClientPolicyGrants();
  assert.equal(grants.allowsExecute("turn-1"), false);
  grants.recordApproval({ toolKind: "edit", scope: "session", turnKey: "turn-1" });
  assert.equal(grants.allowsExecute("turn-1"), false);
  grants.recordApproval({ toolKind: "execute", scope: "turn", turnKey: "turn-1" });
  assert.equal(grants.allowsExecute("turn-1"), true);
  assert.equal(grants.allowsExecute("turn-2"), false);
  grants.recordApproval({ toolKind: "execute", scope: "session", turnKey: "turn-2" });
  assert.equal(grants.allowsExecute("turn-99"), true);
});

test("clientTerminals: policy gate, UTF-8 boundary truncation, lifecycle, and fs containment", async () => {
  const { workspace, cleanup } = makeTempWorkspace();
  const grants = makeAcpClientPolicyGrants();
  let currentTurn = "turn-1";
  const policy = { runtimeMode: "approval-required", cwd: workspace };
  const terminals = createClientTerminals({
    cwd: workspace,
    policy,
    grants,
    getTurnKey: () => currentTurn,
  });

  try {
    // Denied before execute grant.
    await assert.rejects(
      () => terminals.create({ sessionId: "s1", command: process.execPath, args: ["-e", "console.log('hi')"] }),
      /not permitted/,
    );

    // Allowed after turn execute grant.
    grants.recordApproval({ toolKind: "execute", scope: "turn", turnKey: "turn-1" });
    const { terminalId } = await terminals.create({
      sessionId: "s1",
      command: process.execPath,
      args: ["-e", "process.stdout.write('😀😀😀😀')"], // 16 UTF-8 bytes
      outputByteLimit: 10, // cuts mid-codepoint -> must advance to UTF-8 boundary!
    });
    const exit = await terminals.waitForExit({ sessionId: "s1", terminalId });
    assert.equal(exit.exitCode, 0);

    const out = await terminals.output({ sessionId: "s1", terminalId });
    assert.equal(out.truncated, true);
    assert.equal(out.output.includes("\uFFFD"), false);
    assert.equal(out.output, "😀😀");
    assert.equal(out.exitStatus.exitCode, 0);

    await terminals.release({ sessionId: "s1", terminalId });
    // Released terminal rejects terminal/output, but snapshot survives for embedded content.
    await assert.rejects(() => terminals.output({ sessionId: "s1", terminalId }), /unknown terminal ID/);
    const snap = terminals.readOutputSnapshot("s1", terminalId);
    assert.equal(snap?.output, "😀😀");

    // fs/read_text_file with line & limit works inside workspace.
    const readRes = await terminals.readTextFile({ path: "hello.txt", line: 2, limit: 2 });
    assert.equal(readRes.content, "line2\nline3");

    // fs/read_text_file blocks symlink escape!
    await assert.rejects(() => terminals.readTextFile({ path: "escape-link/secret.txt" }), /escapes workspace containment/);

    // fs/write_text_file blocks symlink escape and respects policy.
    const writableTerminals = createClientTerminals({
      cwd: workspace,
      policy: { runtimeMode: "auto-accept-edits", cwd: workspace, sandboxPolicy: { type: "workspaceWrite" } },
    });
    await writableTerminals.writeTextFile({ path: "sub/out.txt", content: "written!" });
    assert.equal(fs.readFileSync(path.join(workspace, "sub/out.txt"), "utf8"), "written!");
    await assert.rejects(
      () => writableTerminals.writeTextFile({ path: "escape-link/pwn.txt", content: "no" }),
      /escapes workspace containment/,
    );
    await writableTerminals.dispose();
  } finally {
    await terminals.dispose();
    cleanup();
  }
});

test("clientTerminals: enforces MAX_LIVE_TERMINALS and prunes released snapshots past MAX_RETAINED_TERMINALS", async () => {
  const { workspace, cleanup } = makeTempWorkspace();
  const terminals = createClientTerminals({ cwd: workspace });
  try {
    const liveIds = [];
    for (let i = 0; i < MAX_LIVE_TERMINALS; i += 1) {
      const { terminalId } = await terminals.create({
        sessionId: "s1",
        command: process.execPath,
        args: ["-e", "setInterval(() => {}, 10000)"],
      });
      liveIds.push(terminalId);
    }
    await assert.rejects(
      () => terminals.create({ sessionId: "s1", command: process.execPath, args: ["-e", ""] }),
      /concurrent terminals/,
    );
    for (const id of liveIds) {
      await terminals.kill({ sessionId: "s1", terminalId: id });
      await terminals.release({ sessionId: "s1", terminalId: id });
    }
    // Create and release more terminals to exceed MAX_RETAINED_TERMINALS = 32.
    const allIds = [...liveIds];
    for (let i = liveIds.length; i < MAX_RETAINED_TERMINALS + 3; i += 1) {
      const { terminalId } = await terminals.create({
        sessionId: "s1",
        command: process.execPath,
        args: ["-e", "process.stdout.write('ok')"],
      });
      await terminals.waitForExit({ sessionId: "s1", terminalId });
      await terminals.release({ sessionId: "s1", terminalId });
      allIds.push(terminalId);
    }
    assert.equal(terminals.readOutputSnapshot("s1", allIds[0]), undefined);
    assert.equal(terminals.readOutputSnapshot("s1", allIds.at(-1))?.output, "ok");
  } finally {
    await terminals.dispose();
    cleanup();
  }
});
