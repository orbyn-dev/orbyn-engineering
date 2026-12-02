// The Route card in the zoomed task (Crew Designs frame `acp-status-crew-start-refused`): drawn only for a task that could not start, and
// "Choose another engine" opens the same writer picker as the board's Reassign engine, then the existing confirm and reassign write.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { engines as fixtureEngines } from "../../../../../mock/fixtures";
import type { CrewRouteView } from "../../../../generated/CrewRouteView";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { useWrites } from "../../writes/store";
import { FlowZoom } from "./FlowZoom";

const TASK = "task-redirect";
const REVIEWER_ONLY = "Codex is reviewer only: Not yet confined for writing work.";

const engineRow = (id: string, installed = true) => ({ ...fixtureEngines[0]!, id, name: id, installed });
const refused: CrewRouteView = {
  task: TASK,
  state: "needs_person",
  rows: [],
  refusal: { message: REVIEWER_ONLY, requested: { engine: "codex" }, rejected: [{ engine: "codex", why: "missing_capability", text: REVIEWER_ONLY }] },
};
const nothingTook: CrewRouteView = { task: TASK, state: "needs_person", rows: [] };

let mock: MockApi;
beforeEach(() => {
  useWorkspace.setState({ engines: { data: [engineRow("claude"), engineRow("codex"), engineRow("opencode")], error: null, loading: false } });
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
});

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200 });
const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");

/** The mock's own task, read as one that could not start; the route read and the reassign write are answered here, every other call by the mock. */
function serve(couldNotStart: boolean, route: CrewRouteView) {
  mock.reset("crew");
  const sample = structuredClone(mock.handle("GET", `/api/crew/flow/tasks/${TASK}`).body) as FlowTaskDetail;
  sample.row.could_not_start = couldNotStart;
  sample.row.engine = "codex";
  sample.row.state = couldNotStart ? "needs_person" : "verifying";
  const base = vi.mocked(fetch).getMockImplementation() as (input: string, init?: RequestInit) => Promise<Response>;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const method = init?.method ?? "GET";
      if (method === "GET" && input === `/api/crew/flow/tasks/${TASK}`) return json(sample);
      if (method === "GET" && input === `/api/crew/route/${TASK}`) return json(route);
      if (method === "POST" && input === `/api/crew/tasks/${TASK}/reassign`) return json({ task: TASK, lead_told: true });
      return base(input, init);
    }),
  );
}

describe("the Route card in the task detail (frame acp-status-crew-start-refused)", () => {
  it("draws the refusal and Choose another engine for a task that could not start (frame acp-status-crew-start-refused)", async () => {
    serve(true, refused);
    render(<FlowZoom id={TASK} onBack={() => undefined} />);
    await screen.findByRole("button", { name: "Choose another engine" });
    const route = document.querySelector<HTMLElement>('[data-frame="acp-status-crew-start-refused"]')!;
    expect(route).toHaveTextContent("Why no engine was picked");
    expect(within(route).getByRole("alert")).toHaveTextContent(REVIEWER_ONLY);
    expect(within(route).getByRole("button", { name: "Choose another engine" })).toBeVisible();
  });

  it("opens the Reassign picker, then the confirm, and sends the picked engine (frame acp-status-crew-start-refused)", async () => {
    serve(true, refused);
    const user = userEvent.setup();
    render(<FlowZoom id={TASK} onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Choose another engine" }));
    const picker = await screen.findByRole("dialog", { name: "Reassign engine" });
    expect(within(picker).getAllByRole("radio").map((radio) => (radio as HTMLInputElement).value)).toEqual(["claude", "codex", "opencode"]);
    await user.click(within(picker).getByRole("radio", { name: /^opencode/ }));
    await user.click(within(picker).getByRole("button", { name: "Reassign" }));
    // Nothing is sent before the confirm.
    expect(await screen.findByRole("dialog")).toHaveTextContent("Start this task on another engine?");
    expect(posts()).toHaveLength(0);
    await user.click(await screen.findByRole("button", { name: "Reassign" }));
    await waitFor(() => expect(posts()).toHaveLength(1));
    const [url, init] = posts()[0]!;
    expect(String(url)).toBe(`/api/crew/tasks/${TASK}/reassign`);
    expect(JSON.parse(String(init?.body))).toEqual({ engine: "opencode" });
  });

  it("does not draw the button when no other installed engine is listed (frame acp-status-crew-start-refused)", async () => {
    useWorkspace.setState({ engines: { data: [engineRow("codex")], error: null, loading: false } });
    serve(true, refused);
    render(<FlowZoom id={TASK} onBack={() => undefined} />);
    expect(await screen.findByRole("alert")).toHaveTextContent(REVIEWER_ONLY);
    expect(screen.queryByRole("button", { name: "Choose another engine" })).toBeNull();
  });

  it("draws no Route card for a task that did not fail to start (frame acp-status-crew-start-refused)", async () => {
    serve(false, refused);
    render(<FlowZoom id={TASK} onBack={() => undefined} />);
    await screen.findByRole("list", { name: "Stages" });
    expect(document.querySelector('[data-frame="acp-status-crew-start-refused"]')).toBeNull();
    expect(screen.queryByRole("button", { name: "Choose another engine" })).toBeNull();
    expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).startsWith("/api/crew/route/"))).toBe(false);
  });

  it("draws no Route card when no rule or refusal took part in the routing (frame acp-status-crew-start-refused)", async () => {
    serve(true, nothingTook);
    render(<FlowZoom id={TASK} onBack={() => undefined} />);
    await screen.findByRole("list", { name: "Stages" });
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url) === `/api/crew/route/${TASK}`)).toBe(true));
    await waitFor(() => expect(screen.queryByText("Reading the route")).toBeNull());
    expect(document.querySelector('[data-frame="acp-status-crew-start-refused"]')).toBeNull();
    expect(screen.queryByRole("button", { name: "Choose another engine" })).toBeNull();
  });
});
