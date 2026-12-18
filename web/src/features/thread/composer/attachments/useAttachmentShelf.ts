import { useCallback, useState, type SetStateAction } from "react";
import { create } from "zustand";
import type { ShownAttachment } from "./AttachmentStrip";

const EMPTY: ShownAttachment[] = [];
// Main Chat unmounts in Code. Keep its unsent files in this window only. A late
// upload or send updates its original shelf even when another thread is open.
const useShelves = create(() => new Map<string, ShownAttachment[]>());

/** Test support: forget every in-window shelf so a simulated reload must hydrate from the draft store. */
export function clearAttachmentShelvesForTest(): void {
  useShelves.setState(new Map<string, ShownAttachment[]>(), true);
}

export function useAttachmentShelf(session?: string) {
  const [local, setLocal] = useState<ShownAttachment[]>([]);
  const saved = useShelves((shelves) => session ? shelves.get(session) ?? EMPTY : EMPTY);
  const update = useCallback((change: SetStateAction<ShownAttachment[]>) => {
    if (!session) return setLocal(change);
    const shelves = useShelves.getState();
    const previous = shelves.get(session) ?? EMPTY;
    const files = typeof change === "function" ? change(previous) : change;
    const next = new Map(shelves);
    if (files.length) next.set(session, files);
    else next.delete(session);
    useShelves.setState(next, true);
    for (const old of previous) {
      if (old.preview && !old.snapshot && !files.some((file) => file.preview === old.preview)) {
        URL.revokeObjectURL(old.preview);
      }
    }
  }, [session]);
  return [session ? saved : local, update] as const;
}
