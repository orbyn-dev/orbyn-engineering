import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Minimap, type MinimapItem } from "./Minimap";

it("keeps 5,000 prompts reachable from one control and bounds scroll work and markers", () => {
  const items: MinimapItem[] = Array.from({ length: 5000 }, (_, index) => ({ key: String(index), text: `Prompt ${index}` }));
  items.splice(50, 0, { key: "denied", text: "Failed", kind: "failed" });
  items.splice(2051, 0, { key: "approval", text: "Approve?", kind: "ask" });
  const locate = vi.fn((key: string) => Number(key) * 20);
  const goTo = vi.fn();
  const scroller = document.createElement("div");
  const { container } = render(<Minimap items={items} scroller={{ current: scroller }} locate={locate} goTo={goTo} revision={0} />);
  expect(container.querySelectorAll("*").length).toBeLessThan(12);
  expect(container.querySelector('[data-kind="failed"]')).toBeInTheDocument();
  expect(container.querySelector('[data-kind="ask"]')).toBeInTheDocument();
  const slider = screen.getByRole("slider", { name: "Go to prompt" });
  expect(slider).toHaveAttribute("max", "4999");
  locate.mockClear();
  scroller.scrollTop = 3030 * 20;
  fireEvent.scroll(scroller);
  expect(locate.mock.calls.length).toBeLessThanOrEqual(13);
  expect(slider).toHaveAttribute("aria-valuetext", "3031 of 5000: Prompt 3030");
  fireEvent.change(slider, { target: { value: "4999" } });
  expect(goTo).toHaveBeenCalledWith("4999");
  fireEvent.change(slider, { target: { value: "0" } });
  expect(goTo).toHaveBeenCalledWith("0");
});
