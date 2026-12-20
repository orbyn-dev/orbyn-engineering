import { Scan } from "lucide-react";
import { NativeButton } from "../../ui/native";
import { shortcutHint, type SnapShotShortcut } from "./types";
import "./snapshot.css";

/**
 * The composer's Snap Shot button, beside Attach. It starts exactly the capture the shortcut starts, so a capture never
 * begins from anywhere but the person's own click or key. It is absent, not disabled, when the feature is not supported.
 */
export function SnapshotButton({
  onClick,
  capturing,
  platform,
  shortcut,
  threadId,
  menu = false,
}: {
  onClick(): void;
  capturing: boolean;
  platform: "macos" | "windows";
  shortcut: SnapShotShortcut;
  threadId: string | null;
  /** Draws as a composer + menu row instead of a bar icon button. */
  menu?: boolean;
}) {
  const hint = shortcutHint(shortcut, platform);
  if (menu) {
    return (
      <button
        type="button"
        role="menuitem"
        className={capturing ? "composer-plus-item on" : "composer-plus-item"}
        aria-label="Snap Shot"
        title={`Snap Shot · ${hint}`}
        data-thread={threadId ?? "new"}
        onClick={onClick}
      >
        <Scan size={17} aria-hidden />
        <span className="composer-plus-label">Snap Shot</span>
      </button>
    );
  }
  return (
    <NativeButton
      variant="ghost"
      size="sm"
      className={capturing ? "icon-btn snapshot-button on" : "icon-btn snapshot-button"}
      aria-label="Snap Shot"
      title={`Snap Shot · ${hint}`}
      data-thread={threadId ?? "new"}
      icon={<Scan size={16} aria-hidden />}
      onClick={onClick}
    >
      <span className="snapshot-button-hint" aria-hidden>{hint}</span>
    </NativeButton>
  );
}
