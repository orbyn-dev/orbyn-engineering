// @vitest-environment node
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
// Vitest runs from the web folder.
import generated from "../src/features/settings/licenses.json";
import { formatLicences, noticeFiles, noticeText, webLicences } from "./licenses.mjs";

/** A throwaway install: a package with three notice files, and one with none. */
function install() {
  const web = mkdtempSync(join(tmpdir(), "licences-"));
  writeFileSync(
    join(web, "package.json"),
    JSON.stringify({ dependencies: { "no-notice": "^2.0.0", "with-notice": "^1.0.0" } }),
  );
  const withNotice = join(web, "node_modules", "with-notice");
  mkdirSync(withNotice, { recursive: true });
  writeFileSync(join(withNotice, "package.json"), JSON.stringify({ version: "1.0.0", license: "MIT" }));
  writeFileSync(join(withNotice, "LICENSE"), "Copyright 2026 Someone\r\n\r\nThe MIT License\r\n\r\nPermission is hereby granted.  \r\n");
  writeFileSync(join(withNotice, "NOTICE"), "A notice.\r\n");
  writeFileSync(join(withNotice, "OFL.txt"), "SIL OPEN FONT LICENSE Version 1.1\r\n");
  // Neither of these carries a licence.
  writeFileSync(join(withNotice, "README.md"), "This package is licensed under the MIT license.\r\n");
  writeFileSync(join(withNotice, "build.js"), "export const nothing = 1;\r\n");
  const noNotice = join(web, "node_modules", "no-notice");
  mkdirSync(noNotice, { recursive: true });
  writeFileSync(join(noNotice, "package.json"), JSON.stringify({ version: "2.0.0" }));
  return web;
}

describe("notice files", () => {
  it("finds every file that carries a licence, and no other", () => {
    expect(noticeFiles(join(install(), "node_modules", "with-notice"))).toEqual(["LICENSE", "NOTICE", "OFL.txt"]);
  });

  it("finds none in a package that ships no licence file", () => {
    expect(noticeFiles(join(install(), "node_modules", "no-notice"))).toEqual([]);
  });

  it("finds none in a folder that is not installed", () => {
    expect(noticeFiles(join(tmpdir(), "no-such-package-installed"))).toEqual([]);
  });
});

describe("notice text", () => {
  it("normalizes line endings and trailing blanks, and ends with one newline", () => {
    expect(noticeText("Copyright 2026 Someone\r\n\r\nPermissions  \r\n")).toBe("Copyright 2026 Someone\n\nPermissions\n");
  });

  it("is the same text when normalized twice", () => {
    const once = noticeText("a\r\nb  \r\n");
    expect(noticeText(once)).toBe(once);
  });
});

describe("the web licence list", () => {
  it("lists every direct dependency, sorted, with its notices and no absolute path", () => {
    const web = install();
    const rows = webLicences(web);
    expect(rows.map((row) => row.name)).toEqual(["no-notice", "with-notice"]);
    expect(rows[0]).toEqual({ name: "no-notice", version: "2.0.0", license: "See package" });
    expect(rows[1]?.notices?.map((notice) => notice.file)).toEqual(["LICENSE", "NOTICE", "OFL.txt"]);
    expect(rows[1]?.notices?.[0]?.text).toBe("Copyright 2026 Someone\n\nThe MIT License\n\nPermission is hereby granted.\n");
    expect(formatLicences({ scripts: rows })).not.toContain(web);
  });

  it("writes the same bytes for two installs with the same content", () => {
    expect(formatLicences({ scripts: webLicences(install()) })).toBe(formatLicences({ scripts: webLicences(install()) }));
  });

  // `npm run licenses` writes the list; a dependency bump that skips it would leave the app showing a version,
  // and a notice, that no longer ship. CI installs from the lock file, so this compares like with like.
  it("matches the packages installed from the lock file", () => {
    expect(webLicences(process.cwd())).toEqual(generated.scripts);
  });
});

describe("the shipped fonts", () => {
  it("keeps each OFL package's copyright statement and the OFL text, not only its identifier", () => {
    const fonts = generated.scripts.filter((entry) => entry.license === "OFL-1.1");
    expect(fonts.length).toBeGreaterThan(0);
    for (const font of fonts) {
      const text = (font.notices ?? []).map((notice) => notice.text).join("\n");
      expect(text, `${font.name} ships no notice file`).not.toBe("");
      expect(text).toMatch(/^Copyright \d{4} The /);
      expect(text).toContain("SIL OPEN FONT LICENSE Version 1.1");
    }
  });
});
