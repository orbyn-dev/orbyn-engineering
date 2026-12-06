import { render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { installMockFetch } from "../../../../test-support";
import { ReviewTab } from "./ReviewTab";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});

async function open(scenario: "crew" | `crew-${string}`) {
  mock.reset(scenario);
  render(<ReviewTab />);
  return within(await screen.findByRole("region", { name: "Watch on main" }));
}

describe("Watch on main on the Review tab", () => {
  it("says main is healthy and how many merges are not watched yet", async () => {
    const watch = await open("crew");
    expect(watch.getByText("Main is healthy.")).toBeVisible();
    expect(watch.getByText("2 merges are not watched yet.")).toBeVisible();
    expect(watch.queryByRole("list")).toBeNull();
  });

  it("says main broke, finds the merge, and lists the candidates oldest first", async () => {
    const watch = await open("crew-watch-broke");
    expect(watch.getByRole("alert")).toHaveTextContent(/Main broke at \d\d:\d\d\./);
    expect(watch.getByRole("alert")).toHaveTextContent("Crew is finding the merge that caused it.");
    const rows = watch.getAllByRole("listitem");
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining("a7e19d2"),
      expect.stringContaining("9be4410"),
      expect.stringContaining("f1a0c63"),
    ]);
    expect(watch.getByText("3 candidates · oldest at the top")).toBeVisible();
    for (const row of rows) expect(row).toHaveTextContent("Not tested");
  });

  it("shows the bisect's progress, its bounds and each commit's state", async () => {
    const watch = await open("crew-watch-bisecting");
    expect(watch.getByRole("alert")).toHaveTextContent("Bisecting: tested 2 of at most 3 steps. The cause is between a7e19d2 and 9be4410.");
    const [first, second, third] = watch.getAllByRole("listitem");
    expect(first).toHaveTextContent("Passes here");
    expect(second).toHaveTextContent("Testing now");
    expect(third).toHaveTextContent("Fails here");
  });

  it("says Crew reverted the cause and main is healthy again, with no candidate list", async () => {
    const watch = await open("crew-watch-reverted");
    expect(watch.getByRole("status")).toHaveTextContent(/Main is healthy again at \d\d:\d\d\./);
    expect(watch.getByRole("status")).toHaveTextContent("Crew reverted “Rename the legacy returnTo helper”");
    expect(watch.queryByRole("list")).toBeNull();
  });

  it("asks the person when Crew is not certain which merge broke main", async () => {
    const watch = await open("crew-watch-asks");
    expect(watch.getByText("Main broke after this merge and the cause is not certain.")).toBeVisible();
    expect(watch.getByText("Crew is not certain which merge caused it.")).toBeVisible();
    expect(watch.getByText("Crew needs you to decide")).toBeVisible();
  });

  it("draws nothing for the watch when its read fails, and keeps the queue", async () => {
    mock.reset("crew-review-queue");
    mock.fail("/api/crew/autopilot/watch", 1);
    render(<ReviewTab />);
    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Watch on main" })).toBeNull();
  });

  it("renders a neutral amber Flaky pill when AutopilotWatchRow.flaky is true", async () => {
    const watch = await open("crew-watch-flaky");
    const pills = watch.getAllByText("Flaky");
    expect(pills.length).toBeGreaterThanOrEqual(1);
    for (const pill of pills) expect(pill).toHaveClass("crew-tag-am");
  });
});
