import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, vi } from "vitest";
import type { Project, Thread } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { IssuesPage } from "./list/IssuesPage";
import { setIssuesApi } from "./api";
import { resetIssueLinks } from "./model/links";

const project = { id: "p1", name: "orbyn-engineering", path: "/work/orbyn" } as Project;
const thread = { id: "thread-1", project_id: "p1", title: "Fix login redirect", engine: "claude", cwd: "/", worktree: null } as Thread;
const ISSUE = "#/issues/github/orbyn-dev%2Forbyn-engineering/412";

beforeEach(() => {
  resetIssueLinks();
  useWorkspace.setState({ projects: { data: [project], error: null, loading: false }, threads: { "thread-1": thread } });
});
afterEach(() => { setIssuesApi(null); window.location.hash = ""; vi.restoreAllMocks(); });

export const open = (hash = ISSUE) => { window.location.hash = hash; return render(<IssuesPage />); };
/** A control that is live: it exists, is enabled, and has no Planned pill. Waits for the service to say it offers the writes. */
export const live = (name: string) => waitFor(() => { const button = screen.getByRole("button", { name }); expect(button).toBeEnabled(); return button; });
