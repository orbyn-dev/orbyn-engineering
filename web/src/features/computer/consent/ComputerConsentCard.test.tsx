import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { Approval } from "../../../api/types";
import { clockTime } from "../../../lib/format";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ComputerConsentCard } from "./ComputerConsentCard";

const FIGMA_DATA_URL =
  "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI2NCIgaGVpZ2h0PSI2NCI+PC9zdmc+";

const baseApproval: Approval = {
  id: "ap-computer-1",
  thread_id: "t-approval",
  run_id: "r-approval",
  kind: "computer",
  summary: "Click Export in Figma",
  detail: {
    app_id: "figma",
    bundle_or_aumid: "com.figma.Desktop",
    display_name: "Figma",
    icon_data_url: FIGMA_DATA_URL,
    action: "desktop.click",
    target: "Export button",
    args: { app_id: "figma" },
  },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-12-16T10:20:00Z",
};

describe("ComputerConsentCard", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.stubGlobal("__ORBYN_PREVIEWS__", true);
    useConnection.setState(useConnection.getInitialState(), true);
    useWorkspace.setState(useWorkspace.getInitialState(), true);
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("renders app identity, 64x64 data:image icon, bundle tooltip, and redacted action preview", () => {
    const { container } = render(<ComputerConsentCard approval={baseApproval} />);

    expect(screen.getByText("Needs you · Computer Use")).toBeVisible();
    expect(screen.queryByText("Waiting for approval")).toBeNull();
    const appName = screen.getByText("Figma");
    expect(appName).toBeVisible();
    expect(appName).toHaveAttribute("title", "com.figma.Desktop");
    expect(screen.queryByText("com.figma.Desktop")).toBeNull();
    expect(screen.getByText("desktop.click · Export button")).toBeVisible();
    expect(
      screen.queryByText("Protected password managers and system keychains stay blocked."),
    ).toBeNull();

    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img).toHaveAttribute("src", FIGMA_DATA_URL);
    expect(img).toHaveAttribute("width", "64");
    expect(img).toHaveAttribute("height", "64");
  });

  it("rejects non-data:image icon URLs and falls back to monochrome icon", () => {
    const listGrants = vi.spyOn(api, "listComputerGrants").mockResolvedValue([]);
    const { container } = render(
      <ComputerConsentCard
        approval={{
          ...baseApproval,
          detail: {
            app_id: "figma",
            bundle_or_aumid: "com.figma.Desktop",
            display_name: "Figma",
            icon_data_url: "https://untrusted.example/icon.png",
            action: "desktop.click",
            target: "Export button",
          },
        }}
      />,
    );

    expect(container.querySelector("img")).toBeNull();
    expect(listGrants).not.toHaveBeenCalled();
  });

  it("falls back to listComputerGrants when icon_data_url or display_name is missing", async () => {
    vi.spyOn(api, "listComputerGrants").mockResolvedValue([
      {
        app_id: "figma",
        bundle_or_aumid: "com.figma.Desktop",
        display_name: "Figma Desktop",
        icon_data_url: FIGMA_DATA_URL,
        decision: "allow_once",
        updated_at: "2026-12-16T10:20:00Z",
      },
    ]);

    const { container } = render(
      <ComputerConsentCard
        approval={{
          ...baseApproval,
          detail: {
            app_id: "figma",
            action: "desktop.click",
            target: "Export button",
          },
        }}
      />,
    );

    const appName = await screen.findByText("Figma Desktop");
    expect(appName).toBeVisible();
    expect(appName).toHaveAttribute("title", "com.figma.Desktop");
    await waitFor(() => expect(container.querySelector("img")).toHaveAttribute("src", FIGMA_DATA_URL));
  });

  it("handles Reject without creating a grant and records receipt", async () => {
    const user = userEvent.setup();
    const upsert = vi.spyOn(api, "upsertComputerGrant");
    const decide = vi.spyOn(api, "decideApproval").mockResolvedValue({
      ...baseApproval,
      state: "denied",
      decided_by: "you",
      decided_at: "2026-12-16T10:21:00Z",
    });

    render(<ComputerConsentCard approval={baseApproval} />);
    await user.click(screen.getByRole("button", { name: "Reject" }));

    expect(upsert).not.toHaveBeenCalled();
    expect(decide).toHaveBeenCalledExactlyOnceWith("ap-computer-1", false, false);
    expect(useWorkspace.getState().receipts["ap-computer-1"]?.state).toBe("denied");
    expect(await screen.findByText("Declined")).toBeVisible();
  });

  it("handles Allow once by upserting allow_once grant before approving once", async () => {
    const user = userEvent.setup();
    const order: string[] = [];
    const upsert = vi.spyOn(api, "upsertComputerGrant").mockImplementation(async () => {
      order.push("upsert");
      return {
        app_id: "figma",
        bundle_or_aumid: "com.figma.Desktop",
        display_name: "Figma",
        icon_data_url: FIGMA_DATA_URL,
        decision: "allow_once",
        updated_at: "2026-12-16T10:21:00Z",
      };
    });
    const decide = vi.spyOn(api, "decideApproval").mockImplementation(async () => {
      order.push("decide");
      return {
        ...baseApproval,
        state: "allowed",
        decided_by: "you",
        decided_at: "2026-12-16T10:21:00Z",
      };
    });

    render(<ComputerConsentCard approval={baseApproval} />);
    await user.click(screen.getByRole("button", { name: "Allow once" }));

    expect(order).toEqual(["upsert", "decide"]);
    expect(upsert).toHaveBeenCalledExactlyOnceWith({
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      icon_data_url: FIGMA_DATA_URL,
      decision: "allow_once",
    });
    expect(decide).toHaveBeenCalledExactlyOnceWith("ap-computer-1", true, false);
    expect(useWorkspace.getState().receipts["ap-computer-1"]?.state).toBe("allowed");
  });

  it("handles Always allow for app by upserting always_allow grant before deciding with remember=false", async () => {
    const user = userEvent.setup();
    const order: string[] = [];
    vi.spyOn(api, "listComputerGrants").mockResolvedValue([]);
    const upsert = vi.spyOn(api, "upsertComputerGrant").mockImplementation(async () => {
      order.push("upsert");
      return {
        app_id: "figma",
        bundle_or_aumid: "com.figma.Desktop",
        display_name: "Figma",
        icon_data_url: FIGMA_DATA_URL,
        decision: "always_allow",
        updated_at: "2026-12-16T10:21:00Z",
      };
    });
    const decide = vi.spyOn(api, "decideApproval").mockImplementation(async () => {
      order.push("decide");
      return {
        ...baseApproval,
        state: "allowed",
        decided_by: "you",
        decided_at: "2026-12-16T10:21:00Z",
      };
    });

    render(<ComputerConsentCard approval={baseApproval} />);
    await user.click(screen.getByRole("button", { name: "Always allow for Figma" }));

    expect(order).toEqual(["upsert", "decide"]);
    expect(upsert).toHaveBeenCalledExactlyOnceWith({
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      icon_data_url: FIGMA_DATA_URL,
      decision: "always_allow",
    });
    expect(decide).toHaveBeenCalledExactlyOnceWith("ap-computer-1", true, false);
  });

  it("disables decisions when offline or when canSendPersonKey is false", () => {
    useConnection.setState({ offline: true });
    const { rerender } = render(<ComputerConsentCard approval={baseApproval} />);
    expect(screen.getByRole("button", { name: "Reject" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Always allow for Figma" })).toBeDisabled();
    expect(screen.getByText("Reconnect to decide this request.")).toBeVisible();

    useConnection.setState({ offline: false });
    vi.stubGlobal("__ORBYN_PREVIEWS__", false);
    rerender(<ComputerConsentCard approval={baseApproval} />);
    expect(screen.getByRole("button", { name: "Reject" })).toBeDisabled();
    expect(screen.getByText("Open the desktop app to decide this request.")).toBeVisible();
  });

  it("renders compact queued button when queued is true", async () => {
    const user = userEvent.setup();
    const onShowQueued = vi.fn();
    render(<ComputerConsentCard approval={baseApproval} queued onShowQueued={onShowQueued} />);

    const btn = screen.getByRole("button", { name: /Queued · Click Export in Figma/i });
    await user.click(btn);
    expect(onShowQueued).toHaveBeenCalledOnce();
  });

  it.each([
    ["allowed", "Approved"],
    ["denied", "Declined"],
    ["expired", "Expired"],
  ] as const)("renders decided %s state as %s receipt with formatted time", (state, label) => {
    const decidedAt = "2026-12-16T10:25:00Z";
    render(
      <ComputerConsentCard
        approval={{ ...baseApproval, state, decided_by: "you", decided_at: decidedAt }}
      />,
    );

    const receipt = screen.getByText(label).closest("p")!;
    expect(receipt).toHaveTextContent(
      `${label} · ${clockTime(decidedAt, useUi.getState().timestampFormat)}`,
    );
    expect(screen.queryByRole("button", { name: "Reject" })).toBeNull();
  });

  it("surfaces already_decided conflicts without rolling back grants and stores existing receipt", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "listComputerGrants").mockResolvedValue([]);
    const upsert = vi.spyOn(api, "upsertComputerGrant").mockResolvedValue({
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      decision: "allow_once",
      updated_at: "2026-12-16T10:21:00Z",
    });
    const del = vi.spyOn(api, "deleteComputerGrant").mockResolvedValue({ deleted: true });
    vi.spyOn(api, "decideApproval").mockRejectedValue(
      new ApiFailure("already_decided", "Already allowed.", 409, {
        ...baseApproval,
        state: "allowed",
      }),
    );
    vi.spyOn(api, "pendingApprovals").mockResolvedValue([]);

    render(<ComputerConsentCard approval={baseApproval} />);
    await user.click(screen.getByRole("button", { name: "Allow once" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Already decided.");
    expect(del).not.toHaveBeenCalled();
    expect(upsert).toHaveBeenCalledTimes(1);
    expect(useWorkspace.getState().receipts["ap-computer-1"]?.state).toBe("allowed");
  });

  it("calls upsertComputerGrant before decideApproval for always_allow and skips approval if upsert fails", async () => {
    const user = userEvent.setup();
    const order: string[] = [];
    const decide = vi.spyOn(api, "decideApproval").mockImplementation(async () => {
      order.push("decide");
      return {
        ...baseApproval,
        state: "allowed",
        decided_by: "you",
        decided_at: "2026-12-16T10:21:00Z",
      };
    });
    const upsert = vi.spyOn(api, "upsertComputerGrant").mockImplementation(async (req) => {
      order.push("upsert");
      return {
        app_id: req.app_id,
        bundle_or_aumid: req.bundle_or_aumid,
        display_name: req.display_name,
        decision: req.decision,
        updated_at: "2026-12-16T10:21:00Z",
      };
    });

    const { unmount } = render(<ComputerConsentCard approval={baseApproval} />);
    await user.click(screen.getByRole("button", { name: "Always allow for Figma" }));
    expect(order).toEqual(["upsert", "decide"]);
    unmount();

    order.length = 0;
    upsert.mockImplementationOnce(async () => {
      order.push("upsert");
      throw new ApiFailure("server_error", "Failed", 500);
    });
    render(<ComputerConsentCard approval={{ ...baseApproval, id: "ap-computer-2" }} />);
    await user.click(screen.getByRole("button", { name: "Always allow for Figma" }));
    expect(order).toEqual(["upsert"]);
    expect(decide).toHaveBeenCalledTimes(1);
  });

  it("rolls back newly created grant by deleting, or restores prior grant if one existed, when decideApproval fails", async () => {
    const user = userEvent.setup();
    const listGrants = vi.spyOn(api, "listComputerGrants").mockResolvedValue([]);
    const upsert = vi.spyOn(api, "upsertComputerGrant").mockResolvedValue({
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      decision: "always_allow",
      updated_at: "2026-12-16T10:21:00Z",
    });
    const del = vi.spyOn(api, "deleteComputerGrant").mockResolvedValue({ deleted: true });
    vi.spyOn(api, "decideApproval").mockRejectedValue(
      new ApiFailure("server_error", "Temporary timeout.", 503),
    );

    // (a) No prior grant -> rollback deletes the newly created grant.
    const { unmount } = render(<ComputerConsentCard approval={baseApproval} />);
    await user.click(screen.getByRole("button", { name: "Always allow for Figma" }));

    expect(del).toHaveBeenCalledExactlyOnceWith("figma");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /Could not submit approval \(reverted app permission\): Temporary timeout\. Try again\./,
    );
    expect(useWorkspace.getState().receipts["ap-computer-1"]).toBeUndefined();
    expect(screen.getByRole("button", { name: "Always allow for Figma" })).toBeEnabled();
    unmount();

    // (b) Existing always_allow grant -> rollback restores the prior grant instead of deleting.
    del.mockClear();
    upsert.mockClear();
    listGrants.mockResolvedValueOnce([
      {
        app_id: "figma",
        bundle_or_aumid: "com.figma.Desktop",
        display_name: "Figma",
        icon_data_url: FIGMA_DATA_URL,
        decision: "always_allow",
        updated_at: "2026-12-16T10:00:00Z",
      },
    ]);
    const { unmount: unmountRestore } = render(
      <ComputerConsentCard approval={{ ...baseApproval, id: "ap-computer-restore" }} />,
    );
    await user.click(screen.getByRole("button", { name: "Allow once" }));

    expect(del).not.toHaveBeenCalled();
    expect(upsert).toHaveBeenCalledTimes(2);
    expect(upsert).toHaveBeenNthCalledWith(2, {
      app_id: "figma",
      bundle_or_aumid: "com.figma.Desktop",
      display_name: "Figma",
      icon_data_url: FIGMA_DATA_URL,
      decision: "always_allow",
    });
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /Could not submit approval \(reverted app permission\): Temporary timeout\. Try again\./,
    );
    unmountRestore();

    // (c) If rollback itself fails, still degrades gracefully with explicit warning.
    listGrants.mockResolvedValueOnce([]);
    del.mockRejectedValueOnce(new ApiFailure("server_error", "Offline.", 503));
    render(<ComputerConsentCard approval={{ ...baseApproval, id: "ap-computer-rollback-fail" }} />);
    await user.click(screen.getByRole("button", { name: "Always allow for Figma" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /Saved app permission, but could not submit approval: Temporary timeout\. Try again\./,
    );
  });

  it("surfaces Risky warning badge and risk_reason when present, and hides them for safe actions", () => {
    const { rerender } = render(
      <ComputerConsentCard
        approval={{
          ...baseApproval,
          detail: {
            ...((baseApproval.detail as Record<string, unknown>) ?? {}),
            risk_tier: "risky",
            risk_reason: "Ungrounded raw coordinate click",
          },
        }}
      />,
    );

    expect(screen.getByText("Risky")).toBeVisible();
    expect(screen.getByRole("note")).toHaveTextContent("Ungrounded raw coordinate click");

    rerender(
      <ComputerConsentCard
        approval={{
          ...baseApproval,
          detail: {
            ...((baseApproval.detail as Record<string, unknown>) ?? {}),
            risk_tier: "safe",
          },
        }}
      />,
    );

    expect(screen.queryByText("Risky")).toBeNull();
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("passes AbortSignal to listComputerGrants and falls back to target_app in detail", () => {
    let capturedSignal: AbortSignal | undefined;
    vi.spyOn(api, "listComputerGrants").mockImplementation((signal) => {
      capturedSignal = signal;
      return new Promise(() => undefined);
    });

    const { unmount } = render(
      <ComputerConsentCard
        approval={{
          ...baseApproval,
          detail: {
            action: "desktop.click",
            target_app: {
              app_id: "safari",
              bundle_or_aumid: "com.apple.Safari",
              display_name: "Safari",
            },
          },
        }}
      />,
    );

    const safari = screen.getByText("Safari");
    expect(safari).toBeVisible();
    expect(safari).toHaveAttribute("title", "com.apple.Safari");
    expect(capturedSignal).toBeDefined();
    expect(capturedSignal?.aborted).toBe(false);
    unmount();
    expect(capturedSignal?.aborted).toBe(true);
  });
});
