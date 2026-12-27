import { Search, X } from "lucide-react";
import { useRef, type JSX } from "react";

export interface SearchPillProps {
  value: string;
  onChange(value: string): void;
  placeholder?: string;
  shortcut?: string;
  ariaLabel?: string;
  onClear?(): void;
  disabled?: boolean;
  className?: string;
  id?: string;
  role?: "combobox";
  ariaExpanded?: boolean;
  ariaControls?: string;
  ariaActiveDescendant?: string;
}

export function SearchPill({
  value,
  onChange,
  placeholder = "Search…",
  shortcut,
  ariaLabel,
  onClear,
  disabled = false,
  className,
  id,
  role,
  ariaExpanded,
  ariaControls,
  ariaActiveDescendant,
}: SearchPillProps): JSX.Element {
  const inputRef = useRef<HTMLInputElement>(null);
  const classes = className ? `native-search-pill ${className}` : "native-search-pill";
  const hasValue = value.length > 0;

  const handleClear = () => {
    onChange("");
    onClear?.();
    inputRef.current?.focus();
  };

  return (
    <div className={classes} data-disabled={disabled ? "true" : undefined}>
      <Search size={14} strokeWidth={1.5} className="native-search-icon" aria-hidden="true" />
      <input
        ref={inputRef}
        id={id}
        type="search"
        role={role}
        aria-expanded={ariaExpanded}
        aria-controls={ariaControls}
        aria-activedescendant={ariaActiveDescendant}
        value={value}
        disabled={disabled}
        placeholder={placeholder}
        aria-label={ariaLabel ?? placeholder}
        className="native-search-input"
        onChange={(event) => onChange(event.target.value)}
      />
      {hasValue ? (
        <button
          type="button"
          className="native-search-clear"
          aria-label="Clear search"
          disabled={disabled}
          onClick={handleClear}
        >
          <X size={12} strokeWidth={1.75} aria-hidden="true" />
        </button>
      ) : shortcut ? (
        <kbd className="native-search-shortcut" aria-hidden="true">
          {shortcut}
        </kbd>
      ) : null}
    </div>
  );
}
