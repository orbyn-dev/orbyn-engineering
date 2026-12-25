import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../generated/Project";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { inApp, randomNonce } from "../../autopilot/approvals/test-support";
import { NeedsYouInbox, resetInboxContinuity } from "../NeedsYouInbox";

let mock: MockApi;

beforeEach(async () => {
  resetInboxContinuity();
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  window.location.hash = "";
  window.localStorage.clear();
  await inApp(false, vi.fn(async () => randomNonce()));
});

const gitProject = (id: string, name: string) =>
  ({ id, name, trusted: true, is_git: true, path: `/fixture/${id}` }) as Project;

const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method && init.method !== "GET");

describe("UX-051: live Main broke item in NeedsYouInbox", () => {
  it("enables Open, preserves project scope, navigates to Reviewer Activity, and sends no writes", async () => {
    useWorkspace.setState({
      projects: {
        data: [gitProject("p-app", "orbyn-engineering"), gitProject("p-two", "other-repo")],
        loading: false,
        error: null,
      },
    });
    mock.reset("crew");
    window.location.hash = "#/crew/inbox?project=p-two";
    const user = userEvent.setup();
    render(<NeedsYouInbox />);

    const main = (await screen.findByText("Main broke and the cause isn’t certain")).closest("li") as HTMLElement;
    const openMain = within(main).getByRole("button", { name: /^Open/ });
    expect(openMain).toBeEnabled();
    expect(openMain).not.toHaveAttribute("aria-description", "Crew is not connected to this app yet");
    expect(openMain).not.toHaveAttribute("title", "Crew is not connected to this app yet");

    await user.click(openMain);
    expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&task=task-redirect&project=p-two");
    expect(writes()).toHaveLength(0);
  });
});
