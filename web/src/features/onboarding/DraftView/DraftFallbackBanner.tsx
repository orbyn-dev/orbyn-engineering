import { X } from "lucide-react";
import { IconButton } from "../../../ui/controls";
import { NativeButton } from "../../../ui/native";
import { resetText, type DraftModelFallback } from "../../usage";
import "../styles/draftFallbackBanner.css";

interface DraftFallbackBannerProps {
  engineName: string;
  fallback: DraftModelFallback;
  onUseDefault(): void;
  onDismiss(): void;
}

/** Calm composer banner shown when an exhausted default provider falls back to another healthy engine. */
export function DraftFallbackBanner({ engineName, fallback, onUseDefault, onDismiss }: DraftFallbackBannerProps) {
  const reset = resetText(fallback.resetsAt);
  const resetSuffix = reset ? ` · ${reset.sub.toLowerCase()}` : "";
  return (
    <div className="welcome-banner draft-fallback-banner" role="status">
      <span>
        Using {engineName} · {fallback.fromEngineName} is out of usage{resetSuffix}
      </span>
      <span className="welcome-actions-end">
        <NativeButton size="sm" variant="secondary" onClick={onUseDefault}>
          {`Use ${fallback.fromEngineName}`}
        </NativeButton>
        <IconButton label="Dismiss" onClick={onDismiss}>
          <X size={14} aria-hidden />
        </IconButton>
      </span>
    </div>
  );
}
