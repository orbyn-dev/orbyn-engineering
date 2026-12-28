import { useRef } from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { openWorkerTranscript, useWorkerParent, useWorkerReturn } from "./workerReturn";

function Parent() {
  const box = useRef<HTMLDivElement>(null);
  const anchor = useWorkerReturn("parent", box);
  return <div ref={box} className="transcript" data-restored={anchor?.anchor?.key}>
    <div data-entry="first"><button data-worker-call="other" data-worker-child="child">Reviewer A</button></div>
    <div data-entry="second"><button data-worker-call="call" data-worker-child="child">Reviewer B</button></div>
  </div>;
}

function Worker() {
  const open = useWorkerParent("child", "parent");
  return <button onClick={open}>Open parent</button>;
}

afterEach(() => history.replaceState(null, "", "#/"));

it.each(["Escape", "Back", "Open parent"])("returns to the selected reviewer with %s", async (action) => {
  history.replaceState(null, "", "#/threads/parent");
  const view = render(<Parent />);
  openWorkerTranscript("parent", "call", "child", screen.getByText("Reviewer B"));
  expect(location.hash).toBe("#/threads/child");
  view.rerender(<Worker />);
  if (action === "Escape") fireEvent.keyDown(document, { key: "Escape" });
  else if (action === "Back") history.back();
  else fireEvent.click(screen.getByText(action));
  await waitFor(() => expect(location.hash).toBe("#/threads/parent"));
  view.rerender(<Parent />);
  expect(view.container.firstChild).toHaveAttribute("data-restored", "second");
  await waitFor(() => expect(screen.getByText("Reviewer B")).toHaveFocus());
});
