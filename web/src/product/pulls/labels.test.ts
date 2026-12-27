import { describe, expect, it } from "vitest";
import type { PullRequest } from "../../api/types";
import { checksSummary, checksTone } from "./labels";

const pull = (over: Partial<PullRequest> = {}): PullRequest => ({
  number: 42, title: "Fix checks", url: "https://github.com/acme/orbyn/pull/42", state: "open", draft: false,
  head: "fix/checks", base: "main", author: "ada", updated_at: null, labels: [], review_state: null, checks_state: null, ...over,
});

describe("checksTone and checksSummary", () => {
  it("reports unavailable rather than No checks when counts are missing and checks_state is unreported", () => {
    const unreported = pull({ checks: undefined, checks_state: null });
    expect(checksTone(unreported)).toBe("unknown");
    expect(checksSummary(unreported)).toEqual({ tone: "unknown", text: "Checks unavailable" });

    const blank = pull({ checks: undefined, checks_state: "" });
    expect(checksTone(blank)).toBe("unknown");
    expect(checksSummary(blank)).toEqual({ tone: "unknown", text: "Checks unavailable" });
  });

  it("reports No checks when counts confirm total === 0 or checks_state is explicitly none", () => {
    const zero = pull({ checks: { total: 0, passing: 0, failing: 0, running: 0, failing_names: [] }, checks_state: null });
    expect(checksTone(zero)).toBe("none");
    expect(checksSummary(zero)).toEqual({ tone: "none", text: "No checks" });

    const explicitNone = pull({ checks: undefined, checks_state: "none" });
    expect(checksTone(explicitNone)).toBe("none");
    expect(checksSummary(explicitNone)).toEqual({ tone: "none", text: "No checks" });
  });

  it("keeps null summary when forge gave a known checks_state without counts", () => {
    expect(checksTone(pull({ checks: undefined, checks_state: "pass" }))).toBe("pass");
    expect(checksSummary(pull({ checks: undefined, checks_state: "pass" }))).toBeNull();
    expect(checksTone(pull({ checks: undefined, checks_state: "fail" }))).toBe("fail");
    expect(checksSummary(pull({ checks: undefined, checks_state: "fail" }))).toBeNull();
  });
});
