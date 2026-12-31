import { MessageSquare, Wrench } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { pluralWord } from "../../../lib/format";
import { Button } from "../../../ui/controls";
import { earlierApi, type EarlierMessage, type EarlierPage } from "./earlierContract";

type Read =
  | { state: "idle" | "loading" }
  | { state: "ready"; page: EarlierPage; messages: EarlierMessage[]; more: boolean; version: number }
  | { state: "unreadable"; version: number };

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
        (page) => {
          if (control.signal.aborted) return;
          setLoadingAction(null);
          if (page === null) {
            pendingFocusRef.current = null;
            return setRead({ state: "idle" });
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
            const older = before !== undefined && now.state === "ready" ? now.messages : [];
            return { state: "ready", page, messages: [...page.messages, ...older], more, version };
          });
        },
        (failure: unknown) => {
          if (control.signal.aborted) return;
          setLoadingAction(null);
          const changed = failure instanceof ApiFailure && (failure.code === "history_unreadable" || failure.code === "bad_cursor");
          if (changed) {
            loadVersionRef.current += 1;
            setRead({ state: "unreadable", version: loadVersionRef.current });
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

  if (read.state === "unreadable") {
    return (
      <div ref={bannerRef} className="banner earlier-banner" role="status">
        <span>
          The earlier messages couldn’t be read. The session file has moved or changed. The agent still remembers them and carries on
          from where it stopped.
        </span>
        <Button ref={retryRef} small onClick={() => load(undefined, "retry")}>
          Try again
        </Button>
      </div>
    );
  }
  if (read.state !== "ready") return null;
  const { page, messages, more } = read;
  return (
    <section ref={sectionRef} tabIndex={-1} className="earlier" aria-label="Earlier messages">
      <span className="sr-only" role="status" aria-live="polite">
        {announcement}
      </span>
      <div className="earlier-line" role="separator">
        <span>
          {page.source} · {earlierMessageCount(page.total)}
        </span>
        {more ? (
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
