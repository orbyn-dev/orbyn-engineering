import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects } from "../../../../mock/fixtures";
import { ApiFailure } from "../../../api/client";
import type { StepWatch } from "../../../generated/StepWatch";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { stepWatchApi } from "./api";
import { StepWatchCard } from "./StepWatchCard";

let mock: ReturnType<typeof installMockFetch>;

function staleWatch(): StepWatch {
  mock.reset("crew-step-watch-stale");
  return (mock.handle("GET", "/api/step-watches/needs-you").body as StepWatch[])[0]!;
}

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ crewPreview: true, remote: false });
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null } });
});

afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ crewPreview: false });
});

it("UX-609: reveals Plan step on stale Rebind success, supports Tab/Shift+Tab, and reveals Rebind step on cancel", async () => {
  const user = userEvent.setup();
  const watch = staleWatch();
  const scrollIntoView = vi.fn();
  const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = scrollIntoView;
  try {
    render(<div className="pulls-sheet-body"><StepWatchCard watch={watch} inThread /></div>);
    const rebindBtn = screen.getByRole("button", { name: "Rebind step for PR #184" });
    rebindBtn.focus();
    await user.keyboard("{Enter}");

    const planSelect = await screen.findByLabelText("Plan step");
    await waitFor(() => expect(planSelect).toHaveFocus());
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(planSelect);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });

    await user.tab();
    expect(screen.getByRole("button", { name: "Watch checks" })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    await user.tab({ shift: true });
    expect(screen.getByRole("button", { name: "Watch checks" })).toHaveFocus();
    await user.tab({ shift: true });
    expect(planSelect).toHaveFocus();

    scrollIntoView.mockClear();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    const restoredRebind = screen.getByRole("button", { name: "Rebind step for PR #184" });
    await waitFor(() => expect(restoredRebind).toHaveFocus());
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(restoredRebind);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
  } finally {
    HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
  }
});

it("UX-609: reveals Reload plan on stale Rebind failure and reveals Plan step after retry recovery", async () => {
  const user = userEvent.setup();
  const watch = staleWatch();
  const planSpy = vi.spyOn(stepWatchApi, "plan")
    .mockRejectedValueOnce(new ApiFailure("unavailable", "plan unavailable", 503))
    .mockRejectedValueOnce(new ApiFailure("unavailable", "still unavailable", 503));
  const scrollIntoView = vi.fn();
  const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = scrollIntoView;
  try {
    render(<div className="pulls-sheet-body"><StepWatchCard watch={watch} inThread /></div>);
    await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));

    const reloadBtn = await screen.findByRole("button", { name: "Reload plan" });
    await waitFor(() => expect(reloadBtn).toHaveFocus());
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(reloadBtn);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });

    await user.tab();
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    await user.tab({ shift: true });
    expect(reloadBtn).toHaveFocus();

    scrollIntoView.mockClear();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(planSpy).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(scrollIntoView).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("button", { name: "Reload plan" })).toHaveFocus();
    expect(scrollIntoView.mock.instances[0]).toBe(screen.getByRole("button", { name: "Reload plan" }));
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });

    planSpy.mockRestore();
    scrollIntoView.mockClear();
    await user.keyboard("{Enter}");
    const planSelect = await screen.findByLabelText("Plan step");
    await waitFor(() => expect(planSelect).toHaveFocus());
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(planSelect);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
  } finally {
    HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
  }
});

it("UX-609: respects deliberate focus moves during initial pending read and pending retry", async () => {
  const user = userEvent.setup();
  const watch = staleWatch();
  const scrollIntoView = vi.fn();
  const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = scrollIntoView;
  try {
    // 1) Initial pending read + deliberate move to Cancel (via Tab) -> read succeeds
    let resolveInitial!: (value: Awaited<ReturnType<typeof stepWatchApi.plan>>) => void;
    vi.spyOn(stepWatchApi, "plan").mockImplementationOnce(
      () => new Promise((resolve) => { resolveInitial = resolve; }),
    );
    const { unmount } = render(<>
      <StepWatchCard watch={watch} inThread />
      <button type="button">Outside control</button>
    </>);
    await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));
    await user.tab();
    const cancelBtn = screen.getByRole("button", { name: "Cancel" });
    expect(cancelBtn).toHaveFocus();
    scrollIntoView.mockClear();
    resolveInitial({ revision: 4, plan: { id: "plan-1", title: "Export invoices", markdown: "", constraints: "", steps: [] } });
    await screen.findByLabelText("Plan step");
    expect(cancelBtn).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
    unmount();

    // 2) Initial pending read + deliberate move outside -> read fails
    let rejectInitial!: (err: ApiFailure) => void;
    vi.spyOn(stepWatchApi, "plan").mockImplementationOnce(
      () => new Promise((_, reject) => { rejectInitial = reject; }),
    );
    const { unmount: unmount2 } = render(<>
      <StepWatchCard watch={watch} inThread />
      <button type="button">Outside control</button>
    </>);
    await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));
    const outside1 = screen.getByRole("button", { name: "Outside control" });
    outside1.focus();
    scrollIntoView.mockClear();
    rejectInitial(new ApiFailure("unavailable", "read failed", 503));
    await screen.findByRole("button", { name: "Reload plan" });
    expect(outside1).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
    unmount2();

    // 3) Retry pending + deliberate move to Cancel -> retry succeeds
    let resolveRetry!: (value: Awaited<ReturnType<typeof stepWatchApi.plan>>) => void;
    vi.spyOn(stepWatchApi, "plan")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "first error", 503))
      .mockImplementationOnce(() => new Promise((resolve) => { resolveRetry = resolve; }));
    const { unmount: unmount3 } = render(<>
      <StepWatchCard watch={watch} inThread />
      <button type="button">Outside control</button>
    </>);
    await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));
    const reloadBtn = await screen.findByRole("button", { name: "Reload plan" });
    await waitFor(() => expect(reloadBtn).toHaveFocus());
    await user.keyboard("{Enter}");
    await user.tab();
    const cancelRetry = screen.getByRole("button", { name: "Cancel" });
    expect(cancelRetry).toHaveFocus();
    scrollIntoView.mockClear();
    resolveRetry({ revision: 4, plan: { id: "plan-1", title: "Export invoices", markdown: "", constraints: "", steps: [] } });
    await screen.findByLabelText("Plan step");
    expect(cancelRetry).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
    unmount3();

    // 4) Retry pending + deliberate move outside -> retry fails
    let rejectRetry!: (err: ApiFailure) => void;
    vi.spyOn(stepWatchApi, "plan")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "first error", 503))
      .mockImplementationOnce(() => new Promise((_, reject) => { rejectRetry = reject; }));
    render(<>
      <StepWatchCard watch={watch} inThread />
      <button type="button">Outside control</button>
    </>);
    await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));
    const reloadBtn2 = await screen.findByRole("button", { name: "Reload plan" });
    await waitFor(() => expect(reloadBtn2).toHaveFocus());
    await user.keyboard("{Enter}");
    const outside2 = screen.getByRole("button", { name: "Outside control" });
    outside2.focus();
    scrollIntoView.mockClear();
    rejectRetry(new ApiFailure("unavailable", "second error", 503));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("second error"));
    expect(outside2).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
  } finally {
    HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
  }
});

it("UX-609: reveals Reload plan on save failure and respects deliberate focus move during pending save", async () => {
  const user = userEvent.setup();
  const watch = staleWatch();
  const scrollIntoView = vi.fn();
  const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = scrollIntoView;
  try {
    let rejectSave!: (err: ApiFailure) => void;
    vi.spyOn(stepWatchApi, "start")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "save failed", 503))
      .mockImplementationOnce(() => new Promise((_, reject) => { rejectSave = reject; }));

    render(<>
      <StepWatchCard watch={watch} inThread />
      <button type="button">Outside control</button>
    </>);
    await user.click(screen.getByRole("button", { name: "Rebind step for PR #184" }));
    const planSelect = await screen.findByLabelText("Plan step");
    await waitFor(() => expect(planSelect).toHaveFocus());

    scrollIntoView.mockClear();
    await user.click(screen.getByRole("button", { name: "Watch checks" }));
    const reloadBtn = await screen.findByRole("button", { name: "Reload plan" });
    await waitFor(() => expect(reloadBtn).toHaveFocus());
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(reloadBtn);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });

    // Retry reload, then trigger save and move focus outside while save is pending
    await user.click(reloadBtn);
    const planSelect2 = await screen.findByLabelText("Plan step");
    await waitFor(() => expect(planSelect2).toHaveFocus());
    await user.click(screen.getByRole("button", { name: "Watch checks" }));
    const outsideBtn = screen.getByRole("button", { name: "Outside control" });
    outsideBtn.focus();
    scrollIntoView.mockClear();
    rejectSave(new ApiFailure("unavailable", "second save failed", 503));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("second save failed"));
    expect(outsideBtn).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
  } finally {
    HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
  }
});

it("UX-609: reserves scroll-margin-block on .sw-box focusable controls so focus rings stay visible", () => {
  const css = readFileSync(join(__dirname, "stepWatch.css"), "utf8");
  expect(css).toMatch(/\.sw-box\s+:is\([\s\S]*?\)\s*\{\s*scroll-margin-block:\s*12px;\s*\}/);
});
