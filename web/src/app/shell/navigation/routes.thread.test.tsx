import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";


afterEach(() => {
  vi.doUnmock("../../../features/thread");
  vi.resetModules();
  vi.restoreAllMocks();
});

it("loads chat only on its route and reports focus after the requested thread mounts", async () => {
  const imported = vi.fn(() => ({ ThreadView: ({ id }: { id: string }) => <h1>{id}</h1> }));
  vi.doMock("../../../features/thread", imported);
  const { RouteView } = await import("../routes");
  const onScreen = vi.fn();
  const view = render(<RouteView route={{ name: "not-found", path: "missing" }} needsProject={false} onScreen={onScreen} />);
  expect(imported).not.toHaveBeenCalled();
  onScreen.mockClear();
  const chat = (id: string) => <RouteView route={{ name: "thread", id }} needsProject={false} onScreen={onScreen} />;
  view.rerender(chat("one"));
  expect(onScreen).not.toHaveBeenCalled();
  expect(await screen.findByRole("heading", { name: "one" })).toBeVisible();
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/threads/one"));
  view.rerender(chat("two"));
  expect(await screen.findByRole("heading", { name: "two" })).toBeVisible();
  expect(screen.queryByText("Opening the page")).toBeNull();
  await waitFor(() => expect(onScreen).toHaveBeenLastCalledWith("#/threads/two"));
  view.unmount();
  render(chat("one"));
  expect(await screen.findByRole("heading", { name: "one" })).toBeVisible();
  expect(screen.queryByText("Opening the page")).toBeNull();
});

it("a failed direct chat import keeps the reload action and allows navigation away", async () => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.doMock("../../../features/thread", () => { throw new Error("Missing chat chunk"); });
  const { RouteView } = await import("../routes");
  const onScreen = vi.fn();
  const view = render(<RouteView route={{ name: "thread", id: "failed" }} needsProject={false} onScreen={onScreen} />);
  expect(await screen.findByRole("alert")).toHaveTextContent("This screen did not open");
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/threads/failed"));
  view.rerender(<RouteView route={{ name: "not-found", path: "missing" }} needsProject={false} onScreen={onScreen} />);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByText("Page not found")).toBeVisible();
});
