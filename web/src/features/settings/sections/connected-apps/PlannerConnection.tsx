import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { canSendPersonKey } from "../../../../api/personKey";
import { toFailure } from "../../../../lib/useAsync";
import { useConnection } from "../../../../product/state/connection";
import { Button } from "../../../../ui/controls";
import { createPlannerCode, readPlannerConnection, removePlannerCode } from "../../api";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { settingsLabel } from "../../settingsSearch";

export function usePlannerAccess() {
  const remote = useConnection((state) => state.remote);
  return !remote && canSendPersonKey();
}

type Action = "New code" | "Remove";
const disconnected = "Planner on this computer can see which coding work ran, is open or merged. It can’t change anything.";
const instructions = "Paste this code in Planner, Settings, Connected apps. It is shown only once.";

function plannerError(failure: unknown) {
  const { message } = toFailure(failure);
  return message.includes("orbyn_planner_") ? toFailure(null).message : message;
}

export function PlannerConnection() {
  const [status, setStatus] = useState<Awaited<ReturnType<typeof readPlannerConnection>>>();
  const [code, setCode] = useState<string>();
  const [confirm, setConfirm] = useState<Action>();
  const [busy, setBusy] = useState<Action | "Create code" | "Copy" | "Retry">();
  const [error, setError] = useState<string>();
  const [copied, setCopied] = useState(false);
  const first = useRef<HTMLButtonElement>(null);
  const restore = useRef(false);
  const lifetime = useRef<AbortController | null>(null);

  function read(signal: AbortSignal, retry = false) {
    setError(undefined);
    if (retry) setBusy("Retry");
    readPlannerConnection(signal).then(
      (value) => { if (!signal.aborted) setStatus(value); },
      (failure) => { if (!signal.aborted) setError(plannerError(failure)); },
    ).finally(() => { if (!signal.aborted) setBusy(undefined); });
  }

  useEffect(() => {
    const controller = new AbortController();
    lifetime.current = controller;
    read(controller.signal);
    return () => controller.abort();
  }, []);

  useLayoutEffect(() => {
    if (restore.current && !busy && first.current) {
      first.current.focus();
      restore.current = false;
    }
  });

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);

  function ask(action?: Action) {
    setError(undefined);
    restore.current = true;
    setConfirm(action);
  }

  async function run(action: Action | "Create code" | "Copy") {
    const signal = lifetime.current?.signal;
    if (!signal || signal.aborted || busy) return;
    setBusy(action);
    setError(undefined);
    try {
      if (action === "Copy") {
        if (!code) return;
        setCopied(false);
        await navigator.clipboard.writeText(code);
        if (!signal.aborted) setCopied(true);
      } else if (action === "Remove") {
        await removePlannerCode(signal);
        if (!signal.aborted) setStatus({ connected: false, created_at: null });
      } else {
        // Only the mounted row receives this response. Never put it in a shared read.
        const { token } = await createPlannerCode(signal);
        if (!signal.aborted) setCode(token);
      }
    } catch (failure) {
      if (!signal.aborted) setError(action === "Copy" ? "Couldn't copy." : plannerError(failure));
    } finally {
      if (!signal.aborted) {
        restore.current = true;
        setConfirm(undefined);
        setBusy(undefined);
      }
    }
  }

  function done() {
    setCode(undefined);
    setCopied(false);
    setStatus(undefined);
    restore.current = true;
    read(lifetime.current!.signal);
  }

  const description = code ? instructions
    : confirm === "New code" ? "Planner will need the new code."
    : confirm === "Remove" ? "Remove Orbyn Planner’s code?"
    : !status ? null
    : status.connected && status.created_at
      ? `Code created ${new Date(status.created_at).toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" })}.`
      : disconnected;

  return (
    <SettingGroup title="Connected apps">
      <SettingRow
        title={settingsLabel("general-connect-planner")}
        description={<span aria-live="polite" role={code ? "status" : undefined}>{description}</span>}
        note={code && <code className="planner-code">{code}</code>}
        error={error}
      >
        {code ? <>
          <Button small ref={first} busy={busy === "Copy"} onClick={() => void run("Copy")}>
            <span aria-live="polite">{copied ? "Copied" : "Copy"}</span>
          </Button>
          <Button small disabled={!!busy} onClick={done}>Done</Button>
        </> : !status ? (
          (error || busy) && <Button small ref={first} busy={busy === "Retry"} onClick={() => read(lifetime.current!.signal, true)}>Retry</Button>
        ) : confirm ? <>
          <Button small ref={first} disabled={!!busy} onClick={() => ask()}>Cancel</Button>
          <Button small tone={confirm === "Remove" ? "danger" : "secondary"} busy={!!busy}
            onClick={(event) => { if (event.detail < 2) void run(confirm); }}>{confirm}</Button>
        </> : status.connected ? <>
          <Button small ref={first} onClick={() => ask("New code")}>New code</Button>
          <Button small tone="danger" onClick={() => ask("Remove")}>Remove</Button>
        </> : (
          <Button small ref={first} busy={busy === "Create code"} onClick={() => void run("Create code")}>Create code</Button>
        )}
      </SettingRow>
    </SettingGroup>
  );
}
