import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import type { Project } from "../../../../../api/types";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { LiveCapacity } from "../LiveCapacity";

const first = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
const second = { id: "p-two", name: "second-repo", trusted: true, is_git: true, path: "/fixture/two" } as Project;
const third = { id: "p-three", name: "third-repo", trusted: true, is_git: true, path: "/fixture/three" } as Project;

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew-capacity");
  useConnection.setState({ remote: false, crewPreview: true });
});

describe("LiveCapacity", () => {
  it("syncs when initial changes and does not resurrect a prior manual pick on p-app -> p-two -> p-app", async () => {
    const user = userEvent.setup();
    const baseFetch = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).startsWith("/api/projects")) {
        return new Response(JSON.stringify([first, second, third]), { status: 200 });
      }
      return baseFetch(input, init);
    });
    useWorkspace.setState({ projects: { data: [first, second, third], loading: false, error: null } });
    const coverageReads = () =>
      vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew/capacity/coverage"));

    const { rerender } = render(<LiveCapacity view="coverage" initial="p-app" />);
    await waitFor(() => expect(coverageReads().some(([url]) => String(url).includes("project=p-app"))).toBe(true));

    // Manually pick p-three while initial is p-app.
    await user.click(await screen.findByRole("button", { name: "orbyn-engineering" }));
    await user.click(await screen.findByRole("menuitem", { name: "third-repo" }));
    await waitFor(() => expect(coverageReads().some(([url]) => String(url).includes("project=p-three"))).toBe(true));

    // Switch initial to p-two, then back to p-app: p-app must show p-app, not stale p-three.
    rerender(<LiveCapacity view="coverage" initial="p-two" />);
    await waitFor(() => expect(coverageReads().some(([url]) => String(url).includes("project=p-two"))).toBe(true));
    const readsBeforeReturn = coverageReads().length;
    rerender(<LiveCapacity view="coverage" initial="p-app" />);
    await waitFor(() =>
      expect(coverageReads().slice(readsBeforeReturn).some(([url]) => String(url).includes("project=p-app"))).toBe(true),
    );
    expect(await screen.findByRole("button", { name: "orbyn-engineering" })).toBeVisible();
  });
});
