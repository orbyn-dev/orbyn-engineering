/** W2's direct-attachment capability read: GET /api/crew/threads/{id}/bots/{bot_id}/attachments. */
import { request } from "../../../../../api/client";
import { normalizeDirectAttachmentCapabilities, type DirectAttachmentCapabilities } from "./directAttachmentContract";

const q = encodeURIComponent;

export async function getDirectAttachmentCapabilities(
  threadId: string,
  botId: string,
  signal?: AbortSignal,
): Promise<DirectAttachmentCapabilities> {
  const raw = await request<unknown>(
    "GET",
    `/api/crew/threads/${q(threadId)}/bots/${q(botId)}/attachments`,
    undefined,
    signal,
    { share: true, fresh: true },
  );
  return normalizeDirectAttachmentCapabilities(raw);
}
