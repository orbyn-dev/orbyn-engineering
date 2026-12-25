import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fileTabId } from "../../../../product/state/ui";
import { AttachmentViewer } from "./AttachmentViewer";
import { FileTab } from "../FileTab";

const okBlob = (blob: Blob) =>
  vi.fn(async () => ({
    ok: true,
    status: 200,
    blob: async () => blob,
  }));

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("AttachmentViewer via FileTab", () => {
  it("renders a text/code attachment in the read-only editor surface", async () => {
    vi.stubGlobal("fetch", okBlob(new Blob(["const x = 1;\n"], { type: "text/typescript" })));
    const { container } = render(
      <FileTab
        id={fileTabId({ kind: "attachment", id: "att-ts", name: "app.ts", mime: "text/typescript" })}
        threadId="t"
      />,
    );
    expect(await screen.findByText("const x = 1;")).toBeInTheDocument();
    expect(container.querySelector(".files-viewer")).toHaveAttribute("data-editor", "true");
    expect(screen.getByRole("button", { name: "Copy contents" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Download" })).toBeInTheDocument();
  });

  it("resets mode to Preview and clears stale data when attachmentId changes", async () => {
    const user = userEvent.setup();
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce({
        ok: true,
        status: 200,
        blob: async () => new Blob(["# First"], { type: "text/markdown" }),
      })
      .mockResolvedValueOnce({
        ok: true,
        status: 200,
        blob: async () => new Blob(["# Second"], { type: "text/markdown" }),
      });
    vi.stubGlobal("fetch", fetchMock);
    const { container, rerender } = render(
      <AttachmentViewer attachmentId="att-1" name="first.md" mime="text/markdown" />,
    );
    expect(await screen.findByRole("heading", { name: "First" })).toBeInTheDocument();
    expect(container.querySelector(".files-viewer")).not.toHaveAttribute("data-editor");

    await user.click(screen.getByRole("radio", { name: "Source" }));
    expect(await screen.findByRole("region", { name: "Read first.md" })).toHaveTextContent("# First");
    expect(container.querySelector("textarea")).toBeNull();
    expect(container.querySelector(".files-viewer")).toHaveAttribute("data-editor", "true");

    rerender(<AttachmentViewer attachmentId="att-2" name="second.md" mime="text/markdown" />);
    expect(await screen.findByRole("heading", { name: "Second" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Preview" })).toHaveAttribute("aria-checked", "true");
    expect(container.querySelector(".files-viewer")).not.toHaveAttribute("data-editor");
    expect(screen.queryByText("# First")).toBeNull();
  });

  it("renders Markdown preview by default and toggles to Source", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", okBlob(new Blob(["# Heading\n\nBody text"], { type: "text/markdown" })));
    render(
      <FileTab
        id={fileTabId({ kind: "attachment", id: "att-md", name: "notes.md", mime: "text/markdown" })}
        threadId="t"
      />,
    );
    expect(await screen.findByRole("heading", { name: "Heading" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Preview" })).toHaveAttribute("aria-checked", "true");
    await user.click(screen.getByRole("radio", { name: "Source" }));
    expect(await screen.findByText("# Heading")).toBeInTheDocument();
  });

  it("renders HTML inside an isolated sandboxed iframe and toggles to Source", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", okBlob(new Blob(["<script>alert(1)</script><p>Hello</p>"], { type: "text/html" })));
    render(
      <FileTab
        id={fileTabId({ kind: "attachment", id: "att-html", name: "page.html", mime: "text/html" })}
        threadId="t"
      />,
    );
    const frame = await screen.findByTitle("HTML preview, isolated");
    expect(frame.getAttribute("sandbox")).toBe("");
    expect(frame.getAttribute("referrerpolicy")).toBe("no-referrer");
    expect(frame.getAttribute("srcdoc")).toContain("default-src 'none'");
    await user.click(screen.getByRole("radio", { name: "Source" }));
    expect(await screen.findByRole("region", { name: "Read page.html" })).toHaveTextContent("<script>alert(1)</script><p>Hello</p>");
  });

  it("renders an image attachment and revokes its object URL on unmount", async () => {
    const revoke = vi.fn();
    URL.createObjectURL = vi.fn(() => "blob:att-img");
    URL.revokeObjectURL = revoke;
    vi.stubGlobal("fetch", okBlob(new Blob([new Uint8Array([1, 2, 3])], { type: "image/png" })));
    const mounted = render(
      <FileTab
        id={fileTabId({ kind: "attachment", id: "att-img", name: "shot.png", mime: "image/png" })}
        threadId="t"
      />,
    );
    const img = await screen.findByRole("img", { name: "shot.png" });
    expect(img).toHaveAttribute("src", "blob:att-img");
    mounted.unmount();
    await waitFor(() => expect(revoke).toHaveBeenCalledWith("blob:att-img"));
  });

  it("shows a binary download fallback for non-text attachments", async () => {
    vi.stubGlobal("fetch", okBlob(new Blob([new Uint8Array([0, 1, 2, 3])], { type: "application/octet-stream" })));
    render(
      <FileTab
        id={fileTabId({ kind: "attachment", id: "att-bin", name: "archive.bin", mime: "application/octet-stream" })}
        threadId="t"
      />,
    );
    expect(await screen.findByText(/isn't text/)).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Download" })).toHaveLength(2);
  });

  it("shows an error state and retries when loading fails", async () => {
    const user = userEvent.setup();
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce({
        ok: false,
        status: 404,
        json: async () => ({ code: "not_found", message: "Attachment gone." }),
      })
      .mockResolvedValueOnce({
        ok: true,
        status: 200,
        blob: async () => new Blob(["recovered"], { type: "text/plain" }),
      });
    vi.stubGlobal("fetch", fetchMock);
    render(
      <FileTab
        id={fileTabId({ kind: "attachment", id: "att-err", name: "notes.txt", mime: "text/plain" })}
        threadId="t"
      />,
    );
    expect(await screen.findByText("Attachment gone.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("region", { name: "Read notes.txt" })).toHaveTextContent("recovered");
  });
});
