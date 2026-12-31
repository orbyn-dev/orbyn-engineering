import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionPlan } from "../../../../generated/SessionPlan";
import { useUi } from "../../../../product/state/ui";
import { WorkflowPlanActions } from "../WorkflowPlanActions";
import { bugFixWorkflow } from "./test-support";

const workflowsCss = readFileSync(join(process.cwd(), "src/features/crew/workflows/workflows.css"), "utf8");
const initialInnerWidth = window.innerWidth;
const initialInnerHeight = window.innerHeight;
const initialZoom = document.documentElement.style.getPropertyValue("zoom");
const initialScale = document.documentElement.style.getPropertyValue("--ui-scale");

const plan: SessionPlan = {
  id: "plan-1",
  title: "Fix the approval timeout",
  markdown: "",
  constraints: "",
  steps: [
    { id: "plan-step-1", title: "Reproduce the approval timeout", completed: false },
    { id: "plan-step-2", title: "Verify the timeout checks", completed: false },
  ],
};

function setViewport(width: number, height: number, uiSize: 14 | 16 | 18 | 20) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: height });
  document.documentElement.style.setProperty("zoom", uiSize === 16 ? "" : String(uiSize / 16));
}

function ruleBody(css: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`${escaped}\\s*\\{([^}]*)\\}`, "m").exec(css);
  expect(match, `missing CSS rule for ${selector}`).not.toBeNull();
  return match![1]!;
}

function evalMinViewportExpr(expr: string, viewportPx: number, scale: number): number {
  const replaced = expr
    .replaceAll("100vw", `${viewportPx}px`)
    .replaceAll("var(--ui-scale, 1)", String(scale));
  const minMatch = /^min\(\s*(\d+(?:\.\d+)?)px\s*,\s*calc\((.+)\)\s*\)$/.exec(replaced.trim());
  const calcMatch = /^calc\((.+)\)$/.exec(replaced.trim());
  const evalCalc = (body: string): number => {
    const scaled = /^\(\s*(\d+(?:\.\d+)?)\s*px\s*-\s*(\d+(?:\.\d+)?)\s*px\s*\)\s*\/\s*(\d+(?:\.\d+)?)$/.exec(body.trim());
    if (scaled) return (Number(scaled[1]) - Number(scaled[2])) / Number(scaled[3]);
    throw new Error(`Unexpected calc expression: ${expr}`);
  };
  if (minMatch) return Math.min(Number(minMatch[1]), evalCalc(minMatch[2]!));
  if (calcMatch) return evalCalc(calcMatch[1]!);
  throw new Error(`Unexpected width expression: ${expr}`);
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

beforeEach(() => {
  localStorage.clear();
  useUi.setState({ drafts: {} });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      if (input === "/api/crew/projects/p1/workflows") {
        return json({
          project_id: "p1",
          workflows: [bugFixWorkflow({ name: "Release readiness verification workflow" })],
        });
      }
      return json({ code: "not_found", message: "Not found" }, 404);
    }),
  );
});

afterEach(() => {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: initialInnerWidth });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: initialInnerHeight });
  if (initialZoom) document.documentElement.style.setProperty("zoom", initialZoom);
  else document.documentElement.style.removeProperty("zoom");
  if (initialScale) document.documentElement.style.setProperty("--ui-scale", initialScale);
  else document.documentElement.style.removeProperty("--ui-scale");
  localStorage.clear();
  useUi.setState({ drafts: {} });
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("UX-636: Crew workflow dialog zoom clamping, wrapping footers, and scrolling", () => {
  it("clamps all four workflow dialog widths against --ui-scale across 320..640px and UI sizes 14..20", () => {
    const mobileBlock = /@media \(max-width:\s*520px\)\s*\{([\s\S]*?)\n\}/.exec(workflowsCss)?.[1] ?? "";
    expect(mobileBlock).not.toBe("");
    expect(workflowsCss).not.toMatch(/calc\(\s*100vw\s*-/);

    const selectors = [
      [".dialog.crew-workflow-dialog", 660],
      [".dialog.crew-workflow-save-dialog", 520],
      [".dialog.crew-workflow-use-dialog", 560],
      [".dialog.crew-workflow-delete-dialog", 440],
    ] as const;
    const widths = [320, 390, 519, 520, 521, 599, 600, 640, 1400] as const;
    const uiSizes = [14, 16, 18, 20] as const;

    const mobileWidthMatch = /width:\s*([^;]+);/.exec(mobileBlock)?.[1] ?? "";
    const mobileMaxMatch = /max-width:\s*([^;]+);/.exec(mobileBlock)?.[1] ?? "";

    for (const [selector, expectedDesktop] of selectors) {
      const rule = ruleBody(workflowsCss, selector);
      const widthExpr = /width:\s*([^;]+);/.exec(rule)?.[1] ?? "";
      const maxExpr = /max-width:\s*([^;]+);/.exec(rule)?.[1] ?? "";
      for (const viewportPx of widths) {
        for (const uiSize of uiSizes) {
          const scale = uiSize / 16;
          const activeWidthExpr = viewportPx <= 520 ? mobileWidthMatch : widthExpr;
          const activeMaxExpr = viewportPx <= 520 ? mobileMaxMatch : maxExpr;
          const localWidth = Math.min(
            evalMinViewportExpr(activeWidthExpr, viewportPx, scale),
            evalMinViewportExpr(activeMaxExpr, viewportPx, scale),
          );
          const renderedWidth = localWidth * scale;
          const minGutter = viewportPx <= 520 ? 16 : 24;
          expect(renderedWidth).toBeLessThanOrEqual(viewportPx - minGutter + 0.01);
          if (viewportPx === 1400 && uiSize === 16) {
            expect(localWidth).toBe(expectedDesktop);
          }
        }
      }
    }
  });

  it("keeps body scrollable, children unshrunk, and footer buttons wrapped/stacked without horizontal clipping", () => {
    const bodyRule = ruleBody(workflowsCss, ".crew-workflow-dialog .dialog-body");
    expect(bodyRule).toContain("min-height: 0;");
    expect(bodyRule).toContain("overflow-y: auto;");
    expect(bodyRule).toContain("overflow-wrap: anywhere;");

    const bodyChildrenRule = ruleBody(workflowsCss, ".crew-workflow-dialog .dialog-body > *");
    expect(bodyChildrenRule).toContain("flex: none;");
    expect(bodyChildrenRule).toContain("min-width: 0;");

    const footRule = ruleBody(workflowsCss, ".crew-workflow-dialog .dialog-foot");
    expect(footRule).toContain("flex-wrap: wrap;");
    expect(footRule).toContain("min-width: 0;");

    const footBtnRule = ruleBody(workflowsCss, ".crew-workflow-dialog .dialog-foot .btn");
    expect(footBtnRule).toContain("max-width: 100%;");
    expect(footBtnRule).toContain("white-space: normal;");
    expect(footBtnRule).toContain("overflow-wrap: anywhere;");

    const stackBlock = /@media \(max-width:\s*360px\)\s*\{([\s\S]*?)\n\}/.exec(workflowsCss)?.[1] ?? "";
    expect(stackBlock).toContain("flex-direction: column;");
    expect(stackBlock).toContain("width: 100%;");

    const inputRule = ruleBody(workflowsCss, ".crew-workflow-field input");
    expect(inputRule).toContain("width: 100%;");
    expect(inputRule).toContain("min-width: 0;");
  });

  it.each([
    [320, 16, "1"],
    [320, 18, "1.125"],
    [320, 20, "1.25"],
    [519, 20, "1.25"],
    [520, 20, "1.25"],
    [521, 20, "1.25"],
    [640, 18, "1.125"],
    [640, 20, "1.25"],
  ] as const)(
    "at %ipx width and UI size %i syncs --ui-scale=%s across all workflow dialogs and preserves full deletion copy and actions",
    async (width, uiSize, expectedScale) => {
      setViewport(width, 640, uiSize);
      const user = userEvent.setup();
      render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);

      await user.click(screen.getByRole("button", { name: "Save as workflow" }));
      const saveDialog = await screen.findByRole("dialog", { name: "Save as workflow" });
      expect(saveDialog).toHaveClass("dialog", "crew-workflow-dialog", "crew-workflow-save-dialog");
      expect(document.documentElement.style.getPropertyValue("--ui-scale")).toBe(expectedScale);
      expect(within(saveDialog).getByRole("button", { name: "Cancel" })).toBeVisible();
      expect(within(saveDialog).getByRole("button", { name: "Ask Chief to save" })).toBeVisible();
      await user.click(within(saveDialog).getByRole("button", { name: "Cancel" }));

      await user.click(screen.getByRole("button", { name: "Workflows" }));
      const listDialog = await screen.findByRole("dialog", { name: "Workflows" });
      expect(listDialog).toHaveClass("dialog", "crew-workflow-dialog");
      expect(await within(listDialog).findByText("Release readiness verification workflow")).toBeInTheDocument();

      await user.click(within(listDialog).getByRole("button", { name: /Delete workflow/ }));
      const deleteDialog = await screen.findByRole("dialog", { name: /Delete workflow/ });
      expect(deleteDialog).toHaveClass("dialog", "crew-workflow-dialog", "crew-workflow-delete-dialog");
      const deleteBody = deleteDialog.querySelector(".dialog-body") as HTMLElement;
      expect(deleteBody).toHaveTextContent(
        "This removes it for everyone in this project. Existing goals keep their plan.",
      );
      expect(within(deleteDialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
      await user.click(within(deleteDialog).getByRole("button", { name: "Cancel" }));

      await user.click(within(listDialog).getByRole("button", { name: /Use workflow/ }));
      const useDialog = await screen.findByRole("dialog", { name: "Use workflow" });
      expect(useDialog).toHaveClass("dialog", "crew-workflow-dialog", "crew-workflow-use-dialog");
      const foot = useDialog.querySelector(".dialog-foot") as HTMLElement;
      expect(within(foot).getByRole("button", { name: "Cancel" })).toBeVisible();
      expect(within(foot).getByRole("button", { name: "Put request in Chief composer" })).toBeVisible();
    },
  );

  it("preserves Tab wrapping, Escape/Cancel, and return focus under 320px UI size 20 zoom", async () => {
    setViewport(320, 640, 20);
    const user = userEvent.setup();
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    const trigger = screen.getByRole("button", { name: "Workflows" });
    await user.click(trigger);

    const listDialog = await screen.findByRole("dialog", { name: "Workflows" });
    await user.click(await within(listDialog).findByRole("button", { name: /Use workflow/ }));
    const useDialog = await screen.findByRole("dialog", { name: "Use workflow" });
    const objective = within(useDialog).getByLabelText("Objective");
    expect(objective).toHaveFocus();

    await user.type(objective, "Verify narrow zoom layout");
    const cancel = within(useDialog).getByRole("button", { name: "Cancel" });
    const primary = within(useDialog).getByRole("button", { name: "Put request in Chief composer" });
    expect(primary).toBeEnabled();

    objective.focus();
    await user.tab();
    expect(cancel).toHaveFocus();
    await user.tab();
    expect(primary).toHaveFocus();
    await user.tab();
    expect(objective).toHaveFocus();

    fireEvent(useDialog, new Event("cancel", { cancelable: true }));
    const reopenedList = await screen.findByRole("dialog", { name: "Workflows" });
    await waitFor(() => expect(within(reopenedList).getByRole("button", { name: "Close" })).toHaveFocus());

    fireEvent(reopenedList, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(trigger).toHaveFocus());
  });
});
