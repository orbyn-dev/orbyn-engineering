import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import { Guidance } from "./Report";

const preview: FuturesExperiment = {
  projectId: "p1", id: "ex1", status: "proposed", operation: {kind: "paradox", fixture: "theme"},
  revision: "a1b2c3", digest: "proof1", createdAt: "2026-12-13T01:00:00Z", updatedAt: "2026-12-13T01:00:00Z",
  dna: {available: true, profile: "default", skills: []},
};

it("never shows a full verified-read badge for a capped partial MCP read", async () => {
  const user = userEvent.setup();
  render(
    <Guidance record={{
      ...preview,
      dna: {
        available: true,
        profile: "default",
        skills: [
          { name: "how", state: "selected", read: "partial_mcp", satisfiedState: "verified", revision: "abcdef1234567890", check: "Trace saved state" },
        ],
      },
    }} />,
  );
  await user.click(screen.getByText("Skills · 1 selected"));
  expect(screen.getByText("Partial read")).toBeVisible();
  expect(screen.queryByText("Verified read")).toBeNull();
});
