import { Check, ChevronDown, Search } from "lucide-react";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type JSX, type KeyboardEvent, type RefObject } from "react";
import { createPortal } from "react-dom";
import type { ModelInfo } from "../../../../api/types";
import { isOrbynHarnessEngine, parseHarnessModel } from "../../../../product/engines/harnessModel";
import { useModelStore } from "../../../../product/state/modelStore";
import { navigate, routeHref } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { isOllamaProxyModel, isPreviewProvider, ProviderLogo, resolveProviderBrand } from "../../../../product/ui/ProviderLogo";
import { closingProps, Presence } from "../../../../ui/Presence";
import { usePopover } from "../../../../ui/usePopover";
import type { HomeBotRole } from "../botRole";
import { toWireProvider } from "../crewProfileCodec";
import { DEFAULT_CREW_MODEL, isAuthoritativeEngineModels, isDefaultCrewModel, modelOptionsForProvider, type CrewModelOption } from "../crewProfileStore";
import {
  canUseReviewerOnlyProvider,
  engineForProvider,
  fallbackNoteForProvider,
  firstEnabledIndex,
  nextEnabledIndex,
  providerDisplayName,
  reviewerOnlyNote,
} from "./crewModelPickerModel";
import "./crewModelPicker.css";

const MARGIN = 6;
const GAP = 4;
const ALL = "all";

export type FloatingSide = "below" | "above" | "beside";

export function chooseSide(anchor: DOMRect, height: number, viewport: { height: number }): FloatingSide {
  if (anchor.bottom + GAP + height <= viewport.height - MARGIN) return "below";
  if (anchor.top - GAP - height >= MARGIN) return "above";
  return "beside";
}

export function placeFloating(
  anchor: DOMRect,
  size: { width: number; height: number },
  viewport: { width: number; height: number },
  side: FloatingSide = chooseSide(anchor, size.height, viewport),
): { left: number; top: number; origin: string } {
  const clampLeft = (left: number) => Math.max(MARGIN, Math.min(viewport.width - size.width - MARGIN, left));
  const clampTop = (top: number) => Math.max(MARGIN, Math.min(viewport.height - size.height - MARGIN, top));
  if (side === "below") return { left: clampLeft(anchor.left), top: clampTop(anchor.bottom + GAP), origin: "top left" };
  if (side === "above") return { left: clampLeft(anchor.left), top: clampTop(anchor.top - GAP - size.height), origin: "bottom left" };
  return { left: clampLeft(anchor.left - GAP - size.width), top: clampTop(anchor.top), origin: "right center" };
}

interface PickerRow {
  provider: string;
  option: CrewModelOption;
  liveModel?: ModelInfo;
  disabled?: boolean;
}

interface PickerGroup {
  provider: string;
  rows: PickerRow[];
  fallbackNote: string | null;
  showHarnessSetupLink: boolean;
  reviewerOnly: boolean;
  restrictionNote: string | null;
}

export interface CrewModelPickerProps {
  provider: string;
  model: string;
  providerOptions: readonly string[];
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  ariaLabel: string;
  dialogLabel?: string;
  roleType?: HomeBotRole;
  wrapperClassName?: string;
  compact?: boolean;
  disabled?: boolean;
  onSelect: (nextProvider: string, nextModel: string) => void;
}

interface CrewModelPopoverProps {
  provider: string;
  model: string;
  selectedModel: string;
  providers: readonly string[];
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  anchor: DOMRect;
  dialogLabel: string;
  roleType?: HomeBotRole;
  portalContainer?: HTMLElement | null;
  closing?: boolean;
  trigger: () => HTMLElement | null | undefined;
  onSelect: (nextProvider: string, nextModel: string) => void;
  onClose: () => void;
}

function CrewModelPopover({
  provider,
  model,
  selectedModel,
  providers,
  liveModelsFor,
  anchor,
  dialogLabel,
  roleType,
  portalContainer,
  closing,
  trigger,
  onSelect,
  onClose,
}: CrewModelPopoverProps): JSX.Element {
  const engines = useWorkspace((state) => state.engines.data);
  const byEngine = useModelStore((state) => state.byEngine);
  const loadingByEngine = useModelStore((state) => state.loading);
  const errorByEngine = useModelStore((state) => state.errors);
  const [chip, setChip] = useState(ALL);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(-1);
  const [more, setMore] = useState({ above: false, below: false });
  const [chipsMore, setChipsMore] = useState(false);

  const listId = useId();
  const input = useRef<HTMLInputElement>(null);
  const search = useRef<HTMLDivElement>(null);
  const chips = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const side = useRef<FloatingSide | null>(null);

  const showChips = providers.length > 1;
  const stops = showChips
    ? [
        { root: search as RefObject<HTMLElement | null>, focus: () => input.current?.focus() },
        {
          root: chips as RefObject<HTMLElement | null>,
          focus: () => chips.current?.querySelector<HTMLElement>('button[tabindex="0"]')?.focus(),
        },
      ]
    : [{ root: search as RefObject<HTMLElement | null>, focus: () => input.current?.focus() }];

  const popover = usePopover({ kind: "menu", root: panel, trigger, closing, stops, onClose });

  useLayoutEffect(() => { input.current?.focus(); }, []);

  useEffect(() => {
    const store = useModelStore.getState();
    for (const p of providers) {
      const wire = toWireProvider(p);
      if (!store.byEngine[wire]) void store.load(wire);
    }
  }, [providers]);

  useLayoutEffect(() => {
    const element = panel.current;
    if (!element) return;
    const viewport = { width: window.innerWidth, height: window.innerHeight };
    const height = element.offsetHeight;
    side.current ??= chooseSide(anchor, height, viewport);
    const place = placeFloating(anchor, { width: element.offsetWidth, height }, viewport, side.current);
    element.style.left = `${place.left}px`;
    element.style.top = `${place.top}px`;
    element.style.transformOrigin = place.origin;
  });

  const searching = query.trim() !== "";
  const shownChip = searching ? ALL : chip;

  const groups = useMemo<PickerGroup[]>(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const out: PickerGroup[] = [];
    for (const p of providers) {
      if (!searching && chip !== ALL && p !== chip) continue;
      const wire = toWireProvider(p);
      const engineStatus = engineForProvider(engines, p);
      const reviewerOnly = engineStatus?.crew_role === "reviewer_only";
      const restricted = Boolean(reviewerOnly && !canUseReviewerOnlyProvider(roleType));
      const restrictionNote = reviewerOnlyNote(engineStatus?.crew_role_reason, restricted);
      const engineEntry = byEngine[wire];
      const live =
        liveModelsFor(p) ??
        (isAuthoritativeEngineModels(engineEntry) ? engineEntry.models : undefined);
      const liveById = new Map((live ?? []).map((entry) => [entry.id, entry]));
      const options = modelOptionsForProvider(p === provider ? model : undefined, live);
      const rows: PickerRow[] = [];
      for (const option of options) {
        if (words.length > 0) {
          const haystack = `${p} ${option.label} ${option.value}`.toLowerCase();
          if (!words.every((word) => haystack.includes(word))) continue;
        }
        rows.push({
          provider: p,
          option,
          liveModel: liveById.get(option.value),
          ...(restricted ? { disabled: true } : {}),
        });
      }
      const hasLive = Boolean(live && live.length > 0);
      const hasCustomModel = p === provider && !isDefaultCrewModel(model);
      const isLoading = Boolean(loadingByEngine[wire]);
      const hasError = Boolean(engineEntry?.error || errorByEngine[wire]);
      const fallbackNote = !restricted && !searching && !hasLive
        ? fallbackNoteForProvider(p, isLoading, engineEntry, errorByEngine[wire], hasCustomModel)
        : null;
      const showHarnessSetupLink =
        Boolean(fallbackNote)
        && isOrbynHarnessEngine(wire)
        && !isLoading
        && !hasError
        && (engineEntry !== undefined || live !== undefined);
      if (rows.length > 0) {
        out.push({ provider: p, rows, fallbackNote, showHarnessSetupLink, reviewerOnly, restrictionNote });
      }
    }
    return out;
  }, [providers, provider, model, roleType, engines, liveModelsFor, byEngine, loadingByEngine, errorByEngine, query, searching, chip]);

  const ordered = useMemo(() => groups.flatMap((group) => group.rows), [groups]);
  const resolvedActive =
    active >= 0 && active < ordered.length && !ordered[active]?.disabled
      ? active
      : searching
        ? firstEnabledIndex(ordered)
        : -1;
  const indexOf = useMemo(
    () => new Map(ordered.map((entry, idx) => [entry, idx])),
    [ordered],
  );
  const chipIds = useMemo(() => [ALL, ...providers], [providers]);

  const pick = (nextProvider: string, nextModel: string) => {
    popover.dismiss("select");
    onSelect(nextProvider, nextModel);
  };

  const chooseChip = (id: string) => {
    setChip(id);
    setQuery("");
    setActive(-1);
    list.current?.scrollTo?.({ top: 0 });
  };

  const onSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (ordered.length === 0) return;
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive((current) => nextEnabledIndex(ordered, current < 0 ? resolvedActive : current, step));
    } else if (event.key === "ArrowLeft" && !query && showChips) {
      event.preventDefault();
      chips.current?.querySelector<HTMLButtonElement>('button[tabindex="0"]')?.focus();
    } else if (event.key === "Enter") {
      event.preventDefault();
      const entry = resolvedActive >= 0 ? ordered[resolvedActive] : undefined;
      if (entry && !entry.disabled) pick(entry.provider, entry.option.value);
    }
  };

  const measure = useCallback(() => {
    const element = list.current;
    if (element) {
      const above = element.scrollTop > 1;
      const below = element.scrollTop + element.clientHeight < element.scrollHeight - 1;
      setMore((current) =>
        current.above === above && current.below === below ? current : { above, below },
      );
    }
    const row = chips.current;
    if (row) setChipsMore(row.scrollLeft + row.clientWidth < row.scrollWidth - 1);
  }, []);

  useLayoutEffect(measure, [measure, ordered.length, providers.length]);

  useEffect(() => {
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    if (chips.current) observer.observe(chips.current);
    if (list.current) observer.observe(list.current);
    return () => observer.disconnect();
  }, [measure]);

  useLayoutEffect(() => {
    const target =
      resolvedActive >= 0 ? list.current?.querySelector(`[id="${listId}-${resolvedActive}"]`) : null;
    target?.scrollIntoView?.({ block: "nearest" });
  }, [resolvedActive, listId]);

  const opened = useRef(false);
  useLayoutEffect(() => {
    if (opened.current || ordered.length === 0) return;
    opened.current = true;
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [ordered.length]);

  return createPortal(
    <div
      ref={panel}
      className="model-picker"
      role="dialog"
      aria-label={dialogLabel}
      {...closingProps(closing)}
    >
      <div ref={search} className="model-search">
        <Search size={14} aria-hidden />
        <input
          ref={input}
          role="combobox"
          aria-label="Search models"
          aria-expanded="true"
          aria-autocomplete="list"
          aria-controls={listId}
          aria-activedescendant={
            resolvedActive >= 0 && resolvedActive < ordered.length ? `${listId}-${resolvedActive}` : undefined
          }
          placeholder="Search models"
          value={query}
          onKeyDown={onSearchKeyDown}
          onChange={(event) => {
            setQuery(event.target.value);
            setActive(-1);
          }}
        />
      </div>

      {showChips ? (
        <div className="model-chips-row" data-more={chipsMore || undefined}>
          <div
            ref={chips}
            className="model-chips"
            role="toolbar"
            aria-label="Provider"
            onScroll={measure}
            onKeyDown={(event) => {
              const buttons = [...event.currentTarget.querySelectorAll<HTMLElement>("button")];
              const at = buttons.indexOf(document.activeElement as HTMLElement);
              if (at < 0) return;
              const next =
                event.key === "ArrowRight"
                  ? (at + 1) % buttons.length
                  : event.key === "ArrowLeft"
                    ? (at - 1 + buttons.length) % buttons.length
                    : event.key === "Home"
                      ? 0
                      : event.key === "End"
                        ? buttons.length - 1
                        : -1;
              if (next < 0) return;
              event.preventDefault();
              buttons[next]?.focus();
              const id = chipIds[next];
              if (id) chooseChip(id);
            }}
          >
            {chipIds.map((id) => (
              <button
                key={id}
                type="button"
                className="model-chip"
                aria-pressed={shownChip === id}
                aria-controls={listId}
                tabIndex={shownChip === id ? 0 : -1}
                onClick={() => {
                  chooseChip(id);
                  input.current?.focus();
                }}
              >
                {id !== ALL ? <ProviderLogo provider={id} size={14} decorative /> : null}
                {id === ALL ? "All" : providerDisplayName(id)}
              </button>
            ))}
          </div>
        </div>
      ) : null}

      <div
        className="model-list"
        data-above={more.above || undefined}
        data-below={more.below || undefined}
      >
        <div
          ref={list}
          id={listId}
          className="model-rows"
          role="listbox"
          aria-label="Models"
          onScroll={measure}
        >
          {groups.map((group) => (
            <div key={group.provider} role="group" aria-label={providerDisplayName(group.provider)}>
              <div className="model-heading" aria-hidden>
                <span className="model-group-title">
                  <ProviderLogo provider={group.provider} size={16} decorative />
                  <span>{providerDisplayName(group.provider)}</span>
                  {group.reviewerOnly ? (
                    <span className="model-preview-pill">Reviewer only</span>
                  ) : null}
                  {isPreviewProvider(group.provider) ? (
                    <span className="model-preview-pill">Preview</span>
                  ) : null}
                </span>
              </div>
              {group.restrictionNote ? (
                <p className="crew-model-restriction-note" role="note">
                  {group.restrictionNote}
                </p>
              ) : null}
              {group.rows.map((entry) => {
                const at = indexOf.get(entry) ?? -1;
                const on =
                  entry.provider === provider && entry.option.value === selectedModel;
                const isHarnessGroup = isOrbynHarnessEngine(toWireProvider(group.provider));
                const harnessParsed = isHarnessGroup && entry.liveModel ? parseHarnessModel(entry.liveModel) : null;
                const viaOllama =
                  !isHarnessGroup &&
                  entry.liveModel != null &&
                  resolveProviderBrand(group.provider) !== "ollama" &&
                  isOllamaProxyModel(entry.liveModel);
                return (
                  <div
                    key={`${group.provider}:${entry.option.value}`}
                    id={`${listId}-${at}`}
                    role="option"
                    aria-selected={on}
                    aria-disabled={entry.disabled || undefined}
                    className="model-row"
                    data-active={at === resolvedActive || undefined}
                    data-disabled={entry.disabled || undefined}
                    onPointerMove={() => {
                      if (!entry.disabled) setActive(at);
                    }}
                    onClick={() => {
                      if (!entry.disabled) pick(entry.provider, entry.option.value);
                    }}
                  >
                    <span className="model-row-text">
                      <span className="model-option-top model-option-primary">
                        <span className="model-option-name">
                          {harnessParsed?.profileName ? (
                            <ProviderLogo provider={harnessParsed.brand} size={14} decorative className="model-profile-logo" />
                          ) : null}
                          <b>{harnessParsed ? harnessParsed.modelName : entry.option.label}</b>
                        </span>
                        {on ? <Check size={14} className="model-check" aria-hidden /> : null}
                      </span>
                      {harnessParsed?.profileName || viaOllama ? (
                        <span className="model-option-meta">
                          {harnessParsed?.profileName ? (
                            <span className="model-via-pill" title={harnessParsed.profileName}>
                              <span>{harnessParsed.profileName}</span>
                            </span>
                          ) : null}
                          {viaOllama ? (
                            <span className="model-via-pill">
                              <ProviderLogo provider="ollama" size={12} decorative />
                              <span>via Ollama</span>
                            </span>
                          ) : null}
                        </span>
                      ) : null}
                      {harnessParsed ? (
                        harnessParsed.detail ? <small>{harnessParsed.detail}</small> : null
                      ) : entry.liveModel?.description ? (
                        <small>{entry.liveModel.description}</small>
                      ) : null}
                    </span>
                  </div>
                );
              })}
              {group.fallbackNote ? (
                <p className="crew-model-fallback-note" role="note">
                  {group.fallbackNote}
                  {group.showHarnessSetupLink ? (
                    <>
                      {" "}
                      <a
                        className="crew-model-setup-link"
                        href={routeHref({ name: "settings", section: "harness" })}
                        onClick={(event) => {
                          if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
                            event.preventDefault();
                            popover.dismiss("select");
                            navigate({ name: "settings", section: "harness" });
                          }
                        }}
                      >
                        Set up API key
                      </a>
                    </>
                  ) : null}
                </p>
              ) : null}
            </div>
          ))}
          {ordered.length === 0 ? (
            <p className="model-empty" role="status">
              No models found
            </p>
          ) : null}
        </div>
      </div>
    </div>,
    portalContainer ?? document.body,
  );
}

export function CrewModelPicker({
  provider,
  model,
  providerOptions,
  liveModelsFor,
  ariaLabel,
  dialogLabel,
  roleType,
  wrapperClassName = "crew-model-combo",
  compact = false,
  disabled = false,
  onSelect,
}: CrewModelPickerProps): JSX.Element {
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setAnchor(null), []);

  const providers = useMemo(
    () => (providerOptions.includes(provider) ? providerOptions : [provider, ...providerOptions]),
    [providerOptions, provider],
  );
  const selectedModel = isDefaultCrewModel(model) ? DEFAULT_CREW_MODEL : model.trim();
  const liveModels = liveModelsFor(provider);
  const currentOptions = useMemo(
    () => modelOptionsForProvider(model, liveModels),
    [model, liveModels],
  );
  const selectedOption = currentOptions.find((opt) => opt.value === selectedModel);
  const selectedLive = liveModels?.find((entry) => entry.id === selectedModel);
  const harnessTrigger =
    isOrbynHarnessEngine(toWireProvider(provider)) && selectedLive ? parseHarnessModel(selectedLive) : null;
  const selectedLabel =
    harnessTrigger?.modelName ??
    selectedOption?.label ??
    (selectedModel === DEFAULT_CREW_MODEL ? "Provider default" : selectedModel);
  const isDefault = selectedModel === DEFAULT_CREW_MODEL;

  const displayProvider = providerDisplayName(provider);
  const triggerAriaLabel = `${ariaLabel}: ${selectedLabel}${isDefault ? ` ${displayProvider}` : ""}`;
  return (
    <div className={wrapperClassName}>
      <button
        ref={button}
        type="button"
        className="crew-model-trigger"
        data-compact={compact || undefined}
        data-provider={provider}
        data-model={selectedModel}
        aria-haspopup="dialog"
        aria-expanded={anchor !== null}
        aria-label={triggerAriaLabel}
        title={`${displayProvider} · ${selectedLabel}`}
        disabled={disabled}
        onClick={(event) =>
          setAnchor(anchor ? null : event.currentTarget.getBoundingClientRect())
        }
      >
        {harnessTrigger?.profileName ? (
          <ProviderLogo provider={harnessTrigger.brand} size={14} decorative />
        ) : (
          <ProviderLogo provider={provider} size={14} decorative />
        )}
        <span className="crew-model-trigger-text">
          <span className="crew-model-trigger-label">{selectedLabel}</span>
          {isDefault ? (
            <span className="crew-model-trigger-provider">{displayProvider}</span>
          ) : null}
        </span>
        <ChevronDown size={13} className="crew-model-trigger-chevron" aria-hidden />
      </button>
      <Presence>
        {anchor ? (
          <CrewModelPopover
            provider={provider}
            model={model}
            selectedModel={selectedModel}
            providers={providers}
            liveModelsFor={liveModelsFor}
            anchor={anchor}
            dialogLabel={dialogLabel ?? ariaLabel}
            roleType={roleType}
            portalContainer={button.current?.closest("dialog")}
            trigger={() => button.current}
            onSelect={onSelect}
            onClose={close}
          />
        ) : null}
      </Presence>
    </div>
  );
}
