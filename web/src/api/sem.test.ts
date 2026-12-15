// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { request } from "./client";
import { semCertify, semDiff, semImpact, semStatus } from "./sem";

vi.mock("./client", () => ({
  request: vi.fn(),
}));

const mockedRequest = vi.mocked(request);

afterEach(() => {
  mockedRequest.mockReset();
});

describe("sem API client", () => {
  it("calls GET /api/sem/status and forwards AbortSignal", async () => {
    const controller = new AbortController();
    mockedRequest.mockResolvedValueOnce({ available: true } as never);

    await semStatus(controller.signal);

    expect(mockedRequest).toHaveBeenCalledWith("GET", "/api/sem/status", undefined, controller.signal);
  });

  it("encodes projectId and builds diff query params", async () => {
    const controller = new AbortController();
    mockedRequest.mockResolvedValue({ available: true } as never);

    await semDiff("proj/with space", undefined, controller.signal);
    expect(mockedRequest).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/proj%2Fwith%20space/sem/diff",
      undefined,
      controller.signal,
    );

    await semDiff("p-1", { threadId: "t-1", staged: true });
    expect(mockedRequest).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/p-1/sem/diff?thread_id=t-1&staged=true",
      undefined,
      undefined,
    );

    // When range is provided, staged is omitted.
    await semDiff("p-1", { threadId: "t-1", range: "HEAD~1..HEAD", staged: true });
    expect(mockedRequest).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/p-1/sem/diff?thread_id=t-1&range=HEAD%7E1..HEAD",
      undefined,
      undefined,
    );
  });

  it("encodes projectId and builds impact query params", async () => {
    const controller = new AbortController();
    mockedRequest.mockResolvedValue({ available: true } as never);

    await semImpact(
      "p/2",
      { threadId: "t-9", target: "resolveRedirect", diff: "main..HEAD", file: "web/src/auth/redirect.ts", tests: true },
      controller.signal,
    );

    expect(mockedRequest).toHaveBeenCalledWith(
      "GET",
      "/api/projects/p%2F2/sem/impact?thread_id=t-9&target=resolveRedirect&diff=main..HEAD&file=web%2Fsrc%2Fauth%2Fredirect.ts&tests=true",
      undefined,
      controller.signal,
    );

    await semImpact("p-2", { tests: false });
    expect(mockedRequest).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/p-2/sem/impact",
      undefined,
      undefined,
    );
  });

  it("encodes projectId and builds certify query params", async () => {
    const controller = new AbortController();
    mockedRequest.mockResolvedValue({ available: true } as never);

    await semCertify("p 3", { threadId: "t-2", range: "origin/main..HEAD" }, controller.signal);

    expect(mockedRequest).toHaveBeenCalledWith(
      "GET",
      "/api/projects/p%203/sem/certify?thread_id=t-2&range=origin%2Fmain..HEAD",
      undefined,
      controller.signal,
    );

    await semCertify("p-3");
    expect(mockedRequest).toHaveBeenLastCalledWith(
      "GET",
      "/api/projects/p-3/sem/certify",
      undefined,
      undefined,
    );
  });
});
