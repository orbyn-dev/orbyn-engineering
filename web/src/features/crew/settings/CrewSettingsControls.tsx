import { ChevronRight } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { NativeButton, type NativeSelectOption } from "../../../ui/native";
import { useCrewProfileWrites } from "../home/crewProfileStore";

/** Shared rows, controls and save feedback for the Crew settings page. */
export const TURN_LIMIT_OPTIONS = [12, 24, 40, 60] as const;
export const WORKTREE_CLEANUP_OPTIONS: readonly NativeSelectOption[] = [
  { value: "on_archive", label: "When thread is archived" },
  { value: "on_complete", label: "When task finishes" },
  { value: "manual", label: "Manually" },
];

export function SettingLine({ id, layout, title, description, scope, children }: { id?: string; layout?: "stacked"; title: string; description: string; scope?: string; children: ReactNode }) {
  return (
    <div id={id} tabIndex={id ? -1 : undefined} className="crew-setting-row" data-layout={layout}>
      <div className="crew-setting-text">
        <span className="crew-setting-title">{title}</span>
        <span className="crew-setting-desc">{description}</span>
        {scope ? <span className="crew-setting-desc">{scope}</span> : null}
      </div>
      <div className="crew-setting-control">{children}</div>
    </div>
  );
}

export function CrewSegmented<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: readonly { value: T; label: string }[]; onChange(value: T): void }) {
  const listRef = useRef<HTMLDivElement>(null);
  const rafRef = useRef<number | null>(null);
  useEffect(() => () => {
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
  }, []);
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const currentIndex = Math.max(0, options.findIndex((option) => option.value === value));
    const nextOption = options[(currentIndex + step + options.length) % options.length];
    if (!nextOption || nextOption.value === value) return;
    onChange(nextOption.value);
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
    });
  };

  return (
    <div ref={listRef} className="crew-segmented" role="tablist" aria-label={label} onKeyDown={onKeyDown}>
      {options.map((option, index) => {
        const selected = option.value === value;
        return (
          <button key={option.value} type="button" role="tab" aria-selected={selected} tabIndex={selected || (index === 0 && !options.some((entry) => entry.value === value)) ? 0 : -1} onClick={() => onChange(option.value)}>
            {option.label}
          </button>
        );
      })}
    </div>
  );
}

export function CrewAdvancedGroup({ id, label, summary, defaultOpen = false, children }: { id: string; label: string; summary: string; defaultOpen?: boolean; children: ReactNode }) {
  const bodyId = useId();
  const summaryId = useId();
  const [open, setOpen] = useState(defaultOpen);
  const rootRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const node = rootRef.current;
    if (!node) return;
    const onReveal = () => setOpen(true);
    node.addEventListener("reveal-setting", onReveal);
    return () => node.removeEventListener("reveal-setting", onReveal);
  }, []);

  return (
    <section ref={rootRef} className="crew-adv" id={id}>
      <button type="button" className="crew-adv-toggle" aria-label={label} aria-describedby={summaryId} aria-expanded={open} aria-controls={bodyId} onClick={() => setOpen((was) => !was)}>
        <ChevronRight size={14} aria-hidden className="crew-adv-chevron" data-open={open || undefined} />
        <span className="crew-adv-label">{label}</span>
        <span id={summaryId} className="crew-adv-summary">{summary}</span>
      </button>
      <div id={bodyId} className="crew-adv-body" hidden={!open}>
        {children}
      </div>
    </section>
  );
}

export function CrewSaveFeedback({ projectId, label }: { projectId: string | null; label: string }) {
  const status = useCrewProfileWrites((writes) => writes.get(projectId));
  if (!status) return null;
  if (status.state === "failed") {
    return <div role="alert" className="field-error">
      Couldn’t save changes for {label}. <NativeButton variant="secondary" size="sm" onClick={status.retry}>Retry</NativeButton>
    </div>;
  }
  return <span role="status" className="crew-setting-desc">{label} · {status.state === "saving" ? "Saving…" : "Saved"}</span>;
}
