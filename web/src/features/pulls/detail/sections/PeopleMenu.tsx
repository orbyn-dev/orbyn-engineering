import { RefreshCw } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { AsyncState } from "../../../../lib/useAsync";
import { closingProps } from "../../../../ui/Presence";
import { usePopover, viewportBounds } from "../../../../ui/usePopover";

function peopleMenuHost(): HTMLElement {
  const modals = [...document.querySelectorAll<HTMLDialogElement>("dialog[open]")].filter((dialog) => {
    try { return dialog.matches(":modal"); } catch { return false; }
  });
  return modals.at(-1) ?? document.body;
}

function clampMenu(element: HTMLElement) {
  const bounds = viewportBounds();
  const rect = element.getBoundingClientRect();
  const left = rect.left / bounds.scale;
  const top = rect.top / bounds.scale;
  const maxLeft = Math.max(8, bounds.width - element.offsetWidth - 8);
  const maxTop = Math.max(8, bounds.height - element.offsetHeight - 8);
  if (left < 8 || left + element.offsetWidth > bounds.width - 8) element.style.left = `${Math.min(Math.max(8, left), maxLeft)}px`;
  if (top < 8 || top + element.offsetHeight > bounds.height - 8) element.style.top = `${Math.min(Math.max(8, top), maxTop)}px`;
}

export function PeopleMenu({
  x,
  y,
  trigger,
  title,
  chosen,
  state,
  closing,
  onRetry,
  onToggle,
  onClose,
}: {
  x: number;
  y: number;
  trigger: HTMLElement | null;
  title: string;
  chosen: string[];
  state: Pick<AsyncState<{ name: string }[]>, "status" | "data" | "error" | "refreshing">;
  closing?: boolean;
  onRetry(): void;
  onToggle(name: string, selected: boolean): void;
  onClose(): void;
}) {
  const menuRef = useRef<HTMLDivElement>(null);
  const hadFocusRef = useRef(false);
  const [host] = useState(peopleMenuHost);
  const { dismiss } = usePopover({ kind: "menu", root: menuRef, trigger: () => trigger, active: !closing, closing, resize: "keep", onClose });

  const noun = title.toLowerCase();
  const loading = state.status === "loading" || (state.status === "error" && state.refreshing);
  const failed = state.status === "error" && !state.refreshing;
  const list = !loading && !failed ? (state.data ?? []) : [];
  const empty = !loading && !failed && list.length === 0;
  const kind = loading ? "loading" : failed ? "error" : empty ? "empty" : "ready";

  useLayoutEffect(() => {
    const element = menuRef.current;
    if (!element) return;
    const first = element.querySelector<HTMLElement>(":scope > button:not(:disabled)");
    (first ?? element).focus({ preventScroll: true });
    hadFocusRef.current = true;
  }, []);

  useLayoutEffect(() => {
    const element = menuRef.current;
    if (closing || !element) return;
    const { scale } = viewportBounds();
    element.style.left = `${x / scale}px`;
    element.style.top = `${y / scale}px`;
    clampMenu(element);

    const active = document.activeElement;
    const inside = active !== null && element.contains(active);
    const lostToBody = hadFocusRef.current && (!active || active === document.body || active === document.documentElement);
    if (!inside && !lostToBody) return;

    const first = element.querySelector<HTMLElement>(":scope > button:not(:disabled)");
    if (first && (active === element || lostToBody)) first.focus({ preventScroll: true });
    else if (!first && (inside || lostToBody)) element.focus({ preventScroll: true });
  }, [kind, list.length, closing, x, y]);

  useEffect(() => {
    if (closing) return;
    const onResize = () => dismiss("escape");
    const viewport = window.visualViewport;
    window.addEventListener("resize", onResize);
    viewport?.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      viewport?.removeEventListener("resize", onResize);
    };
  }, [closing, dismiss]);

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    const buttons = [...(menuRef.current?.querySelectorAll<HTMLElement>(":scope > button:not(:disabled)") ?? [])];
    if (buttons.length === 0) return;
    if (event.key === "Home") return buttons[0]?.focus();
    if (event.key === "End") return buttons[buttons.length - 1]?.focus();
    const at = buttons.indexOf(document.activeElement as HTMLElement);
    const step = event.key === "ArrowDown" ? 1 : -1;
    buttons[at === -1 ? (step > 0 ? 0 : buttons.length - 1) : (at + step + buttons.length) % buttons.length]?.focus();
  };

  const { scale } = viewportBounds();
  const detail = state.error?.message?.trim();
  const errorMessage = detail ? `Couldn\u2019t load ${noun}. ${detail}` : `Couldn\u2019t load ${noun}.`;

  return createPortal(
    <div
      ref={menuRef}
      className="popup-menu"
      role="menu"
      tabIndex={-1}
      aria-label={title}
      aria-busy={loading || undefined}
      data-menu-root
      data-origin="top left"
      style={{ left: x / scale, top: y / scale, transformOrigin: "top left" }}
      onKeyDown={onKeyDown}
      onFocusCapture={() => { hadFocusRef.current = true; }}
      onBlurCapture={(event) => {
        if (!menuRef.current?.contains(event.relatedTarget as Node | null)) hadFocusRef.current = false;
      }}
      {...closingProps(closing)}
    >
      {loading || empty ? (
        <div className="menu-heading" role="status" aria-live="polite">
          {loading ? `Loading ${noun}\u2026` : `No ${noun} available`}
        </div>
      ) : failed ? (
        <>
          <div className="menu-heading" role="alert">{errorMessage}</div>
          <button
            type="button"
            role="menuitem"
            onClick={() => { menuRef.current?.focus({ preventScroll: true }); onRetry(); }}
          >
            <RefreshCw size={14} aria-hidden />
            <span>Retry</span>
          </button>
        </>
      ) : (
        list.map((candidate) => {
          const on = chosen.includes(candidate.name);
          return (
            <button
              key={candidate.name}
              type="button"
              role="menuitem"
              data-label={candidate.name}
              aria-current={on || undefined}
              onClick={() => { dismiss("select"); onToggle(candidate.name, on); }}
            >
              <span>{candidate.name}</span>
            </button>
          );
        })
      )}
    </div>,
    host,
  );
}
