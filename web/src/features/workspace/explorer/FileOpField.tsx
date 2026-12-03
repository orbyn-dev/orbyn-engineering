import { useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";

function selectionOf(value: string, beforeExtension: boolean): [number, number] {
  if (!beforeExtension) return [0, value.length];
  const dot = value.lastIndexOf(".");
  return dot > 0 ? [0, dot] : [0, value.length];
}

/**
 * The explorer's one-line name field: an empty name for New file/New folder, or a row's label for Rename. It keeps
 * the name in the row, scrolls a long name to its end, and says a refusal under itself without closing.
 */
export function FileOpField({
  label,
  initial = "",
  beforeExtension = false,
  scrollEnd = false,
  busy,
  error,
  className,
  onSubmit,
  onCancel,
}: {
  label: string;
  initial?: string;
  /** Rename selects the name before its extension, so typing replaces it and keeps the extension. */
  beforeExtension?: boolean;
  scrollEnd?: boolean;
  busy: boolean;
  error: string | null;
  className?: string;
  onSubmit(value: string): void;
  onCancel(): void;
}) {
  const [value, setValue] = useState(initial);
  const input = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    const element = input.current;
    if (!element) return;
    element.focus();
    const [start, end] = selectionOf(initial, beforeExtension);
    element.setSelectionRange(start, end);
    if (scrollEnd) element.scrollLeft = element.scrollWidth;
  }, [initial, beforeExtension, scrollEnd]);
  const sizeToEnd = (element: HTMLInputElement) => {
    if (scrollEnd) element.scrollLeft = element.scrollWidth;
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      if (!busy) onSubmit(value);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (!busy) onCancel();
    }
  };
  return (
    <div className={["x2field", className ?? ""].filter(Boolean).join(" ")}>
      <input
        ref={input}
        className="x2field-input"
        aria-label={label}
        aria-invalid={error ? true : undefined}
        value={value}
        disabled={busy}
        spellCheck={false}
        autoComplete="off"
        onChange={(event) => {
          setValue(event.currentTarget.value);
          sizeToEnd(event.currentTarget);
        }}
        onKeyDown={onKeyDown}
      />
      {error ? (
        <p className="x2field-error" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** The New file/New folder field, drawn as the first row inside the folder it will fill. */
export function FileOpCreateRow({
  depth,
  label,
  busy,
  error,
  onSubmit,
  onCancel,
}: {
  depth: number;
  label: string;
  busy: boolean;
  error: string | null;
  onSubmit(value: string): void;
  onCancel(): void;
}): ReactNode {
  const style = { "--d": depth } as CSSProperties;
  return (
    <div className="x2field-row" style={style} role="treeitem" aria-level={depth + 1} aria-label={label}>
      <FileOpField label={label} scrollEnd busy={busy} error={error} onSubmit={onSubmit} onCancel={onCancel} />
    </div>
  );
}
