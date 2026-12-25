import { X } from "lucide-react";
import { useUi } from "../../../product/state/ui";
import { NativeButton } from "../../../ui/native";
import { useToastSwipe } from "./useToastSwipe";

/** Shown once to people whose saved sidebar settings moved to project folders. */
export function FoldersNotice() {
  const shown = useUi((state) => state.foldersNotice);
  const close = useUi((state) => state.closeFoldersNotice);
  const swipe = useToastSwipe(() => close(false));
  if (!shown) return null;
  return (
    <div {...swipe} className="toast folders-notice" role="group" aria-label="Chats grouped by project">
      <div className="folders-notice-body">
        <strong>Chats are now grouped by project.</strong>
        <p>Change this any time in the sidebar Display &amp; sort menu.</p>
        <div className="star-prompt-actions">
          <NativeButton size="sm" variant="ghost" onClick={() => close(true)}>
            Turn off
          </NativeButton>
        </div>
      </div>
      <NativeButton
        variant="ghost"
        size="sm"
        className="icon-btn"
        aria-label="Dismiss notification"
        title="Dismiss notification"
        onClick={() => close(false)}
        icon={<X size={14} aria-hidden />}
      />
    </div>
  );
}
