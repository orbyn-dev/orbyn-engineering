import { useEffect, useRef, useState, type DragEvent } from "react";
import { useStore } from "zustand";
import { nameOf, type CodeSession } from "../session/codeSession";

import { format, offerToChat } from "./chatDrop";
import type { FileHandoff } from "./useFileHandoff";

export type Move = { path: string; directory: boolean; destination: string };
type Source = Omit<Move, "destination"> & {
  session: CodeSession; version: number; token: string; element: HTMLElement;
};

/** A drag belongs to this mounted Explorer and one tree revision. Never accept a path from the transfer. */
export function useExplorerDrag(session: CodeSession, disabled: boolean, move: (request: Move) => void, files?: FileHandoff) {
  const cancel = useRef<(() => void) | undefined>(undefined);
  const source = useRef<Source | null>(null);
  const [hover, setHover] = useState<string>();
  const version = useStore(session.store, state => state.version);
  function clear() {
    cancel.current?.();
    source.current = null;
    setHover(undefined);
  }
  useEffect(() => () => { cancel.current?.(); source.current = null; }, [session, version, disabled, files?.target]);

  function target(event: DragEvent, folder: string): Move | undefined {
    const item = source.current;
    if (!item || disabled || item.session !== session || item.version !== session.store.getState().version ||
        !item.element.isConnected || !event.dataTransfer.types.includes(format) || event.dataTransfer.types.includes("Files")) return;
    const { path, directory } = item;
    const destination = folder ? folder + "/" + nameOf(path) : nameOf(path);
    if (destination === path || folder === path || folder.startsWith(path + "/")) return;
    return { path, directory, destination };
  }

  return {
    hover,
    row(path: string, directory: boolean, unavailable = false) {
      const draggable = !!path && !disabled && !unavailable;
      return {
        draggable,
        onDragStart(event: DragEvent) {
          clear();
          if (!draggable) { event.preventDefault(); return; }
          const token = crypto.randomUUID();
          source.current = { path, directory, session, version, token, element: event.currentTarget as HTMLElement };
          const share = !directory && files?.target;
          if (share && files) {
            cancel.current = offerToChat(token, () => source.current?.token === token &&
              source.current.element.isConnected && session.store.getState().version === version,
              () => { clear(); files.attach(path); });
          }
          event.dataTransfer.effectAllowed = share ? "copyMove" : "move";
          event.dataTransfer.setData(format, token);
        },
        onDragEnd: clear,
        onDragOver(event: DragEvent) {
          if (!directory || unavailable || !target(event, path)) return;
          event.preventDefault();
          event.dataTransfer.dropEffect = "move";
          setHover(path);
        },
        onDragLeave() { if (hover === path) setHover(undefined); },
        onDrop(event: DragEvent) {
          event.preventDefault();
          event.stopPropagation();
          const request = directory && !unavailable && target(event, path);
          const token = source.current?.token;
          clear();
          if (request && token && event.dataTransfer.getData(format) === token) move(request);
        },
      };
    },
  };
}
