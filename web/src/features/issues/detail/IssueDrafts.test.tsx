import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { QueueScope } from "../../../lib/useQueueReturn";
import { setIssuesApi } from "../api";
import { resetIssueLinks } from "../model/links";
import { IssueDetail } from "./IssueDetail";

beforeEach(resetIssueLinks);
afterEach(() => { setIssuesApi(null); vi.restoreAllMocks(); });

const view = (host = "first.example", id = "412", cacheScope?: string) => (
  <QueueScope>
    <IssueDetail key={host + id} cacheScope={cacheScope} host={host} tracker="github" scope="orbyn-dev/orbyn-engineering" issueKey={id} />
  </QueueScope>
);

it.each(["Description", "Title"])("keeps a %s draft with its issue and host until cancelled", async (name) => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  const { rerender } = render(view());
  const edit = () => screen.findByRole("button", { name: "Edit " + name.toLowerCase() });
  const box = () => screen.findByRole("textbox", { name });
  await user.click(await edit());
  fireEvent.change(await box(), { target: { value: "Unsent draft" } });
  rerender(view("first.example", "409"));
  await user.click(await edit());
  expect(await box()).not.toHaveValue("Unsent draft");
  rerender(view("second.example"));
  await user.click(await edit());
  expect(await box()).not.toHaveValue("Unsent draft");
  rerender(view());
  expect(await box()).toHaveValue("Unsent draft");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  rerender(<QueueScope>{null}</QueueScope>);
  rerender(view());
  await user.click(await edit());
  expect(await box()).not.toHaveValue("Unsent draft");
  expect(mock.writes).toEqual([]);
});

it("retains the draft and prevents overwriting a description changed while away", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  const cached = () => view("first.example", "412", "wide-list");
  const { rerender } = render(cached());
  await user.click(await screen.findByRole("button", { name: "Edit description" }));
  fireEvent.change(screen.getByLabelText("Description"), { target: { value: "Local draft" } });
  rerender(<QueueScope>{null}</QueueScope>);
  await mock.update({ tracker: "github", scope: "orbyn-dev/orbyn-engineering", key: "412" }, { body: "New remote version" });
  const get = mock.get;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  vi.spyOn(mock, "get").mockImplementationOnce(async (...args) => {
    await pending;
    return get(...args);
  });
  rerender(cached());
  await screen.findByRole("button", { name: "Edit title" });
  expect(screen.getByLabelText("Description")).toHaveValue("Local draft");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  fireEvent.submit(screen.getByLabelText("Description").closest("form")!);
  expect(mock.writes).toEqual(["update:412:body"]);
  await act(async () => { release(); });
  await screen.findByRole("alert");
  expect(screen.getByRole("alert")).toHaveTextContent(/changed/);
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  fireEvent.submit(screen.getByLabelText("Description").closest("form")!);
  expect(mock.writes).toEqual(["update:412:body"]);
});

it.each([false, true])("settles a pending title write once after remount (failure %s)", async (fail) => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const update = mock.update;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const save = vi.spyOn(mock, "update").mockImplementationOnce(async (...args) => {
    await gate;
    if (fail) throw new Error("Offline");
    return update(...args);
  });
  const user = userEvent.setup();
  const { rerender } = render(view());
  await user.click(await screen.findByRole("button", { name: "Edit title" }));
  fireEvent.change(screen.getByLabelText("Title"), { target: { value: "New title" } });
  await user.click(screen.getByRole("button", { name: "Save" }));
  rerender(<QueueScope>{null}</QueueScope>);
  rerender(view());
  expect(await screen.findByLabelText("Title")).toBeDisabled();
  await act(async () => { release(); });
  if (fail) {
    expect(await screen.findByRole("alert")).toHaveTextContent("Nothing changed.");
    expect(await screen.findByLabelText("Title")).toHaveValue("New title");
    await waitFor(() => expect(screen.getByRole("button", { name: "Save" })).toBeEnabled());
    let finish!: () => void;
    const retry = new Promise<void>((resolve) => { finish = resolve; });
    save.mockImplementationOnce(async (...args) => {
      await retry;
      return update(...args);
    });
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByLabelText("Title")).toBeDisabled();
    fireEvent.submit(screen.getByLabelText("Title").closest("form")!);
    expect(save).toHaveBeenCalledTimes(2);
    await act(async () => { finish(); });
  }
  await waitFor(() => expect(screen.getByRole("heading", { name: "New title" })).toBeVisible());
  expect(screen.queryByLabelText("Title")).toBeNull();
  expect(save).toHaveBeenCalledTimes(fail ? 2 : 1);
});

it("focuses Picker filter on open and restores trigger focus on close without stealing external focus", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<div><button type="button">Outside</button>{view()}</div>);
  await user.click(await screen.findByRole("button", { name: "Edit title" }));
  expect(screen.getByLabelText("Title")).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: "Edit title" })).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Edit description" }));
  expect(screen.getByLabelText("Description")).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.getByRole("button", { name: "Edit description" })).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Change labels" }));
  expect(await screen.findByRole("searchbox", { name: "Filter labels" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: "Change labels" })).toHaveFocus();

  let release!: () => void;
  const update = mock.update.bind(mock);
  vi.spyOn(mock, "update").mockImplementationOnce(async (...args) => { await new Promise<void>((r) => { release = r; }); return update(...args); });
  await user.click(screen.getByRole("button", { name: "Edit title" }));
  fireEvent.change(screen.getByLabelText("Title"), { target: { value: "Updated title" } });
  await user.click(screen.getByRole("button", { name: "Save" }));
  const outside = screen.getByRole("button", { name: "Outside" });
  outside.focus();
  await act(async () => { release(); });
  await waitFor(() => expect(screen.getByRole("heading", { name: "Updated title" })).toBeVisible());
  expect(outside).toHaveFocus();
});
