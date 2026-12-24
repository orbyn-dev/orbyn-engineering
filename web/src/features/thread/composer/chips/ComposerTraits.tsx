import { toolbarEffort } from "../composerConstants";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ModelInfo, ModelOption, PermissionMode } from "../../../../api/types";
import { ACCESS, MODES, oneModeLabel, oneModeReason, refusalModeName } from "../../../../product/composer/access";
import { effortOption, effortSelectedValue, effortValue } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { Presence } from "../../../../ui/Presence";
import { usePopover } from "../../../../ui/usePopover";
import { EffortGlyph } from "./EffortGlyph";
import { FloatingPicker } from "../models/ModelPicker";

export { ACCESS, neverAsks, offeredModes, oneModeReason, refusalSentence, refusedModes, shownAccess } from "../../../../product/composer/access";

/** What the composer's access control shows: its label, and for an engine with one mode the reason it cannot be opened (dimmed while a refusal is open). */
export interface AccessView {
  label: string;
  locked: string | null;
  dimmed: boolean;
}

/** The access control's label and lock: an engine with one mode reads it, and shows the saved mode (dimmed) while a refusal is open. */
export function accessViewOf(oneMode: boolean, engineId: string, engineName: string, saved: PermissionMode, shown: PermissionMode, refused: boolean): AccessView {
  if (!oneMode) return { label: ACCESS[shown].label, locked: null, dimmed: false };
  return { label: refused ? refusalModeName(saved) : oneModeLabel(engineName), locked: oneModeReason(engineId, engineName), dimmed: refused };
}

/** Modes the engine refuses at run start: drawn dimmed in the menu, with the reason at its foot, and never picked. */
export interface RefusedAccess {
  modes: PermissionMode[];
  sentence: string;
  /** A press on a dimmed row: nothing changes, and the composer says why. */
  onPick(): void;
}

function TraitsMenu({
  model,
  effort,
  extras,
  access,
  modes,
  refused,
  anchor,
  toAccess,
  trigger,
  closing,
  onEffort,
  onOption,
  onAccess,
  onClose,
}: {
  model: ModelInfo | null;
  effort: string | null;
  extras: Record<string, string | undefined>;
  access: PermissionMode | null;
  modes: PermissionMode[];
  refused?: RefusedAccess;
  anchor: DOMRect;
  toAccess: boolean;
  trigger: HTMLElement;
  closing?: boolean;
  onEffort(value: string): void;
  onOption(option: string, value: string): void;
  onAccess(mode: PermissionMode): void;
  onClose(): void;
}) {
  const options = model?.options ?? [];
  const chosen = (option: ModelOption) =>
    option.id === "effort"
      ? effortValue(model, effort)?.id
      : (extras[option.id] ?? option.values.find((value) => value.default)?.id);
  const accessSection = useRef<HTMLDivElement>(null);
  const effortSection = useRef<HTMLDivElement>(null);
  const effortGroup = effortOption(model);
  const body = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const popover = usePopover({ kind: "fields", root: panel, trigger: () => trigger, closing, onClose });
  useEffect(() => {
    const group = toAccess ? accessSection.current : effortSection.current ?? body.current;
    if (toAccess) group?.scrollIntoView({ block: "end" });
    const enabled = '[role="menuitemradio"]:not([aria-disabled="true"])';
    const selected = group?.querySelector<HTMLElement>(enabled + '[aria-checked="true"]');
    (selected ?? group?.querySelector<HTMLElement>(enabled))?.focus();
  }, [toAccess]);
  const onKey = (event: React.KeyboardEvent) => {
    const items = [...(body.current?.querySelectorAll<HTMLElement>("[role^=menuitemradio]") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const down = event.key === "ArrowDown" || event.key === "ArrowRight";
    if (down || event.key === "ArrowUp" || event.key === "ArrowLeft") {
      event.preventDefault();
      items[(at + (down ? 1 : -1) + items.length) % items.length]?.focus();
    }
  };
  return (
    <FloatingPicker anchor={anchor} label="Composer options" className="traits-menu" closing={closing} panelRef={panel}>
      <div ref={body} className="traits-body" role="menu" aria-label="Composer options" onKeyDown={onKey}>
        {options.map((option, index) => (
          <div key={option.id} ref={option === effortGroup ? effortSection : undefined} role="group" aria-label={option.label}>
            {index > 0 ? <hr /> : null}
            <div className="traits-label">{option.label}</div>
            {option.values.map((value) => (
              <button
                key={value.id}
                type="button"
                role="menuitemradio"
                aria-checked={value.id === chosen(option)}
                className="traits-item"
                onClick={() => {
                  popover.dismiss("select");
                  if (option.id === "effort") onEffort(value.id);
                  else onOption(option.id, value.id);
                }}
              >
                <span>{value.label}</span>
                {value.default ? <em>Default</em> : null}
              </button>
            ))}
          </div>
        ))}
        {options.length > 0 && access ? <hr /> : null}
        {access ? (
          <div ref={accessSection} data-composer-permissions>
            <div className="traits-label">Permissions</div>
            <div className="access-segment" role="group" aria-label="Permissions">
              {MODES.filter((mode) => modes.includes(mode) || refused?.modes.includes(mode)).map((mode) => {
                const Icon = ACCESS[mode].icon;
                const dimmed = !modes.includes(mode);
                return (
                  <button
                    key={mode}
                    type="button"
                    role="menuitemradio"
                    aria-checked={mode === access}
                    aria-label={ACCESS[mode].label}
                    aria-disabled={dimmed || undefined}
                    title={ACCESS[mode].label}
                    onClick={() => {
                      if (!dimmed) return onAccess(mode);
                      popover.dismiss("select");
                      refused?.onPick();
                    }}
                  >
                    <Icon size={14} aria-hidden />
                    <span className="access-segment-label">{ACCESS[mode].shortLabel}</span>
                  </button>
                );
              })}
            </div>
            <p className="access-note">{ACCESS[access].description}</p>
            {refused ? <p className="access-note access-refused">{refused.sentence}</p> : null}
          </div>
        ) : null}
      </div>
    </FloatingPicker>
  );
}

interface Open {
  anchor: DOMRect;
  toAccess: boolean;
  trigger: HTMLElement;
}

/** The effort control beside the model and the access control under the composer share a menu. */
export function useTraitsMenu(input: {
  model: ModelInfo | null;
  effort: string | null;
  /** Choices beyond effort, by the model's option id. */
  extras: Record<string, string | undefined>;
  access: PermissionMode | null;
  /** The modes to offer; every mode when not given. */
  modes?: PermissionMode[];
  /** Modes the engine refuses at run start, drawn dimmed; none for an engine that falls back to Supervised. */
  refused?: RefusedAccess;
  onEffort(value: string): void;
  onOption(option: string, value: string): void;
  onAccess(mode: PermissionMode): void;
}) {
  const [open, setOpen] = useState<Open | null>(null);
  const close = useCallback(() => setOpen(null), []);
  const openAt = (element: HTMLElement, toAccess: boolean) =>
    setOpen(open ? null : { anchor: element.getBoundingClientRect(), toAccess, trigger: element });
  const menu = (
    <Presence>
      {open ? (
        <TraitsMenu {...input} modes={input.modes ?? MODES} anchor={open.anchor} toAccess={open.toAccess} trigger={open.trigger} onClose={close} />
      ) : null}
    </Presence>
  );
  return { openAt, close, isOpen: open !== null, menu };
}

export function EffortTrigger({
  model,
  effort,
  extras,
  access,
  accessLabel,
  disabled,
  onOpen,
}: {
  model: ModelInfo | null;
  effort: string | null;
  extras?: Record<string, string | undefined>;
  access: PermissionMode | null;
  /** The access label the pill names, when it is not the mode's own. */
  accessLabel?: string;
  disabled?: boolean;
  onOpen(element: HTMLElement): void;
}) {
  const display = useUi((state) => state.effortDisplay);
  const option = effortOption(model);
  const current = effortSelectedValue(model, effort, extras);
  // No effort setting: nothing is drawn. With one, the pill names the level, or "Default" when none is chosen:
  // never a bare "Effort", and the way to pick one never disappears.
  if (!option) return null;
  const level = current?.label ?? "Default";
  const parts = [`Effort: ${level}`, access ? `Permissions: ${accessLabel ?? ACCESS[access].label}` : null];
  const levels = option.values;
  const at = levels.findIndex((value) => value.id === current?.id);
  const named = current === null || current.id === "max";
  return (
    <button
      data-effort-trigger
      type="button"
      className="composer-control composer-effort"
      aria-label={parts.filter(Boolean).join(" · ")}
      aria-haspopup="menu"
      disabled={disabled}
      onClick={(event) => onOpen(event.currentTarget)}
    >
      {display === "bars" && !named ? (
        <EffortGlyph count={levels.filter((value) => value.id !== "max").length} filled={at + 1} />
      ) : (
        toolbarEffort(level)
      )}
    </button>
  );
}
