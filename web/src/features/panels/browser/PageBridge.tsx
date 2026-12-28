import { useEffect, useRef, useState } from "react";
import { authHeaders, choosePreviewFiles, copyPreview } from "../api";
import { serviceUrl } from "../api";
import type { PreviewDownload } from "../../../generated/PreviewDownload";
import type { PreviewTab } from "../../../generated/PreviewTab";
import type { PreviewUpload } from "../../../generated/PreviewUpload";
import { ApiFailure } from "../../../api/client";
import { toFailure } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";

const q = encodeURIComponent;

function tabBase(threadId: string, tabId: string): string {
  return `/api/threads/${q(threadId)}/previews/${q(tabId)}`;
}

async function bytesRequest(method: string, path: string, body?: Blob): Promise<Response> {
  const response = await fetch(serviceUrl(path), {
    method,
    credentials: "same-origin",
    headers: { ...authHeaders(), ...(body ? { "Content-Type": "application/octet-stream" } : {}) },
    body,
  });
  if (!response.ok) {
    let message = `The server answered ${response.status}.`;
    try {
      const failure = (await response.json()) as { message?: unknown };
      if (typeof failure.message === "string") message = failure.message;
    } catch {
      // Not an error body; the status says enough.
    }
    // An ApiFailure, so the toast says the service's words: toFailure turns any other Error into "Something went wrong."
    throw new ApiFailure("request_failed", message, response.status);
  }
  return response;
}

/**
 * Puts what the person selected in the page they hold on their own clipboard. The
 * text is handed over as a promise inside the key press, which Safari's clipboard
 * needs, and plain text goes to browsers without clipboard items.
 */
export function copyFromPage(threadId: string, tabId: string): Promise<void> {
  const text = copyPreview(threadId, tabId).then((copied) => copied.text);
  const clipboard = navigator.clipboard as Clipboard | undefined;
  if (!clipboard) return Promise.reject(new ApiFailure("no_clipboard", "This window has no clipboard.", 0));
  if (typeof ClipboardItem === "function" && typeof clipboard.write === "function") {
    const blob = text.then((value) => new Blob([value], { type: "text/plain" }));
    return clipboard.write([new ClipboardItem({ "text/plain": blob })]);
  }
  return text.then((value) => clipboard.writeText(value));
}

/** Hands the files a person chose to the page's file chooser, one upload each. */
export async function answerChooser(threadId: string, tabId: string, files: File[]): Promise<void> {
  const base = tabBase(threadId, tabId);
  const ids: string[] = [];
  for (const file of files) {
    const response = await bytesRequest("POST", `${base}/uploads?name=${q(file.name)}`, file);
    ids.push(((await response.json()) as PreviewUpload).id);
  }
  await choosePreviewFiles(threadId, tabId, ids);
}

/** Saves a finished download where the person's browser saves files. */
export async function saveDownload(threadId: string, tabId: string, download: PreviewDownload): Promise<void> {
  const response = await bytesRequest("GET", `${tabBase(threadId, tabId)}/downloads/${q(download.id)}`);
  const url = URL.createObjectURL(await response.blob());
  const link = document.createElement("a");
  link.href = url;
  link.download = download.name;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** The page's open file chooser and its downloads, each waiting on the person. */
export function PageBridge({ threadId, tab, onChanged }: { threadId: string; tab: PreviewTab; onChanged(): void }) {
  const picker = useRef<HTMLInputElement>(null);
  const pushToast = useUi((state) => state.pushToast);
  const downloads = tab.downloads ?? [];
  const [answering, setAnswering] = useState(false);
  const answeringRef = useRef(false);
  const [savingIds, setSavingIds] = useState<ReadonlySet<string>>(() => new Set());
  const savingRef = useRef(new Set<string>());
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const failed = (what: string) => (failure: unknown) => pushToast(`${what} ${toFailure(failure).message}`);
  const answer = async (files: File[]) => {
    if (answeringRef.current) return;
    answeringRef.current = true;
    setAnswering(true);
    try {
      await answerChooser(threadId, tab.id, files);
      onChanged();
    } catch (failure) {
      failed("Couldn't give the page that file.")(failure);
    } finally {
      answeringRef.current = false;
      if (mounted.current) setAnswering(false);
    }
  };
  const save = async (download: PreviewDownload) => {
    if (savingRef.current.has(download.id)) return;
    savingRef.current.add(download.id);
    setSavingIds(new Set(savingRef.current));
    try {
      await saveDownload(threadId, tab.id, download);
    } catch (failure) {
      failed("Couldn't save the download.")(failure);
    } finally {
      savingRef.current.delete(download.id);
      if (mounted.current) setSavingIds(new Set(savingRef.current));
    }
  };
  if (!tab.file_chooser && downloads.length === 0) return null;
  return (
    <div className="browser-bridge">
      {tab.file_chooser ? (
        <div className="browser-bridge-row" role="group" aria-label="File chooser">
          <span>The page asks for {tab.file_chooser === "many" ? "files" : "a file"}.</span>
          <input
            ref={picker}
            type="file"
            hidden
            disabled={answering}
            aria-label="Files for the page"
            multiple={tab.file_chooser === "many"}
            onChange={(event) => {
              const files = [...(event.currentTarget.files ?? [])];
              event.currentTarget.value = "";
              if (files.length > 0) void answer(files);
            }}
          />
          <button type="button" disabled={answering} aria-busy={answering || undefined} onClick={() => picker.current?.click()}>
            Choose {tab.file_chooser === "many" ? "files" : "file"}
          </button>
          <button type="button" disabled={answering} aria-busy={answering || undefined} onClick={() => void answer([])}>
            Cancel
          </button>
        </div>
      ) : null}
      {downloads.length > 0 ? (
        <ul className="browser-bridge-row" aria-label="Downloads">
          {downloads.map((download) => (
            <li key={download.id}>
              <span>{download.name}</span>
              <span>
                {download.state === "done" ? size(download.bytes) : download.state === "stopped" ? "Stopped" : "Downloading..."}
              </span>
              {download.state === "done" ? (
                <button
                  type="button"
                  aria-label={`Save ${download.name}`}
                  disabled={savingIds.has(download.id)}
                  aria-busy={savingIds.has(download.id) || undefined}
                  onClick={() => void save(download)}
                >
                  Save
                </button>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
