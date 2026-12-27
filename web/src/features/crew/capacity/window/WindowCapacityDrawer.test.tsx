import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { WindowCapacityDrawer } from "./WindowCapacityDrawer";
import {
  formatCostMicros,
  type OperatingWindowSnapshot,
  type PlatformQualificationMatrix,
} from "./windowCapacityApi";

function makeSnapshot(over: Partial<OperatingWindowSnapshot> = {}): OperatingWindowSnapshot {
  return {
    window_id: "win-2026-12",
    window_start_utc_ms: 1_760_000_000_000,
    window_end_utc_ms: 1_760_086_400_000,
    timezone: "UTC",
    paused: false,
    pause_reason: null,
    effective_budget: {
      window_id: "win-2026-12",
      window_start_utc_ms: 1_760_000_000_000,
      window_end_utc_ms: 1_760_086_400_000,
      timezone: "UTC",
      max_concurrent_workers: 4,
      max_active_computers: 2,
      max_input_tokens: 100_000,
      max_output_tokens: 20_000,
      max_cost_micros: 5_000_000,
    },
    active_override: null,
    committed: {
      input_tokens: 25_000,
      output_tokens: 4_000,
      cost_micros: 1_250_000,
      settled_runs: 3,
    },
    reserved: {
      active_workers: 1,
      active_computers: 1,
      input_tokens: 10_000,
      output_tokens: 2_000,
      cost_micros: 750_000,
      active_reservations: 1,
      unknown_cost_reservations: 0,
    },
    unknown_cost_runs: 1,
    ...over,
  };
}

function makeMatrix(): PlatformQualificationMatrix {
  return {
    entries: {
      macos: {
        platform: "macos",
        capabilities: {
          browser_session: { class: "browser_session", status: "qualified", evidence: [] },
          guest_desktop_contract: { class: "guest_desktop_contract", status: "qualified", evidence: [] },
          live_guest_desktop_hardware: {
            class: "live_guest_desktop_hardware",
            status: "contract_only",
            evidence: [],
          },
        },
        restrictions: ["LiveGuestDesktopHardware requires apple-virtualization hardware run."],
      },
      linux: {
        platform: "linux",
        capabilities: {
          browser_session: { class: "browser_session", status: "qualified", evidence: [] },
          guest_desktop_contract: { class: "guest_desktop_contract", status: "qualified", evidence: [] },
          live_guest_desktop_hardware: {
            class: "live_guest_desktop_hardware",
            status: "contract_only",
            evidence: [],
          },
        },
        restrictions: ["LiveGuestDesktopHardware requires linux-kvm host run."],
      },
      windows: {
        platform: "windows",
        capabilities: {
          browser_session: { class: "browser_session", status: "unverified", evidence: [] },
          guest_desktop_contract: { class: "guest_desktop_contract", status: "contract_only", evidence: [] },
          live_guest_desktop_hardware: {
            class: "live_guest_desktop_hardware",
            status: "blocked",
            evidence: [],
          },
        },
        restrictions: ["Windows native runner has not been executed."],
      },
    },
  };
}

type MockAnswer = { status: number; body?: unknown };

let snapshotAnswer: MockAnswer;
let matrixAnswer: MockAnswer;
let pauseAnswer: MockAnswer;

beforeEach(() => {
  snapshotAnswer = { status: 200, body: makeSnapshot() };
  matrixAnswer = { status: 200, body: makeMatrix() };
  pauseAnswer = { status: 200, body: makeSnapshot({ paused: true, pause_reason: "maintenance" }) };

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      const answer =
        method === "POST" && url.includes("/window-capacity/pause")
          ? pauseAnswer
          : url.includes("/window-capacity")
            ? snapshotAnswer
            : url.includes("/platform-qualification")
              ? matrixAnswer
              : { status: 404 };
      return new Response(answer.body === undefined ? null : JSON.stringify(answer.body), {
        status: answer.status,
      });
    }),
  );
});

describe("WindowCapacityDrawer", () => {
  it("formats cost micro-units neutrally with zero currency symbols", () => {
    expect(formatCostMicros(0)).toBe("0 cost units");
    expect(formatCostMicros(10)).toBe("< 0.0001 cost units");
    expect(formatCostMicros(1_250_000)).toBe("1.25 cost units");
    expect(formatCostMicros(50_000)).toBe("0.05 cost units");
    expect(formatCostMicros(1_250_000)).not.toContain("$");
  });

  it("displays reservations, headroom, unit-neutral spend, and honest per-platform qualification", async () => {
    const { container } = render(<WindowCapacityDrawer projectId="p-app" projectName="orbyn-engineering" />);

    expect(await screen.findByText("Operating window & safe pause")).toBeVisible();
    expect(screen.getByTestId("window-admission-status")).toHaveTextContent("Admission open");

    const list = screen.getByRole("list", { name: "Operating window reservations and headroom" });
    expect(list).toHaveTextContent("1 active");
    expect(list).toHaveTextContent("Limit: 4");
    expect(list).toHaveTextContent("Headroom: 3");
    expect(list).toHaveTextContent("Limit: 2");
    expect(list).toHaveTextContent("Committed: 1.25 cost units");
    expect(list).toHaveTextContent("Reserved: 0.75 cost units");
    expect(list).toHaveTextContent("Limit: 5.00 cost units · Headroom: 3.00 cost units");
    expect(list).toHaveTextContent("Unknown-cost runs: 1 settled · 0 active");

    // Zero hardcoded currency symbols anywhere in the drawer.
    expect(container.textContent).not.toContain("$");

    // Honest per-platform qualification matrix keeps the three evidence classes distinct.
    const table = screen.getByRole("table");
    expect(within(table).getByRole("columnheader", { name: "BrowserSession" })).toBeVisible();
    expect(within(table).getByRole("columnheader", { name: "GuestDesktopContract" })).toBeVisible();
    expect(within(table).getByRole("columnheader", { name: "LiveGuestDesktopHardware" })).toBeVisible();

    const rows = within(table).getAllByRole("row");
    // macOS row: Qualified | Qualified | Contract only
    expect(rows[1]).toHaveTextContent("macOS");
    expect(within(rows[1]!).getAllByRole("cell").map((c) => c.textContent)).toEqual([
      "macOS",
      "Qualified",
      "Qualified",
      "Contract only",
    ]);
    // Windows row: Unverified | Contract only | Blocked
    expect(within(rows[3]!).getAllByRole("cell").map((c) => c.textContent)).toEqual([
      "Windows",
      "Unverified",
      "Contract only",
      "Blocked",
    ]);
  });

  it("requires confirmation before pausing or resuming admission and sends the pause payload", async () => {
    const user = userEvent.setup();
    render(<WindowCapacityDrawer projectId="p-app" />);

    await screen.findByText("Operating window & safe pause");

    // Clicking Pause admission opens confirmation without sending POST yet and focuses Pause reason.
    await user.click(screen.getByRole("button", { name: "Pause admission" }));
    expect(screen.getByRole("region", { name: "Confirm admission change" })).toBeVisible();
    expect(screen.getByLabelText("Pause reason")).toHaveFocus();
    expect(vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(0);

    // Cancelling closes confirmation without sending POST and returns focus to Pause admission.
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("region", { name: "Confirm admission change" })).toBeNull();
    expect(screen.getByRole("button", { name: "Pause admission" })).toHaveFocus();
    expect(vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(0);

    // Confirming pause sends POST with paused: true and reason, returning focus to Resume admission.
    await user.click(screen.getByRole("button", { name: "Pause admission" }));
    await user.type(screen.getByLabelText("Pause reason"), "maintenance");
    await user.click(screen.getByRole("button", { name: "Confirm pause" }));

    await waitFor(() => {
      expect(screen.getByTestId("window-admission-status")).toHaveTextContent("Admission paused");
    });
    expect(screen.getByRole("button", { name: "Resume admission" })).toHaveFocus();
    expect(screen.getByText("maintenance")).toBeVisible();

    const postCall = vi.mocked(fetch).mock.calls.find(([, init]) => init?.method === "POST")!;
    expect(String(postCall[0])).toBe("/api/crew/projects/p-app/window-capacity/pause");
    expect(JSON.parse(String(postCall[1]?.body))).toEqual({ paused: true, reason: "maintenance" });

    // Resuming admission focuses Confirm resume and returns focus to Pause admission on confirm.
    pauseAnswer = { status: 200, body: makeSnapshot({ paused: false, pause_reason: null }) };
    await user.click(screen.getByRole("button", { name: "Resume admission" }));
    expect(screen.getByRole("button", { name: "Confirm resume" })).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Confirm resume" }));

    await waitFor(() => {
      expect(screen.getByTestId("window-admission-status")).toHaveTextContent("Admission open");
    });
    expect(screen.getByRole("button", { name: "Pause admission" })).toHaveFocus();
  });

  it("surfaces refusal errors on pause write without silently closing confirmation", async () => {
    pauseAnswer = { status: 403, body: { code: "person_required", message: "Only a person can change this." } };
    const user = userEvent.setup();
    render(<WindowCapacityDrawer projectId="p-app" />);

    await screen.findByText("Operating window & safe pause");
    await user.click(screen.getByRole("button", { name: "Pause admission" }));
    await user.click(screen.getByRole("button", { name: "Confirm pause" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Only a person can change this.");
    expect(screen.getByRole("region", { name: "Confirm admission change" })).toBeVisible();
  });

  it("renders nothing when the window-capacity route returns 404", async () => {
    snapshotAnswer = { status: 404 };
    matrixAnswer = { status: 404 };
    const { container } = render(<WindowCapacityDrawer projectId="p-app" />);
    await waitFor(() => expect(vi.mocked(fetch)).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });
});
