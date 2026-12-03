import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { Markdown } from "./Markdown";
import { Lightbox, MediaDialog } from "./MarkdownMedia";

const toastTexts = () => useUi.getState().toasts.map((toast) => toast.text);

beforeEach(() => {
  useUi.setState({ toasts: [] });
  window.location.hash = "#/threads/t1";
});

afterEach(() => {
  Reflect.deleteProperty(navigator, "clipboard");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Lightbox", () => {
  it("opens a page's own image with a link to open it, and closes from its button, Escape and cancel", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<Lightbox src="https://cdn.example.com/pic.png" alt="Pic" onClose={onClose} />);
    expect(screen.getByRole("dialog", { name: "Pic" })).toBeInTheDocument();
    const open = screen.getByText("Open in new tab");
    expect(open).toHaveAttribute("href", "https://cdn.example.com/pic.png");
    expect(open).toHaveAttribute("target", "_blank");
    expect(screen.queryByText("Save")).toBeNull();
    expect(screen.queryByText(/\d of \d/)).toBeNull();
    await user.click(screen.getByLabelText("Close"));
    expect(onClose).toHaveBeenCalledTimes(1);
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }))).toBe(false);
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it("names an image without alt text Image and saves a blob under the alt text", () => {
    const view = render(<Lightbox src="blob:http://localhost/1" alt="" onClose={() => undefined} />);
    expect(screen.getByRole("dialog", { name: "Image" })).toBeInTheDocument();
    expect(screen.getByText("Save")).toHaveAttribute("download", "image");
    expect(screen.getByLabelText("Copy link")).toBeDisabled();
    view.unmount();
    render(<Lightbox src="blob:http://localhost/2" alt="Chart" onClose={() => undefined} />);
    expect(screen.getByText("Save")).toHaveAttribute("download", "Chart");
    expect(screen.getByText("Save")).toHaveAttribute("href", "blob:http://localhost/2");
  });

  it("says the image is unavailable when it cannot be loaded", () => {
    render(<Lightbox src="/img/gone.png" alt="Gone" onClose={() => undefined} />);
    fireEvent.error(document.querySelector(".lightbox-stage img")!);
    expect(screen.getByText("Image unavailable · Gone")).toBeInTheDocument();
    expect(document.querySelector(".lightbox-stage img")).toBeNull();
  });

  it("renders nothing for an index outside the items", () => {
    render(<MediaDialog items={[]} index={0} onClose={() => undefined} />);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not run the navigation keys with one item", async () => {
    const user = userEvent.setup();
    render(<Lightbox src="/img/a.png" alt="A" onClose={() => undefined} />);
    await user.keyboard("{ArrowRight}{ArrowLeft}");
    expect(screen.getByRole("dialog", { name: "A" })).toBeInTheDocument();
  });

  it("wraps around the gallery and shows the next item after a failed one", async () => {
    const user = userEvent.setup();
    render(
      <MediaDialog
        items={[
          { kind: "image", src: "/img/a.png", alt: "A" },
          { kind: "image", src: "/img/b.png", alt: "B" },
        ]}
        index={0}
        onClose={() => undefined}
      />,
    );
    fireEvent.error(document.querySelector(".lightbox-stage img")!);
    expect(screen.getByText("Image unavailable · A")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Previous"));
    expect(screen.getByText("2 of 2")).toBeInTheDocument();
    expect(document.querySelector(".lightbox-stage img")).toHaveAttribute("alt", "B");
    await user.click(screen.getByLabelText("Next"));
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
  });

  it("keeps each item's own zoom and clamps it", async () => {
    const user = userEvent.setup();
    render(
      <MediaDialog
        items={[
          { kind: "image", src: "/img/a.png", alt: "A" },
          { kind: "image", src: "/img/b.png", alt: "B" },
        ]}
        index={0}
        onClose={() => undefined}
      />,
    );
    for (let at = 0; at < 14; at += 1) await user.click(screen.getByLabelText("Zoom in"));
    expect(screen.getByText("400%")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Next"));
    expect(screen.getByText("100%")).toBeInTheDocument();
    for (let at = 0; at < 6; at += 1) await user.click(screen.getByLabelText("Zoom out"));
    expect(screen.getByText("25%")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Previous"));
    expect(screen.getByText("400%")).toBeInTheDocument();
  });
});

describe("copy actions", () => {
  it("says why the link could not be copied", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn()
      .mockRejectedValueOnce(new Error("Permission denied."))
      .mockRejectedValueOnce("nope");
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Lightbox src="https://cdn.example.com/pic.png" alt="Pic" onClose={() => undefined} />);
    await user.click(screen.getByLabelText("Copy link"));
    await waitFor(() => expect(toastTexts()).toContain("Couldn't copy the link. Permission denied."));
    await user.click(screen.getByLabelText("Copy link"));
    await waitFor(() => expect(toastTexts()).toContain("Couldn't copy the link. Something went wrong."));
  });

  it("says Link copied for an address", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Lightbox src="https://cdn.example.com/pic.png" alt="Pic" onClose={() => undefined} />);
    await user.click(screen.getByLabelText("Copy link"));
    expect(writeText).toHaveBeenCalledWith("https://cdn.example.com/pic.png");
    await waitFor(() => expect(toastTexts()).toContain("Link copied"));
  });

  describe("the image", () => {
    let writer: (items: { items: Record<string, Promise<Blob>> }[]) => Promise<void> = async () => undefined;
    const stubClipboard = (write: typeof writer) => {
      writer = write;
      vi.stubGlobal("ClipboardItem", class {
        constructor(readonly items: Record<string, Promise<Blob>>) {
          for (const bytes of Object.values(items)) bytes.catch(() => undefined);
        }
      });
    };
    const settle = async (items: { items: Record<string, Promise<Blob>> }[]) => { await items[0]!.items["image/png"]; };
    const stubFetch = (blob: Blob, init: { ok?: boolean; status?: number } = {}) =>
      vi.stubGlobal("fetch", vi.fn(async () => ({ ok: init.ok ?? true, status: init.status ?? 200, blob: async () => blob })));
    const copy = async () => {
      const user = userEvent.setup();
      Object.defineProperty(navigator, "clipboard", { value: { write: writer }, configurable: true });
      render(<Lightbox src="/img/a.webp" alt="A" onClose={() => undefined} />);
      await user.click(screen.getByLabelText("Copy image"));
    };

    it("says so when the service refuses the bytes", async () => {
      stubClipboard(settle);
      stubFetch(new Blob([]), { ok: false, status: 404 });
      await copy();
      await waitFor(() => expect(toastTexts()).toContain("Couldn't copy the image. The image answered 404."));
    });

    it("says so when the browser refuses the clipboard write", async () => {
      stubClipboard(async () => { throw new Error("Not allowed."); });
      stubFetch(new Blob([], { type: "image/png" }));
      await copy();
      await waitFor(() => expect(toastTexts()).toContain("Couldn't copy the image. Not allowed."));
    });

    it("redraws another image type as PNG before copying it", async () => {
      const written: Blob[] = [];
      stubClipboard(async (items) => { written.push(await items[0]!.items["image/png"]!); });
      stubFetch(new Blob(["x"], { type: "image/webp" }));
      const close = vi.fn();
      vi.stubGlobal("createImageBitmap", vi.fn(async () => ({ width: 3, height: 2, close })));
      const drawImage = vi.fn();
      vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ drawImage } as unknown as CanvasRenderingContext2D);
      vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation((done) => done(new Blob(["png"], { type: "image/png" })));
      await copy();
      await waitFor(() => expect(toastTexts()).toContain("Image copied"));
      expect(written[0]?.type).toBe("image/png");
      expect(drawImage).toHaveBeenCalledTimes(1);
      expect(close).toHaveBeenCalledTimes(1);
    });

    it("says so when the browser cannot redraw the image", async () => {
      stubClipboard(settle);
      stubFetch(new Blob(["x"], { type: "image/webp" }));
      vi.stubGlobal("createImageBitmap", undefined);
      await copy();
      await waitFor(() => expect(toastTexts()).toContain("Couldn't copy the image. This browser cannot redraw the image."));
    });

    it("says so, and frees the bitmap, when there is no canvas context", async () => {
      stubClipboard(settle);
      stubFetch(new Blob(["x"], { type: "image/webp" }));
      const close = vi.fn();
      vi.stubGlobal("createImageBitmap", vi.fn(async () => ({ width: 1, height: 1, close })));
      vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
      await copy();
      await waitFor(() => expect(toastTexts()).toContain("Couldn't copy the image. This browser cannot redraw the image."));
      expect(close).toHaveBeenCalledTimes(1);
    });

    it("says so, and frees the bitmap, when no PNG comes out of the canvas", async () => {
      stubClipboard(settle);
      stubFetch(new Blob(["x"], { type: "image/webp" }));
      const close = vi.fn();
      vi.stubGlobal("createImageBitmap", vi.fn(async () => ({ width: 1, height: 1, close })));
      vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ drawImage: vi.fn() } as unknown as CanvasRenderingContext2D);
      vi.spyOn(HTMLCanvasElement.prototype, "toBlob").mockImplementation((done) => done(null));
      await copy();
      await waitFor(() => expect(toastTexts()).toContain("Couldn't copy the image. This browser cannot redraw the image."));
      expect(close).toHaveBeenCalledTimes(1);
    });
  });
});

describe("a video in a message", () => {
  it("opens from its own expand button and shows the video with the gallery's controls", async () => {
    const user = userEvent.setup();
    render(<Markdown text="![clip](out/run.mp4)" />);
    expect(document.querySelector(".md-video video")).toHaveAttribute("aria-label", "clip");
    await user.click(screen.getByRole("button", { name: "Expand clip" }));
    const dialog = screen.getByRole("dialog", { name: "clip" });
    expect(dialog.querySelector("video")).toHaveAttribute("controls");
    expect(screen.getByLabelText("Zoom in")).toBeDisabled();
    expect(screen.getByLabelText("Zoom out")).toBeDisabled();
    await user.click(screen.getByLabelText("Close"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("names the video Video when its alt text is empty, and falls back to a sentence when it cannot load in the dialog", async () => {
    const user = userEvent.setup();
    render(<Markdown text="![](out/run.mp4)" />);
    await user.click(screen.getByRole("button", { name: "Expand video" }));
    expect(screen.getByRole("dialog", { name: "Video" })).toBeInTheDocument();
    fireEvent.error(document.querySelector(".lightbox-stage video")!);
    expect(screen.getByText("Video unavailable")).toBeInTheDocument();
  });
});
