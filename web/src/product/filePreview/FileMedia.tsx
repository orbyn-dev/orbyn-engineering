import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toFailure } from "../../lib/useAsync";
import { Button } from "../../ui/controls";
import { rawUrl, type MediaKind } from "../media/media";

const CHUNK_BYTES = 64 * 1024;
const ROW_BYTES = 16;
const FONT_SAMPLE = "The quick brown fox jumps over the lazy dog 0123456789";

const hexByte = (byte: number) => byte.toString(16).padStart(2, "0");
const shown = (byte: number) => (byte >= 0x20 && byte < 0x7f ? String.fromCharCode(byte) : ".");

/** Offset, bytes and printable characters, one row of sixteen. */
export function hexRows(bytes: Uint8Array, start = 0): { offset: string; hex: string; text: string }[] {
  const rows = [];
  for (let at = 0; at < bytes.length; at += ROW_BYTES) {
    const row = [...bytes.subarray(at, at + ROW_BYTES)];
    rows.push({
      offset: (start + at).toString(16).padStart(8, "0"),
      hex: row.map(hexByte).join(" "),
      text: row.map(shown).join(""),
    });
  }
  return rows;
}

function FontSample({ url, path }: { url: string; path: string }) {
  const family = useMemo(() => `orbyn-sample-${path.replace(/\W/g, "-")}`, [path]);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    const face = new FontFace(family, `url("${url}")`);
    let live = true;
    face.load().then(
      (loaded) => {
        if (live) document.fonts.add(loaded);
      },
      () => {
        if (live) setFailed(true);
      },
    );
    return () => {
      live = false;
      document.fonts.delete(face);
    };
  }, [family, url]);
  if (failed) return <p className="muted">This font can't be read.</p>;
  return (
    <div className="file-font" style={{ fontFamily: family }}>
      <p style={{ fontSize: 32 }}>{FONT_SAMPLE}</p>
      <p style={{ fontSize: 20 }}>{FONT_SAMPLE}</p>
      <p style={{ fontSize: 14 }}>{FONT_SAMPLE}</p>
    </div>
  );
}

export function FileMedia({
  kind,
  threadId,
  path,
  repoId,
  url: urlOverride,
  imgClassName,
  frameClassName,
  onImageError,
}: {
  kind: MediaKind;
  threadId: string;
  path: string;
  /** Another repository of a multi-repository thread; absent is the thread's own checkout. */
  repoId?: string;
  /** Optional pre-resolved media URL (e.g. project image candidate when no thread is open). */
  url?: string;
  imgClassName?: string;
  frameClassName?: string;
  onImageError?: () => void;
}) {
  const url = urlOverride ?? rawUrl(threadId, path, false, repoId);
  const name = path.split("/").at(-1) ?? path;
  switch (kind) {
    case "image":
      return (
        <div className="file-media">
          <img
            className={imgClassName}
            src={url}
            alt={name}
            crossOrigin="anonymous"
            style={{ aspectRatio: "auto" }}
            onError={onImageError}
          />
        </div>
      );
    case "video":
      return (
        <div className="file-media">
          <video src={url} crossOrigin="anonymous" controls aria-label={name} />
        </div>
      );
    case "audio":
      return (
        <div className="file-media">
          <audio src={url} crossOrigin="anonymous" controls aria-label={name} />
        </div>
      );
    case "pdf":
      return <iframe className={frameClassName ?? "file-frame"} title={name} src={url} />;
    case "font":
      return <FontSample url={url} path={path} />;
  }
}

/** Reads a binary or an oversized text file a piece at a time, over byte ranges. */
export function FileBytes({ threadId, path, size, as, repoId }: { threadId: string; path: string; size: number; as: "hex" | "text"; /** Another repository of a multi-repository thread; absent is the thread's own checkout. */ repoId?: string }) {
  const [chunks, setChunks] = useState<Uint8Array[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const loaded = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const abortRef = useRef<AbortController | null>(null);

  const loadFrom = useCallback(async (from: number, signal?: AbortSignal) => {
    setLoading(true);
    setError(null);
    try {
      const response = await fetch(rawUrl(threadId, path, false, repoId), {
        headers: { Range: `bytes=${from}-${from + CHUNK_BYTES - 1}` },
        signal,
      });
      if (!response.ok) throw new Error(`The service answered ${response.status}.`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      if (signal?.aborted) return;
      setChunks((current) => [...current, bytes.subarray(0, CHUNK_BYTES)]);
    } catch (failure) {
      if (signal?.aborted) return;
      setError(`Couldn't read this file. ${toFailure(failure).message}`);
    } finally {
      if (!signal?.aborted) setLoading(false);
    }
  }, [threadId, path, repoId]);

  useEffect(() => {
    const abort = new AbortController();
    abortRef.current = abort;
    setChunks([]);
    void loadFrom(0, abort.signal);
    return () => {
      abort.abort();
      if (abortRef.current === abort) abortRef.current = null;
    };
  }, [loadFrom]);

  // A large file is called text without being read, so its first bytes settle it.
  const hex = as === "hex" || chunks[0]?.includes(0) === true;
  let offset = 0;
  return (
    <div className="file-bytes">
      <p className="muted">
        Showing {loaded.toLocaleString()} of {size.toLocaleString()} bytes
      </p>
      <pre tabIndex={0} className="file-source" aria-label={hex ? "Bytes" : "Text"}>
        {hex
          ? chunks.flatMap((chunk) => {
              const start = offset;
              offset += chunk.length;
              return hexRows(chunk, start).map((row) => (
                <span key={row.offset}>
                  <i>{row.offset}</i>
                  {row.hex.padEnd(ROW_BYTES * 3)} {row.text}
                  {"\n"}
                </span>
              ));
            })
          : new TextDecoder().decode(joinChunks(chunks))}
      </pre>
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
      {loaded < size ? (
        <Button small tone="quiet" disabled={loading} onClick={() => void loadFrom(loaded, abortRef.current?.signal)}>
          Load more
        </Button>
      ) : null}
    </div>
  );
}

/**
 * A file the viewer could not read as what its name promised, with its own
 * bytes one click away: the hex view reads any file, so a damaged document or a
 * mislabelled archive still shows something instead of a dead end.
 */
export function BytesFallback({ threadId, path, size, repoId }: { threadId: string; path: string; size: number; /** Another repository of a multi-repository thread; absent is the thread's own checkout. */ repoId?: string }) {
  const [showing, setShowing] = useState(false);
  const toggleRef = useRef<HTMLButtonElement>(null);
  const pendingToggleFocus = useRef(false);

  useEffect(() => {
    if (!pendingToggleFocus.current) return;
    pendingToggleFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      toggleRef.current?.focus({ preventScroll: true });
    }
  }, [showing]);

  if (!showing) {
    return (
      <Button ref={toggleRef} small onClick={() => { pendingToggleFocus.current = true; setShowing(true); }}>
        Show the file's bytes
      </Button>
    );
  }
  return (
    <div className="file-bytes-fallback">
      <Button ref={toggleRef} small tone="quiet" onClick={() => { pendingToggleFocus.current = true; setShowing(false); }}>
        Back to the reader
      </Button>
      <FileBytes threadId={threadId} path={path} size={size} as="hex" repoId={repoId} />
    </div>
  );
}

function joinChunks(chunks: readonly Uint8Array[]): Uint8Array {
  const whole = new Uint8Array(chunks.reduce((sum, chunk) => sum + chunk.length, 0));
  let at = 0;
  for (const chunk of chunks) {
    whole.set(chunk, at);
    at += chunk.length;
  }
  return whole;
}
