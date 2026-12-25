import type { Project } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles, useCrewProfileWrites } from "../home/crewProfileStore";

export const makeProject = (id: string, name: string): Project => ({
  id,
  name,
  path: `/workspace/${name}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

export function resetCrewSettingsTest(projects: Project[]) {
  const mock = installMockFetch();
  mock.reset("crew");
  useCrewProfileWrites.setState(new Map(), true);
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useCrewProfiles.setState({
    global: {
      ...DEFAULT_CREW_GLOBAL,
      roles: DEFAULT_CREW_GLOBAL.roles.map((role) => ({ ...role })),
    },
    projects: {},
  });
  useWorkspace.setState({
    projects: {
      data: projects,
      error: null,
      loading: false,
    },
    engines: { data: [], error: null, loading: false },
  });
  return mock;
}
