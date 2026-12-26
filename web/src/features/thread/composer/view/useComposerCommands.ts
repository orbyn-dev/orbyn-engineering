import type { RefObject } from "react";
import type { ModelInfo, QueuedMessage, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { useCommand as useSharedCommand } from "../../../../product/shell/shortcuts";
import { effortOption, effortSelectedValue } from "../../../../product/state/modelStore";
import { navigate } from "../../../../product/state/route";
import { steerWithMark } from "../../../../product/state/steerMarks";
import { isCrewWakePrompt } from "../../../../product/timeline/botResult";
import { api, ignoreStaleConflict } from "../../api";
import type { useTraitsMenu } from "../chips/ComposerTraits";

/** Registers thread-scoped composer keyboard commands; side chats stay out of their way. */
export function useComposerCommands({
  side,
  thread,
  model,
  busy,
  serviceDown = false,
  canSteer = false,
  canPickAccess,
  effortShown,
  canSend,
  editingQueue = false,
  steeringQueue = false,
  isEditingQueue,
  isReorderingQueue,
  isSteeringQueue,
  acquireSteerQueue,
  field,
  queued,
  traits,
  plus,
  stash,
  send,
  stop,
  reloadQueue,
  setEffort,
  onOption,
  setError,
}: {
  side: boolean;
  thread: Thread;
  model: ModelInfo | null;
  busy: boolean;
  serviceDown?: boolean;
  canSteer?: boolean;
  canPickAccess: boolean;
  effortShown: boolean;
  canSend: boolean;
  editingQueue?: boolean;
  steeringQueue?: boolean;
  isEditingQueue?: () => boolean;
  isReorderingQueue?: () => boolean;
  isSteeringQueue?: () => boolean;
  acquireSteerQueue?: () => (() => void) | null;
  field: RefObject<HTMLTextAreaElement | null>;
  queued: QueuedMessage[] | null | undefined;
  traits: Pick<ReturnType<typeof useTraitsMenu>, "openAt">;
  /** The + menu button, where composer shortcuts anchor the traits menu. */
  plus: RefObject<HTMLElement | null>;
  stash(): void;
  send(): Promise<boolean>;
  stop(): Promise<void>;
  reloadQueue(): void;
  setEffort(value: string): Promise<void>;
  onOption(option: string, value: string): void;
  setError(message: string | null): void;
}) {
  const useOwnCommand = (command: string, handler: () => boolean | void) =>
    useSharedCommand(command, () => (side ? false : handler()));

  useOwnCommand("composer.focus", () => {
    field.current?.focus();
  });
  useOwnCommand("composer.stash", () => {
    stash();
  });
  useOwnCommand("thread.stop", () => {
    if (!thread.active_run) return false;
    if (!serviceDown) void stop();
    return true;
  });
  useOwnCommand("composer.sendAndNewThread", () => {
    if (!canSend) return false;
    void send().then((sent) => {
      if (sent) navigate({ name: "new", projectId: thread.scratch ? null : thread.project_id });
    });
  });
  useOwnCommand("thread.steerQueuedMessage", () => {
    const oldest = queued?.find((item) => !isCrewWakePrompt(item.prompt));
    if (
      isEditingQueue?.() ||
      editingQueue ||
      isReorderingQueue?.() ||
      isSteeringQueue?.() ||
      steeringQueue ||
      !oldest ||
      oldest.attachment_ids.length ||
      !busy ||
      !canSteer
    ) {
      return false;
    }
    const release = acquireSteerQueue ? acquireSteerQueue() : () => undefined;
    if (!release) return false;
    void steerWithMark(thread.id, oldest.prompt)
      .then((result) => {
        if (result.state === "delivered") {
          return ignoreStaleConflict(api.removeQueued(oldest.id, oldest.prompt));
        }
        if (result.state === "queued" && result.queued_message_id && result.queued_message_id !== oldest.id) {
          return ignoreStaleConflict(api.removeQueued(result.queued_message_id, oldest.prompt));
        }
        return undefined;
      })
      .then(reloadQueue, (failure: unknown) => setError(`Couldn't steer. ${toFailure(failure).message}`))
      .finally(release);
  });
  useOwnCommand("composer.effort", () => {
    const trigger = plus.current;
    if (!trigger || busy || !effortShown) return false;
    traits.openAt(trigger, false);
  });
  useOwnCommand("composer.mode", () => {
    const trigger = plus.current;
    if (!trigger || !canPickAccess) return false;
    traits.openAt(trigger, true);
  });

  const stepEffort = (step: 1 | -1) => {
    const option = effortOption(model);
    const values = option?.values ?? [];
    if (!option || values.length === 0 || busy) return false;
    const current = effortSelectedValue(model, thread.effort ?? null, thread.options);
    const at = values.findIndex((value) => value.id === current?.id);
    const next = values[(Math.max(at, 0) + step + values.length) % values.length];
    if (next) {
      if (option.id === "effort") void setEffort(next.id);
      else onOption(option.id, next.id);
    }
    return true;
  };
  useOwnCommand("composer.increaseEffort", () => stepEffort(1));
  useOwnCommand("composer.decreaseEffort", () => stepEffort(-1));
}
