import { CircleAlert } from "lucide-react";
import "../../styles/model-picker.css";
import { useRef, useState } from "react";
import { api } from "../../api/client";
import { toFailure } from "../../lib/useAsync";
import { navigate } from "../../product/state/route";
import { useWorkspace } from "../../product/state/workspace";
import { Button } from "../../ui/controls";
import { StatusPill, type StatusPillTone } from "../../ui/native";
import type { HostRow } from "./contract";
import "./enginehost.css";
import { cannotSend, type Gap, type GapAction } from "./gaps";
import { engineHostApi, hostWritable, useEngineHosts } from "./hostApi";
import { plain } from "./hostText";
import type { Chip } from "./hostText";

/**
 * The host row for an engine, or null while the service reports none.
 *
 * Host rows are keyed by host family (`codex`, `cursor`, `opencode`, `muse`, `acp`, `pi`).
 * Individual ACP engines (including bundled `deepseek`) intentionally stay `null` here rather than
 * aliasing onto the shared `"acp"` pool row, because `HostRow.last_error_kind` is pool-wide and
 * mapping it onto one engine would misattribute another ACP engine's auth/run failure.
 */
export function useHostFor(engineId: string | null): HostRow | null {
  const { hosts } = useEngineHosts();
  return (engineId ? hosts?.find((row) => row.id === engineId) : null) ?? null;
}

/** One write per click: a second click while the first request is in flight is not another request. */
function useOnce(run: () => Promise<unknown>) {
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const click = async () => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError(null);
    try { await run(); }
    catch (failure) { setError(plain(failure instanceof Error && failure.message ? failure.message : toFailure(failure).message, 300)); }
    finally { pending.current = false; setBusy(false); }
  };
  return { busy, error, click: () => void click() };
}

/** The downloaded app update, when one is ready to apply; null when there is nothing to offer. */
export function useAppUpdateOrbyn(): (() => Promise<void>) | null {
  const app = useWorkspace((state) => state.updates?.data?.app);
  if (!app || app.phase !== "ready" || !app.can_apply || !app.release_id) return null;
  const release = app.release_id;
  const operation = app.operation ?? 0;
  return () => api.applyAppUpdate({ release_id: release, operation });
}

const LABELS: Partial<Record<GapAction, string>> = { try_again: "Try again", update: "Update Orbyn", sign_in_again: "Sign in again", check_again: "Check again" };

/** The one live part of a picker row: Try again, Update Orbyn, Sign in again or Check again. Nothing else in the row can be pressed. */
function GapButton({ gap, host }: { gap: Gap; host: HostRow | null }) {
  const update = useAppUpdateOrbyn();
  const action = gap.action;
  const once = useOnce(async () => {
    if (action === "try_again" && host) await engineHostApi().retry(host.id);
    else if (action === "update" && update) await update();
    else if (action === "sign_in_again") navigate({ name: "settings", section: "providers" });
    else if (action === "check_again") {
      await api.refreshEngines();
      await useWorkspace.getState().refreshEngines();
    }
  });
  if (!action || !LABELS[action]) return null;
  // Update Orbyn is offered only when the app has an update to apply; with none the row says what is wrong and nothing more.
  if (action === "update" && !update) return null;
  return (
    <>
      <Button small busy={once.busy} onClick={once.click}>{LABELS[action]}</Button>
      {once.error ? <span className="field-error" role="alert">{once.error}</span> : null}
    </>
  );
}

const STATUS_TONE: Record<Chip["tone"], StatusPillTone> = {
  ok: "done",
  info: "working",
  err: "failed",
  plain: "idle",
};

/**
 * An engine's row in the engine picker when its host is not ready: in place of its models, in the same slot. It is not a
 * model, so nothing in it can be picked, and Try again, Update Orbyn, Sign in again and Check again are its only live parts.
 */
export function PickerGapRow({ gap, host, showChip = true }: { gap: Gap; host: HostRow | null; showChip?: boolean }) {
  const chip = gap.chip;
  return (
    <div className="eh-gap" data-gap={gap.kind}>
      <span className="eh-gap-text">
        <b>{gap.title}</b>
        <small>{gap.sentence}</small>
      </span>
      <span className="eh-gap-end">
        {showChip ? <StatusPill tone={STATUS_TONE[chip.tone]} label={chip.label} /> : null}
        <GapButton gap={gap} host={host} />
      </span>
    </div>
  );
}

/**
 * What the composer says and does while an engine's host is unavailable.
 */
export function useHostLine(engineId: string | null, engineName: string, instanceOf?: string | null): { line: HostLine | null; sendBlocked: boolean } {
  const host = useHostFor(instanceOf ?? engineId);
  if (!host) return { line: null, sendBlocked: false };
  if (host.state !== "cant_start") return { line: null, sendBlocked: false };
  return { line: { host, engineName: plain(engineName, 60) }, sendBlocked: cannotSend(host) };
}

export interface HostLine { host: HostRow; engineName: string }

/**
 * The line above the composer while a host is down: it says the engine can't send and offers Restart engine host.
 * It stays until the host is back, and the message the person typed stays in the box.
 */
export function ComposerHostLine({ line }: { line: HostLine }) {
  const { host, engineName } = line;
  const once = useOnce(() => engineHostApi().retry(host.id));
  const last = host.last_error ? ` Last error: ${plain(host.last_error.message, 200).replace(/\.$/, "")}.` : "";
  const text = `${engineName} can’t send: its engine host is unavailable and ${engineName} has no other way to run here.${last}`;
  return (
    <div className="eh-line" role="alert" data-send="off">
      <CircleAlert size={16} strokeWidth={1.5} aria-hidden />
      <span>{text}{once.error ? ` ${once.error}` : ""}</span>
      {hostWritable() ? <Button small busy={once.busy} onClick={once.click}>Restart engine host</Button> : null}
    </div>
  );
}
