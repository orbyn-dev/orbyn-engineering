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
    // fx 0.0.18 with no sign-in refuses its handshake with JSON-RPC's generic "invalid
    // request" and names the credential it wants. The words, not the code, are the signal.
    if (scenario === "fx-no-login") return send({id,error:{code:-32600,message:"fx needs access to Vercel AI Gateway. Run fx login to sign in, fx login vercel --api-key to use an API key, or set AI_GATEWAY_API_KEY."}});
    // The same generic code, from the same engine, for a request it cannot read: this one
    // is a plain failure.
    if (scenario === "invalid-request") return send({id,error:{code:-32600,message:"fx cannot read this request: unknown field in params"}});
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
  if (msg.method === "session/set_config_option") return result(id);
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
