import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import { forgetKept } from "../../../lib/keptData";
import { navigate } from "../../../product/state/route";
import { setViewportWidth } from "../../../test-support";
import { PullsPage } from "../list/PullsPage";
import { PullDetail } from "../detail/PullDetail";
import { pullDetailError } from "../detail/PullDetailParts";
import { createPullsServer } from "../detail/support/fakePullsServer";

describe("UX-516 pull detail missing and transient error recovery", () => {
  const pageHead = (title: ReactNode) => <header>{title}</header>;
  afterEach(() => { vi.restoreAllMocks(); forgetKept(); window.history.replaceState(null, "", "#/pulls"); });

  it("distinguishes 404/not_found, gates Back to pull requests on onBack, and preserves transient retry focus", async () => {
    const user = userEvent.setup();
    const onRetry = vi.fn(), onBack = vi.fn();
    const notFound = new ApiFailure("not_found", "Not found", 404);
    const view = render(<div>{pullDetailError({ page: true, number: 9999999, pageHead, signedOut: false, forgeLabel: "GitHub", failure: notFound, onRetry, onBack })}</div>);
    expect(screen.getByRole("heading", { name: "Pull request unavailable" })).toBeInTheDocument();
    expect(screen.getByText(/couldn’t be found or you don’t have access to it\./)).toBeInTheDocument();
    expect(screen.queryByText("Couldn’t load details.")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await user.click(screen.getByRole("button", { name: "Back to pull requests" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
    expect(onBack).toHaveBeenCalledTimes(1);
    view.rerender(<div>{pullDetailError({ page: true, number: 9999999, pageHead, signedOut: false, forgeLabel: "GitHub", failure: notFound, onRetry })}</div>);
    expect(screen.queryByRole("button", { name: "Back to pull requests" })).toBeNull();
    view.unmount();

    const server = createPullsServer();
    server.fail("GET", "/api/projects/p/pulls/142", 502, "bad_gateway", "Down");
    render(<PullDetail layout="page" projectId="p" number={142} />);
    const retryBtn = await screen.findByRole("button", { name: "Try again" });
    expect(server.calls("GET", "/api/projects/p/pulls/142")).toHaveLength(1);
    retryBtn.focus();
    fireEvent.click(retryBtn);
    await waitFor(() => expect(server.calls("GET", "/api/projects/p/pulls/142")).toHaveLength(2));
    await act(async () => { await Promise.resolve(); });
    expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
  });

  it("omits Back to pull requests on desktop auto-preview 404 and preserves filters when leaving an addressed 404", async () => {
    setViewportWidth(1280);
    vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [{ project_id: "p", pull: { number: 142, title: "Draft PR", url: "", state: "open", head: "a", base: "main", author: "riley", draft: true, updated_at: null, labels: [], review_state: null, checks_state: null } }], failed: [] });
    vi.spyOn(pullsApi, "detail").mockRejectedValue(new ApiFailure("not_found", "Not found", 404));
    render(<PullsPage />);
    expect(await screen.findByRole("heading", { name: "Pull request unavailable" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Back to pull requests" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /^Drafts/ }));
    expect(screen.getByRole("button", { name: /^Drafts/ })).toHaveAttribute("aria-pressed", "true");
    act(() => navigate({ name: "pulls", project: "p", number: 9999999 }));
    fireEvent.click(await screen.findByRole("button", { name: "Back to pull requests" }));
    expect(window.location.hash).toBe("#/pulls");
    expect(screen.getByRole("button", { name: /^Drafts/ })).toHaveAttribute("aria-pressed", "true");
  });
});
