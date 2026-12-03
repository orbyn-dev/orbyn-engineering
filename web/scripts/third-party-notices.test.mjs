import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
// Vitest runs from the web folder.
const script = join(process.cwd(), "scripts", "third-party-notices.mjs");
const lists = JSON.parse(readFileSync(join(process.cwd(), "src", "features", "settings", "licenses.json"), "utf8"));

/** A build folder whose app code holds the About data the way a bundler writes it: escapes, not newlines. */
function build(bundle = JSON.stringify(lists)) {
  const directory = mkdtempSync(join(tmpdir(), "third-party-notices-"));
  mkdirSync(join(directory, "assets"));
  writeFileSync(join(directory, "index.html"), "<!doctype html><title>Orbyn</title>");
  writeFileSync(join(directory, "assets", "app-settings.js"), `const licences = ${bundle};`);
  return directory;
}

const run = (directory) => spawnSync(process.execPath, [script, directory], { encoding: "utf8" });

describe("third-party notices in the build", () => {
  it("writes the plain notice file beside index.html and passes", () => {
    const directory = build();
    const result = run(directory);
    expect(result.stderr).toBe("");
    expect(result.status).toBe(0);
    const written = readFileSync(join(directory, "THIRD_PARTY_NOTICES.md"), "utf8");
    expect(written).toContain("# Third-party notices for the web interface");
    for (const entry of lists.scripts) {
      expect(written).toContain(`## ${entry.name} ${entry.version} (${entry.license})`);
    }
    expect(written).toContain("SIL OPEN FONT LICENSE Version 1.1");
    expect(written).toContain("Copyright 2024 The Geist Project Authors");
  });

  it("writes the same bytes again for the same data", () => {
    const first = build();
    const second = build();
    run(first);
    run(second);
    expect(readFileSync(join(first, "THIRD_PARTY_NOTICES.md"), "utf8"))
      .toBe(readFileSync(join(second, "THIRD_PARTY_NOTICES.md"), "utf8"));
  });

  it("fails when the app's code lost a notice, even though the file was written", () => {
    const result = run(build("{}"));
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("Licence notices missing from the build");
    expect(result.stderr).toContain("@fontsource-variable/geist LICENSE");
  });
});
