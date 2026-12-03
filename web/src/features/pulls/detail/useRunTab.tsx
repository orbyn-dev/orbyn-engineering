import { useEffect, useState } from "react";
import type { ApiFailure } from "../../../api/client";
import { useAsync } from "../../../lib/useAsync";
import { runLinkClient, useCrewFlag } from "../../crew";
import { RunMark } from "../list/RunMark";
import type { Tab } from "./PullDetailParts";

/**
 * The pull request's Crew run, as the service's own run link read names it (`docs/crew-run-page.md`): the Run tab and the
 * header's marker are that one answer, so a page that draws no tab draws no marker. Only the ledger of the device that ran
 * the crew names a run, so another device's ledger names none and draws neither (`runpage-other-device`). A tab named by
 * the way in (the list's marker) waits for the answer and stays drawn while it comes: only a successful answer that names
 * no run moves back to the Summary. A failed read names nothing either, so it keeps the requested tab and reports the
 * failure with Retry instead of opening the Summary as though the run were absent.
 */
export function useRunTab({ projectId, number, page, initialTab }: { projectId: string; number: number; page: boolean; initialTab?: Tab }) {
  const crewPreview = useCrewFlag();
  const askedForRun = initialTab === "run";
  const [tab, setTab] = useState<Tab>(initialTab ?? "summary");
  const read = useAsync(`pull-run:${projectId}:${number}:${page}:${crewPreview}`, (signal) => (page ? runLinkClient().forPull(projectId, number, signal) : Promise.resolve(null)));
  const task = read.data?.task ?? null;
  // The failure outlives the retry it starts: while that read runs there is still no answer, so the tab keeps its error
  // and Retry rather than dropping back to a page the way in did not ask for.
  const [failure, setFailure] = useState<ApiFailure | null>(null);
  useEffect(() => {
    if (read.status === "error") setFailure(read.error);
    if (read.status === "ready") setFailure(null);
  }, [read.status, read.error]);
  // Only a successful answer that names no run moves the page back to the Summary.
  useEffect(() => {
    if (tab === "run" && read.status === "ready" && task === null) setTab("summary");
  }, [tab, task, read.status]);
  const mark = task !== null ? <RunMark pull={number} onOpen={() => setTab("run")} /> : null;
  const runPending = askedForRun && read.status === "loading";
  const runFailure = askedForRun ? failure : null;
  return { tab, setTab, runTask: task, mark, runPending, runFailure, retryRun: read.reload };
}
