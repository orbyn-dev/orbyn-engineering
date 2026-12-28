import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { SemStatusPanel } from "./SemStatusPanel";

describe("SemStatusPanel status pill", () => {
  it("renders Check failed instead of Not bundled in dev when readStatus rejects", async () => {
    render(<SemStatusPanel readStatus={() => Promise.reject(new Error("boom"))} />);
    expect(await screen.findByText("Check failed")).toBeVisible();
    expect(screen.getByText("Could not check local sem status")).toBeVisible();
    expect(screen.queryByText("Not bundled in dev")).toBeNull();
  });

  it("renders Not bundled in dev when readStatus reports unavailable in dev", async () => {
    render(
      <SemStatusPanel
        readStatus={() =>
          Promise.resolve({
            available: false,
            source: "unavailable",
            local_only: true,
            version: null,
            pinned_version: "0.1.0",
            pinned_commit: "abcdef1234567",
            reason: "missing in dev",
          })
        }
      />,
    );
    expect(await screen.findByText("Not bundled in dev")).toBeVisible();
    expect(screen.queryByText("Check failed")).toBeNull();
  });
});
