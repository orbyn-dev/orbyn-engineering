/**
 * Pure, deterministic client-side secret scanner and placeholder redactor
 * for composer drafts (#4580).
 *
 * Security invariants:
 * - Returned findings never carry raw secret values — only kind, span offsets,
 *   a non-reversible fingerprint id, a short masked preview, and a safe placeholder.
 * - Avoids generic high-entropy hex/base64 heuristics so git SHAs, UUIDs, and
 *   hashes do not cause false positives.
 */

import { maskSecretToken, scanTokenPatterns, type TokenScanSpec } from "./secretScanCore";

export type SecretKind =
  | "anthropic_key"
  | "openai_key"
  | "github_token"
  | "aws_access_key"
  | "slack_token"
  | "google_api_key"
  | "private_key"
  | "bearer_jwt"
  | "jwt_token";

export interface DetectedSecret {
  /** Deterministic non-reversible fingerprint (never contains the raw secret). */
  id: string;
  kind: SecretKind;
  /** Human-readable secret category (e.g. "Anthropic API key"). */
  label: string;
  /** Redacted preview (e.g. "sk-ant-…4f2a"). Never contains the full secret. */
  preview: string;
  /** Inclusive start offset of the secret span in the scanned text. */
  start: number;
  /** Exclusive end offset of the secret span in the scanned text. */
  end: number;
  /** Safe reference placeholder used when vaulting (e.g. "{{secret:anthropic_key_1}}"). */
  placeholder: string;
}

interface SecretPattern extends TokenScanSpec {
  kind: SecretKind;
  label: string;
  formatPreview: (raw: string) => string;
}

const JWT_BOUNDARY = /[A-Za-z0-9_.-]/;

/** Masks a token as `<prefix>…<last4>`, never exposing the secret body. */
export function formatSecretPreview(raw: string, prefixHint = ""): string {
  return maskSecretToken(raw, prefixHint, "…");
}

/** Non-cryptographic FNV-1a 32-bit hash for stable dismissal fingerprints without retaining raw secrets. */
function fingerprintSecret(kind: SecretKind, raw: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < raw.length; i += 1) {
    hash ^= raw.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return `${kind}:${(hash >>> 0).toString(16).padStart(8, "0")}:${raw.length}`;
}

/**
 * Ordered so more specific prefixes (e.g. `sk-ant-`) match before generic prefixes (`sk-`).
 */
const PATTERNS: readonly SecretPattern[] = [
  {
    kind: "private_key",
    label: "Private key PEM",
    // Matches full PEM blocks, encrypted PEM armor headers + base64 body, or truncated PEM bodies
    // without crossing blank lines or swallowing prose between two separate PEM blocks.
    regex:
      /-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----(?:(?:\r?\n[A-Za-z0-9-]+:[ \t]*[^\r\n]+)+(?:\r?\n)?)?(?:\r?\n[ \t]*(?:[A-Za-z0-9+/]{16,}={0,2}|[A-Za-z0-9+/]{2,}={1,2})[ \t]*(?=\r?\n|$))*(?:\r?\n-----END (?:[A-Z0-9 ]+ )?PRIVATE KEY-----)?/g,
    checkBoundaries: false,
    formatPreview: () => "-----BEGIN …KEY-----",
  },
  {
    kind: "anthropic_key",
    label: "Anthropic API key",
    regex: /sk-ant-(?:api\d{2}-)?[A-Za-z0-9_-]{20,}/g,
    checkBoundaries: true,
    formatPreview: (raw) => formatSecretPreview(raw, "sk-ant-"),
  },
  {
    kind: "openai_key",
    label: "OpenAI API key",
    regex: /sk-(?:proj-|svcacct-|admin-|test-|live-)?[A-Za-z0-9_-]{20,}/g,
    checkBoundaries: true,
    formatPreview: (raw) => {
      const prefix = raw.startsWith("sk-proj-") ? "sk-proj-" : "sk-";
      return formatSecretPreview(raw, prefix);
    },
  },
  {
    kind: "github_token",
    label: "GitHub token",
    regex: /(?:github_pat_[A-Za-z0-9_]{22,}|(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,})/g,
    checkBoundaries: true,
    formatPreview: (raw) =>
      formatSecretPreview(raw, raw.startsWith("github_pat_") ? "github_pat_" : raw.slice(0, 4)),
  },
  {
    kind: "aws_access_key",
    label: "AWS access key",
    regex: /(?:AKIA|ASIA)[0-9A-Z]{16}/g,
    checkBoundaries: true,
    formatPreview: (raw) => formatSecretPreview(raw, raw.slice(0, 4)),
  },
  {
    kind: "slack_token",
    label: "Slack token",
    regex: /xox[baprs]-[0-9A-Za-z-]{10,}/g,
    checkBoundaries: true,
    formatPreview: (raw) => formatSecretPreview(raw, raw.slice(0, 5)),
  },
  {
    kind: "google_api_key",
    label: "Google API key",
    regex: /AIza[0-9A-Za-z_-]{35}/g,
    checkBoundaries: true,
    formatPreview: (raw) => formatSecretPreview(raw, "AIza"),
  },
  {
    kind: "bearer_jwt",
    label: "Bearer JWT",
    regex: /([Bb][Ee][Aa][Rr][Ee][Rr]\s+)(eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,})/g,
    checkBoundaries: true,
    afterBoundary: JWT_BOUNDARY,
    extractSpan: (match) => {
      const prefixLen = match[1]!.length;
      const token = match[2]!;
      const start = match.index + prefixLen;
      return { start, end: start + token.length, raw: token };
    },
    formatPreview: (raw) => `Bearer ${formatSecretPreview(raw, "eyJ")}`,
  },
  {
    kind: "jwt_token",
    label: "JWT token",
    regex: /eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g,
    checkBoundaries: true,
    beforeBoundary: JWT_BOUNDARY,
    afterBoundary: JWT_BOUNDARY,
    formatPreview: (raw) => formatSecretPreview(raw, "eyJ"),
  },
];

function maxExistingPlaceholderIndex(text: string, kind: SecretKind): number {
  const regex = new RegExp(`\\{\\{secret:${kind}_(\\d+)\\}\\}`, "g");
  let max = 0;
  let match: RegExpExecArray | null;
  while ((match = regex.exec(text)) !== null) {
    const value = Number.parseInt(match[1]!, 10);
    if (Number.isSafeInteger(value) && value > max) max = value;
  }
  return max;
}

/**
 * Deterministically scans composer draft text for common credentials and tokens.
 * Returns findings ordered by start offset, with safe redacted previews and placeholders.
 */
export function scanComposerSecrets(text: string): DetectedSecret[] {
  const rawHits = scanTokenPatterns(text, PATTERNS, 15).map(({ spec, start, end, raw }) => ({
    id: fingerprintSecret(spec.kind, raw),
    kind: spec.kind,
    label: spec.label,
    preview: spec.formatPreview(raw),
    start,
    end,
  }));

  const counters = new Map<SecretKind, number>();
  return rawHits.map((hit) => {
    const current = counters.get(hit.kind) ?? maxExistingPlaceholderIndex(text, hit.kind);
    const next = current + 1;
    counters.set(hit.kind, next);
    return {
      ...hit,
      placeholder: `{{secret:${hit.kind}_${next}}}`,
    };
  });
}

/**
 * Replaces every detected secret span in `text` with its safe reference placeholder
 * (e.g. `{{secret:anthropic_key_1}}`) so raw credentials never enter thread history.
 */
export function vaultComposerSecrets(
  text: string,
  findings: readonly Pick<DetectedSecret, "start" | "end" | "placeholder">[] = scanComposerSecrets(text),
): string {
  if (findings.length === 0) return text;
  const sorted = [...findings].sort((a, b) => b.start - a.start);
  let result = text;
  for (const finding of sorted) {
    if (finding.start < 0 || finding.end > result.length || finding.start >= finding.end) continue;
    result = `${result.slice(0, finding.start)}${finding.placeholder}${result.slice(finding.end)}`;
  }
  return result;
}
