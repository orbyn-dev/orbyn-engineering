import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClaudeResetCredits } from "./ClaudeResetCredits";
import { LimitsView } from "../UsageLimits";
import { engine, limitsOf } from "./fakeUsageServer";

interface RecordedRequest {
  method: string;
  url: string;
  body: unknown;
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

describe("ClaudeResetCredits", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("lists available reset credits, reuses request_id on retryable failure, and completes on reset outcome", async () => {
    const user = userEvent.setup();
    const onRedeemed = vi.fn();
    const requests: RecordedRequest[] = [];
    let available = 2;
    let redeemAttempts = 0;

    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = (init?.method ?? "GET").toUpperCase();
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      requests.push({ method, url, body });

      if (method === "GET" && url === "/api/engines/claude/reset-credits") {
        return Promise.resolve(
          jsonResponse({
            available_count: available,
            next_credit_id: available > 0 ? "cedar_ember_5h" : null,
            options: [
              {
                credit_id: "cedar_ember_5h",
                label: "Reset 5-hour window",
                description: "Uses one cedar_ember credit to reset the current window.",
                available_count: available,
              },
            ],
          }),
        );
      }

      if (method === "POST" && url === "/api/engines/claude/reset-credits/redeem") {
        redeemAttempts += 1;
        if (redeemAttempts === 1) {
          return Promise.resolve(
            jsonResponse({
              outcome: "temporary_error",
              retryable: true,
              message: "Temporary upstream timeout. Try again.",
            }),
          );
        }
        available -= 1;
        return Promise.resolve(
          jsonResponse({
            outcome: "reset",
            retryable: false,
            message: "5-hour window reset.",
          }),
        );
      }

      return Promise.resolve(jsonResponse({ message: `Unhandled ${method} ${url}` }, 404));
    });

    render(<ClaudeResetCredits onRedeemed={onRedeemed} />);

    expect(await screen.findByText("Reset 5-hour window")).toBeVisible();
    expect(screen.getByText(/2 available/)).toBeVisible();

    // First attempt returns retryable: true.
    await user.click(screen.getByRole("button", { name: "Redeem" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Temporary upstream timeout. Try again.");
    expect(onRedeemed).not.toHaveBeenCalled();

    // Second attempt retries with the exact same request_id and succeeds.
    await user.click(screen.getByRole("button", { name: "Redeem" }));
    expect(await screen.findByRole("status")).toHaveTextContent("5-hour window reset.");
    await waitFor(() => expect(onRedeemed).toHaveBeenCalledTimes(1));
    expect(await screen.findByText(/1 available/)).toBeVisible();

    const redeemCalls = requests.filter((req) => req.url.endsWith("/reset-credits/redeem"));
    expect(redeemCalls).toHaveLength(2);
    const firstBody = redeemCalls[0]?.body as { credit_id: string; request_id: string };
    const secondBody = redeemCalls[1]?.body as { credit_id: string; request_id: string };
    expect(firstBody.credit_id).toBe("cedar_ember_5h");
    expect(firstBody.request_id).toBeTruthy();
    expect(secondBody.request_id).toBe(firstBody.request_id);
  });

  it("renders nothing when no reset credits are available", async () => {
    vi.stubGlobal("fetch", () =>
      Promise.resolve(
        jsonResponse({
          available_count: 0,
          options: [],
        }),
      ),
    );

    const { container } = render(<ClaudeResetCredits />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });

  it("mounts inside LimitsView even when Claude has no reported windows and is collapsed under Other providers", async () => {
    vi.stubGlobal("fetch", (input: RequestInfo | URL) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url === "/api/engines/claude/reset-credits") {
        return Promise.resolve(
          jsonResponse({
            available_count: 1,
            next_credit_id: "cedar_ember_5h",
            options: [{ credit_id: "cedar_ember_5h", label: "Reset 5-hour window", description: "Reset current window.", available_count: 1 }],
          }),
        );
      }
      return Promise.resolve(jsonResponse({}, 404));
    });

    render(
      <LimitsView
        data={limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] }])}
        nameOf={() => "Claude Code"}
        engines={[engine("claude", "Claude Code")]}
      />,
    );

    expect(await screen.findByText("Reset 5-hour window")).toBeVisible();
    expect(screen.getByText("Other providers").closest("details")).not.toHaveAttribute("open");
  });

  it("keeps redeem feedback visible even if the post-redeem reload fails", async () => {
    let getCount = 0;
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      if (method === "GET" && url === "/api/engines/claude/reset-credits") {
        getCount += 1;
        if (getCount === 1) {
          return Promise.resolve(
            jsonResponse({
              available_count: 1,
              next_credit_id: "cedar_ember_5h",
              options: [{ credit_id: "cedar_ember_5h", label: "Reset 5-hour window", description: "Reset current window.", available_count: 1 }],
            }),
          );
        }
        return Promise.reject(new Error("transient network failure"));
      }
      if (method === "POST" && url === "/api/engines/claude/reset-credits/redeem") {
        return Promise.resolve(jsonResponse({ outcome: "reset", retryable: false, message: "Usage window reset." }));
      }
      return Promise.resolve(jsonResponse({}, 404));
    });

    const user = userEvent.setup();
    render(<ClaudeResetCredits />);
    await user.click(await screen.findByRole("button", { name: "Redeem" }));
    expect(await screen.findByText("Usage window reset.")).toBeVisible();
    await waitFor(() => expect(getCount).toBe(2));
    await waitFor(() => expect(screen.queryByText("Reset 5-hour window")).toBeNull());
    expect(screen.getByText("Usage window reset.")).toBeVisible();
  });
});
