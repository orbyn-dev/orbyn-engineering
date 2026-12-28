import { useEffect, useRef, useState } from "react";
import { FilePlus2, Folder, FolderPlus } from "lucide-react";
import { FileTypeIcon } from "../../../content";

export interface InlineEntryInputProps {
  kind: "create_file" | "create_directory" | "move";
  directory?: boolean;
  initialValue: string;
  selectStem?: boolean;
  level: number;
  busy: boolean;
  error: string;
  label: string;
  placeholder: string;
  onClearError(): void;
  onCommit(value: string, restoreFocus?: boolean): Promise<boolean>;
  onCancel(restoreFocus?: boolean): void;
}

/**
 * Crisp inline tree input for New File, New Folder, and Rename.
 * Pre-selects filename stem before extension on rename, commits on Enter,
 * cancels on Escape, and guards blur against double-submit.
 */
export function InlineEntryInput({
  kind,
  directory = false,
  initialValue,
  selectStem = false,
  level,
  busy,
  error,
  label,
  placeholder,
  onClearError,
  onCommit,
  onCancel,
}: InlineEntryInputProps) {
  const [value, setValue] = useState(initialValue);
  const inputRef = useRef<HTMLInputElement>(null);
  const inFlightRef = useRef(false);
  const cancelledRef = useRef(false);

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.focus();
    if (initialValue) {
      if (selectStem && !directory) {
        const dot = initialValue.lastIndexOf(".");
        const end = dot > 0 ? dot : initialValue.length;
        el.setSelectionRange(0, end);
      } else {
        el.select();
      }
    }
  }, [initialValue, selectStem, directory]);

  async function submit(raw: string, restoreFocus: boolean) {
    if (inFlightRef.current || cancelledRef.current || busy) return;
    const trimmed = raw.trim();
    if (!trimmed || (kind === "move" && trimmed === initialValue)) {
      cancelledRef.current = true;
      onCancel(restoreFocus);
      return;
    }
    inFlightRef.current = true;
    try {
      const ok = await onCommit(trimmed, restoreFocus);
      if (!ok) {
        inFlightRef.current = false;
        requestAnimationFrame(() => inputRef.current?.focus());
      }
    } catch {
      inFlightRef.current = false;
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }

  return (
    <div className="code-inline-wrap">
      <div
        className="code-inline-row"
        style={{ paddingInlineStart: 10 + level * 14 }}
      >
        {level > 0 && (
          <span className="code-tree-guides" aria-hidden="true">
            {Array.from({ length: level }, (_, idx) => (
              <span key={idx} className="code-tree-guide" style={{ insetInlineStart: 16 + idx * 14 }} />
            ))}
          </span>
        )}
        <span className="code-tree-chev-spacer" aria-hidden="true" />
        {kind === "create_directory" || (kind === "move" && directory) ? (
          <FolderPlus size={14} className="code-tree-icon" aria-hidden="true" />
        ) : kind === "create_file" ? (
          <FilePlus2 size={14} className="code-tree-icon" aria-hidden="true" />
        ) : value.trim() ? (
          <FileTypeIcon path={value.trim()} size={14} className="code-tree-icon" />
        ) : (
          <Folder size={14} className="code-tree-icon" aria-hidden="true" />
        )}
        <input
          ref={inputRef}
          type="text"
          className="code-input code-inline-input"
          aria-label={label}
          aria-invalid={Boolean(error) || undefined}
          placeholder={placeholder}
          value={value}
          disabled={busy}
          onChange={(e) => {
            setValue(e.target.value);
            if (error) onClearError();
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") {
              e.preventDefault();
              e.stopPropagation();
              void submit(value, true);
            } else if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              cancelledRef.current = true;
              onCancel(true);
            }
          }}
          onBlur={() => {
            if (inFlightRef.current || cancelledRef.current || busy) return;
            const trimmed = value.trim();
            if (error || !trimmed || (kind === "move" && trimmed === initialValue)) {
              cancelledRef.current = true;
              onCancel(false);
              return;
            }
            void submit(value, false);
          }}
        />
      </div>
      {error && <p className="code-inline-error" role="alert">{error}</p>}
    </div>
  );
}
