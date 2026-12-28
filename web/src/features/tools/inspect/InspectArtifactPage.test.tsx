import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { setViewportWidth, withTauriBridge } from "../../../test-support";
import * as inspectApi from "./inspectApi";
import type { ArtifactInspection } from "./inspectApi";
import { InspectArtifactPage } from "./InspectArtifactPage";

const DEFAULT_LIMITS = {
  max_bytes: 2 * 1024 * 1024 * 1024,
  read_cap_bytes: 256 * 1024,
};

function makeInspection(overrides: Partial<ArtifactInspection> = {}): ArtifactInspection {
  return {
    basename: "OrbynBuild",
    size_bytes: 40_055_603,
    format: "Mach-O",
    format_source: "Mach-O header",
    architectures: ["arm64"],
    signing: {
      status: "present_unverified",
      label: "Signature present · verification unavailable",
      signer: "Developer ID · Orbyn",
      source: "Mach-O LC_CODE_SIGNATURE load command",
    },
    limits: DEFAULT_LIMITS,
    warnings: [],
    ...overrides,
  };
}

afterEach(() => {
  withTauriBridge();
  vi.restoreAllMocks();
});

describe("InspectArtifactPage", () => {
  it("shows NarrowBack on a phone layout and omits it on desktop", () => {
    setViewportWidth(1200);
    const desktop = render(<InspectArtifactPage />);
    expect(screen.queryByRole("link", { name: "Back to threads" })).toBeNull();
    desktop.unmount();

    setViewportWidth(390);
    render(<InspectArtifactPage />);
    expect(screen.getByRole("link", { name: "Back to threads" })).toHaveAttribute("href", "#/");
    setViewportWidth(1200);
  });

  it("I1: shows size, arm64 architecture, unverified signing label, and offers no launch action", async () => {
    const user = userEvent.setup();
    vi.spyOn(inspectApi, "inspectArtifact").mockResolvedValueOnce(makeInspection());

    render(<InspectArtifactPage />);

    expect(screen.getByRole("heading", { name: "Inspect artifact" })).toBeInTheDocument();
    expect(
      screen.getByText("Choose one local build. Orbyn reads its metadata on this device."),
    ).toBeInTheDocument();
    expect(screen.getByText(/Mach-O, ELF, PE, ZIP packages/)).toBeInTheDocument();

    await user.type(screen.getByLabelText("Local file path"), "/Users/dev/builds/OrbynBuild");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));

    const overview = await screen.findByRole("region", { name: "Overview" });
    expect(within(overview).getByText("OrbynBuild")).toBeInTheDocument();
    expect(within(overview).queryByText("/Users/dev/builds/OrbynBuild")).toBeNull();
    expect(within(overview).getByText(/38\.2 MiB/)).toBeInTheDocument();
    expect(within(overview).getByText("Mach-O")).toBeInTheDocument();
    expect(within(overview).getByText("arm64")).toBeInTheDocument();
    expect(
      within(overview).getByText("Signature present · verification unavailable"),
    ).toBeInTheDocument();
    expect(
      within(overview).getByText(
        "Signing metadata is unverified and does not imply that this file is trusted or safe.",
      ),
    ).toBeInTheDocument();

    // No launch, run, open, or execute buttons exist anywhere on the screen.
    expect(screen.queryByRole("button", { name: /run|launch|execute|open app/i })).toBeNull();
  });

  it("I2: distinguishes unsigned, unknown signing, and unsupported formats", async () => {
    const user = userEvent.setup();
    const spy = vi
      .spyOn(inspectApi, "inspectArtifact")
      .mockResolvedValueOnce(
        makeInspection({
          basename: "unsigned-cli",
          architectures: ["x86_64"],
          signing: {
            status: "not_found",
            label: "No signature found",
            signer: null,
            source: "Mach-O load commands",
          },
        }),
      )
      .mockResolvedValueOnce(
        makeInspection({
          basename: "truncated.bin",
          signing: {
            status: "unknown",
            label: "Couldn’t determine signing status",
            signer: null,
            source: "Mach-O load commands (truncated)",
          },
          warnings: [
            "Mach-O load commands were truncated before finishing; signing status could not be determined.",
          ],
        }),
      )
      .mockResolvedValueOnce(
        makeInspection({
          basename: "notes.txt",
          size_bytes: 512,
          format: "Unsupported format",
          format_source: "File header",
          architectures: [],
          signing: {
            status: "unknown",
            label: "Couldn’t determine signing status",
            signer: null,
            source: "Unsupported format",
          },
          warnings: ["Unsupported format. Showing only reliably available file facts."],
        }),
      );

    render(<InspectArtifactPage />);

    // 1. Unsigned
    await user.type(screen.getByLabelText("Local file path"), "/tmp/unsigned-cli");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(await screen.findByText("No signature found")).toBeInTheDocument();
    expect(screen.queryByText("Couldn’t determine signing status")).toBeNull();

    // 2. Unknown signing (never appears as unsigned)
    await user.click(screen.getByRole("button", { name: "Choose another file" }));
    await user.type(screen.getByLabelText("Local file path"), "/tmp/truncated.bin");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(await screen.findByText("Couldn’t determine signing status")).toBeInTheDocument();
    expect(screen.queryByText("No signature found")).toBeNull();
    expect(screen.getByText(/Mach-O load commands were truncated/)).toBeInTheDocument();

    // 3. Unsupported format retains basename + byte size + warning
    await user.click(screen.getByRole("button", { name: "Choose another file" }));
    await user.type(screen.getByLabelText("Local file path"), "/tmp/notes.txt");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(await screen.findByText("notes.txt")).toBeInTheDocument();
    expect(screen.getByText("512 bytes")).toBeInTheDocument();
    expect(screen.getByText("Unsupported format")).toBeInTheDocument();
    expect(
      screen.getByText("Unsupported format. Showing only reliably available file facts."),
    ).toBeInTheDocument();
    expect(spy).toHaveBeenCalledTimes(3);
  });

  it("I3 & I5: shows specific errors for oversized, remote desktop_required, and multi-file drops without leaking paths or upload fallbacks", async () => {
    const user = userEvent.setup();
    const spy = vi
      .spyOn(inspectApi, "inspectArtifact")
      .mockRejectedValueOnce(
        new ApiFailure(
          "file_too_large",
          "This file is too large to open here: 3000000000 bytes, over the 2147483648 byte limit.",
          413,
        ),
      )
      .mockRejectedValueOnce(
        new ApiFailure("desktop_required", "Desktop app required.", 403),
      )
      .mockResolvedValueOnce(makeInspection({ basename: "recovered.bin" }));

    render(<InspectArtifactPage />);

    // Oversized file error without leaking secret directory path
    await user.type(screen.getByLabelText("Local file path"), "/private/secret-dir/huge.bin");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    const oversizeAlert = await screen.findByRole("alert");
    expect(within(oversizeAlert).getByText("File exceeds inspection limit")).toBeInTheDocument();
    expect(oversizeAlert.textContent).not.toContain("secret-dir");

    // Remote client (desktop_required) shows Requires local desktop access with NO file upload input
    await user.clear(screen.getByLabelText("Local file path"));
    await user.type(screen.getByLabelText("Local file path"), "/private/secret-dir/app.bin");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    const desktopAlert = await screen.findByRole("alert");
    expect(within(desktopAlert).getByText("Requires local desktop access")).toBeInTheDocument();
    expect(within(desktopAlert).getByText(/No upload fallback is available/)).toBeInTheDocument();
    expect(document.querySelector('input[type="file"]')).toBeNull();

    // Multiple dropped files rejected cleanly
    const dropzone = screen.getByLabelText("Drop one local build here");
    fireEvent.drop(dropzone, {
      dataTransfer: {
        files: [new File(["a"], "a.bin"), new File(["b"], "b.bin")],
        items: [],
      },
    });
    expect(screen.getByText("Choose one file at a time")).toBeInTheDocument();

    // A subsequent valid selection still works
    await user.clear(screen.getByLabelText("Local file path"));
    await user.type(screen.getByLabelText("Local file path"), "/tmp/recovered.bin");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(await screen.findByText("recovered.bin")).toBeInTheDocument();
    expect(spy).toHaveBeenCalledTimes(3);
  });

  it("I4: supports Cancel during read, discards late responses on replacement, and clears prior filename on Close", async () => {
    const user = userEvent.setup();
    let resolveFirst!: (value: ArtifactInspection) => void;
    let firstSignal: AbortSignal | undefined;
    let resolveSecond!: (value: ArtifactInspection) => void;

    const spy = vi
      .spyOn(inspectApi, "inspectArtifact")
      .mockImplementationOnce((_path, signal) => {
        firstSignal = signal;
        return new Promise<ArtifactInspection>((resolve) => {
          resolveFirst = resolve;
        });
      })
      .mockImplementationOnce((_path, signal) => {
        firstSignal = signal;
        return new Promise<ArtifactInspection>((resolve) => {
          resolveFirst = resolve;
        });
      })
      .mockImplementationOnce(() => {
        return new Promise<ArtifactInspection>((resolve) => {
          resolveSecond = resolve;
        });
      });

    render(<InspectArtifactPage />);

    // 1. Cancel during read aborts request and returns to empty state
    await user.type(screen.getByLabelText("Local file path"), "/tmp/slow-first.bin");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(screen.getByLabelText("Reading metadata")).toHaveTextContent("Reading metadata…");

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(firstSignal?.aborted).toBe(true);
    expect(screen.queryByLabelText("Reading metadata")).toBeNull();

    // 2. Replace during read: start a read, replace it before it finishes, resolve the stale first read late
    await user.clear(screen.getByLabelText("Local file path"));
    await user.type(screen.getByLabelText("Local file path"), "/tmp/stale-first.bin");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(screen.getByLabelText("Reading metadata")).toHaveTextContent("Reading metadata…");
    const staleResolve = resolveFirst;
    const staleSignal = firstSignal;

    await user.clear(screen.getByLabelText("Local file path"));
    await user.type(screen.getByLabelText("Local file path"), "/tmp/fresh-second.bin");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(staleSignal?.aborted).toBe(true);

    // Late resolution from the replaced first request must be discarded
    staleResolve(makeInspection({ basename: "stale-first.bin" }));
    await waitFor(() => expect(screen.getByLabelText("Reading metadata")).toHaveTextContent("Reading metadata…"));
    expect(screen.queryByText("stale-first.bin")).toBeNull();

    // Now the replacement resolves and is shown
    resolveSecond(makeInspection({ basename: "fresh-second.bin" }));
    expect(await screen.findByText("fresh-second.bin")).toBeInTheDocument();
    expect(screen.queryByText("stale-first.bin")).toBeNull();

    // 3. Close clears the in-memory result so no prior filename appears
    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByText("fresh-second.bin")).toBeNull();
    expect(screen.getByLabelText("Local file path")).toHaveValue("");
    expect(spy).toHaveBeenCalledTimes(3);
  });

  it("renders a div root without nested <main> and exposes data-page-title + tabIndex=-1 on h1", () => {
    const { container } = render(<InspectArtifactPage />);
    expect(container.querySelector("main")).toBeNull();
    expect(container.querySelector("div.inspect-page")).not.toBeNull();
    const heading = screen.getByRole("heading", { level: 1, name: "Inspect artifact" });
    expect(heading).toHaveAttribute("data-page-title");
    expect(heading).toHaveAttribute("tabindex", "-1");
  });

  it("restores focus to the path input on standalone Close and Escape without stealing external focus", async () => {
    const user = userEvent.setup();
    vi.spyOn(inspectApi, "inspectArtifact").mockResolvedValue(makeInspection({ basename: "AppBuild" }));

    render(
      <>
        <button type="button">Outside nav</button>
        <InspectArtifactPage />
      </>,
    );

    // 1. Clicking Close in standalone mode restores focus to path input
    await user.type(screen.getByLabelText("Local file path"), "/tmp/AppBuild");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(await screen.findByText("AppBuild")).toBeInTheDocument();

    const closeBtn = screen.getByRole("button", { name: "Close" });
    closeBtn.focus();
    await user.click(closeBtn);
    await waitFor(() => expect(screen.getByLabelText("Local file path")).toHaveFocus());

    // 2. Pressing Escape while focus is inside the result restores focus to path input
    await user.type(screen.getByLabelText("Local file path"), "/tmp/AppBuild");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(await screen.findByText("AppBuild")).toBeInTheDocument();

    screen.getByRole("button", { name: "Close" }).focus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.getByLabelText("Local file path")).toHaveFocus());

    // 3. Pressing Escape while focus is outside the page does not steal external focus
    await user.type(screen.getByLabelText("Local file path"), "/tmp/AppBuild");
    await user.click(screen.getByRole("button", { name: "Inspect file" }));
    expect(await screen.findByText("AppBuild")).toBeInTheDocument();

    const outside = screen.getByRole("button", { name: "Outside nav" });
    outside.focus();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByLabelText("Local file path")).toBeInTheDocument();
    expect(outside).toHaveFocus();
  });

  it("UX-486: pickLocalArtifactPath distinguishes picked, cancelled, unavailable, denied, and invalid outcomes", async () => {
    // No desktop bridge -> unavailable
    withTauriBridge();
    expect(await inspectApi.pickLocalArtifactPath()).toMatchObject({ kind: "unavailable" });

    // Valid selection -> picked
    const invoke = vi.fn(() => "/tmp/build/OrbynApp");
    withTauriBridge(invoke);
    expect(await inspectApi.pickLocalArtifactPath()).toEqual({
      kind: "picked",
      path: "/tmp/build/OrbynApp",
    });
    expect(invoke).toHaveBeenCalledExactlyOnceWith("pick_local_file");

    // Clean cancel -> cancelled
    withTauriBridge(() => null);
    expect(await inspectApi.pickLocalArtifactPath()).toEqual({ kind: "cancelled" });

    // Unregistered / unavailable command -> unavailable
    withTauriBridge(() => Promise.reject(new Error("Command pick_local_file not found")));
    expect(await inspectApi.pickLocalArtifactPath()).toMatchObject({ kind: "unavailable" });
    withTauriBridge(() => Promise.reject("unavailable"));
    expect(await inspectApi.pickLocalArtifactPath()).toMatchObject({ kind: "unavailable" });

    // Denied caller -> error mentioning access denied
    withTauriBridge(() => Promise.reject("forbidden"));
    const denied = await inspectApi.pickLocalArtifactPath();
    expect(denied.kind).toBe("error");
    if (denied.kind === "error") expect(denied.message).toMatch(/denied/i);

    // Unexpected failure & malformed paths -> error
    withTauriBridge(() => Promise.reject(new Error("dialog crashed")));
    expect(await inspectApi.pickLocalArtifactPath()).toMatchObject({ kind: "error" });
    for (const bad of ["", "   ", "bad\npath", 42, { path: "/tmp/x" }]) {
      withTauriBridge(() => bad);
      expect(await inspectApi.pickLocalArtifactPath()).toMatchObject({ kind: "error" });
    }
  });

  it("UX-486: Choose file handles native pick, silent cancel, and accessible alert + input focus on failure/unavailable", async () => {
    const user = userEvent.setup();
    const inspectSpy = vi
      .spyOn(inspectApi, "inspectArtifact")
      .mockResolvedValue(makeInspection({ basename: "PickedBuild" }));

    // 1. Clean user cancel stays silent (no role="alert") and preserves manual entry
    withTauriBridge(vi.fn(() => null));
    render(<InspectArtifactPage />);
    const chooseBtn = screen.getByRole("button", { name: "Choose file" });
    await user.click(chooseBtn);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(inspectSpy).not.toHaveBeenCalled();

    // 2. Unregistered / unavailable picker renders accessible alert and focuses manual path input
    withTauriBridge(vi.fn(() => Promise.reject(new Error("Command pick_local_file not found"))));
    await user.click(chooseBtn);
    const unavailableAlert = await screen.findByRole("alert");
    expect(within(unavailableAlert).getByText("File picker unavailable")).toBeInTheDocument();
    expect(within(unavailableAlert).getByText(/Enter a local file path below/i)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByLabelText("Local file path")).toHaveFocus());

    // 3. Denied picker renders accessible alert and focuses manual path input
    withTauriBridge(vi.fn(() => Promise.reject("forbidden")));
    await user.click(chooseBtn);
    const deniedAlert = await screen.findByRole("alert");
    expect(within(deniedAlert).getByText("Couldn’t open file picker")).toBeInTheDocument();
    expect(within(deniedAlert).getByText(/denied/i)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByLabelText("Local file path")).toHaveFocus());

    // 4. Native pick succeeds and inspects the chosen path
    withTauriBridge(vi.fn(() => "/tmp/PickedBuild"));
    await user.click(chooseBtn);
    expect(await screen.findByText("PickedBuild")).toBeInTheDocument();
    expect(inspectSpy).toHaveBeenCalledExactlyOnceWith("/tmp/PickedBuild", expect.any(AbortSignal));
  });
});
