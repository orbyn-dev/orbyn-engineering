import type { SnapShotDraft } from "../../snapshot";
import { withoutAccessibleText } from "../../snapshot";
import type { PointChatAction as Action, PointChatView as View } from "../model";

type Audience = View["destinations"][number] & {
  id: string; kind: "solo" | "new" | "channel" | "bot"; preferred: boolean; threadId?: string;
};
type Attempt<R> = {
  send(isCurrent: () => boolean): Promise<R>;
  readonly uncertain: boolean;
  /** A retry that retains only the reviewed request, never files or previews. */
  detachReplay?(): Attempt<R> | undefined;
};
type Bounds = { x: number; y: number; width: number; height: number };
type Picked = SnapShotDraft & { selection?: Bounds & { key: string; toggle: boolean } };
type Operation = { kind: "show"; anchor?: Bounds } | { kind: "hide" }
  | { kind: "close"; reveal: boolean } | { kind: "update"; view: View };

// Placement and toggle keys never cross the panel, draft or delivery boundary.
function forComposer({ captureId, file, name, preview, source }: Picked): SnapShotDraft {
  return { captureId, file, name, preview, source };
}
export interface Ports<D extends Audience, R> {
  destinations(): Promise<D[]>;
  pick(): Promise<SnapShotDraft | null>;
  panel(op: Operation): Promise<void>;
  prepare(d: D, question: string, shots: SnapShotDraft[], includeText: boolean, current: () => boolean): Attempt<R>;
  receiptStatus(receipt: R): "Sent" | "Queued" | "Unconfirmed";
  watch(receipt: R, signal: AbortSignal): Promise<{ phase: "reply" | "approval"; message: string; status?: View["status"] }>;
  open(receipt: R): Promise<void>;
  draft(d: D, shots: SnapShotDraft[], question: string, current: () => boolean): Promise<void>;
  reveal(): void;
  setup(): void;
  ended(): void;
  unavailable(...fallback: [] | [transfer: () => Promise<void>, destination: string]): void;
  deliveryInterrupted(confirmed: boolean): void;
  textAllowed(): boolean;
  appearance(): Pick<View, "theme" | "reducedMotion">;
}

const limit = 5;
const lifetime = 5 * 60_000;
const mb = 1024 * 1024;
const release = (draft: SnapShotDraft) => URL.revokeObjectURL(draft.preview);
function image(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error("Couldn’t preview the selection. Try again."));
    reader.readAsDataURL(file);
  });
}

/** One session pins the destination list, even if the workspace changes underneath it. */
export function createSession<D extends Audience, R>(ports: Ports<D, R>) {
  let alive = true, ready = false, busy = false, picking = false, visible = false;
  let revision = 0, started = false, fallback = false, frame = 0;
  let submitted = false;
  let watching: AbortController | undefined;
  let routes: D[] = [];
  let shots: Picked[] = [];
  let activeId: string | undefined;
  let retry: Attempt<R> | undefined, receipt: R | undefined;
  let detached = false, attemptIncludesText = false, textRevoked = false;
  let warning: number | undefined, timeout: number | undefined;
  let view: View = { phase: "edit", picks: [], destinations: [], selected: -1 };
  const current = () => alive;

  function releaseAll() {
    clearTimeout(warning);
    clearTimeout(timeout);
    shots.forEach(release);
    shots = [];
    activeId = undefined;
    retry = undefined;
    detached = false;
    view = { ...view, picks: [], includeText: false, expiring: false };
    revision++;
  }
  async function finish(reveal = false) {
    if (!alive) return;
    alive = false;
    watching?.abort();
    releaseAll();
    const confirmed = receipt !== undefined;
    receipt = undefined;
    view = { phase: "expired", picks: [], destinations: [], selected: -1 };
    try {
      if (!fallback) await ports.panel({ kind: "close", reveal });
    } catch {
      if (reveal) {
        if (submitted) ports.deliveryInterrupted(confirmed);
        else ports.reveal();
      }
    } finally {
      ports.ended();
    }
  }
  // A failed panel no longer owns any actions. Keep only the pinned draft
  // inputs until the original deadline, never a new five-minute window.
  function panelFailed() {
    if (!alive || fallback) return;
    fallback = true;
    visible = false;
    clearTimeout(warning);
    view = { ...view, picks: [], prompt: "" };
    void ports.panel({ kind: "close", reveal: true }).catch(() => {});
    const dest = routes[view.selected];
    if (submitted) {
      const confirmed = receipt !== undefined;
      void finish();
      ports.deliveryInterrupted(confirmed);
      return;
    }
    if (busy || picking || view.phase !== "edit" || !shots.length || !dest?.threadId || dest.reason ||
        (dest.kind !== "solo" && dest.kind !== "channel")) {
      void finish();
      ports.unavailable();
      return;
    }
    const ticket = revision;
    const valid = () => current() && ticket === revision &&
      (!view.includeText || (!textRevoked && ports.textAllowed()));
    ports.unavailable(async () => {
      if (!alive || busy) return;
      busy = true;
      try {
        if (!valid()) throw new Error("Selection expired");
        const matches = (await ports.destinations()).filter((d) => d.id === dest.id);
        const target = matches[0];
        if (!valid() || matches.length !== 1 || !target || target.reason ||
            target.kind !== dest.kind || target.threadId !== dest.threadId) {
          throw new Error("Destination changed");
        }
        await ports.draft(dest, shots.map(forComposer), "", valid);
      } catch {
        if (alive) {
          await finish();
          ports.unavailable();
        }
        return;
      }
      await finish();
    }, dest.label);
  }
  function update(changes: Partial<View> = {}, clearSensitive = false) {
    view = { ...view, ...changes };
    if (!current() || fallback || !ready || !visible || (picking && !clearSensitive && view.phase !== "expired")) return;
    const target = routes[view.selected];
    const snapshot = { ...view, ...ports.appearance(), busy, canAdd: shots.length < limit,
      canDraft: !!target?.threadId && (target.kind === "solo" || target.kind === "channel") };
    const sentFrame = ++frame;
    void ports.panel({ kind: "update", view: snapshot }).catch(() => {
      if (sentFrame === frame) panelFailed();
    });
    view.confirm = false;
  }
  const acknowledged = (result: R) => ({ phase: "reply", status: ports.receiptStatus(result), message: undefined } as const);
  const unknown = { phase: "reply", status: "Unconfirmed", message: "Delivery unconfirmed. Check the conversation before sending again." } as const;
  function forgetTextReplay() {
    releaseAll();
    update({ ...unknown, error: undefined, prompt: "" });
  }
  function unconfirmed(attempt: Attempt<R>, expired: boolean, alreadyDetached: boolean) {
    if (attemptIncludesText && textRevoked) return forgetTextReplay();
    retry = expired && !alreadyDetached ? attempt.detachReplay?.() : attempt;
    detached = expired;
    if (retry) update({ phase: "retry", error: "Delivery unconfirmed. Retry checks the same message." });
    else update(unknown);
  }
  function expire() {
    if (!current()) return;
    if (fallback) return void finish();
    const previous = retry, wasDetached = detached;
    releaseAll();
    watching?.abort();
    view = { ...view, prompt: "", error: undefined, message: undefined, confirm: false };
    if (previous) unconfirmed(previous, true, wasDetached);
    else if (receipt !== undefined && view.phase === "reply") update({ status: view.status ?? "Completed" });
    else if (receipt !== undefined) update(acknowledged(receipt));
    else if (view.phase === "reply") update(unknown);
    else update({ phase: "expired" });
  }
  function schedule() {
    clearTimeout(warning);
    clearTimeout(timeout);
    warning = window.setTimeout(() => update({ expiring: true }), lifetime - 60_000);
    timeout = window.setTimeout(expire, lifetime);
  }
  async function show() {
    if (!current() || picking || fallback) return;
    try {
      const selection = shots.find((shot) => shot.captureId === activeId)?.selection;
      if (selection) {
        const { x, y, width, height } = selection;
        await ports.panel({ kind: "show", anchor: { x, y, width, height } });
      } else await ports.panel({ kind: "show" });
      if (!current() || fallback) return;
      visible = true;
      update();
    } catch {
      panelFailed();
    }
  }
  function remove(index: number) {
    const removed = shots.splice(index, 1)[0];
    if (!removed) return;
    release(removed);
    if (activeId === removed.captureId) activeId = shots.at(-1)?.captureId;
    revision++;
    const picks = view.picks.filter((_, i) => i !== index);
    update({ picks, includeText: picks.some((p) => !!p.text), error: undefined });
  }
  async function pick(replace?: number) {
    if (picking || busy || !alive || (replace === undefined ? shots.length >= limit : !shots[replace])) return;
    const ticket = revision;
    picking = true;
    let draft: Picked | null = null;
    try {
      if (visible) await ports.panel({ kind: "hide" });
      if (!current() || revision !== ticket) return;
      draft = await ports.pick();
      if (!current() || revision !== ticket) return;
      if (!draft) {
        if (!visible) await finish();
        return;
      }
      const selection = draft.selection;
      if (selection?.toggle) {
        const previous = shots.findIndex((shot) => shot.selection?.key === selection.key);
        if (previous >= 0) return remove(previous);
        if (shots.length >= limit) throw new Error("Remove a selection before adding another.");
      }
      const idx = selection?.toggle ? shots.length : replace ?? shots.length;
      const bytes = shots.reduce((total, shot, i) => total + (i === idx ? 0 : shot.file.size), draft.file.size);
      if (draft.file.size > 10 * mb || bytes > 25 * mb) throw new Error("Select a smaller area or remove another selection.");
      const pixels = await image(draft.file);
      if (!current() || revision !== ticket) return;
      if (textRevoked || !ports.textAllowed()) draft.source = withoutAccessibleText(draft.source);
      if (shots[idx]) release(shots[idx]);
      shots[idx] = draft;
      activeId = draft.captureId;
      const { app_name, window_title, accessible_text } = draft.source;
      const picks = view.picks.slice();
      picks[idx] = { label: window_title || app_name, image: pixels, text: accessible_text };
      draft = null;
      if (shots.length === 1) schedule();
      revision++;
      update({ phase: "edit", prompt: view.phase === "expired" ? undefined : view.prompt, picks, includeText: picks.some((p) => !!p.text), error: undefined });
    } catch (error) {
      if (ticket === revision) update({ error: error instanceof Error ? error.message : "Couldn’t select that area." });
    } finally {
      if (draft) release(draft);
      picking = false;
      if (current()) await show();
    }
  }
  async function start() {
    if (started || !current()) return;
    started = true;
    const ticket = revision;
    busy = true;
    try {
      routes = (await ports.destinations()).map((d) => ({ ...d }));
      view.destinations = routes.map(({ label, notice, reason }) => ({ label, notice, reason }));
      view.selected = routes.findIndex((d) => d.preferred && !d.reason && d.kind === "solo");
    } catch { /* Keep the destination unavailable until a fresh start. */ }
    busy = false;
    if (!current()) return;
    if (ticket !== revision) return show();
    if (!routes.length) {
      update({ error: "Open or create a project in Orbyn, then try again." });
      return show();
    }
    await pick();
  }
  async function sendOrDraft(action: Action) {
    const dest = routes[view.selected];
    if (!dest || dest.reason || busy || picking || (action.kind === "retry" ? !retry : !shots.length)) return;
    let attempt: Attempt<R> | undefined;
    const wasDetached = detached;
    const ticket = revision;
    if (action.kind !== "retry") attemptIncludesText = !!view.includeText;
    const includesText = attemptIncludesText;
    const unchanged = () => current() && ticket === revision && !(includesText && textRevoked);
    busy = true;
    update({ error: undefined });
    try {
      if (action.kind === "draft") {
        if (!dest.threadId || (dest.kind !== "solo" && dest.kind !== "channel")) return;
        await ports.draft(dest, shots.map(forComposer), action.prompt, unchanged);
        if (!unchanged()) return;
        await finish(true);
        return;
      }
      if (action.kind === "send") {
        if (!action.prompt.trim()) return;
        view.prompt = action.prompt;
        attempt = ports.prepare(dest, action.prompt, shots.map(forComposer), !!view.includeText, unchanged);
      } else {
        attempt = retry;
        retry = undefined;
        detached = false;
      }
      if (!attempt) return;
      submitted = true;
      const result = await attempt.send(unchanged);
      attempt = undefined;
      if (!current()) return;
      receipt = result;
      const expired = !unchanged() || wasDetached;
      releaseAll();
      if (expired) return update(acknowledged(result));
      busy = false;
      update({ phase: "working", error: undefined });
      watching = new AbortController();
      const progress = await ports.watch(result, watching.signal).catch(() => acknowledged(result));
      if (current() && !watching.signal.aborted) update(progress);
    } catch {
      if (!current()) return;
      if (attempt && !attempt.uncertain && !wasDetached) submitted = false;
      if (attempt?.uncertain) unconfirmed(attempt, !unchanged() || wasDetached, wasDetached);
      else if (ticket !== revision || wasDetached) update({ phase: "expired", error: undefined });
      else update({ phase: "edit", error: action.kind === "draft" ? "Couldn’t attach to that draft. Your selection is still here."
        : "Couldn’t send. Check the conversation and its image support, then try again." });
    } finally {
      busy = false;
      if (current()) update();
    }
  }
  async function act(action: Action) {
    if (!current()) return;
    if (fallback) {
      if (action.kind === "discard" || (action.kind === "text" && !action.enabled)) await finish();
      return;
    }
    if (action.kind === "ready") { ready = true; return update(); }
    if (action.kind === "discard") return finish();
    if (action.kind === "cancel") {
      const hasUnsentRetry = view.phase === "retry" && (Boolean(view.prompt?.trim()) || shots.length > 0 || view.picks.length > 0);
      if (view.phase === "edit" || view.phase === "expired" || hasUnsentRetry) return update({ confirm: true });
      return finish();
    }
    if (action.kind === "open_settings") { ports.setup(); return finish(true); }
    if (action.kind === "open_thread") {
      if (receipt === undefined) {
        if (!routes.length && !busy) return finish(true);
        if (view.phase === "retry" || view.phase === "reply") ports.reveal();
        return update();
      }
      try { await ports.open(receipt); await finish(true); }
      catch { update({ message: "Couldn’t open the conversation. Try again." }); }
      return;
    }
    // Preference revocation is effective immediately, even while the picker or
    // an upload is pending. Re-enabling the preference cannot restore this text.
    if (action.kind === "text" && !action.enabled) {
      textRevoked = true;
      if (retry && attemptIncludesText) return forgetTextReplay();
      shots = shots.map((shot) => ({ ...shot, source: withoutAccessibleText(shot.source) }));
      return update({ picks: view.picks.map(({ label, image }) => ({ label, image })), includeText: false }, true);
    }
    if (busy || picking) return;
    if (action.kind === "collapse" || action.kind === "expand") return update({ collapsed: action.kind === "collapse" });
    if (action.kind === "retry" && view.phase === "retry") return sendOrDraft(action);
    if (action.kind === "add" && ["edit", "expired"].includes(view.phase)) return pick();
    if (view.phase !== "edit") return;
    if (action.kind === "replace") return pick(action.index);
    if (action.kind === "send" || action.kind === "draft") return sendOrDraft(action);
    if (action.kind === "choose" && routes[action.index] && !routes[action.index]?.reason) {
      revision++;
      return update({ selected: action.index, error: undefined });
    }
    if (action.kind === "remove" && shots[action.index]) return remove(action.index);
  }
  return { start, act, fallbackPending: () => alive && fallback, show: async () => { if (visible) await show(); }, expire, finish };
}
