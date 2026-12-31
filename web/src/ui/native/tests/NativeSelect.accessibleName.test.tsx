import { fireEvent, render, screen } from "@testing-library/react";
import { useId, useState } from "react";
import { describe, expect, it } from "vitest";
import { Field } from "../../controls";
import { NativeSelect, type NativeSelectOption } from "../index";

const SAMPLE_OPTIONS: readonly NativeSelectOption[] = [
  { value: "alpha", label: "Alpha" },
  { value: "beta", label: "Beta" },
  { value: "gamma", label: "Gamma" },
];

const MERGE_OPTIONS: readonly NativeSelectOption[] = [
  { value: "squash", label: "Squash and merge" },
  { value: "merge", label: "Create a merge commit" },
  { value: "rebase", label: "Rebase and merge" },
];

const FIELD_CASES: ReadonlyArray<{
  label: string;
  options: readonly NativeSelectOption[];
  initial: string;
  next: string;
}> = [
  {
    label: "Check kind",
    options: [
      { value: "run", label: "Run command" },
      { value: "page", label: "Page check" },
    ],
    initial: "run",
    next: "page",
  },
  {
    label: "Minimum impact",
    options: [
      { value: "moderate", label: "Moderate" },
      { value: "serious", label: "Serious" },
    ],
    initial: "moderate",
    next: "serious",
  },
  {
    label: "Metric",
    options: [
      { value: "lcp", label: "LCP" },
      { value: "cls", label: "CLS" },
    ],
    initial: "lcp",
    next: "cls",
  },
  {
    label: "Merge method",
    options: MERGE_OPTIONS,
    initial: "squash",
    next: "rebase",
  },
  {
    label: "Review",
    options: [
      { value: "comment", label: "Comment" },
      { value: "approve", label: "Approve" },
    ],
    initial: "comment",
    next: "approve",
  },
  {
    label: "Host",
    options: [
      { value: "github", label: "GitHub" },
      { value: "gitlab", label: "GitLab" },
    ],
    initial: "github",
    next: "gitlab",
  },
  {
    label: "Base branch",
    options: [
      { value: "", label: "Repository default" },
      { value: "main", label: "main" },
    ],
    initial: "",
    next: "main",
  },
  {
    label: "Plan step",
    options: [
      { value: "", label: "Choose a step", disabled: true },
      { value: "s1", label: "1. Inspect selectors" },
      { value: "s2", label: "2. Add tests" },
    ],
    initial: "s1",
    next: "s2",
  },
  {
    label: "Delivery",
    options: [
      { value: "patch", label: "Keep changes local" },
      { value: "pr", label: "Open a pull request" },
    ],
    initial: "patch",
    next: "pr",
  },
];

describe("NativeSelect accessible name resolution", () => {
  it.each(FIELD_CASES)(
    "inherits Field label '$label' on the portaled listbox for pointer and keyboard interaction",
    ({ label, options, initial, next }) => {
      function FieldDialogHarness() {
        const [val, setVal] = useState(initial);
        return (
          <dialog open>
            <Field label={label}>
              {(props) => (
                <NativeSelect {...props} value={val} options={options} onChange={setVal} />
              )}
            </Field>
          </dialog>
        );
      }

      render(<FieldDialogHarness />);
      const trigger = screen.getByRole("button", { name: label });
      const initialLabel = options.find((opt) => opt.value === initial)!.label;
      const nextLabel = options.find((opt) => opt.value === next)!.label;

      // Pointer open, pointer option selection, and focus return
      fireEvent.click(trigger);
      expect(screen.getByRole("listbox", { name: label })).toBeInTheDocument();
      fireEvent.click(screen.getByRole("option", { name: nextLabel }));
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      expect(trigger).toHaveTextContent(nextLabel);
      expect(document.activeElement).toBe(trigger);

      // Keyboard ArrowDown open, Enter selection, and focus return
      fireEvent.keyDown(trigger, { key: "ArrowDown" });
      const keyboardListbox = screen.getByRole("listbox", { name: label });
      expect(keyboardListbox).toBeInTheDocument();
      fireEvent.keyDown(keyboardListbox, { key: "Enter" });
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      expect(trigger).toHaveTextContent(initialLabel);
      expect(document.activeElement).toBe(trigger);

      // Escape dismiss and focus return
      fireEvent.click(trigger);
      const escapeListbox = screen.getByRole("listbox", { name: label });
      fireEvent.keyDown(escapeListbox, { key: "Escape" });
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      expect(document.activeElement).toBe(trigger);
    },
  );

  it("inherits external <label htmlFor> names inside dialogs with both dynamic and static ids", () => {
    function ExternalLabelHarness() {
      const dynamicId = useId();
      const [first, setFirst] = useState("p1");
      const [second, setSecond] = useState("p2");
      const projects: NativeSelectOption[] = [
        { value: "p1", label: "Core app" },
        { value: "p2", label: "Docs site" },
      ];
      return (
        <>
          <dialog open>
            <label htmlFor={dynamicId}>Project</label>
            <NativeSelect id={dynamicId} value={first} options={projects} onChange={setFirst} />
          </dialog>
          <div>
            <label htmlFor="static-project-select">Workspace project</label>
            <NativeSelect
              id="static-project-select"
              value={second}
              options={projects}
              onChange={setSecond}
            />
          </div>
        </>
      );
    }

    render(<ExternalLabelHarness />);

    const dialogTrigger = screen.getByRole("button", { name: "Project" });
    fireEvent.click(dialogTrigger);
    expect(screen.getByRole("listbox", { name: "Project" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("option", { name: "Docs site" }));
    expect(dialogTrigger).toHaveTextContent("Docs site");
    expect(document.activeElement).toBe(dialogTrigger);

    const staticTrigger = screen.getByRole("button", { name: "Workspace project" });
    staticTrigger.focus();
    fireEvent.keyDown(staticTrigger, { key: "ArrowUp" });
    const staticListbox = screen.getByRole("listbox", { name: "Workspace project" });
    expect(staticListbox).toBeInTheDocument();
    fireEvent.keyDown(staticListbox, { key: "Home" });
    fireEvent.keyDown(staticListbox, { key: "Enter" });
    expect(staticTrigger).toHaveTextContent("Core app");
    expect(document.activeElement).toBe(staticTrigger);
  });

  it("inherits wrapping <label> text without leaking the trigger value", () => {
    function WrappingLabelHarness() {
      const [val, setVal] = useState("alpha");
      return (
        <label>
          <span>Target channel</span> <span aria-hidden="true">*</span>
          <NativeSelect value={val} options={SAMPLE_OPTIONS} onChange={setVal} />
        </label>
      );
    }

    render(<WrappingLabelHarness />);
    const trigger = screen.getByRole("button", { name: "Target channel" });

    fireEvent.click(trigger);
    const listbox = screen.getByRole("listbox", { name: "Target channel" });
    expect(listbox).toHaveAttribute("aria-label", "Target channel");
    expect(listbox).not.toHaveAttribute("aria-labelledby");

    fireEvent.click(screen.getByRole("option", { name: "Gamma" }));
    expect(trigger).toHaveTextContent("Gamma");
    expect(document.activeElement).toBe(trigger);
  });

  it("forwards aria-labelledby to the portaled listbox and preserves precedence over ariaLabel and <label>", () => {
    function LabelledByHarness() {
      const [val, setVal] = useState("alpha");
      return (
        <dialog open>
          <span id="ext-heading">Deployment</span>
          <span id="ext-scope">region</span>
          <label htmlFor="labelledby-select">Ignored field label</label>
          <NativeSelect
            id="labelledby-select"
            aria-labelledby="ext-heading ext-scope"
            ariaLabel="Ignored ariaLabel"
            value={val}
            options={SAMPLE_OPTIONS}
            onChange={setVal}
          />
        </dialog>
      );
    }

    render(<LabelledByHarness />);
    const trigger = screen.getByRole("button", { name: "Deployment region" });

    fireEvent.click(trigger);
    const listbox = screen.getByRole("listbox", { name: "Deployment region" });
    expect(listbox).toHaveAttribute("aria-labelledby", "ext-heading ext-scope");
    expect(listbox).not.toHaveAttribute("aria-label");

    fireEvent.keyDown(listbox, { key: "ArrowDown" });
    fireEvent.keyDown(listbox, { key: "Enter" });
    expect(trigger).toHaveTextContent("Beta");
    expect(document.activeElement).toBe(trigger);
  });

  it("preserves explicit ariaLabel and aria-label precedence over wrapping <label> and <Field>", () => {
    function ExplicitPropsHarness() {
      const [first, setFirst] = useState("alpha");
      const [second, setSecond] = useState("beta");
      return (
        <>
          <label>
            Max FPS
            <NativeSelect
              ariaLabel="Recording maximum FPS"
              value={first}
              options={SAMPLE_OPTIONS}
              onChange={setFirst}
            />
          </label>
          <Field label="Outer field">
            {(props) => (
              <NativeSelect
                {...props}
                aria-label="Repository"
                value={second}
                options={SAMPLE_OPTIONS}
                onChange={setSecond}
              />
            )}
          </Field>
        </>
      );
    }

    render(<ExplicitPropsHarness />);

    const firstTrigger = screen.getByRole("button", { name: "Recording maximum FPS" });
    fireEvent.click(firstTrigger);
    expect(screen.getByRole("listbox", { name: "Recording maximum FPS" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("option", { name: "Beta" }));
    expect(firstTrigger).toHaveTextContent("Beta");
    expect(document.activeElement).toBe(firstTrigger);

    const secondTrigger = screen.getByRole("button", { name: "Repository" });
    fireEvent.click(secondTrigger);
    expect(screen.getByRole("listbox", { name: "Repository" })).toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("listbox", { name: "Repository" }), { key: "Escape" });
    expect(document.activeElement).toBe(secondTrigger);
  });

  it("falls back to placeholder when no label source is present", () => {
    render(
      <NativeSelect
        value=""
        placeholder="Choose an option"
        options={SAMPLE_OPTIONS}
        onChange={() => undefined}
      />,
    );

    const trigger = screen.getByRole("button", { name: "Choose an option" });
    fireEvent.click(trigger);
    expect(screen.getByRole("listbox", { name: "Choose an option" })).toBeInTheDocument();
  });
});
