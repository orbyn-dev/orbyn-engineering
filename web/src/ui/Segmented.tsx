import { useEffect, useRef } from "react";

/** A short list of exclusive choices shown side by side; arrow keys move the choice. */
export function Segmented<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: { value: T; label: string; disabled?: boolean; why?: string }[];
  onChange(value: T): void;
}) {
  const group = useRef<HTMLDivElement>(null);
  const pendingRestore = useRef(false);
  const sawDisabled = useRef(false);
  const expireTimer = useRef<number | null>(null);
  const clearExpire = () => {
    if (expireTimer.current !== null) {
      window.clearTimeout(expireTimer.current);
      expireTimer.current = null;
    }
  };
  const armPendingRestore = () => {
    pendingRestore.current = true;
    clearExpire();
    expireTimer.current = window.setTimeout(() => {
      expireTimer.current = null;
      if (!sawDisabled.current) pendingRestore.current = false;
    }, 0);
  };
  const blocked =
    options.length > 0 &&
    (options.every((option) => option.disabled) ||
      options.some((option) => option.value === value && option.disabled));

  useEffect(() => clearExpire, []);

  useEffect(() => {
    if (blocked) {
      if (pendingRestore.current || group.current?.contains(document.activeElement)) {
        pendingRestore.current = true;
        sawDisabled.current = true;
        clearExpire();
      }
      return;
    }
    const shouldRestore = pendingRestore.current && sawDisabled.current;
    pendingRestore.current = false;
    sawDisabled.current = false;
    clearExpire();
    if (!shouldRestore) return;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || group.current?.contains(active)) {
      const target =
        group.current?.querySelector<HTMLButtonElement>('[role="radio"][aria-checked="true"]:not(:disabled)') ??
        group.current?.querySelector<HTMLButtonElement>('[role="radio"]:not(:disabled)');
      target?.focus({ preventScroll: true });
    }
  }, [blocked, value]);

  return (
    <div
      ref={group}
      className="segmented"
      role="radiogroup"
      aria-label={label}
      onKeyDown={(event) => {
        const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
        if (!step) return;
        event.preventDefault();
        const at = options.findIndex((option) => option.value === value);
        // The next choice that is not disabled, in the direction asked.
        const next = Array.from({ length: options.length }, (_, n) => options[(at + step * (n + 1) + options.length * options.length) % options.length]).find((option) => option && !option.disabled);
        if (!next || next.value === value) return;
        armPendingRestore();
        onChange(next.value);
        requestAnimationFrame(() => {
          const active = document.activeElement;
          if (!active || active === document.body || active === document.documentElement || group.current?.contains(active)) {
            group.current?.querySelector<HTMLElement>('[aria-checked="true"]:not(:disabled)')?.focus({ preventScroll: true });
          }
        });
      }}
    >
      {options.map((option, at) => (
        <button
          key={option.value}
          type="button"
          role="radio"
          aria-checked={option.value === value}
          disabled={option.disabled}
          title={option.disabled ? option.why : undefined}
          tabIndex={option.value === value || (at === 0 && !options.some((entry) => entry.value === value)) ? 0 : -1}
          onClick={() => {
            armPendingRestore();
            onChange(option.value);
          }}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
