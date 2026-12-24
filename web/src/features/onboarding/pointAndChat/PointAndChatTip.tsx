import { Sparkles, X } from "lucide-react";
import { quickLauncherShortcutLabel } from "../../../product/shell/shortcutLabels";
import { useUi } from "../../../product/state/ui";
import { NativeButton } from "../../../ui/native";
import { triggerPointAndChat } from "../../thread";
import "./pointAndChatTip.css";

/** Calm, 1-time dismissible onboarding tip card highlighting Point and Chat. */
export function PointAndChatTip() {
  const dismissed = useUi((state) => state.pointAndChatTipDismissed);
  const quickLauncherShortcut = useUi((state) => state.quickLauncherShortcut);
  const setPrefs = useUi((state) => state.setPrefs);
  if (dismissed) return null;
  const shortcut = quickLauncherShortcutLabel(quickLauncherShortcut);
  return (
    <div className="point-chat-tip" role="region" aria-label="Point and Chat tip" data-point-and-chat-tip="true">
      <div className="point-chat-tip-copy"><Sparkles size={15} strokeWidth={1.6} aria-hidden /><span><strong>Select anything, anywhere</strong> · Point and Chat <kbd className="point-chat-tip-kbd">{shortcut}</kbd></span></div>
      <div className="point-chat-tip-actions">
        <NativeButton size="sm" variant="secondary" onClick={triggerPointAndChat}>Try Point and Chat</NativeButton>
        <button type="button" className="point-chat-tip-dismiss" aria-label="Dismiss Point and Chat tip" title="Dismiss" onClick={() => setPrefs({ pointAndChatTipDismissed: true })}><X size={14} strokeWidth={1.5} aria-hidden /></button>
      </div>
    </div>
  );
}
