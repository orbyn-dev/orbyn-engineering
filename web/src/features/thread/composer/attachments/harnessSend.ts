import type { Thread } from "../../../../api/types";
import { isOrbynHarnessEngine } from "../../../../product/engines/harnessModel";
import { resolveModel, useModelStore } from "../../../../product/state/modelStore";
import type { ShownAttachment } from "./AttachmentStrip";
import { MAX_IMAGE_BYTES } from "./photoConversion";

/** Uploads may already be on the shelf. Check the kept representation before dispatch. */
const formats = new Set(["image/png", "image/jpeg", "image/webp"]);
export function harnessMediaError(
  thread: Pick<Thread, "engine" | "model">,
  attachments: readonly Pick<ShownAttachment, "file" | "stored">[],
  hasTranscript: boolean,
  inheritedModel?: string | null,
): string | null {
  if (!isOrbynHarnessEngine(thread.engine) || (!attachments.length && !hasTranscript)) return null;
  if (hasTranscript) return "This model can’t read attached files. Remove them or choose another engine.";
  if (attachments.length > 4) return "Keep up to four images per message.";
  let encoded = 0;
  for (const { file, stored } of attachments) {
    if (!formats.has(stored?.mime ?? file.type)) return "Attach only PNG, JPEG or WebP images.";
    const bytes = stored?.size ?? file.size;
    if (!Number.isSafeInteger(bytes) || bytes < 1 || bytes > MAX_IMAGE_BYTES) {
      return "Use a nonempty image up to 10 MiB.";
    }
    encoded += Math.ceil(bytes / 3) * 4;
  }
  if (encoded > 20 * 1024 * 1024) {
    return "The combined images exceed the 20 MiB upload limit after encoding. Remove or shrink an image. Your draft is kept.";
  }
  const { byEngine, errors, loading } = useModelStore.getState();
  const catalog = byEngine[thread.engine];
  if (!catalog || catalog.fallback || catalog.error || errors[thread.engine] || loading[thread.engine]) {
    return "Can’t check image support. Refresh the models or remove the images.";
  }
  const id = thread.model ?? inheritedModel;
  if (!id) return "Select an image model before sending. Your draft is kept.";
  const model = resolveModel(catalog, id);
  if (!model?.input_modalities?.includes("image")) {
    return "Choose a model that accepts images or remove the images. Your draft is kept.";
  }
  return null;
}
