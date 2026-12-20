import { useEffect } from "react";
import { create } from "zustand";
import { api } from "../../../api/client";

type Receipt = Awaited<ReturnType<typeof api.mcpAppContext>>;
const key = (receipt: Receipt) => JSON.stringify([receipt.render_id, receipt.note_id]);
interface Session {
  cards: number;
  revision: number;
  read?: Promise<void>;
  verified: boolean;
  reading?: Set<string>;
  writing?: Set<string>;
}

const sessions = new Map<string, Session>();
const notes = create<ReadonlyMap<string, Receipt>>(() => new Map());
const writes = new Map<string, Promise<void>>();

function publish(thread: string, receipt: Receipt | null) {
  const next = new Map(notes.getState());
  if (receipt) next.set(thread, receipt);
  else next.delete(thread);
  notes.setState(next, true);
}

// A response belongs to the group of mounted cards that requested it. Ignore
// responses overtaken by a write, a service change or the last card leaving.
function refresh(thread: string, session: Session) {
  const revision = ++session.revision;
  session.verified = false;
  const sent = session.reading = new Set<string>();
  session.read = api.pendingMcpAppContext(thread).then(({ pending }) => {
    if (sessions.get(thread) !== session || session.revision !== revision) return;
    session.verified = true;
    publish(thread, pending && !sent.has(key(pending)) ? pending : null);
  }).catch(() => {
    // A failed read proves nothing. Keep the last receipt for an exact retry.
  }).finally(() => {
    if (session.reading === sent) session.reading = undefined;
  });
}

export function useAppNote(thread: string | null, render?: string) {
  useEffect(() => {
    if (!thread || !render) return;
    const session = sessions.get(thread) ?? { cards: 0, revision: 0, verified: false };
    sessions.set(thread, session);
    if (++session.cards === 1) refresh(thread, session);
    return () => {
      if (--session.cards === 0) {
        sessions.delete(thread);
        publish(thread, null);
      }
    };
  }, [thread, render]);
  return notes((state) => {
    const note = thread && state.get(thread);
    return note && note.render_id === render ? note : null;
  });
}

export function reconnectAppNote(thread: string) {
  const session = sessions.get(thread);
  if (!session) return;
  publish(thread, null);
  refresh(thread, session);
}

function forget(thread: string, receipt: Receipt) {
  const current = notes.getState().get(thread);
  if (current?.render_id === receipt.render_id && current.note_id === receipt.note_id) publish(thread, null);
}

export function consumeAppNote(thread: string, value: unknown) {
  if (!value || typeof value !== "object" || !("render_id" in value) || !("note_id" in value)) return;
  const { render_id, note_id } = value;
  if (typeof render_id !== "string" || typeof note_id !== "string") return;
  // A turn can consume a receipt before either GET or PUT returns.
  const session = sessions.get(thread);
  session?.reading?.add(key({ render_id, note_id }));
  session?.writing?.add(key({ render_id, note_id }));
  forget(thread, { render_id, note_id });
}

// Serialize frame writes per thread. Receipt IDs are opaque across restarts.
export function updateAppNote(thread: string, render: string, text: string): Promise<void> {
  const session = sessions.get(thread);
  const write = async () => {
    if (!session || sessions.get(thread) !== session) throw new Error("App closed");
    const revision = session.revision;
    try {
      if (!text.trim()) {
        await session.read;
        const current = notes.getState().get(thread);
        if (sessions.get(thread) !== session || session.revision !== revision || !session.verified) {
          throw new Error("Couldn’t verify the pending app note");
        }
        if (current?.render_id !== render) return;
        await api.clearFrameContext(thread, render, current.note_id);
        consumeAppNote(thread, current);
      } else {
        const sent = session.writing = new Set<string>();
        const receipt = await api.mcpAppContext(thread, render, text);
        if (receipt?.render_id !== render || !receipt.note_id) throw new Error("Missing app note receipt");
        if (sessions.get(thread) === session && session.revision === revision) {
          session.revision++;
          session.verified = true;
          session.read = undefined;
          publish(thread, sent.has(key(receipt)) ? null : receipt);
          return;
        }
      }
      const active = sessions.get(thread);
      if (active && (active !== session || active.revision !== revision)) refresh(thread, active);
    } catch (error) {
      const active = sessions.get(thread);
      if (active) refresh(thread, active);
      throw error;
    } finally {
      session.writing = undefined;
    }
  };
  const pending = (writes.get(thread) ?? Promise.resolve()).then(write, write).finally(() => {
    if (writes.get(thread) === pending) writes.delete(thread);
  });
  writes.set(thread, pending);
  return pending;
}

export async function removeAppNote(thread: string, receipt: Receipt) {
  try {
    await api.clearMcpAppContext(thread, receipt.render_id, receipt.note_id);
    consumeAppNote(thread, receipt);
  } catch (error) {
    const session = sessions.get(thread);
    if (session) refresh(thread, session);
    throw error;
  }
}
