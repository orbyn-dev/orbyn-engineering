import { api } from "../../../api/client";
import type { Approval } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { sameData } from "../workspaceThreadMerge";
import { idle, type Loadable } from "./equality";

// Code Mode provenance is display-only, including when omitted from a reply.
const sameRequest = (a: Approval, b?: Approval) =>
  !!b && sameData({ ...a, via: null }, { ...b, via: null });

function isReceipt(request: Approval, row: unknown): row is Approval {
  if (!row || typeof row !== "object" || !("state" in row)) return false;
  if (row.state !== "allowed" && row.state !== "denied" && row.state !== "expired") return false;
  let detail = request.detail;
  // Device decisions append just the grant duration or denial to the requested scope.
  if (request.kind === "device" && detail && typeof detail === "object" && !Array.isArray(detail)
    && "detail" in row && row.detail && typeof row.detail === "object" && "answer" in row.detail) {
    const answer = row.detail.answer;
    if (typeof answer !== "string") return false;
    const granted = row.state === "allowed" && (answer === "once" || answer === "thread");
    if (!granted && !(row.state === "denied" && answer === "deny")) return false;
    detail = { ...detail, answer };
  }
  return sameData({ ...request, detail, via: null }, {
    ...row, via: null, state: request.state, decided_by: request.decided_by, decided_at: request.decided_at,
  });
}

export interface ApprovalState {
  approvals: Loadable<Approval[]>;
  /** Decisions this client received, so a card shows its outcome at once. */
  receipts: Record<string, Approval>;
  /** Survives timeline unmounts. Never persist a decision or replay its write. */
  decisions: Record<string, { request: Approval; phase: "sending" | "unknown" }>;
  decideRequest(request: Approval, allow: boolean, remember: boolean, feedback?: string): Promise<"confirmed" | "already" | "unknown">;
  checkDecision(request: Approval): Promise<void>;
  refreshApprovals(): Promise<void>;
  putReceipt(approval: Approval): void;
}

export function approvalState(
  set: (update: Partial<ApprovalState> | ((state: ApprovalState) => Partial<ApprovalState>)) => void,
  get: () => ApprovalState,
): ApprovalState {
  let generation = 0;
  return {
    approvals: idle(),
    receipts: {},
    decisions: {},

    async decideRequest(request, allow, remember, feedback) {
      const { id } = request;
      const live = get().approvals.data?.find((row) => row.id === id);
      if (request.state !== "pending" || get().decisions[id] || get().receipts[id]
        || (live && !sameRequest(live, request))) return "unknown";
      const attempt = { request, phase: "sending" as const };
      set({ decisions: { ...get().decisions, [id]: attempt } });
      let result: unknown;
      let already = false;
      try {
        result = await (feedback === undefined
          ? api.decideApproval(id, allow, remember)
          : api.decideApproval(id, allow, remember, feedback));
      } catch (failure) {
        if (get().decisions[id] !== attempt) return "unknown";
        const known = toFailure(failure);
        if (known.code === "already_decided") {
          already = true;
          result = known.detail;
        } else if (known.status >= 400 && known.status < 500 && known.status !== 408) {
          const decisions = { ...get().decisions };
          delete decisions[id];
          set({ decisions });
          throw known;
        }
      }
      if (get().decisions[id] !== attempt) return "unknown";
      if (isReceipt(request, result)) {
        get().putReceipt(result);
        if (already) void get().refreshApprovals();
        return already || result.state !== (allow ? "allowed" : "denied") ? "already" : "confirmed";
      }
      set({ decisions: { ...get().decisions, [id]: { request, phase: "unknown" } } });
      return "unknown";
    },

    async checkDecision(request) {
      const { id } = request;
      const held = get().decisions[id];
      if (held?.phase !== "unknown" || !sameRequest(request, held.request)) return;
      // Replacing the token retires older checks, even if the card unmounted and reopened.
      const check = { ...held };
      set({ decisions: { ...get().decisions, [id]: check } });
      const recent = await api.recentApprovals().catch(() => null);
      if (get().decisions[id] !== check || !Array.isArray(recent)) return;
      const row = recent.find((candidate) => candidate?.id === id);
      const live = get().approvals.data?.find((item) => item.id === id);
      if (live && !sameRequest(request, live)) return;
      if (isReceipt(request, row)) {
        get().putReceipt(row);
      } else if (sameRequest(request, row)) {
        const decisions = { ...get().decisions };
        delete decisions[id];
        set({ decisions });
      }
    },

    async refreshApprovals() {
      const read = ++generation;
      const before = get().receipts;
      if (!get().approvals.data) set((state) => ({ approvals: { ...state.approvals, loading: true } }));
      try {
        const pending = await api.pendingApprovals();
        if (read !== generation) return;
        // A decision can finish while this read is in flight. Keep unrelated requests from the same response.
        const receipts = get().receipts;
        const data = pending.filter((item) => {
          const receipt = receipts[item.id];
          return !receipt || receipt === before[item.id] || receipt.state === "pending"
            || receipt.thread_id !== item.thread_id || receipt.run_id !== item.run_id;
        });
        const previous = get().approvals;
        if (previous.data && sameData(previous.data, data)) {
          if (previous.error || previous.loading) set({ approvals: { data: previous.data, error: null, loading: false } });
          return;
        }
        set({ approvals: { data, error: null, loading: false } });
      } catch (error) {
        if (read === generation) {
          set((state) => ({
            approvals: { data: state.approvals.data, error: toFailure(error), loading: false },
          }));
        }
      }
    },

    putReceipt(approval) {
      const decisions = { ...get().decisions };
      delete decisions[approval.id];
      set((state) => ({
        decisions,
        receipts: { ...state.receipts, [approval.id]: approval },
        approvals: {
          ...state.approvals,
          data: (state.approvals.data ?? []).filter((a) => a.id !== approval.id),
        },
      }));
    },
  };
}
