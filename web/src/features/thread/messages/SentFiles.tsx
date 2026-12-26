import { use, useEffect, useState, type MouseEvent } from "react";
import { attachmentBlob } from "../api";
import { isMacClient } from "../../../lib/platform";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { TimelineThread } from "../timeline/timelineThread";
import { FileTypeIcon } from "../../content";
import { openChatSource, useChatQuickPeek } from "./ChatSourceLinks";
import { fileLinkTarget } from "../../../lib/links";
import type { SentAttachment } from "../../../product/timeline/types";

/** A typed `@path` the message referred to. */
const PATH_TOKEN = /(^|\s)@([^\s@]+)/g;
const TRAILING = /[.,;:!?)\]]+$/;

/** Every distinct path a user typed as an `@` mention. */
export function sentPaths(text: string): string[] {
  const found: string[] = [];
  for (const match of text.matchAll(PATH_TOKEN)) {
    const path = match[2]?.replace(TRAILING, "") ?? "";
    if (!path || !/[/.]/.test(path) || found.includes(path)) continue;
    found.push(path);
  }
  return found;
}

const basename = (path: string) => path.split(/[\\/]/).at(-1) ?? path;

const sizeLabel = (bytes: number) =>
  bytes < 1024
    ? `${bytes} B`
    : bytes < 1_048_576
      ? `${Math.round(bytes / 1024)} KiB`
      : `${(bytes / 1_048_576).toFixed(1)} MiB`;

const isImage = (file: SentAttachment) => file.mime.startsWith("image/");

/** The bytes of each sent image as a blob URL, loaded once, until the message goes. */
function useImageUrls(images: readonly SentAttachment[]): Record<string, string | null> {
  const [urls, setUrls] = useState<Record<string, string | null>>({});
  const key = images.map((file) => file.id).join(",");
  useEffect(() => {
    let live = true;
    const made: string[] = [];
    setUrls({});
    for (const file of images) {
      attachmentBlob(file.id).then(
        (blob) => {
          if (!live) return;
          const url = URL.createObjectURL(blob);
          made.push(url);
          setUrls((current) => ({ ...current, [file.id]: url }));
        },
        () => live && setUrls((current) => ({ ...current, [file.id]: null })),
      );
    }
    return () => {
      live = false;
      for (const url of made) URL.revokeObjectURL(url);
    };
    // The ids are the dependency: a new array of the same files must not reload them.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  return urls;
}

/** What a sent user message carried: files by name and paths by mention. */
export function SentFiles({
  attachments,
  text,
}: {
  attachments?: readonly SentAttachment[];
  text: string;
}) {
  const threadId = use(TimelineThread);
  const quickPeek = useChatQuickPeek();
  const files = attachments ?? [];
  const images = files.filter(isImage);
  const chips = files.filter((file) => !isImage(file));
  const urls = useImageUrls(images);

  const openAttachment = (file: SentAttachment) => {
    useUi.getState().openFileTab({ kind: "attachment", id: file.id, name: file.name, mime: file.mime });
  };

  const reveal = (path: string, event?: MouseEvent) => {
    const thread = threadId ? useWorkspace.getState().threads[threadId] : null;
    const target = fileLinkTarget(path, thread?.cwd);
    if (!target) return useUi.getState().pushToast("This path cannot be opened in Code.");
    if (event?.altKey && quickPeek) {
      quickPeek({ threadId, path: target.path, line: target.line, raw: path });
      return;
    }
    void openChatSource(threadId, target.path, target.line, path);
  };
  const peekHint = isMacClient() ? "Option+Click to quick peek" : "Alt+Click to quick peek";

  const paths = sentPaths(text);
  if (files.length === 0 && paths.length === 0) return null;

  return (
    <>
      {images.length > 0 ? (
        <ul className="sent-gallery" aria-label="Sent with this message" data-many={images.length > 6 || undefined}>
          {images.map((file) => {
            const src = urls[file.id];
            return (
              <li key={`image:${file.id}`}>
                {src ? (
                  <button
                    type="button"
                    aria-label={`Open ${file.name}`}
                    title={`${file.name} · ${sizeLabel(file.size)}`}
                    onClick={() => openAttachment(file)}
                  >
                    <img src={src} alt={file.name} width={images.length > 6 ? 96 : 132} height={images.length > 6 ? 72 : 96} />
                  </button>
                ) : (
                  <span className="sent-gallery-wait" title={file.name}>
                    {src === null ? `Image unavailable · ${file.name}` : ""}
                  </span>
                )}
                {file.source ? (
                  <details className="sent-snapshot-source">
                    <summary>
                      Point and Chat
                      <span>{[file.source.app_name, file.source.window_title].filter(Boolean).join(" · ")}</span>
                    </summary>
                    <div tabIndex={0}>
                      <div>{file.source.app_name}</div>
                      <div>{file.source.window_title}</div>
                    </div>
                  </details>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}
      {chips.length > 0 || paths.length > 0 ? (
        <ul className="sent-files" aria-label={images.length > 0 ? "Files sent with this message" : "Sent with this message"}>
          {chips.map((file) => (
            <li key={`file:${file.id}`}>
              <button
                type="button"
                aria-label={`Open ${file.name}`}
                title={`${file.name} · ${sizeLabel(file.size)}`}
                onClick={() => openAttachment(file)}
              >
                <FileTypeIcon path={file.name} mime={file.mime} size={12} />
                <span>{file.name}</span>
              </button>
            </li>
          ))}
          {paths.map((path) => (
            <li key={`path:${path}`}>
              <button
                type="button"
                className="sent-path"
                aria-label={`Show ${path}`}
                title={`${path} · ${peekHint}`}
                onClick={(event) => reveal(path, event)}
              >
                <FileTypeIcon path={path} size={12} />
                <span>{basename(path)}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </>
  );
}
