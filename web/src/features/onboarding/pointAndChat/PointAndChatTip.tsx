import { useEffect, useRef } from "react";
import { Sparkles, X } from "lucide-react";
import { snapshotShortcutLabel } from "../../../product/shell/shortcutLabels";
import { useUi } from "../../../product/state/ui";
import { NativeButton } from "../../../ui/native";
import { useSnapshot } from "../../snapshot";
import { triggerPointAndChat } from "../../thread";
import "./pointAndChatTip.css";

/** Calm, 1-time dismissible onboarding tip card highlighting Point and Chat when desktop capture & a composer are active. */
export function PointAndChatTip({ onDismissFocus }: { onDismissFocus?: () => void } = {}) {
  const dismissed = useUi((state) => state.pointAndChatTipDismissed);
  const snapshotEnabled = useUi((state) => state.snapshotEnabled);
  const snapshotShortcut = useUi((state) => state.snapshotShortcut);
  const setPrefs = useUi((state) => state.setPrefs);
  const status = useSnapshot((state) => state.status);
  const snapshotState = useSnapshot((state) => state.state);
  const target = useSnapshot((state) => state.target);
  const pendingDismissFocus = useRef(false);

  useEffect(() => {
    if (!dismissed || !pendingDismissFocus.current) return;
    pendingDismissFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      if (onDismissFocus) {
        onDismissFocus();
      } else {
        document.querySelector<HTMLElement>(".composer textarea, [data-page-title]")?.focus({ preventScroll: true });
      }
    }
  }, [dismissed, onDismissFocus]);

  if (dismissed || status !== "ready" || !snapshotState?.supported || !snapshotState.enabled || !snapshotEnabled || !target) {
    return null;
  }
  const shortcut = snapshotState.shortcut_registered
    ? snapshotShortcutLabel(snapshotShortcut, snapshotState.platform === "macos")
    : null;
  return (
    <div className="point-chat-tip" role="region" aria-label="Point and Chat tip" data-point-and-chat-tip="true">
      <div className="point-chat-tip-copy"><Sparkles size={15} strokeWidth={1.6} aria-hidden /><span><strong>Select anything, anywhere</strong> · Point and Chat{shortcut ? <> <kbd className="point-chat-tip-kbd">{shortcut}</kbd></> : null}</span></div>
      <div className="point-chat-tip-actions">
        <NativeButton size="sm" variant="secondary" onClick={triggerPointAndChat}>Try Point and Chat</NativeButton>
        <button
          type="button"
          className="point-chat-tip-dismiss"
          aria-label="Dismiss Point and Chat tip"
          title="Dismiss"
          onClick={() => {
            pendingDismissFocus.current = true;
            setPrefs({ pointAndChatTipDismissed: true });
          }}
        >
          <X size={14} strokeWidth={1.5} aria-hidden />
        </button>
      </div>
    </div>
  );
}
