import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { EarlierMessages } from "./EarlierMessages";
import { earlierApi, setEarlierApi, type EarlierApi, type EarlierPage } from "./earlierContract";

const page = (over: Partial<EarlierPage> = {}): EarlierPage => ({
  source: "Claude Code", total: 312, imported_at: "2026-11-21T10:00:00Z", next_before: "c1",
  messages: [{ role: "user", text: "The logout page loops." }, { role: "assistant", text: "Clear the cookie first." }], ...over,
});
const install = (read: EarlierApi["read"]) => setEarlierApi({ read });

afterEach(() => setEarlierApi(null));

it("sends nothing and draws nothing for a thread the record says was not imported", async () => {
  const read = vi.fn().mockResolvedValue(page());
  install(read);
  const { container } = render(<EarlierMessages threadId="t" imported={false} />);
  await waitFor(() => expect(container).toBeEmptyDOMElement());
  expect(read).not.toHaveBeenCalled();
});

it("draws the earlier messages above a line saying where they came from, with no buttons on them", async () => {
  install(vi.fn().mockResolvedValue(page()));
  render(<EarlierMessages threadId="t" imported />);
  expect(await screen.findByText("The logout page loops.")).toBeInTheDocument();
  expect(screen.getByText("Clear the cookie first.")).toBeInTheDocument();
  expect(screen.getByText(/Claude Code · 312 earlier messages/)).toBeInTheDocument();
  expect(screen.getByText(/Imported 21 Nov · continues in Orbyn/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Show earlier" })).toBeInTheDocument();
});

it("shows file content as text, never as markup", async () => {
  install(vi.fn().mockResolvedValue(page({ messages: [{ role: "assistant", text: "<img src=x onerror=alert(1)><b>bold</b>" }] })));
  const { container } = render(<EarlierMessages threadId="t" imported />);
  await screen.findByText(/onerror/);
  expect(container.querySelector("img, b")).toBeNull();
});

it("loads more from the cursor and hides the button once the history ends", async () => {
  const read = vi.fn()
    .mockResolvedValueOnce(page())
    .mockResolvedValueOnce(page({ next_before: null, messages: [{ role: "user", text: "Older question." }] }));
  install(read);
  render(<EarlierMessages threadId="t" imported />);
  await userEvent.click(await screen.findByRole("button", { name: "Show earlier" }));
  expect(await screen.findByText("Older question.")).toBeInTheDocument();
  expect(read).toHaveBeenLastCalledWith("t", { before: "c1" }, expect.anything());
  expect(screen.queryByRole("button", { name: "Show earlier" })).toBeNull();
  // Older messages come before the ones already shown.
  const text = screen.getAllByTestId("earlier-message").map((node) => node.textContent);
  expect(text[0]).toBe("Older question.");
});

it("says once that the history can't be read and lets the person try again", async () => {
  const read = vi.fn()
    .mockRejectedValueOnce(new ApiFailure("history_unreadable", "gone", 422))
    .mockResolvedValueOnce(page());
  install(read);
  render(<EarlierMessages threadId="t" imported />);
  expect(await screen.findByText(/The earlier messages couldn’t be read/)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("The logout page loops.")).toBeInTheDocument();
  expect(screen.queryByText(/couldn’t be read/)).toBeNull();
});

it("shows the same one-line unreadable state for a cursor whose history changed", async () => {
  const read = vi.fn()
    .mockRejectedValueOnce(new ApiFailure("bad_cursor", "stale", 422))
    .mockResolvedValueOnce(page());
  install(read);
  render(<EarlierMessages threadId="t" imported />);
  expect(await screen.findByText(/The earlier messages couldn’t be read/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("The logout page loops.")).toBeInTheDocument();
  expect(screen.queryByText(/couldn’t be read/)).toBeNull();
});

it("draws nothing for a thread with no earlier history, and for a failure that is not about the history", async () => {
  const read = vi.fn().mockResolvedValue(null);
  install(read);
  const { container, rerender } = render(<EarlierMessages threadId="t" imported />);
  await waitFor(() => expect(read).toHaveBeenCalled());
  expect(container).toBeEmptyDOMElement();
  install(vi.fn().mockRejectedValue(new ApiFailure("network_error", "x", 0)));
  rerender(<EarlierMessages threadId="u" imported />);
  await waitFor(() => expect(container).toBeEmptyDOMElement());
});

it("puts the real client back when the installed one is cleared", async () => {
  install(vi.fn());
  setEarlierApi(null);
  expect(earlierApi()).not.toBeNull();
  const fetching = vi.fn(async (_url: string, _init?: RequestInit) => new Response(JSON.stringify(page()), { status: 200, headers: { "content-type": "application/json" } }));
  vi.stubGlobal("fetch", fetching);
  await expect(earlierApi().read("t", {}, new AbortController().signal)).resolves.toMatchObject({ source: "Claude Code" });
  expect(String(fetching.mock.calls[0]![0])).toBe("/api/threads/t/earlier");
});

it("UX-520: keeps focus on Show earlier for intermediate pages, moves to the Earlier messages landmark on the final page, and recovers after retry", async () => {
  const user = userEvent.setup();
  const read = vi.fn()
    .mockResolvedValueOnce(page({ next_before: "c2" }))
    .mockResolvedValueOnce(page({ next_before: "c1", messages: [{ role: "user", text: "Middle question." }] }))
    .mockRejectedValueOnce(new ApiFailure("bad_cursor", "stale", 409))
    .mockResolvedValueOnce(page({ next_before: "c1" }))
    .mockResolvedValueOnce(page({ next_before: null, messages: [{ role: "user", text: "Oldest question." }] }));
  install(read);

  render(
    <>
      <EarlierMessages threadId="t" imported />
      <button type="button">Edit from here</button>
    </>,
  );

  // Intermediate page keeps focus on Show earlier and announces progress.
  const showBtn = await screen.findByRole("button", { name: "Show earlier" });
  showBtn.focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByText("Middle question.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Show earlier" })).toHaveFocus();
  expect(screen.getByRole("status")).toHaveTextContent("Loaded 1 earlier message.");

  // Cursor conflict moves focus to Try again; retry restores focus to Show earlier.
  await user.keyboard("{Enter}");
  const retryBtn = await screen.findByRole("button", { name: "Try again" });
  expect(retryBtn).toHaveFocus();
  await user.keyboard("{Enter}");
  const restoredShowBtn = await screen.findByRole("button", { name: "Show earlier" });
  expect(restoredShowBtn).toHaveFocus();

  // Final page removes Show earlier and focuses the Earlier messages landmark instead of document.body.
  await user.keyboard("{Enter}");
  expect(await screen.findByText("Oldest question.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Show earlier" })).toBeNull();
  expect(screen.getByRole("region", { name: "Earlier messages" })).toHaveFocus();
  expect(screen.getByRole("status")).toHaveTextContent("Loaded all 312 earlier messages.");
});

it("UX-520: does not steal focus when the user deliberately moves elsewhere while loading the final page", async () => {
  const user = userEvent.setup();
  let resolveFinal!: (value: EarlierPage) => void;
  const read = vi.fn()
    .mockResolvedValueOnce(page({ next_before: "c1" }))
    .mockImplementationOnce(() => new Promise<EarlierPage>((resolve) => { resolveFinal = resolve; }));
  install(read);

  render(
    <>
      <EarlierMessages threadId="t" imported />
      <button type="button">Outside control</button>
    </>,
  );

  const showBtn = await screen.findByRole("button", { name: "Show earlier" });
  showBtn.focus();
  await user.keyboard("{Enter}");
  const outside = screen.getByRole("button", { name: "Outside control" });
  await user.click(outside);
  expect(outside).toHaveFocus();

  await act(async () => {
    resolveFinal(page({ next_before: null, messages: [{ role: "user", text: "Oldest question." }] }));
  });
  expect(await screen.findByText("Oldest question.")).toBeInTheDocument();
  expect(outside).toHaveFocus();
});

it("UX-704: uses singular wording for 1 earlier message in the separator and completion announcement", async () => {
  const user = userEvent.setup();
  const singlePage = page({
    source: "Codex",
    total: 1,
    next_before: null,
    messages: [{ role: "user", text: "Only earlier question." }],
  });
  const read = vi.fn()
    .mockRejectedValueOnce(new ApiFailure("history_unreadable", "gone", 422))
    .mockResolvedValueOnce(singlePage);
  install(read);

  render(<EarlierMessages threadId="t" imported />);
  await user.click(await screen.findByRole("button", { name: "Try again" }));

  expect(await screen.findByText("Only earlier question.")).toBeInTheDocument();
  expect(screen.getAllByRole("separator")[0]).toHaveTextContent(/^Codex · 1 earlier message$/);
  expect(screen.queryByText(/1 earlier messages/)).toBeNull();
  expect(screen.getByRole("status")).toHaveTextContent(/^Loaded all 1 earlier message\.$/);
  expect(screen.queryByRole("button", { name: "Show earlier" })).toBeNull();
});

it("UX-704: preserves source, locale number formatting, and paging for multiple earlier messages", async () => {
  const user = userEvent.setup();
  const total = 1234;
  const formattedTotal = total.toLocaleString();
  const read = vi.fn()
    .mockResolvedValueOnce(page({ source: "Claude Code", total, next_before: "c2" }))
    .mockResolvedValueOnce(page({
      source: "Claude Code",
      total,
      next_before: "c1",
      messages: [
        { role: "user", text: "Second older." },
        { role: "assistant", text: "Second reply." },
      ],
    }))
    .mockResolvedValueOnce(page({
      source: "Claude Code",
      total,
      next_before: null,
      messages: [{ role: "user", text: "Oldest message." }],
    }));
  install(read);

  render(<EarlierMessages threadId="t" imported />);
  expect(await screen.findByText("The logout page loops.")).toBeInTheDocument();
  expect(screen.getAllByRole("separator")[0]).toHaveTextContent(`Claude Code · ${formattedTotal} earlier messages`);

  await user.click(screen.getByRole("button", { name: "Show earlier" }));
  expect(await screen.findByText("Second older.")).toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent(/^Loaded 2 earlier messages\.$/);
  expect(screen.getAllByRole("separator")[0]).toHaveTextContent(`Claude Code · ${formattedTotal} earlier messages`);

  await user.click(screen.getByRole("button", { name: "Show earlier" }));
  expect(await screen.findByText("Oldest message.")).toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent(`Loaded all ${formattedTotal} earlier messages.`);
  expect(screen.getAllByRole("separator")[0]).toHaveTextContent(`Claude Code · ${formattedTotal} earlier messages`);
  expect(screen.queryByRole("button", { name: "Show earlier" })).toBeNull();
});

it("UX-698: shows inline Try again without claiming moved file when 200 earlier payload is malformed, and preserves page 1 on page 2 failure", async () => {
  const user = userEvent.setup();
  let resolveFirst!: (value: EarlierPage) => void;
  const read = vi.fn()
    .mockImplementationOnce(() => new Promise<EarlierPage>((resolve) => { resolveFirst = resolve; }))
    .mockResolvedValueOnce(page({ next_before: "c1" }))
    .mockRejectedValueOnce(new ApiFailure("invalid_response", "bad", 200))
    .mockResolvedValueOnce(page({ next_before: null, messages: [{ role: "user", text: "Older question." }] }));
  install(read);

  render(<EarlierMessages threadId="t-imported" imported />);
  expect(read).toHaveBeenCalledWith("t-imported", {}, expect.anything());
  await act(async () => {
    resolveFirst({ id: "t-imported", title: "Redirect loop on logout", imported_at: "2026-11-22T10:00:00Z" } as unknown as EarlierPage);
  });

  const banner = await screen.findByRole("status");
  expect(banner).toHaveTextContent("The earlier messages couldn’t be read.");
  expect(banner).not.toHaveTextContent("The session file has moved or changed.");

  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("The logout page loops.")).toBeInTheDocument();

  await user.click(screen.getByRole("button", { name: "Show earlier" }));
  expect(await screen.findByText("The earlier messages couldn’t be read.")).toBeInTheDocument();
  expect(screen.getByText("The logout page loops.")).toBeInTheDocument();

  await user.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("Older question.")).toBeInTheDocument();
  expect(read).toHaveBeenLastCalledWith("t-imported", { before: "c1" }, expect.anything());
});

it("UX-698: renders a valid empty EarlierPage cleanly", async () => {
  let resolveEmpty!: (value: EarlierPage) => void;
  const read = vi.fn(() => new Promise<EarlierPage>((resolve) => { resolveEmpty = resolve; }));
  install(read);
  render(<EarlierMessages threadId="t-empty-earlier" imported />);
  await act(async () => {
    resolveEmpty(page({ total: 0, next_before: null, messages: [] }));
  });
  expect(screen.getByRole("region", { name: "Earlier messages" })).toBeInTheDocument();
  expect(screen.getByText(/Claude Code · 0 earlier messages/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Show earlier" })).toBeNull();
});
