import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FileContent } from "../../../../api/types";
import { LargeFile, OpenedInFull, mib } from "./FileGuards";

const makeFile = (over: Partial<FileContent> = {}): FileContent => ({
  path: "big.log",
  revision: "r1",
  content: "",
  size: 12 * 1_048_576,
  max_bytes: 4 * 1_048_576,
  binary: false,
  truncated: true,
  read_only: false,
  ...over,
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("FileGuards", () => {
  it("formats mebibytes with one decimal only when non-zero", () => {
    expect(mib(48 * 1_048_576)).toBe("48 MiB");
    expect(mib(Math.round(14.2 * 1_048_576))).toBe("14.2 MiB");
  });

  it("renders the OpenedInFull status banner", () => {
    render(<OpenedInFull size={12 * 1_048_576} />);
    expect(screen.getByRole("status")).toHaveTextContent("Opened in full · 12 MiB.");
  });

  it("opens a paused large file in full on request and passes full=true", async () => {
    const user = userEvent.setup();
    const onOpened = vi.fn();
    const fullRecord = makeFile({ content: "loaded in full", truncated: false });
    const fetchMock = vi.fn(async (_input: string) => new Response(JSON.stringify(fullRecord), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    render(<LargeFile threadId="t1" path="big.log" file={makeFile()} onOpened={onOpened} />);
    expect(screen.getByText(/Not opened · 12 MiB\./)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Open anyway" }));
    await waitFor(() => expect(onOpened).toHaveBeenCalledWith(fullRecord));
    expect(String(fetchMock.mock.calls[0]?.[0])).toContain("full=true");
  });

  it("shows structured refusal banner on 413 file_too_large with detail limit and size", async () => {
    const user = userEvent.setup();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(
          JSON.stringify({
            code: "file_too_large",
            message: "File exceeds full read cap.",
            detail: { limit_bytes: 32 * 1_048_576, size: 48 * 1_048_576 },
          }),
          { status: 413 },
        ),
      ),
    );

    render(<LargeFile threadId="t1" path="huge.log" file={makeFile({ size: 48 * 1_048_576 })} onOpened={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Open anyway" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Too large to open here · 48 MiB.");
    expect(alert).toHaveTextContent("Over the 32 MiB limit (413 file_too_large).");
    expect(screen.getByText("This file can’t be opened here.")).toBeInTheDocument();
  });

  it("recovers from transient errors via Try again", async () => {
    const user = userEvent.setup();
    const onOpened = vi.fn();
    const fullRecord = makeFile({ content: "recovered", truncated: false });
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(new Response(JSON.stringify({ code: "io_error", message: "Disk busy." }), { status: 500 }))
      .mockResolvedValueOnce(new Response(JSON.stringify(fullRecord), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    render(<LargeFile threadId="t1" path="big.log" file={makeFile()} onOpened={onOpened} />);
    await user.click(screen.getByRole("button", { name: "Open anyway" }));
    expect(await screen.findByText(/Disk busy\./)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(onOpened).toHaveBeenCalledWith(fullRecord));
  });
});
