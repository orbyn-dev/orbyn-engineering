// @vitest-environment node
import { describe, expect, it } from "vitest";
import { buildBreadcrumbs, dropTrailingSlash, expandHome, pathName, replaceHomePrefix, samePath, shortParentPath, shortenHome, splitPath, withSlash } from "./pathInput";

describe("replaceHomePrefix", () => {
  it.each([
    ["~//Users/me/code", "/Users/me/code"],
    ["~//", "/"],
    ["~/~", "~"],
    ["~/~/code", "~/code"],
    ["~/C:\\Users\\me", "C:\\Users\\me"],
    ["~/c:/Users", "c:/Users"],
    ["~/\\\\server\\share", "\\\\server\\share"],
    ["  ~//Users", "/Users"],
    ["  /Users/me", "/Users/me"],
  ])("lets %s replace the prefix", (typed, expected) => {
    expect(replaceHomePrefix(typed)).toBe(expected);
  });

  it.each(["~/", "~/code", "~/code/C:\\x", "/Users/me", "C:\\Users", "~", ""])("keeps %s as typed", (typed) => {
    expect(replaceHomePrefix(typed)).toBe(typed);
  });
});

describe("splitPath", () => {
  it("treats a bare ~ as home", () => expect(splitPath("~")).toEqual({ dir: "~/", leaf: "" }));
  it("splits Windows paths", () => expect(splitPath("C:\\Users\\me")).toEqual({ dir: "C:\\Users\\", leaf: "me" }));
});

describe("home", () => {
  it("expands a bare ~ and both separators", () => {
    expect(expandHome("~", "/Users/me")).toBe("/Users/me/");
    expect(expandHome("~/code", "/Users/me")).toBe("/Users/me/code");
    expect(expandHome("~\\code", "C:\\Users\\me")).toBe("C:\\Users\\me\\code");
  });
  it("shortens under home on Windows too", () => {
    expect(shortenHome("C:\\Users\\me\\code", "C:\\Users\\me")).toBe("~\\code");
    expect(shortenHome("D:\\code", "C:\\Users\\me")).toBe("D:\\code");
  });
  it("keeps the home folder's own separator", () => {
    expect(shortenHome("/Users/me/code", "/Users/me")).toBe("~/code");
    expect(shortenHome("/Users/me", "/Users/me")).toBe("~/");
    expect(shortenHome("C:\\Users\\me", "C:\\Users\\me")).toBe("~\\");
  });
  it("adds the path's own separator", () => {
    expect(withSlash("C:\\code")).toBe("C:\\code\\");
    expect(withSlash("/code")).toBe("/code/");
  });
  it("names the folder above without inventing a parent at a root", () => {
    expect(pathName("C:\\Users\\me")).toBe("me");
    expect(pathName("C:\\Users\\me\\")).toBe("me");
    expect(pathName("/Users/me")).toBe("me");
    expect(pathName("C:\\")).toBe("C:\\");
    expect(pathName("/")).toBe("/");
  });
});

describe("dropTrailingSlash", () => {
  it.each([
    ["/Users/me/", "/Users/me"],
    ["C:\\code\\", "C:\\code"],
    ["/", "/"],
    ["C:\\", "C:\\"],
    ["C:/", "C:/"],
  ])("turns %s into %s", (path, expected) => expect(dropTrailingSlash(path)).toBe(expected));
});

describe("buildBreadcrumbs", () => {
  it("builds a single ~ segment for POSIX home", () => {
    expect(buildBreadcrumbs("/Users/me", "/Users/me")).toEqual([{ label: "~", path: "/Users/me" }]);
    expect(buildBreadcrumbs("~", "/Users/me")).toEqual([{ label: "~", path: "/Users/me" }]);
  });

  it("builds nested POSIX segments under home", () => {
    expect(buildBreadcrumbs("~/Documents/Github/orbyn-engineering/repo/orbyn-compute", "/Users/me")).toEqual([
      { label: "~", path: "/Users/me" },
      { label: "Documents", path: "/Users/me/Documents" },
      { label: "Github", path: "/Users/me/Documents/Github" },
      { label: "orbyn-engineering", path: "/Users/me/Documents/Github/orbyn-engineering" },
      { label: "repo", path: "/Users/me/Documents/Github/orbyn-engineering/repo" },
      { label: "orbyn-compute", path: "/Users/me/Documents/Github/orbyn-engineering/repo/orbyn-compute" },
    ]);
  });

  it("builds POSIX segments outside home", () => {
    expect(buildBreadcrumbs("/opt/repos/app", "/Users/me")).toEqual([
      { label: "/", path: "/" },
      { label: "opt", path: "/opt" },
      { label: "repos", path: "/opt/repos" },
      { label: "app", path: "/opt/repos/app" },
    ]);
    expect(buildBreadcrumbs("/", "/Users/me")).toEqual([{ label: "/", path: "/" }]);
  });

  it("builds Windows segments under home", () => {
    expect(buildBreadcrumbs("C:\\Users\\me\\Documents", "C:\\Users\\me")).toEqual([
      { label: "~", path: "C:\\Users\\me" },
      { label: "Documents", path: "C:\\Users\\me\\Documents" },
    ]);
  });

  it("builds Windows segments outside home", () => {
    expect(buildBreadcrumbs("D:\\work\\app", "C:\\Users\\me")).toEqual([
      { label: "D:\\", path: "D:\\" },
      { label: "work", path: "D:\\work" },
      { label: "app", path: "D:\\work\\app" },
    ]);
  });

  it("builds UNC share segments", () => {
    expect(buildBreadcrumbs("\\\\server\\share\\sub", "C:\\Users\\me")).toEqual([
      { label: "\\\\server\\share", path: "\\\\server\\share" },
      { label: "sub", path: "\\\\server\\share\\sub" },
    ]);
    expect(buildBreadcrumbs("\\\\server\\share", null)).toEqual([
      { label: "\\\\server\\share", path: "\\\\server\\share" },
    ]);
  });
});

describe("shortParentPath & samePath", () => {
  it("returns null at roots and formats shallow or deep parents", () => {
    expect(shortParentPath("/", "/Users/me")).toBeNull();
    expect(shortParentPath("C:\\", "C:\\Users\\me")).toBeNull();
    expect(shortParentPath("\\\\server\\share", null)).toBeNull();
    expect(shortParentPath("~/Documents", "/Users/me")).toBe("~");
    expect(shortParentPath("/Users/me/Documents/Github", "/Users/me")).toBe("~/Documents");
    expect(shortParentPath("/Users/me/Documents/Github/orbyn-engineering/repo/orbyn-compute", "/Users/me")).toBe("…/orbyn-engineering/repo");
    expect(shortParentPath("/opt/repos/app", "/Users/me")).toBe("/opt/repos");
    expect(shortParentPath("D:\\work\\app", "C:\\Users\\me")).toBe("D:\\work");
  });

  it("compares paths while ignoring trailing slashes", () => {
    expect(samePath("/Users/me/", "/Users/me")).toBe(true);
    expect(samePath("D:\\work\\", "D:\\work")).toBe(true);
    expect(samePath("/", "/")).toBe(true);
    expect(samePath("C:\\", "C:\\")).toBe(true);
    expect(samePath("/Users/me/a", "/Users/me/b")).toBe(false);
  });
});
