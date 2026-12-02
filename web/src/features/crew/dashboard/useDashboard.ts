import { useEffect, useRef, useState } from "react";
import { toFailure, useAsync } from "../../../lib/useAsync";
import type { ApiFailure } from "../../../api/client";
import type { AutopilotAreaEvent } from "../../../generated/AutopilotAreaEvent";
import type { AutopilotAreas } from "../../../generated/AutopilotAreas";
import type { AutopilotThresholds } from "../../../generated/AutopilotThresholds";
import type { CrewDashboardProjects } from "../../../generated/CrewDashboardProjects";
import type { DashboardClient, Period } from "./contract";
import { fromHistory, fromTrust, whole, type DashModel } from "./model";

/** At most this many repositories are read for All projects. */
export const MAX_REPOS = 24;
/** At most this many areas have their trail read for the changes of mode. */
export const MAX_TRAILS = 6;

/**
 * One repository's figures: the history read when the service has it, else the trust record, which holds less. A service without the
 * route answers `404` (so does Crew Preview off, which the page is behind anyway): the page then draws the trust record.
 */
export async function readModel(client: DashboardClient, project: string, days: Period, signal: AbortSignal): Promise<DashModel> {
  if (client.history) {
    try {
      return fromHistory(await client.history({ project, days }, signal), days);
    } catch (error) {
      if (signal.aborted || toFailure(error).status !== 404) throw error;
    }
  }
  return fromTrust(await client.trust(project, signal));
}

/** One repository. A newer request replaces an older one (the key names the repository and the period), so a slow answer never lands on the wrong page. */
export const useModel = (client: DashboardClient, project: string, days: Period) =>
  useAsync(`crew-dashboard:${project}:${days}`, (signal) => readModel(client, project, days, signal));

/** The menu's counts for one period: merges by project id, and whether the service cut the project list. */
export interface MenuCounts {
  byProject: ReadonlyMap<string, number>;
  truncated: boolean;
}

/** What the menu can draw from an answer: an id whose count is not a whole number is left without one, and a count is never made up. */
export function menuCounts(answer: CrewDashboardProjects): MenuCounts {
  const byProject = new Map<string, number>();
  for (const row of Array.isArray(answer.projects) ? answer.projects : []) {
    if (typeof row?.project !== "string") continue;
    const merges = whole(row.merges);
    if (merges !== null) byProject.set(row.project, merges);
  }
  return { byProject, truncated: answer.truncated === true };
}

/**
 * The project menu's counts, read on demand: the first open starts the read for the period the page is on, and a later open of the same
 * period reuses the answer for the life of the page. A failure (a `404` from an older service, or Crew Preview off, as well as any other)
 * is kept as no counts too: the menu draws no count and no error, and does not ask again for that period.
 */
export function useMenuCounts(client: DashboardClient, days: Period | null, open: boolean): MenuCounts | null {
  const [shown, setShown] = useState<{ days: Period; counts: MenuCounts } | null>(null);
  const kept = useRef(new Map<Period, MenuCounts | null>());
  const waiting = useRef(new Map<Period, Promise<MenuCounts | null>>());
  useEffect(() => {
    if (!open || days === null) return;
    const period = days;
    if (kept.current.has(period)) {
      const counts = kept.current.get(period) ?? null;
      setShown(counts ? { days: period, counts } : null);
      return;
    }
    // A period just picked hides the one left behind while its own read runs.
    setShown(null);
    let read = waiting.current.get(period);
    if (!read) {
      read = (async () => {
        try {
          return menuCounts(await client.projectCounts(period, new AbortController().signal));
        } catch {
          return null;
        }
      })();
      waiting.current.set(period, read);
      void read.then((counts) => {
        waiting.current.delete(period);
        kept.current.set(period, counts);
      });
    }
    let live = true;
    void read.then((counts) => {
      if (live && counts) setShown({ days: period, counts });
    });
    return () => {
      live = false;
    };
  }, [open, days, client]);
  return days !== null && shown !== null && shown.days === days ? shown.counts : null;
}

export type RepoRead = { project: string; model: DashModel } | { project: string; failure: ApiFailure };

/** Every listed repository, each read on its own: one that can't be read says so in its row and leaves the others. */
export const useEveryRepo = (client: DashboardClient, projects: readonly string[], days: Period) =>
  useAsync(`crew-dashboard-all:${projects.join(",")}:${days}`, async (signal): Promise<RepoRead[]> => {
    const rows = await Promise.all(
      projects.slice(0, MAX_REPOS).map((project) =>
        readModel(client, project, days, signal).then(
          (model): RepoRead => ({ project, model }),
          (error: unknown): RepoRead => {
            // A read that was cut short is not a failure to show: let the owner of the request see it.
            if (signal.aborted) throw error;
            return { project, failure: toFailure(error) };
          },
        ),
      ),
    );
    if (signal.aborted) throw new DOMException("Aborted", "AbortError");
    return rows;
  });

export interface AreaTrail {
  areas: AutopilotAreas;
  limits: AutopilotThresholds;
  events: Array<{ area: string; event: AutopilotAreaEvent }>;
}

/**
 * Autopilot by area for one repository: the areas, the thresholds, and the trail of the first few areas for the changes of mode. A trail that can't
 * be read leaves its area out of the list; the table does not depend on it.
 */
export const useAreaTrail = (client: DashboardClient, project: string) =>
  useAsync(`crew-dashboard-areas:${project}`, async (signal): Promise<AreaTrail> => {
    const [areas, limits] = await Promise.all([client.areas(project, signal), client.thresholds(signal)]);
    const wanted = (Array.isArray(areas.rows) ? areas.rows : []).slice(0, MAX_TRAILS);
    const trails = await Promise.all(
      wanted.map((row) =>
        client.areaHistory(project, row.area_key, signal).then(
          (reply) => (Array.isArray(reply.events) ? reply.events : []).map((event) => ({ area: row.area, event })),
          () => {
            if (signal.aborted) throw new DOMException("Aborted", "AbortError");
            return [];
          },
        ),
      ),
    );
    return { areas, limits, events: trails.flat() };
  });
