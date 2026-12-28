import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ClaudeRouterTokenRow } from "./ClaudeRouterTokenRow";
import { ClaudeSignInPanel } from "./ClaudeSignInPanel";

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

describe("ClaudeSignInPanel & ClaudeRouterTokenRow", () => {
  let requests: RecordedRequest[];
  let openSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    requests = [];
    openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  function stubApi(handler: (req: RecordedRequest) => Response | Promise<Response>) {
    vi.stubGlobal("fetch", (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = (init?.method ?? "GET").toUpperCase();
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      const req: RecordedRequest = { method, url, body };
      requests.push(req);
      return Promise.resolve(handler(req));
    });
  }

  it("selects an auth method via NativeSelect and completes a local browser sign-in flow", async () => {
    const user = userEvent.setup();
    const onChanged = vi.fn();
    let statusCalls = 0;

    stubApi((req) => {
      if (req.method === "POST" && req.url === "/api/engines/claude/auth/login") {
        return jsonResponse({
          flow_id: "flow-browser-1",
          url: "https://console.anthropic.com/oauth/start",
          accepts_code: false,
          state: "waiting_browser",
        });
      }
      if (req.method === "GET" && req.url === "/api/engines/claude/auth/status?flow_id=flow-browser-1") {
        statusCalls += 1;
        return jsonResponse(
          statusCalls === 1
            ? {
                flow_id: "flow-browser-1",
                state: "waiting_browser",
                url: "https://console.anthropic.com/oauth/start",
                accepts_code: false,
                error: null,
              }
            : {
                flow_id: "flow-browser-1",
                state: "signed_in",
                url: null,
                accepts_code: false,
                error: null,
              },
        );
      }
      return jsonResponse({ message: `Unhandled ${req.method} ${req.url}` }, 404);
    });

    render(<ClaudeSignInPanel engineId="claude" signedIn={false} onChanged={onChanged} pollIntervalMs={15} />);

    // Open NativeSelect and choose Anthropic Console.
    const trigger = screen.getByRole("button", { name: "Sign-in method" });
    expect(trigger).toHaveTextContent("Claude subscription");
    await user.click(trigger);
    await user.click(screen.getByRole("option", { name: "Anthropic Console" }));
    expect(trigger).toHaveTextContent("Anthropic Console");

    await user.click(screen.getByRole("button", { name: "Sign in" }));

    expect(openSpy).toHaveBeenCalledWith(
      "https://console.anthropic.com/oauth/start",
      "_blank",
      "noopener,noreferrer",
    );
    expect(await screen.findByRole("link", { name: /Open sign-in page/ })).toHaveAttribute(
      "href",
      "https://console.anthropic.com/oauth/start",
    );

    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(requests[0]).toEqual({
      method: "POST",
      url: "/api/engines/claude/auth/login",
      body: { method: "console" },
    });
  });

  it("handles the remote one-time code paste flow and supports cancelling", async () => {
    const user = userEvent.setup();
    const onChanged = vi.fn();
    let codeSubmitted = false;

    stubApi((req) => {
      if (req.method === "POST" && req.url === "/api/engines/claude_work/auth/login") {
        return jsonResponse({
          flow_id: "flow-remote-1",
          url: "https://claude.ai/oauth/remote",
          accepts_code: true,
          state: "waiting_code",
        });
      }
      if (req.method === "POST" && req.url === "/api/engines/claude_work/auth/code") {
        codeSubmitted = true;
        return jsonResponse({ ok: true });
      }
      if (req.method === "GET" && req.url === "/api/engines/claude_work/auth/status?flow_id=flow-remote-1") {
        return jsonResponse(
          codeSubmitted
            ? {
                flow_id: "flow-remote-1",
                state: "signed_in",
                url: null,
                accepts_code: false,
                error: null,
              }
            : {
                flow_id: "flow-remote-1",
                state: "waiting_code",
                url: "https://claude.ai/oauth/remote",
                accepts_code: true,
                error: null,
              },
        );
      }
      return jsonResponse({ message: `Unhandled ${req.method} ${req.url}` }, 404);
    });

    render(<ClaudeSignInPanel engineId="claude_work" signedIn={false} onChanged={onChanged} pollIntervalMs={20} />);

    await user.click(screen.getByRole("button", { name: "Sign in" }));
    const codeInput = await screen.findByRole("textbox", { name: "One-time code" });
    await user.type(codeInput, "OTC-123456");
    await user.click(screen.getByRole("button", { name: "Submit code" }));

    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(requests).toContainEqual({
      method: "POST",
      url: "/api/engines/claude_work/auth/code",
      body: { flow_id: "flow-remote-1", code: "OTC-123456" },
    });
  });

  it("cancels an active flow and signs out when already signed in", async () => {
    const user = userEvent.setup();
    const onChanged = vi.fn();

    stubApi((req) => {
      if (req.method === "POST" && req.url === "/api/engines/claude/auth/login") {
        return jsonResponse({
          flow_id: "flow-cancel-1",
          url: null,
          accepts_code: true,
          state: "waiting_code",
        });
      }
      if (req.method === "GET" && req.url === "/api/engines/claude/auth/status?flow_id=flow-cancel-1") {
        return jsonResponse({
          flow_id: "flow-cancel-1",
          state: "waiting_code",
          url: null,
          accepts_code: true,
          error: null,
        });
      }
      if (req.method === "POST" && req.url === "/api/engines/claude/auth/cancel") {
        return jsonResponse({ ok: true });
      }
      if (req.method === "POST" && req.url === "/api/engines/claude/auth/logout") {
        return jsonResponse({ ok: true });
      }
      return jsonResponse({ message: `Unhandled ${req.method} ${req.url}` }, 404);
    });

    render(<ClaudeSignInPanel engineId="claude" signedIn={true} onChanged={onChanged} pollIntervalMs={50} />);

    await user.click(screen.getByRole("button", { name: "Sign in" }));
    const cancel = await screen.findByRole("button", { name: "Cancel" });
    cancel.focus();
    await user.keyboard("{Enter}");
    expect(requests).toContainEqual({
      method: "POST",
      url: "/api/engines/claude/auth/cancel",
      body: { flow_id: "flow-cancel-1" },
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "Sign in" })).toHaveFocus());
    expect(screen.getByRole("status")).toHaveTextContent("Sign-in cancelled.");

    await user.click(screen.getByRole("button", { name: "Sign out" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(requests).toContainEqual({
      method: "POST",
      url: "/api/engines/claude/auth/logout",
      body: undefined,
    });
  });

  it("saves and clears the Claude router auth token via keychain endpoints", async () => {
    const user = userEvent.setup();
    let saved = false;

    stubApi((req) => {
      if (req.method === "GET" && req.url === "/api/engines/claude/router-token") {
        return jsonResponse({ saved });
      }
      if (req.method === "PUT" && req.url === "/api/engines/claude/router-token") {
        saved = true;
        return jsonResponse({ saved: true });
      }
      if (req.method === "DELETE" && req.url === "/api/engines/claude/router-token") {
        saved = false;
        return jsonResponse({ saved: false });
      }
      return jsonResponse({ message: `Unhandled ${req.method} ${req.url}` }, 404);
    });

    render(<ClaudeRouterTokenRow engineId="claude" />);

    expect(await screen.findByText("Not set")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Set token" }));

    const input = screen.getByLabelText("Router auth token");
    await user.type(input, "sk-router-secret-token");
    await user.click(screen.getByRole("button", { name: "Save token" }));

    expect(await screen.findByText("Saved in keychain")).toBeVisible();
    expect(screen.queryByDisplayValue("sk-router-secret-token")).toBeNull();
    expect(requests).toContainEqual({
      method: "PUT",
      url: "/api/engines/claude/router-token",
      body: { token: "sk-router-secret-token" },
    });

    await user.click(screen.getByRole("button", { name: "Clear token" }));
    expect(await screen.findByText("Not set")).toBeVisible();
    expect(requests).toContainEqual({
      method: "DELETE",
      url: "/api/engines/claude/router-token",
      body: undefined,
    });
  });

  it("ClaudeRouterTokenRow surfaces keychain status read failures instead of faking Not set", async () => {
    const user = userEvent.setup();
    stubApi((req) => {
      if (req.method === "GET" && req.url === "/api/engines/claude/router-token") {
        return jsonResponse({ code: "keychain_unavailable", message: "OS keychain is unavailable." }, 503);
      }
      return jsonResponse({ message: `Unhandled ${req.method} ${req.url}` }, 404);
    });

    render(<ClaudeRouterTokenRow engineId="claude" />);

    expect(await screen.findByRole("alert")).toHaveTextContent("OS keychain is unavailable.");
    expect(screen.getByText("Status unavailable")).toBeVisible();
    expect(screen.queryByText("Not set")).toBeNull();

    // Opening and cancelling the token editor must keep the pill on Status unavailable, never Checking….
    await user.click(screen.getByRole("button", { name: "Set token" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByText("Status unavailable")).toBeVisible();
    expect(screen.queryByText("Checking…")).toBeNull();
  });
});
