import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { createIssuesMock } from "../../../mock/issues";
import { setIssuesApi } from "./api";
import { live, open } from "./IssueEdit.test-support";

const writesOf = (mock: { writes: string[] }) => mock.writes.filter((write) => write.startsWith("update:") || write.startsWith("state:"));

it("one click is one write: a second click while it is in flight sends nothing", async () => {
  const mock = createIssuesMock({ delayMs: 30 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  await user.type(screen.getByRole("textbox", { name: "Description" }), " more");
  await user.dblClick(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
  expect(writesOf(mock)).toEqual(["update:412:body"]);
});

it("while one write is in flight no other control on the page can start one", async () => {
  const mock = createIssuesMock();
  const setState = mock.setState;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  mock.setState = async (...args) => {
    const response = await setState(...args);
    await pending;
    return response;
  };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await live("Edit title");
  await user.click(await screen.findByRole("button", { name: "State: Open" }));
  await user.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: "Closed" }));
  try {
    expect(writesOf(mock)).toEqual(["state:412:Closed:completed"]);
    for (const name of ["Edit title", "Edit description", "Change labels", "Change assignees"]) {
      expect(screen.getByRole("button", { name })).toBeDisabled();
    }
  } finally {
    release();
  }
  await live("Edit description");
  expect(writesOf(mock)).toHaveLength(1);
});
