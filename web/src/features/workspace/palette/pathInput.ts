/** What the add-project path field shows and means, on either platform's paths. */

const SEP = /[\\/]/;
const DRIVE_ROOT = /^[A-Za-z]:[\\/]$/;

const lastSep = (value: string) => Math.max(value.lastIndexOf("/"), value.lastIndexOf("\\"));

/** A path that means the same thing wherever it starts: POSIX, drive, UNC or home. */
const startsFresh = (path: string) =>
  path === "~" || /^[\\/]/.test(path) || /^[A-Za-z]:[\\/]/.test(path) || /^~[\\/]/.test(path);

/**
 * The field starts on `~/`, so typing `/` or pasting a whole path lands after it.
 * Such a path replaces that prefix instead of nesting under home.
 */
export function replaceHomePrefix(value: string): string {
  const rest = value.replace(/^\s+/, "");
  if (!/^~[\\/]/.test(rest)) return rest;
  const after = rest.slice(2);
  return startsFresh(after) ? after : rest;
}

export function splitPath(value: string): { dir: string; leaf: string } {
  if (value === "~") return { dir: "~/", leaf: "" };
  const at = lastSep(value);
  return { dir: value.slice(0, at + 1), leaf: value.slice(at + 1) };
}

const separatorOf = (path: string) => (path.includes("\\") && !path.includes("/") ? "\\" : "/");

export const withSlash = (path: string) => (SEP.test(path.slice(-1)) ? path : `${path}${separatorOf(path)}`);

/** The `~` root in the home folder's own style: `~\Documents` on Windows, `~/Documents` elsewhere. */
export const homePrefix = (home: string) => `~${separatorOf(home)}`;

export const shortenHome = (path: string, home: string) => {
  const prefix = withSlash(home);
  if (path === home || path === prefix) return homePrefix(home);
  return path.startsWith(prefix) ? `${homePrefix(home)}${path.slice(prefix.length)}` : path;
};

/** The name a path ends in, for the row that goes to the folder above: a root keeps its own text. */
export function pathName(path: string): string {
  const trimmed = dropTrailingSlash(path);
  const at = lastSep(trimmed);
  const name = at < 0 ? trimmed : trimmed.slice(at + 1);
  return name === "" ? trimmed : name;
}

export const expandHome = (path: string, home: string) =>
  path === "~" || /^~[\\/]/.test(path) ? `${withSlash(home)}${path.slice(2)}` : path;

/** The folder a typed path names. A root keeps its slash: `C:` alone is not `C:\`. */
export function dropTrailingSlash(path: string): string {
  return path.length > 1 && !DRIVE_ROOT.test(path) ? path.replace(/[\\/]+$/, "") : path;
}

export type BreadcrumbSegment = { label: string; path: string };

const UNC_ROOT = /^(\\\\[^\\/]+[\\/][^\\/]+)(?:[\\/](.*))?$/;
const UNC_ONLY = /^\\\\[^\\/]+[\\/][^\\/]+$/;
const DRIVE_PATH = /^([A-Za-z]:)(?:[\\/](.*))?$/;

export function samePath(a: string, b: string): boolean {
  return dropTrailingSlash(a) === dropTrailingSlash(b);
}

/** Splits a directory path into clickable ancestor-to-current breadcrumb segments. */
export function buildBreadcrumbs(dir: string, home: string | null): BreadcrumbSegment[] {
  const resolved = home ? expandHome(dir, home) : dir;
  const norm = dropTrailingSlash(resolved);
  if (!norm) return [];

  if (home !== null) {
    const homeNorm = dropTrailingSlash(home);
    const homePrefixSlash = withSlash(homeNorm);
    if (norm === homeNorm || norm.startsWith(homePrefixSlash)) {
      const sep = separatorOf(homeNorm);
      const rest = norm === homeNorm ? "" : norm.slice(homePrefixSlash.length);
      const segments: BreadcrumbSegment[] = [{ label: "~", path: homeNorm }];
      let acc = homeNorm;
      for (const part of rest.split(SEP).filter(Boolean)) {
        acc = acc === "/" ? `/${part}` : `${acc}${sep}${part}`;
        segments.push({ label: part, path: acc });
      }
      return segments;
    }
  } else if (norm === "~" || /^~[\\/]/.test(norm)) {
    const sep = separatorOf(norm);
    const rest = norm === "~" ? "" : norm.slice(2);
    const segments: BreadcrumbSegment[] = [{ label: "~", path: "~" }];
    let acc = "~";
    for (const part of rest.split(SEP).filter(Boolean)) {
      acc = `${acc}${sep}${part}`;
      segments.push({ label: part, path: acc });
    }
    return segments;
  }

  const unc = UNC_ROOT.exec(norm);
  if (unc) {
    const root = unc[1]!;
    const rest = unc[2] ?? "";
    const segments: BreadcrumbSegment[] = [{ label: root, path: root }];
    let acc = root;
    for (const part of rest.split(SEP).filter(Boolean)) {
      acc = `${acc}\\${part}`;
      segments.push({ label: part, path: acc });
    }
    return segments;
  }

  const drive = DRIVE_PATH.exec(norm);
  if (drive) {
    const sep = norm.includes("/") && !norm.includes("\\") ? "/" : "\\";
    const root = `${drive[1]!}${sep}`;
    const rest = drive[2] ?? "";
    const segments: BreadcrumbSegment[] = [{ label: root, path: root }];
    let acc = root;
    for (const part of rest.split(SEP).filter(Boolean)) {
      acc = acc.endsWith(sep) ? `${acc}${part}` : `${acc}${sep}${part}`;
      segments.push({ label: part, path: acc });
    }
    return segments;
  }

  if (norm.startsWith("/")) {
    const segments: BreadcrumbSegment[] = [{ label: "/", path: "/" }];
    let acc = "";
    for (const part of norm.slice(1).split("/").filter(Boolean)) {
      acc += `/${part}`;
      segments.push({ label: part, path: acc });
    }
    return segments;
  }

  return [{ label: norm, path: norm }];
}

function parentDir(path: string, home: string | null): string | null {
  const resolved = home ? expandHome(path, home) : path;
  const norm = dropTrailingSlash(resolved);
  if (!norm || norm === "/" || norm === "~" || DRIVE_ROOT.test(norm) || /^[A-Za-z]:$/.test(norm) || UNC_ONLY.test(norm)) {
    return null;
  }
  const at = lastSep(norm);
  if (at < 0) return null;
  const above = norm.slice(0, at);
  if (above === "") return norm.slice(0, 1);
  if (/^[A-Za-z]:$/.test(above)) return `${above}${norm[at]}`;
  return above;
}

/** Full parent path formatted with `~` when under home, or null at a filesystem root. */
export function fullParentPath(path: string, home: string | null): string | null {
  const parent = parentDir(path, home);
  if (parent === null) return null;
  return home ? dropTrailingSlash(shortenHome(parent, home)) : parent;
}

/** Compact parent path for display (`null` at root, `"~"` under home, `"…/a/b"` when > 3 segments). */
export function shortParentPath(path: string, home: string | null): string | null {
  const parent = parentDir(path, home);
  if (parent === null) return null;
  const crumbs = buildBreadcrumbs(parent, home);
  if (crumbs.length === 0) return null;
  if (crumbs.length === 1) return crumbs[0]!.label;
  const sep = separatorOf(parent);
  if (crumbs.length <= 3) {
    const [first, ...rest] = crumbs;
    const head = first!.label;
    return head.endsWith("/") || head.endsWith("\\") ? `${head}${rest.map((c) => c.label).join(sep)}` : [head, ...rest.map((c) => c.label)].join(sep);
  }
  return `…${sep}${crumbs.slice(-2).map((c) => c.label).join(sep)}`;
}
