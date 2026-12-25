import type { ModelInfo, PermissionMode, Thread } from "../../../../api/types";
import { ACCESS } from "../../../../product/composer/access";
import type { MenuItem } from "../../../../ui/Menu";
import type { AccessView, useTraitsMenu } from "./ComposerTraits";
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
  includePrimary = true,
  hasFutures = false,
  hasCounterexamples = false,
  container = null,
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
  includePrimary?: boolean;
  hasFutures?: boolean;
  hasCounterexamples?: boolean;
  container?: HTMLElement | null;
}): MenuItem[] {
  const query = (selector: string) =>
    (container ?? document).querySelector<HTMLElement>(selector);
  const primary: MenuItem[] = includePrimary
    ? [
        {
          label: toolbarModel(model?.label ?? thread.model ?? engineName),
          disabled: busy,
          onSelect: () => query("[data-model-trigger]")?.click(),
        },
        ...(effortShown
          ? [{
            label: `Effort: ${effortLevel?.label ?? "Default"}`,
            disabled: busy,
            onSelect: () => {
              const trigger = query("[data-effort-trigger]") ?? effortButton();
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
                  const trigger = query("[data-effort-trigger]") ?? effortButton();
                  if (trigger) traits.openAt(trigger, true);
                },
              },
            ]),
      ]
    : [];
  const crewItems: MenuItem[] = [
    ...(hasFutures
      ? [
          {
            label: "Explore consequences",
            separatorBefore: primary.length > 0,
            onSelect: () => query('button[aria-label="Explore consequences"]')?.click(),
          },
        ]
      : []),
    ...(hasCounterexamples
      ? [
          {
            label: "Counterexamples",
            separatorBefore: primary.length > 0 && !hasFutures,
            onSelect: () => query('button[aria-label="Counterexamples"]')?.click(),
          },
        ]
      : []),
  ];
  return [...primary, ...crewItems];
}
