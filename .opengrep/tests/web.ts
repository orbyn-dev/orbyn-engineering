import { createServer } from "node:http";
function f(el: HTMLElement, html: string, code: string) {
  // ruleid: orbyn-ts-eval
  eval(code);
  // ok: orbyn-ts-eval
  JSON.parse(code);
  // ruleid: orbyn-ts-inner-html
  el.innerHTML = html;
  // ok: orbyn-ts-inner-html
  el.innerHTML = "";
  // ruleid: orbyn-ts-storage-secret
  localStorage.setItem("authToken", html);
  // ok: orbyn-ts-storage-secret
  localStorage.setItem("theme", html);
}

createServer((request, response) => {
  // ruleid: orbyn-js-reflected-html-from-url
  response.end(`<p>${request.url}</p>`);
  const parsed = new URL(request.url ?? "/", "http://127.0.0.1");
  const q = parsed.searchParams.get("q") ?? "";
  // ruleid: orbyn-js-reflected-html-from-url
  response.end(`<p>${q}</p>`);
  const direct = new URL(request.url ?? "/", "http://127.0.0.1").searchParams.get("name") ?? "";
  // ruleid: orbyn-js-reflected-html-from-url
  response.write(`<p>${direct}</p>`);
});
createServer((req, res) => {
  // ok: orbyn-js-reflected-html-from-url
  res.end(`<p>${encodeURIComponent(req.url)}</p>`);
  const parsed = new URL(req.url ?? "/", "http://127.0.0.1");
  // ok: orbyn-js-reflected-html-from-url
  res.end(`<p>${escapeHtml(parsed.searchParams.get("q") ?? "")}</p>`);
  // ok: orbyn-js-reflected-html-from-url
  res.end(`<p>${new URL("https://example.com/?q=safe").searchParams.get("q")}</p>`);
  // ok: orbyn-js-reflected-html-from-url
  res.end("<p>static</p>");
});
export function escape(selector: string) {
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const a = selector.replace(/[.[\]]/g, "\\$&");
  // ok: orbyn-js-regex-escape-skips-backslash
  const b = selector.replace(/[.[\\\]]/g, "\\$&");
  // ok: orbyn-js-regex-escape-skips-backslash
  const c = selector.replace(/[.[\]]/g, "_");
  // ok: orbyn-js-regex-escape-skips-backslash
  const d = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const e = selector.replace(/[.[\]]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const f = selector.replace(/[.[\\\]]/g, '\\$&');
  // A negated class matches a backslash, so prefixing one escapes it: no finding here.
  // ok: orbyn-js-regex-escape-skips-backslash
  const g = selector.replace(/[^a-zA-Z0-9_]/g, "\\$&");
  // ok: orbyn-js-regex-escape-skips-backslash
  const h = selector.replace(/[^a-zA-Z0-9_]/g, '\\$&');
  // The \W and \D shorthands match a backslash too, so they escape it as well.
  // ok: orbyn-js-regex-escape-skips-backslash
  const i = selector.replace(/[\W]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const j = selector.replace(/[\D]/g, "\\$&");
  // \w does not match a backslash, so this class still loses one: a finding.
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const k = selector.replace(/[\w.]/g, "\\$&");
  // A code-point escape for a backslash escapes it the same way, alone or beside an escaped "]".
  // ok: orbyn-js-regex-escape-skips-backslash
  const l = selector.replace(/[\x5c]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const m = selector.replace(/[\u005c]/g, "\\$&");
  // ok: orbyn-js-regex-escape-skips-backslash
  const n = selector.replace(/[\134]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const o = selector.replace(/[.*+?^${}()|[\]\x5c]/g, '\\$&');
  // A range whose endpoints bracket a backslash matches one, so prefixing a backslash escapes it.
  // ok: orbyn-js-regex-escape-skips-backslash
  const p = selector.replace(/[[-^]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const q = selector.replace(/[A-z]/g, "\\$&");
  // A range this rule cannot classify is skipped rather than guessed.
  // ok: orbyn-js-regex-escape-skips-backslash
  const r = selector.replace(/[\x5b-\x5e]/g, '\\$&');
  // An ordinary range does not reach a backslash, so this class still loses one: a finding.
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const s = selector.replace(/[a-z.]/g, '\\$&');
  // A hyphen after a backslash is escaped, so it is a literal and not a range separator.
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const t = selector.replace(/[a\-z]/g, '\\$&');
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const u = selector.replace(/[.[\-\]]/g, '\\$&');
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const v = selector.replace(/[\-\x41]/g, '\\$&');
  // A leading hyphen is a literal too, so it separates no range.
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const w = selector.replace(/[-\]]/g, '\\$&');
  // A genuine range crossing the backslash to an escaped "]" still matches one.
  // ok: orbyn-js-regex-escape-skips-backslash
  const x = selector.replace(/[A-\]]/g, '\\$&');
  // A hyphen after a completed range is a literal: these classes match no backslash, so each is a finding.
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const y1 = selector.replace(/[A-Z-a.]/g, '\\$&');
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const y2 = selector.replace(/[A-Z-a-z]/g, '\\$&');
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const y3 = selector.replace(/[A-Z-a-c]/g, "\\$&");
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const y4 = selector.replace(/[A-Z---a]/g, '\\$&');
  // ruleid: orbyn-js-regex-escape-skips-backslash
  const y5 = selector.replace(/[\w-a.]/g, '\\$&');
  // These match a backslash through a range, so prefixing one escapes it: no finding.
  // ok: orbyn-js-regex-escape-skips-backslash
  const z1 = selector.replace(/[-A-z]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const z2 = selector.replace(/[A-Z-.-^]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const z3 = selector.replace(/[A-Z--a]/g, '\\$&');
  // ok: orbyn-js-regex-escape-skips-backslash
  const z4 = selector.replace(/[\S]/g, '\\$&');
  return [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r, s, t, u, v, w, x, y1, y2, y3, y4, y5, z1, z2, z3, z4];
}

export function names(name: string, text: string) {
  // ruleid: orbyn-js-replace-string-literal-first-only
  const a = name.replace("@", "%40");
  // ok: orbyn-js-replace-string-literal-first-only
  const b = name.replace(/@/g, "%40");
  // ruleid: orbyn-js-strip-html-comment-incomplete
  const c = text.replace(/<!--[\s\S]*?-->/g, "");
  // ok: orbyn-js-strip-html-comment-incomplete
  const d = text.replace(/\s+/g, " ");
  // ruleid: orbyn-js-incomplete-multi-char-sanitization
  const e = text.replace(/<script[\s\S]*?<\/script>/gi, "");
  // ruleid: orbyn-js-incomplete-multi-char-sanitization
  const f = text.replace(/\.\.\//g, "");
  // ruleid: orbyn-js-incomplete-multi-char-sanitization
  const g = text.replace(/-->/g, "");
  // ruleid: orbyn-js-incomplete-multi-char-sanitization
  const h = text.replaceAll("../", "");
  // ok: orbyn-js-incomplete-multi-char-sanitization
  const i = text.replace(/\.\.\//g, "_");
  // ok: orbyn-js-incomplete-multi-char-sanitization
  const j = text.replace(/</g, "&lt;");
  return [a, b, c, d, e, f, g, h, i, j];
}
