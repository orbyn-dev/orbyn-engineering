import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { EngineStatus, EngineTools } from "../../../../api/types";
import type { CodexAuthStatus } from "../../../../generated/CodexAuthStatus";
import type { CodexManagedRuntimeStatus } from "../../../../generated/CodexManagedRuntimeStatus";
import type { CodexMcpOauthResponse } from "../../../../generated/CodexMcpOauthResponse";
import { CodexCard } from "./CodexCard";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function stubEngine(overrides: Partial<EngineStatus> = {}): EngineStatus {
  return {
    id: "codex",
    name: "Codex",
    tier: "native",
    capabilities: {
      streaming: true,
      approvals: true,
      resume: true,
      mcp: true,
      sandbox: true,
      managed: true,
      skill_delivery: [],
      goal_control: true,
      decline_feedback: false,
      permission_modes: ["supervised", "auto"],
      background_tasks: false,
      stop_task: false,
      steer: true,
      fork: false,
      revert: false,
    },
    installed: true,
    path: "/usr/local/bin/codex",
    version: "0.166.0",
    auth: "logged_out",
    installer: "npm",
    latest: null,
    support: "tested",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
    ...overrides,
  };
}

function authStatus(overrides: Partial<CodexAuthStatus> = {}): CodexAuthStatus {
  return {
    engine: "codex",
    flow_id: null,
    phase: "idle",
    method: null,
    auth_url: null,
    user_code: null,
    account: null,
    plan: null,
    message: null,
    shadow_home: false,
    managed: {
      source: "system",
      installed_version: "0.166.0",
      available_version: null,
      executable_path: "/usr/local/bin/codex",
      phase: "ready",
      message: null,
    },
    ...overrides,
  };
}

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

it("starts ChatGPT browser sign-in, polls until succeeded, and supports cancel", async () => {
  const user = userEvent.setup();
  const onChanged = vi.fn();
  const calls: Array<{ method: string; path: string; body?: unknown }> = [];
  let statusQueue: CodexAuthStatus[] = [
    authStatus({ phase: "idle" }),
  ];

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
      calls.push({ method, path: input, body });
      if (method === "GET" && input === "/api/engines/codex/codex-auth") {
        const next = statusQueue.length > 1 ? statusQueue.shift()! : statusQueue[0]!;
        return json(next);
      }
      if (method === "GET" && input === "/api/engines/codex/tools") {
        return json({ engine: "codex", source: "check", groups: [], not_reported: [], reported: true, incomplete: false } satisfies EngineTools);
      }
      if (method === "POST" && input === "/api/engines/codex/codex-auth/start") {
        return json(
          authStatus({
            flow_id: "flow-1",
            phase: "waiting",
            method: "chatgpt",
            auth_url: "https://auth.openai.com/authorize?flow=1",
          }),
        );
      }
      if (method === "POST" && input === "/api/engines/codex/codex-auth/cancel") {
        return json(authStatus({ phase: "cancelled", method: "chatgpt", message: "Cancelled." }));
      }
      return json({ code: "not_found", message: "missing" }, 404);
    }),
  );

  render(<CodexCard engine={stubEngine()} onChanged={onChanged} />);

  await user.click(await screen.findByRole("button", { name: "Sign in with ChatGPT" }));
  const link = await screen.findByRole("link", { name: "Open ChatGPT sign-in" });
  expect(link).toHaveAttribute("href", "https://auth.openai.com/authorize?flow=1");
  expect(link).toHaveAttribute("target", "_blank");
  expect(link).toHaveAttribute("rel", "noreferrer");

  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("link", { name: "Open ChatGPT sign-in" })).toBeNull());
  expect(calls).toContainEqual({ method: "POST", path: "/api/engines/codex/codex-auth/cancel", body: undefined });
  expect(onChanged).not.toHaveBeenCalled();
  await waitFor(() => expect(screen.getByRole("button", { name: "Sign in with ChatGPT" })).toHaveFocus());
  expect(screen.getByRole("status")).toHaveTextContent("Sign-in cancelled.");

  // Now verify polling transitions to succeeded and triggers onChanged.
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  statusQueue = [
    authStatus({
      flow_id: "flow-2",
      phase: "succeeded",
      method: "chatgpt",
      account: "user@example.com",
      plan: "Plus",
    }),
  ];
  await act(async () => {
    screen.getByRole("button", { name: "Sign in with ChatGPT" }).click();
    await Promise.resolve();
  });
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1600);
  });
  expect(onChanged).toHaveBeenCalledTimes(1);
});

it("keeps a new sign-in cancellable when the initial account check arrives late", async () => {
  const user = userEvent.setup();
  let finishCheck!: (value: Response) => void;
  const initialCheck = new Promise<Response>((resolve) => {
    finishCheck = resolve;
  });
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    if (input.endsWith("/codex-auth")) return initialCheck;
    if (input.endsWith("/tools")) return json({ groups: [] });
    if (input.endsWith("/codex-auth/start")) {
      return json(authStatus({ phase: "waiting", flow_id: "new-flow", method: "chatgpt" }));
    }
    if (input.endsWith("/codex-auth/cancel")) return json(authStatus({ phase: "cancelled" }));
    return json({}, 404);
  }));

  render(<CodexCard engine={stubEngine()} />);
  await user.click(screen.getByRole("button", { name: "Sign in with ChatGPT" }));
  expect(await screen.findByRole("button", { name: "Cancel" })).toBeVisible();
  await act(async () => {
    finishCheck(json(authStatus({ phase: "idle" })));
  });
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Cancel" })).toBeNull());
});

it("renders device code challenge with copy action, verification link, and cancel", async () => {
  const user = userEvent.setup();
  const copied = vi.fn(async () => undefined);
  Object.defineProperty(navigator, "clipboard", { value: { writeText: copied }, configurable: true });

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "GET" && input === "/api/engines/codex/codex-auth") {
        return json(authStatus({ phase: "idle" }));
      }
      if (method === "GET" && input === "/api/engines/codex/tools") {
        return json({ engine: "codex", source: "check", groups: [], not_reported: [], reported: true, incomplete: false });
      }
      if (method === "POST" && input === "/api/engines/codex/codex-auth/start") {
        return json(
          authStatus({
            flow_id: "dev-1",
            phase: "waiting",
            method: "device_code",
            user_code: "ABCD-EFGH",
            auth_url: "https://auth.openai.com/device",
          }),
        );
      }
      return json({}, 404);
    }),
  );

  render(<CodexCard engine={stubEngine()} />);
  await user.click(await screen.findByRole("button", { name: "Use device code" }));

  expect(await screen.findByText("ABCD-EFGH")).toBeVisible();
  const link = screen.getByRole("link", { name: "Open verification URL" });
  expect(link).toHaveAttribute("href", "https://auth.openai.com/device");
  expect(screen.getByRole("button", { name: "Cancel" })).toBeVisible();

  await user.click(screen.getByRole("button", { name: "Copy device code" }));
  expect(copied).toHaveBeenCalledWith("ABCD-EFGH");
});

it("submits API key as write-only, clears input immediately, and never renders it", async () => {
  const user = userEvent.setup();
  const sentBodies: unknown[] = [];

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "GET" && input === "/api/engines/codex/codex-auth") {
        return json(authStatus({ phase: "idle" }));
      }
      if (method === "GET" && input === "/api/engines/codex/tools") {
        return json({ engine: "codex", source: "check", groups: [], not_reported: [], reported: true, incomplete: false });
      }
      if (method === "POST" && input === "/api/engines/codex/codex-auth/start") {
        sentBodies.push(JSON.parse(String(init?.body)));
        return json(authStatus({ phase: "succeeded", method: "api_key" }));
      }
      return json({}, 404);
    }),
  );

  const onChanged = vi.fn();
  const { container } = render(<CodexCard engine={stubEngine()} onChanged={onChanged} />);

  const input = (await screen.findByLabelText("OpenAI API key")) as HTMLInputElement;
  expect(input.type).toBe("password");
  await user.type(input, "sk-secret-value-12345");
  await user.click(screen.getByRole("button", { name: "Save API key" }));

  expect(input.value).toBe("");
  expect(sentBodies).toEqual([{ method: "api_key", api_key: "sk-secret-value-12345" }]);
  await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
  expect(container.textContent).not.toContain("sk-secret-value-12345");
});

it("signs out, displays shadow-home badge, handles MCP OAuth, and installs managed Codex", async () => {
  const user = userEvent.setup();
  const onChanged = vi.fn();
  const calls: string[] = [];

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      calls.push(`${method} ${input}`);
      if (method === "GET" && input === "/api/engines/codex-work/codex-auth") {
        return json(
          authStatus({
            engine: "codex-work",
            phase: "succeeded",
            account: "work@acme.com",
            plan: "Pro",
            shadow_home: true,
            managed: {
              source: "available",
              installed_version: null,
              available_version: "0.168.0",
              executable_path: null,
              phase: "available",
              message: "Managed runtime available",
            },
          }),
        );
      }
      if (method === "GET" && input === "/api/engines/codex-work/tools") {
        return json({
          engine: "codex-work",
          source: "check",
          groups: [
            {
              id: "mcp",
              count: 2,
              items: [
                { name: "github", state: "needs_sign_in", reason: "OAuth required" },
                { name: "linear", state: "needs_sign_in" },
              ],
            },
          ],
          not_reported: [],
          reported: true,
          incomplete: false,
        } satisfies EngineTools);
      }
      if (method === "POST" && input === "/api/engines/codex-work/codex-auth/logout") {
        return json(authStatus({ engine: "codex-work", phase: "idle", shadow_home: true }));
      }
      if (method === "POST" && input === "/api/engines/codex-work/codex-auth/mcp-oauth") {
        const body = JSON.parse(String(init?.body)) as { server: string };
        if (body.server === "github") {
          return json({
            server: "github",
            already_connected: false,
            authorization_url: "https://github.com/login/oauth/authorize",
            flow_id: "mcp-1",
            status: "waiting",
          } satisfies CodexMcpOauthResponse);
        }
        return json({
          server: "linear",
          already_connected: true,
          authorization_url: null,
          flow_id: null,
          status: "connected",
        } satisfies CodexMcpOauthResponse);
      }
      if (method === "POST" && input === "/api/engines/codex-work/codex-auth/install-managed") {
        return json({
          source: "managed",
          installed_version: "0.168.0",
          available_version: "0.168.0",
          executable_path: "/orbyn/managed/codex",
          phase: "ready",
          message: "Installed",
        } satisfies CodexManagedRuntimeStatus);
      }
      return json({}, 404);
    }),
  );

  render(
    <CodexCard
      engine={stubEngine({ id: "codex-work", name: "Codex · Work", instance_of: "codex", installed: false, auth: "logged_in" })}
      onChanged={onChanged}
    />,
  );

  expect(await screen.findByText("Isolated account · shares Codex sessions & config")).toBeVisible();
  expect(screen.getByText("Isolated account")).toBeVisible();
  expect(screen.getByText("Signed in as work@acme.com · Pro")).toBeVisible();

  // MCP OAuth sign-in: github returns authorization_url, linear returns already_connected
  const signInButtons = await screen.findAllByRole("button", { name: /^Sign in to / });
  expect(signInButtons).toHaveLength(2);
  await user.click(screen.getByRole("button", { name: "Sign in to github" }));
  const mcpLink = await screen.findByRole("link", { name: "Open MCP sign-in for github" });
  expect(mcpLink).toHaveAttribute("href", "https://github.com/login/oauth/authorize");

  await user.click(screen.getByRole("button", { name: "Sign in to linear" }));
  expect(await screen.findByText("Connected")).toBeVisible();

  // Managed Codex runtime install
  expect(screen.getByText("Managed Codex runtime")).toBeVisible();
  expect(screen.getByText("0.168.0 available")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Install managed Codex" }));
  await waitFor(() => expect(calls).toContain("POST /api/engines/codex-work/codex-auth/install-managed"));
  expect(onChanged).toHaveBeenCalledTimes(1);

  // Sign out
  await user.click(screen.getByRole("button", { name: "Sign out" }));
  await waitFor(() => expect(calls).toContain("POST /api/engines/codex-work/codex-auth/logout"));
  expect(onChanged).toHaveBeenCalledTimes(2);
});

it("keeps polling across identical waiting responses and transient errors until succeeded", async () => {
  const onChanged = vi.fn();
  let authPolls = 0;

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "GET" && input === "/api/engines/codex/codex-auth") {
        authPolls += 1;
        if (authPolls <= 2) {
          return json(
            authStatus({
              flow_id: "flow-same",
              phase: "waiting",
              method: "chatgpt",
              auth_url: "https://auth.openai.com/authorize?flow=same",
            }),
          );
        }
        if (authPolls === 3) {
          throw new Error("temporary network error");
        }
        return json(
          authStatus({
            flow_id: "flow-same",
            phase: "succeeded",
            method: "chatgpt",
            account: "user@example.com",
            plan: "Plus",
          }),
        );
      }
      if (method === "GET" && input === "/api/engines/codex/tools") {
        return json({ engine: "codex", source: "check", groups: [], not_reported: [], reported: true, incomplete: false });
      }
      return json({}, 404);
    }),
  );

  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    render(<CodexCard engine={stubEngine()} onChanged={onChanged} />);

    // Flush initial load fetch microtasks without advancing the 1500ms poll timer.
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByText("Waiting for sign-in to complete…")).toBeVisible();
    expect(authPolls).toBe(1);
    expect(onChanged).not.toHaveBeenCalled();

    // First 1500ms poll returns waiting with the exact same flow_id.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1500);
    });
    expect(authPolls).toBe(2);
    expect(onChanged).not.toHaveBeenCalled();

    // Second 1500ms poll rejects transiently; polling must continue.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1500);
    });
    expect(authPolls).toBe(3);
    expect(onChanged).not.toHaveBeenCalled();

    // Third 1500ms poll transitions to succeeded and notifies onChanged.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1500);
    });
    expect(authPolls).toBe(4);
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Signed in as user@example.com · Plus")).toBeVisible();

    // Terminal phase stops further polling.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(authPolls).toBe(4);
  } finally {
    vi.useRealTimers();
  }
});

it("ignores stale async action updates after switching engine.id or unmounting", async () => {
  const onChanged = vi.fn();
  let resolveLogout!: (value: Response) => void;

  vi.stubGlobal(
    "fetch",
    vi.fn((input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "GET" && input.endsWith("/codex-auth")) {
        const engineId = input.split("/")[3] ?? "codex";
        return Promise.resolve(
          json(
            authStatus({
              engine: engineId,
              phase: "succeeded",
              account: `${engineId}@example.com`,
            }),
          ),
        );
      }
      if (method === "GET" && input.endsWith("/tools")) {
        const engineId = input.split("/")[3] ?? "codex";
        return Promise.resolve(
          json({ engine: engineId, source: "check", groups: [], not_reported: [], reported: true, incomplete: false }),
        );
      }
      if (method === "POST" && input === "/api/engines/codex/codex-auth/logout") {
        return new Promise<Response>((resolve) => {
          resolveLogout = resolve;
        });
      }
      return Promise.resolve(json({}, 404));
    }),
  );

  const { rerender, unmount } = render(
    <CodexCard engine={stubEngine({ id: "codex", auth: "logged_in" })} onChanged={onChanged} />,
  );

  expect(await screen.findByText("Signed in as codex@example.com")).toBeVisible();
  const signOutBtn = screen.getByRole("button", { name: "Sign out" });
  await act(async () => {
    signOutBtn.click();
    await Promise.resolve();
  });

  // Switch engine.id before logout resolves.
  rerender(
    <CodexCard
      engine={stubEngine({ id: "codex-work", name: "Codex · Work", auth: "logged_in" })}
      onChanged={onChanged}
    />,
  );
  expect(await screen.findByText("Signed in as codex-work@example.com")).toBeVisible();

  await act(async () => {
    resolveLogout(json(authStatus({ engine: "codex", phase: "idle" })));
    await Promise.resolve();
    await Promise.resolve();
  });

  // Stale logout response from "codex" must not overwrite "codex-work" or call onChanged.
  expect(screen.getByText("Signed in as codex-work@example.com")).toBeVisible();
  expect(onChanged).not.toHaveBeenCalled();

  unmount();
});
