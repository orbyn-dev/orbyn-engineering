import assert from "node:assert/strict";
import http from "node:http";
import { test } from "node:test";
import { boot, open, scripted } from "../acp/replayAcp.mjs";
import { handshake, settle } from "../support/harness.mjs";

test("acpRegistry dispatch: initialize advertises url elicitation, fs/terminal, and Copilot/Devin _meta", async () => {
  const initParams = [];
  const fake = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        initParams.push(frame.params);
        api.respond(frame.id, { protocolVersion: 2, info: { name: "copilot", version: "1.0" }, capabilities: {} });
      } else if (frame.method === "session/new") {
        api.respond(frame.id, { sessionId: "s-cop" });
      }
    },
  });
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  const opened = await open(h, {
    options: {
      agent: { id: "copilot", command: "copilot" },
      urlElicitation: true,
      clientCapabilities: { terminal: true, fs: true },
    },
  });
  assert.equal(opened.ok, true);
  assert.deepEqual(initParams[0].capabilities.elicitation, { form: {}, url: {} });
  assert.equal(initParams[0].capabilities.terminal, true);
  assert.deepEqual(initParams[0].capabilities.fs, { readTextFile: true, writeTextFile: true });
  assert.ok(Array.isArray(initParams[0].capabilities._meta["github.com/copilot"].events));
  await h.close();
});

test("acpRegistry dispatch: URL elicitation request/response and completion notification", async () => {
  const agentResponses = [];
  let promptId;
  const fake = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, { protocolVersion: 2, info: { name: "agent", version: "1" }, capabilities: {} });
      } else if (frame.method === "session/new") {
        api.respond(frame.id, { sessionId: "s-url" });
      } else if (frame.method === "session/prompt") {
        promptId = frame.id;
        api.request(99, "elicitation/create", {
          mode: "url",
          elicitationId: "el-1",
          url: "https://example.com/auth",
          message: "Authorize access",
          sessionId: "s-url",
          toolCallId: "tc-1",
        });
      } else if (frame.id === 99) {
        agentResponses.push(frame);
        api.notify("elicitation/complete", { elicitationId: "el-1", sessionId: "s-url" });
        api.respond(promptId, { stopReason: "end_turn" });
      }
    },
  });

  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  const opened = await open(h, { options: { urlElicitation: true } });
  assert.equal(opened.ok, true);

  h.send({ id: 10, type: "send", sessionId: "s", message: "auth please" });
  const urlFrame = await h.next((f) => f.type === "elicitationUrl");
  assert.equal(urlFrame.elicitationId, "el-1");
  assert.equal(urlFrame.url, "https://example.com/auth");
  assert.equal(urlFrame.message, "Authorize access");
  assert.equal(urlFrame.toolCallId, "tc-1");

  h.send({ id: 11, type: "respond", requestId: urlFrame.requestId, decision: { action: "accept" } });
  const completeFrame = await h.next((f) => f.type === "elicitationComplete");
  assert.equal(completeFrame.elicitationId, "el-1");

  const done = await h.next((f) => f.type === "runDone" && f.sendId === 10);
  assert.equal(done.ok, true);
  assert.deepEqual(agentResponses[0].result, { action: "accept" });
  await h.close();
});

test("acpRegistry dispatch: Copilot sessionEvent notifications and MCP-over-ACP requests + dispose", async () => {
  const mcpCalls = [];
  const agentReplies = new Map();
  let promptId;
  const fake = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, { protocolVersion: 2, info: { name: "copilot", version: "1" }, capabilities: {} });
      } else if (frame.method === "session/new") {
        api.respond(frame.id, { sessionId: "s-cop" });
      } else if (frame.method === "session/prompt") {
        promptId = frame.id;
        api.notify("github.com/copilot/sessionEvent", {
          sessionId: "s-cop",
          type: "subagent.completed",
          agentId: "a1",
          data: { toolCallId: "tc-sub" },
        });
        api.notify("github.com/copilot/sessionEvent", {
          sessionId: "s-cop",
          type: "session.compaction_complete",
          data: { success: true, outcome: "applied" },
        });
        api.notify("github.com/copilot/sessionEvent", {
          sessionId: "s-cop",
          type: "assistant.idle",
          data: {},
        });
        api.request(501, "mcp/connect", { serverId: "orbyn-mcp" });
      } else if (frame.id === 501) {
        agentReplies.set(501, frame);
        api.request(502, "mcp/message", {
          connectionId: frame.result.connectionId,
          method: "initialize",
          params: {},
        });
      } else if (frame.id === 502) {
        agentReplies.set(502, frame);
        api.respond(promptId, { stopReason: "end_turn" });
      }
    },
  });

  const server = http.createServer((req, res) => {
    mcpCalls.push(req.method);
    if (req.method === "DELETE") {
      res.writeHead(204);
      res.end();
      return;
    }
    let raw = "";
    req.on("data", (chunk) => {
      raw += chunk;
    });
    req.on("end", () => {
      const body = JSON.parse(raw);
      res.writeHead(200, { "content-type": "application/json", "mcp-session-id": "mcp-s1" });
      res.end(JSON.stringify({ jsonrpc: "2.0", id: body.id, result: { protocolVersion: "2025-03-26" } }));
    });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();

  const h = boot({ spawn: fake.spawn });
  try {
    await handshake(h);
    const opened = await open(h, {
      options: {
        agent: { id: "copilot", command: "copilot" },
        mcpBridgeServers: [{ serverId: "orbyn-mcp", endpoint: `http://127.0.0.1:${port}/mcp` }],
      },
    });
    assert.equal(opened.ok, true);

    h.send({ id: 20, type: "send", sessionId: "s", message: "run" });

    const subUpdate = await h.next((f) => f.type === "subagentUpdate");
    assert.equal(subUpdate.update.childSessionId, "copilot-task:tc-sub");
    assert.equal(subUpdate.update.status, "completed");

    const fg = await h.next((f) => f.type === "foregroundWork");
    assert.equal(fg.state, "idle");

    const done = await h.next((f) => f.type === "runDone" && f.sendId === 20);
    assert.equal(done.ok, true);
    assert.deepEqual(agentReplies.get(502)?.result, { protocolVersion: "2025-03-26" });

    const compactDelta = h.all.find((f) => f.type === "delta" && f.update?.sessionUpdate === "compaction_update");
    assert.equal(compactDelta?.update?.status, "completed");

    // Closing the session disposes the MCP bridge and sends HTTP DELETE.
    h.send({ id: 21, type: "closeSession", sessionId: "s" });
    await h.next((f) => f.id === 21);
    assert.deepEqual(mcpCalls, ["POST", "DELETE"]);
    await settle();
  } finally {
    await h.close();
    await new Promise((resolve) => server.close(resolve));
  }
});
