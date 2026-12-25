/**
 * Pi compaction covered-item derivation (R2).
 *
 * Pi's `compaction_end.result.firstKeptEntryId` names the first retained branch entry. The count of
 * branch entries before it is derived from the full-branch `get_entries` tree the engine-host already
 * reads at open/rollback (plus incremental reads and, during a prompt's automatic compaction, a
 * full-branch snapshot at `compaction_start`). The count is exact for the branch snapshot; when the
 * tree is absent, stale, or does not contain that entry, no count is returned (never guessed). No
 * covered-token count exists in Pi's event and none is derived from `tokensBefore`.
 */

const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const text = (value) => (typeof value === "string" && value.length > 0 ? value : undefined);

/** Replaces (full tree) or extends (incremental `since` read) the remembered branch entries. */
export const rememberEntries = (session, data, append = false) => {
  const incoming = Array.isArray(data?.entries) ? data.entries : [];
  if (!(session.branch instanceof Map) || !append) session.branch = new Map();
  for (const entry of incoming) {
    if (isObject(entry) && typeof entry.id === "string") session.branch.set(entry.id, entry);
  }
  if (typeof data?.leafId === "string") session.leaf = data.leafId;
  else if (!append) session.leaf = undefined;
};

const chainFrom = (byId, leafId) => {
  if (!(byId instanceof Map) || typeof leafId !== "string") return [];
  const chain = [];
  const seen = new Set();
  for (let id = leafId; id !== undefined && byId.has(id) && !seen.has(id) && chain.length <= byId.size; ) {
    const entry = byId.get(id);
    seen.add(id);
    chain.push(entry);
    id = typeof entry.parentId === "string" ? entry.parentId : undefined;
  }
  return chain.reverse();
};

/** The remembered active branch, oldest first, following parentId from the current leaf. */
export const branchEntries = (session) => chainFrom(session.branch, session.leaf);

/** Walks parentId from `data.leafId` across `data.entries`, returning the active branch oldest first. */
export const branchEntriesFrom = (data) => {
  const incoming = Array.isArray(data?.entries) ? data.entries : [];
  const byId = new Map(
    incoming.filter((entry) => isObject(entry) && typeof entry.id === "string").map((entry) => [entry.id, entry]),
  );
  return chainFrom(byId, typeof data?.leafId === "string" ? data.leafId : undefined);
};

const indexOfId = (entries, id) => entries.findIndex((entry) => entry.id === id);

export const committedCompaction = (event) => isObject(event) && isObject(event.result) && event.aborted !== true && !(typeof event.errorMessage === "string" && event.errorMessage.trim() !== "");

/**
 * Enriches a committed Pi compaction event for forwarding: the derivation source is always present on
 * committed Pi rows (so the UI can show the derived basis even when no count could be resolved), while
 * coveredItems is present only when the branch actually pinned firstKeptEntryId. No covered tokens.
 */
export const compactedUpdate = (session, event) => {
  if (!committedCompaction(event)) return undefined;
  const covered = coveredItemsForCompaction(session, event);
  return {
    ...event,
    result: {
      ...event.result,
      ...(covered === undefined ? {} : { coveredItems: covered }),
      coveredItemsSource: "derived",
    },
  };
};


/** Starts a full-branch snapshot for an automatic compaction inside a prompt run (best effort). */
export const beginCompactionProbe = (session, fetchEntries, onError) => {
  const probe = { entries: undefined, leafId: undefined };
  session.compactionProbe = probe;
  Promise.resolve()
    .then(fetchEntries)
    .then((data) => {
      if (session.compactionProbe !== probe) return;
      probe.entries = Array.isArray(data?.entries) ? data.entries : undefined;
      probe.leafId = text(data?.leafId);
    })
    .catch((cause) => {
      if (session.compactionProbe === probe) onError?.(cause);
    });
};

export const clearCompactionProbe = (session) => {
  session.compactionProbe = undefined;
};

/**
 * Returns the derived covered-item count for a successful Pi `compaction_end`, or undefined when the
 * event has no `firstKeptEntryId`, failed/aborted, or neither the snapshot nor the remembered branch
 * pins that entry. Never returns a guessed count.
 */
export const coveredItemsForCompaction = (session, event) => {
  if (!isObject(event) || event.aborted === true) return undefined;
  if (typeof event.errorMessage === "string" && event.errorMessage.trim() !== "") return undefined;
  const result = isObject(event.result) ? event.result : undefined;
  const firstKept = text(result?.firstKeptEntryId);
  if (firstKept === undefined) return undefined;
  const probe = session.compactionProbe;
  if (Array.isArray(probe?.entries)) {
    const count = indexOfId(branchEntriesFrom(probe), firstKept);
    if (count >= 0) return count;
  }
  const count = indexOfId(branchEntries(session), firstKept);
  return count >= 0 ? count : undefined;
};