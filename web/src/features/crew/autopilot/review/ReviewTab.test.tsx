import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { installMockFetch } from "../../../../test-support";
import { ReviewTab } from "./ReviewTab";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});

describe("the live Review queue", () => {
  it("lists the service's merges ranked as sent, with the proof its record holds and no guess where it holds none", async () => {
    mock.reset("crew-review-queue");
    render(<ReviewTab />);
    const list = await screen.findByRole("list", { name: "Merges to review" });
    const [top, late] = within(list).getAllByRole("listitem") as [HTMLElement, HTMLElement];
    expect(top).toHaveTextContent("crew/keys-rotate");
    expect(top).toHaveTextContent("Checks 2 of 3");
    expect(top).toHaveTextContent("Reviewed by 3 lanes · 2 engines");
    expect(top).toHaveTextContent("1 finding · 2 fixed");
    expect(top).toHaveTextContent("Not verified: 2");
    expect(top).toHaveTextContent("3 files, 41 lines · 9be4410");
    expect(top.querySelector(".crew-apq-top")).not.toBeNull();
    expect(late).toHaveTextContent("crew/docs-login");
    expect(late).toHaveTextContent("Overdue");
    expect(late).toHaveTextContent("The review window has passed");
    expect(late).not.toHaveTextContent("Checks");
    const chips = screen.getByRole("group", { name: "Filter the Review queue" });
    expect(within(chips).getByRole("button", { name: "To review 2" })).toBeVisible();
    expect(within(chips).getByRole("button", { name: "High 1" })).toBeVisible();
    expect(within(chips).getByRole("button", { name: "Overdue 1" })).toBeVisible();
  });

  it("has no page to open and no write: titles are text and Looks good says it is not connected", async () => {
    mock.reset("crew-review-queue");
    render(<ReviewTab />);
    const list = await screen.findByRole("list", { name: "Merges to review" });
    expect(within(list).queryByRole("button", { name: "crew/keys-rotate" })).toBeNull();
    expect(within(list).queryByRole("button", { name: "Comment" })).toBeNull();
    expect(within(list).queryByRole("button", { name: "Revert" })).toBeNull();
    for (const button of within(list).getAllByRole("button", { name: "Looks good" })) expect(button).toBeDisabled();
  });

  it("says Nothing to review for an empty queue", async () => {
    mock.reset("crew-empty");
    render(<ReviewTab />);
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    expect(screen.queryByRole("list", { name: "Merges to review" })).toBeNull();
  });

  it("says how many more wait in the Inbox, with a link there, beside a queue or an empty one, and says nothing at zero", async () => {
    mock.reset("crew-review-queue");
    const first = render(<ReviewTab />);
    const line = await screen.findByTestId("waiting-elsewhere");
    expect(line).toHaveTextContent("5 more wait for you in the Inbox");
    expect(within(line).getByRole("link", { name: "the Inbox" })).toHaveAttribute("href", "#/crew/inbox");
    first.unmount();
    mock.reset("crew-review-queue-elsewhere-only");
    const second = render(<ReviewTab />);
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    expect(screen.getByTestId("waiting-elsewhere")).toHaveTextContent("5 more wait for you in the Inbox");
    second.unmount();
    mock.reset("crew-empty");
    render(<ReviewTab />);
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    expect(screen.queryByTestId("waiting-elsewhere")).toBeNull();
  });

  it("says it is reading while the read is on its way, and names a failed read with a way to try again", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let answer = () => {};
    const held = new Promise<void>((resolve) => (answer = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/autopilot/review")) await held;
      return real(input, init);
    });
    const user = userEvent.setup();
    render(<ReviewTab />);
    expect(screen.getByRole("status")).toHaveTextContent("Reading the Review queue");
    answer();
    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
    cleanup();

    mock.fail("/api/crew/autopilot/review", 1);
    render(<ReviewTab />);
    expect(await screen.findByText("Can’t read the Review queue")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
  });

  it("says 1 more waits for a single wait elsewhere", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const response = await real(input, init);
      if (!String(input).includes("/api/crew/autopilot/review")) return response;
      const body = (await response.json()) as { waiting_elsewhere?: unknown };
      body.waiting_elsewhere = [{ kind: "task_needs_person", count: 1 }];
      return new Response(JSON.stringify(body), { status: response.status });
    });
    render(<ReviewTab />);
    expect(await screen.findByTestId("waiting-elsewhere")).toHaveTextContent("1 more waits for you in the Inbox");
  });

  it("presses a filter chip, shows its merges only, and leaves To review pressed off", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    const chips = await screen.findByRole("group", { name: "Filter the Review queue" });
    expect(within(chips).getByRole("button", { name: "To review 2" })).toHaveAttribute("aria-pressed", "true");
    await user.click(within(chips).getByRole("button", { name: "Overdue 1" }));
    expect(within(chips).getByRole("button", { name: "Overdue 1" })).toHaveAttribute("aria-pressed", "true");
    expect(within(chips).getByRole("button", { name: "To review 2" })).toHaveAttribute("aria-pressed", "false");
    const items = within(screen.getByRole("list", { name: "Merges to review" })).getAllByRole("listitem");
    expect(items).toHaveLength(1);
    expect(items[0]).toHaveTextContent("crew/docs-login");
  });
});
