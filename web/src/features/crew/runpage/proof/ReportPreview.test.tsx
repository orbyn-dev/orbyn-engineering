import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as downloads from "../../../../lib/download";
import { PROOF_HEAD, PROOF_NOW, taskDetail, withProof } from "../fixture";
import { PublishDialog } from "../PublishDialog";
import { runPageModel } from "../runExport";

const model = runPageModel(taskDetail(), "2026-11-07T15:00:00Z", withProof(PROOF_HEAD, true, {
  prompt: { text: "Private prompt", hidden: false, truncated: false },
}), undefined, PROOF_NOW);
const dialog = (over = model) => <PublishDialog taskId="task-redirect" model={over} pull={142} saved={false}
  onSave={vi.fn()} onCopy={vi.fn()} onClose={vi.fn()} />;
afterEach(() => vi.restoreAllMocks());

it("previews the selected historical receipt and prints or downloads only by explicit choice", async () => {
  const user = userEvent.setup();
  const save = vi.spyOn(downloads, "saveTextFile").mockImplementation(() => {});
  render(dialog());
  await user.click(screen.getByRole("checkbox", { name: "Findings" }));
  await user.click(screen.getByText("Preview what is saved or copied"));
  const report = within(screen.getByRole("region", { name: "Report summary" }));
  expect(report.queryByText(model.title)).toBeNull();
  expect(report.getByText("Historical")).toBeVisible();
  expect(report.getByText("Not verified")).toBeVisible();
  expect(report.getByText("Current head")).not.toBeVisible();
  await user.click(report.getByText("Technical details"));
  for (const label of ["Owner", "Commit", "Published head", "Proof head", "Current head"]) {
    expect(report.getByText(label)).toBeVisible();
  }
  expect(report.getByText(PROOF_NOW)).toBeVisible();
  const frame = screen.getByTitle("Print report") as HTMLIFrameElement;
  expect(frame.srcdoc).not.toContain("Private prompt");
  expect(frame.srcdoc).not.toContain("next accepts //host");
  expect(frame.srcdoc).toContain(PROOF_NOW);
  expect(frame.srcdoc).not.toMatch(/<script/i);
  const print = vi.fn();
  Object.defineProperty(frame.contentWindow, "print", { value: print });
  fireEvent.load(frame);
  expect(print).not.toHaveBeenCalled();
  expect(save).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Print" }));
  expect(print).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole("button", { name: "Save JSON" }));
  expect(save).toHaveBeenCalledTimes(1);
  const [name, text, mime] = save.mock.calls[0]!;
  expect(name).not.toContain("auth-redirect");
  expect(name).toMatch(/-run\.json$/);
  expect(mime).toMatch(/^application\/json/);
  const json = JSON.parse(text);
  expect(json).toMatchObject({ outcome: "Historical", currentHead: PROOF_NOW, proofHead: PROOF_HEAD });
  expect(json).not.toHaveProperty("findings");
  expect(json).not.toHaveProperty("prompt");
});

it("retires all export actions if a receipt changes while open, even on the same commit", async () => {
  const view = render(dialog());
  await userEvent.click(screen.getByText("Preview what is saved or copied"));
  view.rerender(dialog({ ...model, generatedAt: "later" }));
  expect(screen.getByText("Technical details")).toBeVisible();
  view.rerender(dialog({ ...model, checkList: [] }));
  view.rerender(dialog());
  expect(screen.getByRole("alert")).toHaveTextContent("This revision is unavailable.");
  expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual(["Close"]);
  expect(screen.queryByTitle("Print report")).toBeNull();
});

it("UX-543: wraps the preview launcher with focus-ring room and preserves Back focus return", async () => {
  const user = userEvent.setup();
  const css = readFileSync(join(process.cwd(), "src/features/crew/runpage/runpage.css"), "utf8");
  expect(css).toMatch(/\.rp-preview-open\s*\{[^}]*padding:\s*4px;/s);
  expect(css).toMatch(/\.rp-dialog\s+\[data-report-preview-open\]\s*\{[^}]*max-width:\s*100%;[^}]*white-space:\s*normal;/s);
  render(dialog());
  const launcher = screen.getByRole("button", { name: "Preview what is saved or copied" });
  expect(launcher.parentElement).toHaveClass("rp-preview-open");
  launcher.focus();
  await user.keyboard("{Enter}");
  const back = screen.getByRole("button", { name: "Back" });
  expect(back).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("button", { name: "Preview what is saved or copied" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("button", { name: "Back" })).toHaveFocus();
});
