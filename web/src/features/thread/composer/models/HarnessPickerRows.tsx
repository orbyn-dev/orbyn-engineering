import { Check } from "lucide-react";
import type { ModelInfo } from "../../../../api/types";
import { parseHarnessModel } from "../../../../product/engines/harnessModel";
import { navigate, routeHref } from "../../../../product/state/route";
import { ProviderLogo } from "../../../../product/ui/ProviderLogo";

/** Renders a single connected Orbyn Harness model option with per-profile official logo and clean profile pill. */
export function HarnessModelOptionContent({
  model,
  reasoningEffortLabel,
  selected = false,
}: {
  model: ModelInfo;
  reasoningEffortLabel: string | null;
  selected?: boolean;
}) {
  const parsed = parseHarnessModel(model);
  const detail = [
    model.input_modalities?.includes("image") ? "Images" : null,
    model.context_window ? `${model.context_window.toLocaleString()} context` : null,
    parsed.detail,
  ].filter(Boolean).join(" · ");
  return (
    <span className="model-row-text">
      <span className="model-option-top model-option-primary">
        <span className="model-option-name">
          {parsed.profileName ? (
            <ProviderLogo provider={parsed.brand} size={14} decorative className="model-profile-logo" />
          ) : null}
          <b>{parsed.modelName}</b>
        </span>
        {selected ? <Check size={14} className="model-check" aria-hidden /> : null}
      </span>
      {parsed.profileName || reasoningEffortLabel ? (
        <span className="model-option-meta">
          {parsed.profileName ? (
            <span className="model-via-pill" title={parsed.profileName}>
              <span>{parsed.profileName}</span>
            </span>
          ) : null}
          {reasoningEffortLabel ? <span className="model-option-tag">{reasoningEffortLabel}</span> : null}
        </span>
      ) : null}
      {detail ? <small>{detail}</small> : null}
    </span>
  );
}

/** Calm setup link shown inside the Orbyn Harness group when 0 API providers are connected. */
export function HarnessEmptySetupRow({ onNavigate }: { onNavigate?(): void }) {
  const href = routeHref({ name: "settings", section: "harness" });
  return (
    <div className="model-state-row model-harness-setup" role="status">
      <span className="model-row-text">
        <b>No API provider connected</b>
        <small>Connect an API key or local server to run Orbyn’s built-in coding agent.</small>
      </span>
      <span className="model-state-actions">
        <a
          className="native-btn native-btn-secondary native-btn-sm"
          href={href}
          onClick={(event) => {
            if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
              event.preventDefault();
              onNavigate?.();
              navigate({ name: "settings", section: "harness" });
            }
          }}
        >
          Set up API key
        </a>
      </span>
    </div>
  );
}
