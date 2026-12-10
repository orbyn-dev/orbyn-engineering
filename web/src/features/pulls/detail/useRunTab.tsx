import { useEffect, useState } from "react";
import { useAsync } from "../../../lib/useAsync";
import { runLinkClient, useCrewFlag } from "../../crew";
import { RunMark } from "../list/RunMark";
import type { Tab } from "./PullDetailParts";
import { usePullRepo } from "./pullRepo";

/**
 * The pull request's Crew run, as the service's own run link read names it (`docs/crew-run-page.md`): the Run tab and the
 * header's marker are that one answer, so a page that draws no tab draws no marker. Only the ledger of the device that ran
 * the crew names a run, so another device's ledger names none and draws neither (`runpage-other-device`). A tab named by
 * the way in (the list's marker) waits for the answer and stays drawn while it comes. Once the read has answered, a link that
 * names no run and a read that failed alike leave the tab out and the page on the Summary, as for a tab nobody asked for.
 */
export function useRunTab({ projectId, number, page, initialTab }: { projectId: string; number: number; page: boolean; initialTab?: Tab }) {
  const crewPreview = useCrewFlag();
  const repoId = usePullRepo();
  const askedForRun = initialTab === "run";
  const [tab, setTab] = useState<Tab>(initialTab ?? "summary");
  const read = useAsync(`pull-run:${projectId}:${repoId ?? ""}:${number}:${page}:${crewPreview}`, (signal) =>
    page && !repoId ? runLinkClient().forPull(projectId, number, signal) : Promise.resolve(null),
  );
  const task = read.data?.task ?? null;
  // Only an answer that names no run, or a failed read, moves the page back to the Summary: while the read is on its way the
  // requested tab stays.
  useEffect(() => {
    if (tab === "run" && read.status !== "loading" && task === null) setTab("summary");
  }, [tab, task, read.status]);
  const mark = task !== null ? <RunMark pull={number} onOpen={() => setTab("run")} /> : null;
  const runPending = askedForRun && read.status === "loading";
  const runResolved = page && !repoId && crewPreview && read.status === "ready";
  return { tab, setTab, runTask: task, mark, runPending, runResolved };
}
