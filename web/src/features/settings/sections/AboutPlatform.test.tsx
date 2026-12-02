import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { holdFetch } from "../../../wire.test-support";
import { AboutSection } from "./AboutSection";

const platformRow = () => screen.queryByText("Platform")?.closest(".setting-line") ?? null;

describe("the About card's Platform row", () => {
  for (const [value, drawn] of [["macos", "macOS"], ["windows", "Windows"], ["linux", "Linux"]] as const) {
    it(`draws ${value} as ${drawn}`, async () => {
      installMockFetch().patchInfo({ platform: value });
      render(<AboutSection />);
      expect(await screen.findByText("Platform")).toBeVisible();
      expect(platformRow()).toHaveTextContent(drawn);
      expect(platformRow()?.textContent).toBe(`Platform${drawn}`);
    });
  }

  it("draws an unknown platform as text, never as markup", async () => {
    installMockFetch().patchInfo({ platform: "<b>x</b>" });
    const { container } = render(<AboutSection />);
    expect(await screen.findByText("<b>x</b>")).toBeVisible();
    expect(container.querySelector(".setting-line b")).toBeNull();
  });

  it("caps a very long unknown platform", async () => {
    installMockFetch().patchInfo({ platform: "z".repeat(200) });
    render(<AboutSection />);
    expect(await screen.findByText(`${"z".repeat(80)}…`)).toBeVisible();
  });

  it("draws no Platform row before the info is read", async () => {
    installMockFetch();
    const info = holdFetch("GET", "/api/info");
    render(<AboutSection />);
    await waitFor(() => expect(info.signals.length).toBeGreaterThan(0));
    expect(screen.queryByText("Platform")).toBeNull();
    expect(screen.queryByText(/Planned/)).toBeNull();
    info.release();
    expect(await screen.findByText("Platform")).toBeVisible();
  });

  it("keeps the logo card beside the row", async () => {
    installMockFetch().patchInfo({ platform: "linux", version: "9.9.9" });
    render(<AboutSection />);
    expect(await screen.findByText("Orbyn Engineering 9.9.9")).toBeVisible();
    expect(await screen.findByText("Platform")).toBeVisible();
  });
});
