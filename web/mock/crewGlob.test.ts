import { describe, expect, it } from "vitest";
import { globMatch } from "./crew.ts";

// The service's glob (crates/orbyn-core/src/crew/classes/glob.rs): `*` inside a part, a part that is `**` for any number of
// parts, case ignored. Nothing else is special, so every other character, `? [ ] { }` included, means itself.
describe("the Crew mock's glob", () => {
  it("keeps * inside one part and ** across parts", () => {
    expect(globMatch("**/auth/**", "auth/login.rs")).toBe(true);
    expect(globMatch("**/auth/**", "a/b/auth/c/d.rs")).toBe(true);
    expect(globMatch("**/auth/**", "src/authz/login.rs")).toBe(false);
    expect(globMatch("src/*.rs", "src/lib.rs")).toBe(true);
    expect(globMatch("src/*.rs", "src/a/lib.rs")).toBe(false);
    expect(globMatch("a*b*c", "aXbYc")).toBe(true);
    expect(globMatch("a*b*c", "acb")).toBe(false);
    expect(globMatch("docs/**", "DOCS/Readme.md")).toBe(true);
  });

  it.each(["[", "]", "?", "{", "}", "(", ")", "+", "^", "$", "|", "."])("takes %s as that character, not a pattern", (char) => {
    expect(() => globMatch(`src/a${char}b`, `src/a${char}b`)).not.toThrow();
    expect(globMatch(`src/a${char}b`, `src/a${char}b`)).toBe(true);
    expect(globMatch(`src/a${char}*`, `src/a${char}tail`)).toBe(true);
  });

  it("does not read [ ] or ? as a class or a one-character wildcard", () => {
    expect(globMatch("src/[ab].ts", "src/a.ts")).toBe(false);
    expect(globMatch("src/[ab].ts", "src/[ab].ts")).toBe(true);
    expect(globMatch("src/a?.ts", "src/ab.ts")).toBe(false);
    expect(globMatch("src/a?.ts", "src/a?.ts")).toBe(true);
    expect(globMatch("**/keys/[", "x/keys/[")).toBe(true);
    expect(globMatch("a.b", "axb")).toBe(false);
  });
});
