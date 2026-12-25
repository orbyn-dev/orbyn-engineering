import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { DRow } from "./DetailRows";
import { SessionPickTable } from "./SessionPickTable";

it("keeps a loading row empty until its wait is over and then shows a still bar", () => {
  const view = render(<DRow icon={null} label="Local servers" loading waited={false} />);
  expect(view.container.querySelector(".sk")).toBeNull();
  view.rerender(<DRow icon={null} label="Local servers" loading waited skeleton={96} />);
  const bar = view.container.querySelector<HTMLElement>(".sk");
  expect(bar).not.toBeNull();
  expect(bar?.style.width).toBe("96px");
  expect(view.container.querySelector(".drow")).toHaveAttribute("aria-busy", "true");
});

it("wraps a quiet sentence with its full text as a title only when asked", () => {
  const view = render(<DRow icon={null} label="Engine" value="Kiro" sub="A long sentence" subWrap />);
  expect(view.container.querySelector("small")).toHaveClass("wrap");
  expect(view.container.querySelector("small")).toHaveAttribute("title", "A long sentence");
  view.rerender(<DRow icon={null} label="Engine" value="Kiro" sub="Model name" />);
  expect(view.container.querySelector("small")).not.toHaveClass("wrap");
});

it("SessionPickTable always applies .pick-title and adds .pick-bold only when boldTitle is set", () => {
  const session = {
    engine: "claude",
    session_id: "s1",
    project_id: "p1",
    title: "Investigate flaky build",
    cwd: "/tmp/app",
    updated_at: "2026-12-01T10:00:00Z",
    importable: true,
    thread_id: null,
  };
  const view = render(
    <SessionPickTable
      label="Sessions"
      columns="24px 1fr 1fr auto"
      sessions={[session]}
      picked={new Set()}
      onToggle={() => undefined}
      canPick={() => true}
    />,
  );
  const plainCell = screen.getByText("Investigate flaky build");
  expect(plainCell).toHaveClass("pick-title");
  expect(plainCell).not.toHaveClass("pick-bold");

  view.rerender(
    <SessionPickTable
      label="Sessions"
      columns="24px 1fr 1fr auto"
      sessions={[session]}
      picked={new Set()}
      onToggle={() => undefined}
      canPick={() => true}
      boldTitle
    />,
  );
  const boldCell = screen.getByText("Investigate flaky build");
  expect(boldCell).toHaveClass("pick-title");
  expect(boldCell).toHaveClass("pick-bold");
});
