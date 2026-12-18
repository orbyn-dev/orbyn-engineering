import { File as FileIcon, FileUp } from "lucide-react";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useLingering } from "../../../lib/lingering";
import { MOTION } from "../../../lib/motion";
import { isHistoricalRecord } from "../../../features/thread";
import { useDraftStore } from "../../../product/state/draftStore";
import { navigate, type Route } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import "./file-drop.css";

/** A browser sends `dragover` again every 50 ms or so while something is held, so silence this long means the drag is gone. */
const SILENT_MS = 1000;

const carriesFiles = (transfer: DataTransfer | null): transfer is DataTransfer =>
  Array.from(transfer?.types ?? []).includes("Files");

const dialogOpen = () => document.querySelector('dialog[open], [aria-modal="true"]') !== null;

/** A side chat, a crew or subagent record, and an archived thread draw no message box, so nothing there could take the file. */
function hasNoMessageBox(route: Route): boolean {
  if (route.name !== "thread") return false;
  const thread = useWorkspace.getState().threads[route.id];
  return isHistoricalRecord(thread) || Boolean(thread?.lifecycle?.archived_at);
}

const fileItems = (transfer: DataTransfer) => Array.from(transfer.items ?? []).filter((item) => item.kind === "file");

/** The dropped files, with folders set apart: a folder arrives looking like a file and cannot be read as one. */
function readDrop(transfer: DataTransfer): { files: File[]; folders: number } {
  const items = fileItems(transfer);
  if (items.length === 0) return { files: Array.from(transfer.files), folders: 0 };
  const files: File[] = [];
  let folders = 0;
  for (const item of items) {
    if (item.webkitGetAsEntry?.()?.isDirectory) folders += 1;
    else {
      const file = item.getAsFile();
      if (file) files.push(file);
    }
  }
  return { files, folders };
}

interface Flight {
  name: string;
  x: number;
  y: number;
  dx: number;
  dy: number;
}

/** From the pointer to the message box, or to where one is about to appear. */
function flightFrom(event: DragEvent, name: string): Flight {
  const box = (document.querySelector(".thread-main .composer-box") ?? document.querySelector(".composer-box"))?.getBoundingClientRect();
  const x = event.clientX || 0;
  const y = event.clientY || 0;
  const toX = box ? box.left + box.width / 2 : window.innerWidth / 2;
  const toY = box ? box.top + box.height / 2 : window.innerHeight * 0.75;
  return { name, x, y, dx: toX - x, dy: toY - y };
}

/**
 * A file dragged from the computer can be dropped anywhere in the window: on a thread it goes to that thread's message box,
 * elsewhere to the new thread's draft. Targets that already take files keep their drop: they cancel the event (or keep it to
 * themselves) before it reaches the window, and the frame steps aside.
 */
export function FileDrop({ route, draftShown }: { route: Route; /** The new thread's message box is on the page. */ draftShown: boolean }) {
  /** How many files are held over the window, or null when the frame is not asked for. */
  const [held, setHeld] = useState<number | null>(null);
  const [flight, setFlight] = useState<Flight | null>(null);
  const shown = useLingering(held !== null, MOTION.baseOut);
  const lastHeld = useRef(0);
  if (held !== null) lastHeld.current = held;
  const page = useRef({ route, draftShown });
  page.current = { route, draftShown };
  const title = useWorkspace((state) => (route.name === "thread" ? state.threads[route.id]?.title : undefined));

  useEffect(() => {
    /** A drag that began on the page, such as a picture, also says "Files". */
    let fromPage = false;
    let silent: ReturnType<typeof setTimeout> | undefined;
    let taken: ReturnType<typeof setTimeout> | undefined;
    const hide = () => {
      clearTimeout(silent);
      setHeld(null);
    };
    // A target that stops propagation never lets the window hear of the event again, so hearing it only on the way down
    // means the target has it. `settle` calls this off when the event does come back up.
    const watch = (event: DragEvent) => {
      if (!carriesFiles(event.dataTransfer)) return;
      clearTimeout(taken);
      taken = setTimeout(hide, 0);
    };
    /** Whether the window layer has this event; false when a target on the page already took it. */
    const settle = (event: DragEvent) => {
      clearTimeout(taken);
      if (!event.defaultPrevented) {
        // Always, or the browser opens the file in place of the app.
        event.preventDefault();
        return true;
      }
      hide();
      return false;
    };
    const over = (event: DragEvent) => {
      const transfer = event.dataTransfer;
      if (!carriesFiles(transfer) || !settle(event)) return;
      const blocked = fromPage || dialogOpen();
      transfer.dropEffect = blocked ? "none" : "copy";
      if (blocked || hasNoMessageBox(page.current.route)) return hide();
      clearTimeout(silent);
      silent = setTimeout(hide, SILENT_MS);
      setHeld(fileItems(transfer).length);
    };
    const drop = (event: DragEvent) => {
      const transfer = event.dataTransfer;
      if (!carriesFiles(transfer) || !settle(event)) return;
      hide();
      if (fromPage || dialogOpen()) return;
      const { route: at, draftShown: onDraft } = page.current;
      const { pushToast, welcomeStep } = useUi.getState();
      if (hasNoMessageBox(at)) {
        pushToast("This thread can’t take files.", "failed");
        return;
      }
      const { files, folders } = readDrop(transfer);
      if (folders > 0) pushToast("Folders can’t be attached.", "failed");
      const first = files[0];
      if (!first) return;
      setFlight(flightFrom(event, files.length > 1 ? `${files.length} files` : first.name));
      const drafts = useDraftStore.getState();
      if (at.name === "thread") return drafts.drop(at.id, files);
      drafts.setFiles([...drafts.files, ...files]);
      if (!onDraft || welcomeStep !== null) navigate({ name: "new", projectId: at.name === "project" ? at.projectId : null });
    };
    const leave = (event: DragEvent) => {
      // Nothing to go to: the drag left the window.
      if (!event.relatedTarget) hide();
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") hide();
    };
    const began = () => {
      fromPage = true;
    };
    // A drag sends no mouse moves, so one means the page's own drag is over, even if its source left without `dragend`.
    const ended = () => {
      fromPage = false;
    };
    const listening = new AbortController();
    const { signal } = listening;
    window.addEventListener("dragover", watch, { capture: true, signal });
    window.addEventListener("drop", watch, { capture: true, signal });
    window.addEventListener("dragover", over, { signal });
    window.addEventListener("drop", drop, { signal });
    window.addEventListener("dragleave", leave, { signal });
    window.addEventListener("keydown", escape, { capture: true, signal });
    window.addEventListener("dragstart", began, { capture: true, signal });
    window.addEventListener("dragend", ended, { capture: true, signal });
    window.addEventListener("mousemove", ended, { signal });
    return () => {
      listening.abort();
      clearTimeout(silent);
      clearTimeout(taken);
    };
  }, []);

  useEffect(() => {
    if (!flight) return;
    const timer = setTimeout(() => setFlight(null), MOTION.slow);
    return () => clearTimeout(timer);
  }, [flight]);

  const count = lastHeld.current;
  return (
    <>
      {shown ? (
        <div className="file-drop" data-closing={held === null || undefined}>
          <div className="file-drop-frame">
            <div className="file-drop-card" role="status">
              <FileUp size={26} className="file-drop-icon" aria-hidden />
              <strong className="file-drop-title">{route.name === "thread" ? `Attach to ${title ?? "this thread"}` : "Start a new thread"}</strong>
              {count > 0 ? <span className="file-drop-count">{count === 1 ? "1 file" : `${count} files`}</span> : null}
            </div>
          </div>
        </div>
      ) : null}
      {flight ? (
        <div
          className="file-drop-flight"
          aria-hidden
          style={{ left: flight.x, top: flight.y, "--fly-x": `${flight.dx}px`, "--fly-y": `${flight.dy}px` } as CSSProperties}
        >
          <FileIcon size={14} />
          <span>{flight.name}</span>
        </div>
      ) : null}
    </>
  );
}
