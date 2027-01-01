import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { ErrorState } from "../../product/ui/states";
import { reloadPage } from "./pageReload";
import { isScreenCodeLoadError, ScreenBoundary } from "./ScreenBoundary";

vi.mock("./pageReload", () => ({ reloadPage: vi.fn() }));

const ThrowError = ({ error }: { error: unknown }) => {
  throw error;
};

/** A screen whose chunk never arrived: React throws the rejected import to the nearest boundary. */
const NoChunk = () => <ThrowError error={new Error("Failed to fetch dynamically imported module")} />;

function chunkError(name: string, message: string) {
  const error = new Error(message);
  error.name = name;
  return error;
}

class CustomImportError extends Error {}

function cyclicCauseError() {
  const first: Error & { cause?: unknown } = new Error("First error");
  const second: Error & { cause?: unknown } = new Error("Second error");
  first.cause = second;
  second.cause = first;
  return first;
}

afterEach(() => {
  document.querySelectorAll("dialog").forEach((dialog) => dialog.remove());
  vi.mocked(reloadPage).mockClear();
  vi.restoreAllMocks();
});

describe("isScreenCodeLoadError", () => {
  it.each([
    ["ChunkLoadError", chunkError("ChunkLoadError", "Loading chunk 12 failed.")],
    ["Custom Error subclass", new CustomImportError("Failed to fetch dynamically imported module: https://app.example/assets/Pulls.js")],
    ["Vite/Chrome dynamic import", new Error("Failed to fetch dynamically imported module: https://app.example/assets/Pulls.js")],
    ["WebKit/Safari module script", new TypeError("Importing a module script failed.")],
    ["Firefox dynamic import", new TypeError("error loading dynamically imported module: https://app.example/assets/Pulls.js")],
    ["Webpack JS chunk", new Error("Loading chunk 42 failed.")],
    ["Webpack CSS chunk", new Error("Loading CSS chunk 7 failed.")],
    ["Vite CSS preload", new Error("Unable to preload CSS for /assets/Pulls.css")],
    ["single cause wrapping chunk error", new Error("Screen load failed", { cause: new Error("Failed to fetch dynamically imported module") })],
    [
      "nested cause wrapping chunk error",
      new Error("Outer", { cause: new Error("Middle", { cause: chunkError("ChunkLoadError", "Loading chunk 3 failed.") }) }),
    ],
  ])("identifies %s as a screen code download failure", (_label, error) => {
    expect(isScreenCodeLoadError(error)).toBe(true);
  });

  it.each([
    ["render TypeError", new TypeError("secret internal path /Users/alice")],
    ["generic Error", new Error("Cannot read properties of undefined (reading 'items')")],
    ["unrelated chunk preview error", new Error("Error loading chunk preview")],
    ["ApiFailure", new ApiFailure("unexpected", "Failed to fetch dynamically imported module", 0)],
    ["ApiFailure cause", new Error("Wrapped failure", { cause: new ApiFailure("unexpected", "Failed to fetch dynamically imported module", 0) })],
    ["cyclic cause chain", cyclicCauseError()],
    ["plain object with ChunkLoadError shape", { name: "ChunkLoadError", message: "Loading chunk 12 failed." }],
    ["null", null],
    ["undefined", undefined],
    ["primitive string", "Failed to fetch dynamically imported module"],
    ["plain object", {}],
  ])("does not classify %s as missing screen code", (_label, error) => {
    expect(isScreenCodeLoadError(error)).toBe(false);
  });
});

describe("the boundary a deferred screen lands in", () => {
  it("draws the screen when its code arrives", () => {
    render(
      <ScreenBoundary>
        <p>Pulls</p>
      </ScreenBoundary>,
    );
    expect(screen.getByText("Pulls")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("answers a failed import with the error state and a reload instead of a blank window", () => {
    // React reports the error it caught; the test states the boundary's answer, not the log.
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(
      <ScreenBoundary>
        <NoChunk />
      </ScreenBoundary>,
    );
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("This screen did not open");
    expect(alert).toHaveTextContent("This screen's code did not arrive. Reload to open it again.");
    expect(alert).toHaveTextContent("screen_not_loaded");
    expect(screen.queryByText("Pulls")).toBeNull();
    screen.getByRole("button", { name: "Retry" }).click();
    expect(vi.mocked(reloadPage)).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["Failed to fetch dynamically imported module", new Error("Failed to fetch dynamically imported module: https://internal.example/chunk.js")],
    ["ChunkLoadError", chunkError("ChunkLoadError", "Loading chunk 99 failed: https://internal.example/chunk.js")],
    ["Importing a module script failed", new TypeError("Importing a module script failed.")],
    ["Unable to preload CSS", new Error("Unable to preload CSS for https://internal.example/style.css")],
  ])("keeps missing-code copy, focus, Escape, and Retry for %s", (_label, error) => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onScreen = vi.fn();
    const onClose = vi.fn();
    render(
      <ScreenBoundary screenKey="#/settings" onScreen={onScreen} onClose={onClose}>
        <ThrowError error={error} />
      </ScreenBoundary>,
    );
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("This screen did not open");
    expect(alert).toHaveTextContent("This screen's code did not arrive. Reload to open it again.");
    expect(alert).toHaveTextContent("screen_not_loaded");
    expect(alert).not.toHaveTextContent("internal.example");
    expect(onScreen).toHaveBeenCalledWith("#/settings");
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    screen.getByRole("button", { name: "Retry" }).click();
    expect(vi.mocked(reloadPage)).toHaveBeenCalledTimes(1);
  });

  it("shows neutral recovery copy without leaking exception details on a render failure", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onScreen = vi.fn();
    const onClose = vi.fn();
    render(
      <ScreenBoundary screenKey="#/threads/t1" onScreen={onScreen} onClose={onClose}>
        <ThrowError error={new TypeError("secret internal path /Users/alice")} />
      </ScreenBoundary>,
    );
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("This screen did not open");
    expect(alert).toHaveTextContent("Something went wrong while showing this screen. Reload to open it again.");
    expect(alert).toHaveTextContent("screen_render_failed");
    expect(alert).not.toHaveTextContent("This screen's code did not arrive");
    expect(alert).not.toHaveTextContent("screen_not_loaded");
    expect(document.body).not.toHaveTextContent("secret internal path");
    expect(document.body).not.toHaveTextContent("/Users/alice");
    expect(document.body).not.toHaveTextContent("TypeError");
    expect(onScreen).toHaveBeenCalledWith("#/threads/t1");
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    screen.getByRole("button", { name: "Retry" }).click();
    expect(vi.mocked(reloadPage)).toHaveBeenCalledTimes(1);
  });

  it("keeps a failed API read rendered inside the screen distinct from boundary failures", () => {
    const retryRead = vi.fn();
    const onScreen = vi.fn();
    render(
      <ScreenBoundary screenKey="#/threads/t1" onScreen={onScreen}>
        <ErrorState
          title="Couldn't load this thread"
          failure={new ApiFailure("http_500", "The server answered 500.", 500)}
          onRetry={retryRead}
        />
      </ScreenBoundary>,
    );
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("Couldn't load this thread");
    expect(alert).toHaveTextContent("The server answered 500.");
    expect(alert).toHaveTextContent("http_500");
    expect(alert).not.toHaveTextContent("This screen did not open");
    expect(alert).not.toHaveTextContent("screen_render_failed");
    expect(alert).not.toHaveTextContent("screen_not_loaded");
    expect(onScreen).not.toHaveBeenCalled();
    screen.getByRole("button", { name: "Retry" }).click();
    expect(retryRead).toHaveBeenCalledTimes(1);
    expect(vi.mocked(reloadPage)).not.toHaveBeenCalled();
  });

  it("resets its error state when remounted under a new key", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const view = render(
      <ScreenBoundary key="#/broken" screenKey="#/broken">
        <ThrowError error={new TypeError("secret internal path /Users/alice")} />
      </ScreenBoundary>,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("screen_render_failed");
    view.rerender(
      <ScreenBoundary key="#/healthy" screenKey="#/healthy">
        <p>Pulls</p>
      </ScreenBoundary>,
    );
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Pulls")).toBeInTheDocument();
  });

  it("reports the address whose screen failed, so focus follows the error state", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onScreen = vi.fn();
    render(
      <ScreenBoundary screenKey="#/pulls" onScreen={onScreen}>
        <NoChunk />
      </ScreenBoundary>,
    );
    expect(onScreen).toHaveBeenCalledWith("#/pulls");
  });

  it("closes Settings on Escape when the screen that answers the key never arrived", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onClose = vi.fn();
    render(
      <ScreenBoundary screenKey="#/settings" onScreen={vi.fn()} onClose={onClose}>
        <NoChunk />
      </ScreenBoundary>,
    );
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("leaves Escape to a dialog that owns it, and to every other key", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const dialog = document.createElement("dialog");
    dialog.setAttribute("open", "");
    document.body.append(dialog);
    const onClose = vi.fn();
    render(
      <ScreenBoundary screenKey="#/settings" onScreen={vi.fn()} onClose={onClose}>
        <NoChunk />
      </ScreenBoundary>,
    );
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.keyDown(document, { key: "Enter" });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("leaves Escape to the sidebar's thread search, which answers it without claiming the key", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    // The search field is beside Settings rather than under it, and it clears itself on Escape without
    // calling preventDefault, so the page that would have answered the key keeps the same exclusion.
    const search = document.createElement("input");
    search.type = "search";
    search.setAttribute("aria-label", "Search threads");
    document.body.append(search);
    const onClose = vi.fn();
    render(
      <ScreenBoundary screenKey="#/settings" onScreen={vi.fn()} onClose={onClose}>
        <NoChunk />
      </ScreenBoundary>,
    );
    fireEvent.keyDown(search, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    search.remove();
  });

  it("leaves Escape to an open menu", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    const item = document.createElement("button");
    menu.append(item);
    document.body.append(menu);
    const onClose = vi.fn();
    render(
      <ScreenBoundary screenKey="#/settings" onScreen={vi.fn()} onClose={onClose}>
        <NoChunk />
      </ScreenBoundary>,
    );
    fireEvent.keyDown(item, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    menu.remove();
  });
});
