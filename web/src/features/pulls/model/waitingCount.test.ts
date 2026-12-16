// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { PullListEntry } from "../../../api/types";
import { detailsKey, type DetailsByKey, type PullDetails } from "./pullModel";
import { waitingOnYou } from "./waitingCount";

const entry = (number: number, over: Partial<PullListEntry["pull"]> = {}, project = "p"): PullListEntry => ({
  project_id: project,
  pull: {
    number,
    title: `PR ${number}`,
    url: "",
    state: "open",
    head: "h",
    base: "main",
    author: "someone",
    draft: false,
    updated_at: null,
    labels: [],
    review_state: null,
    checks_state: null,
    ...over,
  },
});
const known = (rows: [PullListEntry, Partial<PullDetails>][]): DetailsByKey =>
  new Map(rows.map(([one, details]) => [detailsKey(one.project_id, one.pull.number), { project_id: one.project_id, number: one.pull.number, ...details } as PullDetails]));
const asked = [{ name: "You", kind: "user" as const }];
const ready = { review_state: "approved", checks_state: "pass", author: "you" };

describe("the open pull requests that wait on the person", () => {
  it("counts a review asked of them and their own pull request that is ready to merge, across projects", () => {
    const review = entry(1);
    const own = entry(2, ready, "q");
    const other = entry(3);
    const details = known([[review, { requested_reviewers: asked }], [own, { requested_reviewers: [], mergeable: "mergeable" }], [other, { requested_reviewers: [] }]]);
    expect(waitingOnYou([review, own, other], details, ["you"])).toBe(2);
  });

  it("counts a pull request once when both hold", () => {
    const both = entry(1, ready);
    expect(waitingOnYou([both], known([[both, { requested_reviewers: asked }]]), ["you"])).toBe(1);
  });

  it("leaves out someone else's ready pull request, a draft, a conflict, a closed one and a review asked of a team", () => {
    const theirs = entry(1, { ...ready, author: "ada" });
    const draft = entry(2, { ...ready, draft: true });
    const conflicting = entry(3, ready);
    const closed = entry(4, { ...ready, state: "closed" });
    const team = entry(5);
    const details = known([
      [theirs, { requested_reviewers: [] }],
      [draft, { requested_reviewers: asked }],
      [conflicting, { requested_reviewers: [], mergeable: "conflicting" }],
      [closed, { requested_reviewers: asked }],
      [team, { requested_reviewers: [{ name: "o/web", kind: "team" }] }],
    ]);
    expect(waitingOnYou([theirs, draft, conflicting, closed, team], details, ["you"])).toBe(0);
  });

  it("is not known until the signed-in login and every open row's details are", () => {
    const one = entry(1);
    const two = entry(2);
    expect(waitingOnYou([one], known([[one, { requested_reviewers: asked }]]), [])).toBeNull();
    expect(waitingOnYou([one, two], known([[one, { requested_reviewers: asked }]]), ["you"])).toBeNull();
    expect(waitingOnYou([], new Map(), ["you"])).toBe(0);
  });
});
