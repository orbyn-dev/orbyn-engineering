import { bridge } from "../../api/bridge";
import { isRecord } from "../../lib/storage";

/** Large IPC payloads can arrive after later inline messages on the same channel. */
export function pointChatChannel(receive: (message: unknown) => void) {
  const native = bridge();
  if (!native?.transformCallback || !native.invoke) return null;
  const pending = new Map<number, unknown>();
  let next = 0;
  let disposed = false;
  const id = native.transformCallback((frame) => {
    if (disposed || !isRecord(frame) || !("message" in frame)) return;
    const index = frame.index;
    if (typeof index !== "number" || !Number.isSafeInteger(index) || index < next) return;
    pending.set(index, frame.message);
    while (pending.has(next)) {
      const message = pending.get(next);
      pending.delete(next++);
      receive(message);
    }
  });
  return {
    id: `__CHANNEL__:${id}`,
    dispose() {
      if (disposed) return;
      disposed = true;
      pending.clear();
      native.unregisterCallback?.(id);
    },
  };
}
