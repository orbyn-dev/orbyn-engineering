import type { JSX } from "react";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { EngineModels, ModelInfo } from "../../../../api/types";
import { NativeSelect } from "../../../../ui/native";
import { toWireProvider } from "../crewProfileCodec";
import { DEFAULT_CREW_MODEL, effortOptionsForModel, isDefaultCrewModel } from "../crewProfileStore";
import type { CrewEffort, CrewRoleConfig } from "../crewProfileTypes";
import {
  offeredEfforts,
  resolvedModelUnavailable,
  selectionNeedsChoice,
  type CrewSelectionEffortOverrides,
} from "./crewSelection";

export interface CrewEffortSelectProps {
  role: CrewRoleConfig;
  /** The bot's saved v2 view + live resolution; absent keeps the legacy six-label select. */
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
}: CrewEffortSelectProps): JSX.Element {
  // Prefer the resolved model: a legacy "Provider default" role can resolve to the live default
  // model, whose offered effort ids are the ones the list actually carries.
  const offerModel = view?.resolved.model ?? role.model;
  const liveModels = liveModelsFor(role.provider);
  const offers = view && onEffortChange ? offeredEfforts(role.provider, offerModel, byEngine) : undefined;
  const chosen = role.id in overrides;
  const needsChoice = view ? selectionNeedsChoice(view, chosen, liveModels) : false;
  // The live list drives the select for a saved v2 record, an ambiguous legacy label, or a model
  // that disappeared. An ordinary legacy bot with no record keeps the six-label picker that the
  // migration resolver understands, so nothing changes until the person saves a real choice.
  const live =
    Boolean(view && onEffortChange && offers !== undefined) &&
    (view!.record !== null ||
      view!.resolved.ambiguous ||
      view!.resolved.from_record ||
      resolvedModelUnavailable(view, liveModels));
  if (!live || !view || !onEffortChange || offers === undefined) {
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

  const current = chosen ? overrides[role.id] ?? "" : view.resolved.effort ?? "";
  const emptyLabel = view.resolved.ambiguous && !chosen ? "Choose effort" : "Provider default";
  const options = [
    { value: "", label: emptyLabel },
    ...offers.map((offer) => ({ value: offer.id, label: offer.label })),
    ...(current !== "" && !offers.some((offer) => offer.id === current)
      ? [{ value: current, label: current }]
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
          // The parent owns both writes: it PUTs the v2 record first and only then updates the
          // legacy role, so a refusal never leaves a legacy edit behind.
          onEffortChange(role.id, value === "" ? null : value);
        }}
      />
      {needsChoice ? (
        <span className="ch-role-readonly" role="status">
          Choose effort/model
        </span>
      ) : null}
    </>
  );
}