// K5-a: latest recorded skill inventory change. Parser for the raw `skill.inventory` custom
// event (used by Explain on a worker's own log) and the compact Session/Explain row. Metadata
// only: identities (`origin:name`), omitted counts and completeness; never a body, description
// or path. W5's `SessionSkillInventory` read-model shape is mirrored until its generated TS lands.
import { useId, useState } from "react";
import type { JsonValue, WireThreadEvent } from "../../../../../api/types";
import { shortClock } from "../../session/sessionFormat";
import { asRecord, safeText } from "../evidenceFormat";

export interface SkillInventoryChange {
  key: string;
  at: string | null;
  added: string[];
  removed: string[];
  changed: string[];
  omitted: { added: number; removed: number; changed: number };
  complete: boolean;
  note: string;
  counts: { added: number; changed: number; removed: number };
}

/** W5's note copy for the latest change (complete / incomplete scan). */
export function skillInventoryNote(complete: boolean): string {
  return "Latest recorded skill inventory change on this thread. Identities only; no skill body, description or path is included. Omitted counts mean more identities changed than are listed."
    + (complete ? "" : " The inventory scan was incomplete, so an absent skill may be missing rather than removed.");
}

const MAX_NAMES = 20;
const MAX_NAME_CHARS = 80;

function namesOf(value: unknown, missingMeansEmpty = false): string[] | null {
  if (value === undefined && missingMeansEmpty) return [];
  if (!Array.isArray(value)) return null;
  const out: string[] = [];
  for (const raw of value) {
    if (out.length >= MAX_NAMES) break;
    const name = typeof raw === "string" ? safeText(raw, MAX_NAME_CHARS) : null;
    if (name) out.push(name);
  }
  return out;
}

function omittedOf(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? Math.floor(value) : 0;
}

function build(key: string, at: string | null, lists: { added: unknown; removed: unknown; changed: unknown }, omittedRaw: { added: unknown; removed: unknown; changed: unknown }, complete: boolean, note?: string, missingMeansEmpty = false): SkillInventoryChange | null {
  const added = namesOf(lists.added, missingMeansEmpty);
  const removed = namesOf(lists.removed, missingMeansEmpty);
  const changed = namesOf(lists.changed, missingMeansEmpty);
  if (!added || !removed || !changed) return null;
  // The raw event may list more than the read model's 20; the rest count as omitted.
  const extra = (list: string[], raw: unknown) => Math.max(0, (Array.isArray(raw) ? raw.length : 0) - list.length);
  const omitted = {
    added: omittedOf(omittedRaw.added) + extra(added, lists.added),
    removed: omittedOf(omittedRaw.removed) + extra(removed, lists.removed),
    changed: omittedOf(omittedRaw.changed) + extra(changed, lists.changed),
  };
  return {
    key,
    at,
    added,
    removed,
    changed,
    omitted,
    complete,
    note: note && note.trim() ? note.trim() : skillInventoryNote(complete),
    counts: {
      added: added.length + omitted.added,
      changed: changed.length + omitted.changed,
      removed: removed.length + omitted.removed,
    },
  };
}

/** Parses one W5 SessionSkillInventory read-model value (already capped at 20 by the service). */
export function sessionSkillInventoryOf(value: unknown): SkillInventoryChange | null {
  const body = asRecord(value as JsonValue);
  if (!body) return null;
  if (typeof body.inventory_complete !== "boolean") return null;
  const at = typeof body.at === "string" && body.at.trim() ? body.at : null;
  const note = typeof body.note === "string" && body.note.trim() ? body.note.trim() : null;
  return build("session:" + (at ?? "unknown"), at, { added: body.added, removed: body.removed, changed: body.changed }, { added: body.added_omitted, removed: body.removed_omitted, changed: body.changed_omitted }, body.inventory_complete, note ?? undefined, true);
}

/**
 * Latest valid `skill.inventory` event in the loaded transcript (optionally for one thread).
 * Malformed events are ignored and an earlier valid one wins; no valid event -> null.
 */
export function skillInventoryOfEvents(events: readonly WireThreadEvent[], threadId?: string | null): SkillInventoryChange | null {
  let latest: SkillInventoryChange | null = null;
  let latestSeq = -1;
  for (const wire of events) {
    if (wire.event.type !== "CUSTOM" || wire.event.name !== "skill.inventory") continue;
    if (threadId && wire.thread_id !== threadId) continue;
    if (!Number.isSafeInteger(wire.seq) || wire.seq <= latestSeq) continue;
    const body = asRecord(wire.event.value);
    if (!body || typeof body.inventory_complete !== "boolean") continue;
    const parsed = build("event:" + wire.seq, wire.ts ?? null, { added: body.added, removed: body.removed, changed: body.changed }, { added: body.added_omitted, removed: body.removed_omitted, changed: body.changed_omitted }, body.inventory_complete);
    if (!parsed) continue;
    latest = parsed;
    latestSeq = wire.seq;
  }
  return latest;
}

export function skillInventoryTitle(inventory: Pick<SkillInventoryChange, "counts">): string {
  const { added, changed, removed } = inventory.counts;
  return "Skill library changed · +" + added + " ~" + changed + " −" + removed;
}

/**
 * Compact K5-a row: counts, the once-only guidance, incomplete note and expandable identities.
 * No action and no dismissal; running attempts keep their pinned revision.
 */
export function SkillInventoryRow({ inventory, variant }: { inventory: SkillInventoryChange; variant: "session" | "explain" }) {
  const [open, setOpen] = useState(false);
  const bodyId = useId();
  const groups = [
    { key: "added", label: "Added", names: inventory.added, omitted: inventory.omitted.added },
    { key: "changed", label: "Changed", names: inventory.changed, omitted: inventory.omitted.changed },
    { key: "removed", label: "Removed", names: inventory.removed, omitted: inventory.omitted.removed },
  ].filter((group) => group.names.length > 0 || group.omitted > 0);
  const clock = shortClock(inventory.at);
  return (
    <div
      className={"crew-skill-inventory crew-skill-inventory-" + variant}
      data-skill-inventory={variant}
      data-inventory-complete={inventory.complete ? "true" : "false"}
      data-inventory-added={inventory.counts.added}
      data-inventory-changed={inventory.counts.changed}
      data-inventory-removed={inventory.counts.removed}
    >
      <button
        type="button"
        className="crew-skill-inventory-head"
        aria-expanded={open}
        aria-controls={bodyId}
        aria-label={skillInventoryTitle(inventory) + (open ? " · Hide names" : " · Show names")}
        onClick={() => setOpen((value) => !value)}
      >
        <span className="crew-skill-inventory-title">{skillInventoryTitle(inventory)}</span>
        <span className="crew-skill-inventory-toggle">{open ? "Hide names" : "Show names"}</span>
      </button>
      <small className="crew-skill-inventory-guidance">New attempts use this; running attempts keep their pinned revision</small>
      {inventory.complete ? null : <small className="crew-skill-inventory-incomplete">Inventory incomplete; the list may be partial.</small>}
      {open ? (
        <div id={bodyId} className="crew-skill-inventory-body">
          {groups.length === 0 ? (
            <small className="crew-skill-inventory-note">No identities were listed; the recorded change is a completeness change only.</small>
          ) : groups.map((group) => (
            <div key={group.key} className="crew-skill-inventory-group" data-inventory-group={group.key}>
              <span className="crew-skill-inventory-label">{group.label}:</span>
              {group.names.length > 0 ? <span className="crew-skill-inventory-names">{group.names.join(", ")}</span> : null}
              {group.omitted > 0 ? <span className="crew-skill-inventory-omitted">{group.omitted} omitted</span> : null}
            </div>
          ))}
          <small className="crew-skill-inventory-note">{inventory.note}</small>
          {clock ? <small className="crew-skill-inventory-at">Recorded {clock}</small> : null}
        </div>
      ) : null}
    </div>
  );
}
