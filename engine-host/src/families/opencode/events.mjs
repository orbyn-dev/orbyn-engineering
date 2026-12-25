import { EXECUTION_END, hostError, kindOfStatus, retryFor, tokensOf } from "./server.mjs";
import { removeSessionMcp } from "./mcpSkills.mjs";

export function createOpenCodeEvents({ ctx, sessions, servers, pending, wakeGraceMs, maxHoldMs }) {
  let permissionCounter = 0;
  let questionCounter = 0;

  // Frames for a run wait until the send response is written, so a fast engine never lets a
  // delta or runDone overtake the response that announces the run.
  const emit = (run, frame) => (run.open ? ctx.send(frame) : run.buffer.push(frame));

  const finish = (session, frame) => {
    const run = session.run;
    if (!run || run.done) return;
    run.done = true;
    clearTimeout(run.grace);
    clearTimeout(run.limit);
    session.run = null;
    for (const [id, p] of pending) if (p.sessionId === session.id) pending.delete(id);
    emit(run, { type: "runDone", sendId: run.sendId, ...frame });
    run.ended?.();
  };

  const failFrame = (cause, kind, extra = {}) => ({
    ok: false,
    result: { reason: "failed", threadDisposition: "reusable", ...extra },
    error: { method: "send", cause: { name: cause.name ?? "Error", message: cause.message ?? String(cause), kind, ...(cause.code ? { code: cause.code } : {}), ...(cause.status ? { status: cause.status } : {}) } },
  });

  const stopServer = (server) => {
    server.closing = true;
    server.abort.abort();
    if (!server.external && !server.stopped) {
      server.stopped = true;
      server.handle.stop();
    }
  };

  const lose = (server, cause) => {
    if (server.closing) return;
    server.closing = true;
    servers.delete(server.key);
    for (const listener of [...(server.listeners ?? [])]) listener({ type: "__server_lost__", cause });
    server.listeners?.clear();
    const reason = cause?.message ?? String(cause ?? "OpenCode server lost");
    for (const task of [...server.shells.values(), ...server.tree.values()]) {
      if (task.ended) continue;
      task.ended = true;
      announce(task);
      emitBackground(task.root, { type: "ended", id: task.id, kind: task.kind, status: "failed", reason });
    }
    server.tree.clear();
    server.shells.clear();
    for (const session of [...sessions.values()]) {
      if (session.server !== server) continue;
      session.server = null;
      finish(session, failFrame(hostError("OpenCodeServerLost", "OpenCode stopped. Your work in the project is kept; send your message again.", "engine", cause), "engine", { threadDisposition: "broken" }));
      for (const [id, p] of pending) if (p.sessionId === session.id) pending.delete(id);
      if (session.closing) sessions.delete(session.id);
    }
    server.sessions.clear();
    stopServer(server);
  };

  // ---- the session tree: subagent sessions and shells under a root session ----

  const emitBackground = (session, event) => {
    const frame = { type: "background", sessionId: session.id, event };
    if (session.run) emit(session.run, frame);
    else ctx.send(frame);
  };
  const rootOf = (server, id) => (id === undefined ? undefined : server.sessions.get(id) ?? server.tree.get(id)?.root);
  const anyRunning = (session) => [...(session.server?.tree.values() ?? [])].some((n) => n.root === session && n.running);

  // Task ids are announced to the core with the tool call that started them, which OpenCode reports in a
  // separate `session.tool.progress` event, so a task is announced once both are known.
  const announce = (task) => {
    if (task.announced) return;
    task.announced = true;
    task.root.tasks.set(task.id, { kind: task.kind, cwd: task.cwd });
    emitBackground(task.root, task.startFrame());
  };
  const link = (server, taskId, toolCallId) => {
    const task = server.shells.get(taskId) ?? server.tree.get(taskId);
    if (task) {
      task.toolCallId = toolCallId;
      announce(task);
    } else server.links.set(taskId, toolCallId);
  };
  const registerTask = (server, task) => {
    const toolCallId = server.links.get(task.id);
    server.links.delete(task.id);
    if (toolCallId !== undefined) task.toolCallId = toolCallId;
    return task;
  };
  const hasOpenTasks = (session) => {
    const server = session.server;
    if (!server) return false;
    for (const shell of server.shells.values()) if (shell.root === session && !shell.ended) return true;
    for (const node of server.tree.values()) if (node.root === session && !node.ended) return true;
    return false;
  };
  const finalizeCloseSession = (session) => {
    if (sessions.get(session.id) === session) sessions.delete(session.id);
    const server = session.server;
    if (server?.sessions.get(session.engineSessionId) === session) server.sessions.delete(session.engineSessionId);
    for (const map of [server?.tree, server?.shells]) for (const [id, task] of map ?? []) if (task.root === session) map.delete(id);
    for (const [id, p] of pending) if (p.sessionId === session.id) pending.delete(id);
    if (session.mcpRegistered?.length && server?.client) {
      const toRemove = session.mcpRegistered.splice(0);
      void removeSessionMcp(server.client, toRemove, ctx);
    }
    if (server && !server.external && server.sessions.size === 0 && server.busy === 0) {
      servers.delete(server.key);
      stopServer(server);
    }
  };
  const endTask = (task, extra) => {
    if (task.ended) return;
    task.ended = true;
    announce(task);
    emitBackground(task.root, { type: "ended", id: task.id, kind: task.kind, ...extra });
    if (task.root.closing && !hasOpenTasks(task.root)) finalizeCloseSession(task.root);
  };
  const shellStarted = (shell) => ({
    type: "started",
    id: shell.id,
    kind: "shell",
    ...(shell.toolCallId ? { toolCallId: shell.toolCallId } : {}),
    command: shell.command,
    ...(shell.cwd ? { cwd: shell.cwd } : {}),
  });
  const agentStarted = (node, server) => ({
    type: "started",
    id: node.id,
    kind: "agent",
    ...(node.toolCallId ? { toolCallId: node.toolCallId } : {}),
    ...(node.title ? { description: node.title } : {}),
    background: server.toolInputs.get(node.toolCallId)?.background === true,
  });

  const armGrace = (session, run) => {
    clearTimeout(run.grace);
    run.grace = setTimeout(() => {
      if (session.run === run && !run.waking && !anyRunning(session)) finish(session, terminalFrame(session, run.heldEvent));
    }, wakeGraceMs);
    run.grace.unref?.();
  };
  // A subagent started or ended: a held run waits for the last one, then for the parent's wake turn.
  const treeChanged = (session) => {
    const run = session.run;
    if (!run?.held) return;
    if (anyRunning(session)) return void clearTimeout(run.grace);
    if (!run.waking) armGrace(session, run);
  };

  const terminalFrame = (session, event) => {
    const data = event.data;
    if (event.type === "session.execution.succeeded") {
      return { ok: true, result: { reason: "completed", threadDisposition: "reusable", ...(session.usage ? { usage: session.usage } : {}) } };
    }
    if (event.type === "session.execution.interrupted") return { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } };
    const error = data.error ?? {};
    const text = String(error.message ?? "OpenCode ended the run with an error.");
    const kind = kindOfStatus(error.status, text);
    return failFrame(Object.assign(new Error(text), { name: "OpenCodeExecutionError", code: error.type, ...(typeof error.status === "number" ? { status: error.status } : {}) }), kind, { retry: retryFor(kind, error.status) });
  };

  const onRootEnd = (session, event) => {
    const run = session.run;
    if (!run) return;
    if (run.held) {
      run.waking = false;
      run.heldEvent = event;
      if (anyRunning(session)) return;
      return finish(session, terminalFrame(session, event));
    }
    // Run-end contract, rule 1: a subagent the engine started keeps the run open. Only a successful
    // result is held; a failure or a cancel ends the run at once.
    if (event.type === "session.execution.succeeded" && anyRunning(session)) {
      run.held = true;
      run.heldEvent = event;
      ctx.log({ type: "runHeld", why: "subagent" });
      run.limit = setTimeout(() => {
        if (session.run !== run) return;
        ctx.log({ type: "holdExpired" });
        finish(session, terminalFrame(session, run.heldEvent));
      }, maxHoldMs);
      run.limit.unref?.();
      return;
    }
    finish(session, terminalFrame(session, event));
  };

  // ---- questions: an OpenCode form raised by the question tool ----

  const onForm = (server, form) => {
    const session = rootOf(server, form.sessionID);
    if (!session) return;
    const kind = form.metadata?.kind;
    if (kind !== "question") {
      // A host that cannot ask refuses (protocol, ground rule 1): never leave a form open.
      ctx.log({ type: "unsupportedForm", kind: kind ?? null });
      void server.client.session.form.cancel({ sessionID: form.sessionID, formID: form.id, message: "The host cannot ask this." }).catch(() => {});
      return;
    }
    const toolInput = server.toolInputs.get(form.metadata?.tool?.id);
    const fields = form.fields;
    const questions = Array.isArray(toolInput?.questions) ? toolInput.questions : undefined;
    const texts = fields.map((f, i) => questions?.[i]?.question ?? f.description ?? f.title ?? f.key);
    let input = toolInput;
    if (!questions) {
      ctx.log({ type: "questionInputDerived" });
      input = {
        questions: fields.map((f, i) => ({
          question: texts[i],
          header: f.title ?? f.key,
          options: (f.options ?? []).map((o) => ({ label: o.label ?? o.value, description: o.description ?? "" })),
          ...(f.type === "multiselect" ? { multiple: true } : {}),
        })),
      };
    }
    const requestId = `q-${++questionCounter}`;
    pending.set(requestId, { kind: "question", sessionId: session.id, engineSessionId: form.sessionID, formId: form.id, fields, texts });
    const run = session.run;
    const frame = { type: "question", ...(run ? { sendId: run.sendId } : {}), requestId, tool: "question", input };
    if (run) emit(run, frame);
    else ctx.send(frame);
  };

  const onEvent = (server, event) => {
    for (const listener of [...(server.listeners ?? [])]) listener(event);
    const data = event?.data;
    const type = event?.type;
    if (type === "skill.updated") {
      ctx.send({ type: "skills.updated", ...(data?.location ? { location: data.location } : {}), ...(data ? { data } : {}) });
      return;
    }
    if (type === "form.created") return onForm(server, data.form);
    if (type === "form.replied" || type === "form.cancelled") {
      for (const [id, p] of pending) if (p.kind === "question" && p.formId === data.id) pending.delete(id);
      return;
    }
    if (type === "shell.created") {
      const info = data.info;
      const root = rootOf(server, info?.metadata?.sessionID);
      if (!root) return;
      const shell = registerTask(server, { id: info.id, kind: "shell", root, command: info.command, cwd: info.cwd, announced: false, ended: false });
      shell.startFrame = () => shellStarted(shell);
      server.shells.set(shell.id, shell);
      if (shell.toolCallId !== undefined) announce(shell);
      if (root.run) emit(root.run, { type: "delta", sendId: root.run.sendId, update: event });
      return;
    }
    if (type === "shell.exited" || type === "shell.deleted") {
      const shell = server.shells.get(data.id);
      if (!shell) return;
      if (shell.root.run) emit(shell.root.run, { type: "delta", sendId: shell.root.run.sendId, update: event });
      // The first end wins: an interrupt deletes the shell before it reports its exit.
      if (type === "shell.deleted") endTask(shell, { status: "killed" });
      else endTask(shell, { status: data.status, ...(data.exit !== undefined ? { exit: data.exit } : {}) });
      return;
    }
    if (type === "session.created" && data.parentID && !server.tree.has(data.sessionID)) {
      const root = rootOf(server, data.parentID);
      if (root) {
        const node = registerTask(server, { id: data.sessionID, kind: "agent", root, parentId: data.parentID, title: data.title, running: true, announced: false, ended: false });
        node.startFrame = () => agentStarted(node, server);
        server.tree.set(node.id, node);
        if (node.toolCallId !== undefined) announce(node);
        treeChanged(root);
      }
    }
    const sessionID = data?.sessionID ?? event?.properties?.sessionID;
    const root = server.sessions.get(sessionID);
    const node = root ? undefined : server.tree.get(sessionID);
    const session = root ?? node?.root;
    if (!session) return;
    const run = session.run;
    if (type === "rpc.opencode.goal.changed") {
      if (!server.capabilities?.supportsNativeGoals) return;
      const frame = { type: "goal.changed", sessionId: session.id, goal: data?.goal ?? data };
      if (run) {
        emit(run, { type: "delta", sendId: run.sendId, update: event });
        emit(run, frame);
      } else {
        ctx.send(frame);
      }
      return;
    }
    if (type === "permission.asked") {
      const requestId = `p-${++permissionCounter}`;
      pending.set(requestId, { kind: "permission", sessionId: session.id, engineSessionId: sessionID, engineRequestId: data.id });
      const { id: _id, sessionID: _sid, ...input } = data;
      const frame = { type: "permission", ...(run ? { sendId: run.sendId } : {}), requestId, tool: data.action, input };
      if (run) emit(run, frame);
      else ctx.send(frame);
      return;
    }
    if (type === "session.tool.called") server.toolInputs.set(data.id, data.input);
    else if (type === "session.tool.success" || type === "session.tool.failed") server.toolInputs.delete(data.id);
    else if (type === "session.tool.progress") {
      const meta = data.metadata ?? {};
      if (typeof meta.shellID === "string") link(server, meta.shellID, data.id);
      if (typeof meta.sessionID === "string") link(server, meta.sessionID, data.id);
    }
    if (root) {
      if (type === "session.usage.updated") session.usage = { ...data.tokens, costUsd: data.cost };
      if ((type === "session.step.ended" || type === "session.step.failed") && data.tokens) session.lastStep = tokensOf(data.tokens);
      if (type === "session.execution.started" && run) run.sawExecutionStarted = true;
      if (type === "session.execution.started" && run?.held) {
        run.waking = true; // the parent's own wake turn for a subagent's report
        clearTimeout(run.grace);
      }
    }
    if (run) emit(run, { type: "delta", sendId: run.sendId, update: event });
    if (root && run?.compact && type === "session.compaction.failed") {
      const error = data?.error ?? {};
      const text = String(error.message ?? data?.message ?? "OpenCode compaction failed.");
      const kind = kindOfStatus(error.status, text);
      finish(
        session,
        failFrame(
          Object.assign(new Error(text), {
            name: "OpenCodeCompactionError",
            ...(typeof error.status === "number" ? { status: error.status } : {}),
          }),
          kind,
          { retry: retryFor(kind, error.status) },
        ),
      );
      return;
    }
    if (root && run?.compact && type === "session.compacted" && !run.sawExecutionStarted) {
      finish(session, { ok: true, result: { reason: "completed", threadDisposition: "reusable", ...(session.usage ? { usage: session.usage } : {}) } });
      return;
    }
    if (node && type === "session.execution.started") {
      node.running = true;
      treeChanged(session);
    } else if (node && EXECUTION_END.has(type)) {
      node.running = false;
      endTask(node, { status: type === "session.execution.succeeded" ? "completed" : type === "session.execution.failed" ? "failed" : "cancelled" });
      treeChanged(session);
    }
    if (root && EXECUTION_END.has(type)) onRootEnd(session, event);
  };

  return { finish, lose, stopServer, hasOpenTasks, finalizeCloseSession, onEvent };
}
