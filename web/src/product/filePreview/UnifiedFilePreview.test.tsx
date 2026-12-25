import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildDocx, docxParagraph } from "./office.test-support";
import { buildZipArchive } from "./zipArchive.test-support";
import { UnifiedFilePreview, classifyFilePreview } from "./UnifiedFilePreview";
import { respondToOfficeRequest } from "./office";

function stubFetchBytes(bytes: Uint8Array) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => ({
      ok: true,
      status: 200,
      arrayBuffer: async () => bytes.slice().buffer,
    })),
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("classifyFilePreview", () => {
  it.each([
    ["logo.png", { category: "media", media: "image", zip: false, office: null, text: null }],
    ["demo.mp4", { category: "media", media: "video", zip: false, office: null, text: null }],
    ["clip.mp3", { category: "media", media: "audio", zip: false, office: null, text: null }],
    ["spec.pdf", { category: "media", media: "pdf", zip: false, office: null, text: null }],
    ["font.woff2", { category: "media", media: "font", zip: false, office: null, text: null }],
    ["bundle.zip", { category: "zip", media: null, zip: true, office: null, text: null }],
    ["report.docx", { category: "office", media: null, zip: false, office: "docx", text: null }],
    ["macro.docm", { category: "office", media: null, zip: false, office: "docx", text: null }],
    ["sheet.xlsx", { category: "office", media: null, zip: false, office: "xlsx", text: null }],
    ["macro.xlsm", { category: "office", media: null, zip: false, office: "xlsx", text: null }],
    ["README.md", { category: "text-preview", media: null, zip: false, office: null, text: "markdown" }],
    ["data.csv", { category: "text-preview", media: null, zip: false, office: null, text: "delimited" }],
    ["flow.mmd", { category: "text-preview", media: null, zip: false, office: null, text: "mermaid" }],
    ["index.html", { category: "text-preview", media: null, zip: false, office: null, text: "html" }],
    ["nb.ipynb", { category: "text-preview", media: null, zip: false, office: null, text: "notebook" }],
    ["blob.bin", { category: "binary", media: null, zip: false, office: null, text: null }],
  ])("classifies %s consistently", (path, expected) => {
    expect(classifyFilePreview(path)).toEqual(expected);
  });
});

describe("UnifiedFilePreview parity", () => {
  it("renders image, video, audio, and pdf media through the shared previewer", () => {
    const img = render(<UnifiedFilePreview path="logo.png" threadId="t-1" />);
    expect(screen.getByRole("img", { name: "logo.png" })).toHaveAttribute(
      "src",
      expect.stringContaining("/api/threads/t-1/files/raw"),
    );
    img.unmount();

    const video = render(<UnifiedFilePreview path="demo.mp4" threadId="t-1" />);
    expect(video.container.querySelector("video")).toHaveAttribute(
      "src",
      expect.stringContaining("/api/threads/t-1/files/raw"),
    );
    video.unmount();

    const audio = render(<UnifiedFilePreview path="clip.mp3" threadId="t-1" />);
    expect(audio.container.querySelector("audio")).toHaveAttribute(
      "src",
      expect.stringContaining("/api/threads/t-1/files/raw"),
    );
    audio.unmount();

    const pdf = render(<UnifiedFilePreview path="spec.pdf" threadId="t-1" />);
    expect(pdf.container.querySelector('iframe[title="spec.pdf"]')).toHaveAttribute(
      "src",
      expect.stringContaining("/api/threads/t-1/files/raw"),
    );
  });

  it("renders DOCX documents through the shared office previewer", async () => {
    const bytes = buildDocx(docxParagraph("Shared preview parity"));
    stubFetchBytes(bytes);

    render(
      <UnifiedFilePreview
        path="report.docx"
        threadId="t-1"
        size={bytes.byteLength}
        officeRun={async (req) => respondToOfficeRequest(req)}
      />,
    );

    expect(await screen.findByText("Shared preview parity")).toBeVisible();
  });

  it("renders ZIP archives through the shared archive previewer", async () => {
    const bytes = buildZipArchive([{ name: "notes/hello.txt", data: Buffer.from("hi zip") }]);
    stubFetchBytes(bytes);

    render(<UnifiedFilePreview path="bundle.zip" threadId="t-1" size={bytes.byteLength} />);

    expect(await screen.findByRole("button", { name: /notes/ })).toBeVisible();
  });

  it("renders markdown via injected renderer and CSV/HTML natively", () => {
    const md = render(
      <UnifiedFilePreview
        path="README.md"
        text="# Hello"
        renderMarkdown={(text) => <h2>{text.replace(/^# /, "")}</h2>}
      />,
    );
    expect(screen.getByRole("heading", { name: "Hello" })).toBeVisible();
    md.unmount();

    const csv = render(<UnifiedFilePreview path="data.csv" text={"a,b\n1,2"} />);
    expect(screen.getByRole("table")).toBeVisible();
    csv.unmount();

    render(<UnifiedFilePreview path="page.html" text="<p>safe</p>" />);
    expect(screen.getByTitle("HTML preview")).toHaveAttribute("sandbox", "");
  });

  it("renders the provided binaryFallback when an unknown binary cannot be previewed", () => {
    render(
      <UnifiedFilePreview
        path="archive.bin"
        threadId="t-1"
        size={12}
        binaryFallback={<p>Custom binary fallback</p>}
      />,
    );
    expect(screen.getByText("Custom binary fallback")).toBeVisible();
  });
});
