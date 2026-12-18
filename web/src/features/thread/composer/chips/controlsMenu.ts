import type { ModelInfo, PermissionMode, Thread } from "../../../../api/types";
import type { MenuItem } from "../../../../ui/Menu";
import { ACCESS, type AccessView, type useTraitsMenu } from "./ComposerTraits";
import { effortButton, toolbarModel } from "../composerConstants";

/** The footer's controls, folded into one menu on a narrow composer. */
export function controlsMenuItems({
  thread,
  model,
  engineName,
  effortShown,
  effortLevel,
  busy,
  unmanaged,
  access,
  accessView,
  traits,
  hasFutures = false,
  hasCounterexamples = false,
}: {
  thread: Thread;
  model: ModelInfo | null;
  engineName: string;
  effortShown: boolean;
  effortLevel: { label: string } | null;
  busy: boolean;
  unmanaged: boolean;
  access: PermissionMode;
  accessView?: AccessView;
  traits: Pick<ReturnType<typeof useTraitsMenu>, "openAt">;
  hasFutures?: boolean;
  hasCounterexamples?: boolean;
}): MenuItem[] {
  return [
    {
      label: toolbarModel(model?.label ?? thread.model ?? engineName),
      disabled: busy,
      onSelect: () => document.querySelector<HTMLElement>("form.composer [data-model-trigger]")?.click(),
    },
    ...(effortShown
      ? [{
        label: `Effort: ${effortLevel?.label ?? "Default"}`,
        disabled: busy,
        onSelect: () => {
          const trigger = effortButton();
          if (trigger) traits.openAt(trigger, false);
        },
      }]
      : []),
    ...(unmanaged
      ? []
      : [
          {
            label: `Permissions: ${accessView?.label ?? ACCESS[access].label}`,
            disabled: busy || !!accessView?.locked,
            onSelect: () => {
              const trigger = effortButton();
              if (trigger) traits.openAt(trigger, true);
            },
          },
        ]),
    ...(hasFutures
      ? [
          {
            label: "Explore consequences",
            separatorBefore: true,
            onSelect: () =>
              document.querySelector<HTMLElement>('form.composer button[aria-label="Explore consequences"]')?.click(),
          },
        ]
      : []),
    ...(hasCounterexamples
      ? [
          {
            label: "Counterexamples",
            separatorBefore: !hasFutures,
            onSelect: () =>
              document.querySelector<HTMLElement>('form.composer button[aria-label="Counterexamples"]')?.click(),
          },
        ]
      : []),
  ];
}
