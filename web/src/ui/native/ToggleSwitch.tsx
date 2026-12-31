import { useId, type JSX, type Ref } from "react";

export interface ToggleSwitchProps {
  ref?: Ref<HTMLButtonElement>;
  checked: boolean;
  onChange(checked: boolean): void;
  label: string;
  ariaLabel?: string;
  ariaDescribedBy?: string;
  description?: string;
  hideLabel?: boolean;
  disabled?: boolean;
  ariaDisabled?: boolean;
  id?: string;
  className?: string;
}

export function ToggleSwitch({
  ref,
  checked,
  onChange,
  label,
  ariaLabel,
  ariaDescribedBy,
  description,
  hideLabel = false,
  disabled = false,
  ariaDisabled = false,
  id,
  className,
}: ToggleSwitchProps): JSX.Element {
  const generatedId = useId();
  const switchId = id ?? generatedId;
  const labelId = `${switchId}-label`;
  const descId = description ? `${switchId}-desc` : undefined;
  const describedBy = [hideLabel ? undefined : descId, ariaDescribedBy].filter(Boolean).join(" ") || undefined;
  const interactionDisabled = disabled || ariaDisabled;

  const classes = className ? `native-toggle-row ${className}` : "native-toggle-row";

  const handleToggle = () => {
    if (interactionDisabled) return;
    onChange(!checked);
  };

  return (
    <div className={classes} data-disabled={interactionDisabled ? "true" : undefined}>
      {hideLabel ? null : (
        <div className="native-toggle-copy">
          <label id={labelId} htmlFor={switchId} className="native-toggle-label">
            {label}
          </label>
          {description ? (
            <span id={descId} className="native-toggle-description">
              {description}
            </span>
          ) : null}
        </div>
      )}
      <button
        ref={ref}
        id={switchId}
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={ariaLabel ?? (hideLabel ? label : undefined)}
        aria-labelledby={ariaLabel || hideLabel ? undefined : labelId}
        aria-describedby={describedBy}
        disabled={disabled}
        aria-disabled={ariaDisabled || undefined}
        className="native-toggle-track"
        data-checked={checked ? "true" : "false"}
        onClick={handleToggle}
      >
        <span className="native-toggle-thumb" aria-hidden="true" />
      </button>
    </div>
  );
}
