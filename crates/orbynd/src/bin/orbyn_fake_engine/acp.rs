use std::io::Write;

use serde_json::{Value, json};

use crate::shared::{has, record_launch, send, sibling_exists, stdin_lines};

// ACP v1: JSON-RPC 2.0 with the header.

pub(crate) fn acp_send(value: Value) {
    let mut value = value;

    value["jsonrpc"] = json!("2.0");

    send(&value);
}

pub(crate) fn acp_update(session: &str, update: Value) {
    acp_send(
        json!({ "method": "session/update", "params": { "sessionId": session, "update": update } }),
    );
}

/// A test takes a mode away between reading the list and running.
pub(crate) fn acp_lost_mode() -> bool {
    sibling_exists("lost-mode")
}

/// Where a test keeps the agent's own saved sessions, when it has any.
pub(crate) fn native_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("ORBYN_FAKE_ACP_NATIVE").map(std::path::PathBuf::from)
}

pub(crate) fn native_sessions() -> Vec<Value> {
    native_dir()
        .and_then(|dir| std::fs::read_to_string(dir.join("sessions.json")).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// The fake agent speaks ACP version 2: it has no `session/load` and reopens a saved session with `session/resume`.
pub(crate) fn acp_v2() -> bool {
    std::env::var("ORBYN_FAKE_ACP_VERSION").is_ok_and(|v| v == "2")
}

/// A test has the fake agent answer `session/prompt` the way ACP version 2 does: accepted now, finished later.
pub(crate) fn acp_async_turns() -> bool {
    std::env::var_os("ORBYN_FAKE_ACP_ASYNC_TURN").is_some()
}

pub(crate) fn acp() {
    let mut lines = stdin_lines();

    let mut session = "acp-session-1".to_owned();

    let session = &mut session;

    let mut servers = Value::Null;

    while let Some(message) = lines.next() {
        assert_eq!(message["jsonrpc"], "2.0", "ACP frames carry the header");

        let id = message.get("id").cloned().unwrap_or(Value::Null);

        if let Some(list) = message.pointer("/params/mcpServers") {
            servers = list.clone();
        }

        match message["method"].as_str().unwrap_or_default() {
            "initialize" if std::env::var_os("ORBYN_FAKE_ACP_FX_NO_SIGN_IN").is_some() => {
                // fx 0.0.18 with no sign-in: -32600 on the handshake, with its own sentence.
                acp_send(json!({ "id": id, "error": { "code": -32600,
                    "message": "fx needs access to Vercel AI Gateway. Run fx login to sign in, fx login vercel --api-key to use an API key, or set AI_GATEWAY_API_KEY." } }));
            }

            "initialize"
                if std::env::var_os("ORBYN_FAKE_ACP_REJECT_V2").is_some()
                    && message["params"]["protocolVersion"] != 1 =>
            {
                // An agent that errors on an offer of version 2 and works on version 1.
                record_launch("acp-initialize", &[message["params"].to_string()]);
                acp_send(json!({ "id": id, "error": {
                    "code": -32602, "message": "unsupported protocol version" } }));
            }

            "initialize" if acp_v2() => {
                // Version 2's own shape: `info` and `capabilities.session`.
                record_launch("acp-initialize", &[message["params"].to_string()]);

                acp_send(json!({ "id": id, "result": {
                    "protocolVersion": 2,
                    "info": { "name": "fake-acp-v2", "version": "2.0.0" },
                    "capabilities": { "session": {
                        "prompt": { "image": {} },
                        "mcp": if std::env::var_os("ORBYN_FAKE_ACP_STDIO_MCP").is_none() { json!({ "http": {} }) } else { json!({}) },
                        "delete": {},
                    }},
                    // Version 2's terminal sign-in: `methodId`, `args`, and `env` as a list of entries.
                    "authMethods": if std::env::var_os("ORBYN_FAKE_ACP_TERMINAL_AUTH").is_some() {
                        json!([{ "type": "terminal", "methodId": "fake-login", "name": "Sign in",
                            "args": ["login"], "env": [] }])
                    } else {
                        json!([])
                    },
                }}));
            }

            "initialize" => {
                if std::env::var_os("ORBYN_FAKE_ACP_RECORD_INIT").is_some()
                    || std::env::var_os("ORBYN_FAKE_ACP_REJECT_V2").is_some()
                {
                    record_launch("acp-initialize", &[message["params"].to_string()]);
                }

                acp_send(json!({ "id": id, "result": {

                    "protocolVersion": 1,

                    "agentCapabilities": {

                        "mcpCapabilities": { "http": std::env::var_os("ORBYN_FAKE_ACP_STDIO_MCP").is_none() },

                        "loadSession": native_dir().is_some(),

                        "sessionCapabilities": if native_dir().is_some() {

                            json!({ "list": {}, "delete": {} })

                        } else if std::env::var_os("ORBYN_FAKE_ACP_SESSIONS").is_some() {

                            json!({ "delete": {} })

                        } else {

                            json!({})

                        },

                    },

                    "authMethods": [],

                }}));
            }

            "session/list" if native_dir().is_some() => {
                record_launch("acp-list", &[message["params"].to_string()]);

                if message["params"]["cursor"] == "blocked"
                    && let Some(gate) = std::env::var_os("ORBYN_FAKE_ACP_LIST_GATE")
                {
                    // A failed integration assertion may force-stop the service
                    // before its process owners can drop on Unix.
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                    while !std::path::Path::new(&gate).exists() {
                        if std::time::Instant::now() >= deadline {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }

                if let Some(ms) = std::env::var("ORBYN_FAKE_ACP_LIST_DELAY_MS")
                    .ok()
                    .and_then(|n| n.parse().ok())
                {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }

                let cwd = message["params"]["cwd"].as_str().unwrap_or_default();

                let size: usize = std::env::var("ORBYN_FAKE_ACP_PAGE")
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(2);

                let start: usize = message["params"]["cursor"]
                    .as_str()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);

                let all: Vec<Value> = native_sessions()
                    .into_iter()
                    .filter(|row| {
                        std::env::var_os("ORBYN_FAKE_ACP_LIST_ALL").is_some()
                            || row["cwd"].as_str() == Some(cwd)
                    })
                    .map(|mut row| {
                        row.as_object_mut().map(|row| row.remove("history"));

                        row
                    })
                    .collect();

                let page: Vec<Value> = all.iter().skip(start).take(size).cloned().collect();

                let next = (start + size < all.len()).then(|| (start + size).to_string());

                acp_send(json!({ "id": id, "result": { "sessions": page, "nextCursor": next } }));
            }

            "session/load" if acp_v2() => acp_send(json!({ "id": id, "error": {
                "code": -32601, "message": "session/load was removed in version 2" } })),

            "session/resume" if native_dir().is_some() => {
                record_launch("acp-resume", &[message["params"].to_string()]);

                let wanted = message["params"]["sessionId"].as_str().unwrap_or_default();

                match native_sessions()
                    .into_iter()
                    .find(|row| row["sessionId"] == wanted)
                {
                    Some(row) => {
                        *session = wanted.to_owned();

                        // Version 2 replays history only when the client asks for it.
                        if message["params"]["replayFrom"]["type"] == "start" {
                            for update in row["history"].as_array().cloned().unwrap_or_default() {
                                acp_update(wanted, update);
                            }
                        }

                        acp_send(json!({ "id": id, "result": {} }));
                    }

                    None => acp_send(
                        json!({ "id": id, "error": { "code": -32002, "message": "no such session" } }),
                    ),
                }
            }

            "session/load" if native_dir().is_some() => {
                record_launch("acp-load", &[message["params"].to_string()]);

                let wanted = message["params"]["sessionId"].as_str().unwrap_or_default();

                match native_sessions()
                    .into_iter()
                    .find(|row| row["sessionId"] == wanted)
                {
                    Some(row) => {
                        *session = wanted.to_owned();

                        for update in row["history"].as_array().cloned().unwrap_or_default() {
                            acp_update(wanted, update);
                        }

                        acp_send(json!({ "id": id, "result": {} }));
                    }

                    None => acp_send(
                        json!({ "id": id, "error": { "code": -32002, "message": "no such session" } }),
                    ),
                }
            }

            "session/delete" => {
                record_launch("acp-delete", &[message["params"].to_string()]);

                if let Some(dir) = native_dir() {
                    let wanted = message["params"]["sessionId"].as_str().unwrap_or_default();

                    let kept: Vec<Value> = native_sessions()
                        .into_iter()
                        .filter(|row| row["sessionId"] != wanted)
                        .collect();

                    std::fs::write(dir.join("sessions.json"), Value::Array(kept).to_string())
                        .expect("sessions file");
                }

                acp_send(json!({ "id": id, "result": {} }));
            }

            // fx lists its provider and its model as two config options, both in the model category.
            "session/new" if std::env::var_os("ORBYN_FAKE_ACP_FX_OPTIONS").is_some() => {
                let choices = |names: &[&str]| -> Vec<Value> {
                    names
                        .iter()
                        .map(|n| json!({ "value": n, "name": n }))
                        .collect()
                };
                acp_send(json!({ "id": id, "result": {
                    "sessionId": session,
                    "configOptions": [
                        { "id": "provider", "name": "Provider", "category": "model", "type": "select",
                          "currentValue": "local", "options": choices(&["gateway", "codex", "grok", "local"]) },
                        { "id": "model", "name": "Model", "category": "model", "type": "select",
                          "currentValue": "qwen-small", "options": choices(&["qwen-small", "qwen-large"]) },
                        { "id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
                          "currentValue": "low", "options": choices(&["low", "max"]) },
                    ],
                    "modes": { "currentModeId": "ask", "availableModes": [{ "id": "ask", "name": "Ask" }] },
                }}));
            }

            "session/new" => acp_send(json!({ "id": id, "result": {

                "sessionId": session,

                "models": {

                    "currentModelId": "acp-small",

                    "availableModels": [

                        { "modelId": "acp-small", "name": "ACP Small" },

                        { "modelId": "acp-large", "name": "ACP Large", "description": "Big" },

                    ],

                },

                "modes": {

                    "currentModeId": "ask",

                    "availableModes": if acp_lost_mode() {

                        json!([{ "id": "ask", "name": "Ask" }])

                    } else {

                        json!([{ "id": "ask", "name": "Ask" }, { "id": "code", "name": "Code" }])

                    },

                },

                "configOptions": [{

                    "id": "think", "name": "Thinking", "category": "thought_level",

                    "type": "select", "currentValue": "off",

                    "options": [{ "value": "off", "name": "Off" }, { "value": "on", "name": "On" }],

                }],

            }})),

            "session/set_model" => {
                record_launch("acp-model", &[message["params"].to_string()]);

                // A large model shows what it offers only once it is chosen.

                let large = message["params"]["modelId"] == "acp-large";

                if large && std::env::var_os("ORBYN_FAKE_ACP_SESSIONS").is_some() {
                    acp_send(json!({ "id": id, "result": { "configOptions": [{

                        "id": "effort", "name": "Effort", "category": "thought_level",

                        "type": "select", "currentValue": "low",

                        "options": [{ "value": "low", "name": "Low" }, { "value": "max", "name": "Max" }],

                    }]}}));
                } else if std::env::var_os("ORBYN_FAKE_ACP_REFUSE_MODEL").is_some() {
                    acp_send(json!({ "id": id, "error": { "code": -32000, "message": "no" } }));
                } else {
                    acp_send(json!({ "id": id, "result": {} }));
                }
            }

            "session/set_mode" | "session/set_config_option" => {
                record_launch("acp-config", &[message.to_string()]);

                acp_send(json!({ "id": id, "result": {} }));
            }

            "session/prompt" if acp_async_turns() => {
                record_launch("acp-prompt", &[message["method"].to_string()]);
                // Version 2: the reply only says the prompt was accepted; the turn's
                // output and its end arrive later as `session/update` notifications.
                let prompt = message["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                acp_send(json!({ "id": id, "result": {} }));
                std::thread::sleep(std::time::Duration::from_millis(100));
                acp_update(
                    session,
                    json!({ "sessionUpdate": "state_update", "state": "running" }),
                );
                if has(&prompt, "hang") {
                    if lines
                        .by_ref()
                        .any(|line| line["method"] == "session/cancel")
                    {
                        acp_update(
                            session,
                            json!({ "sessionUpdate": "state_update", "state": "idle",
                                "stopReason": "cancelled" }),
                        );
                    }
                    continue;
                }
                acp_update(
                    session,
                    json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "hello from acp" },
                    }),
                );
                let reason = ["refusal", "max_tokens"]
                    .into_iter()
                    .find(|reason| has(&prompt, reason))
                    .unwrap_or("end_turn");
                acp_update(
                    session,
                    json!({ "sessionUpdate": "state_update", "state": "idle",
                        "stopReason": reason, "usage": { "totalTokens": 3, "inputTokens": 1, "outputTokens": 2 } }),
                );
            }

            "session/prompt" => {
                record_launch("acp-prompt", &[message["method"].to_string()]);
                let prompt = message["params"]["prompt"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();

                acp_update(
                    session,
                    json!({

                        "sessionUpdate": "agent_thought_chunk",

                        "content": { "type": "text", "text": "thinking" },

                    }),
                );

                let mut answer = "hello from acp".to_owned();

                if has(&prompt, "bridge") {
                    answer = acp_stdio_bridge(&servers);
                }

                if has(&prompt, "approve") {
                    acp_update(
                        session,
                        json!({

                            "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "List files",

                            "kind": "execute", "status": "pending",

                            "rawInput": { "command": "ls" },

                        }),
                    );

                    acp_send(
                        json!({ "id": 700, "method": "session/request_permission", "params": {

                            "sessionId": session,

                            "toolCall": {

                                "toolCallId": "c1", "title": "List files", "kind": "execute",

                                "rawInput": { "command": "ls" },

                            },

                            "options": [

                                { "optionId": "once", "name": "Allow", "kind": "allow_once" },

                                { "optionId": "no", "name": "Reject", "kind": "reject_once" },

                            ],

                        }}),
                    );

                    let reply = lines
                        .by_ref()
                        .find(|line| line.get("id") == Some(&json!(700)));

                    let outcome = reply
                        .as_ref()
                        .and_then(|reply| reply.pointer("/result/outcome/optionId"))
                        .and_then(Value::as_str)
                        .unwrap_or("cancelled")
                        .to_owned();

                    acp_update(
                        session,
                        json!({

                            "sessionUpdate": "tool_call_update", "toolCallId": "c1",

                            "status": "completed", "rawOutput": "listing",

                        }),
                    );

                    answer = format!("option {outcome}");
                }

                // Another session's update and a reply to a request of nobody's here,
                // before this prompt's own answer.
                if has(&prompt, "stray") {
                    acp_update(
                        "other-session",
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "STRAY" },
                        }),
                    );

                    acp_send(json!({ "id": 9999, "result": { "stopReason": "end_turn" } }));

                    std::thread::sleep(std::time::Duration::from_millis(300));
                }

                if has(&prompt, "hang") {
                    if lines
                        .by_ref()
                        .any(|line| line["method"] == "session/cancel")
                    {
                        acp_send(json!({ "id": id, "result": { "stopReason": "cancelled" } }));
                    }

                    continue;
                }

                if !has(&prompt, "silent") {
                    acp_update(
                        session,
                        json!({

                            "sessionUpdate": "agent_message_chunk",

                            "content": { "type": "text", "text": answer },

                        }),
                    );
                }

                // A reply that ends the turn badly, or without saying how.
                let reason = ["refusal", "max_tokens"]
                    .into_iter()
                    .find(|reason| has(&prompt, reason));

                if has(&prompt, "no-stop-reason") {
                    acp_send(json!({ "id": id, "result": {} }));
                } else if let Some(reason) = reason {
                    acp_send(json!({ "id": id, "result": { "stopReason": reason } }));
                } else {
                    acp_send(json!({ "id": id, "result": { "stopReason": "end_turn" } }));
                }
            }

            _ => {}
        }
    }
}

/// Uses the stdio MCP server Orbyn offered, as an ACP agent without HTTP MCP would:
/// the bridge for `tools/list`, then `acp-mcp-call` for one tool.
pub(crate) fn acp_stdio_bridge(servers: &Value) -> String {
    let server = &servers[0];

    let Some(program) = server["command"].as_str() else {
        return format!("no stdio server in {servers}");
    };

    let env: Vec<(String, String)> = server["env"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|pair| {
            (
                pair["name"].as_str().unwrap_or_default().to_owned(),
                pair["value"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();

    let args: Vec<String> = server["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|arg| arg.as_str().map(str::to_owned))
        .collect();

    let mut bridge = std::process::Command::new(program)
        .args(&args)
        .envs(env.iter().cloned())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("start the bridge");

    // While the bridge waits on its input, read its command line and environment as
    // another process would. The kernel publishes both only once the new program image
    // is set up, which can be after `spawn` returns, so wait for them to appear.
    let live = live_process_text(bridge.id());

    {
        let mut input = bridge.stdin.take().expect("bridge stdin");

        for line in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        ] {
            writeln!(input, "{line}").expect("write to the bridge");
        }
    }

    let output = bridge.wait_with_output().expect("bridge output");

    let replies: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();

    let listed = replies.iter().any(|reply| {
        reply["id"] == 2
            && reply["result"]["tools"]
                .as_array()
                .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "skill_search"))
    });

    let call = std::process::Command::new(program)
        .args(["acp-mcp-call", "skill_search", "{\"query\":\"\"}"])
        .envs(env.iter().cloned())
        .output()
        .expect("run acp-mcp-call");

    let result: Value = serde_json::from_slice(&call.stdout).unwrap_or(Value::Null);

    let called = call.status.success() && result["isError"] != true && result["content"].is_array();

    // What another process of this user can read about the bridge: what Orbyn offered it
    // (argument list and environment) and, where `ps` shows them, the live process's.
    let offered = std::iter::once(program.to_owned())
        .chain(args.iter().cloned())
        .chain(
            env.iter()
                .flat_map(|(name, value)| [name.clone(), value.clone()]),
        )
        .collect::<Vec<_>>()
        .join(" ");
    let token_visible = offered.contains("/mcp/") || live.contains("/mcp/");
    // Proof the live read works: it must show the variable that names the file.
    let live_read = cfg!(not(any(target_os = "linux", target_os = "macos")))
        || live.contains("ORBYN_ACP_MCP_ENDPOINT_FILE");
    let file = env
        .iter()
        .find(|(name, _)| name == "ORBYN_ACP_MCP_ENDPOINT_FILE")
        .map(|(_, value)| std::path::PathBuf::from(value));
    let file_private = file.as_ref().is_some_and(|file| {
        let Ok(text) = std::fs::read_to_string(file) else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file).map(|m| m.permissions().mode() & 0o777);
            text.contains("/mcp/") && mode.ok() == Some(0o600)
        }
        #[cfg(not(unix))]
        {
            text.contains("/mcp/")
        }
    });

    format!(
        "bridge {} {}; call {}; token in argv or env {}; endpoint file {}; live read {}",
        output.status.success(),
        if listed {
            "listed tools"
        } else {
            "listed nothing"
        },
        if called { "ok" } else { "failed" },
        if token_visible { "yes" } else { "no" },
        if file_private { "private" } else { "wrong" },
        if live_read { "ok" } else { "blind" },
    )
}

/// A process's command line and environment as another process of its owner can read
/// them; empty where this platform has no such reader here.
fn live_process_text(pid: u32) -> String {
    // `spawn` returns once the exec has passed its point of no return, but Linux fills in
    // `/proc/<pid>/environ` and `cmdline` a little later, so an early read is empty and
    // would hide a leak as well as the proof that the read works. The bridge blocks on
    // its stdin, so the text stays readable; wait for the variable that names the
    // endpoint file, and give up (reporting what was read) after a bound.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let text = read_live_process_text(pid);
        if text.contains("ORBYN_ACP_MCP_ENDPOINT_FILE")
            || !cfg!(any(target_os = "linux", target_os = "macos"))
            || std::time::Instant::now() >= deadline
        {
            return text;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn read_live_process_text(pid: u32) -> String {
    #[cfg(target_os = "linux")]
    {
        let read = |name: &str| std::fs::read(format!("/proc/{pid}/{name}")).unwrap_or_default();
        let mut bytes = read("cmdline");
        bytes.extend(read("environ"));
        String::from_utf8_lossy(&bytes).into_owned()
    }
    #[cfg(target_os = "macos")]
    {
        // KERN_PROCARGS2: the argument list and environment of a same-user process,
        // the read a confined crew worker can still make.
        unsafe extern "C" {
            fn sysctl(
                name: *mut i32,
                namelen: u32,
                oldp: *mut std::ffi::c_void,
                oldlenp: *mut usize,
                newp: *mut std::ffi::c_void,
                newlen: usize,
            ) -> i32;
        }
        let mut name = [1, 49, pid as i32];
        let mut size = 0usize;
        // SAFETY: `name` and `size` outlive the calls; the buffer is as long as `size`.
        unsafe {
            if sysctl(
                name.as_mut_ptr(),
                3,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            ) != 0
            {
                return String::new();
            }
            let mut buffer = vec![0u8; size];
            if sysctl(
                name.as_mut_ptr(),
                3,
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            ) != 0
            {
                return String::new();
            }
            buffer.truncate(size);
            String::from_utf8_lossy(&buffer).into_owned()
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        String::new()
    }
}
