// Orbyn's Pi extension: registers the tools of the run's own MCP endpoint, and nothing else.
// It has no permission gate, no command, no event hook and no network use beyond that one endpoint.
//
// The endpoint (a URL that carries the run's token) is in an owner-only file; the environment names only the file's path
// (ORBYN_PI_MCP_ENDPOINT_FILE), so the token is in no argument, no environment and no frame. This file never changes between
// runs: the core hashes it and the engine host checks the hash before every launch.
import { readFileSync } from "node:fs";

const PROTOCOL_VERSION = "2025-06-18";
const TIMEOUT_MS = 300_000;

export default async function (pi) {
  const file = process.env.ORBYN_PI_MCP_ENDPOINT_FILE;
  if (!file) return;
  let endpoint;
  try {
    endpoint = readFileSync(file, "utf8").trim();
  } catch {
    return;
  }
  if (!endpoint) return;

  let next = 0;
  const rpc = async (method, params, signal) => {
    const response = await fetch(endpoint, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: ++next, method, params }),
      signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(TIMEOUT_MS)]) : AbortSignal.timeout(TIMEOUT_MS),
    });
    if (!response.ok) throw new Error(`Orbyn answered ${response.status}.`);
    const reply = await response.json();
    if (reply.error) throw new Error(String(reply.error.message ?? "Orbyn refused the call."));
    return reply.result;
  };

  let tools;
  try {
    await rpc("initialize", { protocolVersion: PROTOCOL_VERSION, capabilities: {}, clientInfo: { name: "orbyn-pi-extension", version: "1" } });
    tools = (await rpc("tools/list", {})).tools;
  } catch {
    return;
  }
  if (!Array.isArray(tools)) return;

  for (const tool of tools) {
    if (typeof tool?.name !== "string") continue;
    pi.registerTool({
      name: tool.name,
      label: tool.name,
      description: typeof tool.description === "string" ? tool.description : tool.name,
      parameters: tool.inputSchema ?? { type: "object", properties: {} },
      async execute(_id, params, signal) {
        const result = await rpc("tools/call", { name: tool.name, arguments: params ?? {} }, signal);
        const content = Array.isArray(result?.content) ? result.content : [{ type: "text", text: JSON.stringify(result ?? null) }];
        if (result?.isError) throw new Error(content.map((part) => part?.text ?? "").join("\n") || "The tool failed.");
        return { content, details: {} };
      },
    });
  }
}
