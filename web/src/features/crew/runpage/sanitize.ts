const KNOWN_KEY = /(?:\b(?:sk|pk|rk)-[A-Za-z0-9_-]{16,}|\bgh[pousr]_[A-Za-z0-9]{20,}|\bgithub_pat_\w{20,}|\bxox[abprs]-[\w-]{10,}|\bAKIA[0-9A-Z]{16}\b|\bAIza[\w-]{30,}|\beyJ[\w-]{10,}\.[\w-]{10,}\.[\w-]{5,})/;
const KEY_PAIR = /\b([\w.-]*(?:token|secret|passw(?:or)?d|pwd|credential|authorization)[\w.-]*|(?:[\w.-]*[_.-]|api|private|public|access|secret|signing)?key|([\w.-]+key))["']?\s*[=:]\s*(?:(?:Basic|Bearer)\s+)?(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\S+)/gi;
const MACHINE_PATH = /^(?:~|file:|[A-Za-z]:[\\/]|\\\\)|\/(?:Users|home|private|var|tmp|root|opt|mnt)\/|^\/[^/\s]+\/\S*/;

const HIDDEN = "[hidden]";
const PATH_HIDDEN = "[path hidden]";

/** Control, zero-width, line-separator and bidi-override characters: each becomes a space. */
const isInvisible = (code: number): boolean =>
  code <= 0x1f || (code >= 0x7f && code <= 0x9f) || (code >= 0x200b && code <= 0x200f) || code === 0x2028 || code === 0x2029
  || (code >= 0x202a && code <= 0x202e) || (code >= 0x2066 && code <= 0x2069) || code === 0xfeff;
const plainChars = (text: string): string => Array.from(text, (char) => (isInvisible(char.codePointAt(0)!) ? " " : char)).join("");

function hideWord(word: string): string {
  if (KNOWN_KEY.test(word)) return HIDDEN;
  if (MACHINE_PATH.test(word)) return PATH_HIDDEN;
  if (word.length >= 32 && /^[A-Za-z0-9+/_=-]+$/.test(word) && /\d/.test(word) && /[A-Za-z]/.test(word) && !/^[0-9a-f]+$/i.test(word) && !word.includes("/")) return HIDDEN;
  return word;
}

/** Text as the page may show it: one line, no control characters, no key-shaped word, no path on this machine, at most `cap` long. */
export function cleanText(text: string, cap: number): string {
  const one = plainChars(text)
    .replace(KEY_PAIR, (match, name: string, suffix?: string) =>
      suffix && !/(?:Key|KEY)$/.test(suffix) ? match : `${name}=${HIDDEN}`)
    .replace(/\bBearer\s+\S+/gi, `Bearer ${HIDDEN}`)
    .replace(/(["'])(?:[A-Za-z]:[\\/]|\\\\|\/|~\/|file:).*?\1/g, PATH_HIDDEN)
    .replace(/\s+/g, " ").trim();
  const out = one.split(" ").map(hideWord).join(" ");
  return out.length > cap ? `${out.slice(0, Math.max(0, cap - 1)).trimEnd()}…` : out;
}

export const escapeHtml = (text: string): string =>
  text.replace(/[&<>"']/g, (char) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[char]!);

/** Markdown text that renders as itself: no link, mention, issue reference, HTML, emphasis or math can start in it. */
export function escapeMd(text: string): string {
  return text
    .replace(/:\/\//g, ":\u200b//")
    .replace(/www\./gi, "www\u200b.")
    .replace(/#(?=\d)/g, "#\u200b")
    .replace(/@/g, "@\u200b")
    .replace(/[\\`*_{}[\]()<>#+!|~&$"'-]/g, "\\$&");
}

/** A file name from sanitized text: lower-case words joined by "-", never a path, at most 60 characters. */
export function fileNameOf(title: string): string {
  const slug = title.normalize("NFKD").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40).replace(/-+$/g, "");
  return `${slug === "" ? "crew" : slug}-run.html`;
}

export const utc = (iso: string): string => {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? cleanText(iso, 40) : `${at.toISOString().slice(0, 16).replace("T", " ")} UTC`;
};
