import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { AgUiEvent, Thread, WireThreadEvent } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../../product/timeline/projection";
import { clearInitialThreadModes } from "../../crew/useComposerCrew";
import { ThreadErrorBanner } from "../ThreadBanners";

const wire = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t",
  run_id: "r",
  ts: "2026-11-01T00:00:00Z",
  event,
});

const prompt = [
  wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Find out why login sends people back to /home." }),
  wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
];

const failed: Thread = {
  id: "t",
  project_id: "p",
  title: "Failed",
  engine: "codex",
  model: null,
  cwd: "/fixture",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: "failed",
  created_at: "",
  updated_at: "",
  lifecycle: {
    pinned_at: null,
    archived_at: null,
    settled_at: null,
    snoozed_until: null,
    unread: false,
    auto_settle: null,
    position: 0,
    parent_thread_id: null,
    relation: null,
    permission_mode: "supervised",
  },
};

describe("Provider error attribution, bundled recovery, and attachment-preserving retry", () => {
  const deepseekMsg = "Check your API key in DeepSeek → Connections, then retry.";

  afterEach(() => {
    vi.restoreAllMocks();
    window.location.hash = "";
    useUi.setState({ toasts: [] });
    useConnection.setState({ crewPreview: false });
    useWorkspace.setState({ engines: { data: null, error: null, loading: false } });
    clearInitialThreadModes();
  });

  it("offers Open provider settings and attachment-preserving Retry for bundled DeepSeek sign-in failures without auto-retrying", async () => {
    const user = userEvent.setup();
    const start = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
    useWorkspace.setState({
      engines: {
        data: [{ id: "deepseek", name: "DeepSeek", installed: true, capabilities: {} }] as never,
        error: null,
        loading: false,
      },
    });
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          wire(1, {
            type: "CUSTOM",
            name: "user.attachments",
            value: {
              attachments: [
                { id: "att-1", name: "spec.md", mime: "text/markdown", size: 120 },
                { id: "att-2", name: "screen.png", mime: "image/png", size: 420 },
              ],
            },
          }),
          wire(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
          wire(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Find out why login sends people back to /home." }),
          wire(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
          wire(8, {
            type: "CUSTOM",
            name: "engine.sign_in_required",
            value: { command: null, engine: "deepseek", bundled: true },
          }),
          wire(9, { type: "RUN_ERROR", message: "DeepSeek isn't connected. Open connection settings to sign in or check your API key, then try again.", code: "engine_failed" }),
        ]),
      },
    });

    render(<ThreadErrorBanner thread={{ ...failed, engine: "deepseek" }} />);
    expect(start).not.toHaveBeenCalled();
    expect(screen.getByRole("alert")).toHaveTextContent(deepseekMsg);
    expect(screen.getByText(deepseekMsg)).toBeVisible();
    const settingsBtn = screen.getByRole("button", { name: "Open provider settings" });
    expect(settingsBtn).toBeVisible();

    await user.click(settingsBtn);
    expect(window.location.hash).toBe("#/settings/providers");

    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(start).toHaveBeenCalledExactlyOnceWith(
      "t",
      "Find out why login sends people back to /home.",
      ["att-1", "att-2"],
    );
  });

  it("attributes the failure to the failed engine even after the user switches the composer engine", () => {
    useWorkspace.setState({
      engines: {
        data: [
          { id: "deepseek", name: "DeepSeek", installed: true, capabilities: {} },
          { id: "claude", name: "Claude Code", installed: true, capabilities: {} },
        ] as never,
        error: null,
        loading: false,
      },
    });
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          ...prompt,
          wire(8, {
            type: "CUSTOM",
            name: "engine.sign_in_required",
            value: { command: null, engine: "deepseek", bundled: true },
          }),
          wire(9, {
            type: "RUN_ERROR",
            message: deepseekMsg,
            code: "engine_unavailable",
          }),
        ]),
      },
    });

    // Thread engine was switched to Claude Code after DeepSeek failed.
    render(<ThreadErrorBanner thread={{ ...failed, engine: "claude" }} />);
    expect(screen.getByText(`DeepSeek failed: ${deepseekMsg}`)).toBeVisible();
    expect(screen.getByRole("button", { name: "Open provider settings" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  });

  it("handles external CLI sign-in failures with command vs Open provider settings and clears on recovery", async () => {
    const user = userEvent.setup();
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          ...prompt,
          wire(8, {
            type: "CUSTOM",
            name: "engine.sign_in_required",
            value: { command: "claude auth login", engine: "claude", bundled: false },
          }),
          wire(9, {
            type: "RUN_ERROR",
            message: "This engine is not signed in. Run `claude auth login`, then try again.",
            code: "engine_failed",
          }),
        ]),
      },
    });

    const view = render(<ThreadErrorBanner thread={{ ...failed, engine: "claude" }} />);
    expect(screen.getByText(/claude auth login/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Open connection settings" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Open provider settings" })).toBeNull();

    // External CLI with no sign-in command offers Open provider settings.
    act(() => {
      useThreadLogs.setState({
        logs: {
          t: applyEvents("t", emptyLog, [
            ...prompt,
            wire(8, {
              type: "CUSTOM",
              name: "engine.sign_in_required",
              value: { command: null, engine: "fx", bundled: false },
            }),
            wire(9, {
              type: "RUN_ERROR",
              message: "This engine is not signed in. Sign in through its own CLI, then try again.",
              code: "engine_failed",
            }),
          ]),
        },
      });
    });
    view.rerender(<ThreadErrorBanner thread={{ ...failed, engine: "fx" }} />);
    const providerBtn = screen.getByRole("button", { name: "Open provider settings" });
    await user.click(providerBtn);
    expect(window.location.hash).toBe("#/settings/providers");

    // Recovered state: last_run_state becomes completed -> banner disappears.
    view.rerender(<ThreadErrorBanner thread={{ ...failed, engine: "fx", last_run_state: "completed" }} />);
    expect(screen.queryByRole("button", { name: "Open provider settings" })).toBeNull();
  });

  it("preserves attachments on Resend for transient network failures", async () => {
    const user = userEvent.setup();
    const start = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          wire(1, {
            type: "CUSTOM",
            name: "user.attachments",
            value: { attachments: [{ id: "att-net", name: "log.txt", mime: "text/plain", size: 50 }] },
          }),
          wire(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
          wire(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Find out why login sends people back to /home." }),
          wire(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
          wire(9, {
            type: "RUN_ERROR",
            message: "Could not reach the model provider (connection refused). Check your connection and send your message again.",
            code: "engine_failed",
          }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={failed} />);
    await user.click(screen.getByRole("button", { name: "Resend" }));
    expect(start).toHaveBeenCalledExactlyOnceWith(
      "t",
      "Find out why login sends people back to /home.",
      ["att-net"],
    );
  });

  it("treats pre-3a legacy sign-in payloads ({ command: null }) on a deepseek thread as bundled recovery", () => {
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          ...prompt,
          wire(8, { type: "CUSTOM", name: "engine.sign_in_required", value: { command: null } }),
          wire(9, {
            type: "RUN_ERROR",
            message: "This engine is not signed in. Sign in through its own CLI, then try again.",
            code: "engine_failed",
          }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={{ ...failed, engine: "deepseek" }} />);
    expect(screen.getByRole("alert")).toHaveTextContent(deepseekMsg);
    expect(screen.getByRole("button", { name: "Open provider settings" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Open connection settings" })).toBeNull();
  });

  it("does not infer DeepSeek from a bundled flag when a different provider failed", () => {
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          ...prompt,
          wire(8, { type: "CUSTOM", name: "engine.sign_in_required", value: {
            command: null, engine: "opencode", bundled: true,
          } }),
          wire(9, { type: "RUN_ERROR", message: "This engine is not signed in. Sign in through its own CLI, then try again.", code: "engine_failed" }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={{ ...failed, engine: "deepseek" }} />);
    expect(screen.getByRole("alert")).toHaveTextContent("OpenCode failed");
    expect(screen.getByRole("alert")).not.toHaveTextContent(deepseekMsg);
    expect(screen.getByRole("button", { name: "Open provider settings" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Open connection settings" })).toBeNull();
  });

  it("replaces stale CLI login guidance for a named DeepSeek account", () => {
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          ...prompt,
          wire(8, { type: "CUSTOM", name: "engine.sign_in_required", value: {
            command: "dsh login", engine: "deepseek:work", bundled: false,
          } }),
          wire(9, { type: "RUN_ERROR", message: "This engine is not signed in. Run `dsh login`, then try again.", code: "engine_failed" }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={{ ...failed, engine: "deepseek:work" }} />);
    expect(screen.getByRole("alert")).toHaveTextContent(deepseekMsg);
    expect(screen.getByRole("alert")).not.toHaveTextContent("dsh login");
    expect(screen.getByRole("button", { name: "Open provider settings" })).toBeVisible();
  });

  it.each([
    'no API key for provider route "deepseek-official"',
    "missing api key for DeepSeek",
    "provider failed with missing_credential",
  ])("matches raw dsh auth failure (%s) as bundled DeepSeek recovery with Open provider settings", (rawMessage) => {
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          ...prompt,
          wire(9, {
            type: "RUN_ERROR",
            message: rawMessage,
            code: "engine_failed",
          }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={{ ...failed, engine: "deepseek" }} />);
    expect(screen.getByRole("alert")).toHaveTextContent(rawMessage);
    expect(screen.getByRole("button", { name: "Open provider settings" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Open connection settings" })).toBeNull();
  });
});
