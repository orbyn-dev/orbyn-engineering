import { useEffect, useRef } from "react";
import type { EngineStatus, PermissionMode } from "../../../api/types";
import { resolveModel, useEngineModels } from "../../../product/state/modelStore";
import { EffortTrigger, useTraitsMenu } from "../../thread";
import { offeredModes } from "../../../product/composer/access";
import { ModelPickerTrigger } from "../../thread";
import type { ModelChoice } from "./draftHelpers";

export function DraftModelControls({
  engines,
  engine,
  model,
  effort,
  extras,
  access,
  register,
  onModel,
  onEffort,
  onOption,
  onAccess,
}: {
  engines: EngineStatus[];
  engine: string;
  model: string | null;
  effort: string | null;
  extras: Record<string, string>;
  access: PermissionMode | null;
  register(open: () => (element: HTMLElement) => void): void;
  onModel(next: ModelChoice): void;
  onEffort(value: string): void;
  onOption(option: string, value: string): void;
  onAccess(mode: PermissionMode): void;
}) {
  const models = useEngineModels(engine);
  const resolved = resolveModel(models, model);
  const modes = offeredModes(engines.find((entry) => entry.id === engine) ?? null);
  const effortTraits = useTraitsMenu({ model: resolved, effort, extras, access: null, modes, onEffort, onOption, onAccess });
  const accessTraits = useTraitsMenu({ model: null, effort: null, extras: {}, access, modes, onEffort, onOption, onAccess });
  const openAt = useRef(accessTraits.openAt);
  openAt.current = accessTraits.openAt;
  useEffect(() => {
    register(() => (element: HTMLElement) => openAt.current(element, true));
  }, [register]);
  return (
    <>
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine, model }}
        onPick={onModel}
      />
      <EffortTrigger
        model={resolved}
        effort={effort}
        extras={extras}
        access={null}
        onOpen={(element) => effortTraits.openAt(element, false)}
      />
      {effortTraits.menu}
      {accessTraits.menu}
    </>
  );
}
