import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { NativeButton } from "../../../ui/native";
import { friendlyTaskTitle } from "./crewFormat";
import type { LiveTeamSession } from "./useCrewTeamPresence";

interface MenuAnchor {
  left: number;
  top: number;
  width: number;
  maxHeight: number;
}

export interface CrewTeamSessionPickerProps {
  roleName: string;
  chief: boolean;
  sessions: readonly LiveTeamSession[];
  onOpenSession(threadId?: string): void;
}

/**
 * The Team card's one clear action: start a new thread, open the only live thread,
 * or pick the exact thread when this bot runs in several.
 */
export function CrewTeamSessionPicker({
  roleName,
  chief,
  sessions,
  onOpenSession,
}: CrewTeamSessionPickerProps) {
  const [open, setOpen] = useState(false);
  const [anchor, setAnchor] = useState<MenuAnchor | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const focusTimerRef = useRef<number | null>(null);
  const menuId = useId();
  const triggerId = `${menuId}-trigger`;

  useEffect(
    () => () => {
      if (focusTimerRef.current !== null) {
        window.clearTimeout(focusTimerRef.current);
        focusTimerRef.current = null;
      }
    },
    [],
  );

  useLayoutEffect(() => {
    if (!open) {
      setAnchor(null);
      return;
    }
    const place = () => {
      const rect = wrapRef.current?.getBoundingClientRect();
      if (!rect) return;
      const gutter = 8;
      const width = Math.min(320, window.innerWidth - gutter * 2);
      const left = Math.min(Math.max(gutter, rect.left), window.innerWidth - width - gutter);
      const belowTop = rect.bottom + 6;
      const belowHeight = window.innerHeight - belowTop - gutter;
      const aboveHeight = rect.top - 6 - gutter;
      if (belowHeight >= 160 || belowHeight >= aboveHeight) {
        setAnchor({ left, top: belowTop, width, maxHeight: Math.min(280, belowHeight) });
      } else {
        const height = Math.min(280, aboveHeight);
        setAnchor({ left, top: rect.top - height - 6, width, maxHeight: height });
      }
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    itemRefs.current[0]?.focus();
    const closeOnOutside = (event: PointerEvent) => {
      if (!wrapRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      setOpen(false);
      // Wait for the menu to unmount, then return focus to the trigger.
      if (focusTimerRef.current !== null) {
        window.clearTimeout(focusTimerRef.current);
      }
      focusTimerRef.current = window.setTimeout(() => {
        focusTimerRef.current = null;
        document.getElementById(triggerId)?.focus();
      }, 0);
    };
    document.addEventListener("pointerdown", closeOnOutside);
    document.addEventListener("keydown", closeOnEscape);
    return () => {
      document.removeEventListener("pointerdown", closeOnOutside);
      document.removeEventListener("keydown", closeOnEscape);
    };
  }, [open, triggerId]);

  useEffect(() => {
    if (sessions.length <= 1) setOpen(false);
  }, [sessions.length]);

  const moveFocus = (delta: 1 | -1) => {
    const items = itemRefs.current.filter((item): item is HTMLButtonElement => item !== null);
    if (items.length === 0) return;
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = current < 0 ? 0 : (current + delta + items.length) % items.length;
    items[next]?.focus();
  };

  const pick = (threadId: string) => {
    setOpen(false);
    onOpenSession(threadId);
  };

  if (sessions.length === 0) {
    if (!chief) return null;
    return (
      <NativeButton
        variant="secondary"
        size="sm"
        className="cr-pill-btn"
        onClick={() => onOpenSession()}
      >
        New chat
      </NativeButton>
    );
  }

  if (sessions.length === 1) {
    return (
      <NativeButton
        variant="secondary"
        size="sm"
        className="cr-pill-btn"
        onClick={() => pick(sessions[0]!.threadId)}
      >
        Open in thread
      </NativeButton>
    );
  }

  const menuStyle = anchor
    ? ({
        "--ch-menu-left": `${anchor.left}px`,
        "--ch-menu-top": `${anchor.top}px`,
        "--ch-menu-width": `${anchor.width}px`,
        "--ch-menu-max-height": `${Math.max(anchor.maxHeight, 96)}px`,
      } as CSSProperties)
    : undefined;

  return (
    <div className="ch-session-wrap" ref={wrapRef}>
      <NativeButton
        id={triggerId}
        variant="secondary"
        size="sm"
        className="cr-pill-btn"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        onClick={() => setOpen((value) => !value)}
      >
        Sessions ({sessions.length})
      </NativeButton>
      {open ? (
        <div
          id={menuId}
          className="ch-session-menu"
          style={menuStyle}
          role="menu"
          aria-label={`${roleName} sessions`}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown") {
              event.preventDefault();
              moveFocus(1);
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              moveFocus(-1);
            } else if (event.key === "Home") {
              event.preventDefault();
              itemRefs.current[0]?.focus();
            } else if (event.key === "End") {
              event.preventDefault();
              itemRefs.current.filter(Boolean).at(-1)?.focus();
            }
          }}
        >
          {sessions.map((session, index) => (
            <button
              key={session.threadId}
              ref={(element) => {
                itemRefs.current[index] = element;
              }}
              type="button"
              role="menuitem"
              className="ch-session-item"
              onClick={() => pick(session.threadId)}
            >
              <span
                className="ch-session-title"
                title={friendlyTaskTitle(session.threadTitle, "Untitled thread")}
              >
                {friendlyTaskTitle(session.threadTitle, "Untitled thread")}
              </span>
              <span className="ch-session-state" data-state={session.state}>
                {session.label}
              </span>
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}
