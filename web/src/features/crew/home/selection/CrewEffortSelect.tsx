import type { JSX } from "react";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { EngineModels, ModelInfo } from "../../../../api/types";
import { NativeSelect } from "../../../../ui/native";
import { toWireProvider } from "../crewProfileCodec";
import { DEFAULT_CREW_MODEL, effortOptionsForModel, isDefaultCrewModel } from "../crewProfileStore";
import type { CrewEffort, CrewRoleConfig } from "../crewProfileTypes";
import {
  crewEffortToId,
  effortLabelForId,
  offeredEfforts,
  selectionNeedsChoice,
  type CrewSelectionEffortOverrides,
} from "./crewSelection";

export interface CrewEffortSelectProps {
  role: CrewRoleConfig;
  /** The bot's saved v2 view + live resolution; absent while the route is unavailable. */
  view?: BotSelectionView;
  /** Explicit live effort ids picked in this edit (null = provider default). */
  overrides?: CrewSelectionEffortOverrides;
  byEngine: Record<string, EngineModels>;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  className: string;
  ariaLabel: string;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void;
  /**
   * When set and a live effort list exists, the select offers the model's real effort ids and
   * reports an unmatched/ambiguous legacy value as `Choose effort/model` instead of defaulting.
   */
  onEffortChange?: (id: string, effortId: string | null) => void;
  /**
   * True on screens backed by the v2 selection routes. The effort editor prefers the live opaque
   * ids (or just the current value when no authoritative list is available); the legacy six-label
   * picker remains only as a compatibility fallback where no v2 view or offered ids exist.
   */
  selectionEnabled?: boolean;
}

export function CrewEffortSelect({
  role,
  view,
  overrides = {},
  byEngine,
  liveModelsFor,
  className,
  ariaLabel,
  onUpdateRole,
  onEffortChange,
  selectionEnabled = false,
}: CrewEffortSelectProps): JSX.Element {
  // Prefer the resolved model: a legacy "Provider default" role can resolve to the live default
  // model, whose offered effort ids are the ones the list actually carries.
  const offerModel = view?.resolved.model ?? role.model;
  const liveModels = liveModelsFor(role.provider);
  const offers = offeredEfforts(role.provider, offerModel, byEngine);
  const chosen = role.id in overrides;
  const needsChoice = view ? selectionNeedsChoice(view, chosen, liveModels) : false;
  // A brand-new model choice clears the view before the save; when the live list still offers
  // v2 effort ids the live editor takes over immediately. Without a view or a v2 offer list the
  // legacy compatibility picker stays (for example an engine-level effort option v2 cannot store).
  const v2 =
    selectionEnabled &&
    Boolean(onEffortChange) &&
    (view !== undefined || (offers !== undefined && offers.length > 0));

  if (!v2) {
    // Standalone role tables without the v2 selection routes keep the compatibility picker; the
    // Crew setup and Settings screens always pass selectionEnabled.
    const effortOptions = effortOptionsForModel(
      role.provider,
      isDefaultCrewModel(role.model) ? DEFAULT_CREW_MODEL : role.model.trim(),
      role.effort,
      byEngine[toWireProvider(role.provider)],
    );
    return (
      <>
        <NativeSelect
          ariaLabel={ariaLabel}
          className={className}
          options={effortOptions}
          value={role.effort}
          onChange={(value) => onUpdateRole(role.id, { effort: value as CrewEffort })}
        />
        {needsChoice ? (
          <span className="ch-role-readonly" role="status">
            Choose effort/model
          </span>
        ) : null}
      </>
    );
  }

  const offered = offers ?? [];
  const current = chosen
    ? overrides[role.id] ?? ""
    : view
      ? view.resolved.effort ?? ""
      : crewEffortToId(role.effort) ?? "";
  const currentLabel = view
    ? effortLabelForId(current, view.resolved.legacy_original)
    : current
      ? role.effort
      : "";
  const emptyLabel = view?.resolved.ambiguous && !chosen ? "Choose effort" : "Provider default";
  const options = [
    { value: "", label: emptyLabel },
    ...offered.map((offer) => ({ value: offer.id, label: offer.label })),
    ...(current !== "" && !offered.some((offer) => offer.id === current)
      ? [{ value: current, label: offers === undefined ? currentLabel : `${currentLabel} (unsupported)` }]
      : []),
  ];
  return (
    <>
      <NativeSelect
        ariaLabel={ariaLabel}
        className={className}
        options={options}
        value={current}
        onChange={(value) => {
          // The parent writes the v2 record first and only then updates the legacy role, so a
          // refusal never leaves a legacy edit behind.
          onEffortChange?.(role.id, value === "" ? null : value);
        }}
      />
      {needsChoice ? (
        <span
          className="ch-role-readonly"
          role="status"
          title={view?.resolved.legacy_original ? `Saved legacy effort: ${view.resolved.legacy_original}` : undefined}
        >
          Choose effort/model
        </span>
      ) : null}
    </>
  );
}
