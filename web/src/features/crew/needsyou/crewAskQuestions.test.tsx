import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { NeedsYouInbox } from "./NeedsYouInbox";

let mock: MockApi;
const QID = "sha256:1111111111111111111111111111111111111111111111111111111111111111";

beforeAll(async () => {
  installMockFetch();
  await import("../../../app/App");
}, 60_000);

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
  window.localStorage.clear();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

const answerPosts = () =>
  vi
    .mocked(fetch)
    .mock.calls.filter(([url, init]) => String(url) === "/api/crew/needs-you/answer" && init?.method === "POST");

function panelWidth(width: number) {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private readonly send: ResizeObserverCallback) {}
      observe(target: Element) {
        this.send([{ target, contentRect: { width } } as unknown as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
      unobserve() {}
      disconnect() {}
    },
  );
}

async function openCrewAsk() {
  mock.reset("crew-inbox-crew-ask");
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  const row = await waitFor(() => {
    const found = within(list).getAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "questions");
    expect(found).toBeDefined();
    return found!;
  });
  return { user, list, row };
}

describe("crew_ask worker question inbox row", () => {
  it("renders friendly worker role, question text, inline reply input, and Submit button disabled when blank", async () => {
    const { user, row } = await openCrewAsk();
    expect(row).toHaveTextContent("Builder");
    expect(row).not.toHaveTextContent("worker-3cda9f10");
    expect(row).toHaveTextContent("Tighten the redirect allow-list");
    expect(row).toHaveTextContent("Which redirect allow-list should the callback accept?");

    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });
    expect(input).toHaveValue("");
    expect(submit).toBeDisabled();

    await user.type(input, "   ");
    expect(submit).toBeDisabled();

    await user.type(input, "Same-origin paths only.");
    expect(submit).toBeEnabled();
  });

  it("submits the reply to POST /api/crew/needs-you/answer and clears the row on success", async () => {
    const { user, row } = await openCrewAsk();
    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });

    await user.type(input, "  Only same-origin paths.  ");
    await user.click(submit);

    await waitFor(() => expect(screen.getByText("No pending requests")).toBeVisible());
    const posts = answerPosts();
    expect(posts).toHaveLength(1);
    expect(JSON.parse(String(posts[0]![1]?.body))).toEqual({
      question_id: QID,
      answer: "Only same-origin paths.",
    });
  });

  it("shows an error alert and preserves the typed reply when submission fails", async () => {
    const { user, row } = await openCrewAsk();
    mock.fail("/api/crew/needs-you/answer", 1, 400, "invalid_input", "Your reply contains something that looks like a secret.", "POST");

    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });

    await user.type(input, "Use safe fallback");
    await user.click(submit);

    const alert = await within(row).findByRole("alert");
    expect(alert).toHaveTextContent("Your reply contains something that looks like a secret.");
    expect(input).toHaveValue("Use safe fallback");
    expect(submit).toBeEnabled();

    // Retry succeeds and clears the row.
    await user.click(submit);
    await waitFor(() => expect(screen.getByText("No pending requests")).toBeVisible());
  });

  it("works in narrow panel card mode (NeedsCard)", async () => {
    panelWidth(320);
    const { user, row } = await openCrewAsk();
    expect(row.classList.contains("ny-card")).toBe(true);
    expect(row).toHaveTextContent("Builder");
    expect(row).not.toHaveTextContent("worker-3cda9f10");
    expect(row).toHaveTextContent("Which redirect allow-list should the callback accept?");

    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });
    await user.type(input, "Allow /callback only");
    await user.click(submit);

    await waitFor(() => expect(screen.getByText("No pending requests")).toBeVisible());
    expect(answerPosts()).toHaveLength(1);
  });

  it("disables inline reply input and Submit when viewing remotely", async () => {
    useConnection.setState({ remote: true });
    const { row } = await openCrewAsk();
    const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
    const submit = within(row).getByRole("button", { name: "Submit" });
    expect(input).toBeDisabled();
    expect(submit).toBeDisabled();
  });
});

it("keeps a reply while disconnected and sends nothing until reconnect", async () => {
  const { user, row } = await openCrewAsk();
  const input = within(row).getByRole("textbox", { name: /Answer Chief of Staff about Builder/i });
  const submit = within(row).getByRole("button", { name: "Submit" });
  await user.type(input, "Keep this draft.");
  try {
    act(() => useConnection.setState({ offline: true }));
    expect(submit).toBeDisabled();
    expect(input).toHaveValue("Keep this draft.");
    expect(answerPosts()).toHaveLength(0);
  } finally {
    act(() => useConnection.setState({ offline: false }));
  }
  expect(submit).toBeEnabled();
});
