import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { routeHref } from "../../../../product/state/route";
import { RuleProposalsInbox } from "./RuleProposalsInbox";
import type { ProjectRuleProposal } from "./ruleProposalsApi";

interface MockCall {
  method: string;
  url: string;
  body: unknown;
}

function makeRule(overrides: Partial<ProjectRuleProposal> = {}): ProjectRuleProposal {
  return {
    id: "rule-1",
    project_id: "p-app",
    state: "pending_review",
    rev: 1,
    scope_pattern: "crates/orbynd/src/**",
    fingerprint: "fp-1",
    rule_text: "Run rustfmt --edition 2024 before submitting changes.",
    source_failure_id: "fail-101",
    source_evidence_ref: "task:t-101#run-2",
    human_correction_id: "corr-101",
    created_at_ms: Date.UTC(2026, 3, 1),
    expires_at_ms: Date.UTC(2026, 6, 1),
    reviewed_by: null,
    reviewed_at_ms: null,
    superseded_by: null,
    resolution_note: null,
    ...overrides,
  };
}

let calls: MockCall[] = [];
let responder: (method: string, url: string, body: unknown) => { status: number; body: unknown };

beforeEach(() => {
  calls = [];
  responder = () => ({ status: 200, body: { project_id: "p-app", proposals: [] } });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = (init?.method ?? "GET").toUpperCase();
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      calls.push({ method, url, body });
      const answer = responder(method, url, body);
      return new Response(JSON.stringify(answer.body), {
        status: answer.status,
        headers: { "content-type": "application/json" },
      });
    }),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("RuleProposalsInbox", () => {
  it("renders pending, active, and disabled/rejected rules with safe source-evidence links", async () => {
    const pending = makeRule({ id: "rule-pending", state: "pending_review" });
    const active = makeRule({
      id: "rule-active",
      state: "approved",
      rev: 2,
      rule_text: "Keep web components under 600 lines.",
      scope_pattern: "web/src/**",
      source_evidence_ref: "https://example.test/evidence/42",
    });
    const disabled = makeRule({
      id: "rule-disabled",
      state: "retired",
      rev: 3,
      rule_text: "Legacy lint rule.",
      source_evidence_ref: "javascript:alert(1)",
      resolution_note: "Replaced by CI gate",
    });

    responder = () => ({
      status: 200,
      body: { project_id: "p-app", proposals: [pending, active, disabled] },
    });

    render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" />);

    expect(await screen.findByText(pending.rule_text)).toBeInTheDocument();
    expect(screen.getByText(active.rule_text)).toBeInTheDocument();
    expect(screen.getByText(disabled.rule_text)).toBeInTheDocument();
    expect(screen.getByText("Replaced by CI gate")).toBeInTheDocument();
    expect(screen.getByText("1 pending · 1 active · 1 disabled/rejected")).toBeInTheDocument();

    const taskEvidence = screen.getByRole("link", { name: "Evidence: task:t-101#run-2" });
    expect(taskEvidence).toHaveAttribute(
      "href",
      routeHref({ name: "crew", tab: "activity", task: "t-101" }),
    );

    const httpEvidence = screen.getByRole("link", { name: "Evidence: https://example.test/evidence/42" });
    expect(httpEvidence).toHaveAttribute("href", "https://example.test/evidence/42");
    expect(httpEvidence).toHaveAttribute("rel", "noopener noreferrer");

    // Unsafe non-http scheme stays plain text, never an anchor.
    expect(screen.getByText("Evidence: javascript:alert(1)")).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Evidence: javascript:alert(1)" })).toBeNull();
  });

  it("approves a pending rule with primary button classes and reloads active state", async () => {
    const user = userEvent.setup();
    let current = makeRule({ id: "rule-approve", rev: 1 });
    responder = (method, url) => {
      if (method === "GET") {
        return { status: 200, body: { project_id: "p-app", proposals: [current] } };
      }
      if (method === "POST" && url.endsWith("/rule-proposals/rule-approve/approve")) {
        current = { ...current, state: "approved", rev: 2, reviewed_by: "person" };
        return { status: 200, body: current };
      }
      return { status: 404, body: { code: "not_found", message: "Not found" } };
    };

    render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" />);
    const approveBtn = await screen.findByRole("button", { name: /^Approve rule: Run rustfmt/ });
    expect(approveBtn).toHaveClass("btn", "btn-primary", "btn-small");
    await user.click(approveBtn);

    expect(await screen.findByRole("button", { name: /^Disable rule: Run rustfmt/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Approve rule:/ })).toBeNull();
    expect(
      calls.some(
        (c) =>
          c.method === "POST" &&
          c.url.endsWith("/rule-approve/approve") &&
          JSON.stringify(c.body) === JSON.stringify({ rev: 1 }),
      ),
    ).toBe(true);
  });

  it("rejects a pending rule and disables an active rule", async () => {
    const user = userEvent.setup();
    let pending = makeRule({ id: "rule-reject", rev: 1, state: "pending_review" });
    let active = makeRule({
      id: "rule-disable",
      rev: 2,
      state: "approved",
      rule_text: "Always check route goldens.",
    });

    responder = (method, url) => {
      if (method === "GET") {
        return { status: 200, body: { project_id: "p-app", proposals: [pending, active] } };
      }
      if (method === "POST" && url.endsWith("/rule-reject/reject")) {
        pending = { ...pending, state: "rejected", rev: 2 };
        return { status: 200, body: pending };
      }
      if (method === "POST" && url.endsWith("/rule-disable/disable")) {
        active = { ...active, state: "retired", rev: 3 };
        return { status: 200, body: active };
      }
      return { status: 404, body: { code: "not_found", message: "Not found" } };
    };

    render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" />);

    await user.click(await screen.findByRole("button", { name: /^Reject rule: Run rustfmt/ }));
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Reject rule:/ })).toBeNull());
    expect(screen.getByRole("heading", { name: /Project rules · orbyn-engineering/ })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Disable rule: Always check route goldens." }));
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Disable rule:/ })).toBeNull());
    expect(screen.getByRole("heading", { name: /Project rules · orbyn-engineering/ })).toHaveFocus();
  });

  it("moves focus to the next pending rule when approving one of multiple pending rules", async () => {
    const user = userEvent.setup();
    let first = makeRule({ id: "rule-1", rev: 1, rule_text: "First pending rule." });
    const second = makeRule({ id: "rule-2", rev: 1, rule_text: "Second pending rule." });
    responder = (method, url) => {
      if (method === "GET") return { status: 200, body: { project_id: "p-app", proposals: [first, second] } };
      if (method === "POST" && url.endsWith("/rule-1/approve")) {
        first = { ...first, state: "approved", rev: 2 };
        return { status: 200, body: first };
      }
      return { status: 404, body: { code: "not_found", message: "Not found" } };
    };
    render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" />);
    const approveBtns = await screen.findAllByRole("button", { name: /^Approve rule:/ });
    await user.click(approveBtns[0]!);
    await waitFor(() => expect(screen.getAllByRole("button", { name: /^Approve rule:/ })).toHaveLength(1));
    expect(screen.getByRole("button", { name: "Approve rule: Second pending rule." })).toHaveFocus();
  });

  it("shows an alert when an action fails without mutating local state", async () => {
    const user = userEvent.setup();
    const pending = makeRule({ id: "rule-fail", rev: 1 });
    responder = (method) => {
      if (method === "GET") {
        return { status: 200, body: { project_id: "p-app", proposals: [pending] } };
      }
      return {
        status: 409,
        body: { code: "stale", message: "Rule was updated elsewhere." },
      };
    };

    render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" />);
    await user.click(await screen.findByRole("button", { name: /^Approve rule: Run rustfmt/ }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Rule was updated elsewhere.");
    expect(screen.getByRole("button", { name: /^Approve rule: Run rustfmt/ })).toBeInTheDocument();
  });

  it("draws nothing when the service returns 404 not_found", async () => {
    responder = () => ({ status: 404, body: { code: "not_found", message: "No such route." } });
    const { container } = render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" />);
    await waitFor(() => expect(calls.length).toBe(1));
    expect(container).toBeEmptyDOMElement();
  });

  it("UX-573: restores focus to Project rules heading or empty fallback after keyboard Try again", async () => {
    const user = userEvent.setup();
    const onEmptyRecovery = vi.fn();
    responder = () => ({ status: 500, body: { code: "unreadable", message: "Can’t read rules." } });
    const first = render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" hideWhenEmpty onEmptyRecovery={onEmptyRecovery} />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    responder = () => ({ status: 200, body: { project_id: "p-app", proposals: [makeRule()] } });
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { name: /Project rules · orbyn-engineering/ })).toHaveFocus();
    expect(onEmptyRecovery).not.toHaveBeenCalled();
    first.unmount();

    responder = () => ({ status: 500, body: { code: "unreadable", message: "Can’t read rules." } });
    render(<RuleProposalsInbox project="p-app" name="orbyn-engineering" hideWhenEmpty onEmptyRecovery={onEmptyRecovery} />);
    const retryEmpty = await screen.findByRole("button", { name: "Try again" });
    retryEmpty.focus();
    responder = () => ({ status: 200, body: { project_id: "p-app", proposals: [] } });
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("button", { name: "Try again" })).toBeNull());
    expect(onEmptyRecovery).toHaveBeenCalledTimes(1);
  });
});
