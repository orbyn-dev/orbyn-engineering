import type { Thread } from "../../../../api/types";

/** Add context only where the visible list would otherwise repeat a title. */
export function duplicateHints(rows: readonly Thread[]): Map<string, string> {
  const groups = new Map<string, Thread[]>();
  for (const row of rows) {
    const key = row.title.trim();
    const group = groups.get(key);
    if (group) group.push(row);
    else groups.set(key, [row]);
  }
  const hints = new Map<string, string>();
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    const times = group.map(({ updated_at }) => {
      const date = new Date(updated_at);
      return Number.isNaN(date.valueOf()) ? "" : date.toTimeString().slice(0, 5);
    });
    const counts = new Map<string, number>();
    for (const time of times) counts.set(time, (counts.get(time) ?? 0) + 1);
    group.forEach(({ id }, index) => {
      const time = times[index]!;
      hints.set(id, time && counts.get(time) === 1 ? time : [time, `#${index + 1}`].filter(Boolean).join(" "));
    });
  }
  return hints;
}

/** The rail holds at most four chats. Keep initials distinct even for identical titles. */
export function railMonograms(threads: readonly Thread[]): string[] {
  const used = new Set<string>();
  return threads.map(({ title }) => {
    const letters = title.trim().split(/\s+/, 2).map((word) => Array.from(word)[0]).join("").toUpperCase();
    const initial = Array.from(letters)[0] ?? "•";
    let mark = letters || initial;
    for (let n = 2; used.has(mark); n++) mark = initial + n;
    used.add(mark);
    return mark;
  });
}
