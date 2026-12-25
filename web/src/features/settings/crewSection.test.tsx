import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../mock/api";
import { useConnection } from "../../product/state/connection";
import { installMockFetch } from "../../test-support";
import { SettingsPage } from "./SettingsPage";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: false });
  window.location.hash = "";
});

describe("the Crew & Bots tab of Settings", () => {
  it("is always listed as the 2nd tab of the 7-tab consolidated Settings navigation", async () => {
    mock.reset("crew");
    useConnection.setState({ crewPreview: true });
    render(<SettingsPage section={null} onClose={() => undefined} />);
    const link = await screen.findByRole("link", { name: "Crew & Bots" });
    expect(link).toHaveAttribute("href", "#/settings/crew");
  });

  it("renders Default team template when Crew & Bots is opened", async () => {
    mock.reset("crew");
    useConnection.setState({ crewPreview: true });
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("heading", { name: "Default team template" })).toBeVisible();
  });
});
