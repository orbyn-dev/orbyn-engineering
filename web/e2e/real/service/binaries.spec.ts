import { expect, test } from "@playwright/test";
import { resolve } from "node:path";
import { serviceBinaries } from "./binaries";

test("the real service and its protocol double use Cargo's platform filenames", () => {
  const web = resolve("web");
  const debug = resolve("target/debug");
  expect(serviceBinaries(web, undefined, "win32")).toEqual({
    bin: resolve(debug, "orbynd.exe"),
    fake: resolve(debug, "orbyn-fake-engine.exe"),
  });
  expect(serviceBinaries(web, undefined, "linux")).toEqual({
    bin: resolve(debug, "orbynd"),
    fake: resolve(debug, "orbyn-fake-engine"),
  });
});

test("a custom service path selects its own sibling without changing the override", () => {
  const bin = resolve("another build/custom-service.exe");
  expect(serviceBinaries(resolve("web"), bin, "win32")).toEqual({
    bin,
    fake: resolve("another build/orbyn-fake-engine.exe"),
  });
});
