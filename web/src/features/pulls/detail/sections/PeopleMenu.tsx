import { RefreshCw } from "lucide-react";
import { useCallback, useId, useLayoutEffect, useRef, useState } from "react";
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

function triggerAvailable(trigger: HTMLElement): boolean {
  if (!trigger.isConnected) return false;
  if (trigger.closest("[inert], [hidden]") || trigger.matches(":disabled")) return false;
  for (let node: HTMLElement | null = trigger; node; node = node.parentElement) {
    const style = getComputedStyle(node);
    if (style.display === "none") return false;
    if (node === trigger && style.visibility === "hidden") return false;
  }
  return true;
}

function placeMenu(element: HTMLElement, x: number, y: number) {
  const bounds = viewportBounds();
  const maxLeft = Math.max(8, bounds.width - element.offsetWidth - 8);
  const maxTop = Math.max(8, bounds.height - element.offsetHeight - 8);
  element.style.left = `${Math.min(Math.max(8, x / bounds.scale), maxLeft)}px`;
  element.style.top = `${Math.min(Math.max(8, y / bounds.scale), maxTop)}px`;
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
  const statusId = useId();
  const [host] = useState(peopleMenuHost);
  const { dismiss } = usePopover({ kind: "menu", root: menuRef, trigger: () => trigger, closing, resize: "keep", onClose });

  const noun = title.toLowerCase();
  const loading = state.status === "loading" || (state.status === "error" && state.refreshing);
  const failed = state.status === "error" && !state.refreshing;
  const list = !loading && !failed ? (state.data ?? []) : [];
  const empty = !loading && !failed && list.length === 0;
  const kind = loading ? "loading" : failed ? "error" : empty ? "empty" : "ready";

  const syncAnchor = useCallback(() => {
    const element = menuRef.current;
    if (closing || !element) return true;
    if (trigger && !triggerAvailable(trigger)) {
      dismiss("escape");
      return false;
    }
    const rect = trigger ? trigger.getBoundingClientRect() : null;
    placeMenu(element, rect ? rect.left : x, rect ? rect.bottom + 4 : y);
    return true;
  }, [closing, dismiss, trigger, x, y]);

  useLayoutEffect(() => {
    const element = menuRef.current;
    if (!element) return;
    const first = element.querySelector<HTMLElement>(":scope > button:not(:disabled)");
    (first ?? element).focus({ preventScroll: true });
    hadFocusRef.current = true;
  }, []);

  useLayoutEffect(() => {
    const element = menuRef.current;
    if (closing || !element || !syncAnchor()) return;

    const active = document.activeElement;
    const inside = active !== null && element.contains(active);
    const lostToBody = hadFocusRef.current && (!active || active === document.body || active === document.documentElement);
    if (!inside && !lostToBody) return;

    const first = element.querySelector<HTMLElement>(":scope > button:not(:disabled)");
    if (first && (active === element || lostToBody)) first.focus({ preventScroll: true });
    else if (!first && (inside || lostToBody)) element.focus({ preventScroll: true });
  }, [kind, state.data, state.error, chosen, closing, syncAnchor]);

  useLayoutEffect(() => {
    if (closing) return;
    const onChange = () => { syncAnchor(); };
    const viewport = window.visualViewport;
    window.addEventListener("resize", onChange);
    viewport?.addEventListener("resize", onChange);
    window.addEventListener("scroll", onChange, true);

    const resizeObserver = typeof ResizeObserver === "undefined" || !trigger ? null : new ResizeObserver(onChange);
    for (let node: Element | null = trigger; node && node !== document.body; node = node.parentElement) {
      resizeObserver?.observe(node);
    }

    const mutationObserver = typeof MutationObserver === "undefined" || !trigger ? null : new MutationObserver(onChange);
    if (mutationObserver && trigger) {
      mutationObserver.observe(trigger, { attributes: true, attributeFilter: ["hidden", "inert", "disabled", "style", "class"] });
      for (let node = trigger.parentElement; node; node = node.parentElement) {
        mutationObserver.observe(node, { childList: true, attributes: true, attributeFilter: ["hidden", "inert", "style", "class"] });
        if (node === document.body) break;
      }
    }

    return () => {
      window.removeEventListener("resize", onChange);
      viewport?.removeEventListener("resize", onChange);
      window.removeEventListener("scroll", onChange, true);
      resizeObserver?.disconnect();
      mutationObserver?.disconnect();
    };
  }, [closing, syncAnchor, trigger]);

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
  const statusText = loading ? `Loading ${noun}\u2026` : failed ? errorMessage : empty ? `No ${noun} available` : "";

  return createPortal(
    <div
      ref={menuRef}
      className="popup-menu"
      role="menu"
      tabIndex={-1}
      aria-label={title}
      aria-describedby={kind === "ready" ? undefined : statusId}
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
      <div
        id={statusId}
        className={kind === "ready" ? "sr-only" : "menu-heading"}
        role={failed ? "alert" : "status"}
        aria-live={failed ? "assertive" : "polite"}
      >
        {statusText}
      </div>
      {failed ? (
        <button
          type="button"
          role="menuitem"
          onClick={() => { menuRef.current?.focus({ preventScroll: true }); onRetry(); }}
        >
          <RefreshCw size={14} aria-hidden />
          <span>Retry</span>
        </button>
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
