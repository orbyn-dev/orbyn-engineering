/** Recognize provider quota notices without replacing unrelated failure details. */
export function usageLimitCopy(message: string): string | null {
  const detail = message.replace(/^\s*internal error:\s*/i, "").trim();
  if (/^free usage limit reached\b/i.test(detail)) return "Free usage limit reached. Switch models or connect a provider.";
  if (/^(?:rate limit(?:ed| exceeded)?|usage limit reached)\b/i.test(detail)) return detail;
  return null;
}
