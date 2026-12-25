import { useSyncExternalStore, type DragEvent } from "react";

/** Only the mounted Explorer can offer a file. The transfer carries no path or editor contents. */
export const format = "application/x-orbyn-checkout-move";
const DEFAULT_DROP_HINT = "Drop to attach to Chat";

interface DropOffer {
  token: string;
  label: string;
  valid(): boolean;
  accept(): void;
}

export interface ChatDropHint {
  active: boolean;
  label: string;
}

const IDLE_HINT: ChatDropHint = { active: false, label: "" };
let offer: DropOffer | undefined;
let snapshot: ChatDropHint = IDLE_HINT;
const listeners = new Set<() => void>();

function updateHint() {
  const next = offer ? { active: true, label: offer.label } : IDLE_HINT;
  if (next.active === snapshot.active && next.label === snapshot.label) return;
  snapshot = next;
  for (const listener of listeners) listener();
}

export function offerToChat(
  token: string,
  valid: () => boolean,
  accept: () => void,
  label = DEFAULT_DROP_HINT,
) {
  offer = { token, label, valid, accept };
  updateHint();
  return () => {
    if (offer?.token === token) {
      offer = undefined;
      updateHint();
    }
  };
}

export function activeChatDropHint(): ChatDropHint {
  return snapshot;
}

export function subscribeChatDropOffer(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Reactive drop-target hint for Chat mode switchers and docked Chat surfaces (IDE-P08 / IDE-P09). */
export function useChatDropOffer(): ChatDropHint {
  return useSyncExternalStore(subscribeChatDropOffer, activeChatDropHint, () => IDLE_HINT);
}

export function chatDrop(event: DragEvent) {
  const drag = offer;
  const transfer = event.dataTransfer;
  if (!drag?.valid() || !transfer.types.includes(format) || transfer.types.includes("Files")) return;
  event.preventDefault();
  if (event.type === "dragover") transfer.dropEffect = "copy";
  if (event.type === "drop" && transfer.getData(format) === drag.token) {
    offer = undefined;
    updateHint();
    drag.accept();
  }
}
