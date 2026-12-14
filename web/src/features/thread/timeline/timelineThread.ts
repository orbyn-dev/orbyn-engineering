import { createContext, use } from "react";
import type { RunSpan } from "../../../product/timeline/types";

/** Which thread the timeline below it belongs to. */
export const TimelineThread = createContext<string | null>(null);
export const useThreadOfTimeline = () => use(TimelineThread);

/** Optional run spans for timelines rendered outside `useThreadLogs` (e.g. Bot Session panels). */
export const TimelineRuns = createContext<Readonly<Record<string, RunSpan>> | null>(null);
export const useTimelineRuns = () => use(TimelineRuns);
