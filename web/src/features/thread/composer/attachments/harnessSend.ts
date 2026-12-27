import type { Thread } from "../../../../api/types";
import { isOrbynHarnessEngine } from "../../../../product/engines/harnessModel";
import { resolveModel, useModelStore } from "../../../../product/state/modelStore";
import type { ShownAttachment } from "./AttachmentStrip";

/** Fail before channel routing, uploads, queueing or draft consumption. Core checks again. */
export function harnessMediaError(
  thread: Pick<Thread, "engine" | "model">,
  attachments: readonly Pick<ShownAttachment, "file">[],
  hasTranscript: boolean,
): string | null {
  if (!isOrbynHarnessEngine(thread.engine) || (!attachments.length && !hasTranscript)) return null;
  if (hasTranscript || attachments.some(({ file }) => !file.type.startsWith("image/"))) {
    return "This model can’t read attached files. Remove them or choose another engine.";
  }
  const { byEngine, errors, loading } = useModelStore.getState();
  const catalog = byEngine[thread.engine];
  if (!catalog || catalog.fallback || catalog.error || errors[thread.engine] || loading[thread.engine]) {
    return "Can’t check image support. Refresh the models or remove the images.";
  }
  if (!thread.model) return "Select an image model before sending. Your draft is kept.";
  const model = resolveModel(catalog, thread.model);
  if (!model?.input_modalities?.includes("image")) {
    return "Choose a model that accepts images or remove the images. Your draft is kept.";
  }
  return null;
}
