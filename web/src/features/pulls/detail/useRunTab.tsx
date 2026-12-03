import { useEffect, useState } from "react";
import { useAsync } from "../../../lib/useAsync";
import { runLinkClient, useCrewFlag } from "../../crew";
import { RunMark } from "../list/RunMark";
import type { Tab } from "./PullDetailParts";

/**
 * The pull request's Crew run, as the service's own run link read names it (`docs/crew-run-page.md`): the Run tab and the
 * header's marker are that one answer, so a page that draws no tab draws no marker. Only the ledger of the device that ran
 * the crew names a run, so another device's ledger names none and draws neither (`runpage-other-device`). A tab named by
 * the way in (the list's marker) waits for the answer: only an answer that names no run moves back to the Summary.
 */
export function useRunTab({ projectId, number, page, initialTab }: { projectId: string; number: number; page: boolean; initialTab?: Tab }) {
  const crewPreview = useCrewFlag();
  const [tab, setTab] = useState<Tab>(initialTab ?? "summary");
  const read = useAsync(`pull-run:${projectId}:${number}:${page}:${crewPreview}`, (signal) => (page ? runLinkClient().forPull(projectId, number, signal) : Promise.resolve(null)));
  const task = read.data?.task ?? null;
  useEffect(() => {
    if (tab === "run" && task === null && read.status !== "loading") setTab("summary");
  }, [tab, task, read.status]);
  const mark = task !== null ? <RunMark pull={number} onOpen={() => setTab("run")} /> : null;
  return { tab, setTab, runTask: task, mark };
}
