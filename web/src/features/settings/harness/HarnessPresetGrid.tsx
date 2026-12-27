import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { HARNESS_PRESETS, type HarnessPreset, type HarnessPresetId } from "./harnessPresets";

export interface HarnessPresetGridProps {
  selectedId?: HarnessPresetId | null;
  disabled?: boolean;
  onSelect(preset: HarnessPreset, trigger?: HTMLButtonElement): void;
}

export function HarnessPresetGrid({ selectedId = null, disabled = false, onSelect }: HarnessPresetGridProps) {
  return (
    <div className="oh-preset-grid" role="group" aria-label="Quick-connect API provider presets">
      {HARNESS_PRESETS.map((preset) => {
        const active = selectedId === preset.id;
        return (
          <button
            key={preset.id}
            type="button"
            className="oh-preset-card"
            aria-label={`${preset.title} — ${preset.subtitle}`}
            data-active={active ? "true" : undefined}
            aria-pressed={active}
            disabled={disabled}
            onClick={(event) => onSelect(preset, event.currentTarget)}
          >
            <span className="oh-logo-tile" aria-hidden="true">
              <ProviderLogo provider={preset.brand} size={20} decorative />
            </span>
            <span className="oh-preset-copy">
              <span className="oh-preset-title">{preset.title}</span>
              <span className="oh-preset-sub">{preset.subtitle}</span>
            </span>
          </button>
        );
      })}
    </div>
  );
}
