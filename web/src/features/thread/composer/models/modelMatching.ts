export { matchSelectedModelId } from "../../../../product/state/modelStore";

/** Formats raw capability identifiers (e.g. `config:reasoning_effort` or `reasoning_effort`) into readable labels. */
export function formatCapabilityLabel(raw: string): string {
  const stripped = raw.includes(":") ? raw.slice(raw.indexOf(":") + 1) : raw;
  if (!stripped) return raw;
  if (!/[_-]/.test(stripped)) return stripped;
  const words = stripped.split(/[_-]+/).filter(Boolean);
  if (words.length === 0) return raw;
  const joined = words.join(" ").toLowerCase();
  return joined.charAt(0).toUpperCase() + joined.slice(1);
}
