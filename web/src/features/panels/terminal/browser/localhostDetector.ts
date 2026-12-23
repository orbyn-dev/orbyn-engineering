/** Linear-time matcher for loopback URLs with an explicit port. */
const LOOPBACK_CANDIDATE = /https?:\/\/(?:localhost|127\.0\.0\.1|\[::1\]):(\d+)([^\s<>"'`\p{Cc}]*)/giu;

const LOOPBACK_HOSTS = new Set(["localhost", "127.0.0.1", "[::1]"]);
const TRAILING_CHARS = new Set([".", ",", ";", ":", "!", "?", ")", "]", "}"]);
const LEADING_BOUNDARY_CHARS = new Set([" ", "\t", "\n", "\r", "(", "[", "{", "\"", "'", "<", "`", "|"]);

function trimTrailingPunctuation(value: string): string {
  let end = value.length;
  while (end > 0 && TRAILING_CHARS.has(value[end - 1]!)) end -= 1;
  return end === value.length ? value : value.slice(0, end);
}

function hasValidLeadingBoundary(text: string, index: number): boolean {
  if (index <= 0) return true;
  return LEADING_BOUNDARY_CHARS.has(text[index - 1]!);
}

/** Strips ANSI CSI/OSC escape sequences in O(n) time without control-char regexes. */
function stripAnsi(text: string): string {
  if (!text.includes("\u001b")) return text;
  let out = "";
  let i = 0;
  while (i < text.length) {
    if (text.charCodeAt(i) === 0x1b) {
      const next = text.charCodeAt(i + 1);
      if (next === 0x5b) {
        // CSI: ESC [ ... final byte 0x40..0x7E
        i += 2;
        while (i < text.length && (text.charCodeAt(i) < 0x40 || text.charCodeAt(i) > 0x7e)) i += 1;
        if (i < text.length) i += 1;
        continue;
      }
      if (next === 0x5d) {
        // OSC: ESC ] ... BEL (0x07) or ST (ESC \)
        i += 2;
        while (i < text.length) {
          const code = text.charCodeAt(i);
          if (code === 0x07) {
            i += 1;
            break;
          }
          if (code === 0x1b && text.charCodeAt(i + 1) === 0x5c) {
            i += 2;
            break;
          }
          i += 1;
        }
        continue;
      }
    }
    out += text[i];
    i += 1;
  }
  return out;
}

/**
 * Extracts unique `http(s)://localhost:<port>`, `127.0.0.1:<port>`, and `[::1]:<port>`
 * URLs emitted in terminal output in linear time, rejecting invalid ports (0 or > 65535).
 */
export function detectLoopbackServerUrls(text: string): string[] {
  if (!text) return [];
  const clean = stripAnsi(text);
  const seen = new Set<string>();
  const found: string[] = [];

  for (const match of clean.matchAll(LOOPBACK_CANDIDATE)) {
    const start = match.index ?? 0;
    if (!hasValidLeadingBoundary(clean, start)) continue;
    const raw = trimTrailingPunctuation(match[0]);
    const portText = match[1];
    if (!portText || portText.length > 5 || portText.startsWith("0")) continue;
    const port = Number(portText);
    if (!Number.isInteger(port) || port < 1 || port > 65535) continue;

    // Ensure the port is followed by end-of-token or a valid URL delimiter (`/`, `?`, `#`).
    const rest = trimTrailingPunctuation(match[2] ?? "");
    if (rest.length > 0 && rest[0] !== "/" && rest[0] !== "?" && rest[0] !== "#") continue;
    if (!URL.canParse(raw)) continue;

    const parsed = new URL(raw);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") continue;
    if (!LOOPBACK_HOSTS.has(parsed.hostname.toLowerCase())) continue;
    if (parsed.username || parsed.password) continue;

    const normalized = raw;
    if (!seen.has(normalized)) {
      seen.add(normalized);
      found.push(normalized);
    }
  }

  return found;
}

/** Formats a loopback URL into a compact `host:port` label for pills. */
export function loopbackLabel(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}
