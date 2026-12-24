import type { TimelineEntry } from "../../../product/timeline/timeline";

/** What find, shortcuts and pins need from a mounted transcript, since most rows aren't in the DOM. */
export interface TranscriptHandle {
  entries(): readonly TimelineEntry[];
  root(): HTMLElement | null;
  /** Brings a row into the DOM and into view; resolves with its element once mounted. */
  reveal(index: number, align: "start" | "center"): Promise<HTMLElement | null>;
  /** Scrolls to and highlights the visible row matching `messageId` (returns false if absent). */
  scrollToMessage?(messageId: string): boolean;
}

const handles = new Map<string, TranscriptHandle>();

export function registerTranscript(threadId: string, handle: TranscriptHandle): () => void {
  handles.set(threadId, handle);
  return () => {
    if (handles.get(threadId) === handle) handles.delete(threadId);
  };
}

export const transcriptFor = (threadId: string): TranscriptHandle | undefined => handles.get(threadId);
