import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { useCrewHref } from "./nav";
import { PreviewNav } from "./preview-nav";

function BacktestSettingsLink() {
  const href = useCrewHref();
  return <a href={href({ page: "backtest" })}>Settings</a>;
}

it("points the preview backtest Settings link at the sample settings frame", () => {
  render(<PreviewNav><BacktestSettingsLink /></PreviewNav>);
  expect(screen.getByRole("link", { name: "Settings" })).toHaveAttribute("href", "#/preview/crew/backtest-settings");
});
