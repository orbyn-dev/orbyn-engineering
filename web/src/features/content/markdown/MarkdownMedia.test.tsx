import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Markdown } from "./Markdown";
import { mediaCopyTarget, mediaSaveUrl, resolveMediaSource, workspacePath } from "./mediaSource";

const atThread = () => {
  window.location.hash = "#/threads/t1";
};

const thread: Thread = {
  id: "t1",
  project_id: "p",
  title: "Thread",
  engine: "codex",
  model: null,
  cwd: "/Users/me/checkout",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const toastTexts = () => useUi.getState().toasts.map((toast) => toast.text);

afterEach(() => {
  Reflect.deleteProperty(navigator, "clipboard");
  vi.unstubAllGlobals();
});

describe("media sources", () => {
  it("uses the native service origin and keeps its token out of Copy link", () => {
    sessionStorage.setItem("orbyn.token", "launch-token");
    vi.stubGlobal("window", { location: {
      protocol: "tauri:", hostname: "localhost", port: "",
      search: "?service_origin=http%3A%2F%2F127.0.0.1%3A4321",
    } });
    try {
      const item = resolveMediaSource("https://example.com/a.png?q=1&name=a", "a", null)!;
      const src = new URL(item.src);
      expect(src.origin).toBe("http://127.0.0.1:4321");
      expect(src.pathname).toBe("/api/media/image");
      expect(src.searchParams.get("token")).toBe("launch-token");
      expect(src.searchParams.get("url")).toBe("https://example.com/a.png?q=1&name=a");
      expect(mediaCopyTarget(item)).toBe("https://example.com/a.png?q=1&name=a");
    } finally {
      sessionStorage.removeItem("orbyn.token");
      vi.unstubAllGlobals();
    }
  });
  it("normalises separators and keeps a path inside the thread's root", () => {
    expect(workspacePath("docs\\shot.png", null)).toBe("docs/shot.png");
    expect(workspacePath("./out/run.mp4", null)).toBe("out/run.mp4");
    expect(workspacePath("/repo/docs/a.png", "/repo/")).toBe("docs/a.png");
    expect(workspacePath("C:\\repo\\docs\\a.png", "c:/repo")).toBe("docs/a.png");
    expect(workspacePath("/elsewhere/a.png", "/repo")).toBeNull();
    expect(workspacePath("/repo", "/repo")).toBeNull();
    expect(workspacePath("docs/a.png", null)).toBe("docs/a.png");
  });

  it("refuses a scheme that is not a drive letter", () => {
    expect(workspacePath("data:image/png;base64,AAAA", null)).toBeNull();
    expect(workspacePath("javascript:alert/x.png", null)).toBeNull();
    expect(workspacePath("file:///repo/a.png", null)).toBeNull();
    expect(workspacePath("docs/a b.png", null)).toBeNull();
  });

  it("decodes local Markdown destinations once before matching the checkout", () => {
    expect(workspacePath("docs/my%20shot.png", null)).toBe("docs/my shot.png");
    expect(workspacePath("C:/work/my%20checkout/docs/my%20shot.png", "C:/work/my checkout"))
      .toBe("docs/my shot.png");
    expect(workspacePath("C%3A%5Cwork%5Cmy%20checkout%5Cdocs%5Cmy%20shot.png", "C:\\work\\my checkout"))
      .toBe("docs/my shot.png");
    expect(workspacePath("/work/my%20checkout/shot.png", "/work/my checkout")).toBe("shot.png");
    expect(workspacePath("docs/literal%2520.png", null)).toBe("docs/literal%20.png");
    expect(workspacePath("/repo/a%2520b/x.png", "/repo/a%20b")).toBe("x.png");
    expect(workspacePath("..%2Fsecret.png", "/repo")).toBe("../secret.png");
    expect(workspacePath("/repo/..%2Fsecret.png", "/repo")).toBe("../secret.png");
  });

  it("keeps malformed escapes literal without partially decoding the filename", () => {
    for (const source of ["docs/100%.png", "docs/bad%ZZ.png", "docs/bad%FF.png", "docs/my%20bad%ZZ.png"]) {
      expect(workspacePath(source, null)).toBe(source);
    }
  });

  it("checks decoded paths for controls, schemes and the checkout root", () => {
    for (const source of ["docs/a%00.png", "docs/a%0A.png", "docs/a%7F.png", "docs/a%C2%85.png",
      "javascript%3Aalert%2Fx.png", "data%3Aimage/png,x.png", "https%3A%2F%2Fevil/a.png", "/elsewhere/a%20b.png"]) {
      expect(workspacePath(source, "/work/checkout"), source).toBeNull();
    }
    expect(workspacePath("javascript%253Aalert/x.png", null)).toBe("javascript%3Aalert/x.png");
  });

  it("transport-encodes checkout paths and proxies remote images", () => {
    const scoped = { id: "t1", cwd: "/work/checkout" };
    const item = resolveMediaSource("docs/my%20shot.png", "shot", scoped);
    expect(item?.path).toBe("docs/my shot.png");
    expect(item?.src).toBe("/api/threads/t1/files/raw?path=docs%2Fmy+shot.png");
    expect(new URL(item!.src, "http://localhost").searchParams.get("path")).toBe("docs/my shot.png");
    expect(resolveMediaSource("docs/100%2520.png", "shot", scoped)?.src)
      .toBe("/api/threads/t1/files/raw?path=docs%2F100%2520.png");
    expect(resolveMediaSource("https://example.com/my%20shot.png", "shot", scoped)?.src)
      .toBe("/api/media/image?url=https%3A%2F%2Fexample.com%2Fmy%2520shot.png");
    expect(resolveMediaSource("https://example.com/100%2520.png", "shot", scoped)?.src)
      .toBe("/api/media/image?url=https%3A%2F%2Fexample.com%2F100%252520.png");
  });

  it("resolves only images and videos of the thread's checkout", () => {
    const scoped = { id: "t1", cwd: "/Users/me/checkout" };
    expect(resolveMediaSource("docs/a.png", "a", scoped)).toMatchObject({
      kind: "image",
      src: "/api/threads/t1/files/raw?path=docs%2Fa.png",
      path: "docs/a.png",
      threadId: "t1",
    });
    expect(resolveMediaSource("out/run.mp4", "", scoped)?.kind).toBe("video");
    expect(resolveMediaSource("docs/report.pdf", "a", scoped)).toBeNull();
    expect(resolveMediaSource("docs/a.png", "a", null)).toBeNull();
    expect(resolveMediaSource("https://example.com/a.png", "a", null)).toMatchObject({
      kind: "image",
      src: "/api/media/image?url=https%3A%2F%2Fexample.com%2Fa.png",
      remoteUrl: "https://example.com/a.png",
    });
  });

  it("plays a remote video file and refuses a scheme that is not a page load", () => {
    expect(resolveMediaSource("https://example.com/clip.mp4?v=1", "a", null)?.kind).toBe("video");
    expect(resolveMediaSource("https://example.com/a.png", "a", null)?.kind).toBe("image");
    expect(resolveMediaSource("mailto:ada@example.com", "a", null)).toBeNull();
  });

  it("reads a named repository's media from that repository and never from the thread's checkout", () => {
    const foreign = { id: "t1", cwd: "/work/threads/7", repoId: "planner" };
    const item = resolveMediaSource("art/plan.png", "plan", foreign)!;
    expect(item).toMatchObject({ kind: "image", path: "art/plan.png", threadId: "t1", repoId: "planner" });
    expect(new URL(item.src, "http://localhost").searchParams.get("repo_id")).toBe("planner");
    expect(new URL(mediaSaveUrl(item)!, "http://localhost").searchParams.get("repo_id")).toBe("planner");
    // The task folder holds every worktree, so an absolute path is not one repository's: it stays text rather
    // than reading the primary or another worktree's same-named file.
    expect(resolveMediaSource("/work/threads/7/planner/art/plan.png", "plan", foreign)).toBeNull();
    expect(resolveMediaSource("/work/threads/7/art/plan.png", "plan", foreign)).toBeNull();
    // Remote media names no repository, as for any message.
    expect(resolveMediaSource("https://example.com/a.png", "a", foreign)).toMatchObject({
      src: "/api/media/image?url=https%3A%2F%2Fexample.com%2Fa.png",
    });
    expect(resolveMediaSource("https://example.com/a.png", "a", foreign)).not.toHaveProperty("repoId");
  });
});

describe("media in messages", () => {
  it("serves a workspace image from the thread's raw route", () => {
    atThread();
    const { container } = render(<Markdown text="![shot](docs/shot.png)" />);
    const image = container.querySelector("img");
    expect(image).toHaveAttribute("src", "/api/threads/t1/files/raw?path=docs%2Fshot.png");
    expect(image).toHaveAttribute("alt", "shot");
    expect(container.querySelector("a")).toBeNull();
    expect(container.textContent).not.toContain("docs/shot.png");
  });

  it("leaves a workspace path as text outside a thread", () => {
    const { container } = render(<Markdown text="![shot](docs/shot.png)" />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("![shot](docs/shot.png)");
  });

  it("reads backslashes and an absolute path inside the checkout", () => {
    atThread();
    useWorkspace.setState({ threads: { t1: thread } });
    const { container } = render(
      <Markdown text={"![a](docs\\shot.png)\n\n![b](/Users/me/checkout/out/run.mp4)"} />,
    );
    const [image, video] = [...container.querySelectorAll("img, video")];
    expect(image).toHaveAttribute("src", "/api/threads/t1/files/raw?path=docs%2Fshot.png");
    expect(video).toHaveAttribute("src", "/api/threads/t1/files/raw?path=out%2Frun.mp4");
  });

  it("leaves an absolute path outside the checkout as text", () => {
    atThread();
    useWorkspace.setState({ threads: { t1: thread } });
    const { container } = render(<Markdown text="![shot](/elsewhere/shot.png)" />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("![shot](/elsewhere/shot.png)");
  });

  it("renders a video with controls and no autoplay", () => {
    atThread();
    const { container } = render(<Markdown text={"![](out/run.mp4)"} />);
    const video = container.querySelector("video");
    expect(video).toHaveAttribute("src", "/api/threads/t1/files/raw?path=out%2Frun.mp4");
    expect(video).toHaveAttribute("controls");
    expect(video).toHaveAttribute("preload", "metadata");
    expect(video).not.toHaveAttribute("autoplay");
    expect(container.querySelector("img")).toBeNull();
  });

  it("never turns an unsafe scheme into media", () => {
    atThread();
    const { container } = render(
      <Markdown
        text={"![a](data:image/png;base64,AAAA)\n\n![b](javascript:alert/x.png)\n\n![c](vbscript:x.png)"}
      />,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("video")).toBeNull();
    expect(container.textContent).toContain("javascript:alert/x.png");
  });

  it("keeps partial markdown as text while it streams", () => {
    atThread();
    const { container } = render(<Markdown text={"![shot](docs/sh"} />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("![shot](docs/sh");
  });

  it("shows a readable fallback when media cannot load", () => {
    atThread();
    const { container } = render(<Markdown text={"![shot](docs/shot.png)\n\n![](out/run.mp4)"} />);
    const image = container.querySelector("img");
    const video = container.querySelector("video");
    if (!image || !video) throw new Error("media did not render");
    fireEvent.error(image);
    fireEvent.error(video);
    expect(screen.getByText("Image unavailable · shot")).toBeInTheDocument();
    expect(screen.getByText("Video unavailable")).toBeInTheDocument();
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("video")).toBeNull();
  });

  it("resets failed state when the media source changes in place", () => {
    atThread();
    const view = render(<Markdown text="![shot](docs/missing.png)" />);
    const first = view.container.querySelector("img");
    if (!first) throw new Error("image did not render");
    fireEvent.error(first);
    expect(screen.getByText("Image unavailable · shot")).toBeInTheDocument();

    view.rerender(<Markdown text="![shot](docs/recovered.png)" />);
    expect(screen.queryByText("Image unavailable · shot")).toBeNull();
    expect(view.container.querySelector("img")).toHaveAttribute("src", "/api/threads/t1/files/raw?path=docs%2Frecovered.png");
  });
});

describe("the expanded view", () => {
  it.each(["Escape", "Close"])("returns focus to the image opener after %s", async (action) => {
    const user = userEvent.setup();
    atThread();
    render(<><button type="button">Other control</button><Markdown text="![shot](docs/shot.png)" /></>);
    const opener = screen.getByRole("button", { name: "Expand shot" });
    screen.getByRole("button", { name: "Other control" }).focus();
    // Click activation need not move focus to its button on every platform.
    fireEvent.click(opener);
    const close = screen.getByRole("button", { name: /^Close$/ });
    // The jsdom modal stub does not perform the browser's initial focus move.
    close.focus();
    if (action === "Escape") await user.keyboard("{Escape}");
    else await user.click(close);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(opener).toHaveFocus();
  });

  it("preserves video arrow keys while keeping gallery navigation and Escape", async () => {
    const user = userEvent.setup();
    atThread();
    render(<Markdown text={"![clip](out/run.mp4)\n\n![shot](docs/shot.png)"} />);
    await user.click(screen.getByLabelText("Expand clip"));
    const dialog = screen.getByRole("dialog");
    const video = dialog.querySelector("video");
    if (!video) throw new Error("gallery video did not render");
    const bubbled = vi.fn();
    document.addEventListener("keydown", bubbled);
    try {
      for (const key of ["ArrowRight", "ArrowLeft"]) {
        expect(fireEvent.keyDown(video, { key, bubbles: true, cancelable: true })).toBe(true);
        expect(screen.getByText("1 of 2")).toBeInTheDocument();
        expect(dialog.querySelector("video")).toBe(video);
      }
      expect(bubbled).toHaveBeenCalledTimes(2);
    } finally {
      document.removeEventListener("keydown", bubbled);
    }
    expect(fireEvent.keyDown(dialog, { key: "ArrowRight" })).toBe(false);
    expect(screen.getByText("2 of 2")).toBeInTheDocument();
    expect(fireEvent.keyDown(dialog.querySelector("img")!, { key: "ArrowLeft" })).toBe(false);
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
    expect(fireEvent.keyDown(screen.getByLabelText("Next"), { key: "ArrowRight" })).toBe(false);
    expect(screen.getByText("2 of 2")).toBeInTheDocument();
    fireEvent.keyDown(dialog, { key: "ArrowLeft" });
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
    fireEvent.keyDown(dialog.querySelector("video")!, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("walks every media item of one message", async () => {
    const user = userEvent.setup();
    atThread();
    render(<Markdown text={"![one](docs/one.png)\n\n![two](docs/two.png)\n\n![three](docs/three.png)"} />);
    const expandable = screen.getAllByRole("button", { name: /^Expand / });
    expect(expandable).toHaveLength(3);
    await user.click(expandable[1]!);
    expect(screen.getByText("2 of 3")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Next"));
    expect(screen.getByText("3 of 3")).toBeInTheDocument();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByText("2 of 3")).toBeInTheDocument();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByText("3 of 3")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Previous"));
    expect(screen.getByText("2 of 3")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByText("2 of 3")).not.toBeInTheDocument();
  });

  it("collects remote and checkout media into one gallery", async () => {
    const user = userEvent.setup();
    atThread();
    render(<Markdown text={"![pic](https://example.com/a.png)\n\n![shot](docs/shot.png)"} />);
    await user.click(screen.getByLabelText("Expand shot"));
    expect(screen.getByText("2 of 2")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Previous"));
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
    expect(screen.getByText("Save")).toHaveAttribute("href", "/api/media/image?url=https%3A%2F%2Fexample.com%2Fa.png&download=true");
    expect(screen.queryByText("Open in new tab")).toBeNull();
  });

  it("stays inside the message it was opened from", async () => {
    const user = userEvent.setup();
    atThread();
    render(
      <>
        <Markdown text={"![one](docs/one.png)\n\n![two](docs/two.png)"} />
        <Markdown text={"![three](docs/three.png)"} />
      </>,
    );
    await user.click(screen.getByLabelText("Expand one"));
    expect(screen.getByText("1 of 2")).toBeInTheDocument();
  });

  it("shows no counter for a single item and closes from its button", async () => {
    const user = userEvent.setup();
    atThread();
    render(<Markdown text={"![](out/run.mp4)"} />);
    await user.click(screen.getByLabelText("Expand video"));
    expect(screen.queryByText(/\d of \d/)).toBeNull();
    expect(document.querySelector(".lightbox-stage video")).toHaveAttribute("controls");
    expect(screen.getByLabelText("Copy image")).toBeDisabled();
    await user.click(screen.getByLabelText("Close"));
    expect(document.querySelector(".lightbox-stage video")).toBeNull();
  });

  it("saves through the download route and copies the path", async () => {
    const user = userEvent.setup();
    atThread();
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Markdown text={"![shot](docs/my%20shot.png)"} />);
    await user.click(screen.getByLabelText("Expand shot"));
    const save = screen.getByText("Save");
    expect(save).toHaveAttribute("href", "/api/threads/t1/files/raw?path=docs%2Fmy+shot.png&download=true");
    expect(save).toHaveAttribute("download", "my shot.png");
    // jsdom would try to navigate the download; the browser hands it to the download manager instead.
    const swallow = (event: Event) => event.preventDefault();
    document.addEventListener("click", swallow);
    try {
      await user.click(save);
    } finally {
      document.removeEventListener("click", swallow);
    }
    await waitFor(() => expect(toastTexts()).toContain("Download started"));
    await user.click(screen.getByLabelText("Copy path"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("docs/my shot.png"));
    await waitFor(() => expect(toastTexts()).toContain("Path copied"));
  });

  it("writes the image bytes to the clipboard when the browser can", async () => {
    const user = userEvent.setup();
    atThread();
    const write = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { write }, configurable: true });
    vi.stubGlobal("ClipboardItem", class {
      constructor(readonly items: Record<string, Promise<Blob>>) {}
    });
    vi.stubGlobal("fetch", vi.fn(async () => ({
      ok: true,
      status: 200,
      blob: async () => new Blob([new Uint8Array([1])], { type: "image/png" }),
    })));
    render(<Markdown text={"![shot](docs/shot.png)"} />);
    await user.click(screen.getByLabelText("Expand shot"));
    await user.click(screen.getByLabelText("Copy image"));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(toastTexts()).toContain("Image copied"));
    expect(fetch).toHaveBeenCalledWith("/api/threads/t1/files/raw?path=docs%2Fshot.png", {
      credentials: "same-origin",
    });
  });

  it("disables the clipboard actions the browser cannot honour", async () => {
    const user = userEvent.setup();
    atThread();
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
    render(<Markdown text={"![shot](docs/shot.png)"} />);
    await user.click(screen.getByLabelText("Expand shot"));
    expect(screen.getByLabelText("Copy path")).toBeDisabled();
    expect(screen.getByLabelText("Copy image")).toBeDisabled();
    expect(screen.getByText("Save")).toHaveAttribute(
      "href",
      "/api/threads/t1/files/raw?path=docs%2Fshot.png&download=true",
    );
  });

  it("saves proxied bytes and copies the original URL without the service token", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Markdown text={"![pic](https://example.com/a.png)"} />);
    await user.click(screen.getByLabelText("Expand pic"));
    expect(screen.getByText("Save")).toHaveAttribute("href", "/api/media/image?url=https%3A%2F%2Fexample.com%2Fa.png&download=true");
    expect(screen.queryByText("Open in new tab")).toBeNull();
    await user.click(screen.getByLabelText("Copy link"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("https://example.com/a.png"));
    await waitFor(() => expect(toastTexts()).toContain("Link copied"));
  });

  it("keeps the zoom controls working for images", async () => {
    const user = userEvent.setup();
    atThread();
    render(<Markdown text={"![shot](docs/shot.png)"} />);
    await user.click(screen.getByLabelText("Expand shot"));
    expect(screen.getByText("100%")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Zoom in"));
    expect(screen.getByText("125%")).toBeInTheDocument();
    expect(document.querySelector(".lightbox-stage img")).toHaveStyle({ transform: "scale(1.25)" });
    await user.click(screen.getByLabelText("Zoom out"));
    await user.click(screen.getByLabelText("Zoom out"));
    expect(screen.getByText("75%")).toBeInTheDocument();
  });

  it("UX-697: wraps gallery navigation via arrow keys and keyboard-activates zoom and Close with focus return", async () => {
    const user = userEvent.setup();
    atThread();
    render(<Markdown text={"![one](docs/one.png)\n\n![two](docs/two.png)\n\n![three](docs/three.png)"} />);
    const opener = screen.getByRole("button", { name: "Expand one" });
    await user.click(opener);
    expect(screen.getByText("1 of 3")).toBeInTheDocument();

    // ArrowLeft wraps backward from first to last, ArrowRight wraps forward from last to first.
    screen.getByRole("button", { name: "Previous" }).focus();
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByText("3 of 3")).toBeInTheDocument();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByText("1 of 3")).toBeInTheDocument();

    // Keyboard activation of toolbar zoom controls and Close button restores opener focus.
    const zoomIn = screen.getByRole("button", { name: "Zoom in" });
    zoomIn.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByText("125%")).toBeInTheDocument();

    const zoomOut = screen.getByRole("button", { name: "Zoom out" });
    zoomOut.focus();
    await user.keyboard(" ");
    expect(screen.getByText("100%")).toBeInTheDocument();

    const close = screen.getByRole("button", { name: "Close" });
    close.focus();
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(opener).toHaveFocus();
  });

  it("UX-697: constrains .lightbox and wraps .lightbox-bar against --ui-scale and syncs --ui-scale from root zoom", async () => {
    const css = readFileSync(resolve(import.meta.dirname, "../../../styles/rich-content.css"), "utf8");
    const lightboxRule = /\.lightbox\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(lightboxRule).toContain("box-sizing: border-box;");
    expect(lightboxRule).toContain("position: fixed;");
    expect(lightboxRule).toContain("inset: 0;");
    expect(lightboxRule).toContain("margin: 0;");
    expect(lightboxRule).toContain("width: calc(100vw / var(--ui-scale, 1));");
    expect(lightboxRule).toContain("max-width: calc(100vw / var(--ui-scale, 1));");
    expect(lightboxRule).toContain("height: calc(100dvh / var(--ui-scale, 1));");
    expect(lightboxRule).toContain("max-height: calc(100dvh / var(--ui-scale, 1));");
    expect(lightboxRule).toContain("overflow: hidden;");

    const barRule = /\.lightbox-bar\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(barRule).toContain("box-sizing: border-box;");
    expect(barRule).toContain("flex-wrap: wrap;");
    expect(barRule).toContain("max-width: calc(100% - 24px);");
    expect(barRule).not.toContain("100vw");

    const root = document.documentElement;
    const prevZoom = root.style.getPropertyValue("zoom");
    const prevScale = root.style.getPropertyValue("--ui-scale");
    const user = userEvent.setup();
    atThread();
    try {
      root.style.setProperty("zoom", "1.25");
      root.style.removeProperty("--ui-scale");
      render(<Markdown text={"![shot](docs/shot.png)"} />);
      await user.click(screen.getByRole("button", { name: "Expand shot" }));
      expect(screen.getByRole("dialog")).toHaveClass("lightbox");
      expect(root.style.getPropertyValue("--ui-scale")).toBe("1.25");

      root.style.setProperty("zoom", "1.125");
      fireEvent(window, new Event("resize"));
      expect(root.style.getPropertyValue("--ui-scale")).toBe("1.125");

      root.style.setProperty("zoom", "0.875");
      fireEvent(window, new Event("resize"));
      expect(root.style.getPropertyValue("--ui-scale")).toBe("0.875");

      root.style.removeProperty("zoom");
      fireEvent(window, new Event("resize"));
      expect(root.style.getPropertyValue("--ui-scale")).toBe("1");

      await user.click(screen.getByRole("button", { name: "Close" }));
      expect(screen.queryByRole("dialog")).toBeNull();
    } finally {
      if (prevZoom) root.style.setProperty("zoom", prevZoom);
      else root.style.removeProperty("zoom");
      if (prevScale) root.style.setProperty("--ui-scale", prevScale);
      else root.style.removeProperty("--ui-scale");
    }
  });
});
