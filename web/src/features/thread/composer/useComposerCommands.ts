import type { RefObject } from "react";
import type { ModelInfo, QueuedMessage, Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { useCommand as useSharedCommand } from "../../../product/shell/shortcuts";
import { effortOption, effortValue } from "../../../product/state/modelStore";
import { navigate } from "../../../product/state/route";
import { steerWithMark } from "../../../product/state/steerMarks";
import { isCrewWakePrompt } from "../../../product/timeline/botResult";
import { api } from "../api";
import { effortButton } from "./composerConstants";
import type { useTraitsMenu } from "./ComposerTraits";

/** Registers thread-scoped composer keyboard commands; side chats stay out of their way. */
export function useComposerCommands({
  side,
  thread,
  model,
  busy,
  unmanaged,
  canSend,
  field,
  queued,
  traits,
  stash,
  send,
  reloadQueue,
  setDraft,
  setEffort,
  setError,
}: {
  side: boolean;
  thread: Thread;
  model: ModelInfo | null;
  busy: boolean;
  unmanaged: boolean;
  canSend: boolean;
  field: RefObject<HTMLTextAreaElement | null>;
  queued: QueuedMessage[] | null | undefined;
  traits: Pick<ReturnType<typeof useTraitsMenu>, "openAt">;
  stash(): void;
  send(): Promise<boolean>;
  reloadQueue(): void;
  setDraft(threadId: string, text: string): void;
  setEffort(value: string): Promise<void>;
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
  useOwnCommand("composer.sendAndNewThread", () => {
    if (!canSend) return false;
    void send().then((sent) => {
      if (sent) navigate({ name: "new", projectId: thread.scratch ? null : thread.project_id });
    });
  });
  useOwnCommand("thread.steerQueuedMessage", () => {
    const oldest = queued?.find((item) => !isCrewWakePrompt(item.prompt));
    if (!oldest || !busy) return false;
    void steerWithMark(thread.id, oldest.prompt)
      .then(() => api.removeQueued(oldest.id))
      .then(reloadQueue, (failure: unknown) => setError(`Couldn't steer. ${toFailure(failure).message}`));
  });
  useOwnCommand("thread.editQueuedMessage", () => {
    const editable = queued?.filter((item) => !isCrewWakePrompt(item.prompt));
    const last = editable?.at(-1);
    if (!last) return false;
    void api.removeQueued(last.id).then(() => {
      setDraft(thread.id, last.prompt);
      reloadQueue();
    });
  });
  useOwnCommand("composer.effort", () => {
    const trigger = effortButton();
    if (!trigger) return false;
    traits.openAt(trigger, false);
  });
  useOwnCommand("composer.mode", () => {
    const trigger = effortButton();
    if (!trigger || unmanaged) return false;
    traits.openAt(trigger, true);
  });

  const stepEffort = (step: 1 | -1) => {
    const values = effortOption(model)?.values ?? [];
    if (values.length === 0 || busy) return false;
    const at = values.findIndex((value) => value.id === effortValue(model, thread.effort ?? null)?.id);
    const next = values[(Math.max(at, 0) + step + values.length) % values.length];
    if (next) void setEffort(next.id);
    return true;
  };
  useOwnCommand("composer.increaseEffort", () => stepEffort(1));
  useOwnCommand("composer.decreaseEffort", () => stepEffort(-1));
}
