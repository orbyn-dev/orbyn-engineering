import type { DragEvent } from "react";

/** Only the mounted Explorer can offer a file. The transfer carries no path or editor contents. */
export const format = "application/x-orbyn-checkout-move";
let offer: { token: string; valid(): boolean; accept(): void } | undefined;

export function offerToChat(token: string, valid: () => boolean, accept: () => void) {
  offer = { token, valid, accept };
  return () => { if (offer?.token === token) offer = undefined; };
}

export function chatDrop(event: DragEvent) {
  const drag = offer;
  const transfer = event.dataTransfer;
  if (!drag?.valid() || !transfer.types.includes(format) || transfer.types.includes("Files")) return;
  event.preventDefault();
  if (event.type === "dragover") transfer.dropEffect = "copy";
  if (event.type === "drop" && transfer.getData(format) === drag.token) {
    offer = undefined;
    drag.accept();
  }
}
