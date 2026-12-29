import { useCallback, useEffect, useRef, useState, type SetStateAction } from "react";
import { create } from "zustand";
import { useUi } from "../../../../product/state/ui";
import { withoutAccessibleText } from "../../../snapshot";
import type { ShownAttachment } from "./AttachmentStrip";

const EMPTY: ShownAttachment[] = [];
// Main Chat unmounts in Code. Keep its unsent files in this window only. A late
// upload or send updates its original shelf even when another thread is open.
const useShelves = create(() => new Map<string, ShownAttachment[]>());

function stripText(file: ShownAttachment) {
  const shot = file.snapshot;
  return shot?.source.accessible_text === undefined ? file
    : { ...file, snapshot: { ...shot, source: withoutAccessibleText(shot.source) } };
}

// Replace revoked entries so pending sends fail their identity check, even on parked shelves.
useUi.subscribe((state, previous) => {
  if (state.snapshotIncludeAccessibility || !previous.snapshotIncludeAccessibility) return;
  const shelves = new Map(useShelves.getState());
  for (const [id, files] of shelves) shelves.set(id, files.map(stripText));
  useShelves.setState(shelves, true);
});

/** Test support: forget every in-window shelf so a simulated reload must hydrate from the draft store. */
export function clearAttachmentShelvesForTest(): void {
  useShelves.setState(new Map<string, ShownAttachment[]>(), true);
}

export function useAttachmentShelf(session?: string) {
  const [local, setLocal] = useState<ShownAttachment[]>([]);
  const localFiles = useRef<ShownAttachment[]>([]);
  useEffect(() => () => {
    for (const file of localFiles.current) {
      if (file.snapshot && file.preview) URL.revokeObjectURL(file.preview);
    }
    localFiles.current = [];
  }, []);
  const saved = useShelves((shelves) => session ? shelves.get(session) ?? EMPTY : EMPTY);
  const update = useCallback((change: SetStateAction<ShownAttachment[]>) => {
    if (!session) {
      localFiles.current = typeof change === "function" ? change(localFiles.current) : change;
      return setLocal(localFiles.current);
    }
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
  useEffect(() => {
    if (session) return;
    return useUi.subscribe((state, previous) => {
      if (!state.snapshotIncludeAccessibility && previous.snapshotIncludeAccessibility) {
        update((files) => files.map(stripText));
      }
    });
  }, [session, update]);
  const getAttachments = () => session ? useShelves.getState().get(session) ?? EMPTY : localFiles.current;
  return [session ? saved : local, update, getAttachments] as const;
}
