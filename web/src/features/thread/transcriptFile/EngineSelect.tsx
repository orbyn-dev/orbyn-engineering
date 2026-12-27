import { Check, ChevronDown } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { EngineStatus } from "../../../api/types";

/** The engines the project allows, the project's default marked, and one chosen for the imported thread. */
export function EngineSelect({
  engines,
  value,
  defaultEngine,
  note,
  disabled,
  onChange,
}: {
  engines: readonly EngineStatus[];
  value: string;
  defaultEngine: string | null;
  note: string | null;
  disabled: boolean;
  onChange(engine: string): void;
}) {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const optionRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const pendingFocusIndex = useRef<number | null>(null);
  const chosen = engines.find((engine) => engine.id === value);
  const chosenLabel = chosen?.name ?? "Choose an engine";

  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      if (!wrap.current?.contains(event.target as Node | null)) setOpen(false);
    };
    document.addEventListener("pointerdown", away, true);
    return () => document.removeEventListener("pointerdown", away, true);
  }, [open]);

  useEffect(() => {
    if (!open || pendingFocusIndex.current === null) return;
    const idx = pendingFocusIndex.current;
    pendingFocusIndex.current = null;
    optionRefs.current[idx]?.focus();
  }, [open]);

  const close = () => {
    setOpen(false);
    button.current?.focus();
  };

  const focusOption = (index: number) => {
    if (engines.length === 0) return;
    const clamped = ((index % engines.length) + engines.length) % engines.length;
    optionRefs.current[clamped]?.focus();
  };

  const key = (event: KeyboardEvent<HTMLDivElement>) => {
    if (open && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
      return;
    }
    if (disabled || engines.length === 0) return;
    const selectedIdx = engines.findIndex((engine) => engine.id === value);
    if (!open) {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      event.preventDefault();
      pendingFocusIndex.current = selectedIdx >= 0 ? selectedIdx : event.key === "ArrowUp" ? engines.length - 1 : 0;
      setOpen(true);
      return;
    }
    const activeIdx = optionRefs.current.findIndex((el) => el === document.activeElement);
    const next =
      event.key === "ArrowDown" ? (activeIdx >= 0 ? activeIdx + 1 : selectedIdx >= 0 ? selectedIdx : 0) :
      event.key === "ArrowUp" ? (activeIdx >= 0 ? activeIdx - 1 : selectedIdx >= 0 ? selectedIdx : engines.length - 1) :
      event.key === "Home" ? 0 :
      event.key === "End" ? engines.length - 1 : null;
    if (next === null) return;
    event.preventDefault();
    focusOption(next);
  };

  return (
    <div className="transcript-engine" onKeyDown={key}>
      <div className="transcript-engine-row">
        <span className="transcript-label">Engine</span>
        <div ref={wrap} className="transcript-engine-picker">
          <button
            ref={button}
            type="button"
            className="transcript-engine-button"
            role="combobox"
            aria-label={`Engine: ${chosenLabel}`}
            aria-haspopup="listbox"
            aria-expanded={open}
            disabled={disabled}
            onClick={() => setOpen((current) => !current)}
          >
            <span>{chosenLabel}</span>
            <ChevronDown size={14} aria-hidden />
          </button>
          {open ? (
            <div className="transcript-engine-menu" role="listbox" aria-label="Engine">
              {engines.map((engine, index) => (
                <button
                  key={engine.id}
                  ref={(el) => {
                    optionRefs.current[index] = el;
                  }}
                  type="button"
                  role="option"
                  aria-selected={engine.id === value}
                  onClick={() => {
                    onChange(engine.id);
                    close();
                  }}
                >
                  <span className="transcript-engine-check" aria-hidden>
                    {engine.id === value ? <Check size={14} /> : null}
                  </span>
                  <span className="transcript-engine-name">{engine.name}</span>
                  {engine.id === defaultEngine ? <span className="transcript-engine-default">Project default</span> : null}
                </button>
              ))}
            </div>
          ) : null}
        </div>
      </div>
      {note ? <p className="transcript-engine-note">{note}</p> : null}
    </div>
  );
}
