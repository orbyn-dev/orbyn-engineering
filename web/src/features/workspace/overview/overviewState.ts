import { create } from "zustand";

/** The selection only lives as long as the overview is open. Never persist project state. */
export const useOverviewProject = create<string | null>(() => null);
export const openProjectOverview = (id: string) => useOverviewProject.setState(id, true);
export const closeProjectOverview = () => useOverviewProject.setState(null, true);
