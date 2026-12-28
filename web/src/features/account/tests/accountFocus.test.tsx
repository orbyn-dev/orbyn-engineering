import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { ApiFailure } from "../../../api/client";
import { installMockFetch } from "../../../test-support";
import { AccountSection } from "../AccountSection";
import { ApprovalCard } from "../ApprovalCard";
import { accountApi } from "../api";
import { announceAccountChange } from "../changes";

let mock: MockApi;
beforeEach(() => { mock = installMockFetch(); });

async function signInAs(email: string, withOutside = false) {
  mock.reset("account");
  const user = userEvent.setup();
  render(withOutside ? <><button type="button">Outside</button><AccountSection /></> : <AccountSection />);
  await user.click(await screen.findByRole("button", { name: "Sign in" }));
  await user.type(screen.getByLabelText("Email"), email);
  await user.type(screen.getByLabelText("Password"), "correct horse battery");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  return user;
}

describe("account sign-in focus transitions", () => {
  it("UX-500: focuses 2FA input on entry, toggle, and error; disables toggle while busy and preserves deliberate focus", async () => {
    const user = await signInAs("two@example.com", true);
    const codeField = await screen.findByLabelText("6-digit code");
    expect(codeField).toHaveFocus();
    const cancel = screen.getByRole("button", { name: "Cancel" });
    cancel.focus();
    act(() => { announceAccountChange(); });
    await waitFor(() => expect(cancel).toHaveFocus());
    await user.type(codeField, "482914");
    await user.click(screen.getByRole("button", { name: "Verify" }));
    await screen.findByText(/4 tries left/);
    expect(codeField).toHaveFocus();
    let rejectCode: ((err: unknown) => void) | null = null;
    const spy = vi.spyOn(accountApi, "secondFactor").mockImplementationOnce(() => new Promise((_, rej) => { rejectCode = rej; }));
    await user.click(screen.getByRole("button", { name: "Verify" }));
    await waitFor(() => expect(rejectCode).not.toBeNull());
    expect(screen.getByRole("button", { name: "Use a recovery code" })).toBeDisabled();
    const outside = screen.getByRole("button", { name: "Outside" });
    outside.focus();
    rejectCode!(new ApiFailure("invalid_code", "wrong", 400, { tries_left: 3 }));
    await screen.findByText(/3 tries left/);
    expect(outside).toHaveFocus();
    spy.mockRestore();
    await user.click(screen.getByRole("button", { name: "Use a recovery code" }));
    expect(screen.getByLabelText("Recovery code")).toHaveFocus();
  });

  it("UX-501: focuses the waiting heading once and retains focus across spinner and poll updates", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const poll = vi.spyOn(accountApi, "pollApproval").mockResolvedValue({ state: "waiting", expires_in_secs: 590 });
      render(<ApprovalCard approval={{ state: "waiting", expires_in_secs: 600 }} onChanged={() => undefined} onBack={() => undefined} />);
      const heading = screen.getByRole("heading", { name: "Approve this sign-in on another device" });
      expect(heading).toHaveFocus();
      await act(async () => { vi.advanceTimersByTime(2500); });
      expect(poll).toHaveBeenCalled();
      expect(heading).toHaveFocus();
      const cancel = screen.getByRole("button", { name: "Cancel" });
      cancel.focus();
      await act(async () => { vi.advanceTimersByTime(2500); });
      expect(cancel).toHaveFocus();
    } finally { vi.useRealTimers(); vi.restoreAllMocks(); }
  });

  it("UX-504: moves focus once to Sync heading after direct sign-in without stealing focus on refreshes", async () => {
    await signInAs("dev@example.com");
    expect(await screen.findByRole("heading", { name: "Sync" })).toHaveFocus();
    const manage = screen.getByRole("button", { name: "Manage devices" });
    manage.focus();
    act(() => { announceAccountChange(); });
    await waitFor(() => expect(manage).toHaveFocus());
  });

  it("UX-503: moves focus to Connect settings after deferring sync via Not now", async () => {
    const user = await signInAs("connect@example.com");
    const dialog = await screen.findByRole("dialog", { name: "Sync your settings?" });
    await user.click(within(dialog).getByRole("button", { name: "Not now" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Sync your settings?" })).toBeNull());
    await waitFor(() => expect(screen.getByRole("button", { name: "Connect settings" })).toHaveFocus());
  });
});
