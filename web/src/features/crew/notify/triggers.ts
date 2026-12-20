import type { NeedsYouKind } from "../../../generated/NeedsYouKind";
import type { CrewNotificationTriggers } from "../../../product/state/ui";

/** Maps a NeedsYouKind to its per-trigger switch; operational and safety kinds remain governed by master `crewNotifications`. */
export function isNeedsYouTriggerEnabled(kind: NeedsYouKind, triggers: CrewNotificationTriggers): boolean {
  switch (kind) {
    case "task_needs_person":
      return triggers.questions;
    case "command_approval":
      return triggers.approvals;
    case "merge_waiting":
    case "merge_gate_waiting":
      return triggers.blockedMerges;
    case "watch_failing":
    case "watch_could_not_run":
      return triggers.failingWatch;
    case "could_not_start":
    case "manual_check":
    case "background_review":
    case "tripwire_stop":
    case "worker_stopped_twice":
    case "could_not_stop":
    case "repair_proposal":
      return true;
    default: {
      const _exhaustive: never = kind;
      void _exhaustive;
      return true;
    }
  }
}
