import { File as FileIcon, FileUp } from "lucide-react";
import { useEffect, useEffectEvent, useState, type CSSProperties } from "react";
import { useLingering } from "../../../lib/lingering";
import { MOTION } from "../../../lib/motion";
// eslint-disable-next-line architecture/boundaries -- keep the full thread screen lazy in the shell
import { isHistoricalRecord } from "../../../features/thread/crew/AskChief";
import { DRAFT_KEY, hasNewDraft, useDraftStore } from "../../../product/state/draftStore";
import { navigate, type Route } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { listenChatDrop } from "./native";
import "./file-drop.css";

const fileItems = (data: DataTransfer) => Array.from(data.items ?? []).filter((item) => item.kind === "file");
const fileCount = (count: number) => count === 1 ? "1 file" : `${count} files`;

function readDrop(data: DataTransfer) {
  const items = fileItems(data);
  if (!items.length) return Array.from(data.files);
  const files = items.filter((item) => !item.webkitGetAsEntry?.()?.isDirectory);
  if (files.length !== items.length) useUi.getState().pushToast("Folders can’t be attached.", "failed");
  return files.map((item) => item.getAsFile()).filter((file) => file !== null);
}

const visible = (selector: string) => Array.from(document.querySelectorAll(selector))
  .find((node) => !node.closest("[hidden], [inert]"));

function flightStyle({ clientX: left, clientY: top }: DragEvent) {
  const box = (visible(".thread-main .composer-box") ?? visible(".composer-box"))?.getBoundingClientRect();
  const x = box ? box.left + box.width / 2 : window.innerWidth / 2;
  const y = box ? box.top + box.height / 2 : window.innerHeight * 0.75;
  return { left, top, "--fly-x": `${x - left}px`, "--fly-y": `${y - top}px` } as CSSProperties;
}

export function FileDrop({ route, draftShown, desktop }: { route: Route; draftShown: boolean; desktop?: boolean }) {
  const thread = useWorkspace((state) => route.name === "thread" ? state.threads[route.id] : undefined);
  const [held, setHeld] = useState(false);
  const [flight, setFlight] = useState<{ name: string; style: CSSProperties } | null>(null);
  const shown = useLingering(held, MOTION.baseOut);
  const [count, setCount] = useState(0);
  const blocked = useEffectEvent(() =>
    route.name === "thread" && (!thread || isHistoricalRecord(thread) || Boolean(thread.lifecycle?.archived_at)),
  );
  const attach = useEffectEvent((files: File[], event?: DragEvent) => {
    const { pushToast, welcomeStep, draftProject, drafts: text, setPrefs } = useUi.getState();
    if (blocked()) return pushToast("This thread can’t take files.", "failed");
    if (!files[0]) return;
    if (route.name === "project" && route.projectId !== draftProject) {
      if (hasNewDraft(text[DRAFT_KEY])) return pushToast("Finish your existing draft before attaching files to another project.", "failed");
      useDraftStore.getState().setReuseWorktree(null);
      setPrefs({ draftProject: route.projectId });
    }
    const name = files.length === 1 ? files[0].name : fileCount(files.length);
    if (event) setFlight({ name, style: flightStyle(event) });
    const drafts = useDraftStore.getState();
    if (route.name === "thread") return drafts.drop(route.id, files);
    drafts.setFiles([...drafts.files, ...files]);
    if (!draftShown || welcomeStep !== null) navigate({ name: "new", projectId: route.name === "project" ? route.projectId : null });
  });

  useEffect(() => {
    if (desktop) return listenChatDrop(
      () => blocked() || visible('dialog[open], [aria-modal="true"], [data-side-chat]') ? undefined : visible("[data-chat-drop]"),
      (n) => { setHeld(n > 0); setCount(n); },
      (files) => attach(files),
    );
    let internal = false;
    const listening = new AbortController();
    const { signal } = listening;
    let timer: ReturnType<typeof setTimeout>;
    const hide = () => setHeld(false);
    // A child may stop propagation. Only a drag that bubbles back to us keeps the overlay.
    const watch = (event: DragEvent) => {
      if (!event.dataTransfer?.types.includes("Files")) return;
      clearTimeout(timer);
      timer = setTimeout(hide, 0);
    };
    const handle = (event: DragEvent) => {
      const data = event.dataTransfer;
      if (!data?.types.includes("Files")) return;
      clearTimeout(timer);
      if (event.defaultPrevented) return hide();
      event.preventDefault();
      const ignore = internal || visible('dialog[open], [aria-modal="true"]');
      if (event.type === "drop") {
        hide();
        if (!ignore) attach(readDrop(data), event);
        return;
      }
      data.dropEffect = ignore ? "none" : "copy";
      if (ignore || blocked()) return hide();
      timer = setTimeout(hide, 1000);
      setCount(fileItems(data).length);
      setHeld(true);
    };
    for (const type of ["dragover", "drop"] as const) {
      window.addEventListener(type, watch, { capture: true, signal });
      window.addEventListener(type, handle, { signal });
    }
    window.addEventListener("dragleave", (event) => { if (!event.relatedTarget) hide(); }, { signal });
    window.addEventListener("keydown", (event) => { if (event.key === "Escape") hide(); }, { capture: true, signal });
    window.addEventListener("dragstart", () => { internal = true; }, { capture: true, signal });
    // The source can unmount before dragend. Mouse movement also signals the end of a drag.
    const ended = () => { internal = false; };
    window.addEventListener("dragend", ended, { capture: true, signal });
    window.addEventListener("mousemove", ended, { signal });
    return () => {
      listening.abort();
      clearTimeout(timer);
    };
  }, [desktop]);

  useEffect(() => {
    if (!flight) return;
    const timer = setTimeout(() => setFlight(null), MOTION.slow);
    return () => clearTimeout(timer);
  }, [flight]);

  return <>
    {shown && (
      <div className="file-drop" data-closing={!held || undefined}>
        <div className="file-drop-card" role="status">
          <FileUp size={26} aria-hidden />
          <strong>{route.name === "thread" ? `Attach to ${thread?.title ?? "this thread"}` : "Start a new thread"}</strong>
          {count > 0 && <span className="muted">{fileCount(count)}</span>}
        </div>
      </div>
    )}
    {flight && (
      <div className="file-drop-flight" aria-hidden style={flight.style}>
        <FileIcon size={14} />
        <span>{flight.name}</span>
      </div>
    )}
  </>;
}
