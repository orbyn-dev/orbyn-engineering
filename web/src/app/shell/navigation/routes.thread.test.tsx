import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

async function observeStream() {
  const stop = vi.fn();
  const follow = vi.spyOn(await import("../../../api/sse"), "followThread").mockReturnValue(stop);
  return { follow, stop };
}

afterEach(() => {
  vi.doUnmock("../../../features/thread");
  vi.resetModules();
  vi.restoreAllMocks();
});

it("loads chat only on its route and reports focus after the requested thread mounts", async () => {
  const { follow, stop } = await observeStream();
  let release!: () => void;
  const chunk = new Promise<void>((resolve) => { release = resolve; });
  const imported = vi.fn(async () => {
    await chunk;
    return { ThreadView: ({ id }: { id: string }) => <h1>{id}</h1> };
  });
  vi.doMock("../../../features/thread", imported);
  const { RouteView } = await import("../routes");
  const onScreen = vi.fn();
  const view = render(<RouteView route={{ name: "not-found", path: "missing" }} needsProject={false} onScreen={onScreen} />);
  expect(imported).not.toHaveBeenCalled();
  expect(follow).not.toHaveBeenCalled();
  onScreen.mockClear();
  const chat = (id: string) => <RouteView route={{ name: "thread", id }} needsProject={false} onScreen={onScreen} />;
  view.rerender(chat("one"));
  await waitFor(() => expect(imported).toHaveBeenCalled());
  expect(follow).toHaveBeenCalledWith("one", expect.anything());
  expect(onScreen).not.toHaveBeenCalled();
  release();
  expect(await screen.findByRole("heading", { name: "one" })).toBeVisible();
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/threads/one"));
  expect(follow).toHaveBeenCalledTimes(1);
  expect(stop).not.toHaveBeenCalled();
  view.rerender(chat("two"));
  expect(stop).toHaveBeenCalledTimes(1);
  expect(follow).toHaveBeenLastCalledWith("two", expect.anything());
  expect(await screen.findByRole("heading", { name: "two" })).toBeVisible();
  expect(screen.queryByText("Opening the page")).toBeNull();
  await waitFor(() => expect(onScreen).toHaveBeenLastCalledWith("#/threads/two"));
  view.unmount();
  expect(stop).toHaveBeenCalledTimes(2);
  render(chat("one"));
  expect(await screen.findByRole("heading", { name: "one" })).toBeVisible();
  expect(screen.queryByText("Opening the page")).toBeNull();
});

it("a failed direct chat import keeps the reload action and allows navigation away", async () => {
  const { stop } = await observeStream();
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.doMock("../../../features/thread", () => {
    throw new TypeError("Failed to fetch dynamically imported module: https://app.example/assets/thread.js");
  });
  const { RouteView } = await import("../routes");
  const onScreen = vi.fn();
  const view = render(<RouteView route={{ name: "thread", id: "failed" }} needsProject={false} onScreen={onScreen} />);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("This screen did not open");
  expect(alert).toHaveTextContent("This screen's code did not arrive. Reload to open it again.");
  expect(alert).toHaveTextContent("screen_not_loaded");
  expect(alert).not.toHaveTextContent("app.example");
  await waitFor(() => expect(stop).toHaveBeenCalledTimes(1));
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/threads/failed"));
  view.rerender(<RouteView route={{ name: "not-found", path: "missing" }} needsProject={false} onScreen={onScreen} />);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByText("Page not found")).toBeVisible();
});

it("a ThreadView render crash shows neutral recovery copy without leaking exception details", async () => {
  const { stop } = await observeStream();
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  vi.doMock("../../../features/thread", () => ({
    ThreadView: () => {
      throw new TypeError("secret internal path /Users/alice");
    },
  }));
  const { RouteView } = await import("../routes");
  const onScreen = vi.fn();
  const view = render(<RouteView route={{ name: "thread", id: "crashed" }} needsProject={false} onScreen={onScreen} />);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("This screen did not open");
  expect(alert).toHaveTextContent("Something went wrong while showing this screen. Reload to open it again.");
  expect(alert).toHaveTextContent("screen_render_failed");
  expect(alert).not.toHaveTextContent("This screen's code did not arrive");
  expect(alert).not.toHaveTextContent("screen_not_loaded");
  expect(document.body).not.toHaveTextContent("secret internal path");
  expect(document.body).not.toHaveTextContent("/Users/alice");
  await waitFor(() => expect(stop).toHaveBeenCalledTimes(1));
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/threads/crashed"));
  view.rerender(<RouteView route={{ name: "not-found", path: "missing" }} needsProject={false} onScreen={onScreen} />);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.getByText("Page not found")).toBeVisible();
});
