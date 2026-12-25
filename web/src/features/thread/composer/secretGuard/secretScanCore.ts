/**
 * Shared token-masking and boundary-aware regex scanning primitives used by
 * composer paste key detection and inline draft secret scanning.
 */

export const SECRET_IDENT_BEFORE = /[A-Za-z0-9_]/;
export const SECRET_IDENT_AFTER = /[A-Za-z0-9_-]/;

export interface TokenScanSpec {
  regex: RegExp;
  /** Defaults to true: require clean identifier boundaries around each match. */
  checkBoundaries?: boolean;
  beforeBoundary?: RegExp;
  afterBoundary?: RegExp;
  /** Optional span adjustment (e.g. exclude a leading "Bearer " prefix). */
  extractSpan?: (match: RegExpExecArray) => { start: number; end: number; raw: string };
}

export interface TokenScanMatch<TSpec extends TokenScanSpec> {
  spec: TSpec;
  start: number;
  end: number;
  raw: string;
}

/** Masks a secret token as `<prefix><mask><last4>`, never exposing the middle body. */
export function maskSecretToken(raw: string, prefixHint = "", mask = "…"): string {
  const trimmed = raw.trim();
  if (trimmed.length <= 8) return mask;
  const suffix = trimmed.slice(-4);
  const prefix =
    prefixHint && trimmed.startsWith(prefixHint)
      ? prefixHint
      : trimmed.slice(0, Math.min(4, trimmed.length - 4));
  return `${prefix}${mask}${suffix}`;
}

/**
 * Runs ordered pattern specs across `text` with boundary checks and non-overlapping span
 * tracking, returning matches sorted by start offset.
 */
export function scanTokenPatterns<TSpec extends TokenScanSpec>(
  text: string,
  specs: readonly TSpec[],
  minLength: number,
): TokenScanMatch<TSpec>[] {
  if (!text || text.length < minLength) return [];

  const matches: TokenScanMatch<TSpec>[] = [];
  const occupied: Array<{ start: number; end: number }> = [];

  for (const spec of specs) {
    spec.regex.lastIndex = 0;
    let match: RegExpExecArray | null;
    while ((match = spec.regex.exec(text)) !== null) {
      const span = spec.extractSpan
        ? spec.extractSpan(match)
        : { start: match.index, end: match.index + match[0].length, raw: match[0] };

      if (spec.checkBoundaries !== false) {
        const boundaryStart = match.index;
        const prevChar = boundaryStart > 0 ? text[boundaryStart - 1]! : "";
        const nextChar = span.end < text.length ? text[span.end]! : "";
        const beforePattern = spec.beforeBoundary ?? SECRET_IDENT_BEFORE;
        const afterPattern = spec.afterBoundary ?? SECRET_IDENT_AFTER;
        if ((prevChar && beforePattern.test(prevChar)) || (nextChar && afterPattern.test(nextChar))) {
          continue;
        }
      }

      if (occupied.some((taken) => span.start < taken.end && span.end > taken.start)) {
        continue;
      }

      occupied.push({ start: span.start, end: span.end });
      matches.push({ spec, start: span.start, end: span.end, raw: span.raw });
    }
  }

  matches.sort((a, b) => a.start - b.start);
  return matches;
}
