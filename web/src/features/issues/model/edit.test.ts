// @vitest-environment node
import { describe, expect, it } from "vitest";
import { NO_SUCH_ROUTE, assigneeChoice, assigneeIdsProblem, createProblem, routeAbsent, updateProblem } from "./edit";

/**
 * Whether an answer means "this service has no such route" (docs/issues.md, "Issue writes and list controls"). The two `404`s that
 * matter are different facts and are read apart in both directions (#1530): the SPA fallback answers a path no route claimed with
 * `404 not_found` and its own sentence (`crates/orbynd/src/routes/ui.rs`, pinned by
 * `crates/orbynd/src/routes/tests.rs`'s `a_service_prefix_miss_answers_no_such_route`), while a route that exists and cannot find
 * the issue it was asked for answers `404 not_found` with a sentence naming what it could not find.
 */
describe("a route that is not there, and a thing that is not there", () => {
  it("reads the SPA fallback's own 404 not_found as no such route (#1530)", () => {
    // `NO_SUCH_ROUTE` is the web's one copy of the sentence; the service's copy is pinned by the orbynd test named there.
    expect(routeAbsent(404, "not_found", NO_SUCH_ROUTE)).toBe(true);
  });

  it("keeps a route's own not_found for a missing issue as an answer, not as an absent route", () => {
    // A 404 the API itself wrote about the issue it was asked for: the route is there, and this is its answer.
    expect(routeAbsent(404, "not_found", "issue not found")).toBe(false);
    expect(routeAbsent(404, "not_found", "No issue #7 in orbyn-dev/orbyn-engineering on GitHub.")).toBe(false);
    expect(routeAbsent(404, "not_found", "No such repository.")).toBe(false);
    // An answer the client could not read says nothing about the route either: it is not evidence of absence.
    expect(routeAbsent(404, "not_found", "The server answered 404.")).toBe(false);
    expect(routeAbsent(404, "not_found", "")).toBe(false);
  });

  it("still reads a 405, and a 404 whose code is not not_found, as no such route", () => {
    expect(routeAbsent(405, "method_not_allowed", "No.")).toBe(true);
    expect(routeAbsent(404, "no_ui", "No UI is installed.")).toBe(true);
    expect(routeAbsent(404, "http_404", "The server answered 404.")).toBe(true);
  });

  it("reads every answer that is not a 404 or 405 as the route being there", () => {
    for (const [status, code] of [[200, ""], [204, ""], [400, "invalid"], [409, "tracker_not_connected"], [403, "person_required"], [500, "internal"]] as const) {
      expect(routeAbsent(status, code, NO_SUCH_ROUTE), `${status} ${code}`).toBe(false);
    }
  });
});

/**
 * The assignee ids a write sends (docs/issues.md, "candidates": `id` is how the tracker addresses the person, and it is not
 * always the login). GitHub, Forgejo and Azure DevOps address a person by login; GitLab's is the numeric member id
 * (`crates/orbyn-core/src/issues/gitlab.rs`, `assignee_ids`) and Linear's is its workspace user id
 * (`crates/orbyn-core/src/issues/linear.rs`, `uuid_ok`), so a login is not one there.
 */
describe("an assignee id a write sends", () => {
  /** No candidate row for riley: she is a current assignee past the 200 the read keeps, or gone from the scope. */
  const ids = [{ login: "sam", id: "42" }];

  it("stands a login in for the id on the three trackers that address a person by login", () => {
    for (const tracker of ["github", "forgejo", "azure_devops"] as const) {
      expect(assigneeChoice(tracker, ["riley", "sam"], ids)).toEqual({ people: [{ login: "riley", id: "riley" }, { login: "sam", id: "42" }] });
    }
  });

  it("refuses the apply on GitLab and Linear instead of sending a login as the id", () => {
    for (const tracker of ["gitlab", "linear"] as const) {
      const built = assigneeChoice(tracker, ["riley", "sam"], ids);
      expect("problem" in built ? built.problem : null).toMatch(/no tracker id found for riley/i);
    }
  });

  it("writes those two when every person resolved, so the refusal is only for one it cannot address", () => {
    expect(assigneeChoice("gitlab", ["sam"], ids)).toEqual({ people: [{ login: "sam", id: "42" }] });
    expect(assigneeChoice("linear", [], ids)).toEqual({ people: [] });
  });

  it("refuses a display name more than one candidate carries, on Linear and on GitLab", () => {
    // On Linear a candidate's `login` is the display name a read reports (linear_edit.rs, `candidates`), so two members can carry
    // "sam" and different workspace user ids; the last one the map kept is not the one the person picked.
    const shared = [{ login: "sam", id: "3f1a7c2e-8b4d-4f6a-9c0e-2d5b7a9f1c3e" }, { login: "sam", id: "7d2e4b6a-1c3f-4a5b-8d9e-0f1a2b3c4d5e" }];
    for (const tracker of ["linear", "gitlab"] as const) {
      const built = assigneeChoice(tracker, ["sam"], shared);
      expect("problem" in built ? built.problem : null).toMatch(/multiple tracker users match sam/i);
    }
    // The three that address people by login are unmoved: `id` is the login there, the same for both, so no id is ambiguous.
    const byLogin = [{ login: "sam", id: "sam" }, { login: "sam", id: "sam" }];
    for (const tracker of ["github", "forgejo", "azure_devops"] as const) {
      expect(assigneeChoice(tracker, ["sam"], byLogin)).toEqual({ people: [{ login: "sam", id: "sam" }] });
    }
  });

  it("refuses an id resolved from a shared display name where the wire body is built, when it has the candidates", () => {
    const shared = [{ login: "sam", id: "3f1a7c2e-8b4d-4f6a-9c0e-2d5b7a9f1c3e" }, { login: "sam", id: "7d2e4b6a-1c3f-4a5b-8d9e-0f1a2b3c4d5e" }];
    // Both ids are well formed: only the people list says which name each of them came from.
    expect(assigneeIdsProblem("linear", [shared[0]!.id], shared)).toMatch(/multiple tracker users match sam/i);
    expect(assigneeIdsProblem("linear", [shared[1]!.id], shared)).toMatch(/multiple tracker users match sam/i);
    // A name only one of them carries still goes out.
    expect(assigneeIdsProblem("linear", [shared[0]!.id], [shared[0]!])).toBeNull();
    // Without the people list this side knows their shape only.
    expect(assigneeIdsProblem("linear", [shared[0]!.id])).toBeNull();
  });

  it("refuses an id shaped like a login where the wire body is built, for any caller that skipped the picker", () => {
    expect(assigneeIdsProblem("gitlab", ["42"])).toBeNull();
    expect(assigneeIdsProblem("gitlab", ["riley"])).toMatch(/numeric member id/i);
    expect(assigneeIdsProblem("linear", ["3f1a7c2e-8b4d-4f6a-9c0e-2d5b7a9f1c3e"])).toBeNull();
    expect(assigneeIdsProblem("linear", ["riley"])).toMatch(/workspace user id/i);
    // The three that take a login: any id is theirs, and there is nothing else to check here.
    for (const tracker of ["github", "forgejo", "azure_devops"] as const) expect(assigneeIdsProblem(tracker, ["riley"])).toBeNull();
  });
});

/**
 * The title rule is the service's `checked_title` (`crates/orbyn-core/src/issues/mod.rs`): trimmed, 1 to 256 characters counted as
 * Unicode scalar values, and one line, meaning no control character at all. The page refuses exactly what the service refuses.
 */
describe("a title as the service counts it", () => {
  it("counts characters, not UTF-16 units: 256 emoji are 256 characters", () => {
    expect(updateProblem({ title: "😀".repeat(256) })).toBeNull();
    expect(updateProblem({ title: "😀".repeat(257) })).toMatch(/over 256 characters/);
    expect(createProblem({ title: "😀".repeat(256) })).toBeNull();
  });

  it("counts the trimmed title, as the service trims before it counts", () => {
    expect(updateProblem({ title: `  ${"a".repeat(256)}  ` })).toBeNull();
    expect(updateProblem({ title: `${"a".repeat(257)}` })).toMatch(/over 256 characters/);
  });

  it("trims the boundary as the service does (Rust char::is_whitespace, Unicode White_Space), not as JS trim() does", () => {
    // U+0085 is White_Space and a control character: Rust trims it at the edge, JS trim() keeps it.
    expect(updateProblem({ title: "\u0085hello\u0085" })).toBeNull();
    expect(updateProblem({ title: "\u0085\u0085" })).toMatch(/cannot be empty/);
    // U+FEFF is not White_Space: Rust keeps it and counts it, JS trim() drops it.
    expect(updateProblem({ title: `\uFEFF${"a".repeat(256)}` })).toMatch(/over 256 characters/);
    expect(updateProblem({ title: `\uFEFF${"a".repeat(255)}` })).toBeNull();
    expect(updateProblem({ title: "\uFEFF" })).toBeNull();
  });

  it("refuses any control character, not only a line break", () => {
    for (const title of ["a\tb", "a\u0000b", "a\u001bb", "a\nb", "a\rb", "a\u0085b"]) expect(updateProblem({ title }), JSON.stringify(title)).toMatch(/one line/);
    expect(updateProblem({ title: "a b\u00a0c" })).toBeNull();
  });
});
