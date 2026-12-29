import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { emptyTaskArtifacts, taskArtifacts } from "../flow/live/fixture";
import { runPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";
import { SAVED_ON_DEVICE } from "./runExport";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const created: Blob[] = [];
let written: string[] = [];

beforeEach(() => {
  created.length = 0;
  written = [];
  vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage({
    prompt: { text: "Use the staging token sk-abcdefghijklmnopqrstuvwx for the e2e run only.", hidden: false, truncated: false },
  })))));
  URL.createObjectURL = vi.fn((blob: Blob) => { created.push(blob); return "blob:run-page"; });
  URL.revokeObjectURL = vi.fn();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  useUi.setState({ toasts: [] });
});
afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const open = async (opener = "Save as file") => {
  const user = userEvent.setup();
  // user-event installs its own clipboard, so the page's clipboard is set after it.
  Object.defineProperty(navigator, "clipboard", { value: { writeText: vi.fn((text: string) => { written.push(text); return Promise.resolve(); }) }, configurable: true });
  const rendered = render(<RunPage detail={taskDetail()} pull={142} />);
  await user.click(await screen.findByRole("button", { name: opener }));
  return { user, dialog: screen.getByRole("dialog", { name: "Save or copy this run" }), unmount: rendered.unmount };
};

describe("the Run page's save or copy panel", () => {
  it("runpage-publish-menu: both actions open the panel, and nothing is written or copied until a choice is made", async () => {
    const { dialog, user } = await open("Copy PR comment");
    expect(within(dialog).getByText(/Orbyn uploads nothing/)).toBeInTheDocument();
    expect(written).toHaveLength(0);
    expect(created).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(written).toHaveLength(0);
    // Every request so far is the read that drew the page.
    for (const [, init] of vi.mocked(fetch).mock.calls) expect(init?.method ?? "GET").toBe("GET");
  });

  it("runpage-publish-menu: the result and the hidden secrets are locked on, the checks, route and findings start on, the prompt starts off", async () => {
    const { dialog } = await open();
    for (const name of ["Result", "Secrets hidden"]) {
      const box = within(dialog).getByRole("checkbox", { name });
      expect(box).toBeChecked();
      expect(box).toBeDisabled();
    }
    for (const name of ["Route", "Checks", "Findings"]) expect(within(dialog).getByRole("checkbox", { name })).toBeChecked();
    expect(within(dialog).getByRole("checkbox", { name: "Prompt" })).not.toBeChecked();
    expect(within(dialog).getByText(/Off\. It can hold private context/)).toBeInTheDocument();
    expect(within(dialog).getByText(/this cannot be turned off/)).toBeInTheDocument();
  });

  it("runpage-publish-menu: omits Share a link; when no diff is available Diff says so and cannot be turned on", async () => {
    const { dialog } = await open();
    expect(within(dialog).queryByRole("checkbox", { name: "Share a link" })).toBeNull();
    expect(within(dialog).queryByText("Planned")).toBeNull();

    const diff = within(dialog).getByRole("checkbox", { name: "Diff" });
    expect(diff).toBeDisabled();
    expect(diff).not.toBeChecked();
    expect(within(dialog).getByText("No diff is available for this task.")).toBeInTheDocument();
  });

  it("runpage-publish-menu: when the diff is empty or absent the Diff row says why and cannot be turned on", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn((url: string) =>
        Promise.resolve(
          answer(
            String(url).endsWith("/artifacts")
              ? emptyTaskArtifacts()
              : runPage(),
          ),
        ),
      ),
    );
    const first = await open();
    const diff = within(first.dialog).getByRole("checkbox", { name: "Diff" });
    expect(diff).toBeDisabled();
    expect(diff).not.toBeChecked();
    expect(within(first.dialog).getByText("This task has no checkout, so there is no diff.")).toBeInTheDocument();
    await first.user.click(within(first.dialog).getByRole("button", { name: "Cancel" }));
    first.unmount();

    vi.stubGlobal(
      "fetch",
      vi.fn((url: string) =>
        Promise.resolve(
          answer(
            String(url).endsWith("/artifacts")
              ? taskArtifacts({ diff: { base: "0b1e5f0", files: [], files_total: 0, added: 0, removed: 0, truncated: false }, diff_absent: null })
              : runPage(),
          ),
        ),
      ),
    );
    const second = await open();
    expect(within(second.dialog).getByRole("checkbox", { name: "Diff" })).toBeDisabled();
    expect(within(second.dialog).getByText("No files changed in this checkout.")).toBeInTheDocument();
  });

  it("runpage-publish-menu: when the run has a diff, Diff starts on and toggles inclusion in Save as file and Copy PR comment", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn((url: string) =>
        Promise.resolve(
          answer(String(url).endsWith("/artifacts") ? taskArtifacts() : runPage()),
        ),
      ),
    );
    const { dialog, user } = await open("Copy PR comment");
    const box = within(dialog).getByRole("checkbox", { name: "Diff" });
    expect(box).toBeEnabled();
    expect(box).toBeChecked();
    expect(within(dialog).getByText("Changed files and line counts from this checkout.")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Copy PR comment" }));
    expect(written[0]).toContain("Diff: 2 files · \\+18 −4");
    expect(written[0]).toContain("auth/redirect.ts");

    await user.click(screen.getByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file" }));
    const savedHtml = await created[0]!.text();
    expect(savedHtml).toContain("<h2>Diff</h2>");
    expect(savedHtml).toContain("auth/redirect.ts");

    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    const reopened = screen.getByRole("dialog");
    await user.click(within(reopened).getByRole("checkbox", { name: "Diff" }));
    expect(within(reopened).getByText("Off.")).toBeInTheDocument();
    await user.click(within(reopened).getByRole("button", { name: "Copy PR comment" }));
    expect(written[1]).not.toContain("Diff:");

    await user.click(screen.getByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("checkbox", { name: "Diff" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file" }));
    expect(await created[1]!.text()).not.toContain("<h2>Diff</h2>");
  });

  it("runpage-publish-menu: with no plan reported the Plan row says so and cannot be turned on", async () => {
    const { dialog } = await open();
    const box = within(dialog).getByRole("checkbox", { name: "Plan" });
    expect(box).toBeDisabled();
    expect(box).not.toBeChecked();
    expect(within(dialog).getByText("No plan was reported.")).toBeInTheDocument();
  });

  it("runpage-publish-menu: when the run read is absent (404) the Plan row says so and cannot be turned on", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "task not found" }, 404))));
    const { dialog } = await open();
    const box = within(dialog).getByRole("checkbox", { name: "Plan" });
    expect(box).toBeDisabled();
    expect(box).not.toBeChecked();
    expect(within(dialog).getByText("No plan was reported.")).toBeInTheDocument();
  });

  it("runpage-publish-menu: when the run has plan steps, Plan starts on and toggles inclusion in Save as file and Copy PR comment", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage({
      plan: [
        { step: "Inspect auth/redirect.ts", engine: "claude", status: "completed" },
        { step: "Add redirect unit tests", engine: "codex", status: "running" },
      ],
    })))));
    const { dialog, user } = await open("Copy PR comment");
    const box = within(dialog).getByRole("checkbox", { name: "Plan" });
    expect(box).toBeEnabled();
    expect(box).toBeChecked();
    expect(within(dialog).getByText("The worker’s plan steps, with engine and state.")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Copy PR comment" }));
    expect(written[0]).toContain("Plan: 2 steps · 1 done");
    expect(written[0]).toContain("Inspect auth/redirect.ts");
    expect(written[0]).toContain("Add redirect unit tests");

    await user.click(screen.getByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file" }));
    expect(await created[0]!.text()).toContain("<h2>Plan</h2>");

    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    const reopened = screen.getByRole("dialog");
    await user.click(within(reopened).getByRole("checkbox", { name: "Plan" }));
    expect(within(reopened).getByText("Off.")).toBeInTheDocument();
    await user.click(within(reopened).getByRole("button", { name: "Copy PR comment" }));
    expect(written[1]).not.toContain("Plan:");

    await user.click(screen.getByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("checkbox", { name: "Plan" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file" }));
    expect(await created[1]!.text()).not.toContain("<h2>Plan</h2>");
  });

  it("runpage-publish-menu: Copy PR comment copies only the chosen sections, and the Prompt switch adds the prompt", async () => {
    const { dialog, user } = await open("Copy PR comment");
    await user.click(within(dialog).getByRole("checkbox", { name: "Findings" }));
    await user.click(within(dialog).getByRole("button", { name: "Copy PR comment" }));
    expect(written).toHaveLength(1);
    expect(written[0]).toContain("pnpm lint");
    expect(written[0]).not.toContain("Findings:");
    expect(written[0]).not.toContain("Prompt:");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await screen.findByText(/Copied to the clipboard/)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("checkbox", { name: "Prompt" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Copy PR comment" }));
    expect(written[1]).toContain("Prompt:");
    expect(written[1]).not.toContain("sk-abcdefghijklmnopqrstuvwx");
  });

  it("runpage-publish-menu: Save as file leaves the prompt out of the saved page unless chosen", async () => {
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Save as file" }));
    const text = await created[0]!.text();
    expect(text).toContain("<h2>Checks</h2>");
    expect(text).not.toContain("<h2>Prompt</h2>");
  });

  it("runpage-publish-menu: with no prompt saved the Prompt row says so and cannot be turned on", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "task not found" }, 404))));
    const { dialog } = await open();
    expect(within(dialog).getByRole("checkbox", { name: "Prompt" })).toBeDisabled();
    expect(within(dialog).getByText("No prompt was saved for this task.")).toBeInTheDocument();
  });

  it("runpage-publish-menu: in the desktop shell Save as file opens the system dialog through save_run_page, keeps no path and says so in the comment", async () => {
    const calls: Array<{ command: string; args?: Record<string, unknown> }> = [];
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      invoke: (command: string, args?: Record<string, unknown>) => { calls.push({ command, args }); return Promise.resolve("/Users/someone/Desktop/run.html"); },
    };
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Save as file" }));
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0]!.command).toBe("save_run_page");
    expect(calls[0]!.args).toMatchObject({ name: "engineering-report-run.html" });
    expect(String(calls[0]!.args!.contents)).toContain("<!doctype html>");
    expect(created).toHaveLength(0);
    expect(await screen.findByRole("status")).toHaveTextContent("/Users/someone/Desktop/run.html");
    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Copy PR comment" }));
    expect(written[0]).toContain(SAVED_ON_DEVICE);
    expect(written[0]).not.toContain("/Users/");
  });

  it("runpage-publish-menu: a cancelled system dialog saves nothing and says nothing; a failed one says so", async () => {
    let answerWith: () => Promise<unknown> = () => Promise.resolve(null);
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = { invoke: () => answerWith() };
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Save as file" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(useUi.getState().toasts).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Copy PR comment" }));
    expect(written[0]).not.toContain(SAVED_ON_DEVICE);

    answerWith = () => Promise.reject({ code: "write_failed", reason: "Permission denied" });
    await user.click(screen.getByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t save the file. Nothing was written.");
  });

  it("runpage-publish-menu: a browser download that throws says the file could not be saved and does not mark it saved", async () => {
    URL.createObjectURL = vi.fn(() => { throw new Error("blocked"); });
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Save as file" }));
    await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Couldn’t save the file."));
    await user.click(screen.getByRole("button", { name: "Copy PR comment" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Copy PR comment" }));
    expect(written[0]).not.toContain(SAVED_ON_DEVICE);
  });

  it("runpage-publish-preview: Preview lists each section with a size, what is left out, the hidden values and the Markdown of the comment", async () => {
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("checkbox", { name: "Prompt" }));
    await user.click(within(dialog).getByRole("button", { name: "Preview what is saved or copied" }));
    const view = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    await user.click(within(view).getByText("Technical details"));
    const rows = within(view).getAllByRole("row").map((row) => row.textContent);
    expect(rows.some((row) => row?.startsWith("Result") && /KB$/.test(row))).toBe(true);
    expect(rows.some((row) => /^Checks, 2\d? ?KB|^Checks, 2/.test(row ?? ""))).toBe(true);
    expect(rows.some((row) => /^Findings, 2/.test(row ?? ""))).toBe(true);
    expect(rows.some((row) => /^Prompt\d/.test(row ?? ""))).toBe(true);
    expect(within(view).getByText("Not included").parentElement).toHaveTextContent("Plan, Diff");
    expect(within(view).getByText(/1 value hidden/)).toHaveTextContent("cannot be turned off");
    const md = within(view).getByLabelText("The comment, as Markdown");
    expect(md).toHaveTextContent("Crew run for #142");
    expect(md.textContent).not.toContain("sk-abcdefghijklmnopqrstuvwx");
    expect(within(view).getByText(/Neither uploads anything/)).toBeInTheDocument();
    expect(written).toHaveLength(0);
  });

  it("runpage-publish-preview: a section turned off moves to Not included, and Back returns to the choices with them kept", async () => {
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("checkbox", { name: "Findings" }));
    await user.click(within(dialog).getByRole("button", { name: "Preview what is saved or copied" }));
    const view = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    expect(within(view).queryByRole("cell", { name: /^Findings/ })).toBeNull();
    expect(within(view).getByText("Not included").parentElement).toHaveTextContent("Plan, Findings, Diff, Prompt");
    expect(within(view).getByLabelText("The comment, as Markdown").textContent).not.toContain("Findings:");
    await user.click(within(view).getByRole("button", { name: "Back" }));
    const back = screen.getByRole("dialog", { name: "Save or copy this run" });
    expect(within(back).getByRole("checkbox", { name: "Findings" })).not.toBeChecked();
  });

  it("runpage-publish-preview: when the run has a plan, Preview lists Plan with its step count and moves it to Not included when turned off", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage({
      plan: [
        { step: "Inspect auth/redirect.ts", engine: "claude", status: "completed" },
        { step: "Add redirect unit tests", engine: "codex", status: "pending" },
      ],
    })))));
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Preview what is saved or copied" }));
    const view = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    await user.click(within(view).getByText("Technical details"));
    const rows = within(view).getAllByRole("row").map((row) => row.textContent);
    expect(rows.some((row) => /^Plan, 2 steps\d/.test(row ?? ""))).toBe(true);
    expect(within(view).getByText("Not included").parentElement).toHaveTextContent("Diff, Prompt");
    expect(within(view).getByLabelText("The comment, as Markdown")).toHaveTextContent("Plan: 2 steps · 1 done");

    await user.click(within(view).getByRole("button", { name: "Back" }));
    const back = screen.getByRole("dialog", { name: "Save or copy this run" });
    await user.click(within(back).getByRole("checkbox", { name: "Plan" }));
    await user.click(within(back).getByRole("button", { name: "Preview what is saved or copied" }));
    const updated = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    expect(within(updated).queryByRole("cell", { name: /^Plan/ })).toBeNull();
    expect(within(updated).getByText("Not included").parentElement).toHaveTextContent("Plan, Diff, Prompt");
    expect(within(updated).getByLabelText("The comment, as Markdown").textContent).not.toContain("Plan:");
  });

  it("runpage-publish-preview: when the run has a diff, Preview lists Diff with its file count and moves it to Not included when turned off", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn((url: string) =>
        Promise.resolve(
          answer(String(url).endsWith("/artifacts") ? taskArtifacts() : runPage()),
        ),
      ),
    );
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Preview what is saved or copied" }));
    const view = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    await user.click(within(view).getByText("Technical details"));
    const rows = within(view).getAllByRole("row").map((row) => row.textContent);
    expect(rows.some((row) => /^Diff, 2 files\d/.test(row ?? ""))).toBe(true);
    expect(within(view).getByText("Not included").parentElement).toHaveTextContent("Plan, Prompt");
    expect(within(view).getByLabelText("The comment, as Markdown")).toHaveTextContent("Diff: 2 files · \\+18 −4");

    await user.click(within(view).getByRole("button", { name: "Back" }));
    const back = screen.getByRole("dialog", { name: "Save or copy this run" });
    await user.click(within(back).getByRole("checkbox", { name: "Diff" }));
    await user.click(within(back).getByRole("button", { name: "Preview what is saved or copied" }));
    const updated = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    expect(within(updated).queryByRole("cell", { name: /^Diff/ })).toBeNull();
    expect(within(updated).getByText("Not included").parentElement).toHaveTextContent("Plan, Diff, Prompt");
    expect(within(updated).getByLabelText("The comment, as Markdown").textContent).not.toContain("Diff:");
  });

  it("runpage-publish-preview: omits Not included when every chooser section is available and checked", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn((url: string) =>
        Promise.resolve(
          answer(
            String(url).endsWith("/artifacts")
              ? taskArtifacts()
              : runPage({
                  plan: [{ step: "Inspect auth/redirect.ts", engine: "claude", status: "completed" }],
                }),
          ),
        ),
      ),
    );
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("checkbox", { name: "Prompt" }));
    await user.click(within(dialog).getByRole("button", { name: "Preview what is saved or copied" }));
    const view = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    expect(within(view).queryByText("Not included")).toBeNull();
  });

  it("runpage-publish-preview: Copy PR comment and Save as file work from the preview", async () => {
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Preview what is saved or copied" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Copy PR comment" }));
    expect(written).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Save as file" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Preview what is saved or copied" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Save as file…" }));
    expect(created).toHaveLength(1);
  });

  it("runpage-publish-preview: keeps focus inside the dialog when switching between choose and preview views", async () => {
    const { dialog, user } = await open();
    await user.click(within(dialog).getByRole("button", { name: "Preview what is saved or copied" }));
    const preview = screen.getByRole("dialog", { name: "Preview: what is saved or copied" });
    expect(document.activeElement).not.toBe(document.body);
    expect(preview.contains(document.activeElement)).toBe(true);
    expect(within(preview).getByRole("button", { name: "Back" })).toHaveFocus();

    await user.click(within(preview).getByRole("button", { name: "Back" }));
    const chooser = screen.getByRole("dialog", { name: "Save or copy this run" });
    expect(document.activeElement).not.toBe(document.body);
    expect(chooser.contains(document.activeElement)).toBe(true);
    expect(within(chooser).getByRole("button", { name: "Preview what is saved or copied" })).toHaveFocus();
  });

  it("runpage-publish-labels: clicking option label text toggles its checkbox", async () => {
    const { dialog, user } = await open();
    const routeBox = within(dialog).getByRole("checkbox", { name: "Route" });
    expect(routeBox).toBeChecked();
    await user.click(within(dialog).getByText("Route"));
    expect(routeBox).not.toBeChecked();
    await user.click(within(dialog).getByText("Route"));
    expect(routeBox).toBeChecked();
  });
});
