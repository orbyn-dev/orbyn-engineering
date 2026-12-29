import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BytesFallback, FileBytes, FileMedia } from "../../../product/filePreview/FileMedia";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(document, "fonts");
});

const answer = (bytes: number[], init: { ok?: boolean; status?: number } = {}) => ({
  ok: init.ok ?? true,
  status: init.status ?? 200,
  arrayBuffer: async () => new Uint8Array(bytes).buffer,
});

const stubFetch = (...answers: ReturnType<typeof answer>[]) => {
  const queue = [...answers];
  const fetchMock = vi.fn(async (_url: string, _init?: RequestInit) => queue.shift() ?? answer([]));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
};

describe("FileMedia", () => {
  it("draws an image, video, audio and PDF named after the file, read from the raw route", () => {
    const base = { threadId: "t1", path: "art/shot one.png" };
    const image = render(<FileMedia kind="image" {...base} />);
    const img = screen.getByRole("img", { name: "shot one.png" });
    expect(img).toHaveAttribute("crossorigin", "anonymous");
    expect(new URL(img.getAttribute("src")!, "http://localhost").searchParams.get("path")).toBe("art/shot one.png");
    image.unmount();

    const video = render(<FileMedia kind="video" threadId="t1" path="out/run.mp4" />);
    expect(screen.getByLabelText("run.mp4")).toHaveAttribute("controls");
    video.unmount();

    const audio = render(<FileMedia kind="audio" threadId="t1" path="out/take.wav" />);
    expect(screen.getByLabelText("take.wav").tagName).toBe("AUDIO");
    audio.unmount();

    render(<FileMedia kind="pdf" threadId="t1" path="docs/spec.pdf" repoId="planner" />);
    const frame = screen.getByTitle("spec.pdf");
    expect(new URL(frame.getAttribute("src")!, "http://localhost").searchParams.get("repo_id")).toBe("planner");
  });

  it("loads a font once, shows its sample and unregisters it on leave", async () => {
    const added: unknown[] = [];
    const removed: unknown[] = [];
    const loaded = { family: "loaded" };
    const load = vi.fn(async () => loaded);
    vi.stubGlobal("FontFace", class {
      load = load;
      constructor(readonly family: string, readonly source: string) {}
    });
    Object.defineProperty(document, "fonts", {
      value: { add: (face: unknown) => added.push(face), delete: (face: unknown) => removed.push(face) },
      configurable: true,
    });
    const view = render(<FileMedia kind="font" threadId="t1" path="fonts/Mono Face.woff2" />);
    expect(screen.getAllByText(/The quick brown fox/)).toHaveLength(3);
    await waitFor(() => expect(added).toEqual([loaded]));
    view.unmount();
    expect(removed).toHaveLength(1);
  });

  it("says so when a font cannot be read", async () => {
    vi.stubGlobal("FontFace", class {
      load = async () => { throw new Error("bad font"); };
    });
    Object.defineProperty(document, "fonts", { value: { add: vi.fn(), delete: vi.fn() }, configurable: true });
    render(<FileMedia kind="font" threadId="t1" path="fonts/broken.ttf" />);
    expect(await screen.findByText("This font can't be read.")).toBeVisible();
  });
});

describe("FileBytes", () => {
  it("asks for the first byte range and lays the bytes out as hex rows", async () => {
    const fetchMock = stubFetch(answer([0x41, 0x42, 0x00, 0xff]));
    render(<FileBytes threadId="t1" path="bin/a.bin" size={4} as="hex" />);
    const pre = await screen.findByLabelText("Bytes");
    await waitFor(() => expect(pre).toHaveTextContent("00000000"));
    expect(pre).toHaveTextContent("41 42 00 ff");
    expect(pre).toHaveTextContent("AB..");
    expect(screen.getByText("Showing 4 of 4 bytes")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0]![1]).toMatchObject({ headers: { Range: "bytes=0-65535" } });
  });

  it("reads a large text file a piece at a time", async () => {
    const piece = new Array<number>(64 * 1024).fill(0x61);
    const fetchMock = stubFetch(answer(piece), answer([0x62, 0x62]));
    const user = userEvent.setup();
    render(<FileBytes threadId="t1" path="logs/big.txt" size={64 * 1024 + 2} as="text" />);
    const pre = await screen.findByLabelText("Text");
    await waitFor(() => expect(screen.getByText("Showing 65,536 of 65,538 bytes")).toBeVisible());
    expect(pre.textContent).toHaveLength(64 * 1024);
    await user.click(screen.getByRole("button", { name: "Load more" }));
    await waitFor(() => expect(screen.getByText("Showing 65,538 of 65,538 bytes")).toBeVisible());
    expect(pre.textContent?.endsWith("aabb")).toBe(true);
    expect(fetchMock.mock.calls[1]![1]).toMatchObject({ headers: { Range: `bytes=65536-${65536 + 65535}` } });
    expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
  });

  it("turns a text file into hex when its first bytes hold a NUL", async () => {
    stubFetch(answer([0x68, 0x69, 0x00]));
    render(<FileBytes threadId="t1" path="mystery.dat" size={3} as="text" />);
    const pre = await screen.findByLabelText("Bytes");
    await waitFor(() => expect(pre).toHaveTextContent("68 69 00"));
  });

  it("shows a sentence when the service refuses the read, and offers to try again", async () => {
    const fetchMock = stubFetch(answer([], { ok: false, status: 416 }), answer([0x7a]));
    const user = userEvent.setup();
    render(<FileBytes threadId="t1" path="bin/a.bin" size={1} as="hex" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't read this file.");
    expect(screen.getByText("Showing 0 of 1 bytes")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Load more" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(await screen.findByText("Showing 1 of 1 bytes")).toBeVisible();
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("shows a sentence when the request itself fails", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => { throw new TypeError("offline"); }));
    render(<FileBytes threadId="t1" path="bin/a.bin" size={10} as="hex" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't read this file.");
  });

  it("starts over from the first bytes when the file changes and ignores a read of the old one", async () => {
    const fetchMock = stubFetch(answer([0x31]), answer([0x32]));
    const view = render(<FileBytes threadId="t1" path="a.bin" size={1} as="hex" />);
    await waitFor(() => expect(screen.getByText("Showing 1 of 1 bytes")).toBeVisible());
    view.rerender(<FileBytes threadId="t1" path="b.bin" size={1} as="hex" repoId="planner" />);
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByLabelText("Bytes")).toHaveTextContent("32"));
    expect(screen.getByLabelText("Bytes")).not.toHaveTextContent("31 ");
    expect(String(fetchMock.mock.calls[1]![0])).toContain("repo_id=planner");
    view.unmount();
  });

  it("aborts an in-flight Load more request when the file changes so old chunks never append", async () => {
    let resolveLoadMore!: (value: ReturnType<typeof answer>) => void;
    let loadMoreSignal: AbortSignal | undefined;
    let call = 0;
    const fetchMock = vi.fn((_input: string, init?: RequestInit) => {
      call += 1;
      if (call === 1) return Promise.resolve(answer([0x41]));
      if (call === 2) {
        loadMoreSignal = init?.signal ?? undefined;
        return new Promise<ReturnType<typeof answer>>((resolve) => { resolveLoadMore = resolve; });
      }
      return Promise.resolve(answer([0x42]));
    });
    vi.stubGlobal("fetch", fetchMock);
    const user = userEvent.setup();
    const view = render(<FileBytes threadId="t1" path="a.bin" size={2} as="hex" />);
    await waitFor(() => expect(screen.getByText("Showing 1 of 2 bytes")).toBeVisible());
    await user.click(screen.getByRole("button", { name: "Load more" }));
    expect(loadMoreSignal).toBeDefined();
    expect(loadMoreSignal?.aborted).toBe(false);

    view.rerender(<FileBytes threadId="t1" path="b.bin" size={1} as="hex" />);
    expect(loadMoreSignal?.aborted).toBe(true);
    await waitFor(() => expect(screen.getByLabelText("Bytes")).toHaveTextContent("42"));

    let resolveArrayBuffer!: (buf: ArrayBuffer) => void;
    const arrayBufferDone = new Promise<ArrayBuffer>((resolve) => { resolveArrayBuffer = resolve; });
    await act(async () => {
      resolveLoadMore({
        ok: true,
        status: 200,
        arrayBuffer: () => {
          const buf = new Uint8Array([0x43]).buffer;
          resolveArrayBuffer(buf);
          return arrayBufferDone;
        },
      });
      await arrayBufferDone;
      for (let i = 0; i < 4; i += 1) await Promise.resolve();
    });
    expect(screen.getByText("Showing 1 of 1 bytes")).toBeVisible();
    expect(screen.getByLabelText("Bytes")).not.toHaveTextContent("43");
  });
});

describe("BytesFallback", () => {
  it("shows the bytes on request and goes back to the reader", async () => {
    stubFetch(answer([0x50, 0x4b]));
    const user = userEvent.setup();
    render(<BytesFallback threadId="t1" path="docs/broken.docx" size={2} />);
    expect(screen.queryByLabelText("Bytes")).toBeNull();
    const showBtn = screen.getByRole("button", { name: "Show the file's bytes" });
    showBtn.focus();
    await user.click(showBtn);
    const backBtn = screen.getByRole("button", { name: "Back to the reader" });
    expect(backBtn).toHaveFocus();
    const pre = await screen.findByLabelText("Bytes");
    await waitFor(() => expect(pre).toHaveTextContent("50 4b"));
    backBtn.focus();
    await user.click(backBtn);
    expect(screen.queryByLabelText("Bytes")).toBeNull();
    expect(screen.getByRole("button", { name: "Show the file's bytes" })).toHaveFocus();
  });

  it("does not steal focus from an external element when BytesFallback toggles programmatically", async () => {
    stubFetch(answer([0x50, 0x4b]));
    const external = document.createElement("button");
    document.body.append(external);
    try {
      render(<BytesFallback threadId="t1" path="docs/broken.docx" size={2} />);
      external.focus();
      act(() => {
        screen.getByRole("button", { name: "Show the file's bytes" }).click();
      });
      await waitFor(() => expect(screen.getByLabelText("Bytes")).toHaveTextContent("50 4b"));
      expect(external).toHaveFocus();
    } finally {
      external.remove();
    }
  });
});
