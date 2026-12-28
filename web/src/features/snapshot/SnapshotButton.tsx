import type { RefObject } from "react";
import { Scan } from "lucide-react";
import { NativeButton } from "../../ui/native";
import { shortcutText, type SnapShotShortcut } from "./types";
import "./snapshot.css";

/**
 * The composer's Snap Shot button, beside Attach. It starts exactly the capture the shortcut starts, so a capture never
 * begins from anywhere but the person's own click or key. It is absent, not disabled, when the feature is not supported.
 */
export function SnapshotButton({
  onClick,
  composerField,
  capturing,
  platform,
  shortcut,
  shortcutRegistered = true,
  threadId,
  menu = false,
}: {
  onClick(): void;
  composerField?: RefObject<HTMLTextAreaElement | null>;
  capturing: boolean;
  platform: "macos" | "windows";
  shortcut: SnapShotShortcut;
  /** Whether the global shortcut is currently registered with the OS; unregistered chords are not advertised. */
  shortcutRegistered?: boolean;
  threadId: string | null;
  /** Draws as a composer + menu row instead of a bar icon button. */
  menu?: boolean;
}) {
  const hint = shortcutRegistered ? shortcutText(shortcut, platform) : null;
  const title = hint ? `Point and Chat · ${hint}` : "Point and Chat";
  if (menu) {
    return (
      <button
        type="button"
        role="menuitem"
        className={capturing ? "composer-plus-item on" : "composer-plus-item"}
        aria-label="Point and Chat"
        title={title}
        data-thread={threadId ?? "new"}
        onClick={onClick}
      >
        <Scan size={17} aria-hidden />
        <span className="composer-plus-label">Point and Chat</span>
        {hint ? <kbd className="composer-plus-kbd">{hint}</kbd> : null}
      </button>
    );
  }
  return (
    <NativeButton
      variant="ghost"
      size="sm"
      className={capturing ? "icon-btn snapshot-button on" : "icon-btn snapshot-button"}
      aria-label="Point and Chat"
      title={title}
      data-thread={threadId ?? "new"}
      icon={<Scan size={16} aria-hidden />}
      onMouseDown={(event) => {
        // Preserve the active draft's caret before the native picker takes focus.
        if (event.button === 0 && composerField?.current === document.activeElement) event.preventDefault();
      }}
      onClick={onClick}
    >
      {hint ? <span className="snapshot-button-hint" aria-hidden>{hint}</span> : null}
    </NativeButton>
  );
}
