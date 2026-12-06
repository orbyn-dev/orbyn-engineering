// The Crew map's three reads and lane-message send: the tree of the crew, the labels of its messages, the labels of its board
// facts, and sending a person message into a worker lane. Every Crew route answers 404 while Crew Preview is off.
import { request } from "../../../api/client";
import type { FlowFactList } from "../../../generated/FlowFactList";
import type { FlowMap } from "../../../generated/FlowMap";
import type { FlowMessageList } from "../../../generated/FlowMessageList";
import type { FlowSendMessageBody } from "../../../generated/FlowSendMessageBody";
import type { FlowSendMessageResult } from "../../../generated/FlowSendMessageResult";

export const MESSAGE_PAGE = 50;

const get = <T,>(path: string, signal?: AbortSignal) => request<T>("GET", path, undefined, signal);

export function messagesPath(crew: string, member: string | null, offset: number): string {
  const params = new URLSearchParams({ crew, limit: String(MESSAGE_PAGE) });
  if (member) params.set("member", member);
  if (offset > 0) params.set("offset", String(offset));
  return `/api/crew/flow/messages?${params.toString()}`;
}

export const mapApi = {
  map: (crew: string, signal?: AbortSignal): Promise<FlowMap> => get<FlowMap>(`/api/crew/flow/map?crew=${encodeURIComponent(crew)}`, signal),
  messages: (crew: string, member: string | null, offset: number, signal?: AbortSignal): Promise<FlowMessageList> => get<FlowMessageList>(messagesPath(crew, member, offset), signal),
  facts: (crew: string, signal?: AbortSignal): Promise<FlowFactList> => get<FlowFactList>(`/api/crew/flow/facts?crew=${encodeURIComponent(crew)}`, signal),
  sendMessage: (body: FlowSendMessageBody): Promise<FlowSendMessageResult> => request<FlowSendMessageResult>("POST", "/api/crew/flow/messages/send", body),
};
