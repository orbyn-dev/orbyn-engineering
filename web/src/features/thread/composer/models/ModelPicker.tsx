import { toolbarModel } from "../composerConstants";
import { Check, ChevronDown, Search } from "lucide-react";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import type { EngineStatus } from "../../../../api/types";
import { useCommand } from "../../../../product/shell/shortcuts";
import { isOllamaProxyModel, isPreviewProvider, ProviderLogo, resolveProviderBrand } from "../../../../product/ui/ProviderLogo";
import {
  engineGap, pickerGap, PickerGapRow, useEngineHosts,
  type Gap, type HostRow,
} from "../../../enginehost";
import { isOrbynHarnessEngine, parseHarnessModel } from "../../../../product/engines/harnessModel";
import { NotVerifiedLabel, notVerifiedId, useNotVerified } from "../../../../product/engines/notVerified";
import { acpStartGap, engineSignedOut } from "./acpPickerStates";
import { HarnessEmptySetupRow, HarnessModelOptionContent } from "./HarnessPickerRows";
import { formatCapabilityLabel } from "./modelMatching";
import { ModelReadinessSection } from "./ModelReadiness";
import { useSelectedModelReveal } from "./useSelectedModelReveal";
import { UnmanagedLabel } from "../../../../product/engines/UnmanagedLabel";
import { isUnmanaged } from "../../../../product/engines/unmanaged";
import { closingProps, Presence } from "../../../../ui/Presence";
import { tabbables } from "../../../../ui/focusReturn";
import { usePopover } from "../../../../ui/usePopover";
import {
  matchSelectedModelId,
  modelKey,
  resolveModel,
  shortModelName,
  useEngineModels,
  useModelStore,
  type PickerRow,
} from "../../../../product/state/modelStore";

const MARGIN = 6;
const GAP = 4;

export type FloatingSide = "below" | "above" | "beside";

/** Below, above, then beside the trigger, kept inside the window, as the reference does. */
export function chooseSide(anchor: DOMRect, height: number, viewport: { height: number }): FloatingSide {
  if (anchor.bottom + GAP + height <= viewport.height - MARGIN) return "below";
  if (anchor.top - GAP - height >= MARGIN) return "above";
  return "beside";
}

/** Where the panel goes on a side. The side stays put while the content's height changes. */
export function placeFloating(
  anchor: DOMRect,
  size: { width: number; height: number },
  viewport: { width: number; height: number },
  side: FloatingSide = chooseSide(anchor, size.height, viewport),
): { left: number; top: number; origin: string } {
  const clampLeft = (left: number) => Math.max(MARGIN, Math.min(viewport.width - size.width - MARGIN, left));
  const clampTop = (top: number) => Math.max(MARGIN, Math.min(viewport.height - size.height - MARGIN, top));
  if (side === "below") return { left: clampLeft(anchor.left), top: clampTop(anchor.bottom + GAP), origin: "top left" };
  if (side === "above") {
    return { left: clampLeft(anchor.left), top: clampTop(anchor.top - GAP - size.height), origin: "bottom left" };
  }
  const leftSide = anchor.left - GAP - size.width;
  if (leftSide >= MARGIN) return { left: clampLeft(leftSide), top: clampTop(anchor.top), origin: "right center" };
  return { left: clampLeft(anchor.left), top: clampTop(anchor.top), origin: "top left" };
}

export function FloatingPicker({
  anchor,
  label,
  className,
  container,
  closing,
  panelRef,
  onKeyDown,
  children,
}: {
  anchor: DOMRect;
  label: string;
  className: string;
  container?: HTMLElement | null;
  /** Set by `Presence` while the panel fades out: it takes no focus or pointer. */
  closing?: boolean;
  /** The panel's element, for `usePopover`, which owns closing and focus. */
  panelRef: RefObject<HTMLDivElement | null>;
  onKeyDown?(event: React.KeyboardEvent<HTMLDivElement>): void;
  children: ReactNode;
}) {
  const ref = panelRef;
  const side = useRef<FloatingSide | null>(null);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const viewport = { width: window.innerWidth, height: window.innerHeight };
    // Chosen once for the panel's bounded height so switching tabs cannot move it, while ignoring
    // viewport-filling overflow clamps (e.g. calc(100dvh - 12px)) that would force "beside".
    const maxHeight = Number.parseFloat(getComputedStyle(element).maxHeight) || 0;
    const boundedMax = maxHeight > 0 && maxHeight < viewport.height - MARGIN * 4 ? maxHeight : 0;
    const tallest = Math.max(element.offsetHeight, boundedMax);
    const placement = side.current ??= chooseSide(anchor, tallest, viewport);
    // Readiness rows can arrive without a parent render. Keep the same side and clamp again.
    const position = () => {
      const place = placeFloating(anchor, { width: element.offsetWidth, height: element.offsetHeight }, viewport, placement);
      element.style.left = `${place.left}px`;
      element.style.top = `${place.top}px`;
      element.style.transformOrigin = place.origin;
    };
    position();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(position);
    observer.observe(element);
    return () => observer.disconnect();
  }, [anchor, ref]);
  return createPortal(
    <div ref={ref} className={className} role="dialog" aria-label={label} onKeyDown={onKeyDown} {...closingProps(closing)}>
      {children}
    </div>,
    container ?? document.body,
  );
}

interface Selection {
  engine: string;
  model: string | null;
}

const ALL = "all";

export { formatCapabilityLabel, matchSelectedModelId };

interface PickerSection {
  key: string;
  engine: EngineStatus;
  name: string;
  host: HostRow | null;
}

interface SectionRow {
  row: PickerRow;
  section: PickerSection;
}

type SectionState = { kind: "gap"; gap: Gap; host: HostRow | null };

const signedOut = engineSignedOut;

/** What stops the engine itself, whatever path is chosen: not installed, or signed out in its own terminal. */
function engineState(engine: EngineStatus, host: HostRow | null): Gap | null {
  if (!engine.installed) return engineGap(engine, host);
  if (signedOut(engine)) {
    return {
      kind: "expired",
      title: "Signed out",
      sentence: "Sign in to Claude Code in a terminal, then try again.",
      chip: { label: "Signed out", tone: "plain" },
      action: null,
    };
  }
  return null;
}

/** One consolidated Claude section, clean Orbyn Harness group, or one section for every other engine. */
function sectionsOf(engines: readonly EngineStatus[], hosts: HostRow[] | null): PickerSection[] {
  return engines.map((engine): PickerSection => {
    const host = hosts?.find((row) => row.id === engine.id) ?? null;
    if (engine.id === "claude" && !engine.instance_of) {
      return { key: engine.id, engine, name: "Claude", host };
    }
    if (isOrbynHarnessEngine(engine.id)) {
      return { key: engine.id, engine, name: "Orbyn Harness", host };
    }
    return { key: engine.id, engine, name: engine.name, host };
  });
}

function sectionState(section: PickerSection): SectionState | null {
  if (isOrbynHarnessEngine(section.engine.id)) return null;
  if (section.engine.id === "claude" || section.engine.instance_of === "claude") {
    const own = engineState(section.engine, section.host);
    if (own) return { kind: "gap", gap: own, host: section.host };
  }
  const gap = pickerGap(section.engine, section.host) ?? acpStartGap(section.engine);
  return gap ? { kind: "gap", gap, host: section.host } : null;
}

export function ModelPopover({
  engines,
  selected,
  anchor,
  portalContainer,
  trigger,
  onPick,
  closing,
  onClose,
}: {
  engines: EngineStatus[];
  selected: Selection;
  anchor: DOMRect;
  closing?: boolean;
  portalContainer?: HTMLElement | null;
  /** The button that opened it, where focus returns. */
  trigger(): HTMLElement | null | undefined;
  onPick(selection: Selection): void;
  onClose(): void;
}) {
  const byEngine = useModelStore((state) => state.byEngine);
  const loadingByEngine = useModelStore((state) => state.loading);
  const errorByEngine = useModelStore((state) => state.errors);
  const load = useModelStore((state) => state.load);
  const { hosts } = useEngineHosts();
  const notVerified = useNotVerified(engines);
  // The word waits for the service's list and belongs to ACP engines only; the group is described by it, so a screen reader hears it too.
  const showNotVerified = (section: PickerSection) => section.engine.tier === "acp" && notVerified.has(section.engine.id);
  const [chip, setChip] = useState(ALL);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(-1);
  const [more, setMore] = useState({ above: false, below: false });
  const listId = useId();
  const input = useRef<HTMLInputElement>(null);
  const chips = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const readiness = useRef<HTMLElement>(null);
  // Checks arrive independently. Include only the enabled actions present when Tab is pressed.
  const stops = () => [
    { root: search, focus: () => input.current?.focus() },
    { root: chips, focus: () => chips.current?.querySelector<HTMLElement>('button[tabindex="0"]')?.focus() },
    ...(readiness.current ? tabbables(readiness.current) : []).map((button) => ({
      root: { current: button }, focus: () => button.focus(),
    })),
  ];
  const popover = usePopover({
    kind: "menu",
    root: panel,
    trigger,
    closing,
    stops,
    onClose,
  });

  useLayoutEffect(() => input.current?.focus(), []);
  useEffect(() => {
    for (const engine of engines) void load(engine.id);
  }, [engines, load]);

  const sections = useMemo(() => sectionsOf(engines, hosts), [engines, hosts]);
  const searching = query.trim() !== "";
  // Typing searches every provider, so All is the chip that shows as chosen then.
  const shownChip = searching ? ALL : chip;
  const allRows = useMemo<SectionRow[]>(
    () =>
      sections.flatMap((section) =>
        (byEngine[section.engine.id]?.models ?? []).map((model) => ({
          row: { engine: section.engine.id, model },
          section,
        })),
      ),
    [sections, byEngine],
  );
  const rows = useMemo<SectionRow[]>(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (searching) {
      return allRows.filter(({ row, section }) =>
        words.every((word) => `${row.model.label} ${row.model.id} ${row.engine} ${section.name}`.toLowerCase().includes(word)));
    }
    return chip === ALL ? allRows : allRows.filter((entry) => entry.section.key === chip);
  }, [searching, query, allRows, chip]);
  // An engine whose host is not ready shows one state row in place of its models. None while searching: the rows are
  // not models, so there is nothing to find in them.
  const visible = useMemo(
    () =>
      sections
        .filter((section) => searching || chip === ALL || section.key === chip)
        .map((section) => {
          const groupRows = rows.filter((entry) => entry.section.key === section.key);
          const entry = byEngine[section.engine.id];
          const hasError = Boolean(entry?.error || errorByEngine[section.engine.id]);
          const harnessEmpty =
            isOrbynHarnessEngine(section.engine.id)
            && !searching
            && groupRows.length === 0
            && !loadingByEngine[section.engine.id]
            && !hasError
            && (entry !== undefined || section.engine.auth === "logged_out");
          return {
            section,
            rows: groupRows,
            state: searching ? null : sectionState(section),
            harnessEmpty,
          };
        })
        .filter((entry) => entry.rows.length > 0 || entry.state !== null || entry.harnessEmpty),
    [sections, rows, searching, chip, byEngine, loadingByEngine, errorByEngine],
  );
  const ordered = visible.flatMap((entry) => (entry.state ? [] : entry.rows));
  const indexOf = new Map(ordered.map((entry, at) => [entry, at]));
  const ids = [ALL, ...sections.map((section) => section.key)];
  const pathSection = sections.find((section) => section.key === chip);
  const pick = (entry: SectionRow) => {
    popover.dismiss("select");
    onPick({ engine: entry.section.engine.id, model: entry.row.model.id });
  };
  const chooseChip = (id: string) => {
    setChip(id);
    // A chip applies to the whole list, so it clears what was typed.
    setQuery("");
    setActive(-1);
    list.current?.scrollTo?.({ top: 0 });
  };

  // The fades say there is more: below at the top, above at the end, both between.
  const measure = useCallback(() => {
    const element = list.current;
    if (element) {
      const above = element.scrollTop > 1;
      const below = element.scrollTop + element.clientHeight < element.scrollHeight - 1;
      setMore((current) => (current.above === above && current.below === below ? current : { above, below }));
    }
  }, []);
  const selectedModelId = useMemo(
    () => isOrbynHarnessEngine(selected.engine) && selected.model !== null
      ? selected.model : matchSelectedModelId(selected.model, byEngine[selected.engine]?.models ?? []),
    [byEngine, selected.engine, selected.model],
  );
  const isSelected = (entry: SectionRow) =>
    entry.row.engine === selected.engine && entry.row.model.id === selectedModelId;
  const selectedIndex = selectedModelId ? ordered.findIndex(isSelected) : -1;
  const { markNavigated, markScrolled, markSearched } = useSelectedModelReveal(list, listId, selectedIndex, searching, closing, measure);

  // ⌘ or Ctrl and a digit is the listed thread.jump shortcut, which the page behind a popover does not get.
  // Both the typed key and the physical key count: on some layouts (AZERTY) the digit row types symbols.
  const keepJumps = (event: React.KeyboardEvent) => {
    if ((event.metaKey || event.ctrlKey) && (/^[1-9]$/.test(event.key) || /^Digit[1-9]$/.test(event.code))) event.preventDefault();
  };
  const onKey = (event: React.KeyboardEvent) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      markNavigated();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive((Math.max(active, step > 0 ? -1 : 0) + step + ordered.length) % Math.max(ordered.length, 1));
    } else if (event.key === "ArrowLeft" && !query) {
      event.preventDefault();
      chips.current?.querySelector<HTMLButtonElement>('button[tabindex="0"]')?.focus();
    } else if (event.key === "Enter") {
      event.preventDefault();
      const entry = ordered[active];
      if (entry) pick(entry);
    }
  };

  useLayoutEffect(measure, [measure, rows.length, engines.length, byEngine]);
  useEffect(() => {
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    if (list.current) observer.observe(list.current);
    return () => observer.disconnect();
  }, [measure]);
  // The row the keyboard is on stays in view; the chosen model reveals when its row mounts or shifts.
  useLayoutEffect(() => {
    const target = active >= 0 ? list.current?.querySelector(`[id="${listId}-${active}"]`) : null;
    target?.scrollIntoView?.({ block: "nearest" });
  }, [active, listId]);

  const errorFor = (id: string) => byEngine[id]?.error ?? errorByEngine[id] ?? null;
  const failure = !searching && pathSection
    ? errorFor(pathSection.engine.id)
    : !searching && sections.length === 1
      ? errorFor(sections[0]!.engine.id)
      : null;
  const loading = engines.some((engine) => Boolean(loadingByEngine[engine.id]) || (byEngine[engine.id] === undefined && !errorByEngine[engine.id])) && ordered.length === 0;
  const engineName = (id: string) => engines.find((engine) => engine.id === id)?.name ?? id;

  return (
    <FloatingPicker anchor={anchor} label="Choose a model" className="model-picker" container={portalContainer} closing={closing} panelRef={panel} onKeyDown={keepJumps}>
      <div ref={search} className="model-search">
        <Search size={14} aria-hidden />
        <input
          ref={input}
          role="combobox"
          aria-label="Search models"
          aria-expanded="true"
          aria-autocomplete="list"
          aria-controls={listId}
          aria-activedescendant={active >= 0 && active < ordered.length ? `${listId}-${active}` : undefined}
          placeholder="Search models"
          value={query}
          onKeyDown={onKey}
          onChange={(event) => {
            if (event.target.value !== "") markSearched();
            setQuery(event.target.value);
            // A row stays highlighted, so Enter never picks one that is not.
            setActive(0);
          }}
        />
      </div>
      <div className="model-chips-row">
        <div
          ref={chips}
          className="model-chips"
          role="toolbar"
          aria-label="Provider"
          onKeyDown={(event) => {
            const buttons = [...event.currentTarget.querySelectorAll<HTMLElement>("button")];
            const at = buttons.indexOf(document.activeElement as HTMLElement);
            if (at < 0) return;
            const next =
              event.key === "ArrowRight" ? (at + 1) % buttons.length
              : event.key === "ArrowLeft" ? (at - 1 + buttons.length) % buttons.length
              : event.key === "Home" ? 0
              : event.key === "End" ? buttons.length - 1
              : -1;
            if (next < 0) return;
            event.preventDefault();
            buttons[next]?.focus();
            buttons[next]?.scrollIntoView?.({ block: "nearest" });
            const id = ids[next];
            if (id) chooseChip(id);
          }}
        >
          {ids.map((id) => {
            const chipEngine = id === ALL ? null : (sections.find((section) => section.key === id)?.engine ?? null);
            const label = id === ALL ? "All" : (sections.find((section) => section.key === id)?.name ?? engineName(id));
            return (
              <button
                key={id}
                type="button"
                className="model-chip"
                aria-label={isUnmanaged(chipEngine) ? `${label} (Unmanaged)` : undefined}
                aria-pressed={shownChip === id}
                aria-controls={listId}
                tabIndex={shownChip === id ? 0 : -1}
                onClick={() => {
                  chooseChip(id);
                  input.current?.focus();
                }}
              >
                {chipEngine ? <ProviderLogo engine={chipEngine} size={14} decorative /> : null}
                {label}
                <UnmanagedLabel engine={chipEngine} variant="chip" />
              </button>
            );
          })}
        </div>
      </div>
      <ModelReadinessSection
        engines={visible
          .filter(({ state, harnessEmpty }) => state == null && !harnessEmpty)
          .map(({ section }) => ({ key: section.key, id: section.engine.id, name: section.name }))}
        hasUsableModels={ordered.length > 0}
        sectionRef={readiness}
        beforeRecheck={() => input.current?.focus({ preventScroll: true })}
      />
      <div className="model-list" data-above={more.above || undefined} data-below={more.below || undefined}>
        <div ref={list} id={listId} className="model-rows" role="listbox" aria-label="Models" onScroll={() => { markScrolled(); measure(); }}>
          {visible.map(({ section, rows: groupRows, state, harnessEmpty }) => (
            <div key={section.key} role="group" aria-label={section.name} aria-describedby={showNotVerified(section) ? notVerifiedId(section.engine.id) : undefined}>
              <div className="model-heading" aria-hidden>
                <span className="model-group-title">
                  <ProviderLogo engine={section.engine} size={16} decorative />
                  <span>{section.name}</span>
                  {isPreviewProvider(section.engine) ? <span className="model-preview-pill">Preview</span> : null}
                </span>
                <UnmanagedLabel engine={section.engine} />
                <NotVerifiedLabel show={showNotVerified(section)} id={notVerifiedId(section.engine.id)} />
              </div>
              {state ? (
                <PickerGapRow gap={state.gap} host={state.host} showChip={state.gap.title !== state.gap.chip.label} />
              ) : harnessEmpty ? (
                <HarnessEmptySetupRow onNavigate={() => popover.dismiss("select")} />
              ) : groupRows.map((entry) => {
                const at = indexOf.get(entry) ?? -1;
                const on = isSelected(entry);
                const isHarness = isOrbynHarnessEngine(section.engine.id);
                const viaOllama = !isHarness && resolveProviderBrand(section.engine) !== "ollama" && isOllamaProxyModel(entry.row.model);
                const reasoningOption =
                  entry.row.model.options.find((option) => option.id === "config:reasoning_effort" || (isHarness && option.id === "effort" && option.values.length > 1))
                  ?? (isHarness ? null : byEngine[section.engine.id]?.options?.find((option) => option.id === "config:reasoning_effort"));
                const reasoningEffortLabel = reasoningOption
                  ? formatCapabilityLabel(reasoningOption.label?.trim() || reasoningOption.id)
                  : null;
                return (
                  <div
                    key={`${section.key}:${modelKey(entry.row.engine, entry.row.model.id)}`}
                    id={`${listId}-${at}`}
                    role="option"
                    aria-selected={on}
                    className="model-row"
                    data-active={at === active || undefined}
                    onPointerMove={() => setActive(at)}
                    onClick={() => pick(entry)}
                  >
                    {isHarness ? (
                      <HarnessModelOptionContent model={entry.row.model} reasoningEffortLabel={reasoningEffortLabel} selected={on} />
                    ) : (
                      <>
                        <span className="model-row-text">
                          <span className="model-option-top">
                            <b>{entry.row.model.label}</b>
                            {reasoningEffortLabel ? <span className="model-option-tag">{reasoningEffortLabel}</span> : null}
                            {viaOllama ? (
                              <span className="model-via-pill">
                                <ProviderLogo provider="ollama" size={12} decorative />
                                <span>via Ollama</span>
                              </span>
                            ) : null}
                          </span>
                          {entry.row.model.description ? <small>{entry.row.model.description}</small> : null}
                        </span>
                        {on ? <Check size={14} className="model-check" aria-hidden /> : null}
                      </>
                    )}
                  </div>
                );
              })}
            </div>
          ))}
          {ordered.length === 0 && !visible.some((entry) => entry.state || entry.harnessEmpty) ? (
            <p className="model-empty" role="status">
              {loading ? "Loading models…" : failure ? failure : searching ? "No models found" : "No models listed"}
            </p>
          ) : null}
        </div>
      </div>
    </FloatingPicker>
  );
}

/** The closed picker in the composer: engine glyph and short model name. */
export function ModelPickerTrigger({
  engines,
  selected,
  disabled,
  triggerLabel,
  showUnmanaged = true,
  onPick,
}: {
  engines: EngineStatus[];
  selected: Selection;
  disabled?: boolean;
  triggerLabel?: string;
  /** Whether the trigger draws the Unmanaged word itself; a row that draws the label beside it passes false. */
  showUnmanaged?: boolean;
  onPick(selection: Selection): void;
}) {
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const models = useEngineModels(selected.engine);
  const model = resolveModel(models, selected.model);
  const engine = engines.find((entry) => entry.id === selected.engine);
  const button = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setAnchor(null), []);
  const harnessParsed = isOrbynHarnessEngine(selected.engine) && model ? parseHarnessModel(model) : null;
  const raw = harnessParsed ? harnessParsed.modelName : (model?.label ?? selected.model);
  const name = triggerLabel ?? (raw ? shortModelName(raw) : (engine?.name ?? "No engine"));
  const display = triggerLabel ?? toolbarModel(name);
  const accessibleLabel = showUnmanaged && isUnmanaged(engine) ? `${display} Unmanaged` : display;

  useCommand("modelPicker.toggle", () => {
    if (button.current?.disabled || button.current?.closest("[data-side-chat]")) return false;
    button.current?.click();
  });

  return (
    <>
      <button
        ref={button}
        type="button"
        className="composer-control"
        aria-label={accessibleLabel}
        title={display !== name ? display : undefined}
        aria-haspopup="dialog"
        aria-expanded={anchor !== null}
        disabled={disabled}
        data-model-trigger
        onClick={(event) => setAnchor(anchor ? null : event.currentTarget.getBoundingClientRect())}
      >
        {harnessParsed?.profileName ? (
          <ProviderLogo provider={harnessParsed.brand} size={14} decorative />
        ) : engine ? (
          <ProviderLogo engine={engine} size={14} decorative />
        ) : null}
        <span>{display}</span>
        {showUnmanaged ? <UnmanagedLabel engine={engine} /> : null}
        {/* The designs draw the model chip with its down chevron (`#i-down`), so a picker says it opens one. */}
        <ChevronDown size={12} aria-hidden />
      </button>
      <Presence>
      {anchor ? (
        <ModelPopover
          engines={engines}
          selected={{ engine: selected.engine, model: model?.id ?? selected.model }}
          anchor={anchor}
          portalContainer={button.current?.closest("dialog")}
          trigger={() => button.current}
          onPick={onPick}
          onClose={close}
        />
      ) : null}
      </Presence>
    </>
  );
}
