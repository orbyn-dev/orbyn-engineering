/**
 * Formats a terminal's starting working directory into a compact 1-2 segment label
 * for split pane headers and confirmation dialogs, handling both `/` and `\` separators.
 * Returns `null` when the path is absent or blank.
 */
export function formatTerminalCwd(cwd?: string | null): string | null {
  const trimmed = cwd?.trim();
  if (!trimmed) return null;
  const parts = trimmed.split(/[\\/]+/).filter(Boolean);
  if (parts.length === 0) return trimmed;
  if (parts.length === 1 && /^[A-Za-z]:$/.test(parts[0]!)) return trimmed;
  return parts.slice(-2).join("/");
}
