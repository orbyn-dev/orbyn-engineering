import type { JSX } from "react";

export type ThemePreviewMode = "system" | "light" | "dark" | "dim";

export interface ThemePreviewCardProps {
  mode: ThemePreviewMode;
  label: string;
  selected: boolean;
  onSelect(mode: ThemePreviewMode): void;
  disabled?: boolean;
  className?: string;
}

export function ThemePreviewCard({
  mode,
  label,
  selected,
  onSelect,
  disabled = false,
  className,
}: ThemePreviewCardProps): JSX.Element {
  const classes = [
    "native-theme-card",
    `native-theme-card-${mode}`,
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      disabled={disabled}
      className={classes}
      data-mode={mode}
      data-selected={selected ? "true" : "false"}
      onClick={() => {
        if (!disabled) onSelect(mode);
      }}
    >
      <span className="native-theme-thumb" aria-hidden="true">
        <span className="native-theme-sidebar">
          <span className="native-theme-dots">
            <span className="native-theme-dot" />
            <span className="native-theme-dot" />
            <span className="native-theme-dot" />
          </span>
          <span className="native-theme-bar native-theme-bar-active" />
          <span className="native-theme-bar" />
          <span className="native-theme-bar native-theme-bar-short" />
        </span>
        <span className="native-theme-canvas">
          <span className="native-theme-lines">
            <span className="native-theme-line native-theme-line-title" />
            <span className="native-theme-line" />
            <span className="native-theme-line native-theme-line-short" />
          </span>
          <span className="native-theme-composer">
            <span className="native-theme-composer-pill" />
          </span>
        </span>
      </span>
      <span className="native-theme-label">{label}</span>
    </button>
  );
}
