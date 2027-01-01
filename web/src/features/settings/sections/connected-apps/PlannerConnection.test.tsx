import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { installMockFetch } from "../../../../test-support";
import { useConnection } from "../../../../product/state/connection";
import { searchSettings } from "../../settingsSearch";
import { GeneralSection } from "../GeneralSection";

const path = "/api/connected/planner";
const title = "Connect Orbyn Planner";
const code = "orbyn_planner_EXAMPLE";
const date = "Code created 29 Dec 2026.";
const row = () => within(screen.getByText(title).closest(".setting-line") as HTMLElement);
const button = (name: string) => row().getByRole("button", { name });

function setup(connected = false) {
  const mock = installMockFetch();
  if (connected) mock.handle("POST", path);
  const base = vi.mocked(fetch).getMockImplementation()!;
  const calls: string[] = [];
  const reply = vi.fn<(method: string) => Promise<Response> | undefined>();
  vi.mocked(fetch).mockImplementation((input, init) => {
    if (input !== path) return base(input, init);
    const method = init?.method ?? "GET";
    calls.push(method);
    return reply(method) ?? base(input, init);
  });
  return { calls, reply };
}

function fail() {
  return Promise.resolve(Response.json({ code: "internal", message: "Service failed." }, { status: 500 }));
}

it("finds Connect Orbyn Planner by its General search keywords only on desktop", () => {
  for (const term of ["planner", "connect", "token", "code", "connected apps", "link"]) {
    expect(searchSettings(term, true)).toContainEqual(expect.objectContaining({ title, section: "general" }));
  }
  expect(searchSettings("planner", false)).toEqual([]);
});

it("omits the row and read in a browser but offers them with Person access", async () => {
  const { calls } = setup();
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  const view = render(<GeneralSection />);
  expect(screen.queryByText(title)).toBeNull();
  expect(calls).toEqual([]);
  vi.stubGlobal("__ORBYN_PREVIEWS__", true);
  view.rerender(<GeneralSection />);
  expect(await screen.findByText(title)).toBeVisible();
  await waitFor(() => expect(calls).toEqual(["GET"]));
  try {
    act(() => useConnection.setState({ remote: true }));
    expect(screen.queryByText(title)).toBeNull();
  } finally {
    view.unmount();
    useConnection.setState({ remote: false });
  }
});

it("shows the disconnected row and creates once on double click, then Done clears and reads the date", async () => {
  const { calls } = setup();
  const storage = vi.spyOn(Storage.prototype, "setItem");
  render(<GeneralSection />);
  expect(await screen.findByText("Planner on this computer can see which coding work ran, is open or merged. It can’t change anything.")).toBeVisible();
  expect(screen.getByRole("heading", { name: "Connected apps" })).toBeVisible();
  const create = button("Create code");
  fireEvent.click(create);
  expect(create).toHaveAttribute("aria-busy", "true");
  fireEvent.click(create);
  expect(await screen.findByText(code)).toBeVisible();
  expect(button("Copy")).toHaveFocus();
  expect(row().getByRole("status")).toHaveTextContent("Paste this code in Planner, Settings, Connected apps. It is shown only once.");
  expect(calls).toEqual(["GET", "POST"]);
  fireEvent.click(button("Done"));
  expect(screen.queryByText(code)).toBeNull();
  expect(await screen.findByText(date)).toBeVisible();
  expect(button("New code")).toHaveFocus();
  expect(JSON.stringify(storage.mock.calls)).not.toContain(code);
  expect(JSON.stringify([localStorage, sessionStorage, location.href])).not.toContain(code);
});

it("forgets the visible code across unmount and remount", async () => {
  setup();
  const view = render(<GeneralSection />);
  fireEvent.click(await screen.findByText("Create code"));
  expect(await screen.findByText(code)).toBeVisible();
  view.unmount();
  render(<GeneralSection />);
  expect(await screen.findByText(date)).toBeVisible();
  expect(screen.queryByText(code)).toBeNull();
});

it("drops a late create response after leaving General", async () => {
  const { reply } = setup();
  const view = render(<GeneralSection />);
  const create = await screen.findByText("Create code");
  let finish!: () => void;
  reply.mockImplementationOnce(() => new Promise((resolve) => {
    finish = () => resolve(Response.json({ token: code }));
  }));
  fireEvent.click(create);
  await waitFor(() => expect(finish).toBeDefined());
  view.unmount();
  render(<GeneralSection />);
  await screen.findByText("Create code");
  await act(async () => finish());
  expect(screen.queryByText(code)).toBeNull();
  expect(button("Create code")).toBeEnabled();
});

it("retries a failed initial read in the row", async () => {
  setup().reply.mockImplementationOnce(fail);
  render(<GeneralSection />);
  await screen.findByText("Service failed.");
  expect(row().getByRole("alert")).toHaveTextContent("Service failed.");
  fireEvent.click(button("Retry"));
  expect(await screen.findByText("Create code")).toBeVisible();
  expect(row().queryByRole("alert")).toBeNull();
});

it("never echoes a Planner code from a service error", async () => {
  setup().reply.mockResolvedValueOnce(Response.json({ code: "internal", message: `Failed: ${code}` }, { status: 500 }));
  render(<GeneralSection />);
  await screen.findByText("Retry");
  expect(await row().findByRole("alert")).toHaveTextContent("Something went wrong.");
  expect(document.body.textContent).not.toContain(code);
});

it("does not treat a double click on Remove as confirmation", async () => {
  const { calls } = setup(true);
  render(<GeneralSection />);
  await screen.findByText(date);
  fireEvent.click(button("Remove"), { detail: 1 });
  fireEvent.click(button("Remove"), { detail: 2 });
  await act(async () => {});
  expect(calls).toEqual(["GET"]);
  expect(button("Cancel")).toBeEnabled();
});

it.each(["Create code", "New code", "Remove"])("keeps the previous state on failed %s", async (action) => {
  const { reply } = setup(action !== "Create code");
  render(<GeneralSection />);
  await screen.findByText(action);
  reply.mockImplementationOnce(fail);
  fireEvent.click(button(action));
  if (action !== "Create code") fireEvent.click(button(action));
  expect(await row().findByRole("alert")).toHaveTextContent("Service failed.");
  expect(button(action)).toBeEnabled();
  if (action !== "Create code") expect(row().getByText(date)).toBeVisible();
  else expect(row().getByText(/Planner on this computer/)).toBeVisible();
});

it.each(["New code", "Remove"])("asks before %s and allows cancellation", async (action) => {
  const { calls } = setup(true);
  render(<GeneralSection />);
  await screen.findByText(date);
  fireEvent.click(button(action));
  if (action === "New code") expect(row().getByText("Planner will need the new code.")).toBeVisible();
  expect(button("Cancel")).toHaveFocus();
  fireEvent.click(button("Cancel"));
  expect(calls).toEqual(["GET"]);
  fireEvent.click(button(action));
  fireEvent.click(button(action));
  if (action === "New code") {
    expect(await screen.findByText(code)).toBeVisible();
    expect(button("Copy")).toHaveFocus();
  } else {
    await screen.findByText("Create code");
    expect(button("Create code")).toHaveFocus();
  }
  expect(calls).toEqual(["GET", action === "Remove" ? "DELETE" : "POST"]);
});

it("keeps the code selectable on clipboard failure and announces a successful retry", async () => {
  setup();
  const writeText = vi.fn().mockRejectedValueOnce(new Error(code)).mockResolvedValueOnce(undefined);
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  render(<GeneralSection />);
  fireEvent.click(await screen.findByText("Create code"));
  await screen.findByText(code);
  fireEvent.click(button("Copy"));
  expect(await row().findByRole("alert")).toHaveTextContent("Couldn't copy.");
  expect(row().getByRole("alert")).not.toHaveTextContent(code);
  expect(row().getByText(code, { selector: "code" })).toBeVisible();
  fireEvent.click(button("Copy"));
  expect(await row().findByText("Copied")).toBeVisible();
  expect(writeText).toHaveBeenCalledWith(code);
  expect(row().queryByRole("alert")).toBeNull();
});
