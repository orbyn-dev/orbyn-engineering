/** Keep navigable origins and paths only. Never retain search terms, fragments or credentials. */
export function historyUrl(raw: unknown): string | null {
  if (typeof raw !== "string" || raw.length > 4096) return null;
  try {
    const url = new URL(raw);
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) return null;
    url.search = "";
    url.hash = "";
    return url.href;
  } catch {
    return null;
  }
}

export function recentPages(value: unknown): string[] {
  const pages = new Set<string>();
  if (Array.isArray(value)) {
    for (const entry of value) {
      const page = historyUrl(entry);
      if (page) pages.add(page);
      if (pages.size === 50) break;
    }
  }
  return [...pages];
}
