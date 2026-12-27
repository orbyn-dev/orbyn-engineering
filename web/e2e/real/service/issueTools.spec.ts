import { expect, test } from "@playwright/test";
import { repositoryCallsSince } from "./issueTools";

test("only exact GitHub readiness probes are excluded from tool assertions", () => {
  const actions = [
    ["api", "user", "-X", "PATCH"],
    ["api", "repos/o/r/issues"],
    ["api", "graphql", "-f", "query=mutation"],
    ["auth", "status", "--hostname", "example.org"],
    ["--version", "extra"],
    ["pr", "merge", "12"],
    ["run", "rerun", "123", "--failed"],
  ];
  const calls = [["pr", "view", "1"], ["--version"], ["auth", "status"], ["api", "user"], ...actions];
  expect(repositoryCallsSince({ ghCalls: () => calls }, 1)).toEqual(actions);
});
