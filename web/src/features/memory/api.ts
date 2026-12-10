import { request } from "../../api/client";
import type { CreateMemoryInput } from "../../generated/CreateMemoryInput";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryList } from "../../generated/MemoryList";
import type { MemoryScope } from "../../generated/MemoryScope";
import type { UpdateMemoryInput } from "../../generated/UpdateMemoryInput";

export interface MemoryQuery {
  scope?: MemoryScope;
  project_id?: string;
  saved_by?: string;
  q?: string;
}

function queryString(query?: MemoryQuery): string {
  if (!query) return "";
  const params = new URLSearchParams();
  if (query.scope) params.set("scope", query.scope);
  if (query.project_id) params.set("project_id", query.project_id);
  if (query.saved_by) params.set("saved_by", query.saved_by);
  if (query.q && query.q.trim() !== "") params.set("q", query.q.trim());
  const text = params.toString();
  return text ? `?${text}` : "";
}

export const listMemories = (query?: MemoryQuery, signal?: AbortSignal): Promise<MemoryList> =>
  request("GET", `/api/memory${queryString(query)}`, undefined, signal, { priority: "foreground" });

export const getMemory = (id: string, signal?: AbortSignal): Promise<MemoryEntry> =>
  request("GET", `/api/memory/${encodeURIComponent(id)}`, undefined, signal, { priority: "foreground" });

export const createMemory = (input: CreateMemoryInput): Promise<MemoryEntry> =>
  request("POST", "/api/memory", input);

export const updateMemory = (id: string, input: UpdateMemoryInput): Promise<MemoryEntry> =>
  request("PATCH", `/api/memory/${encodeURIComponent(id)}`, input);

export const approveMemory = (id: string): Promise<MemoryEntry> =>
  request("POST", `/api/memory/${encodeURIComponent(id)}/approve`, {});

export const forgetMemory = (id: string): Promise<void> =>
  request("DELETE", `/api/memory/${encodeURIComponent(id)}`);

export const restoreMemory = (id: string): Promise<MemoryEntry> =>
  request("POST", `/api/memory/${encodeURIComponent(id)}/restore`, {});
