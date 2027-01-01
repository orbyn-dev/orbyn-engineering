import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import type { ImmunityProjectView } from "../../../../generated/ImmunityProjectView";
import { BugImmunityPanel } from "../futures";

afterEach(() => {
  vi.restoreAllMocks();
});

const TS = "2026-12-29T10:00:00Z";

const sampleImmunity: ImmunityProjectView = {
  enabled: true,
  rules: [
    {
      id: "rule-prop",
      projectId: "p1",
      title: "imm-stale-owner-reply",
      sourceComponent: "reviews",
      sourceRevision: "e421c7a",
      pattern: "ownershipHandoff",
      state: "proposed",
      digest: "sha256:88d1",
      effectiveness: {
        truePositives: 2,
        falsePositives: 0,
        controlsPassed: 2,
        controlsFailed: 0,
        falsePositiveRatePermille: 0,
        needsReview: false,
        recommendRetire: false,
      },
      createdAt: TS,
      updatedAt: TS,
    },
    {
      id: "rule-act",
      projectId: "p1",
      title: "imm-selection-identity",
      sourceComponent: "inbox",
      sourceRevision: "a41c9e2",
      pattern: "ownershipHandoff",
      state: "active",
      digest: "sha256:4b12",
      effectiveness: {
        truePositives: 3,
        falsePositives: 0,
        controlsPassed: 3,
        controlsFailed: 0,
        falsePositiveRatePermille: 0,
        needsReview: false,
        recommendRetire: false,
      },
      createdAt: TS,
      updatedAt: TS,
    },
    {
      id: "rule-rej",
      projectId: "p1",
      title: "imm-eager-reset",
      sourceComponent: "profile",
      sourceRevision: "90b4e12",
      pattern: "ownershipHandoff",
      state: "rejected",
      digest: "sha256:31aa",
      effectiveness: {
        truePositives: 0,
        falsePositives: 1,
        controlsPassed: 0,
        controlsFailed: 1,
        falsePositiveRatePermille: 1000,
        needsReview: true,
        recommendRetire: true,
      },
      createdAt: TS,
      updatedAt: TS,
    },
  ],
  runs: [],
};

describe("BugImmunityPanel decisions — UX-1006 & UX-1010", () => {
  it("isolates decision notes per rule across switches, submits only the intended rule note, and clears stale error/status (UX-1006)", async () => {
    const user = userEvent.setup();
    const req = vi.spyOn(client, "request").mockImplementation(async (method, path, body) => {
      if (method === "POST" && path.endsWith("/rules/rule-rej/decide")) {
        return { ...sampleImmunity.rules[2]!, state: "retired" };
      }
      if (method === "POST" && path.endsWith("/rules/rule-prop/decide")) {
        return { ...sampleImmunity.rules[0]!, state: "active" };
      }
      if (method === "POST" && path.endsWith("/rules/rule-act/decide")) {
        throw new Error(`Digest mismatch for ${(body as { digest: string }).digest}`);
      }
      throw new Error(`unexpected ${method} ${path}`);
    });

    render(<BugImmunityPanel projectId="p1" initialView={sampleImmunity} />);

    const inspectButtons = () => screen.getAllByRole("button", { name: "Inspect diff" });
    await user.click(inspectButtons()[0]!);
    await user.type(screen.getByLabelText(/Decision note/), "Note for proposed rule");

    await user.click(inspectButtons()[1]!);
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("");
    await user.type(screen.getByLabelText(/Decision note/), "Note for active rule");

    await user.click(inspectButtons()[0]!);
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("Note for proposed rule");

    await user.click(inspectButtons()[2]!);
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Retire" }));
    await waitFor(() =>
      expect(req).toHaveBeenCalledWith(
        "POST",
        "/api/crew/projects/p1/counterexamples/immunity/rules/rule-rej/decide",
        { action: "retire", digest: "sha256:31aa" },
      ),
    );
    expect(await screen.findByText(/Rule imm-eager-reset marked retired\./)).toBeVisible();

    await user.click(inspectButtons()[0]!);
    expect(screen.queryByText(/Rule imm-eager-reset marked retired\./)).toBeNull();
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("Note for proposed rule");

    // Verify selectTab clears stale statusMsg when evicting an out-of-filter selection.
    await user.click(inspectButtons()[2]!);
    await user.click(screen.getByRole("button", { name: "Retire" }));
    expect(await screen.findByText(/Rule imm-eager-reset marked retired\./)).toBeVisible();
    await user.click(screen.getByRole("tab", { name: /Active \(1\)/ }));
    expect(screen.queryByText(/Rule imm-eager-reset marked retired\./)).toBeNull();
    await user.click(screen.getByRole("tab", { name: /All \(3\)/ }));
    await user.click(inspectButtons()[0]!);
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("Note for proposed rule");

    await user.click(screen.getByRole("button", { name: "Accept rule" }));
    await waitFor(() =>
      expect(req).toHaveBeenCalledWith(
        "POST",
        "/api/crew/projects/p1/counterexamples/immunity/rules/rule-prop/decide",
        { action: "accept", digest: "sha256:88d1", reason: "Note for proposed rule" },
      ),
    );
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("");

    await user.click(inspectButtons()[1]!);
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("Note for active rule");
    await user.click(screen.getByRole("button", { name: "Reject" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Digest mismatch for sha256:4b12");
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("Note for active rule");

    await user.click(inspectButtons()[2]!);
    expect(screen.queryByRole("alert")).toBeNull();

    // Verify selectTab clears stale error when evicting an out-of-filter selection.
    await user.click(inspectButtons()[1]!);
    expect(screen.getByLabelText(/Decision note/)).toHaveValue("Note for active rule");
    await user.click(screen.getByRole("button", { name: "Reject" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Digest mismatch for sha256:4b12");
    await user.click(screen.getByRole("tab", { name: /Retired \(1\)/ }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("clears selection and removes action controls when the active filter excludes the selected rule, while keeping visible rules actionable (UX-1010)", async () => {
    const user = userEvent.setup();
    const req = vi.spyOn(client, "request").mockImplementation(async (method, path) => {
      if (method === "POST" && path.endsWith("/rules/rule-act/decide")) {
        return { ...sampleImmunity.rules[1]!, state: "retired" };
      }
      throw new Error(`unexpected ${method} ${path}`);
    });

    render(<BugImmunityPanel projectId="p1" initialView={sampleImmunity} />);

    await user.click(screen.getAllByRole("button", { name: "Inspect diff" })[0]!);
    expect(screen.getByRole("region", { name: "Transfer evidence for imm-stale-owner-reply" })).toBeVisible();

    await user.click(screen.getByRole("tab", { name: /Active \(1\)/ }));
    expect(screen.queryByRole("region", { name: /Transfer evidence/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Accept rule" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Reject" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Retire" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Evaluate target" })).toBeNull();
    expect(screen.queryByLabelText(/Decision note/)).toBeNull();

    await user.click(screen.getByRole("button", { name: "Inspect diff" }));
    expect(screen.getByRole("region", { name: "Transfer evidence for imm-selection-identity" })).toBeVisible();

    const activeTab = screen.getByRole("tab", { name: /Active \(1\)/ });
    activeTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: /Rejected \(1\)/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("region", { name: /Transfer evidence/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Accept rule" })).toBeNull();

    await user.click(screen.getByRole("button", { name: "Inspect diff" }));
    expect(screen.getByRole("region", { name: "Transfer evidence for imm-eager-reset" })).toBeVisible();

    const rejectedTab = screen.getByRole("tab", { name: /Rejected \(1\)/ });
    rejectedTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: /Retired \(0\)/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("region", { name: /Transfer evidence/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Accept rule" })).toBeNull();

    await user.click(screen.getByRole("tab", { name: /Active \(1\)/ }));
    await user.click(screen.getByRole("button", { name: "Inspect diff" }));
    await user.click(screen.getByRole("button", { name: "Retire" }));
    await waitFor(() =>
      expect(req).toHaveBeenCalledWith(
        "POST",
        "/api/crew/projects/p1/counterexamples/immunity/rules/rule-act/decide",
        { action: "retire", digest: "sha256:4b12" },
      ),
    );
    expect(await screen.findByText("Rule imm-selection-identity marked retired.")).toBeVisible();
    expect(screen.queryByRole("region", { name: /Transfer evidence/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Accept rule" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Reject" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Retire" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Evaluate target" })).toBeNull();
    expect(screen.queryByLabelText(/Decision note/)).toBeNull();
    expect(screen.getByRole("tab", { name: /Active \(0\)/ })).toHaveFocus();

    await user.click(screen.getByRole("tab", { name: /All \(3\)/ }));
    expect(screen.queryByRole("region", { name: /Transfer evidence/ })).toBeNull();
  });
});
