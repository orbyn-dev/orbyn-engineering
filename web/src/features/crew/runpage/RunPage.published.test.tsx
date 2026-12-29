import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { runPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";
import { SAVED_ON_DEVICE } from "./runExport";

const PATH = "/Users/someone/Desktop/run.html";
let written: string[] = [];
let calls: Array<{ command: string; args?: Record<string, unknown> }> = [];
let answers: Record<string, () => Promise<unknown>> = {};

beforeEach(() => {
  written = [];
  calls = [];
  answers = { save_run_page: () => Promise.resolve(PATH), reveal_saved_run_page: () => Promise.resolve(null) };
  vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(new Response(JSON.stringify(runPage()), { status: 200 }))));
  URL.createObjectURL = vi.fn(() => "blob:run-page");
  URL.revokeObjectURL = vi.fn();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  useUi.setState({ toasts: [] });
});
afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const desktop = () => {
  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
    invoke: (command: string, args?: Record<string, unknown>) => { calls.push({ command, args }); return answers[command]!(); },
  };
};

const saveOnce = async () => {
  const user = userEvent.setup();
  Object.defineProperty(navigator, "clipboard", { value: { writeText: vi.fn((text: string) => { written.push(text); return Promise.resolve(); }) }, configurable: true });
  render(<RunPage detail={taskDetail()} pull={142} />);
  await user.click(await screen.findByRole("button", { name: "Save as file" }));
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file" }));
  return user;
};

describe("the Run page after a save", () => {
  it("runpage-published: the header says Saved, shows where the file is and offers Show in folder and Copy the path", async () => {
    desktop();
    await saveOnce();
    const notice = await screen.findByRole("status");
    expect(notice).toHaveTextContent(`to the place you chose in the file dialog: ${PATH}`);
    expect(notice).toHaveTextContent("It is one static page");
    expect(screen.getByText("Saved")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Show in folder" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy the path" })).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("runpage-published: Copy the path writes the path to the clipboard and makes no host call", async () => {
    desktop();
    const user = await saveOnce();
    await user.click(await screen.findByRole("button", { name: "Copy the path" }));
    expect(written).toEqual([PATH]);
    expect(await screen.findByText("Path copied.")).toBeInTheDocument();
    expect(calls.map((call) => call.command)).toEqual(["save_run_page"]);
  });

  it("runpage-published: Show in folder asks the host to reveal the path it returned, and says nothing when it works", async () => {
    desktop();
    const user = await saveOnce();
    await user.click(await screen.findByRole("button", { name: "Show in folder" }));
    await waitFor(() => expect(calls.map((call) => call.command)).toEqual(["save_run_page", "reveal_saved_run_page"]));
    expect(calls[1]!.args).toEqual({ path: PATH });
    expect(screen.queryByText(/is gone from that place/)).toBeNull();
  });

  it("runpage-published: a file that was moved says so and offers saving again; any other refusal says it could not show it", async () => {
    desktop();
    const user = await saveOnce();
    answers.reveal_saved_run_page = () => Promise.reject("missing");
    await user.click(await screen.findByRole("button", { name: "Show in folder" }));
    expect(await screen.findByText(/The file is gone from that place\. Save it again/)).toBeInTheDocument();
    answers.reveal_saved_run_page = () => Promise.reject("unknown_path");
    await user.click(screen.getByRole("button", { name: "Show in folder" }));
    expect(await screen.findByText("Couldn’t show the file in its folder.")).toBeInTheDocument();
  });

  it("runpage-published: the path stays out of the PR comment, which only says a file was saved", async () => {
    desktop();
    const user = await saveOnce();
    await screen.findByRole("status");
    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Copy PR comment" }));
    expect(written[0]).toContain(SAVED_ON_DEVICE);
    expect(written[0]).not.toContain("/Users/");
    expect(written[0]).not.toContain("run.html");
  });

  it("runpage-published: a cancelled dialog draws nothing: no notice, no error, no Saved mark", async () => {
    desktop();
    answers.save_run_page = () => Promise.resolve(null);
    await saveOnce();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText("Saved")).toBeNull();
    expect(screen.queryByRole("button", { name: "Show in folder" })).toBeNull();
    expect(useUi.getState().toasts).toHaveLength(0);
  });

  it("keeps the report open when native Save is cancelled and copies selected JSON without another save", async () => {
    desktop();
    answers.save_run_page = () => Promise.resolve(null);
    const user = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue(undefined);
    render(<RunPage detail={taskDetail()} pull={142} />);
    await user.click(await screen.findByRole("button", { name: "Save as file" }));
    await user.click(screen.getByRole("checkbox", { name: "Findings" }));
    await user.click(screen.getByText("Preview what is saved or copied"));
    const preview = within(screen.getByRole("dialog"));
    expect(preview.queryByText("Save JSON")).toBeNull();
    await user.click(preview.getByText("Save as file…"));
    expect(preview.getByText("Save as file…")).toHaveFocus();
    expect(write).not.toHaveBeenCalled();
    await user.click(preview.getByText("Copy JSON"));
    expect(await preview.findByRole("status")).toHaveTextContent("JSON copied.");
    expect(JSON.parse(write.mock.calls[0]![0])).not.toHaveProperty("findings");
    expect(calls.map((call) => call.command)).toEqual(["save_run_page"]);
  });

  it("waits for initial artifact data before binding the report", async () => {
    let release!: (value: Response) => void;
    const pending = new Promise<Response>((done) => { release = done; });
    vi.stubGlobal("fetch", vi.fn((url: string) => String(url).endsWith("/artifacts")
      ? pending : Promise.resolve(new Response(JSON.stringify(runPage())))));
    render(<RunPage detail={taskDetail()} />);
    const save = await screen.findByRole("button", { name: "Save as file" });
    expect(save).toBeDisabled();
    expect(screen.getByRole("button", { name: "Copy PR comment" })).toBeDisabled();
    await act(async () => release(new Response("{}", { status: 404 })));
    await waitFor(() => expect(save).toBeEnabled());
  });

  it("retires a failed native save and its retry when the proof changes", async () => {
    desktop();
    answers.save_run_page = () => Promise.reject({ code: "write_failed" });
    const user = userEvent.setup();
    const detail = taskDetail();
    const view = render(<RunPage detail={detail} currentHead="aaaaaaa" />);
    await user.click(await screen.findByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog")).getByText("Save as file"));
    expect(await screen.findByText("Choose another place")).toBeVisible();
    view.rerender(<RunPage detail={detail} currentHead="bbbbbbb" />);
    expect(screen.queryByText("Choose another place")).toBeNull();
    expect(calls).toHaveLength(1);
  });

  it("discards the old prompt-enabled retry after cancelling a new prompt-free save", async () => {
    desktop();
    answers.save_run_page = () => Promise.reject({ code: "write_failed" });
    const user = userEvent.setup();
    render(<RunPage detail={taskDetail()} />);
    await user.click(await screen.findByRole("button", { name: "Save as file" }));
    await user.click(screen.getByRole("checkbox", { name: "Prompt" }));
    await user.click(within(screen.getByRole("dialog")).getByText("Save as file"));
    expect(await screen.findByText("Choose another place")).toBeVisible();
    answers.save_run_page = () => Promise.resolve(null);
    await saveAgain(user);
    expect(calls[0]?.args?.contents).toContain("<h2>Prompt</h2>");
    expect(calls[1]?.args?.contents).not.toContain("<h2>Prompt</h2>");
    expect(screen.queryByText("Choose another place")).toBeNull();
  });

  it.each(["revision", "Back"])("ignores a pending reply after %s without closing the next view", async (change) => {
    desktop();
    let finish!: (path: string) => void;
    answers.save_run_page = () => new Promise((resolve) => { finish = resolve; });
    const user = userEvent.setup();
    const detail = taskDetail();
    const view = render(<RunPage detail={detail} currentHead="aaaaaaa" />);
    await user.click(await screen.findByRole("button", { name: "Save as file" }));
    await user.click(screen.getByText("Preview what is saved or copied"));
    await user.dblClick(screen.getByText("Save as file…"));
    expect(calls).toHaveLength(1);
    if (change === "Back") {
      await user.click(screen.getByText("Back"));
      await user.click(screen.getByRole("checkbox", { name: "Prompt" }));
    } else {
      view.rerender(<RunPage detail={detail} currentHead="bbbbbbb" />);
      await user.click(screen.getByText("Close"));
      await user.click(screen.getByRole("button", { name: "Save as file" }));
    }
    await act(async () => finish(PATH));
    expect(screen.getByRole("dialog")).toBeVisible();
    expect(screen.queryByText("Saved")).toBeNull();
    expect(screen.queryByText(PATH)).toBeNull();
  });

  it("runpage-published: in a browser the download works as before and the host-only buttons are absent", async () => {
    await saveOnce();
    await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Download started"));
    expect(screen.queryByRole("button", { name: "Show in folder" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy the path" })).toBeNull();
    expect(screen.queryByText("Saved")).toBeNull();
  });
});

const saveAgain = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(screen.getByRole("button", { name: "Save as file" }));
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file" }));
};

describe("the Run page after a second save", () => {
  it("runpage-published: a late Show in folder answer for the first file does not write a note for the second", async () => {
    desktop();
    const user = await saveOnce();
    let settle: (value: unknown) => void = () => {};
    answers.reveal_saved_run_page = () => new Promise((_, reject) => { settle = reject; });
    await user.click(await screen.findByRole("button", { name: "Show in folder" }));
    answers.save_run_page = () => Promise.resolve("/Users/someone/Desktop/second.html");
    await saveAgain(user);
    expect(await screen.findByText(/second\.html/)).toBeInTheDocument();
    await act(async () => { settle("missing"); });
    expect(screen.queryByText(/The file is gone from that place/)).toBeNull();
  });

  it("runpage-published: a late Show in folder answer for the first save does not write a note after the same path is saved again", async () => {
    desktop();
    const user = await saveOnce();
    let settle: (value: unknown) => void = () => {};
    answers.reveal_saved_run_page = () => new Promise((_, reject) => { settle = reject; });
    await user.click(await screen.findByRole("button", { name: "Show in folder" }));
    await saveAgain(user);
    await waitFor(() => expect(calls.filter((call) => call.command === "save_run_page")).toHaveLength(2));
    await act(async () => { settle("missing"); });
    expect(screen.queryByText(/The file is gone from that place/)).toBeNull();
  });

  it("runpage-published: Copy the path starts uncopied again when a different file is saved", async () => {
    desktop();
    const user = await saveOnce();
    await user.click(await screen.findByRole("button", { name: "Copy the path" }));
    expect(await screen.findByText("Path copied.")).toBeInTheDocument();
    answers.save_run_page = () => Promise.resolve("/Users/someone/Desktop/second.html");
    await saveAgain(user);
    expect(await screen.findByText(/second\.html/)).toBeInTheDocument();
    expect(screen.queryByText("Path copied.")).toBeNull();
  });
});

describe("the Run page when saving fails", () => {
  it("runpage-publish-error: write_failed says nothing was written and gives the system's reason and a way forward", async () => {
    desktop();
    answers.save_run_page = () => Promise.reject({ code: "write_failed", reason: "Permission denied (os error 13)" });
    await saveOnce();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t save the file. Nothing was written. Permission denied (os error 13). Choose another place, or copy the PR comment instead.");
    expect(within(alert).getByRole("button", { name: "Copy the error" })).toBeInTheDocument();
    expect(within(alert).getByRole("button", { name: "Choose another place" })).toBeInTheDocument();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it.each([
    ["forbidden", "Only the app window can save a run page.", "Copy the PR comment instead.", false],
    ["too_large", "The run page is larger than 8 MiB.", "Copy the PR comment instead.", false],
    ["unavailable", "The save dialog could not open.", "Choose another place, or copy the PR comment instead.", true],
    ["write_failed", "The folder you chose isn’t writable (permission denied)", "Choose another place, or copy the PR comment instead.", true],
  ])("runpage-publish-error: %s shows the shell's own reason verbatim with no wording of its own", async (code, reason, way, another) => {
    desktop();
    answers.save_run_page = () => Promise.reject({ code, reason });
    await saveOnce();
    const alert = await screen.findByRole("alert");
    const full = `Couldn’t save the file. Nothing was written. ${reason.replace(/\.?$/, ".")} ${way}`;
    expect(alert.querySelector("p")?.textContent).toBe(full);
    expect(within(alert).queryByRole("button", { name: "Choose another place" }) !== null).toBe(another);
    expect(within(alert).queryByRole("button", { name: "Choose what to save" }) !== null).toBe(code === "too_large");
  });

  it.each(["forbidden", "unavailable", "too_large", "write_failed"])("runpage-publish-error: %s without a reason falls back to one shared sentence", async (code) => {
    desktop();
    answers.save_run_page = () => Promise.reject({ code });
    await saveOnce();
    expect(await screen.findByRole("alert")).toHaveTextContent(/Nothing was written\. The system couldn’t write there\. (Choose another place, or copy|Copy) the PR comment instead\./);
  });

  it("runpage-publish-error: a rejection with no known shape still says nothing was written", async () => {
    desktop();
    answers.save_run_page = () => Promise.reject("boom");
    await saveOnce();
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t save the file. Nothing was written. Try again");
  });

  it("runpage-publish-error: Copy the error copies the sentence and Choose another place opens the system dialog again", async () => {
    desktop();
    answers.save_run_page = () => Promise.reject({ code: "write_failed", reason: "Permission denied" });
    const user = await saveOnce();
    const alert = await screen.findByRole("alert");
    await user.click(within(alert).getByRole("button", { name: "Copy the error" }));
    expect(written[0]).toContain("Couldn’t save the file. Nothing was written. Permission denied. Choose another place");
    expect(calls).toHaveLength(1);
    answers.save_run_page = () => Promise.resolve(PATH);
    await user.click(within(alert).getByRole("button", { name: "Choose another place" }));
    expect(await screen.findByRole("status")).toHaveTextContent(PATH);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(calls.map((call) => call.command)).toEqual(["save_run_page", "save_run_page"]);
  });

  it("runpage-publish-error: a failed save never marks the page saved in the PR comment", async () => {
    desktop();
    answers.save_run_page = () => Promise.reject({ code: "write_failed", reason: "Disk full" });
    const user = await saveOnce();
    await screen.findByRole("alert");
    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Copy PR comment" }));
    expect(written[0]).not.toContain(SAVED_ON_DEVICE);
  });
});
