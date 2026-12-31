import { bridge } from "../../../api/bridge";
import { useUi } from "../../../product/state/ui";

const types = new Map(Object.entries({
  png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp", gif: "image/gif",
  heic: "image/heic", heif: "image/heif", avif: "image/avif", pdf: "application/pdf", txt: "text/plain",
}));

function decode(entry: unknown): File {
  if (!entry || typeof entry !== "object" || !("name" in entry) || typeof entry.name !== "string"
    || !("data" in entry) || typeof entry.data !== "string") throw new Error("Invalid dropped file");
  const type = types.get(entry.name.split(".").pop()?.toLowerCase() ?? "") ?? "";
  const raw = atob(entry.data);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
  return new File([bytes], entry.name, { type });
}

/** Only the shell can redeem the one-use drop. Never ask it to open a path from the page. */
export function listenChatDrop(target: () => Element | undefined, show: (count: number) => void, attach: (files: File[]) => void) {
  const controller = new AbortController();
  const { signal } = controller;
  const hide = () => show(0);
  window.addEventListener("orbyn:chat-drag", (event) => {
    const count = (event as CustomEvent).detail?.count;
    show(Number.isSafeInteger(count) && count > 0 && target() ? count : 0);
  }, { signal });
  window.addEventListener("keydown", (event) => { if (event.key === "Escape") hide(); }, { signal });
  window.addEventListener("orbyn:native-file-drop", async (event) => {
    hide();
    const dropId = (event as CustomEvent).detail?.dropId;
    const box = target();
    if (!box || typeof dropId !== "string" || !dropId) return;
    const destination = box.getAttribute("data-chat-drop");
    const href = location.href;
    const current = () => !signal.aborted && location.href === href && box === target()
      && box.getAttribute("data-chat-drop") === destination;
    try {
      const result = await bridge()?.invoke?.("take_chat_drop", { dropId });
      if (!current()) return;
      if (!Array.isArray(result) || !result.length) throw new Error("Missing dropped files");
      attach(result.map(decode));
    } catch (error) {
      if (current()) useUi.getState().pushToast(error === "folder" ? "Folders can’t be attached."
        : error === "too_large" ? "Drop up to 16 MB of files at a time." : "Couldn’t attach the dropped files.", "failed");
    }
  }, { signal });
  return () => controller.abort();
}
