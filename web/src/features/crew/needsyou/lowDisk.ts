import type { FlowCard } from "../../../generated/FlowCard";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import { routeHref } from "../../../product/state/route";
import { diskLowOf, diskSentence, NO_WORKER_RAN, type DiskLow } from "../tool";
import type { NeedsItem } from "./model";

export const MAINTENANCE_HREF = routeHref({ name: "settings", section: "maintenance" });

/** What the card says when the service gave no reason. */
export const NEVER_RAN = "The worker never ran.";

/**
 * A could-not-start card with the refusal's structured fields, when the service sends them: the
 * `CrewError`'s code and the two numbers (never a path). A card without them is an older answer and
 * keeps the reason it carries.
 */
export type CouldNotStartCard = FlowCard & {
  code?: string | null;
  free_bytes?: number | null;
  floor_gb?: number | null;
};

const time = (text: string | null | undefined) => {
  const at = text ? Date.parse(text) : Number.NaN;
  return Number.isNaN(at) ? null : at;
};

const nameOf = (item: { name?: string | null; id: string }): string | null => {
  const name = item.name?.trim();
  return name && name !== item.id && !/^sha256:/.test(name) ? name : null;
};

/** Fields a low-disk `could_not_start` row shares whether it came from a board card or the needs-you feed. */
export function lowDiskFields(lowDisk: DiskLow, dismissible: boolean): Pick<NeedsItem, "cost" | "hint" | "lowDisk" | "cleanupHref" | "actions"> {
  return {
    cost: diskSentence(lowDisk.free_bytes, lowDisk.floor_gb),
    hint: NO_WORKER_RAN,
    lowDisk: true,
    cleanupHref: MAINTENANCE_HREF,
    actions: dismissible ? [{ key: "dismiss", label: "Dismiss" }] : [],
  };
}

/**
 * Tasks refused at their start, from the Needs you column of each crew's board. Not an approval: nothing is asked of the person but
 * to retry the task on another engine or dismiss it, so the item has no Approve or Deny. The reason is the service's own redacted
 * text, drawn as text. A `disk_low` refusal is read from its code and numbers, never from that sentence: it writes the disk
 * sentence, says what did not happen, offers Clean up and Dismiss (another engine writes to the same disk).
 */
export function couldNotStartItems(cards: CouldNotStartCard[]): NeedsItem[] {
  return cards
    .filter((card) => card.could_not_start)
    .map((card) => {
      const lowDisk = diskLowOf(card);
      const name = nameOf(card) ?? "A task";
      return {
        id: `task:${card.id}`,
        kind: "could_not_start" as const,
        // The task's name: the narrow card's title (its kind label says "Could not start"). The wide row keeps the drawn frame's "Could not start" in bold (NeedsRow).
        title: name,
        risk: null,
        undo: null,
        from: `${name}${card.engine ? ` · ${card.engine}` : ""}`,
        ...(lowDisk
          ? lowDiskFields(lowDisk, true)
          : {
              cost: card.reason?.trim() || NEVER_RAN,
              hint: undefined,
              actions: [{ key: "retry" as const, label: "Retry on another engine", primary: true }, { key: "dismiss" as const, label: "Dismiss" }],
            }),
        since: time(card.updated_at),
        engine: card.engine ?? undefined,
        ref: card.id,
        // The field's own item for this task has the task's id; its Dismiss asks the service.
        serviceKind: "could_not_start" as const,
        serviceId: card.id,
        ...(card.updated_at ? { serviceSince: card.updated_at } : {}),
        dismissible: true,
      };
    });
}

/** Non-low-disk `could_not_start` summary items built from `/api/crew/needs-you` when crew boards are deferred. */
export function couldNotStartNeedsSummaryItems(read: { items: NeedsYouItem[] }): NeedsItem[] {
  return read.items.flatMap((item) => {
    if (item.kind !== "could_not_start" || diskLowOf(item)) return [];
    const title = nameOf(item) ?? "A task";
    return [{
      id: item.id.startsWith("disk-low:") ? item.id : `task:${item.id}`,
      kind: "could_not_start" as const,
      title,
      risk: null,
      undo: null,
      from: title,
      cost: item.reason?.trim() || NEVER_RAN,
      since: time(item.since),
      actions: [{ key: "retry" as const, label: "Retry on another engine", primary: true }, { key: "dismiss" as const, label: "Dismiss" }],
      serviceKind: item.kind,
      serviceId: item.id,
      serviceSince: item.since,
      ...(item.version ? { serviceVersion: item.version } : {}),
      dismissible: item.dismissible,
      ref: item.id,
      ...(item.project_id ? { project: item.project_id } : {}),
    }];
  });
}

/**
 * Low-disk `could_not_start` items from the shared needs-you read (`GET /api/crew/needs-you`), including live project
 * low-disk pauses (which have no task row and are not dismissible) and any `disk_low` refusal not already shown via
 * `couldNotStartItems`. Formats remaining space in GB or whole MB via `diskSentence` and links to Maintenance.
 */
export function lowDiskNeedsItems(read: { items: NeedsYouItem[] }): NeedsItem[] {
  return read.items.flatMap((item) => {
    if (item.kind !== "could_not_start") return [];
    const lowDisk = diskLowOf(item);
    if (!lowDisk) return [];
    const title = nameOf(item) ?? "A task";
    return [{
      id: item.id.startsWith("disk-low:") ? item.id : `task:${item.id}`,
      kind: "could_not_start" as const,
      title,
      risk: null,
      undo: null,
      from: title,
      since: time(item.since),
      serviceKind: item.kind,
      serviceId: item.id,
      serviceSince: item.since,
      ...(item.version ? { serviceVersion: item.version } : {}),
      dismissible: item.dismissible,
      ref: item.id,
      ...(item.project_id ? { project: item.project_id } : {}),
      ...lowDiskFields(lowDisk, item.dismissible),
    }];
  });
}
