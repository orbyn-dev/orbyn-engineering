/** Direct-draft attachments: the shared composer upload/convert pipeline, kept per recipient and persisted. */
import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import type { Thread } from "../../../../../api/types";
import { useWorkspace } from "../../../../../product/state/workspace";
import { attachmentKindOf } from "../../../composer/attachments/attachmentMeta";
import type { ShownAttachment } from "../../../composer/attachments/AttachmentStrip";
import { useAttachments } from "../../../composer/attachments/useAttachments";
import { chiefAddressTarget } from "../chiefDraft";
import {
  attachmentKindAllowed,
  attachmentKindsUnavailable,
  directAttachmentCountCopy,
  directAttachmentFileLimitCopy,
  directAttachmentImageLimitCopy,
  directAttachmentKindCopy,
  directAttachmentTotalLimitCopy,
  directAttachmentUnsupportedCopy,
  type DirectAttachmentCapabilities,
  type DirectAttachmentKind,
} from "./directAttachmentContract";
import {
  attachmentIdsOf,
  directAttachmentKey,
  readyAttachmentMetas,
  restoreShownAttachment,
  type DirectAttachmentMeta,
} from "./directAttachments";
import type { DirectRecipient } from "../directModel";
import { getDirectAttachments, setDirectAttachments } from "../directStore";

const CONVERSATION_UNAVAILABLE = "Attachments can’t be sent here: this conversation can’t receive them.";
const FAILED_UPLOAD = "An attachment didn’t upload. Retry or remove it before sending.";
const WAITING_UPLOAD = "Waiting for attachments to finish uploading…";

export interface DirectAttachmentsInput {
  threadId: string;
  projectId: string;
  botId: string;
  botName: string;
  recipient: DirectRecipient;
  /** W2's capability read for the chosen bot; null means unknown and the service stays the authority. */
  capability: DirectAttachmentCapabilities | null;
}

export interface DirectAttachmentsState {
  attachments: ShownAttachment[];
  ready: DirectAttachmentMeta[];
  ids: string[];
  filePicker: RefObject<HTMLInputElement | null>;
  /** The visible refusal/limit/error alert, when one applies. */
  alert: string | null;
  /** `alert` for refusals/blocks, `status` for an upload still in flight. */
  alertRole: "alert" | "status";
  setAttachments: (change: ShownAttachment[] | ((current: ShownAttachment[]) => ShownAttachment[])) => void;
  startUpload(entry: ShownAttachment): void;
  cancel(entry: ShownAttachment): void;
  /** Why the current attachments block sending (or null). */
  blockReason: string | null;
  /** Visible capability note when the picker is disabled before picking. */
  pickerNote: string | null;
  pickerDisabled: boolean;
  pickerDisabledReason: string | null;
  uploading: boolean;
  pick(files: FileList | File[] | null): void;
  /** Drop the ids actually sent; newer attachments added meanwhile stay. */
  clearSent(ids: readonly string[]): void;
}

const fileLimitOf = (capability: DirectAttachmentCapabilities, kind: DirectAttachmentKind): number =>
  kind === "image" ? capability.max_image_bytes : capability.max_file_bytes;

const limitCopy = (capability: DirectAttachmentCapabilities, kind: DirectAttachmentKind): string =>
  kind === "image" ? directAttachmentImageLimitCopy(capability.max_image_bytes) : directAttachmentFileLimitCopy(capability.max_file_bytes);

/**
 * Reuses `useAttachments` (upload, photo conversion, per-chip Retry/Cancel) with a per-recipient shelf and
 * the existing direct draft store: ready attachments persist beside text and quote and restore after reload.
 */
export function useDirectAttachments({
  threadId,
  projectId,
  botId,
  botName,
  recipient,
  capability,
}: DirectAttachmentsInput): DirectAttachmentsState {
  const parent = useWorkspace((state) => state.threads[threadId]);
  const uploadThread = useMemo<Thread>(
    () => parent ?? ({ id: threadId, project_id: projectId } as Thread),
    [parent, projectId, threadId],
  );
  const attachKey = directAttachmentKey({ projectId, parentThreadId: threadId, recipient, botId });
  const [alert, setAlert] = useState<string | null>(null);
  const { attachments, setAttachments, filePicker, startUpload, upload, cancel } = useAttachments(uploadThread, setAlert, attachKey);
  const hydratedRef = useRef<string | null>(null);

  // Hydrate a reloaded recipient draft from the persisted metadata once, then keep the store in step with
  // the shelf (uploads finishing, removals, sends). Metadata only: the bytes stay on the service.
  useEffect(() => {
    if (hydratedRef.current !== attachKey) {
      hydratedRef.current = attachKey;
      const kept = getDirectAttachments(attachKey);
      if (attachments.length === 0 && kept.length > 0) {
        setAttachments(kept.map(restoreShownAttachment));
        return;
      }
    }
    setDirectAttachments(attachKey, readyAttachmentMetas(attachments));
  }, [attachKey, attachments, setAttachments]);

  useEffect(() => {
    setAlert(null);
  }, [attachKey]);

  const ready = useMemo(() => readyAttachmentMetas(attachments), [attachments]);
  const ids = useMemo(() => attachmentIdsOf(ready), [ready]);
  const pending = attachments.some((entry) => entry.id === null && !entry.failure);
  const failed = attachments.some((entry) => entry.failure !== null);
  const addressable = chiefAddressTarget(threadId, projectId);
  const unsupported = attachmentKindsUnavailable(capability);
  const unsupportedCopy = unsupported && capability ? directAttachmentUnsupportedCopy(capability, botName) : null;
  const pickerDisabled = recipient !== "direct" || !addressable || unsupported;
  const pickerDisabledReason = unsupported
    ? unsupportedCopy
    : recipient !== "direct"
      ? `Attachments go with a direct message to ${botName}.`
      : !addressable
        ? CONVERSATION_UNAVAILABLE
        : null;
  const pickerNote = unsupportedCopy ?? (recipient === "direct" && !addressable ? CONVERSATION_UNAVAILABLE : null);

  // Revalidate the current shelf against the capability that is true now (it can change after a reload or
  // when a chosen bot changes): an unsupported kind, cap or failed upload blocks the send with the real reason.
  const currentTotal = ready.reduce((sum, meta) => sum + meta.size, 0);
  const invalidKind = attachments.find((entry) => entry.id !== null && capability !== null && !attachmentKindAllowed(capability, attachmentKindOf(entry.file)));
  const oversized = attachments.find((entry) => {
    if (entry.id === null || capability === null || !attachmentKindAllowed(capability, attachmentKindOf(entry.file))) return false;
    const limit = fileLimitOf(capability, attachmentKindOf(entry.file));
    return limit > 0 && entry.file.size > limit;
  });
  const overCount = capability !== null && capability.max_count > 0 && ready.length > capability.max_count;
  const overTotal = capability !== null && capability.max_total_bytes > 0 && currentTotal > capability.max_total_bytes;
  // A capability or conversation problem blocks the send only while attachments are actually being sent;
  // a text/quote-only message still goes through (the picker already explains why files are unavailable).
  const blockReason = attachments.length === 0
    ? null
    : !addressable
      ? CONVERSATION_UNAVAILABLE
      : unsupportedCopy
        ? unsupportedCopy
        : invalidKind && capability !== null
          ? directAttachmentKindCopy(capability, attachmentKindOf(invalidKind.file), botName)
          : oversized && capability !== null
            ? limitCopy(capability, attachmentKindOf(oversized.file))
            : overCount && capability !== null
              ? directAttachmentCountCopy(capability.max_count)
              : overTotal && capability !== null
                ? directAttachmentTotalLimitCopy(capability.max_total_bytes)
                : failed
                  ? FAILED_UPLOAD
                  : null;
  const visibleAlert = alert ?? blockReason ?? (pending ? WAITING_UPLOAD : null);
  const alertRole: "alert" | "status" = !alert && !blockReason && pending ? "status" : "alert";

  const pick = (files: FileList | File[] | null) => {
    const selected = files ? Array.from(files) : [];
    if (filePicker.current) filePicker.current.value = "";
    if (selected.length === 0) return;
    if (pickerDisabled) {
      setAlert(pickerDisabledReason ?? CONVERSATION_UNAVAILABLE);
      return;
    }
    const accepted: File[] = [];
    const refusals: string[] = [];
    let count = ready.length;
    let total = currentTotal;
    for (const file of selected) {
      const kind = attachmentKindOf(file);
      if (capability !== null) {
        if (!attachmentKindAllowed(capability, kind)) {
          refusals.push(directAttachmentKindCopy(capability, kind, botName));
          continue;
        }
        const limit = fileLimitOf(capability, kind);
        if (limit > 0 && file.size > limit) {
          refusals.push(limitCopy(capability, kind));
          continue;
        }
        if (capability.max_count > 0 && count >= capability.max_count) {
          refusals.push(directAttachmentCountCopy(capability.max_count));
          continue;
        }
        if (capability.max_total_bytes > 0 && total + file.size > capability.max_total_bytes) {
          refusals.push(directAttachmentTotalLimitCopy(capability.max_total_bytes));
          continue;
        }
      }
      accepted.push(file);
      count += 1;
      total += file.size;
    }
    if (accepted.length > 0) upload(accepted);
    setAlert(refusals.length > 0 ? [...new Set(refusals)].join(" ") : null);
  };

  const clearSent = useCallback((sentIds: readonly string[]) => {
    if (sentIds.length === 0) return;
    setAttachments((current) => current.filter((entry) => !(entry.id !== null && sentIds.includes(entry.id))));
  }, [setAttachments]);

  return {
    attachments,
    ready,
    ids,
    filePicker,
    alert: visibleAlert,
    alertRole,
    setAttachments,
    startUpload,
    cancel,
    blockReason,
    pickerNote,
    pickerDisabled,
    pickerDisabledReason,
    uploading: pending,
    pick,
    clearSent,
  };
}
