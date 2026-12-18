const fs = require("node:fs");
const readline = require("node:readline");
const [scenario, record, cwd] = process.argv.slice(2);
const log = value => fs.appendFileSync(record, JSON.stringify(value) + "\n");
log({ pid: process.pid, processCwd: process.cwd() });
const send = value => fs.writeSync(1, JSON.stringify({ jsonrpc: "2.0", ...value }) + "\n");
// An agent that cannot start at all: it is gone before it reads its first request.
if (scenario === "exit") process.exit(1);
const update = (kind, text, sessionId = "native") => send({ method: "session/update", params: { sessionId, update: { sessionUpdate: kind, content: { type: "text", text } } } });
const result = id => send({ id, result: {} });
let loading;
let replies = 0;
// OpenCode's ACP session: one generic effort list for every model, while the engine only accepts
// the variants a model actually has (others answer `effort not found`).
const opencodeMany = scenario === "opencode-many";
const opencodeModels = opencodeMany
  ? Array.from({ length: 30 }, (_, index) => `opencode/model-${index + 1}`)
  : ["opencode/big-pickle", "opencode/deepseek-v4.1-flash-free"];
let opencodeModel = opencodeMany ? "opencode/model-1" : "opencode/deepseek-v4.1-flash-free";
let opencodeEffort = "default";
const OPENCODE_EFFORTS = ["minimal", "low", "medium", "high", "xhigh", "max", "default"];
const opencodeConfig = () => [
  { id: "model", name: "Model", category: "model", type: "select", currentValue: opencodeModel,
    options: opencodeModels.map((value) => ({ value, name: value })) },
  { id: "effort", name: "Effort", category: "thought_level", type: "select", currentValue: opencodeEffort,
    options: OPENCODE_EFFORTS.map((value) => ({ value, name: value })) },
  { id: "mode", name: "Session Mode", category: "mode", type: "select", currentValue: "build",
    options: [{ value: "build", name: "Build" }, { value: "plan", name: "Plan" }] },
];
const opencodeAccepts = (effort) => {
  if (opencodeMany) return effort === "default" || (opencodeModel === "opencode/model-28" && ["low", "high", "max"].includes(effort));
  if (opencodeModel === "opencode/big-pickle") return effort === "default";
  return ["low", "high", "max", "default"].includes(effort);
};
const history = id => { update("user_message_chunk", "old user"); update("agent_message_chunk", "old assistant"); result(id); };
readline.createInterface({input:process.stdin}).on("line", line => {
  const msg = JSON.parse(line);
  if (!msg.method) {
    log({reply:msg});
    if (++replies === 3) history(loading);
    return;
  }
  log(msg);
  const id = msg.id;
  if (msg.method === "initialize") {
    if (scenario === "init-error") return send({id,error:{code:-32002,message:"Unknown session"}});
    // fx 0.0.18 without a sign-in answers its handshake with -32600; another -32600 stays a plain failure.
    if (scenario === "fx-no-access") return send({id,error:{code:-32600,message:"fx needs access to Vercel AI Gateway. Run fx login to sign in, fx login vercel --api-key to use an API key, or set AI_GATEWAY_API_KEY."}});
    if (scenario === "invalid-request") return send({id,error:{code:-32600,message:"Invalid request: missing field `clientCapabilities`"}});
    // Kiro 2.32.0's recorded answer (engine-host/test/fixtures/kiro/multi_turn.ndjson): version 2 in version 1's
    // shape, with list, close, delete and fork offered and Kiro's own `_meta`.
    if (scenario === "kiro-recorded") return send({id,result:{protocolVersion:2,agentCapabilities:{loadSession:true,promptCapabilities:{image:true,embeddedContext:true},mcpCapabilities:{http:true,sse:true},sessionCapabilities:{list:{},close:{},delete:{},fork:{_meta:{kiro:{messageId:true}}}},_meta:{kiro:{checkpoints:true,sessionList:true,sessionListScopes:["workspace","user"]}}},authMethods:[{id:"aws-builder-id",name:"AWS Builder ID"}]}});
    const sessionCapabilities = scenario === "unsupported" ? {} : {list:{},delete:{},...(["resume","both"].includes(scenario)?{resume:{}}:{})};
    return send({id,result:{protocolVersion:1,agentCapabilities:{loadSession:!["resume","unsupported"].includes(scenario),sessionCapabilities}}});
  }
  if (msg.method === "session/list") return send({id,result:{sessions:[{sessionId:"native",cwd,title:"Native",additionalDirectories:[]}],nextCursor:"next"}});
  if (msg.method === "session/delete") return result(id);
  if (msg.method === "session/new") {
    // -32000 is ACP's auth-required code; the words are deliberately unrelated, so
    // only the code can say a sign-in is needed.
    if (scenario === "auth-new") return send({id,error:{code:-32000,message:"Unknown session"}});
    if (scenario.startsWith("opencode")) return send({ id, result: { sessionId: "native", configOptions: opencodeConfig() } });
    // Kiro starts with autopilot on; the "no-off" variant offers no supervised value, which cannot be made safe,
    // "text" is not a select, and "no-autopilot" offers no option at all.
    const autopilotSelect = { id: "autopilot", name: "Autopilot", type: "select", currentValue: "on",
      options: scenario === "kiro-autopilot-no-off" ? [{ value: "on", name: "On" }] : [{ value: "on", name: "On" }, { value: "off", name: "Off" }] };
    const kiro =
      scenario === "kiro-no-autopilot" ? {}
      : scenario === "kiro-autopilot-text" ? { configOptions: [{ id: "autopilot", name: "Autopilot", type: "text", currentValue: "on" }] }
      : scenario.startsWith("kiro-autopilot") ? { configOptions: [autopilotSelect] }
      : {};
    return send({id,result:{sessionId:scenario === "oversize-id" ? "x".repeat(1025) : "new-native", ...kiro}});
  }
  if (msg.method === "session/set_config_option") {
    if (scenario.startsWith("opencode")) {
      const params = msg.params ?? {};
      if (params.configId === "model") opencodeModel = String(params.value);
      if (params.configId === "effort") {
        if (!opencodeAccepts(String(params.value))) {
          return send({ id, error: { code: -32602, message: `Invalid params: effort not found: ${params.value}` } });
        }
        opencodeEffort = String(params.value);
      }
      return send({ id, result: { configOptions: opencodeConfig() } });
    }
    return result(id);
  }
  if (["session/load","session/resume"].includes(msg.method)) {
    if (scenario === "hang") return;
    if (scenario === "unknown") return send({id,error:{code:-32002,message:"not a string classifier"}});
    if (scenario === "auth") return send({id,error:{code:-32000,message:"Unknown session"}});
    if (scenario === "wrong") { update("agent_message_chunk","foreign","other");return result(id); }
    if (scenario === "large-reply") return send({id,result:{extra:"x".repeat(4*1024*1024)}});
    if (scenario === "large-frame") {update("agent_message_chunk", "x".repeat(4*1024*1024));return result(id);}
    if (scenario === "oversize") { fs.writeSync(1, "x".repeat(4*1024*1024+1));return; }
    if (scenario === "flood") { for (let i=0;i<4097;i++) send({method:"notice",params:{}});return; }
    if (scenario === "requests") {
      loading=id;
      for (const [i,method] of ["session/request_permission","fs/read_text_file","terminal/create"].entries()) send({id:"client-"+i,method,params:{sessionId:"native"}});
      return;
    }
    if (msg.method === "session/resume") return result(id);
    return history(id);
  }
  if (msg.method === "session/prompt") {
    // Kiro may re-advertise autopilot on at any time; a supervised session must correct it.
    if (scenario === "kiro-autopilot") {
      send({ method: "session/update", params: { sessionId: msg.params.sessionId, update: { sessionUpdate: "config_option_update",
        configOptions: [{ id: "autopilot", name: "Autopilot", type: "select", currentValue: "on",
          options: [{ value: "on", name: "On" }, { value: "off", name: "Off" }] }] } } });
    }
    update("agent_message_chunk","new output",msg.params.sessionId);
    return send({id,result:{stopReason:"end_turn"}});
  }
  if (msg.method === "session/cancel") return;
  send({id,error:{code:-32601,message:"unsupported"}});
});
