import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { semCertify } from "../../api/sem";
import type { SemCertifyResponse } from "../../generated/SemCertifyResponse";
import type { SemEntityRef } from "../../generated/SemEntityRef";
import {
  groupSemChangesByFile,
  semChangeKindBadge,
  semLineRangeLabel,
  semLocalDigest,
  semShortEntityType,
} from "./semFormat";
import { SemReviewCertificate } from "./SemReviewCertificate";

vi.mock("../../api/sem", () => ({
  semCertify: vi.fn(),
}));

const mockedSemCertify = vi.mocked(semCertify);

const SAMPLE_CALLER: SemEntityRef = {
  entity_id: "fn:web/src/login/CallbackPage.tsx:resolveRedirect",
  entity_type: "function",
  name: "resolveRedirect",
  file_path: "web/src/login/CallbackPage.tsx",
  start_line: 84,
  end_line: 98,
};

const BASE_CERT: SemCertifyResponse = {
  available: true,
  local_only: true,
  version: "0.30.1",
  range: "HEAD~1..HEAD",
  summary: {
    file_count: 1,
    added: 1,
    modified: 1,
    deleted: 1,
    renamed: 0,
    moved: 0,
    reordered: 0,
    total: 3,
  },
  changed_entities: [
    {
      entity_id: "fn:redirect:validateNextUrl",
      change_type: "modified",
      entity_type: "function",
      entity_name: "validateNextUrl",
      file_path: "web/src/auth/redirect.ts",
      old_file_path: "web/src/auth/redirect.ts",
      old_entity_name: null,
      start_line: 14,
      end_line: 48,
      old_start_line: 10,
      old_end_line: 36,
      structural_change: true,
    },
    {
      entity_id: "type:redirect:RedirectPolicy",
      change_type: "added",
      entity_type: "type",
      entity_name: "RedirectPolicy",
      file_path: "web/src/auth/redirect.ts",
      old_file_path: null,
      old_entity_name: null,
      start_line: 4,
      end_line: 12,
      old_start_line: null,
      old_end_line: null,
      structural_change: true,
    },
    {
      entity_id: "fn:redirect:parseLegacyNext",
      change_type: "deleted",
      entity_type: "function",
      entity_name: "parseLegacyNext",
      file_path: "web/src/auth/redirect.ts",
      old_file_path: "web/src/auth/redirect.ts",
      old_entity_name: null,
      start_line: null,
      end_line: null,
      old_start_line: 70,
      old_end_line: 91,
      structural_change: true,
    },
  ],
  untouched_callers: [SAMPLE_CALLER],
  affected_tests: ["web/src/auth/redirect.test.ts", "web/src/login/callback.test.ts"],
  no_test_reaches: false,
  limits: null,
  fallback_reason: null,
};

afterEach(() => {
  mockedSemCertify.mockReset();
});

describe("SemReviewCertificate", () => {
  it("renders changed entities, untouched caller warning with Jump to caller, affected tests, and local digest", async () => {
    const user = userEvent.setup();
    const onJumpToCaller = vi.fn();
    mockedSemCertify.mockResolvedValueOnce(BASE_CERT);

    render(
      <SemReviewCertificate
        projectId="p-app"
        threadId="t-1"
        range="HEAD~1..HEAD"
        onJumpToCaller={onJumpToCaller}
      />,
    );

    expect(await screen.findByText("3 entities · 2 tests")).toBeInTheDocument();
    expect(screen.getByText("1 caller warning")).toBeInTheDocument();
    expect(screen.getByText("validateNextUrl")).toBeInTheDocument();
    expect(screen.getByText("RedirectPolicy")).toBeInTheDocument();
    expect(screen.getByText("parseLegacyNext")).toBeInTheDocument();
    expect(screen.getByText("1 untouched static caller left behind")).toBeInTheDocument();
    expect(screen.getByText("web/src/login/CallbackPage.tsx:84")).toBeInTheDocument();
    expect(screen.getByText("web/src/auth/redirect.test.ts")).toBeInTheDocument();
    expect(screen.getByText(`digest ${semLocalDigest(BASE_CERT)}`)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Jump to caller/i }));
    expect(onJumpToCaller).toHaveBeenCalledWith(SAMPLE_CALLER);
    expect(mockedSemCertify).toHaveBeenCalledWith(
      "p-app",
      { threadId: "t-1", range: "HEAD~1..HEAD" },
      expect.any(AbortSignal),
    );
  });

  it("renders Verified sign-off and omits caller warning banner when untouched_callers is empty", async () => {
    mockedSemCertify.mockResolvedValueOnce({
      ...BASE_CERT,
      untouched_callers: [],
    });

    render(<SemReviewCertificate projectId="p-app" />);

    expect(await screen.findByText("Verified")).toBeInTheDocument();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByText(/untouched static caller/i)).toBeNull();
  });

  it("renders calm note when no_test_reaches is true", async () => {
    mockedSemCertify.mockResolvedValueOnce({
      ...BASE_CERT,
      untouched_callers: [],
      affected_tests: [],
      no_test_reaches: true,
    });

    render(<SemReviewCertificate projectId="p-app" />);

    expect(await screen.findByText("No tests reach these changes")).toBeInTheDocument();
    expect(screen.getByText("3 entities · 0 tests")).toBeInTheDocument();
  });

  it("renders calm unavailable fallback when sem is not available", async () => {
    mockedSemCertify.mockResolvedValueOnce({
      ...BASE_CERT,
      available: false,
      changed_entities: [],
      untouched_callers: [],
      affected_tests: [],
      fallback_reason: "sem helper binary not bundled in this build.",
    });

    render(<SemReviewCertificate projectId="p-app" />);

    expect(await screen.findByText("sem helper binary not bundled in this build.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("renders calm unavailable fallback when semCertify rejects", async () => {
    mockedSemCertify.mockRejectedValueOnce(new Error("network timeout"));

    render(<SemReviewCertificate projectId="p-app" />);

    expect(
      await screen.findByText("Local semantic certification is unavailable for this checkout."),
    ).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("aborts and ignores stale in-flight response when props change", async () => {
    let resolveFirst!: (value: SemCertifyResponse) => void;
    const firstPromise = new Promise<SemCertifyResponse>((resolve) => {
      resolveFirst = resolve;
    });
    const signals: AbortSignal[] = [];
    mockedSemCertify.mockImplementation((projectId, _opts, signal) => {
      if (signal) signals.push(signal);
      if (projectId === "p-first") return firstPromise;
      return Promise.resolve({
        ...BASE_CERT,
        changed_entities: [
          {
            ...BASE_CERT.changed_entities[0]!,
            entity_name: "secondProjectEntity",
          },
        ],
      });
    });

    const { rerender } = render(<SemReviewCertificate projectId="p-first" />);
    expect(screen.getByText("Computing local review certificate…")).toBeInTheDocument();

    rerender(<SemReviewCertificate projectId="p-second" />);
    expect(signals[0]?.aborted).toBe(true);

    // Resolve the stale first promise after switching props; UI must show only the second project's entity.
    resolveFirst(BASE_CERT);
    expect(await screen.findByText("secondProjectEntity")).toBeInTheDocument();
    expect(screen.queryByText("validateNextUrl")).toBeNull();
  });
});

describe("semFormat helpers", () => {
  it("maps change kinds, entity types, line ranges, grouping, and deterministic digest", () => {
    expect(semChangeKindBadge("added")).toEqual({ label: "Added", toneClass: "is-add" });
    expect(semChangeKindBadge("modified")).toEqual({ label: "Modified", toneClass: "is-mod" });
    expect(semChangeKindBadge("renamed")).toEqual({ label: "Renamed", toneClass: "is-ren" });
    expect(semChangeKindBadge("deleted")).toEqual({ label: "Deleted", toneClass: "is-del" });
    expect(semChangeKindBadge("moved")).toEqual({ label: "Moved", toneClass: "is-ren" });
    expect(semChangeKindBadge("reordered")).toEqual({ label: "Reordered", toneClass: "is-mod" });
    expect(semChangeKindBadge("unknown")).toEqual({ label: "Changed", toneClass: "is-mod" });

    expect(semShortEntityType("function")).toBe("fn");
    expect(semShortEntityType("method")).toBe("fn");
    expect(semShortEntityType("interface")).toBe("iface");
    expect(semShortEntityType("type_alias")).toBe("type");
    expect(semShortEntityType("constant")).toBe("const");
    expect(semShortEntityType("namespace")).toBe("namesp");

    expect(semLineRangeLabel(14, 48)).toBe("L14\u2013L48");
    expect(semLineRangeLabel(14, 14)).toBe("L14");
    expect(semLineRangeLabel(14, null)).toBe("L14");
    expect(semLineRangeLabel(null, 48)).toBeNull();

    const grouped = groupSemChangesByFile(BASE_CERT.changed_entities);
    expect(grouped).toHaveLength(1);
    expect(grouped[0]?.filePath).toBe("web/src/auth/redirect.ts");
    expect(grouped[0]?.changes).toHaveLength(3);

    const d1 = semLocalDigest(BASE_CERT);
    const d2 = semLocalDigest({ ...BASE_CERT });
    expect(d1).toMatch(/^[0-9a-f]{8}$/);
    expect(d1).toBe(d2);
  });
});
