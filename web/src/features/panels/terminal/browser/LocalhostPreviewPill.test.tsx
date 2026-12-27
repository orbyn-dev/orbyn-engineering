import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import { useUi } from "../../../../product/state/ui";
import * as service from "../../api";
import { LocalhostPreviewPill } from "./LocalhostPreviewPill";

const originalUi = useUi.getState();
const previousHash = window.location.hash;

function selectThread(id: string) {
  window.history.replaceState(null, "", `#/threads/${id}`);
  useWorkspace.setState({ threads: { [id]: { id, project_id: "project-1" } as Thread } });
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.history.replaceState(null, "", previousHash || "#/");
  useWorkspace.setState({ threads: {} });
  useUi.setState(originalUi);
});

describe("LocalhostPreviewPill", () => {
  it("renders nothing when no loopback URLs are detected", () => {
    const { container } = render(<LocalhostPreviewPill threadId="thread-1" urls={[]} />);
    expect(container.firstChild).toBeNull();
  });

  it("opens the latest detected localhost URL in the in-app browser preview", async () => {
    selectThread("thread-1");
    useUi.setState({ linkTarget: "in-app", previewRequest: null });
    const open = vi.spyOn(service, "openPreview").mockResolvedValue({ id: "tab-99" } as never);

    render(
      <LocalhostPreviewPill
        threadId="thread-1"
        urls={["http://localhost:3000", "http://127.0.0.1:5173/app"]}
      />,
    );

    const button = screen.getByRole("button", { name: "Open in browser: 127.0.0.1:5173" });
    expect(button).toHaveTextContent("Open in browser");
    expect(button).toHaveTextContent("127.0.0.1:5173");
    expect(button.getAttribute("aria-label")?.startsWith("Open in browser")).toBe(true);

    fireEvent.click(button);

    await waitFor(() => {
      expect(open).toHaveBeenCalledWith("thread-1", expect.objectContaining({ url: "http://127.0.0.1:5173/app" }));
      expect(useUi.getState().previewRequest).toEqual({ tabId: "tab-99" });
    });
  });

  it("does not navigate the browser if the user switches threads before openPreview resolves", async () => {
    selectThread("thread-1");
    useUi.setState({ linkTarget: "in-app", previewRequest: null });
    let resolvePreview!: (tab: { id: string }) => void;
    vi.spyOn(service, "openPreview").mockReturnValue(
      new Promise((resolve) => {
        resolvePreview = resolve as (tab: { id: string }) => void;
      }) as never,
    );

    render(<LocalhostPreviewPill threadId="thread-1" urls={["http://localhost:5173"]} />);
    fireEvent.click(screen.getByRole("button", { name: "Open in browser: localhost:5173" }));

    selectThread("thread-2");
    resolvePreview({ id: "tab-stale" });
    await Promise.resolve();

    expect(useUi.getState().previewRequest).toBeNull();
  });

  it("opens externally when linkTarget is system", () => {
    selectThread("thread-1");
    useUi.setState({ linkTarget: "system" });
    const openWindow = vi.spyOn(window, "open").mockReturnValue(null);

    render(<LocalhostPreviewPill threadId="thread-1" urls={["http://localhost:4173"]} />);
    fireEvent.click(screen.getByRole("button", { name: "Open in browser: localhost:4173" }));

    expect(openWindow).toHaveBeenCalledExactlyOnceWith("http://localhost:4173", "_blank", "noopener,noreferrer");
  });
});
