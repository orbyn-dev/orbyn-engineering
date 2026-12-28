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
  threadId,
  menu = false,
}: {
  onClick(): void;
  composerField?: RefObject<HTMLTextAreaElement | null>;
  capturing: boolean;
  platform: "macos" | "windows";
  shortcut: SnapShotShortcut;
  threadId: string | null;
  /** Draws as a composer + menu row instead of a bar icon button. */
  menu?: boolean;
}) {
  const hint = shortcutText(shortcut, platform);
  if (menu) {
    return (
      <button
        type="button"
        role="menuitem"
        className={capturing ? "composer-plus-item on" : "composer-plus-item"}
        aria-label="Point and Chat"
        title={`Point and Chat · ${hint}`}
        data-thread={threadId ?? "new"}
        onClick={onClick}
      >
        <Scan size={17} aria-hidden />
        <span className="composer-plus-label">Point and Chat</span>
        <kbd className="composer-plus-kbd">{hint}</kbd>
      </button>
    );
  }
  return (
    <NativeButton
      variant="ghost"
      size="sm"
      className={capturing ? "icon-btn snapshot-button on" : "icon-btn snapshot-button"}
      aria-label="Point and Chat"
      title={`Point and Chat · ${hint}`}
      data-thread={threadId ?? "new"}
      icon={<Scan size={16} aria-hidden />}
      onMouseDown={(event) => {
        // Preserve the active draft's caret before the native picker takes focus.
        if (event.button === 0 && composerField?.current === document.activeElement) event.preventDefault();
      }}
      onClick={onClick}
    >
      <span className="snapshot-button-hint" aria-hidden>{hint}</span>
    </NativeButton>
  );
}
