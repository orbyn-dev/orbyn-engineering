export type PointChatAction =
  | { kind: "ready" | "add" | "cancel" | "discard" | "open_thread" | "open_settings" | "retry" | "collapse" | "expand" }
  | { kind: "remove" | "replace" | "preview" | "choose"; index: number }
  | { kind: "draft" | "send"; prompt: string }
  | { kind: "text"; enabled: boolean }
  | { kind: "resize"; height: number };

export interface PointChatView {
  phase: "edit" | "working" | "reply" | "approval" | "retry" | "expired";
  picks: { label: string; image?: string; text?: string }[];
  destinations: { label: string; notice: string; reason?: string }[];
  selected: number;
  prompt?: string;
  preview?: number;
  status?: "Failed" | "Stopped" | "Queued" | "Completed" | "Sent" | "Unconfirmed";
  message?: string;
  error?: string;
  expiring?: boolean;
  confirm?: boolean;
  collapsed?: boolean;
  busy?: boolean;
  canAdd?: boolean;
  canDraft?: boolean;
  canSend?: boolean;
  includeText?: boolean;
  theme?: "light" | "dark" | "dim";
  reducedMotion?: boolean;
}

/** Only convey admission state across a lock, never receipt text or a reply. */
export function receiptStatus(receipt: { queued: boolean; unconfirmed?: boolean }) {
  return receipt.unconfirmed ? "Unconfirmed" : receipt.queued ? "Queued" : "Sent";
}
