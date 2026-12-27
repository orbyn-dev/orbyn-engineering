import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { currentCaptureDestination } from "../../../product/engines/harnessDestination";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Panel } from "../Panel";
import { createDelivery, listDestinations, openDestination, type Destination } from "./index";

const engine = "orbyn-harness";
const vision = "camera:vision:v1";
const shot = { file: new File(["image"], "sample.png", { type: "image/png" }), source: { kind: "snap_shot", captured_at: "now", app_name: "App", window_title: "Window" } };
const send = (row: Destination) => createDelivery(row, "Describe", [shot], false, () => true).send();

function service(model: string | null = null, busy = false) {
  const profile = { profile_id: "camera", allowed_models: ["text", "vision:v1"], model_id: "text",
    protocol: "open_ai_chat_completions", normalized_route: "https://example.invalid/chat/completions",
    has_credential: true, revision: 1, probe_generation: "a", verification: "configured" };
  const state = { profile, effective: { ...profile, model_id: "vision:v1" } as typeof profile | null,
    globalVision: false, afterUpload: () => {} };
  const thread = { id: "t", project_id: "p", engine, model, active_run: busy ? { id: "current" } : null };
  const admissions: { key: string | null; body: unknown }[] = [];
  const writes: string[] = [];
  const reads: string[] = [];
  const created: string[] = [];
  useUi.setState({ lastModel: null });
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    const route = path.split("?")[0]!;
    if (init.method === "GET") reads.push(path);
    else if (!route.endsWith("/thread-modes")) writes.push(route);
    if (route.endsWith("/thread-modes")) return Response.json({ t: "solo" });
    if (route === "/api/threads" && init.method === "POST") {
      thread.model = JSON.parse(String(init.body)).model;
      created.push(thread.model!);
      return Response.json(thread);
    }
    if (route === "/api/threads") return Response.json([thread]);
    if (route === "/api/threads/t") return Response.json(thread);
    if (route === "/api/projects") return Response.json([{ id: "p", name: "Project", trusted: true }]);
    if (route === "/api/engines") return Response.json([{ id: engine, installed: true }]);
    if (route === "/api/harness/profiles") return Response.json({ profiles: [profile] });
    if (route === "/api/harness/effective-model") return Response.json({ effective: state.effective });
    if (route.endsWith("/models")) return Response.json({ models: [
      { id: "camera:text", is_default: !state.globalVision, input_modalities: ["text"] },
      { id: vision, is_default: state.globalVision, input_modalities: ["text", "image"] },
    ] });
    if (route.endsWith("/attachments")) {
      state.afterUpload();
      return Response.json({ id: "shot" });
    }
    if (route.endsWith("/source") || init.method === "DELETE") return new Response(null, { status: 204 });
    if (init.method === "POST" && (route.endsWith("/runs") || route.endsWith("/queue"))) {
      admissions.push({ key: new Headers(init.headers).get("Idempotency-Key"), body: JSON.parse(String(init.body)) });
    }
    if (route.endsWith("/approvals") || route.endsWith("/queue")) return Response.json([]);
    if (route.endsWith("/runs")) return Response.json({ id: "receipt" });
    throw new Error(path);
  });
  return { state, writes, reads, created, admissions };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useWorkspace.setState(useWorkspace.getInitialState());
  useUi.setState(useUi.getInitialState());
});

it("sends with the inherited project vision model even when the catalog defaults to text", async () => {
  const { reads, writes } = service();
  const rows = await listDestinations();
  expect(rows.map((row) => row.reason)).toEqual([undefined, undefined]);
  expect(reads.filter((url) => url.includes("effective-model"))).toEqual(["/api/harness/effective-model?project_id=p"]);
  await expect(send(rows[1]!)).resolves.toMatchObject({ runId: "receipt" });
  expect(writes.filter((path) => path.endsWith("/runs"))).toHaveLength(1);
});

it("pins the selected project vision model on a new Solo chat", async () => {
  const { created } = service();
  const [row] = await listDestinations();
  await expect(send(row!)).resolves.toMatchObject({ runId: "receipt" });
  expect(created).toEqual([vision]);
});

it("blocks Enter and Send for inherited text despite the global vision default", async () => {
  const { state, writes } = service();
  state.globalVision = true;
  state.effective!.model_id = "text";
  const destinations = await listDestinations();
  const act = vi.fn();
  render(<Panel view={{ phase: "edit", picks: [{ label: "shot" }], selected: 1, destinations }} act={act} />);
  const input = screen.getByLabelText("Question");
  fireEvent.change(input, { target: { value: "What?" } });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(screen.getByRole("alert")).toHaveTextContent("can’t take images");
  expect(screen.getByText("Send")).toBeDisabled();
  expect(act).not.toHaveBeenCalled();
  expect(writes).toEqual([]);
});

it("never substitutes a catalog entry for a missing or stale project selection", async () => {
  const { state } = service();
  state.globalVision = true;
  state.effective!.revision++;
  expect((await listDestinations())[1]!.reason).toBeTruthy();
  state.effective = null;
  expect((await listDestinations())[1]!.reason).toBeTruthy();
});

it.each(["removed", "replaced", "revoked"])("rejects a %s explicit selection before upload", async (change) => {
  const { state, reads, writes } = service(vision);
  state.effective = null;
  const [, row] = await listDestinations();
  expect(row!.reason).toBeUndefined();
  if (change === "removed") state.profile.allowed_models = ["text"];
  if (change === "replaced") state.profile.probe_generation = "b";
  if (change === "revoked") state.profile.has_credential = false;
  await expect(send(row!)).rejects.toMatchObject({ code: "destination_changed" });
  expect(reads.some((url) => url.includes("effective-model"))).toBe(false);
  expect(writes).toEqual([]);
});

it("checks the binding again after upload and before admission", async () => {
  const { state, writes } = service();
  state.afterUpload = () => { state.profile.revision++; state.effective!.revision++; };
  const [, row] = await listDestinations();
  await expect(send(row!)).rejects.toMatchObject({ code: "destination_changed" });
  expect(writes).toContain("/api/threads/t/attachments");
  expect(writes.some((path) => path.endsWith("/runs"))).toBe(false);
});


it("keeps only the reviewed identity in a transferred draft and blocks drift even when the raw model stays null", async () => {
  const { state } = service();
  const [, row] = await listDestinations();
  const recipient = await openDestination(row!, () => true);
  expect(recipient.model).toBeNull();
  expect(recipient.harness).toEqual({ profile_id: "camera", model_id: "vision:v1", revision: 1, probe_generation: "a" });
  await expect(currentCaptureDestination([recipient])).resolves.toBe(true);
  state.effective!.model_id = "text";
  await expect(currentCaptureDestination([recipient])).resolves.toBe(false);
  state.effective!.model_id = "vision:v1";
  state.profile.probe_generation = "replacement";
  await expect(currentCaptureDestination([recipient])).resolves.toBe(false);
  const [, next] = await listDestinations();
  const updated = await openDestination(next!, () => true);
  await expect(currentCaptureDestination([updated, recipient])).resolves.toBe(false);
});

it.each([false, true])("pins only the reviewed Harness identity in an idempotent admission, busy=%s", async (busy) => {
  const { admissions, writes } = service(null, busy);
  const [, row] = await listDestinations();
  await send(row!);
  expect(writes).toContain(busy ? "/api/threads/t/queue" : "/api/threads/t/runs");
  expect(admissions).toEqual([{ key: expect.any(String), body: {
    prompt: "Describe", attachment_ids: ["shot"],
    expected_harness: { profile_id: "camera", model_id: "vision:v1", revision: 1, probe_generation: "a" },
  } }]);
});
