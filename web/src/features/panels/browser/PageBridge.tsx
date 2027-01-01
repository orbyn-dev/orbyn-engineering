import { useEffect, useLayoutEffect, useRef, useState } from "react";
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

async function bytesRequest(method: string, path: string, body?: Blob, signal?: AbortSignal): Promise<Response> {
  const response = await fetch(serviceUrl(path), {
    method,
    credentials: "same-origin",
    signal,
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

export type ChooserOptions = {
  signal?: AbortSignal;
  isActive?: () => boolean;
};

/** Hands the files a person chose to the page's file chooser, one upload each. */
export async function answerChooser(
  threadId: string,
  tabId: string,
  files: File[],
  options?: ChooserOptions,
): Promise<boolean> {
  const stillActive = () => !options?.signal?.aborted && (options?.isActive ? options.isActive() : true);
  if (!stillActive()) return false;
  const base = tabBase(threadId, tabId);
  const ids: string[] = [];
  for (const file of files) {
    if (!stillActive()) return false;
    const response = await bytesRequest("POST", `${base}/uploads?name=${q(file.name)}`, file, options?.signal);
    if (!stillActive()) return false;
    ids.push(((await response.json()) as PreviewUpload).id);
  }
  if (!stillActive()) return false;
  await choosePreviewFiles(threadId, tabId, ids, options?.signal);
  return true;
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

type ChooserSession = {
  token: number;
  scope: string;
  threadId: string;
  tabId: string;
  controller: AbortController;
};

/** The page's open file chooser and its downloads, each waiting on the person. */
export function PageBridge({ threadId, tab, onChanged }: { threadId: string; tab: PreviewTab; onChanged(): void }) {
  const picker = useRef<HTMLInputElement>(null);
  const pushToast = useUi((state) => state.pushToast);
  const downloads = tab.downloads ?? [];
  const [inputGen, setInputGen] = useState(0);
  const chooserScope = tab.file_chooser ? JSON.stringify([threadId, tab.id, tab.file_chooser]) : null;
  const [answeringToken, setAnsweringToken] = useState<number | null>(null);
  const answering = answeringToken !== null;
  const answeringTokenRef = useRef<number | null>(null);
  const sessionRef = useRef<ChooserSession | null>(null);
  const tokenSeqRef = useRef(0);
  const inputTokensRef = useRef(new WeakMap<HTMLInputElement, number>());
  const [savingIds, setSavingIds] = useState<ReadonlySet<string>>(() => new Set());
  const savingRef = useRef(new Set<string>());
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useLayoutEffect(() => {
    if (!chooserScope || !tab.file_chooser) {
      sessionRef.current = null;
      return;
    }
    const token = ++tokenSeqRef.current;
    const controller = new AbortController();
    const session: ChooserSession = {
      token,
      scope: chooserScope,
      threadId,
      tabId: tab.id,
      controller,
    };
    sessionRef.current = session;
    const input = picker.current;
    const inputTokens = inputTokensRef.current;
    if (input) inputTokens.set(input, token);
    return () => {
      controller.abort();
      if (sessionRef.current?.token === token) sessionRef.current = null;
      if (answeringTokenRef.current === token) answeringTokenRef.current = null;
      setAnsweringToken((current) => (current === token ? null : current));
      if (input) {
        inputTokens.delete(input);
        input.value = "";
      }
    };
  }, [chooserScope, threadId, tab.id, tab.file_chooser]);

  const bindPicker = (node: HTMLInputElement | null) => {
    picker.current = node;
    if (node && sessionRef.current) {
      inputTokensRef.current.set(node, sessionRef.current.token);
    }
  };

  useEffect(() => {
    const node = picker.current;
    if (!node) return;
    const onCancel = () => {
      node.value = "";
    };
    node.addEventListener("cancel", onCancel);
    return () => node.removeEventListener("cancel", onCancel);
  }, [chooserScope, inputGen]);

  const isSessionActive = (session: ChooserSession) =>
    mounted.current &&
    !session.controller.signal.aborted &&
    sessionRef.current?.token === session.token &&
    session.threadId === threadId &&
    session.tabId === tab.id;

  const failed = (what: string) => (failure: unknown) => pushToast(`${what} ${toFailure(failure).message}`);
  const answer = async (session: ChooserSession, files: File[]) => {
    if (!isSessionActive(session) || answeringTokenRef.current !== null) return;
    answeringTokenRef.current = session.token;
    setAnsweringToken(session.token);
    try {
      const sent = await answerChooser(session.threadId, session.tabId, files, {
        signal: session.controller.signal,
        isActive: () => isSessionActive(session),
      });
      if (sent && isSessionActive(session)) onChanged();
    } catch (failure) {
      if (!session.controller.signal.aborted && isSessionActive(session)) {
        failed("Couldn't give the page that file.")(failure);
      }
    } finally {
      if (answeringTokenRef.current === session.token) answeringTokenRef.current = null;
      if (mounted.current) {
        setAnsweringToken((current) => (current === session.token ? null : current));
      }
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
            key={chooserScope ? `${chooserScope}:${inputGen}` : "none"}
            ref={bindPicker}
            type="file"
            hidden
            disabled={answering}
            aria-label="Files for the page"
            multiple={tab.file_chooser === "many"}
            onChange={(event) => {
              const input = event.currentTarget;
              const files = [...(input.files ?? [])];
              input.value = "";
              const session = sessionRef.current;
              const inputToken = inputTokensRef.current.get(input);
              if (
                files.length === 0 ||
                !input.isConnected ||
                !session ||
                inputToken !== session.token ||
                session.scope !== chooserScope
              ) {
                return;
              }
              void answer(session, files);
            }}
          />
          <button
            type="button"
            disabled={answering}
            aria-busy={answering || undefined}
            onClick={() => {
              const session = sessionRef.current;
              if (!session || answeringTokenRef.current !== null) return;
              picker.current?.click();
            }}
          >
            Choose {tab.file_chooser === "many" ? "files" : "file"}
          </button>
          <button
            type="button"
            disabled={answering}
            aria-busy={answering || undefined}
            onClick={() => {
              const session = sessionRef.current;
              if (!session || answeringTokenRef.current !== null) return;
              if (picker.current) {
                inputTokensRef.current.delete(picker.current);
                picker.current.value = "";
              }
              setInputGen((gen) => gen + 1);
              void answer(session, []);
            }}
          >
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
