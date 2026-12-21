/**
 * Pattern-based API key detector and safe masking/redaction helpers for pasted composer text.
 *
 * Detector limits (by design):
 * - Matches well-known structured provider key prefixes (OpenAI, Anthropic, GitHub, Google, AWS,
 *   xAI, Groq, Hugging Face, Cursor-style keys) to catch accidental credential pastes before
 *   draft persistence or attachment upload.
 * - Intentionally avoids generic high-entropy hex/base64 matching so ordinary git SHAs, UUIDs,
 *   hashes, and code identifiers do not flood the composer with false positives.
 * - Any remaining false positive can be explicitly dismissed per candidate with "Keep as text".
 */

export type ProviderHint =
  | "anthropic"
  | "openai"
  | "github"
  | "google"
  | "aws"
  | "xai"
  | "groq"
  | "huggingface"
  | "cursor";

export interface DetectedApiKey {
  id: string;
  providerHint: ProviderHint;
  label: string;
  /** Masked display string (prefix + bullets + last 4 chars). Never contains the middle secret. */
  masked: string;
  /** 1-based line number inside the pasted text. */
  line: number;
  /** Inclusive start offset in the pasted text. */
  start: number;
  /** Exclusive end offset in the pasted text. */
  end: number;
  /** Raw matched substring. Held in memory only while under review; never persisted or logged. */
  raw: string;
}

export type CandidateResolution = "pending" | "removed" | "stored" | "kept";

interface PatternSpec {
  providerHint: ProviderHint;
  label: string;
  maskPrefix: (raw: string) => string;
  regex: RegExp;
}

/**
 * Ordered so more specific prefixes (e.g. `sk-ant-`) are matched before generic prefixes (`sk-`).
 */
const PATTERNS: readonly PatternSpec[] = [
  {
    providerHint: "anthropic",
    label: "Anthropic-style key",
    maskPrefix: () => "sk-ant-",
    regex: /sk-ant-(?:api\d{2}-)?[A-Za-z0-9_-]{20,}/g,
  },
  {
    providerHint: "openai",
    label: "OpenAI-style key",
    maskPrefix: () => "sk-",
    regex: /sk-(?:proj-|svcacct-|admin-|test-|live-)?[A-Za-z0-9_-]{20,}/g,
  },
  {
    providerHint: "github",
    label: "GitHub token",
    maskPrefix: (raw) => (raw.startsWith("github_pat_") ? "github_pat_" : raw.slice(0, 4)),
    regex: /(?:github_pat_[A-Za-z0-9_]{22,}|(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,})/g,
  },
  {
    providerHint: "google",
    label: "Google API key",
    maskPrefix: () => "AIza",
    regex: /AIza[0-9A-Za-z_-]{35}/g,
  },
  {
    providerHint: "aws",
    label: "AWS access key",
    maskPrefix: (raw) => raw.slice(0, 4),
    regex: /(?:AKIA|ASIA)[0-9A-Z]{16}/g,
  },
  {
    providerHint: "xai",
    label: "xAI-style key",
    maskPrefix: () => "xai-",
    regex: /xai-[A-Za-z0-9_-]{20,}/g,
  },
  {
    providerHint: "groq",
    label: "Groq API key",
    maskPrefix: () => "gsk_",
    regex: /gsk_[A-Za-z0-9]{20,}/g,
  },
  {
    providerHint: "huggingface",
    label: "Hugging Face token",
    maskPrefix: () => "hf_",
    regex: /hf_[A-Za-z0-9]{20,}/g,
  },
  {
    providerHint: "cursor",
    label: "Cursor-style key",
    maskPrefix: () => "key_",
    regex: /key_[A-Za-z0-9]{20,}/g,
  },
];

const IDENT_BEFORE = /[A-Za-z0-9_]/;
const IDENT_AFTER = /[A-Za-z0-9_-]/;

/** Masks a key candidate to `prefix + •••• + last4`, never exposing the secret body. */
export function maskApiKey(raw: string, prefixHint = ""): string {
  const trimmed = raw.trim();
  if (trimmed.length <= 8) return "••••";
  const suffix = trimmed.slice(-4);
  const prefix = prefixHint && trimmed.startsWith(prefixHint) ? prefixHint : trimmed.slice(0, Math.min(4, trimmed.length - 4));
  return `${prefix}••••${suffix}`;
}

function lineAt(text: string, offset: number): number {
  let line = 1;
  for (let i = 0; i < offset; i += 1) {
    if (text.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

/** Detects provider-shaped API key candidates in pasted text without mutating the input. */
export function detectApiKeys(text: string): DetectedApiKey[] {
  if (!text || text.length < 20) return [];

  const found: DetectedApiKey[] = [];
  const occupied: Array<{ start: number; end: number }> = [];

  for (const spec of PATTERNS) {
    spec.regex.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = spec.regex.exec(text)) !== null) {
      const raw = match[0];
      const start = match.index;
      const end = start + raw.length;

      // Require clean token boundaries so substrings inside longer identifiers are ignored.
      const prevChar = start > 0 ? text[start - 1]! : "";
      const nextChar = end < text.length ? text[end]! : "";
      if ((prevChar && IDENT_BEFORE.test(prevChar)) || (nextChar && IDENT_AFTER.test(nextChar))) {
        continue;
      }

      if (occupied.some((span) => start < span.end && end > span.start)) {
        continue;
      }

      occupied.push({ start, end });
      found.push({
        id: `key-${start}-${end}`,
        providerHint: spec.providerHint,
        label: spec.label,
        masked: maskApiKey(raw, spec.maskPrefix(raw)),
        line: lineAt(text, start),
        start,
        end,
        raw,
      });
    }
  }

  found.sort((a, b) => a.start - b.start);
  return found;
}

/**
 * Rebuilds the pasted text after all candidates are resolved:
 * - `"removed"` and `"stored"` spans are stripped.
 * - `"kept"` spans remain verbatim.
 * - Surrounding unrelated prose is preserved; if stripping a standalone key leaves an empty
 *   line, that single empty line is collapsed cleanly.
 */
export function buildResolvedPasteText(
  rawText: string,
  candidates: readonly { start: number; end: number; resolution: CandidateResolution }[],
): string {
  const toStrip = candidates
    .filter((item) => item.resolution === "removed" || item.resolution === "stored")
    .sort((a, b) => b.start - a.start);

  let result = rawText;
  for (const span of toStrip) {
    let start = span.start;
    let end = span.end;

    // Check if the stripped key was the only non-whitespace token on its line.
    const lineStart = result.lastIndexOf("\n", start - 1) + 1;
    const nextNewline = result.indexOf("\n", end);
    const lineEnd = nextNewline === -1 ? result.length : nextNewline;
    const beforeOnLine = result.slice(lineStart, start);
    const afterOnLine = result.slice(end, lineEnd);

    if (beforeOnLine.trim() === "" && afterOnLine.trim() === "") {
      if (nextNewline !== -1) {
        start = lineStart;
        end = nextNewline + 1;
      } else if (lineStart > 0) {
        start = lineStart - 1;
        end = lineEnd;
      } else {
        start = lineStart;
        end = lineEnd;
      }
    } else if (beforeOnLine.endsWith(" ") && afterOnLine.startsWith(" ")) {
      // Collapse double space when removing an inline key between two words.
      end += 1;
    }

    result = result.slice(0, start) + result.slice(end);
  }

  return result;
}

/** Defensively removes any occurrence of a raw secret from an error message before display. */
export function scrubSecretFromText(message: string, rawKey: string): string {
  if (!rawKey) return message;
  return message.split(rawKey).join("[removed]");
}
