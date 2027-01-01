import { MessageSquare, Wrench } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { pluralWord } from "../../../lib/format";
import { Button } from "../../../ui/controls";
import { earlierApi, parseEarlierPage, type EarlierMessage, type EarlierPage } from "./earlierContract";

type ReadySnapshot = { page: EarlierPage; messages: EarlierMessage[]; more: boolean };

type Read =
  | { state: "idle" | "loading" }
  | ({ state: "ready"; version: number } & ReadySnapshot)
  | { state: "unreadable"; reason: "moved" | "invalid"; previous?: ReadySnapshot; failedBefore?: string; version: number };

const snapshotOf = (now: Read): ReadySnapshot | undefined =>
  now.state === "ready" ? { page: now.page, messages: now.messages, more: now.more } : now.state === "unreadable" ? now.previous : undefined;

type PendingAction = "show-earlier" | "retry";

const importedOn = (iso: string) => {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
};

const earlierMessageCount = (count: number) => `${count.toLocaleString()} earlier ${pluralWord(count, "message")}`;

/**
 * What an imported thread said before it was imported, above a line saying where it came from. Read only: no buttons on the
 * messages, which cannot be edited or rewound. The read is skipped for a thread the record says was not imported, and the screen
 * draws nothing for one that was not imported, and on a failure that is not about the history.
 */
export function EarlierMessages({ threadId, imported }: { threadId: string; imported: boolean }) {
  const [read, setRead] = useState<Read>({ state: "idle" });
  const [loadingAction, setLoadingAction] = useState<PendingAction | null>(null);
  const [announcement, setAnnouncement] = useState("");
  const live = useRef<AbortController | null>(null);
  const sectionRef = useRef<HTMLElement>(null);
  const bannerRef = useRef<HTMLDivElement>(null);
  const showEarlierRef = useRef<HTMLButtonElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef<PendingAction | null>(null);
  const focusLeftRef = useRef(false);
  const loadVersionRef = useRef(0);

  useEffect(() => {
    if (!loadingAction) return;
    const markLeft = (target: EventTarget | null) => {
      if (!(target instanceof Node)) return;
      if (sectionRef.current?.contains(target) || bannerRef.current?.contains(target)) return;
      focusLeftRef.current = true;
    };
    const onFocusIn = (event: FocusEvent) => markLeft(event.target);
    const onPointerDown = (event: PointerEvent) => markLeft(event.target);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => {
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
    };
  }, [loadingAction]);

  const load = useCallback(
    (before?: string, action?: PendingAction) => {
      if (!imported) return;
      live.current?.abort();
      const control = new AbortController();
      live.current = control;
      if (action) {
        focusLeftRef.current = false;
        pendingFocusRef.current = action;
        setLoadingAction(action);
      } else {
        focusLeftRef.current = false;
        pendingFocusRef.current = null;
        setLoadingAction(null);
      }
      if (before === undefined) setRead({ state: "loading" });
      earlierApi().read(threadId, before === undefined ? {} : { before }, control.signal).then(
        (rawPage) => {
          if (control.signal.aborted) return;
          setLoadingAction(null);
          if (rawPage === null) {
            pendingFocusRef.current = null;
            return setRead({ state: "idle" });
          }
          const page = parseEarlierPage(rawPage);
          if (page === null) {
            loadVersionRef.current += 1;
            const version = loadVersionRef.current;
            setRead((now) => ({
              state: "unreadable",
              reason: "invalid",
              previous: before !== undefined ? snapshotOf(now) : undefined,
              failedBefore: before,
              version,
            }));
            return;
          }
          loadVersionRef.current += 1;
          const version = loadVersionRef.current;
          const more = page.next_before !== null;
          if (action) {
            setAnnouncement(
              more
                ? `Loaded ${earlierMessageCount(page.messages.length)}.`
                : `Loaded all ${earlierMessageCount(page.total)}.`,
            );
          }
          setRead((now) => {
            const base = snapshotOf(now);
            const older = before !== undefined && base ? base.messages : [];
            return { state: "ready", page, messages: [...page.messages, ...older], more, version };
          });
        },
        (failure: unknown) => {
          if (control.signal.aborted) return;
          setLoadingAction(null);
          const moved = failure instanceof ApiFailure && (failure.code === "history_unreadable" || failure.code === "bad_cursor");
          const invalid = failure instanceof ApiFailure && failure.code === "invalid_response";
          if (moved || invalid) {
            loadVersionRef.current += 1;
            const version = loadVersionRef.current;
            setRead((now) => ({
              state: "unreadable",
              reason: moved ? "moved" : "invalid",
              previous: invalid && before !== undefined ? snapshotOf(now) : undefined,
              failedBefore: invalid ? before : undefined,
              version,
            }));
          } else {
            pendingFocusRef.current = null;
            setRead({ state: "idle" });
          }
        },
      );
    },
    [imported, threadId],
  );

  useEffect(() => {
    pendingFocusRef.current = null;
    focusLeftRef.current = false;
    setLoadingAction(null);
    setAnnouncement("");
    setRead({ state: "idle" });
    load();
    return () => live.current?.abort();
  }, [load]);

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || (read.state !== "ready" && read.state !== "unreadable")) return;
    pendingFocusRef.current = null;
    if (focusLeftRef.current) return;
    const active = document.activeElement;
    const inside = Boolean(
      active instanceof Node && (sectionRef.current?.contains(active) || bannerRef.current?.contains(active)),
    );
    const lost = !active || active === document.body || active === document.documentElement;
    if (!lost && !inside) return;
    if (read.state === "unreadable") {
      retryRef.current?.focus({ preventScroll: true });
      return;
    }
    if (read.more) {
      if (pending === "retry" || lost) {
        showEarlierRef.current?.focus({ preventScroll: true });
      }
    } else {
      sectionRef.current?.focus({ preventScroll: true });
    }
  }, [read]);

  const section =
    read.state === "ready"
      ? read
      : read.state === "unreadable" && read.previous
        ? read.previous
        : null;
  const banner =
    read.state === "unreadable" ? (
      <div ref={bannerRef} className="banner earlier-banner" role="status">
        <span>
          {read.reason === "moved"
            ? "The earlier messages couldn’t be read. The session file has moved or changed. The agent still remembers them and carries on from where it stopped."
            : "The earlier messages couldn’t be read."}
        </span>
        <Button ref={retryRef} small onClick={() => load(read.failedBefore, "retry")}>
          Try again
        </Button>
      </div>
    ) : null;

  if (!section) return banner;
  const { page, messages, more } = section;
  return (
    <section ref={sectionRef} tabIndex={-1} className="earlier" aria-label="Earlier messages">
      {read.state === "ready" ? (
        <span className="sr-only" role="status" aria-live="polite">
          {announcement}
        </span>
      ) : null}
      {banner}
      <div className="earlier-line" role="separator">
        <span>
          {page.source} · {earlierMessageCount(page.total)}
        </span>
        {more && read.state === "ready" ? (
          <Button ref={showEarlierRef} small onClick={() => load(page.next_before ?? undefined, "show-earlier")}>
            Show earlier
          </Button>
        ) : null}
      </div>
      {messages.map((message, at) => (
        <p key={at} data-testid="earlier-message" data-role={message.role} className={`earlier-message earlier-${message.role}`}>
          {message.role === "tool" ? <Wrench size={12} aria-hidden /> : message.role === "assistant" ? <MessageSquare size={12} aria-hidden /> : null}
          {message.text}
        </p>
      ))}
      <div className="earlier-line" role="separator">
        <span>
          Imported {importedOn(page.imported_at)} · continues in Orbyn
        </span>
      </div>
    </section>
  );
}
