import { useState, type RefObject } from "react";
import type { Thread } from "../../../../api/types";
import { useUi, type StashedPrompt } from "../../../../product/state/ui";

const compactStashText = (text: string) => text.trim().replace(/\s+/g, " ");

function commonPrefixLength(a: string, b: string): number {
  const limit = Math.min(a.length, b.length);
  let idx = 0;
  while (idx < limit && a[idx] === b[idx]) idx += 1;
  return idx;
}

/** Builds unique accessible Delete labels even when stashes share long prefixes or identical text. */
export function stashDeleteLabels(entries: readonly StashedPrompt[]): string[] {
  const normalized = entries.map((entry) => compactStashText(entry.text));
  const bases = normalized.map((compact) => {
    if (!compact) return "Delete stash";
    if (compact.length <= 48) return `Delete stash: ${compact}`;
    return `Delete stash: ${compact.slice(0, 22)}…${compact.slice(-24)}`;
  });

  const groups = new Map<string, number[]>();
  bases.forEach((label, index) => {
    const list = groups.get(label) ?? [];
    list.push(index);
    groups.set(label, list);
  });

  const refined = [...bases];
  for (const indices of groups.values()) {
    if (indices.length < 2) continue;
    for (const index of indices) {
      const compact = normalized[index]!;
      if (!compact) continue;
      let maxLcp = 0;
      for (const peer of indices) {
        if (peer === index) continue;
        const peerText = normalized[peer]!;
        if (peerText !== compact) maxLcp = Math.max(maxLcp, commonPrefixLength(compact, peerText));
      }
      if (maxLcp > 0 && maxLcp < compact.length) {
        const head = compact.slice(0, 18);
        const start = Math.max(18, maxLcp - 6);
        const diff = compact.slice(start, start + 24);
        const tail = start + 24 < compact.length ? "…" : "";
        refined[index] = `Delete stash: ${head}…${diff}${tail}`;
      }
    }
  }

  const counts = new Map<string, number>();
  for (const label of refined) counts.set(label, (counts.get(label) ?? 0) + 1);
  const seen = new Map<string, number>();
  return refined.map((label) => {
    const total = counts.get(label) ?? 1;
    if (total <= 1) return label;
    const num = (seen.get(label) ?? 0) + 1;
    seen.set(label, num);
    return `${label} (${num} of ${total})`;
  });
}

/** Parks the draft for later and brings a parked one back. */
export function useStash({
  thread,
  draft,
  stashes,
  field,
  setDraft,
}: {
  thread: Thread;
  draft: string;
  stashes: StashedPrompt[];
  field: RefObject<HTMLTextAreaElement | null>;
  setDraft(threadId: string, text: string): void;
}) {
  const [stashOpen, setStashOpen] = useState(false);

  const stash = () => {
    const stored = useUi.getState().stashes;
    const list = stored[thread.id] ?? [];
    const { setPrefs: save } = useUi.getState();
    if (draft.trim()) {
      const entry = { id: crypto.randomUUID(), text: draft, at: new Date().toISOString() };
      save({ stashes: { ...stored, [thread.id]: [entry, ...list] } });
      setDraft(thread.id, "");
      useUi.getState().pushToast("Prompt stashed");
    } else if (list.length === 1 && list[0]) {
      restoreStash(list[0].id);
    } else if (list.length > 1) {
      setStashOpen(true);
    }
  };

  const dropStash = (id: string) => {
    const stored = useUi.getState().stashes;
    const list = stored[thread.id] ?? stashes;
    const removedIndex = list.findIndex((entry) => entry.id === id);
    const removed = removedIndex >= 0 ? list[removedIndex] : undefined;
    if (!removed) return;
    useUi.getState().setPrefs({
      stashes: { ...stored, [thread.id]: list.filter((entry) => entry.id !== id) },
    });
    useUi.getState().pushToast("Stash deleted", undefined, {
      label: "Undo",
      run: () => {
        const currentStored = useUi.getState().stashes;
        const currentList = currentStored[thread.id] ?? [];
        if (currentList.some((entry) => entry.id === removed.id)) return;
        const nextList = [...currentList];
        nextList.splice(Math.min(removedIndex, nextList.length), 0, removed);
        useUi.getState().setPrefs({ stashes: { ...currentStored, [thread.id]: nextList } });
      },
    });
  };

  const restoreStash = (id: string) => {
    const stored = useUi.getState().stashes;
    const list = stored[thread.id] ?? stashes;
    const entry = list.find((candidate) => candidate.id === id);
    if (!entry) return;
    const remaining = list.filter((candidate) => candidate.id !== id);
    const drafts = useUi.getState().drafts;
    const currentDraft = thread.id in drafts ? (drafts[thread.id] ?? "") : draft;
    if (currentDraft.trim()) {
      const parked: StashedPrompt = {
        id: crypto.randomUUID(),
        text: currentDraft,
        at: new Date().toISOString(),
      };
      useUi.getState().setPrefs({
        stashes: { ...stored, [thread.id]: [parked, ...remaining] },
      });
      setDraft(thread.id, entry.text);
      useUi.getState().pushToast("Draft stashed and prompt restored");
    } else {
      useUi.getState().setPrefs({
        stashes: { ...stored, [thread.id]: remaining },
      });
      setDraft(thread.id, entry.text);
    }
    setStashOpen(false);
    field.current?.focus();
  };
  return { stashOpen, setStashOpen, stash, dropStash, restoreStash };
}
