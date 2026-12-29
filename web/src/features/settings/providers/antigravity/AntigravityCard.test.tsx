import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { installMockFetch } from "../../../../test-support";
import { AntigravityCard } from "./AntigravityCard";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function pickMethod(user: ReturnType<typeof userEvent.setup>, label: string) {
  await user.click(screen.getByRole("button", { name: "Auth method" }));
  await user.click(screen.getByRole("option", { name: new RegExp(`^${label}`) }));
}

describe("AntigravityCard", () => {
  it("runs the OAuth sign-in flow, renders safe link, submits code, cancels, and logs out", async () => {
    const user = userEvent.setup();
    const onRefresh = vi.fn();
    render(<AntigravityCard instanceId="antigravity" onRefresh={onRefresh} />);

    expect(await screen.findByRole("button", { name: "Sign in" })).toBeVisible();
    expect(screen.getByText("Signed out")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Sign in" }));
    const link = await screen.findByRole("link", { name: "Open Google sign-in" });
    expect(link).toHaveAttribute("href", "https://accounts.google.com/o/oauth2/v2/auth?client_id=mock");

    const codeInput = screen.getByLabelText("Authorization code or redirect URL");
    const submitBtn = screen.getByRole("button", { name: "Submit" });
    expect(submitBtn).toBeDisabled();

    await user.type(codeInput, "http://localhost:9000/callback?code=abc123");
    expect(submitBtn).toBeEnabled();
    await user.click(submitBtn);

    expect(await screen.findByText("Signed in")).toBeVisible();
    expect(onRefresh).toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Sign out" }));
    expect(await screen.findByText("Signed out")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Sign in" }));
    await screen.findByRole("button", { name: "Cancel" });
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Sign in" })).toBeVisible());
  });

  it("never renders non-http authorization_url as a clickable link", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.startsWith("/api/engines/antigravity/status")) {
        return new Response(
          JSON.stringify({
            instance_id: "antigravity",
            auth_method: "oauth-personal",
            signed_in: false,
            gcp_project: null,
            gcp_location: null,
            gemini_key_saved: false,
            vertex_key_saved: false,
            auth_flow: { phase: "waiting", authorization_url: "javascript:alert(1)", message: "Waiting" },
            runtime: { installed: false, source: "none", version: null, path: null, managed_installed: false, managed_version: null },
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return baseFetch(input, init);
    });

    render(<AntigravityCard instanceId="antigravity" />);
    expect(await screen.findByLabelText("Authorization code or redirect URL")).toBeVisible();
    expect(screen.queryByRole("link", { name: "Open Google sign-in" })).toBeNull();
  });

  it("polls status while auth flow is active and stops after succeeding", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let statusCalls = 0;
    const onRefresh = vi.fn();
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.startsWith("/api/engines/antigravity/status")) {
        statusCalls += 1;
        const done = statusCalls >= 2;
        return new Response(
          JSON.stringify({
            instance_id: "antigravity",
            auth_method: "oauth-personal",
            signed_in: done,
            gcp_project: null,
            gcp_location: null,
            gemini_key_saved: false,
            vertex_key_saved: false,
            auth_flow: { phase: done ? "succeeded" : "waiting", authorization_url: null, message: null },
            runtime: { installed: false, source: "none", version: null, path: null, managed_installed: false, managed_version: null },
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return baseFetch(input, init);
    });

    render(<AntigravityCard instanceId="antigravity" onRefresh={onRefresh} />);
    await waitFor(() => expect(statusCalls).toBe(1));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1600);
    });
    await waitFor(() => expect(statusCalls).toBe(2));
    expect(screen.getByText("Signed in")).toBeVisible();
    expect(onRefresh).toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(3200);
    });
    expect(statusCalls).toBe(2);
  });

  it("keeps polling across consecutive waiting ticks until succeeded and stops", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let statusCalls = 0;
    const onRefresh = vi.fn();
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.startsWith("/api/engines/antigravity/status")) {
        statusCalls += 1;
        // Call 1: initial load ("waiting"), Calls 2-3: poll ticks ("waiting"), Call 4: poll tick ("succeeded")
        const done = statusCalls >= 4;
        return new Response(
          JSON.stringify({
            instance_id: "antigravity",
            auth_method: "oauth-personal",
            signed_in: done,
            gcp_project: null,
            gcp_location: null,
            gemini_key_saved: false,
            vertex_key_saved: false,
            auth_flow: { phase: done ? "succeeded" : "waiting", authorization_url: null, message: null },
            runtime: { installed: false, source: "none", version: null, path: null, managed_installed: false, managed_version: null },
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return baseFetch(input, init);
    });

    render(<AntigravityCard instanceId="antigravity" onRefresh={onRefresh} />);
    await waitFor(() => expect(statusCalls).toBe(1));
    expect(onRefresh).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1500);
    });
    await waitFor(() => expect(statusCalls).toBe(2));
    expect(onRefresh).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1500);
    });
    await waitFor(() => expect(statusCalls).toBe(3));
    expect(onRefresh).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1500);
    });
    await waitFor(() => expect(statusCalls).toBe(4));
    expect(screen.getByText("Signed in")).toBeVisible();
    expect(onRefresh).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(4500);
    });
    expect(statusCalls).toBe(4);
  });

  it("passes custom instance_id on runtime install and remove", async () => {
    const user = userEvent.setup();
    const calls: Array<{ method: string; url: string }> = [];
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = (init?.method ?? "GET").toUpperCase();
      calls.push({ method, url });
      return baseFetch(input, init);
    });

    render(<AntigravityCard instanceId="antigravity-work" />);
    expect(await screen.findByText("Not installed")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Install managed Antigravity runtime" }));
    expect(await screen.findByText("Managed runtime", { selector: ".native-status-pill-label" })).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Remove managed runtime" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove managed Antigravity runtime?" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.getByText("Not installed")).toBeVisible());

    expect(calls).toContainEqual({ method: "POST", url: "/api/engines/antigravity/runtime/install?instance_id=antigravity-work" });
    expect(calls).toContainEqual({ method: "DELETE", url: "/api/engines/antigravity/runtime?instance_id=antigravity-work" });
  });

  it("supports Gemini Enterprise, Gemini API key, and Vertex AI / Agent Platform config", async () => {
    const user = userEvent.setup();
    render(<AntigravityCard instanceId="antigravity" />);
    await screen.findByRole("button", { name: "Auth method" });

    // Gemini Enterprise
    await pickMethod(user, "Gemini Enterprise");
    await user.type(screen.getByLabelText("GCP project"), "acme-ai-prod");
    await user.type(screen.getByLabelText("GCP location"), "us-central1");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.getByLabelText("GCP project")).toHaveValue("acme-ai-prod"));
    expect(screen.getByLabelText("GCP location")).toHaveValue("us-central1");

    // Gemini API key (write-only input cleared on save, Clear key removes saved flag)
    await pickMethod(user, "Gemini API key");
    const geminiInput = screen.getByLabelText("Gemini API key");
    expect(geminiInput).toHaveAttribute("type", "password");
    await user.type(geminiInput, "AIzaSy-secret-key");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.getByText("Saved")).toBeVisible());
    expect(screen.getByLabelText("Gemini API key")).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Clear key" }));
    await waitFor(() => expect(screen.getByText("Not saved")).toBeVisible());

    // Vertex AI / Agent Platform
    await pickMethod(user, "Vertex AI / Agent Platform");
    expect(screen.getByLabelText("Vertex AI API key")).toHaveAttribute("type", "password");
    expect(screen.getByLabelText("GCP project")).toBeVisible();
    await user.type(screen.getByLabelText("Vertex AI API key"), "vertex-secret");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.getByText("Saved")).toBeVisible());
    expect(screen.getByLabelText("Vertex AI API key")).toHaveValue("");
  });

  it("installs and removes the managed runtime fallback and shows PATH source", async () => {
    const user = userEvent.setup();
    render(<AntigravityCard instanceId="antigravity" />);

    expect(await screen.findByText("Not installed")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Install managed Antigravity runtime" }));
    expect(await screen.findByText("Managed runtime", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Install managed Antigravity runtime" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Remove managed runtime" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove managed Antigravity runtime?" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.getByText("Not installed")).toBeVisible());
  });

  it("shows PATH runtime source and fallback install button", async () => {
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.startsWith("/api/engines/antigravity/status")) {
        return new Response(
          JSON.stringify({
            instance_id: "antigravity",
            auth_method: "oauth-personal",
            signed_in: true,
            gcp_project: null,
            gcp_location: null,
            gemini_key_saved: false,
            vertex_key_saved: false,
            auth_flow: { phase: "idle", authorization_url: null, message: null },
            runtime: { installed: true, source: "path", version: "1.2.3", path: "/usr/local/bin/antigravity", managed_installed: false, managed_version: null },
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return baseFetch(input, init);
    });
    render(<AntigravityCard instanceId="antigravity" />);
    expect(await screen.findByText("PATH")).toBeVisible();
    expect(screen.getByText("1.2.3 · /usr/local/bin/antigravity")).toBeVisible();
    expect(screen.getByRole("button", { name: "Install managed Antigravity runtime" })).toBeVisible();
  });

  it("shows error banner and retries when status read fails", async () => {
    const user = userEvent.setup();
    mock.fail("/api/engines/antigravity/status", 1, 503, "unavailable", "Service down.", "GET");
    render(<AntigravityCard instanceId="antigravity" />);

    expect(await screen.findByRole("alert")).toHaveTextContent("Service down.");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: "Sign in" })).toBeVisible();
  });

  it("UX-552: cancelling from waiting restores focus to Sign in, announces status only after cancel, and respects focus moves", async () => {
    const user = userEvent.setup();
    let cancelled = true;
    let gate: Promise<void> | null = null;
    const baseFetch = globalThis.fetch;
    const statusJson = () => new Response(JSON.stringify({
      instance_id: "antigravity", auth_method: "oauth-personal", signed_in: false,
      gcp_project: null, gcp_location: null, gemini_key_saved: false, vertex_key_saved: false,
      auth_flow: { phase: cancelled ? "cancelled" : "waiting", authorization_url: null, message: cancelled ? "Sign-in cancelled." : null },
      runtime: { installed: true, source: "managed", version: "1.0", path: null, managed_installed: true, managed_version: "1.0" },
    }), { status: 200, headers: { "Content-Type": "application/json" } });

    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.startsWith("/api/engines/antigravity/auth/cancel")) { if (gate) await gate; cancelled = true; }
      if (url.startsWith("/api/engines/antigravity/status") || url.startsWith("/api/engines/antigravity/auth/cancel")) return statusJson();
      return baseFetch(input, init);
    });

    // Persisted cancelled phase on initial mount must not announce a live status banner.
    const initial = render(<AntigravityCard instanceId="antigravity" />);
    await screen.findByRole("button", { name: "Sign in" });
    expect(screen.queryByRole("status")).toBeNull();
    initial.unmount();

    cancelled = false;
    const active = render(<AntigravityCard instanceId="antigravity" />);
    const cancel = await screen.findByRole("button", { name: "Cancel" });
    cancel.focus();
    await user.keyboard("{Enter}");
    const signIn = await screen.findByRole("button", { name: "Sign in" });
    await waitFor(() => expect(signIn).toHaveFocus());
    expect(screen.getByRole("status")).toHaveTextContent("Sign-in cancelled.");
    active.unmount();

    cancelled = false;
    let finishCancel!: () => void;
    gate = new Promise<void>((resolve) => { finishCancel = resolve; });
    render(<><button type="button">Outside control</button><AntigravityCard instanceId="antigravity" /></>);
    const cancelAgain = await screen.findByRole("button", { name: "Cancel" });
    cancelAgain.focus();
    const press = user.keyboard("{Enter}");
    await waitFor(() => expect(cancelAgain).toBeDisabled());
    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    finishCancel();
    await press;
    await screen.findByRole("button", { name: "Sign in" });
    expect(outside).toHaveFocus();
  });
});
