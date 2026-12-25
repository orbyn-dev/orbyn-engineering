import { useEffect, useRef, useState, type DragEvent } from "react";
import { useStore } from "zustand";
import { nameOf, type CodeSession } from "../session/codeSession";

import { format, offerToChat } from "./chatDrop";
import type { FileHandoff } from "./useFileHandoff";

export const SPRING_LOAD_MS = 550;

export type Move = { path: string; directory: boolean; destination: string };
type Source = Omit<Move, "destination"> & {
  session: CodeSession; version: number; token: string; element: HTMLElement;
};

/** A drag belongs to this mounted Explorer and one tree revision. Never accept a path from the transfer. */
export function useExplorerDrag(session: CodeSession, disabled: boolean, move: (request: Move) => void, files?: FileHandoff) {
  const cancel = useRef<(() => void) | undefined>(undefined);
  const source = useRef<Source | null>(null);
  const hoverRef = useRef<string | undefined>(undefined);
  const springTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const springPath = useRef<string | undefined>(undefined);
  const [hover, setHoverState] = useState<string>();
  const version = useStore(session.store, (state) => state.version);

  function clearSpring() {
    if (springTimer.current !== undefined) {
      clearTimeout(springTimer.current);
      springTimer.current = undefined;
    }
    springPath.current = undefined;
  }

  function setHover(next: string | undefined) {
    hoverRef.current = next;
    setHoverState(next);
  }

  function clear() {
    clearSpring();
    cancel.current?.();
    source.current = null;
    setHover(undefined);
  }

  useEffect(() => () => {
    clearSpring();
    cancel.current?.();
    source.current = null;
  }, [session, version, disabled, files?.target]);

  function target(event: DragEvent, folder: string): Move | undefined {
    const item = source.current;
    if (!item || disabled || item.session !== session || item.version !== session.store.getState().version ||
        !item.element.isConnected || !event.dataTransfer.types.includes(format) || event.dataTransfer.types.includes("Files")) return;
    const { path, directory } = item;
    const destination = folder ? folder + "/" + nameOf(path) : nameOf(path);
    if (destination === path || folder === path || folder.startsWith(path + "/")) return;
    return { path, directory, destination };
  }

  function scheduleSpringLoad(folder: string) {
    if (!folder) {
      clearSpring();
      return;
    }
    if (springPath.current === folder) return;
    clearSpring();
    if (session.store.getState().expanded.includes(folder)) return;
    springPath.current = folder;
    springTimer.current = setTimeout(() => {
      springTimer.current = undefined;
      if (source.current && hoverRef.current === folder) {
        session.store.setState((state) =>
          state.expanded.includes(folder) ? state : { expanded: [...state.expanded, folder] },
        );
      }
      springPath.current = undefined;
    }, SPRING_LOAD_MS);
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
          scheduleSpringLoad(path);
        },
        onDragLeave(event: DragEvent) {
          if (event.currentTarget.contains(event.relatedTarget as Node | null)) return;
          if (hoverRef.current === path) {
            clearSpring();
            setHover(undefined);
          }
        },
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
