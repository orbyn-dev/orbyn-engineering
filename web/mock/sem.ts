import type { SemCertifyResponse } from "../src/generated/SemCertifyResponse.ts";
import type { SemDiffChange } from "../src/generated/SemDiffChange.ts";
import type { SemDiffResponse } from "../src/generated/SemDiffResponse.ts";
import type { SemDiffSummary } from "../src/generated/SemDiffSummary.ts";
import type { SemEntityRef } from "../src/generated/SemEntityRef.ts";
import type { SemImpactResponse } from "../src/generated/SemImpactResponse.ts";
import type { SemStatus } from "../src/generated/SemStatus.ts";

export interface SemMockResponse {
  status: number;
  body?: unknown;
}

const PINNED_VERSION = "v0.30.1";
const SEM_VERSION = "0.30.1";
const PINNED_COMMIT = "e8c41a2d90b7";

const CHANGED_ENTITIES: SemDiffChange[] = [
  {
    entity_id: "fn:web/src/auth/redirect.ts:validateNextUrl",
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
    entity_id: "fn:web/src/auth/redirect.ts:resolveRedirect",
    change_type: "modified",
    entity_type: "function",
    entity_name: "resolveRedirect",
    file_path: "web/src/auth/redirect.ts",
    old_file_path: "web/src/auth/redirect.ts",
    old_entity_name: null,
    start_line: 50,
    end_line: 82,
    old_start_line: 38,
    old_end_line: 68,
    structural_change: true,
  },
  {
    entity_id: "type:web/src/auth/redirect.ts:RedirectPolicy",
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
    entity_id: "fn:web/src/auth/redirect.ts:parseLegacyNext",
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
];

const SUMMARY: SemDiffSummary = {
  file_count: 1,
  added: 1,
  modified: 2,
  deleted: 1,
  renamed: 0,
  moved: 0,
  reordered: 0,
  total: 4,
};

const UNTOUCHED_CALLERS: SemEntityRef[] = [
  {
    entity_id: "fn:web/src/login/CallbackPage.tsx:resolveRedirect",
    entity_type: "function",
    name: "resolveRedirect",
    file_path: "web/src/login/CallbackPage.tsx",
    start_line: 84,
    end_line: 98,
  },
];

const AFFECTED_ENTITIES: SemEntityRef[] = [
  ...UNTOUCHED_CALLERS,
  {
    entity_id: "fn:web/src/login/LoginForm.tsx:handleSignInSubmit",
    entity_type: "function",
    name: "handleSignInSubmit",
    file_path: "web/src/login/LoginForm.tsx",
    start_line: 42,
    end_line: 67,
  },
];

const AFFECTED_TESTS_REFS: SemEntityRef[] = [
  {
    entity_id: "test:web/src/auth/redirect.test.ts:redirect_policy",
    entity_type: "test",
    name: "rejects external redirect targets",
    file_path: "web/src/auth/redirect.test.ts",
    start_line: 12,
    end_line: 38,
  },
  {
    entity_id: "test:web/src/login/callback.test.ts:oauth_callback",
    entity_type: "test",
    name: "preserves internal next path on callback",
    file_path: "web/src/login/callback.test.ts",
    start_line: 20,
    end_line: 54,
  },
];

export function mockSemStatus(): SemStatus {
  return {
    available: true,
    version: SEM_VERSION,
    source: "bundled",
    local_only: true,
    pinned_version: PINNED_VERSION,
    pinned_commit: PINNED_COMMIT,
    reason: null,
  };
}

export function mockSemDiff(query: URLSearchParams): SemDiffResponse {
  const range = query.get("range")?.trim() || null;
  const staged = !range && query.get("staged") === "true";
  return {
    available: true,
    local_only: true,
    version: SEM_VERSION,
    range,
    staged,
    summary: structuredClone(SUMMARY),
    changes: structuredClone(CHANGED_ENTITIES),
    fallback_reason: null,
  };
}

export function mockSemImpact(query: URLSearchParams): SemImpactResponse {
  const target = query.get("target")?.trim() || query.get("file")?.trim() || "resolveRedirect";
  const testsOnly = query.get("tests") === "true";
  return {
    available: true,
    local_only: true,
    version: SEM_VERSION,
    target,
    tests_only: testsOnly,
    affected_entities: testsOnly ? [] : structuredClone(AFFECTED_ENTITIES),
    affected_tests: structuredClone(AFFECTED_TESTS_REFS),
    affected_files: [
      "web/src/login/CallbackPage.tsx",
      "web/src/login/LoginForm.tsx",
      "web/src/auth/redirect.test.ts",
      "web/src/login/callback.test.ts",
    ],
    fallback_reason: null,
  };
}

export function mockSemCertify(query: URLSearchParams): SemCertifyResponse {
  const range = query.get("range")?.trim() || "HEAD~1..HEAD";
  return {
    available: true,
    local_only: true,
    version: SEM_VERSION,
    range,
    summary: structuredClone(SUMMARY),
    changed_entities: structuredClone(CHANGED_ENTITIES),
    untouched_callers: structuredClone(UNTOUCHED_CALLERS),
    affected_tests: ["web/src/auth/redirect.test.ts", "web/src/login/callback.test.ts"],
    no_test_reaches: false,
    limits: null,
    fallback_reason: null,
  };
}

export function createSemMock() {
  return {
    handle(method: string, seg: string[], query: URLSearchParams): SemMockResponse | null {
      if (method !== "GET") return null;
      if (seg[0] === "api" && seg[1] === "sem" && seg[2] === "status" && seg.length === 3) {
        return { status: 200, body: mockSemStatus() };
      }
      if (seg[0] === "api" && seg[1] === "projects" && seg[2] && seg[3] === "sem" && seg.length === 5) {
        if (seg[4] === "diff") return { status: 200, body: mockSemDiff(query) };
        if (seg[4] === "impact") return { status: 200, body: mockSemImpact(query) };
        if (seg[4] === "certify") return { status: 200, body: mockSemCertify(query) };
      }
      return null;
    },
  };
}
