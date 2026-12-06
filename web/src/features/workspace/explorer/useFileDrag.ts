import { useCallback, useEffect, useRef, useState, type DragEvent } from "react";
import type { Thread } from "../../../api/types";
import { canSendPersonKey } from "../../../api/personKey";
import { rpcWritesApi } from "../../../api/rpcWrites";
import { toFailure } from "../../../lib/useAsync";
import { usePrefersReducedMotion } from "../../../lib/useLayout";
import { useUi } from "../../../product/state/ui";
import { fileKeyOf, folderKeyOf, mutateRepoId, renameTargets } from "./fileOpsModel";
import { retargetFileTabs } from "./fileOpsTabs";
import { FILE_MOVE_TYPE, moveSourceOf, moveTargetOf, planMove, type MoveSource } from "./fileDragModel";
import { retargetMovedFolder } from "./fileDragTabs";
import type { Row } from "./model";
import { useExplorer } from "./store";

/** A name that gives way in the middle in the drag image, as the row does: its ending tells two files apart. */
function dragImageOf(name: string): HTMLElement {
  const ghost = document.createElement("div");
  ghost.className = "x2drag-ghost";
  ghost.setAttribute("aria-hidden", "true");
  const cut = name.length > 10 ? name.length - 7 : name.length;
  const head = document.createElement("span");
  head.className = "x2drag-head";
  head.textContent = name.slice(0, cut);
  const tail = document.createElement("span");
  tail.className = "x2drag-tail";
  tail.textContent = name.slice(cut);
  ghost.append(head, tail);
  return ghost;
}

/** The row under a drag event, from the one flat list the tree draws. */
function rowUnder(target: EventTarget | null, rows: readonly Row[]): Row | null {
  const element = target instanceof Element ? target.closest<HTMLElement>("[data-key]") : null;
  const key = element?.dataset.key;
  return key ? (rows.find((row) => row.key === key) ?? null) : null;
}

export interface FileDrag {
  /** The drag state every row reads: only the item being moved is dimmed. */
  movingKey: string | null;
  /** The valid target under the pointer, drawn as the selected row with a ring. */
  dropKey: string | null;
  reduced: boolean;
  /** Whether this row can start a move drag: a file or folder of the open thread's own checkout. */
  moveFor(row: Row): boolean;
  start(event: DragEvent<HTMLDivElement>, rowKey: string): void;
  end(): void;
  over(event: DragEvent<HTMLDivElement>): void;
  leave(event: DragEvent<HTMLDivElement>): void;
  drop(event: DragEvent<HTMLDivElement>): void;
  /** The pointer that pressed the row: a touch never starts a drag. */
  pointerType(type: string): void;
}

/**
 * Drag a file or folder of the open thread's own checkout onto a folder of that checkout, or onto its root row, to move
 * it. The browser's drag API carries the move under its own private type, so the composer never accepts it as a mention;
 * the drag image is the row's name alone. While the request is out the source is dimmed and no drag starts. Escape
 * cancels before the drop, and a refusal is a toast with the service's own sentence.
 */
export function useFileDrag({
  rows,
  thread,
  focusByKey,
}: {
  rows: readonly Row[];
  thread: Thread | null;
  focusByKey(key: string): void;
}): FileDrag {
  const [dragging, setDragging] = useState<MoveSource | null>(null);
  const [dropKey, setDropKey] = useState<string | null>(null);
  const [movingKey, setMovingKey] = useState<string | null>(null);
  const pointer = useRef<string | null>(null);
  const cancelled = useRef(false);
  const source = useRef<MoveSource | null>(null);
  const reduced = usePrefersReducedMotion();
  const writeable = canSendPersonKey() && thread !== null;

  const clear = () => {
    source.current = null;
    setDragging(null);
    setDropKey(null);
  };

  useEffect(() => {
    if (!dragging) return;
    const onKey = (event: Event) => {
      if ((event as KeyboardEvent).key !== "Escape") return;
      event.preventDefault();
      cancelled.current = true;
      clear();
    };
    // Capture, so an open rename field's own Escape does not also see the drag: the drag wins while it is out.
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [dragging]);

  /** The source row's level, and the target's when it is another, are read again; a move changes both. */
  const reload = async (sourceFolder: MoveSource["folder"], targetFolder: MoveSource["folder"]): Promise<void> => {
    const store = useExplorer.getState();
    const load = async (place: MoveSource["folder"]) => {
      if (place.kind === "worktree") await store.loadLevel(place.projectId, place.worktree!.id, place.levelPath, { refresh: true });
      else await store.loadRepoLevel(place.projectId, place.checkout!.threadId, place.checkout!.readRepoId, place.levelPath, { refresh: true });
    };
    await load(sourceFolder);
    const same = sourceFolder.kind === targetFolder.kind
      && sourceFolder.levelPath === targetFolder.levelPath
      && (sourceFolder.worktree?.id ?? "") === (targetFolder.worktree?.id ?? "")
      && (sourceFolder.checkout?.repoId ?? "") === (targetFolder.checkout?.repoId ?? "");
    if (!same) await load(targetFolder);
  };

  /** The folder that received the item is unfolded after the drop, so its new row is drawn; nothing opens during the drag. */
  const openTarget = (target: MoveSource["folder"]) => {
    if (target.levelPath === "") return;
    const state = useUi.getState();
    if (state.explorerOpen[target.parentKey] === true) return;
    state.setPrefs({ explorerOpen: { ...state.explorerOpen, [target.parentKey]: true } });
  };

  const run = async (item: MoveSource, target: MoveSource["folder"], destination: string, nextPath: string) => {
    if (!thread) return;
    setMovingKey(item.rowKey);
    try {
      await rpcWritesApi.mutateFile(thread.id, { action: "move", path: item.opPath, destination }, mutateRepoId(item.folder));
    } catch (failure) {
      useUi.getState().pushToast(`Couldn’t move it. ${toFailure(failure).message}`);
      setMovingKey(null);
      return;
    }
    if (item.isFolder) retargetMovedFolder(item.folder, thread.cwd, item.path, nextPath);
    else retargetFileTabs(renameTargets(item.folder, thread.cwd, item.path, nextPath));
    await reload(item.folder, target);
    openTarget(target);
    focusByKey(item.isFolder ? folderKeyOf(target, nextPath) : fileKeyOf(target, nextPath));
    setMovingKey(null);
  };

  const start = (event: DragEvent<HTMLDivElement>, rowKey: string) => {
    if (!writeable || movingKey !== null || pointer.current === "touch") return;
    const row = rows.find((one) => one.key === rowKey);
    const item = row ? moveSourceOf(row, thread) : null;
    if (!item) return;
    const data = event.dataTransfer;
    if (!data) return;
    data.setData(FILE_MOVE_TYPE, JSON.stringify({ path: item.opPath, kind: item.isFolder ? "folder" : "file" }));
    // The browser takes the name alone as the image; jsdom has no drag image, so the element is only a stand-in there.
    const ghost = dragImageOf(item.name);
    document.body.append(ghost);
    try {
      if (typeof data.setDragImage === "function") data.setDragImage(ghost, 6, 10);
    } finally {
      setTimeout(() => ghost.remove(), 0);
    }
    cancelled.current = false;
    source.current = item;
    setDropKey(null);
    setDragging(item);
  };

  const end = useCallback(() => {
    cancelled.current = false;
    source.current = null;
    setDragging(null);
    setDropKey(null);
  }, []);

  const over = (event: DragEvent<HTMLDivElement>) => {
    const item = source.current;
    if (!item || movingKey !== null) return;
    const row = rowUnder(event.target, rows);
    const target = row ? moveTargetOf(row, thread, rows) : null;
    const plan = target ? planMove(item, target) : null;
    if (!target || !plan) {
      if (dropKey !== null) setDropKey(null);
      return;
    }
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
    if (dropKey !== target.rowKey) setDropKey(target.rowKey);
  };

  const leave = (event: DragEvent<HTMLDivElement>) => {
    const into = event.relatedTarget;
    if (into instanceof Node && event.currentTarget.contains(into)) return;
    setDropKey(null);
  };

  const drop = (event: DragEvent<HTMLDivElement>) => {
    const item = source.current;
    if (!item || movingKey !== null) return;
    event.preventDefault();
    const row = rowUnder(event.target, rows);
    const target = row ? moveTargetOf(row, thread, rows) : null;
    const plan = target ? planMove(item, target) : null;
    clear();
    if (!target || !plan || cancelled.current) return;
    void run(item, target.folder, plan.destination, plan.nextPath);
  };

  const moveFor = (row: Row) => writeable && movingKey === null && moveSourceOf(row, thread) !== null;

  return {
    movingKey,
    dropKey,
    reduced,
    moveFor,
    start,
    end,
    over,
    leave,
    drop,
    pointerType: (type) => {
      pointer.current = type;
    },
  };
}
