import { expect, it } from "vitest";
import { createBackgroundMock } from "../../../../../mock/background";
import type { FlowTaskRow } from "../../../../generated/FlowTaskRow";
import type { BackgroundRead } from "../../autopilot/approvals/backgroundModel";
import { buildActivityItems } from "../crewActivityModel";

it("keeps the watch name and live task state when Flow reports the same run", () => {
  const mock = createBackgroundMock();
  mock.reset("crew-background-watch-template");
  const read = (path: string) => mock.handle("GET", "/api/crew/background" + path, new URLSearchParams(), null)!.body;
  const { crews } = read("") as BackgroundRead;
  const watch = crews[0]!;
  const { runs } = read(`/${watch.id}/runs`) as { runs: BackgroundRead["runs"][string] };
  const run = runs[0]!;
  const bg = { crews, total: 1, runs: { [watch.id]: runs } };
  const flow = { id: run.id, label: "Template", tasks: 1, finished: 0, updated_at: run.updated_at };
  const task: FlowTaskRow = {
    id: run.task_id!, name: "Find why the latest CI run fails", kind: "implement", owner: "Team",
    state: "stopped", could_not_start: false, resumed: false, round: 1, cells: [],
    created_at: run.started_at, updated_at: run.updated_at,
  };
  const rows = (id: string) => buildActivityItems([{ ...flow, id }], bg, { flowTasksByCrew: { [id]: [task] } });
  expect(rows(run.id)).toMatchObject([{ title: "Main build", taskId: task.id, flowCrewId: run.id, statusLabel: "Stopped" }]);
  expect(rows("another-flow")[0]?.title).toBe(task.name);
});
