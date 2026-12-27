import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { expect, it, vi } from "vitest";
import { Segmented } from "./Segmented";

const options = [{ value: "a", label: "A" }, { value: "b", label: "B" }];

it("keeps one Tab stop on the chosen option, or the first when none matches", () => {
  const { rerender } = render(<Segmented label="Pick" value="b" options={options} onChange={() => undefined} />);
  expect(screen.getByRole("radio", { name: "B" })).toHaveAttribute("tabindex", "0");
  expect(screen.getByRole("radio", { name: "A" })).toHaveAttribute("tabindex", "-1");
  rerender(<Segmented label="Pick" value="missing" options={options} onChange={() => undefined} />);
  expect(screen.getByRole("radio", { name: "A" })).toHaveAttribute("tabindex", "0");
  expect(screen.getByRole("radio", { name: "B" })).toHaveAttribute("tabindex", "-1");
});

it("skips a disabled option with the arrow keys and does not choose it by click", async () => {
  const chosen: string[] = [];
  const three = [{ value: "a", label: "A" }, { value: "b", label: "B", disabled: true }, { value: "c", label: "C" }];
  render(<Segmented label="Pick" value="a" options={three} onChange={(value) => chosen.push(value)} />);
  expect(screen.getByRole("radio", { name: "B" })).toBeDisabled();
  screen.getByRole("radio", { name: "A" }).focus();
  await userEvent.keyboard("{ArrowRight}");
  expect(chosen).toEqual(["c"]);
});

it("restores focus to the active radio after temporary disable during async save, without stealing external focus", async () => {
  let finishSave: (() => void) | null = null;
  function Harness() {
    const [value, setValue] = useState("a");
    const [saving, setSaving] = useState(false);
    return (
      <>
        <button type="button">Outside</button>
        <Segmented
          label="Mode"
          value={value}
          options={options.map((option) => ({ ...option, disabled: saving }))}
          onChange={(next) => {
            setSaving(true);
            finishSave = () => {
              setValue(next);
              setSaving(false);
            };
          }}
        />
      </>
    );
  }

  const user = userEvent.setup();
  render(<Harness />);
  await user.click(screen.getByRole("radio", { name: "B" }));
  expect(screen.getByRole("radio", { name: "B" })).toBeDisabled();
  // Simulate browser dropping focus from disabled radio to document.body.
  const tmp = document.createElement("button");
  document.body.append(tmp);
  tmp.focus();
  tmp.remove();
  expect(document.activeElement).toBe(document.body);

  act(() => {
    finishSave!();
  });
  expect(await screen.findByRole("radio", { name: "B" })).toBeEnabled();
  expect(document.activeElement).toBe(screen.getByRole("radio", { name: "B" }));

  // External focus taken while disabled must not be stolen when re-enabled.
  await user.click(screen.getByRole("radio", { name: "A" }));
  const outside = screen.getByRole("button", { name: "Outside" });
  outside.focus();
  expect(document.activeElement).toBe(outside);
  act(() => {
    finishSave!();
  });
  expect(await screen.findByRole("radio", { name: "A" })).toBeEnabled();
  expect(document.activeElement).toBe(outside);
});

it("expires pending restore when clicking an already-selected option without disabling, so later disable/re-enable does not steal focus", () => {
  vi.useFakeTimers();
  try {
    const { rerender } = render(<Segmented label="Mode" value="a" options={options} onChange={() => undefined} />);
    fireEvent.click(screen.getByRole("radio", { name: "A" }));
    act(() => { vi.runAllTimers(); });
    const tmp = document.createElement("button"); document.body.append(tmp); tmp.focus(); tmp.remove();
    expect(document.activeElement).toBe(document.body);
    rerender(<Segmented label="Mode" value="a" options={options.map((o) => ({ ...o, disabled: true }))} onChange={() => undefined} />);
    rerender(<Segmented label="Mode" value="a" options={options} onChange={() => undefined} />);
    expect(document.activeElement).toBe(document.body);
  } finally {
    vi.useRealTimers();
  }
});
