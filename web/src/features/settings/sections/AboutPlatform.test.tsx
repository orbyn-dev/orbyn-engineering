import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { holdFetch } from "../../../wire.test-support";
import { MaintenanceSection } from "../maintenance/Maintenance";

describe("the System & About card's platform subtitle", () => {
  for (const [value, drawn] of [["macos", "macOS"], ["windows", "Windows"], ["linux", "Linux"]] as const) {
    it(`draws ${value} as ${drawn} inside the version card subtitle`, async () => {
      installMockFetch().patchInfo({ platform: value });
      const { container } = render(<MaintenanceSection />);
      expect(await screen.findByText(drawn)).toBeVisible();
      expect(container.querySelector(".set-card .sub")).toHaveTextContent(drawn);
      expect(screen.queryByText("Platform")).toBeNull();
    });
  }

  it("draws an unknown platform as text, never as markup", async () => {
    installMockFetch().patchInfo({ platform: "<b>x</b>" });
    const { container } = render(<MaintenanceSection />);
    expect(await screen.findByText("<b>x</b>")).toBeVisible();
    expect(container.querySelector(".set-card .sub b")).toBeNull();
  });

  it("caps a very long unknown platform", async () => {
    installMockFetch().patchInfo({ platform: "z".repeat(200) });
    render(<MaintenanceSection />);
    expect(await screen.findByText(`${"z".repeat(80)}…`)).toBeVisible();
  });

  it("draws no platform subtitle before the info is read", async () => {
    installMockFetch();
    const info = holdFetch("GET", "/api/info");
    const { container } = render(<MaintenanceSection />);
    await waitFor(() => expect(info.signals.length).toBeGreaterThan(0));
    expect(container.querySelector(".set-card .sub")).toBeNull();
    expect(screen.queryByText(/Planned/)).toBeNull();
    info.release();
    expect(await screen.findByText("macOS")).toBeVisible();
  });

  it("keeps the logo card with version and platform subtitle", async () => {
    installMockFetch().patchInfo({ platform: "linux", version: "9.9.9" });
    const { container } = render(<MaintenanceSection />);
    expect(await screen.findByText("Orbyn Engineering 9.9.9")).toBeVisible();
    expect(container.querySelector(".set-card .sub")).toHaveTextContent("Linux");
  });
});
