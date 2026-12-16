import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, pullsApi } from "../api";
import { useUi } from "../../../product/state/ui";
import { Stack } from "./PullStack";

type StackRead = Awaited<ReturnType<typeof pullsApi.stack>>;
type StackResults = Awaited<ReturnType<typeof pullsApi.stackAction>>;

const stackOf = (numbers: number[], position: number) =>
  ({ layers: numbers.map((number) => ({ number, title: `Pull ${number}` })), position }) as unknown as StackRead;
const results = (...rows: { number: number; ok: boolean; message: string | null }[]) => rows as unknown as StackResults;
const toasts = () => useUi.getState().toasts.map((toast) => toast.text);

beforeEach(() => {
  useUi.setState({ toasts: [] });
});
afterEach(() => vi.restoreAllMocks());

describe("Stack", () => {
  it("draws nothing for a pull request that is not stacked", async () => {
    const read = vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([5], 0));
    const { container } = render(<Stack projectId="p1" number={5} />);
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });

  it("draws nothing while the stack is still loading", () => {
    vi.spyOn(pullsApi, "stack").mockReturnValue(new Promise(() => undefined));
    const { container } = render(<Stack projectId="p1" number={5} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("says where the pull request sits and marks it among the layers", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5, 6], 1));
    render(<Stack projectId="p1" number={5} />);
    const nav = await screen.findByRole("navigation", { name: "Stack" });
    expect(nav).toHaveTextContent("2 of 3");
    expect(screen.getByRole("button", { name: "#5" })).toHaveAttribute("aria-current", "true");
    expect(screen.getByRole("button", { name: "#4" })).not.toHaveAttribute("aria-current");
  });

  it("opens the layer that is clicked", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5], 1));
    const onOpen = vi.fn<(number: number) => void>();
    render(<Stack projectId="p1" number={5} onOpen={onOpen} />);
    await userEvent.click(await screen.findByRole("button", { name: "#4" }));
    expect(onOpen).toHaveBeenCalledWith(4);
  });

  it("does nothing when a layer is clicked and no one listens", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5], 1));
    render(<Stack projectId="p1" number={5} />);
    await userEvent.click(await screen.findByRole("button", { name: "#4" }));
    expect(screen.getByRole("navigation", { name: "Stack" })).toBeInTheDocument();
  });

  it("merges the stack with the chosen method, says so and reads the stack again", async () => {
    const read = vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5], 0));
    const act = vi.spyOn(pullsApi, "stackAction").mockResolvedValue(results({ number: 4, ok: true, message: null }));
    render(<Stack projectId="p1" number={4} />);
    await userEvent.click(await screen.findByRole("button", { name: "Merge stack" }));
    expect(act).toHaveBeenCalledWith("p1", 4, "merge", "squash");
    await waitFor(() => expect(toasts()).toEqual(["Stack updated"]));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));

    await userEvent.click(screen.getByRole("button", { name: "Stack merge method" }));
    await userEvent.click(screen.getByRole("option", { name: "Rebase" }));
    await userEvent.click(screen.getByRole("button", { name: "Merge stack" }));
    expect(act).toHaveBeenLastCalledWith("p1", 4, "merge", "rebase");
  });

  it("rebases the stack without a merge method", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5], 0));
    const act = vi.spyOn(pullsApi, "stackAction").mockResolvedValue(results({ number: 4, ok: true, message: null }));
    render(<Stack projectId="p1" number={4} />);
    await userEvent.click(await screen.findByRole("button", { name: "Rebase stack" }));
    expect(act).toHaveBeenCalledWith("p1", 4, "rebase", undefined);
  });

  it("names the layer the action stopped at and its reason", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5], 0));
    vi.spyOn(pullsApi, "stackAction").mockResolvedValue(
      results({ number: 4, ok: true, message: null }, { number: 5, ok: false, message: "Conflicts with main." }),
    );
    render(<Stack projectId="p1" number={4} />);
    await userEvent.click(await screen.findByRole("button", { name: "Merge stack" }));
    await waitFor(() => expect(toasts()).toEqual(["Stopped at #5. Conflicts with main."]));
  });

  it("still names the stop when the layer gave no reason", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5], 0));
    vi.spyOn(pullsApi, "stackAction").mockResolvedValue(results({ number: 5, ok: false, message: null }));
    render(<Stack projectId="p1" number={4} />);
    await userEvent.click(await screen.findByRole("button", { name: "Rebase stack" }));
    await waitFor(() => expect(toasts()).toEqual(["Stopped at #5. "]));
  });

  it("says the action could not be done when the request fails", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue(stackOf([4, 5], 0));
    vi.spyOn(pullsApi, "stackAction").mockRejectedValue(new ApiFailure("conflict", "The stack moved.", 409));
    render(<Stack projectId="p1" number={4} />);
    await userEvent.click(await screen.findByRole("button", { name: "Merge stack" }));
    await waitFor(() => expect(toasts()).toEqual(["Couldn't do that. The stack moved."]));
  });
});
